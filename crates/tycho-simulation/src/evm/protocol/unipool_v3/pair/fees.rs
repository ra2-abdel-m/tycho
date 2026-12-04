// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The swap-reached part of `UniPoolPairFees.sol`: the whole-input fee rate a swap resolves once on
//! its pre-sweep state, the committed-curve priceability gate and the spread guard's bound. The
//! exact-out and fill-charge amounts, the quote-side commit gate and the fee preview are reached by
//! no swap and are not ported. No `unchecked` block: every operator is checked.

use crate::evm::protocol::unipool_v3::pair::{
    call::word,
    curve::{self, MAX_X, MIN_X},
    fixedpoint::{self as fp, BPS, PIPS, WAD},
    state::Side,
    Call, Result, Revert, U256,
};

/// `FeeParams` (UniPoolTypes.sol:462): a pair's swap-fee parameters.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct FeeParams {
    /// `lpSwapFeePips` (uint24): the LP fee at perfect balance, or the static LP fee.
    pub lp_swap_fee_pips: u32,
    /// `lpSwapOutFeePips` (uint24): the LP fee bound at deep imbalance.
    pub lp_swap_out_fee_pips: u32,
    /// `swapFeeGamma`: the dynamic fee's `fee_gamma` (WAD); 0 is the static sentinel.
    pub swap_fee_gamma: u64,
    /// `protocolSwapFeePips` (uint24).
    pub protocol_swap_fee_pips: u32,
    /// `utilizationFeeMaxPips` (uint24): the surcharge at full depletion; 0 disables it.
    pub utilization_fee_max_pips: u32,
    /// `utilizationStartBps`: the depletion where the surcharge ramp starts.
    pub utilization_start_bps: u16,
    /// `freeReserve0`: token0's pricing reserve not attributed to debt.
    pub free_reserve0: U256,
    /// `freeReserve1`: token1's.
    pub free_reserve1: U256,
    /// `priceBuy`: the band's upper anchor (WAD).
    pub price_buy: U256,
    /// `priceSell`: the band's lower anchor (WAD).
    pub price_sell: U256,
}

/// `UniPoolPairFees.FillFeeSnapshot` (UniPoolPairFees.sol:28): the pre-sweep rate inputs.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct FillFeeSnapshot {
    /// The pair's swap-fee parameters.
    pub fees: FeeParams,
    /// The Curve V2 pricing state; zero on the static path, which never reads it.
    pub curve: curve::State,
}

/// The LP rate (static or dynamic) plus the OUT side's utilization surcharge plus the protocol fee,
/// checked below `PIPS`. `i` is the input coin (a `uint256` in the source): an index past 1 takes
/// each branch the source gives it (the surcharge reads it as coin 1, the drain bound as coin 0).
///
/// port of UniPoolPairFees._totalSwapFeePips (UniPoolPairFees.sol:325).
///
/// # Errors
///
/// `UniPoolPairFeeExceedsMax` on a rate of `PIPS` or more; the dynamic fee's and the surcharge's
/// reverts.
pub fn total_swap_fee_pips(
    c: &curve::State,
    i: u8,
    amount_in: U256,
    fees: &FeeParams,
) -> Result<u32> {
    // _checkedRate(_lpFeePips(…) + _utilizationFeeOutPips(…) + fees.protocolSwapFeePips), left to
    // right
    let lp = lp_fee_pips(c, i, amount_in, fees)?;
    let surcharge = utilization_fee_out_pips(c, i, amount_in, fees)?;
    checked_rate(fp::add(fp::add(lp, surcharge)?, word(fees.protocol_swap_fee_pips))?)
}

/// The static LP fee (`swapFeeGamma` 0) or the Curve V2 dynamic rate at `amountIn` on the raw
/// reserves.
///
/// port of UniPoolPairFees._lpFeePips (UniPoolPairFees.sol:478).
fn lp_fee_pips(c: &curve::State, i: u8, amount_in: U256, fees: &FeeParams) -> Result<U256> {
    if fees.swap_fee_gamma == 0 {
        return Ok(word(fees.lp_swap_fee_pips));
    }
    curve::get_dynamic_fee_pips(
        c,
        i,
        amount_in,
        word(fees.lp_swap_fee_pips),
        word(fees.lp_swap_out_fee_pips),
        word(fees.swap_fee_gamma),
    )
}

