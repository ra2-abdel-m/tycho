// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The lending ticks of `UniPoolPairPriceEma`: each loan side's borrower-favoring lending price and
//! its tick, off one solve of the committed or projected reserves. The band, the spot and the
//! solves they read are in [`crate::evm::protocol::unipool_v3::pair::price_ema`]; `_lendingPrice`
//! (UniPoolPairPriceEma.sol:984) serves the borrow and order doors, reached by no swap, and is not
//! ported.
//!
//! Ported line by line from `UniPoolPairPriceEma.sol`, with the private `_lendingTicks` (:828, here
//! `Call::lending_ticks_of`) and `_lendingTick` (:854): no `unchecked` block, every operator
//! checked. A lending tick is an `int24` (`i32`): [`INT24_MIN`] for a side not priced.

use crate::evm::protocol::unipool_v3::pair::{
    curve::Priceability,
    fixedpoint::{self as fp, RAY, WAD},
    price_ema::{spot_of, CurveSolve},
    tickmath, Call, Result, TickGrid, U256,
};

/// `type(int24).max`: a side's `lowestTick` while it has no loan (UniPoolPairState._hasLoans,
/// UniPoolPairState.sol:720), and `_findLowestTick`'s answer when no tick is populated (:709).
pub const INT24_MAX: i32 = (1 << 23) - 1;

/// `type(int24).min`: the lending tick of a side not priced (UniPoolPairPriceEma._lendingTicks,
/// UniPoolPairPriceEma.sol:835).
pub const INT24_MIN: i32 = -(1 << 23);

/// The loan's lending price (WAD): the conservative pick of a band anchor against the live spot,
/// its WAD reciprocal rounded up for a token0 loan (`2^256 − 1` on a zero pick).
///
/// port of UniPoolPairPriceEma._lendingPriceCore (UniPoolPairPriceEma.sol:207).
///
/// # Errors
///
/// None reachable: the reciprocal's `fullMulDivUp` of `WAD · WAD` by a nonzero pick fits a word.
pub fn lending_price_core(
    live_spot: U256,
    price_buy: U256,
    price_sell: U256,
    is_token0_borrowed: bool,
    favor_borrower: bool,
) -> Result<U256> {
    // spot = (isToken0Borrowed != favorBorrower) ? min(priceSell, liveSpot) : max(priceBuy,
    // liveSpot)
    let spot = if is_token0_borrowed != favor_borrower {
        fp::min(price_sell, live_spot)
    } else {
        fp::max(price_buy, live_spot)
    };
    // price_ = isToken0Borrowed ? (spot == 0 ? type(uint256).max : WAD.fullMulDivUp(WAD, spot)) :
    // spot
    if is_token0_borrowed {
        if spot.is_zero() {
            return Ok(U256::MAX);
        }
        return fp::full_mul_div_up(WAD, WAD, spot);
    }
    Ok(spot)
}

/// [`lending_price_core`] with the band edge the pick would choose as its live spot: the price of
/// reserves the curve cannot price.
///
/// port of UniPoolPairPriceEma._bandOnlyLendingPrice (UniPoolPairPriceEma.sol:232).
///
/// # Errors
///
/// [`lending_price_core`]'s.
pub fn band_only_lending_price(
    price_buy: U256,
    price_sell: U256,
    is_token0_borrowed: bool,
    favor_borrower: bool,
) -> Result<U256> {
    // bandEdge = (isToken0Borrowed != favorBorrower) ? priceSell : priceBuy
    let band_edge = if is_token0_borrowed != favor_borrower { price_sell } else { price_buy };
    lending_price_core(band_edge, price_buy, price_sell, is_token0_borrowed, favor_borrower)
}

