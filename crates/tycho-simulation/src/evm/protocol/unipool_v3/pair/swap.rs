// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The whole swap: the pair's three exact-in entries ([`State::swap_exact_in`]) over
//! `UniPoolPairSwap._swap`, the fill-tick clamp, and `UniPoolPairUtils`' pause check. The commit
//! `_swap` calls is in `commit.rs`.
//!
//! Not modelled, each with its reason: the recipient check (UniPoolPairSwap.sol:120: a function of
//! calldata alone, the request carries no recipient); the token side of the transfers (:158-169:
//! the output's transfer, the callback or `transferFrom`, `UniPoolPairUtils._receivedExactly`),
//! answered as the exact payment, which moves the pair's two balances only and refuses an output
//! the pair does not hold ([`Revert::OutputNotHeld`]); `State.emitSync` (:171) and every `_tagSync`
//! (the Sync events and their transient slot: events only); the pair's `nonReentrant` guard
//! (UniPoolPair.sol:129, :134, :139: set and cleared around the call, no number of the swap reads
//! it).
//!
//! Ported line by line from `UniPoolPairSwap.sol` and `UniPoolPairUtils.sol`; no `unchecked` block.
//! An amount is a `u128`, as `SwapParams` declares it, and an [`Entry`] carries its own argument.

use crate::evm::protocol::unipool_v3::pair::{
    call::word,
    fixedpoint::{self as fp, evm, PIPS},
    sweep::SweepResult,
    Block, Call, Result, Revert, Side, State, U256,
};

/// `UniPoolPairConstants.PAUSE_SWAP` (UniPoolPairConstants.sol:74): the swap entries' `pausedMask`
/// bit.
pub const PAUSE_SWAP: u64 = 1;

/// The pair entry point a swap goes through. All three run the same `_swap`
/// (UniPoolPairSwap.sol:102) and book the same result; they differ in the tick-fill cap and in
/// where the boundary search starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Entry {
    /// `swapWithHint(SwapParams, uint16 kStar)` (UniPoolPairSwap.sol:84): the cap is the pair's
    /// `maxFillTicks`, the search starts at `k_star` (0 is the unhinted search). The hint never
    /// moves what the swap books, only the gas.
    SwapWithHint {
        /// `kStar`.
        k_star: u16,
    },
    /// `swap(SwapParams)` (UniPoolPairSwap.sol:66): unhinted, the cap is the pair's
    /// `maxFillTicks`.
    Swap,
    /// `swap(SwapParams, uint16 maxFillTicks)` (UniPoolPairSwap.sol:74): unhinted, the cap is the
    /// request clamped to the pair's `[minFillTicks, maxFillTicks]`.
    SwapCapped {
        /// The requested `maxFillTicks`.
        max_fill_ticks: u16,
    },
}

/// One exact-in swap: `SwapParams`, the entry point and the block it runs in. The recipient and the
/// callback data of `SwapParams` change no number the pair computes, so they are not modelled: the
/// recipient is any nonzero address but the pair itself (an output sent to the pair leaves its
/// balance where it was, while [`SwapResult::post`]'s falls by it).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub struct SwapRequest {
    /// `SwapParams.isToken0Out`: token0 is the output, token1 the input.
    pub is_token0_out: bool,
    /// `SwapParams.amountIn`: the gross input.
    pub amount_in: u128,
    /// `SwapParams.amountOut`: the floor on the output; 0 asks for none beyond the pair's own
    /// nonzero-output check.
    pub amount_out_min: u128,
    /// The entry point.
    pub entry: Entry,
    /// The block of the transaction the swap runs in. Its timestamp never precedes the state's
    /// `lastUpdateTimestamp` (the chain runs no block earlier than one it ran).
    pub block: Block,
}

/// What an accepted swap returns.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct SwapResult {
    /// The output delivered: `swapWithHint`'s return value.
    pub amount_out: U256,
    /// The in-path walls the swap filled (`SweepResult.plan`): the hint for `swapWithHint`.
    pub k_star: u16,
    /// The `Swap` event's `SwapFlowData`: each leg of the output and of the fee.
    pub flow: SwapFlow,
    /// The state after the swap, in the same transaction: its `tx` is the transient scratch the
    /// next call of the transaction reads, its `read_at` the swap's block.
    pub post: State,
}

