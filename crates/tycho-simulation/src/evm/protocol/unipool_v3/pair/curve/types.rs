// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The curve's types and safe domain (`CryptoSwapConstants.sol`, `CryptoSwapMath.CurveState`,
//! `UniPoolPairEffectiveState.Bracket`, `UniPoolPairPriceEma.Priceability`, the ramp window and
//! checkpoint).

use ruint::uint;
use serde::{Deserialize, Serialize};

use crate::evm::protocol::unipool_v3::pair::U256;

/// The factor A is pre-multiplied by: `ann = A·4·A_MULTIPLIER` (CryptoSwapConstants.sol:11).
pub const A_MULTIPLIER: U256 = uint!(10000_U256);
/// The minimum `ann`, `4·A_MULTIPLIER/10` (CryptoSwapConstants.sol:14).
pub const MIN_A: U256 = uint!(4000_U256);
/// The maximum `ann`, `4·A_MULTIPLIER·10_000` (CryptoSwapConstants.sol:16).
pub const MAX_A: U256 = uint!(400000000_U256);
/// The minimum gamma, 1e10 (CryptoSwapConstants.sol:19).
pub const MIN_GAMMA: U256 = uint!(10000000000_U256);
/// The gamma above which `get_y`'s drift limit tightens, 2e16 (CryptoSwapConstants.sol:21).
pub const MAX_GAMMA_SMALL: U256 = uint!(20000000000000000_U256);
/// The maximum gamma, 2e17 (CryptoSwapConstants.sol:23).
pub const MAX_GAMMA: U256 = uint!(200000000000000000_U256);
/// The minimum invariant, 1e17 (CryptoSwapConstants.sol:26).
pub const MIN_D: U256 = uint!(100000000000000000_U256);
/// The maximum invariant, 1e33 (CryptoSwapConstants.sol:28).
pub const MAX_D: U256 = uint!(1000000000000000000000000000000000_U256);
/// The minimum largest balance, 1e9 (CryptoSwapConstants.sol:30).
pub const MIN_X: U256 = uint!(1000000000_U256);
/// The maximum largest balance, 1e33 (CryptoSwapConstants.sol:32).
pub const MAX_X: U256 = uint!(1000000000000000000000000000000000_U256);
/// The minimum balance ratio `x_small·WAD/x_large`, 1e14 (CryptoSwapConstants.sol:34).
pub const MIN_X_RATIO: U256 = uint!(100000000000000_U256);
/// The maximum dynamic-fee `fee_gamma`, 1e18 (CryptoSwapConstants.sol:39).
pub const MAX_FEE_GAMMA: U256 = uint!(1000000000000000000_U256);
/// The Newton iteration cap of every cold solve (CryptoSwapConstants.sol:42).
pub const MAX_ITER: usize = 255;
/// The iteration cap of a warm-seeded attempt (CryptoSwapConstants.sol:45).
pub const SEEDED_MAX_ITER: usize = 16;

/// `CryptoSwapMath.CurveState` (CryptoSwapMath.sol:72): a 2-coin curve in raw token units plus its
/// parameters. `d` is the cached invariant; the legs that must price on a fresh one re-solve it.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct State {
    /// `A·4·A_MULTIPLIER`.
    pub ann: U256,
    /// Gamma (WAD).
    pub gamma: U256,
    /// Coin 0 per coin 1 (WAD).
    pub price_scale: U256,
    /// The cached invariant (WAD value unit).
    pub d: U256,
    /// `10^(18 − decimals0)`.
    pub precision0: U256,
    /// `10^(18 − decimals1)`.
    pub precision1: U256,
    /// Raw reserve of coin 0.
    pub reserve0: U256,
    /// Raw reserve of coin 1.
    pub reserve1: U256,
}

/// `UniPoolPairEffectiveState.Bracket` (UniPoolPairEffectiveState.sol:98): the reconstruction
/// root-find's moving `[lo, hi]` on `x0`, with its endpoint prices, secant weights and `get_y`
/// seeds.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Bracket {
    /// The bracket floor (value-unit `x0`).
    pub lo: U256,
    /// The bracket ceiling (value-unit `x0`).
    pub hi: U256,
    /// `get_p(lo)`.
    pub p_lo: U256,
    /// `get_p(hi)`.
    pub p_hi: U256,
    /// The lo side's secant weight.
    pub f_lo: U256,
    /// The hi side's secant weight.
    pub f_hi: U256,
    /// The endpoint the last step replaced: 0 none, 1 lo, 2 hi (a `uint256` in the source; its
    /// values fit).
    pub side: u64,
    /// `get_y(lo)` when known, else 0.
    pub y_lo: U256,
    /// `get_y(hi)` when known, else 0.
    pub y_hi: U256,
}

/// `UniPoolPairPriceEma.Priceability`: how a solve of the curve's balances classified them.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum Priceability {
    /// D solved inside the domain, the spot is defined.
    Priced = 0,
    /// Relative balance geometry outside the solve's acceptance (a drain, with an orientation).
    OutOfRatio = 1,
    /// Absolute scale outside `[MIN_X, MAX_X]` or `[MIN_D, MAX_D]` (no drain orientation).
    OutOfBounds = 2,
}

/// The A/gamma ramp window as `UniPoolPairRamp._currentAGamma` (UniPoolPairRamp.sol:45) reads it
/// from storage.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Ramp {
    /// `initialAnn`.
    pub initial_ann: u64,
    /// `initialGamma`.
    pub initial_gamma: u64,
    /// `initialAGammaTime`.
    pub initial_time: u64,
    /// `futureAnn`.
    pub future_ann: u64,
    /// `futureGamma`.
    pub future_gamma: u64,
    /// `futureAGammaTime`.
    pub future_time: u64,
}

/// The cached invariant and its stamp as `UniPoolPairRamp` reads them from storage: `invariantD`,
/// `invariantDAnn`, `invariantDGamma` (bit 63 is [`super::CHECKPOINT_UNSOLVED`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct Checkpoint {
    /// `invariantD`.
    pub d: U256,
    /// `invariantDAnn`.
    pub ann: u64,
    /// `invariantDGamma`.
    pub gamma: u64,
}

/// The storage fields `currentAGammaAndD` re-solves D from: `token0/token1.pricingReserve`
/// (uint128), `precision0/1` and `priceScale`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct CommittedReserves {
    /// `token0.pricingReserve`.
    pub reserve0: U256,
    /// `token1.pricingReserve`.
    pub reserve1: U256,
    /// `precision0`.
    pub precision0: u64,
    /// `precision1`.
    pub precision1: u64,
    /// `priceScale`.
    pub price_scale: U256,
}