/// The OUT side's surcharge over the swap's own drain: the ceiled mean of the ramp before the swap
/// and after its drain bound.
///
/// port of UniPoolPairFees._utilizationFeeOutPips (UniPoolPairFees.sol:498).
fn utilization_fee_out_pips(
    c: &curve::State,
    i: u8,
    amount_in: U256,
    fees: &FeeParams,
) -> Result<U256> {
    let max_pips = word(fees.utilization_fee_max_pips);
    if max_pips.is_zero() {
        return Ok(U256::ZERO);
    }
    // (reserve, free) = i == 0 ? (curve.reserve1, fees.freeReserve1) : (curve.reserve0,
    // fees.freeReserve0)
    let (reserve, free) =
        if i == 0 { (c.reserve1, fees.free_reserve1) } else { (c.reserve0, fees.free_reserve0) };
    let attributed = fp::zero_floor_sub(reserve, free);
    let start_bps = word(fees.utilization_start_bps);
    let drain = drain_bound(c, i, amount_in, fees)?;
    // reserveAfter = drain < free ? reserve - drain : attributed
    let reserve_after = if drain < free { fp::sub(reserve, drain)? } else { attributed };
    // (_utilizationFeePipsAt(attributed, reserve, …) + _utilizationFeePipsAt(attributed,
    // reserveAfter, …) + 1) / 2
    let before = crate::evm::protocol::unipool_v3::pair::availability::utilization_fee_pips_at(
        attributed, reserve, start_bps, max_pips,
    )?;
    let after = crate::evm::protocol::unipool_v3::pair::availability::utilization_fee_pips_at(
        attributed,
        reserve_after,
        start_bps,
        max_pips,
    )?;
    fp::div_u(fp::add_u(fp::add(before, after)?, 1)?, 2)
}

/// An upper bound on the OUT side's pricing reserve a swap of `amountIn` draws: the input at the
/// consumed band anchor, rounded up; 2^256 − 1 for a token1-out swap on a zero `priceBuy`.
///
/// port of UniPoolPairFees._drainBound (UniPoolPairFees.sol:528).
fn drain_bound(c: &curve::State, i: u8, amount_in: U256, fees: &FeeParams) -> Result<U256> {
    if i == 1 {
        // (amountIn * curve.precision1).fullMulDivUp(fees.priceSell, WAD * curve.precision0)
        let x = fp::mul(amount_in, c.precision1)?;
        return fp::full_mul_div_up(x, fees.price_sell, fp::mul(WAD, c.precision0)?);
    }
    if fees.price_buy.is_zero() {
        return Ok(U256::MAX);
    }
    // (amountIn * curve.precision0).fullMulDivUp(WAD, fees.priceBuy * curve.precision1)
    let x = fp::mul(amount_in, c.precision0)?;
    fp::full_mul_div_up(x, WAD, fp::mul(fees.price_buy, c.precision1)?)
}

/// Whether the rate is amount-independent: no dynamic fee and no utilization surcharge.
///
/// port of UniPoolPairFees._isStaticRate (UniPoolPairFees.sol:553).
#[must_use]
pub const fn is_static_rate(fees: &FeeParams) -> bool {
    fees.swap_fee_gamma == 0 && fees.utilization_fee_max_pips == 0
}

/// `ratePips` as a `uint24`, reverting `UniPoolPairFeeExceedsMax` unless it is below `PIPS`.
///
/// port of UniPoolPairFees._checkedRate (UniPoolPairFees.sol:559).
fn checked_rate(rate_pips: U256) -> Result<u32> {
    if rate_pips >= PIPS {
        return Err(Revert::UniPoolPairFeeExceedsMax);
    }
    fp::to_uint24(rate_pips)
}

