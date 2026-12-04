// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! solady 0.1.17's `FixedPointMathLib`, the functions ruint has too.

use super::super::U256;

/// `FixedPointMathLib.zeroFloorSub`: `max(0, x − y)`.
pub fn zero_floor_sub(x: U256, y: U256) -> U256 {
    x.saturating_sub(y)
}

/// `FixedPointMathLib.saturatingAdd`.
pub fn saturating_add(x: U256, y: U256) -> U256 {
    x.saturating_add(y)
}

/// `FixedPointMathLib.saturatingMul`.
pub fn saturating_mul(x: U256, y: U256) -> U256 {
    x.saturating_mul(y)
}

/// `FixedPointMathLib.dist`: `|x − y|`.
pub fn dist(x: U256, y: U256) -> U256 {
    x.abs_diff(y)
}

/// `FixedPointMathLib.min`.
pub fn min(x: U256, y: U256) -> U256 {
    x.min(y)
}

/// `FixedPointMathLib.max`.
pub fn max(x: U256, y: U256) -> U256 {
    x.max(y)
}

/// `FixedPointMathLib.log2`: the index of the most significant bit, 0 for 0.
pub fn log2(x: U256) -> U256 {
    U256::from(x.bit_len().saturating_sub(1))
}
