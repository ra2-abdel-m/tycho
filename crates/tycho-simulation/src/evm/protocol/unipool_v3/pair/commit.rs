// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The swap's commit: the fee split and the curve residual's commit (`_applyFeesAndResidual`,
//! `_commitInLeg`), the post-commit repeg gate (`_tweakPriceGated`), the anchor walk
//! (`_advanceAnchorToWalkEnd`) and the share mirror (`_mirrorSwapShares`). The orchestration
//! (`_swap`, the entries, `_emitSwap`'s `SwapFlowData`) is in
//! [`crate::evm::protocol::unipool_v3::pair::swap`].
//!
//! The `State._tagSync` calls (UniPoolPairSwap.sol:592, :666, :684) are not modelled: they set bits
//! of the transient slot `State.emitSync` reads for the Sync events, and none can revert. The
//! source's `tokenIn` and `tokenOut` storage pointers are the [`Side`]s `is_token0_out` picks; a
//! `uint128` value is a [`U256`] below 2^128.
//!
//! Ported line by line from `UniPoolPairSwap.sol`: no `unchecked` block but `MathUtils.rawSub`'s;
//! every other operator is checked, a `uint128` sum at 128 bits. The writes land in the state the
//! call returns.

use crate::evm::protocol::unipool_v3::pair::{
    call::word,
    curve,
    fixedpoint::{self as fp, PIPS},
    liquidate::add128,
    sweep::SweepResult,
    Call, Result, Revert, Side, U256,
};

