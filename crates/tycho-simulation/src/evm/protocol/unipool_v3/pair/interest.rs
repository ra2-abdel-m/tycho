// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolPairState`'s pure interest math: the utilization rate and the compounding of a side's
//! borrow multiplier. On the swap path `UniPoolPairState.updateState`
//! (UniPoolPairState.sol:494-495) reaches them through
//! `UniPoolPairGetters._previewInterestMultiplierElapsed`, the only swap-reached caller of
//! [`calc_interest_multiplier`] (UniPoolPairGetters.sol:104), which calls [`calc_interest_rate`]
//! (UniPoolPairState.sol:677).
//!
//! Ported line by line from `UniPoolPairState.sol`: no `unchecked` block, every operator checked, a
//! call's arguments evaluated left to right; the constants are the source's values.

use ruint::uint;

use crate::evm::protocol::unipool_v3::pair::{
    call::word,
    fixedpoint::{self as fp, BPS, BPS_TO_RAY, RAY},
    Result, U256,
};

/// `UniPoolPairState.MAX_INTEREST_RATE_RAY` (UniPoolPairState.sol:30):
/// `UniPoolFactoryConstants.MAX_INTEREST_RATE_BPS · BPS_TO_RAY` = 100 000 · 1e23 = 1e28
/// (UniPoolFactoryConstants.sol:59, UniPoolConstants.sol:15).
pub const MAX_INTEREST_RATE_RAY: U256 = uint!(10000000000000000000000000000_U256);

/// `UniPoolPairState.MAX_INTEREST_MULTIPLIER` (UniPoolPairState.sol:34): `RAY · RAY` = 1e54, where
/// compounding saturates.
pub const MAX_INTEREST_MULTIPLIER: U256 =
    uint!(1000000000000000000000000000000000000000000000000000000_U256);

/// `UniPoolTypes.InterestParams` (UniPoolTypes.sol:727): a token side's interest model, as
/// `UniPoolPairGetters._getInterestParams` (UniPoolPairGetters.sol:63) copies it from storage. Each
/// field is its Solidity width's Rust integer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct InterestParams {
    /// `protocolInterestFeePips` (uint24).
    pub protocol_interest_fee_pips: u32,
    /// `optimalPointBps` (uint16).
    pub optimal_point_bps: u16,
    /// `interestRateBaseBps` (uint32).
    pub interest_rate_base_bps: u32,
    /// `interestRateOptimalBps` (uint32).
    pub interest_rate_optimal_bps: u32,
    /// `interestRateAddBps` (uint32).
    pub interest_rate_add_bps: u32,
}