impl Call<'_> {
    /// The total fee rate a swap charges on its gross input, resolved once on the pre-swap state.
    ///
    /// port of UniPoolPairFees.swapFeePips (UniPoolPairFees.sol:39); `amountIn` is the ABI's
    /// `uint128`.
    ///
    /// # Errors
    ///
    /// As [`Call::fill_fee_snapshot`].
    pub fn swap_fee_pips(&self, is_token0_out: bool, amount_in: u128) -> Result<u32> {
        let (rate, _) = self.fill_fee_snapshot(is_token0_out, amount_in)?;
        Ok(rate)
    }

    /// [`Call::swap_fee_pips`] plus the snapshot a partial fill re-rates its charge on.
    ///
    /// port of UniPoolPairFees.fillFeeSnapshot (UniPoolPairFees.sol:54); `amountIn` is the ABI's
    /// `uint128`.
    ///
    /// # Errors
    ///
    /// `UniPoolPairFeeExceedsMax`, the fee parameters' and the curve's reverts.
    pub fn fill_fee_snapshot(
        &self,
        is_token0_out: bool,
        amount_in: u128,
    ) -> Result<(u32, FillFeeSnapshot)> {
        let mut snapshot =
            FillFeeSnapshot { fees: self.fee_params()?, ..FillFeeSnapshot::default() };
        self.project_rate_band(&mut snapshot.fees)?;
        let i = u8::from(is_token0_out);
        if !is_static_rate(&snapshot.fees) {
            snapshot.curve = self.curve_state()?;
        }
        let rate = total_swap_fee_pips(&snapshot.curve, i, U256::from(amount_in), &snapshot.fees)?;
        Ok((rate, snapshot))
    }

    /// Whether a fresh solve of the committed pricing reserves succeeds (the solved checkpoint
    /// verified in place of a cold solve).
    ///
    /// port of UniPoolPairFees.committedPriceable (UniPoolPairFees.sol:238) and _committedPriceable
    /// (UniPoolPairFees.sol:576): the public twin only names the pair's storage.
    ///
    /// # Errors
    ///
    /// The source's checked arithmetic and solver reverts.
    pub fn committed_priceable(&self) -> Result<bool> {
        let p = &self.s.pair;
        let [t0, t1] = &self.s.token;
        // value0 = uint256(s.token0.pricingReserve) * s.precision0
        let value0 = fp::mul(t0.pricing_reserve, word(p.precision0))?;
        // value1 = (uint256(s.token1.pricingReserve) * s.precision1).fullMulDiv(s.priceScale, WAD)
        let value1 =
            fp::full_mul_div(fp::mul(t1.pricing_reserve, word(p.precision1))?, p.price_scale, WAD)?;
        let hi = fp::max(value0, value1);
        if hi < MIN_X || hi > MAX_X {
            return Ok(false);
        }
        let (ann, gamma) = self.current_a_gamma()?;
        let (_, ok) = curve::try_get_d_verified(
            ann,
            gamma,
            value0,
            value1,
            self.solved_checkpoint(ann, gamma),
        )?;
        Ok(ok)
    }

    /// Reverts `UniPoolPairExcessiveSpread` when the committed spot `pReal` lies farther than
    /// `tolBps` from the lagged anchor (`priceBuy` after a token0-out swap, `priceSell` otherwise),
    /// relative to the smaller of the two.
    ///
    /// port of UniPoolPairFees._requireSpreadWithinTolerance (UniPoolPairFees.sol:262).
    ///
    /// # Errors
    ///
    /// `UniPoolPairExcessiveSpread`, or `Panic(0x11)` on a product past 2^256.
    pub fn require_spread_within_tolerance(
        &self,
        is_token0_out: bool,
        p_real: U256,
        tol_bps: u16,
    ) -> Result<()> {
        let p = &self.s.pair;
        let anchor = if is_token0_out { p.price_buy } else { p.price_sell };
        let diff = fp::dist(p_real, anchor);
        let base = fp::min(p_real, anchor);
        // require(diff * BPS <= uint256(tolBps) * base, UniPoolPairExcessiveSpread())
        if fp::mul(diff, BPS)? > fp::mul(word(tol_bps), base)? {
            return Err(Revert::UniPoolPairExcessiveSpread);
        }
        Ok(())
    }

    /// The pair's swap-fee parameters, the free reserves read when the surcharge is on.
    ///
    /// port of UniPoolPairFees._feeParams (UniPoolPairFees.sol:282).
    ///
    /// # Errors
    ///
    /// As [`Call::static_fee_params`] and [`Call::read_free_reserves`].
    pub fn fee_params(&self) -> Result<FeeParams> {
        let mut fees = self.static_fee_params()?;
        self.read_free_reserves(&mut fees)?;
        Ok(fees)
    }

    /// Reads both sides' free reserves into `fees`, only when the surcharge is on.
    ///
    /// port of UniPoolPairFees._readFreeReserves (UniPoolPairFees.sol:290).
    ///
    /// # Errors
    ///
    /// As [`Call::free_reserve`].
    pub fn read_free_reserves(&self, fees: &mut FeeParams) -> Result<()> {
        if fees.utilization_fee_max_pips != 0 {
            fees.free_reserve0 = self.free_reserve(Side::Token0)?;
            fees.free_reserve1 = self.free_reserve(Side::Token1)?;
        }
        Ok(())
    }

    /// The Curve V2 pricing state from storage, ramp-aware.
    ///
    /// port of UniPoolPairFees._curveState (UniPoolPairFees.sol:340).
    ///
    /// # Errors
    ///
    /// As [`Call::current_a_gamma_and_d`].
    pub fn curve_state(&self) -> Result<curve::State> {
        let (ann, gamma, d) = self.current_a_gamma_and_d()?;
        let p = &self.s.pair;
        let [t0, t1] = &self.s.token;
        Ok(curve::State {
            ann,
            gamma,
            price_scale: p.price_scale,
            d,
            precision0: word(p.precision0),
            precision1: word(p.precision1),
            reserve0: t0.pricing_reserve,
            reserve1: t1.pricing_reserve,
        })
    }

    /// Moves `fees`' band anchors to the ones the trade's own preamble advances to, when the
    /// surcharge reads them and the band has not been advanced in this block.
    ///
    /// port of UniPoolPairFees._projectRateBand (UniPoolPairFees.sol:445).
    ///
    /// # Errors
    ///
    /// As [`Call::preview_band`].
    pub fn project_rate_band(&self, fees: &mut FeeParams) -> Result<()> {
        if fees.utilization_fee_max_pips != 0 && self.now != self.s.pair.last_update_timestamp {
            (fees.price_buy, fees.price_sell) = self.preview_band()?;
        }
        Ok(())
    }

    /// The pair's swap-fee parameters with the free reserves left zero.
    ///
    /// port of UniPoolPairFees._staticFeeParams (UniPoolPairFees.sol:455).
    ///
    /// # Errors
    ///
    /// As [`crate::evm::protocol::unipool_v3::pair::availability::utilization_start_bps`].
    pub fn static_fee_params(&self) -> Result<FeeParams> {
        let p = &self.s.pair;
        let utilization_fee_max_pips = p.utilization_fee_max_pips;
        // utilizationFeeMaxPips == 0 ? 0 : Availability._utilizationStartBps(s.utilizationKinkBps,
        // s.borrowLimitBps)
        let utilization_start_bps = if utilization_fee_max_pips == 0 {
            0
        } else {
            crate::evm::protocol::unipool_v3::pair::availability::utilization_start_bps(
                word(p.utilization_kink_bps),
                word(p.borrow_limit_bps),
            )?
        };
        Ok(FeeParams {
            lp_swap_fee_pips: p.lp_swap_fee_pips,
            lp_swap_out_fee_pips: p.lp_swap_out_fee_pips,
            swap_fee_gamma: p.swap_fee_gamma,
            protocol_swap_fee_pips: p.protocol_swap_fee_pips,
            utilization_fee_max_pips,
            utilization_start_bps,
            free_reserve0: U256::ZERO,
            free_reserve1: U256::ZERO,
            price_buy: p.price_buy,
            price_sell: p.price_sell,
        })
    }
}
