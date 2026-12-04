// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! UniPool V3's tick grid math (pure): `TickMath` (price ↔ tick on a pair's grid, `price =
//! e^(tick·lnBase)`), the interest-adjusted price → tick and the tick id of `UniPoolPairTicks`, and
//! the inverted tick ↔ bitmap index map of `UniPoolPairUtils`. It reads no pair storage: the grid
//! is a value, the state's [`TickGrid`] (the packed `TickGrid` word unpacked).
//!
//! Ported line by line from `TickMath.sol`, `UniPoolPairTicks.sol` and `UniPoolPairUtils.sol`, each
//! function named with its source as `port of Library.function (File.sol:line)`. A Solidity `int24`
//! is an `i32` holding an int24 value (the state's ticks, and a [`TickGrid`]'s, are int24:
//! [`unpack`] sign-extends them from 24 bits); an `int24` operation is checked against the int24
//! range (`Panic(0x11)` outside it), as Solidity 0.8 checks it; an `int256` is the two's-complement
//! [`U256`] word ([`crate::evm::protocol::unipool_v3::pair::fixedpoint`]'s signed operators).
//! [`tick_from_index`] takes the source's `uint256` index. Every function returns [`Result`], the
//! ones that cannot revert always `Ok`.

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::{self, evm},
    revert::PANIC_OVERFLOW,
    Result, Revert, TickGrid, U256,
};

/// `TickMath.MAX_PRICE` (TickMath.sol:36), the highest price of every grid.
pub const MAX_PRICE: U256 = ruint::uint!(
    57815022151131386756303782211187007940748075867886491464141064982387492939866_U256
);

/// `TickMath.PRICE_DIVISOR` (TickMath.sol:33), `FixedPointMathLib.WAD`: the assembly's literal
/// `1000000000000000000`.
const PRICE_DIVISOR: U256 = fixedpoint::WAD;

/// `0x807fff` (UniPoolPairUtils.sol:193, :202): the tick ↔ bitmap index map's offset.
const INDEX_OFFSET: u64 = 0x80_7fff;

/// `0xffffff` (UniPoolPairUtils.sol:193): the 24-bit mask of a bitmap index.
const INDEX_MASK: u64 = 0xff_ffff;

/// `type(int24).min` and `type(int24).max`, the range an int24 operation is checked against.
const INT24_MIN: i64 = -(1 << 23);
const INT24_MAX: i64 = (1 << 23) - 1;

/// The int256 word of an `int24` (any `i32`): its two's complement sign-extended to 256 bits, as
/// Solidity widens an `int24` to `int256` (`tick * lnBase`, TickMath.sol:188) and as the EVM holds
/// an int24 on the stack.
fn int256(t: i32) -> U256 {
    let magnitude = U256::from(t.unsigned_abs());
    if t < 0 {
        magnitude.wrapping_neg()
    } else {
        magnitude
    }
}

/// The int24 a word's low 24 bits hold, sign-extended (`signextend(2, ·)`; an explicit `int24(x)`
/// of an `int256`, which keeps the low 24 bits).
fn sext24(low: u64) -> i32 {
    let bits = u32::try_from(low & INDEX_MASK).unwrap_or_default();
    bits.wrapping_shl(8)
        .cast_signed()
        .wrapping_shr(8)
}

/// The low 64 bits of a word.
fn low64(w: U256) -> u64 {
    let [l0, ..] = w.into_limbs();
    l0
}

/// An int24 result, or `Panic(0x11)` outside the int24 range.
fn int24(r: i64) -> Result<i32> {
    if (INT24_MIN..=INT24_MAX).contains(&r) {
        i32::try_from(r).map_err(|_| Revert::Panic(PANIC_OVERFLOW))
    } else {
        Err(Revert::Panic(PANIC_OVERFLOW))
    }
}

/// Solidity's checked int24 `a + b`.
fn add24(a: i32, b: i32) -> Result<i32> {
    int24(i64::from(a).wrapping_add(i64::from(b)))
}

/// Solidity's checked int24 `a - b`.
fn sub24(a: i32, b: i32) -> Result<i32> {
    int24(i64::from(a).wrapping_sub(i64::from(b)))
}

/// The grid a packed `TickGrid` word holds, read as `TickMath`'s getters read it: `lnBase` its low
/// 64 bits (`and(grid, 0xffffffffffffffff)`, `_lnBase` TickMath.sol:123), `minTick` `signextend(2,
/// shr(64, grid))` (`_minTick` :132), `maxTick` `signextend(2, shr(88, grid))` (`_maxTick` :141),
/// `rangeSize` the `uint16` return of `shr(112, grid)` (`_rangeSize` :150, its low 16 bits).
///
/// # Errors
///
/// None: always `Ok`.
pub fn unpack(word: U256) -> Result<TickGrid> {
    Ok(TickGrid {
        ln_base: low64(word),
        min_tick: sext24(low64(evm::shr_u(64, word))),
        max_tick: sext24(low64(evm::shr_u(88, word))),
        range_size: u16::try_from(low64(evm::shr_u(112, word)) & 0xffff).unwrap_or_default(),
    })
}

