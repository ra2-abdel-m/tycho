// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! solady 0.1.17's branch-free helpers (`FixedPointMathLib.sol`), each ported from its assembly
//! word for word.

use ruint::uint;

use super::evm::{add, and, byte, eq, gt, iszero, lt, mul, or, shl_u, shr, sub, word, xor};
use crate::evm::protocol::unipool_v3::pair::U256;

/// `max(0, x − y)`.
///
/// port of FixedPointMathLib.zeroFloorSub (FixedPointMathLib.sol:657): `z := mul(gt(x, y), sub(x,
/// y))`.
#[must_use]
pub fn zero_floor_sub(x: U256, y: U256) -> U256 {
    mul(gt(x, y), sub(x, y))
}

/// `max(0, x − y)`.
///
/// port of FixedPointMathLib.saturatingSub (FixedPointMathLib.sol:665): `z := mul(gt(x, y), sub(x,
/// y))`.
#[must_use]
pub fn saturating_sub(x: U256, y: U256) -> U256 {
    mul(gt(x, y), sub(x, y))
}

/// `min(2^256 − 1, x + y)`.
///
/// port of FixedPointMathLib.saturatingAdd (FixedPointMathLib.sol:673):
/// `z := or(sub(0, lt(add(x, y), x)), add(x, y))`.
#[must_use]
pub fn saturating_add(x: U256, y: U256) -> U256 {
    or(sub(U256::ZERO, lt(add(x, y), x)), add(x, y))
}

/// `min(2^256 − 1, x · y)`.
///
/// port of FixedPointMathLib.saturatingMul (FixedPointMathLib.sol:681):
/// `z := or(sub(or(iszero(x), eq(div(mul(x, y), x), y)), 1), mul(x, y))`.
#[must_use]
pub fn saturating_mul(x: U256, y: U256) -> U256 {
    let fits = or(iszero(x), eq(super::evm::div(mul(x, y), x), y));
    or(sub(fits, U256::ONE), mul(x, y))
}

/// `|x − y|`.
///
/// port of FixedPointMathLib.dist(uint256,uint256) (FixedPointMathLib.sol:1084):
/// `z := add(xor(sub(0, gt(x, y)), sub(y, x)), gt(x, y))`.
#[must_use]
pub fn dist(x: U256, y: U256) -> U256 {
    add(xor(sub(U256::ZERO, gt(x, y)), sub(y, x)), gt(x, y))
}

/// `|x − y|` of two int256 words, as a uint256.
///
/// port of FixedPointMathLib.dist(int256,int256) (FixedPointMathLib.sol:1092):
/// `z := add(xor(sub(0, sgt(x, y)), sub(y, x)), sgt(x, y))`.
#[must_use]
pub fn sdist(x: U256, y: U256) -> U256 {
    let sg = word(super::evm::sgt(x, y));
    add(xor(sub(U256::ZERO, sg), sub(y, x)), sg)
}

/// The smaller of `x` and `y`.
///
/// port of FixedPointMathLib.min(uint256,uint256) (FixedPointMathLib.sol:1100): `z := xor(x,
/// mul(xor(x, y), lt(y, x)))`.
#[must_use]
pub fn min(x: U256, y: U256) -> U256 {
    xor(x, mul(xor(x, y), lt(y, x)))
}

/// The smaller of the int256 words `x` and `y`.
///
/// port of FixedPointMathLib.min(int256,int256) (FixedPointMathLib.sol:1108):
/// `z := xor(x, mul(xor(x, y), slt(y, x)))`.
#[must_use]
pub fn smin(x: U256, y: U256) -> U256 {
    xor(x, mul(xor(x, y), word(super::evm::slt(y, x))))
}

/// The larger of `x` and `y`.
///
/// port of FixedPointMathLib.max(uint256,uint256) (FixedPointMathLib.sol:1116): `z := xor(x,
/// mul(xor(x, y), gt(y, x)))`.
#[must_use]
pub fn max(x: U256, y: U256) -> U256 {
    xor(x, mul(xor(x, y), gt(y, x)))
}

/// The larger of the int256 words `x` and `y`.
///
/// port of FixedPointMathLib.max(int256,int256) (FixedPointMathLib.sol:1124):
/// `z := xor(x, mul(xor(x, y), sgt(y, x)))`.
#[must_use]
pub fn smax(x: U256, y: U256) -> U256 {
    xor(x, mul(xor(x, y), word(super::evm::sgt(y, x))))
}

const LOG2_DEBRUIJN: U256 = uint!(0x8421084210842108cc6318c6db6d54be_U256);
const LOG2_TABLE: U256 =
    uint!(0x0706060506020504060203020504030106050205030304010505030400000000_U256);

/// The index of `x`'s most significant bit, 0 for `x == 0`.
///
/// port of FixedPointMathLib.log2 (FixedPointMathLib.sol:914), its de Bruijn lookup word for word.
#[must_use]
pub fn log2(x: U256) -> U256 {
    let mut r = shl_u(7, lt(uint!(0xffffffffffffffffffffffffffffffff_U256), x));
    r = or(r, shl_u(6, lt(uint!(0xffffffffffffffff_U256), shr(r, x))));
    r = or(r, shl_u(5, lt(uint!(0xffffffff_U256), shr(r, x))));
    r = or(r, shl_u(4, lt(uint!(0xffff_U256), shr(r, x))));
    r = or(r, shl_u(3, lt(uint!(0xff_U256), shr(r, x))));
    or(r, byte(and(uint!(0x1f_U256), shr(shr(r, x), LOG2_DEBRUIJN)), LOG2_TABLE))
}

/// [`log2`] as a machine integer (it is at most 255).
#[must_use]
pub fn log2_u(x: U256) -> u64 {
    let [low, ..] = log2(x).into_limbs();
    low
}
