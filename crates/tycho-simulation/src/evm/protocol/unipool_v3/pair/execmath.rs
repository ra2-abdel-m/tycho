// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolPairExecMath`'s swap-reached part (pure): the exec bucket's factor model (a normalized
//! share, the resting amount of a bucket, a fill's new remaining factor, the residual a fill keeps)
//! and the slot tag bits. `_fullFactor`, `_memberAccrual`, `_normAccrual`, `_translate`,
//! `_untranslate` and `_memberResting` serve the order exits and are not ported.
//!
//! Ported line by line from `UniPoolPairExecMath.sol`, each function keeping its rounding and its
//! revert (`fullMulDiv`'s and `fullMulDivUp`'s `FullMulDivFailed`); every function returns
//! [`Result`].

use ruint::uint;

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::{self, RAY},
    Result, U256,
};

/// `UniPoolPairExecMath.MIN_ENTRY_FACTOR` (UniPoolPairExecMath.sol:31), `RAY / 1e9`.
pub const MIN_ENTRY_FACTOR: U256 = uint!(1000000000000000000_U256);

/// `UniPoolPairExecMath.RESCALE_FLOOR` (UniPoolPairExecMath.sol:34), `RAY / SCALE_STEP`.
pub const RESCALE_FLOOR: U256 = uint!(1000000000000000000000_U256);

/// `UniPoolPairExecMath.SCALE_STEP` (UniPoolPairExecMath.sol:37).
pub const SCALE_STEP: U256 = uint!(1000000_U256);

/// `UniPoolPairExecMath.SLOT_OPEN` (UniPoolPairExecMath.sol:43): the sub-bucket holds norm at its
/// version.
pub const SLOT_OPEN: u8 = 1;

/// `UniPoolPairExecMath.SLOT_DRAINED` (UniPoolPairExecMath.sol:46).
pub const SLOT_DRAINED: u8 = 2;

/// `UniPoolPairExecMath.SLOT_POT` (UniPoolPairExecMath.sol:49): the slot carries a flip pot.
pub const SLOT_POT: u8 = 4;

/// `UniPoolPairExecMath.SLOT_FRESH` (UniPoolPairExecMath.sol:52): the pot is the slot's whole norm.
pub const SLOT_FRESH: u8 = 8;

/// A quantity joining a bucket whose remaining factor is `entry_factor`, normalized to the full
/// factor: `shares·RAY/entryFactor`, rounded down.
///
/// port of UniPoolPairExecMath._normalize (UniPoolPairExecMath.sol:58).
///
/// # Errors
///
/// `fullMulDiv`'s `FullMulDivFailed`: a zero `entry_factor`, or a quotient past a word.
pub fn normalize(shares: U256, entry_factor: U256) -> Result<U256> {
    // normShares_ = shares.fullMulDiv(RAY, entryFactor)
    fixedpoint::full_mul_div(shares, RAY, entry_factor)
}

/// A bucket's resting quantity: `normShares·remainingFactor/RAY`, rounded down.
///
/// port of UniPoolPairExecMath._bucketResting (UniPoolPairExecMath.sol:117).
///
/// # Errors
///
/// `fullMulDiv`'s `FullMulDivFailed`: a quotient past a word.
pub fn bucket_resting(norm_shares: U256, remaining_factor: U256) -> Result<U256> {
    // resting_ = normShares.fullMulDiv(remainingFactor, RAY)
    fixedpoint::full_mul_div(norm_shares, remaining_factor, RAY)
}

/// A fill of `consume` out of the bucket's `resting`: the post-fill factor and whether the fill
/// consumed the bucket whole (`consume >= resting`, or a factor that floors to zero).
/// `(newRemainingFactor, fullyConsumed)`.
///
/// port of UniPoolPairExecMath._applyFill (UniPoolPairExecMath.sol:143).
///
/// # Errors
///
/// `fullMulDiv`'s `FullMulDivFailed`: a quotient past a word (`resting` is nonzero on that path,
/// `consume` being below it, and the checked `resting - consume` cannot underflow there).
pub fn apply_fill(remaining_factor: U256, resting: U256, consume: U256) -> Result<(U256, bool)> {
    if consume >= resting {
        // fully consumed: the caller bumps the tick version (O(1) mass-close)
        return Ok((U256::ZERO, true));
    }
    // newRemainingFactor_ = remainingFactor.fullMulDiv(resting - consume, resting): round down
    let new_remaining_factor =
        fixedpoint::full_mul_div(remaining_factor, fixedpoint::sub(resting, consume)?, resting)?;
    // a remainder that rounds to a zero factor would be un-claimable: mass-close instead
    let fully_consumed = new_remaining_factor.is_zero();
    Ok((new_remaining_factor, fully_consumed))
}

/// The smallest residual whose floored post-fill factor stays at or above `floor_factor`:
/// `resting·floorFactor/remainingFactor`, rounded up.
///
/// port of UniPoolPairExecMath._residualKeep (UniPoolPairExecMath.sol:168).
///
/// # Errors
///
/// `fullMulDivUp`'s `FullMulDivFailed`: a zero `remaining_factor`, or a quotient (or its ceiling)
/// past a word.
pub fn residual_keep(floor_factor: U256, remaining_factor: U256, resting: U256) -> Result<U256> {
    // keep_ = resting.fullMulDivUp(floorFactor, remainingFactor): round up
    fixedpoint::full_mul_div_up(resting, floor_factor, remaining_factor)
}