/// The grid's lowest tick.
///
/// port of TickMath._minTick (TickMath.sol:129): `signextend(2, shr(64, grid))`, which [`TickGrid`]
/// holds unpacked ([`unpack`]).
///
/// # Errors
///
/// None: always `Ok`.
pub fn min_tick(grid: TickGrid) -> Result<i32> {
    Ok(grid.min_tick)
}

/// The grid's highest tick.
///
/// port of TickMath._maxTick (TickMath.sol:138): `signextend(2, shr(88, grid))`, held unpacked.
///
/// # Errors
///
/// None: always `Ok`.
pub fn max_tick(grid: TickGrid) -> Result<i32> {
    Ok(grid.max_tick)
}

/// The grid's lowest price, `PRICE_DIVISOR / lnBase` (the assembly's `div`: 0 for `lnBase` 0).
///
/// port of TickMath._minPrice (TickMath.sol:156): `div(1000000000000000000, and(grid,
/// 0xffffffffffffffff))`.
///
/// # Errors
///
/// None: always `Ok`.
pub fn min_price(grid: TickGrid) -> Result<U256> {
    Ok(evm::div(PRICE_DIVISOR, U256::from(grid.ln_base)))
}

/// `e^(tick·lnBase)` (WAD), `tick` an int24.
///
/// port of TickMath._calcPriceAtTick (TickMath.sol:177).
///
/// # Errors
///
/// `TickMathInvalidTick` outside `[minTick, maxTick]`; the checked int256 product's `Panic(0x11)`;
/// `expWad`'s `ExpOverflow`.
pub fn price_at_tick(tick: i32, grid: TickGrid) -> Result<U256> {
    // outside := or(sgt(tick, maxTick), slt(tick, minTick)); lnBase := and(grid,
    // 0xffffffffffffffff)
    let outside = tick > grid.max_tick || tick < grid.min_tick;
    let ln_base = U256::from(grid.ln_base);
    if outside {
        return Err(Revert::TickMathInvalidTick);
    }
    // price_ = uint256(FixedPointMathLib.expWad(tick * lnBase)): the int24 widened to int256, a
    // checked product
    fixedpoint::exp_wad(fixedpoint::smul(int256(tick), ln_base)?)
}

/// The tick of a price, `ln(price)/lnBase` rounded up when `round_up` (`TickMath.Rounding.Up`,
/// ordinal 0) and down otherwise (`Rounding.Down`, ordinal 1), within `[minTick, maxTick]`.
///
/// port of TickMath._calcTickAtPrice (TickMath.sol:196).
///
/// # Errors
///
/// `TickMathInvalidPrice` outside `[minPrice, MAX_PRICE]`; `lnWad`'s `LnWadUndefined`; the checked
/// signed division's `Panic(0x12)` (a zero `lnBase`, on a non-negative `ln`) or `divUp`'s
/// `DivFailed` (on a negative one); the checked negations', products' and int24 steps'
/// `Panic(0x11)`; `expWad`'s `ExpOverflow`.
pub fn tick_at_price(price: U256, round_up: bool, grid: TickGrid) -> Result<i32> {
    // lnBase (bits 0-63), minTick (bits 64-87), maxTick (bits 88-111); minPrice := div(1e18,
    // lnBase)
    let ln_base = U256::from(grid.ln_base);
    let (min_tick, max_tick) = (grid.min_tick, grid.max_tick);
    let min_price = evm::div(PRICE_DIVISOR, ln_base);
    if price < min_price || price > MAX_PRICE {
        return Err(Revert::TickMathInvalidPrice);
    }

    // int256 ln = FixedPointMathLib.lnWad(int256(price)): price <= MAX_PRICE < 2^255, the same word
    let ln = fixedpoint::ln_wad(price)?;

    // the initial floor estimate (the largest tick whose price is at most `price`)
    let mut tick = if !evm::is_neg(ln) {
        // int256 estimate = ln / lnBase: checked, truncating toward zero (the floor on this branch)
        let estimate = fixedpoint::sdiv(ln, ln_base)?;
        // tick_ = estimate > maxTick ? maxTick : int24(estimate)
        if evm::sgt(estimate, int256(max_tick)) {
            max_tick
        } else {
            sext24(low64(estimate))
        }
    } else {
        // int256 estimate = -int256(FixedPointMathLib.divUp(uint256(-ln), uint256(lnBase)))
        let q = fixedpoint::div_up(fixedpoint::neg(ln)?, ln_base)?;
        let estimate = fixedpoint::neg(q)?;
        // tick_ = estimate < minTick ? minTick : int24(estimate)
        if evm::slt(estimate, int256(min_tick)) {
            min_tick
        } else {
            sext24(low64(estimate))
        }
    };

    // lnWad's imprecision can leave the estimate one tick off either way: the neighbours' prices
    // settle it
    let mut price_at_tick = exp_at(tick, ln_base)?;
    if price_at_tick > price {
        if tick > min_tick {
            tick = sub24(tick, 1)?;
            if !round_up {
                return Ok(tick);
            }
            price_at_tick = exp_at(tick, ln_base)?;
            if price_at_tick < price {
                tick = add24(tick, 1)?;
            }
        }
        return Ok(tick);
    }

    // the highest tick is never stepped past: a price at or above its price saturates there
    if tick == max_tick {
        return Ok(tick);
    }
    let next_price = exp_at(add24(tick, 1)?, ln_base)?;
    if next_price <= price {
        tick = add24(tick, 1)?;
        if tick == max_tick {
            return Ok(tick);
        }
        price_at_tick = next_price;
    }

    if round_up && price_at_tick < price {
        tick = add24(tick, 1)?;
    }
    Ok(tick)
}