/// One side's lending tick: the tick of its borrower-favoring lending price (the band alone unless
/// `Priced`), net of its interest multiplier, rounded down.
///
/// port of UniPoolPairPriceEma._lendingTick (UniPoolPairPriceEma.sol:854).
fn lending_tick(
    is_token0: bool,
    status: Priceability,
    live_spot: U256,
    price_buy: U256,
    price_sell: U256,
    multiplier: U256,
    grid: TickGrid,
) -> Result<i32> {
    let lending_price = if status == Priceability::Priced {
        lending_price_core(live_spot, price_buy, price_sell, is_token0, true)?
    } else {
        band_only_lending_price(price_buy, price_sell, is_token0, true)?
    };
    // round down: tick_ = Ticks._calcTickAtPrice(lendingPrice, multiplier, RAY, false, grid)
    tickmath::tick_at_price_adjusted(lending_price, multiplier, RAY, false, grid)
}

impl Call<'_> {
    /// Solves the committed reserves into the spot cache (a cache holding them is kept), then
    /// prices each requested side's lending tick off that solve: `(status, tick0, tick1)`. A zero
    /// multiplier skips its side.
    ///
    /// port of UniPoolPairPriceEma.cacheCommittedLendingTicks (UniPoolPairPriceEma.sol:519).
    ///
    /// # Errors
    ///
    /// The ramp's, the solve's and the spot's reverts; [`Call::preview_band_and_grid`]'s; the
    /// tick's.
    pub fn cache_committed_lending_ticks(
        &mut self,
        multiplier0: U256,
        multiplier1: U256,
    ) -> Result<(Priceability, i32, i32)> {
        let c = self.curve_from_storage()?;
        let (status, _, live_spot_wad) = self.solve_committed_cached(&c)?;
        let (status, live_spot) = spot_of(status, live_spot_wad, c.price_scale, true)?;
        let (tick0, tick1) = self.lending_ticks_of(status, live_spot, multiplier0, multiplier1)?;
        Ok((status, tick0, tick1))
    }

    /// Each requested side's lending tick at the given pricing reserves (the ABI's `uint128`s,
    /// committed or projected), off one raw solve served from the spot cache when it holds that
    /// state: `(status, tick0, tick1, solve)`, the solve's key set only when it ran cold.
    ///
    /// port of UniPoolPairPriceEma.lendingTicks (UniPoolPairPriceEma.sol:544).
    ///
    /// # Errors
    ///
    /// [`Call::projected_solve`]'s; the spot's; [`Call::preview_band_and_grid`]'s; the tick's.
    pub fn lending_ticks(
        &self,
        reserve0: u128,
        reserve1: u128,
        multiplier0: U256,
        multiplier1: U256,
    ) -> Result<(Priceability, i32, i32, CurveSolve)> {
        // the given reserves, NOT storage: they may be a projection
        let solve = self.projected_solve(reserve0, reserve1)?;
        let (status, live_spot) =
            spot_of(solve.status, solve.live_spot_wad, self.s.pair.price_scale, true)?;
        let (tick0, tick1) = self.lending_ticks_of(status, live_spot, multiplier0, multiplier1)?;
        Ok((status, tick0, tick1, solve))
    }

    /// Each requested side's lending tick off a solve's classification, at the band `updateState`
    /// leaves at this block: [`INT24_MIN`] for a skipped side, both on `OutOfRatio`.
    ///
    /// port of UniPoolPairPriceEma._lendingTicks (UniPoolPairPriceEma.sol:828).
    fn lending_ticks_of(
        &self,
        status: Priceability,
        live_spot: U256,
        multiplier0: U256,
        multiplier1: U256,
    ) -> Result<(i32, i32)> {
        let (mut tick0, mut tick1) = (INT24_MIN, INT24_MIN);
        // a drained curve carries an orientation, not a price
        if status == Priceability::OutOfRatio {
            return Ok((tick0, tick1));
        }
        let (price_buy, price_sell, grid) = self.preview_band_and_grid()?;
        if !multiplier0.is_zero() {
            tick0 =
                lending_tick(true, status, live_spot, price_buy, price_sell, multiplier0, grid)?;
        }
        if !multiplier1.is_zero() {
            tick1 =
                lending_tick(false, status, live_spot, price_buy, price_sell, multiplier1, grid)?;
        }
        Ok((tick0, tick1))
    }
}