/// `UniPoolTypes.SwapFlowData` (UniPoolTypes.sol:1054) as the `Swap` event carries it; its
/// `isToken0Out`, `amountIn` and `amountOut` are the request's and the result's own.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct SwapFlow {
    /// `totalSwapFeePips` (uint24).
    pub total_swap_fee_pips: u32,
    /// `lpFee` (uint128).
    pub lp_fee: U256,
    /// `makerFee` (uint128).
    pub maker_fee: U256,
    /// `protocolFee` (uint128).
    pub protocol_fee: U256,
    /// `wallOut`.
    pub wall_out: U256,
    /// `residualNetIn`.
    pub residual_net_in: U256,
    /// `residualOut`.
    pub residual_out: U256,
}

impl State {
    /// Runs one exact-in swap on this state exactly as the pair executes it: the preamble (accrual,
    /// liquidations, the parked fence), the whole-input fee, the wall sweep and the curve residual,
    /// the commit (shares, repeg, oracle, spread guard) and the anchor walk. `self` never changes;
    /// [`SwapResult::post`] is the state after the swap.
    ///
    /// A revert leaves no write, transient ones included: a later call of the same transaction runs
    /// on this state.
    ///
    /// port of UniPoolPairSwap.swap (UniPoolPairSwap.sol:66), swap capped (UniPoolPairSwap.sol:74)
    /// and swapWithHint (UniPoolPairSwap.sol:84).
    ///
    /// # Errors
    ///
    /// The revert of the pair, with its full data ([`Revert::data`]), or [`Revert::OutputNotHeld`]
    /// where the output token refuses the pair's transfer; [`Revert::Internal`] is a defect of the
    /// port, never a refusal.
    pub fn swap_exact_in(&self, req: &SwapRequest) -> Result<SwapResult> {
        let Block { number, timestamp } = req.block;
        let ((amount_out, flow, plan), mut post) =
            self.call(timestamp, number, |x| x.swap_entry(req))?;
        post.read_at = req.block;
        // quoteSwapPlan's toUint16 (UniPoolPairSwap.sol:96): the plan counts in-path walls, at most
        // maxFillTicks (a uint16)
        Ok(SwapResult { amount_out, k_star: fp::to_uint16(word(plan))?, flow, post })
    }
}