/// The utilization rate in RAY, capped at [`MAX_INTEREST_RATE_RAY`]: the base rate, plus the rate
/// at optimum scaled by usage up to the kink, plus the add-on rate past it, each leg rounded up.
///
/// port of UniPoolPairState._calcInterestRate (UniPoolPairState.sol:618).
///
/// # Errors
///
/// In the source's order: `BPS · grossBorrowed`'s and `maxBorrowable · optimalPointBps`'
/// `Panic(0x11)` (the kink test); past the kink, `rate + variableRateAtOptimum`'s, the two
/// arguments' (`BPS − optimalPointBps` among them) `Panic(0x11)`, `mulDivUp`'s `MulDivFailed` and
/// the sum's `Panic(0x11)`; below it, `variableRateAtOptimum · BPS`'s and `optimalPointBps ·
/// maxBorrowable`'s `Panic(0x11)`, `mulDivUp`'s `MulDivFailed` (a zero `optimalPointBps`) and
/// the sum's `Panic(0x11)`.
pub fn calc_interest_rate(
    gross_borrowed: U256,
    max_borrowable: U256,
    params: &InterestParams,
) -> Result<U256> {
    if max_borrowable.is_zero() {
        // the theoretical rate is infinite: cap
        return Ok(MAX_INTEREST_RATE_RAY);
    }
    // each uintN parameter widens to uint256 before its checked product with the uint256 constant
    let mut rate = fp::mul(word(params.interest_rate_base_bps), BPS_TO_RAY)?;
    let variable_rate_at_optimum = fp::mul(word(params.interest_rate_optimal_bps), BPS_TO_RAY)?;
    let optimal_point_bps = word(params.optimal_point_bps);
    // the exact kink test `usage > optimal`: BPS * grossBorrowed > maxBorrowable *
    // params.optimalPointBps
    if fp::mul(BPS, gross_borrowed)? > fp::mul(max_borrowable, optimal_point_bps)? {
        let variable_rate_add = fp::mul(word(params.interest_rate_add_bps), BPS_TO_RAY)?;
        rate = fp::add(rate, variable_rate_at_optimum)?;
        // round UP: variableRateAdd.mulDivUp(BPS * grossBorrowed - maxBorrowable *
        // params.optimalPointBps, maxBorrowable * (BPS - params.optimalPointBps)), the arguments
        // left to right, every operator checked
        let excess =
            fp::sub(fp::mul(BPS, gross_borrowed)?, fp::mul(max_borrowable, optimal_point_bps)?)?;
        let span = fp::mul(max_borrowable, fp::sub(BPS, optimal_point_bps)?)?;
        rate = fp::add(rate, fp::mul_div_up(variable_rate_add, excess, span)?)?;
    } else {
        // round UP: grossBorrowed.mulDivUp(variableRateAtOptimum * BPS, params.optimalPointBps *
        // maxBorrowable)
        let scaled = fp::mul(variable_rate_at_optimum, BPS)?;
        let span = fp::mul(optimal_point_bps, max_borrowable)?;
        rate = fp::add(rate, fp::mul_div_up(gross_borrowed, scaled, span)?)?;
    }
    // cap: an unbounded rate would shift the tick scale too far or cause mass liquidation
    Ok(fp::min(rate, MAX_INTEREST_RATE_RAY))
}

/// A side's interest multiplier compounded over `elapsed` seconds: RAY without debt, the multiplier
/// itself at `elapsed` 0, [`MAX_INTEREST_MULTIPLIER`] once reached, else `M·(RAY + rate·elapsed/365
/// days)/RAY`, both steps rounded up and capped. `total_borrowed` is the Solidity `uint128`
/// parameter.
///
/// port of UniPoolPairState._calcInterestMultiplier (UniPoolPairState.sol:659).
///
/// # Errors
///
/// [`calc_interest_rate`]'s, then `mulDivUp`'s `MulDivFailed` (`rate · elapsed` past a word), `RAY
/// + scaledInterestRate`'s `Panic(0x11)`, `fullMulDivUp`'s `FullMulDivFailed`.
pub fn calc_interest_multiplier(
    elapsed: U256,
    total_borrowed: U256,
    gross_borrowed: U256,
    max_borrowable: U256,
    params: &InterestParams,
    interest_multiplier: U256,
) -> Result<U256> {
    if total_borrowed.is_zero() {
        return Ok(RAY);
    } else if elapsed.is_zero() {
        return Ok(interest_multiplier);
    } else if interest_multiplier >= MAX_INTEREST_MULTIPLIER {
        // saturate at the domain cap: unbounded compounding overflows the product below
        return Ok(MAX_INTEREST_MULTIPLIER);
    }
    // round UP: _calcInterestRate(grossBorrowed, maxBorrowable, params).mulDivUp(elapsed, 365 days)
    let scaled_interest_rate = fp::mul_div_up(
        calc_interest_rate(gross_borrowed, max_borrowable, params)?,
        elapsed,
        SECONDS_PER_YEAR,
    )?;
    // round UP: interestMultiplier.fullMulDivUp(RAY + scaledInterestRate,
    // RAY).min(MAX_INTEREST_MULTIPLIER)
    let multiplier =
        fp::full_mul_div_up(interest_multiplier, fp::add(RAY, scaled_interest_rate)?, RAY)?;
    Ok(fp::min(multiplier, MAX_INTEREST_MULTIPLIER))
}

/// The literal `365 days` = 31 536 000 seconds (UniPoolPairState.sol:677).
const SECONDS_PER_YEAR: U256 = uint!(31536000_U256);
