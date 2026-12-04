// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The exact port of the arithmetic the UniPool v3 swap path calls outside its own libraries:
//! solady 0.1.17's `FixedPointMathLib` and `SafeCastLib`, the pair's `MathUtils`, Solidity 0.8's
//! checked operators, and the EVM's word operators the assembly blocks use. Every function returns,
//! rounds and reverts as its Solidity counterpart does, to the wei and to the error
//! (`FullMulDivFailed`, `MulDivFailed`, `DivFailed`, `ExpOverflow`, `LnWadUndefined`,
//! `SafeCastLib`'s `Overflow`, `Panic(0x11)`, `Panic(0x12)`).
//!
//! The surface, each against its source at solady 0.1.17's `src/utils/` and `MathUtils.sol`:
//!
//! | Rust | Solidity |
//! | --- | --- |
//! | [`full_mul_div`], [`full_mul_div_up`], [`full_mul_div_unchecked`] | `FixedPointMathLib.fullMulDiv`/`fullMulDivUp`/`fullMulDivUnchecked` (:455, :548, :517) |
//! | [`mul_div`], [`mul_div_up`], [`div_up`] | `FixedPointMathLib.mulDiv`/`mulDivUp`/`divUp` (:595, :610, :645) |
//! | [`zero_floor_sub`], [`saturating_add`], [`saturating_sub`], [`saturating_mul`] | `FixedPointMathLib` (:657-:681) |
//! | [`sqrt`], [`sqrt_wad`], [`cbrt`], [`cbrt_wad`], [`log2`] | `FixedPointMathLib` (:775, :857, :833, :872, :914) |
//! | [`exp_wad`], [`ln_wad`] | `FixedPointMathLib.expWad`/`lnWad` (:207, :277), int256 as two's-complement words |
//! | [`min`], [`max`], [`dist`], [`smin`], [`smax`], [`sdist`] | `FixedPointMathLib.min`/`max`/`dist` (:1084-:1124), unsigned and signed |
//! | [`to_uint128`] … [`to_int256`], [`to_int128`], [`to_uint256`] | `SafeCastLib` (`Overflow()`) |
//! | [`math_full_mul_div`], [`mul_div_checked`], [`mul_div_unchecked`], [`raw_sub128`] | `MathUtils` (:17, :26, :35, :43) |
//! | [`add`], [`sub`], [`mul`], [`div`], [`rem`] (and `_u` forms) | Solidity 0.8 checked uint256 operators |
//! | [`sadd`], [`ssub`], [`smul`], [`sdiv`], [`neg`] | the same on int256 words |
//! | [`evm`] | the EVM opcodes of assembly blocks and `unchecked` code |

mod basic;
mod checked;
pub mod evm;
mod exp;
mod muldiv;
mod roots;
mod safecast;
mod units;

pub use basic::{
    dist, log2, log2_u, max, min, saturating_add, saturating_mul, saturating_sub, sdist, smax,
    smin, zero_floor_sub,
};
pub use checked::{
    add, add_u, div, div_u, full_mul, mul, mul_u, neg, rem, sadd, sdiv, sdiv_raw, sgt, slt, smul,
    ssub, sub, sub_u,
};
pub use exp::{exp_wad, ln_wad};
pub use muldiv::{
    div_up, full_mul_div, full_mul_div_unchecked, full_mul_div_up, math_full_mul_div, mul_div,
    mul_div_checked, mul_div_unchecked, mul_div_up, raw_sub128,
};
pub use roots::{cbrt, cbrt_wad, sqrt, sqrt_wad};
pub use safecast::{
    to_int128, to_int256, to_uint128, to_uint16, to_uint24, to_uint256, to_uint40, to_uint64,
};
pub use units::*;