impl Call<'_> {
    /// Splits the whole-input fee and commits the sweep's residual: the free-reserve gate on the
    /// curve leg, the protocol fee to the in side's pot, then both curve legs: `(lpFee,
    /// protocolFee)`, the LP fee the reserve retains and the protocol fee.
    ///
    /// port of UniPoolPairSwap._applyFeesAndResidual (UniPoolPairSwap.sol:538).
    ///
    /// # Errors
    ///
    /// In the source's order: `SafeCastLib.Overflow` on a residual past 2^128;
    /// `UniPoolPairInsufficientSwapLiquidity` on a curve leg that takes the whole free reserve; the
    /// fee split's checked arithmetic; the pre-commit solve's; then the protocol fee credit's and
    /// the commit's.
    pub(crate) fn apply_fees_and_residual(
        &mut self,
        is_token0_out: bool,
        amount_in: u128,
        total_swap_fee_pips: u32,
        sw: &SweepResult,
    ) -> Result<(U256, U256)> {
        let (token_out, token_in) = (Side::of(is_token0_out), Side::of(!is_token0_out));

        // uint128 residualOut = sw.residualOut.toUint128()
        let residual_out = fp::to_uint128(sw.residual_out)?;
        // zero-residual escape: the free reserve is read for a curve leg only
        if !(residual_out.is_zero() || residual_out < self.free_reserve(token_out)?) {
            return Err(Revert::UniPoolPairInsufficientSwapLiquidity);
        }

        let amount_in = U256::from(amount_in);
        // protocolFee_ = amountIn.mulDivUnchecked(s.protocolSwapFeePips, PIPS)
        let protocol_fee =
            fp::mul_div_unchecked(amount_in, word(self.s.pair.protocol_swap_fee_pips), PIPS)?;
        // uint256 net = uint256(amountIn) * (PIPS - totalSwapFeePips) / PIPS
        let net = fp::div(fp::mul(amount_in, fp::sub(PIPS, word(total_swap_fee_pips))?)?, PIPS)?;
        // lpFee_ = (uint256(amountIn) - protocolFee_ - net - sw.makerFeeReserved).toUint128()
        let lp_fee =
            fp::sub(fp::sub(fp::sub(amount_in, protocol_fee)?, net)?, sw.maker_fee_reserved)?;
        let lp_fee = fp::to_uint128(lp_fee)?;

        // uint128 reserveInDelta = (sw.residualNetIn + lpFee_).toUint128()
        let reserve_in_delta = fp::to_uint128(fp::add(sw.residual_net_in, lp_fee)?)?;

        // heal-only wall-harvest fee gate: the solve runs for a fee-bearing zero-residual swap
        // only, on the reserves before the commit
        let pre_ok = sw.residual_net_in.is_zero() &&
            residual_out.is_zero() &&
            !lp_fee.is_zero() &&
            self.committed_priceable()?;

        // the fee pot moves only by a nonzero fee; the tags: events only
        if !protocol_fee.is_zero() {
            self.credit_protocol_fee(token_in, protocol_fee)?;
        }
        self.commit_in_leg(
            is_token0_out,
            token_in,
            token_out,
            sw,
            reserve_in_delta,
            residual_out,
            pre_ok,
        )?;
        Ok((lp_fee, protocol_fee))
    }

    /// Moves both pricing reserves (the out side down by the residual, the in side up by
    /// `reserve_in_delta` unless the fee-to-dust path withholds it), asserts the fold domain,
    /// mirrors the shares and runs the gated repeg.
    ///
    /// port of UniPoolPairSwap._commitInLeg (UniPoolPairSwap.sol:606).
    #[expect(clippy::too_many_arguments, reason = "the source's parameters")]
    fn commit_in_leg(
        &mut self,
        is_token0_out: bool,
        token_in: Side,
        token_out: Side,
        sw: &SweepResult,
        reserve_in_delta: U256,
        residual_out: U256,
        pre_ok: bool,
    ) -> Result<()> {
        let t = self.s.token_mut(token_out);
        // tokenOut.pricingReserve = tokenOut.pricingReserve.rawSub(residualOut): a uint128,
        // wrapping
        t.pricing_reserve = fp::raw_sub128(t.pricing_reserve, residual_out);
        // fee-to-dust: a fee-bearing zero-residual harvest over an already-unpriceable curve
        // withholds the credit
        if !sw.residual_net_in.is_zero() ||
            !residual_out.is_zero() ||
            reserve_in_delta.is_zero() ||
            pre_ok
        {
            let t = self.s.token_mut(token_in);
            // tokenIn.pricingReserve = tokenIn.pricingReserve + reserveInDelta: a checked uint128
            // addition
            t.pricing_reserve = add128(t.pricing_reserve, reserve_in_delta)?;
        }
        // require(Utils._collateralFoldWithinDomain(s, s.priceScale),
        // UniPoolPairCollateralReserveOverflow())
        if !self.collateral_fold_within_domain(self.s.pair.price_scale)? {
            return Err(Revert::UniPoolPairCollateralReserveOverflow);
        }
        self.mirror_swap_shares(token_in, token_out, reserve_in_delta, residual_out)?;
        self.tweak_price_gated(is_token0_out, sw, residual_out, pre_ok)
    }

    /// Runs the guarded repeg and requires a priceable commit for a curve leg (the heal-only bar
    /// for a zero-residual one), then walks the consumed anchor out to `walkEnd`.
    ///
    /// port of UniPoolPairSwap._tweakPriceGated (UniPoolPairSwap.sol:649).
    fn tweak_price_gated(
        &mut self,
        is_token0_out: bool,
        sw: &SweepResult,
        residual_out: U256,
        pre_ok: bool,
    ) -> Result<()> {
        let priceable = self.tweak_price_guarded(is_token0_out)?;
        if sw.residual_net_in.is_zero() && residual_out.is_zero() {
            // require(!preOk || priceable, UniPoolPairFeeCommitUnpriceable())
            if pre_ok && !priceable {
                return Err(Revert::UniPoolPairFeeCommitUnpriceable);
            }
        } else if !priceable {
            // require(priceable, UniPoolPairInsufficientSwapLiquidity())
            return Err(Revert::UniPoolPairInsufficientSwapLiquidity);
        }
        // if (priceable) State._tagSync(State.SYNC_RESERVE | State.SYNC_ORACLE): events only
        if !sw.walk_end.is_zero() {
            self.advance_anchor_to_walk_end(is_token0_out, sw.walk_end)?;
        }
        Ok(())
    }

    /// Moves the consumed band anchor (`priceSell` for a token0-out swap, else `priceBuy`) out to
    /// where the anchored curve leg stopped, when that lies outside both the anchor and the
    /// committed spot.
    ///
    /// port of UniPoolPairSwap._advanceAnchorToWalkEnd (UniPoolPairSwap.sol:675).
    fn advance_anchor_to_walk_end(&mut self, is_token0_out: bool, walk_end: U256) -> Result<()> {
        let anchor = if is_token0_out { self.s.pair.price_sell } else { self.s.pair.price_buy };
        // (uint256 spot,) = PriceEma.spotWadAndD(s, false): the committed spot
        let (spot, _) = self.spot_wad_and_d(false)?;
        let walked = curve::walked_anchor(anchor, walk_end, spot, is_token0_out);
        if walked == anchor {
            return Ok(());
        }
        if is_token0_out {
            self.s.pair.price_sell = walked;
        } else {
            self.s.pair.price_buy = walked;
        }
        // State._tagSync(State.SYNC_ACCRUAL): events only
        Ok(())
    }

    /// Folds both reserve deltas into the share ledger: `delta_in` credited to `token_in`,
    /// `delta_out` debited from `token_out` (both `uint128`).
    ///
    /// port of UniPoolPairSwap._mirrorSwapShares (UniPoolPairSwap.sol:694).
    ///
    /// # Errors
    ///
    /// [`Call::credit_reserve_inflow`]'s, then [`Call::debit_reserve_outflow`]'s.
    pub fn mirror_swap_shares(
        &mut self,
        token_in: Side,
        token_out: Side,
        delta_in: U256,
        delta_out: U256,
    ) -> Result<()> {
        // State._creditReserveInflow(tokenIn, deltaIn, 0)
        self.credit_reserve_inflow(token_in, delta_in, U256::ZERO)?;
        self.debit_reserve_outflow(token_out, delta_out)
    }
}