impl Call<'_> {
    /// The entry of `req`: its pause check and fill-tick cap, then `_swap`.
    fn swap_entry(&mut self, req: &SwapRequest) -> Result<(U256, SwapFlow, u64)> {
        self.require_not_paused(PAUSE_SWAP)?;
        let p = &self.s.pair;
        let (max_fill_ticks, plan_hint) = match req.entry {
            // _swap(params, Utils._getMainStorage().maxFillTicks, uint256(kStar) + 1): a uint16
            // plus one
            Entry::SwapWithHint { k_star } => {
                (p.max_fill_ticks, u64::from(k_star).saturating_add(1))
            }
            // _swap(params, Utils._getMainStorage().maxFillTicks, 0)
            Entry::Swap => (p.max_fill_ticks, 0),
            // _swap(params, _clampFillTicks(maxFillTicks, s.minFillTicks, s.maxFillTicks), 0)
            Entry::SwapCapped { max_fill_ticks } => {
                (clamp_fill_ticks(max_fill_ticks, p.min_fill_ticks, p.max_fill_ticks), 0)
            }
        };
        self.swap(req, u64::from(max_fill_ticks), plan_hint)
    }

    /// Refuses when the entry point behind `flag` is paused.
    ///
    /// port of UniPoolPairUtils._requireNotPaused (UniPoolPairUtils.sol:73).
    ///
    /// # Errors
    ///
    /// `UniPoolPairPaused(flag)`.
    pub const fn require_not_paused(&self, flag: u64) -> Result<()> {
        // require(_getMainStorage().pausedMask & flag == 0,
        // IUniPoolPairCore.UniPoolPairPaused(flag))
        if self.s.pair.paused_mask & flag != 0 {
            return Err(Revert::UniPoolPairPaused(flag));
        }
        Ok(())
    }

    /// Runs one exact-in swap: the zero-input check, the preamble and its parked fence, the
    /// whole-input fee resolved once, the wall sweep and curve residual on the net budget, the
    /// output floor, the commit, the two balance moves and the `Swap` event's flow: `(amountOut,
    /// flow, plan)`. `max_fill_ticks` is the resolved cap, `plan_hint` the caller's `kStar + 1` (0:
    /// unhinted).
    ///
    /// port of UniPoolPairSwap._swap (UniPoolPairSwap.sol:102).
    fn swap(
        &mut self,
        req: &SwapRequest,
        max_fill_ticks: u64,
        plan_hint: u64,
    ) -> Result<(U256, SwapFlow, u64)> {
        // require(params.amountIn > 0, IUniPoolPairCore.UniPoolPairInvalidAmount())
        if req.amount_in == 0 {
            return Err(Revert::UniPoolPairInvalidAmount);
        }
        // settle the liquidation backlog first; parked fence on the OUT side only
        self.stabilize_entry_fenced_out(req.is_token0_out)?;

        // require(params.to != address(0), IUniPoolPairCore.UniPoolPairInvalidTo()): no recipient
        // is modelled

        let total_swap_fee_pips = self.swap_fee_pips(req.is_token0_out, req.amount_in)?;
        let amount_in = U256::from(req.amount_in);
        // uint256 net = uint256(params.amountIn) * (PIPS - totalSwapFeePips) / PIPS
        let net = fp::div(fp::mul(amount_in, fp::sub(PIPS, word(total_swap_fee_pips))?)?, PIPS)?;
        // Sweep.sweep(s, params.isToken0Out, net, params.isToken0Out ? 0 : type(uint256).max,
        // maxFillTicks, s.lpSwapFeePips, planHint)
        let sw = self.sweep(
            req.is_token0_out,
            net,
            if req.is_token0_out { U256::ZERO } else { U256::MAX },
            max_fill_ticks,
            self.s.pair.lp_swap_fee_pips,
            plan_hint,
        )?;

        // amountOut_ = sw.takerOut.toUint128()
        let amount_out = fp::to_uint128(sw.taker_out)?;
        // require(amountOut_ > 0 && amountOut_ >= params.amountOut,
        // IUniPoolPairCore.UniPoolPairInsufficientOutput())
        if amount_out.is_zero() || amount_out < U256::from(req.amount_out_min) {
            return Err(Revert::UniPoolPairInsufficientOutput);
        }

        let (lp_fee, protocol_fee) = self.apply_fees_and_residual(
            req.is_token0_out,
            req.amount_in,
            total_swap_fee_pips,
            &sw,
        )?;

        // data.tokenOut.safeTransfer(params.to, amountOut_): the pair's balance of the output falls
        // by amountOut_, or the token refuses a transfer past it. The free reserve is the pair's
        // ledger, and the balance can be under it: the token's issuer destroyed tokens the pair
        // held, or the pair's own flash loan is out, whose principal the delivery budgets count as
        // held (UniPoolPairClaim.sol:32-34)
        let token_out = self
            .s
            .token_mut(Side::of(req.is_token0_out));
        if token_out.balance_of < amount_out {
            return Err(Revert::OutputNotHeld);
        }
        token_out.balance_of = evm::sub(token_out.balance_of, amount_out);
        // the callback or safeTransferFrom, then require(Utils._receivedExactly(...),
        // UniPoolPairInsufficientInput()): the exact payment, the balance of the input rises by
        // amountIn
        let token_in = self
            .s
            .token_mut(Side::of(!req.is_token0_out));
        token_in.balance_of = evm::add(token_in.balance_of, amount_in);

        let flow = emit_swap(total_swap_fee_pips, lp_fee, protocol_fee, &sw)?;
        // State.emitSync(): events only
        Ok((amount_out, flow, sw.plan))
    }
}

/// The `Swap` event's `SwapFlowData`: the fee legs and the wall/curve split of the output. The
/// event is not modelled; its two checked expressions are, in their order.
///
/// port of UniPoolPairSwap._emitSwap (UniPoolPairSwap.sol:182).
///
/// # Errors
///
/// `SafeCastLib.Overflow` on a maker fee past 2^128, then `Panic(0x11)` on a residual past the
/// taker's output.
fn emit_swap(
    total_swap_fee_pips: u32,
    lp_fee: U256,
    protocol_fee: U256,
    sw: &SweepResult,
) -> Result<SwapFlow> {
    Ok(SwapFlow {
        total_swap_fee_pips,
        lp_fee,
        // d.makerFee = sw.makerFeeReserved.toUint128()
        maker_fee: fp::to_uint128(sw.maker_fee_reserved)?,
        protocol_fee,
        // d.wallOut = sw.takerOut - sw.residualOut
        wall_out: fp::sub(sw.taker_out, sw.residual_out)?,
        residual_net_in: sw.residual_net_in,
        residual_out: sw.residual_out,
    })
}

/// The capped entry's tick-fill cap: the request clamped to the pair's `[minFillTicks,
/// maxFillTicks]`.
///
/// port of UniPoolPairSwap._clampFillTicks (UniPoolPairSwap.sol:499).
const fn clamp_fill_ticks(requested: u16, min_fill_ticks: u16, max_fill_ticks: u16) -> u16 {
    if requested < min_fill_ticks {
        return min_fill_ticks;
    }
    if requested > max_fill_ticks {
        return max_fill_ticks;
    }
    requested
}