/// `e^(tick·lnBase)`, unchecked against the grid's bounds: `tick` an int24 widened to int256,
/// `lnBase` its word.
///
/// port of TickMath._expAt (TickMath.sol:267).
fn exp_at(tick: i32, ln_base: U256) -> Result<U256> {
    // price_ = uint256(FixedPointMathLib.expWad(tick * lnBase)): a checked int256 product
    fixedpoint::exp_wad(fixedpoint::smul(int256(tick), ln_base)?)
}

/// The tick of a liquidation price on a loan side whose interest multiplier is
/// `interest_multiplier`: `maxTick` above `MAX_PRICE·RAY/M`, `minTick − 1` below the grid's lowest
/// price once scaled back by `M`, else `TickMath`'s tick of `price·M/RAY` (rounded up when
/// `round_up`). `yield_accumulator` is unused, as on chain (UniPoolPairTicks.sol:96).
///
/// port of UniPoolPairTicks._calcTickAtPrice (UniPoolPairTicks.sol:89).
///
/// # Errors
///
/// `fullMulDiv`'s and `fullMulDivUp`'s `FullMulDivFailed` (a zero multiplier among them); the
/// checked int24 step's `Panic(0x11)`; [`tick_at_price`]'s.
pub fn tick_at_price_adjusted(
    price: U256,
    interest_multiplier: U256,
    yield_accumulator: U256,
    round_up: bool,
    grid: TickGrid,
) -> Result<i32> {
    let _ = yield_accumulator;
    // if (price > TickMath.MAX_PRICE.fullMulDiv(RAY, interestMultiplier)) return
    // TickMath._maxTick(grid)
    if price > fixedpoint::full_mul_div(MAX_PRICE, fixedpoint::RAY, interest_multiplier)? {
        return max_tick(grid);
    }
    // the price scaled back up by M, rounded as the tick will be
    let unadjusted_price = if round_up {
        fixedpoint::full_mul_div_up(price, interest_multiplier, fixedpoint::RAY)?
    } else {
        fixedpoint::full_mul_div(price, interest_multiplier, fixedpoint::RAY)?
    };
    // if (unadjustedPrice < TickMath._minPrice(grid)) return TickMath._minTick(grid) - 1: a checked
    // int24 step
    if unadjusted_price < min_price(grid)? {
        return sub24(min_tick(grid)?, 1);
    }
    tick_at_price(unadjusted_price, round_up, grid)
}

/// The `TickId` keying a tick's bucket at a version, `or(shl(232, tickNumber), tickVersion)`: the
/// tick's 24-bit two's complement over the version (a `uint232`, the ABI refusing a wider one
/// before the function runs).
///
/// port of UniPoolPairTicks._calcTickId (UniPoolPairTicks.sol:167).
///
/// # Errors
///
/// None: always `Ok`.
pub fn tick_id(tick_number: i32, tick_version: U256) -> Result<U256> {
    Ok(evm::or(evm::shl_u(232, int256(tick_number)), tick_version))
}

/// A tick's index in a `UniPoolBitmap`, range-inverted: `and(sub(0x807fff, tick), 0xffffff)`, so a
/// rising walk of ticks runs down the indices (strictly decreasing on `[-8 355 840, 8 388 607]`,
/// wrapping below it).
///
/// port of UniPoolPairUtils._calcBitmapIndex (UniPoolPairUtils.sol:190). The mask keeps the low 24
/// bits of the 256-bit difference, which the 64-bit one holds alike (2^24 divides 2^64).
///
/// # Errors
///
/// None: always `Ok`.
pub fn bitmap_index(tick: i32) -> Result<u64> {
    let t = i64::from(tick).cast_unsigned();
    Ok(INDEX_OFFSET.wrapping_sub(t) & INDEX_MASK)
}

/// The tick of a bitmap index, [`bitmap_index`]'s inverse: `sub(0x807fff, bitmapIndex)` assigned to
/// the `int24` returned, which every use cleans to its low 24 bits sign-extended.
///
/// port of UniPoolPairUtils._calcTickFromIndex (UniPoolPairUtils.sol:200). Only the index's low 24
/// bits reach the result, which its low 64 bits hold.
///
/// # Errors
///
/// None: always `Ok`.
pub fn tick_from_index(bitmap_index: U256) -> Result<i32> {
    Ok(sext24(INDEX_OFFSET.wrapping_sub(low64(bitmap_index))))
}
