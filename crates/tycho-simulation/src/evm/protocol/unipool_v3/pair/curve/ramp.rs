// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The pure core of `UniPoolPairRamp.sol`: the storage reads become parameters (the ramp's methods
//! of [`crate::evm::protocol::unipool_v3::pair::Call`] feed them from the state), the arithmetic is
//! the source's, checked.

use super::{
    cryptoswap::try_get_d,
    types::{Checkpoint, CommittedReserves, Ramp, MAX_X, MIN_X},
};
use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::{self as fp, WAD},
    Result, U256,
};

/// `UniPoolPairRamp.CHECKPOINT_UNSOLVED` (UniPoolPairRamp.sol:39): the `invariantDGamma` bit that
/// flags a checkpoint as not a cold solve of the committed reserves.
pub const CHECKPOINT_UNSOLVED: u64 = 1 << 63;

/// The `(ann, gamma)` at timestamp `now`, linearly interpolated mid-ramp (Curve `_A_gamma()`).
///
/// port of UniPoolPairRamp._currentAGamma (UniPoolPairRamp.sol:45), `block.timestamp = now`.
pub fn current_a_gamma(r: &Ramp, now: u64) -> Result<(U256, U256)> {
    let future_ann = U256::from(r.future_ann);
    let future_gamma = U256::from(r.future_gamma);
    let t1 = U256::from(r.future_time);
    let now = U256::from(now);
    // if (block.timestamp < t1) … else (futureAnn, futureGamma)
    if now >= t1 {
        return Ok((future_ann, future_gamma));
    }
    let initial_ann = U256::from(r.initial_ann);
    let initial_gamma = U256::from(r.initial_gamma);
    let t0 = U256::from(r.initial_time);
    // totalTime = t1 - s.initialAGammaTime; elapsed = block.timestamp - s.initialAGammaTime
    let total_time = fp::sub(t1, t0)?;
    let elapsed = fp::sub(now, t0)?;
    let ann = interpolate(initial_ann, future_ann, elapsed, total_time)?;
    let gamma = interpolate(initial_gamma, future_gamma, elapsed, total_time)?;
    Ok((ann, gamma))
}

/// `future > initial ? initial + (future - initial) * elapsed / totalTime : initial - (initial -
/// future) * elapsed / totalTime`.
#[inline]
fn interpolate(initial: U256, future: U256, elapsed: U256, total_time: U256) -> Result<U256> {
    if future > initial {
        return fp::add(initial, fp::div(fp::mul(fp::sub(future, initial)?, elapsed)?, total_time)?);
    }
    fp::sub(initial, fp::div(fp::mul(fp::sub(initial, future)?, elapsed)?, total_time)?)
}

/// The current `(ann, gamma, D)`: the checkpoint while its stamp matches (or it is zero), else a
/// re-solve of the committed reserves, else (drained or degenerate) the checkpoint kept.
///
/// port of UniPoolPairRamp.currentAGammaAndD (UniPoolPairRamp.sol:72), its storage reads passed in.
pub fn current_a_gamma_and_d(
    r: &Ramp,
    now: u64,
    c: &Checkpoint,
    res: &CommittedReserves,
) -> Result<(U256, U256, U256)> {
    let (ann, gamma) = current_a_gamma(r, now)?;
    let mut d = c.d;
    // if (d_ == 0 || (ann_ == s.invariantDAnn && gamma_ == (s.invariantDGamma &
    // ~CHECKPOINT_UNSOLVED)))
    if d.is_zero() ||
        (ann == U256::from(c.ann) && gamma == U256::from(c.gamma & !CHECKPOINT_UNSOLVED))
    {
        return Ok((ann, gamma, d));
    }
    // value0 = uint256(s.token0.pricingReserve) * s.precision0
    let value0 = fp::mul(res.reserve0, U256::from(res.precision0))?;
    // value1 = (uint256(s.token1.pricingReserve) * s.precision1).fullMulDiv(s.priceScale, WAD)
    let value1 =
        fp::full_mul_div(fp::mul(res.reserve1, U256::from(res.precision1))?, res.price_scale, WAD)?;
    let hi = fp::max(value0, value1);
    if hi < MIN_X || hi > MAX_X {
        return Ok((ann, gamma, d));
    }
    let (d_solved, ok) = try_get_d(ann, gamma, value0, value1)?;
    if ok {
        d = d_solved;
    }
    Ok((ann, gamma, d))
}

/// The checkpoint when it is a cold solve of the committed reserves under `(ann, gamma)`, else
/// zero: a flagged stamp never matches (gamma is below 2^63).
///
/// port of UniPoolPairRamp._solvedCheckpoint (UniPoolPairRamp.sol:147).
#[must_use]
pub fn solved_checkpoint(c: &Checkpoint, ann: U256, gamma: U256) -> U256 {
    if ann == U256::from(c.ann) && gamma == U256::from(c.gamma) {
        c.d
    } else {
        U256::ZERO
    }
}
