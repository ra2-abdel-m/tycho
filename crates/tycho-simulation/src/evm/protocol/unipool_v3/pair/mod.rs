// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! Exact simulator of the UniPool V3 pair, implementation
//! `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7`, ported line by line from its Solidity.
//!
//! The entry is [`State::swap_exact_in`]: one exact-in swap on a pair state, its output and the
//! state it leaves, or the pair's revert.
//!
//! Exact means: every output to the wei, every revert with the contract's own error and revert
//! data, every post-state field for field. Each function names its source as `port of
//! Library.function (File.sol:line)`, a file and line of the deployed implementation's source:
//!
//! - [`fixedpoint`]: solady 0.1.17's `FixedPointMathLib` and `SafeCastLib`, the pair's `MathUtils`,
//!   Solidity 0.8's checked operators and the EVM word operators of the assembly blocks;
//! - [`curve`]: `CryptoSwapMath`, `UniPoolPairEffectiveState`, the pure part of
//!   `UniPoolPairPriceEma` and `UniPoolPairRamp`;
//! - [`State`]: the pair's storage a swap reads or writes and the transaction's transient storage;
//!   [`Call`]: one call on it at a block, the receiver of every storage-bound function, and
//!   [`State::call`], which returns the state a call leaves (or its revert, which leaves none);
//! - [`fees`], [`price_ema`], [`availability`]: the swap-reached part of `UniPoolPairFees`, the
//!   storage-bound part of `UniPoolPairPriceEma` (the band, the spot and the transaction's spot
//!   cache) and of `UniPoolPairAvailability`, as methods of [`Call`] and the pure functions they
//!   call; the storage reads of `UniPoolPairRamp` are methods of [`Call`] too;
//! - [`revert`]: the reverts those functions raise.
//!
//! The walls, pure part:
//!
//! - [`tickmath`]: `TickMath`, the interest-adjusted tick and the tick id of `UniPoolPairTicks`,
//!   the inverted tick ↔ bitmap index of `UniPoolPairUtils`;
//! - [`execmath`]: `UniPoolPairExecMath`'s swap-reached functions and its constants;
//! - [`supplyindex`]: the swap-reached functions of `UniPoolPairSupplyIndex`;
//! - [`bitmap`]: `UniPoolBitmap`'s walk order and `LibBit`'s `fls`/`ffs`, over a grid seen as its
//!   bitmap ([`bitmap::Bitmap`]);
//! - [`exec_versions`]: `UniPoolPairExecVersions` on an [`ExecGrid`];
//! - [`slot`]: `UniPoolPairSlot` on an [`ExecBucket`].
//!
//! The walls, state part: methods of [`Call`] and the pure functions of their libraries, the
//! source's evaluation order and every check kept, its storage and transient writes made in the
//! state it returns:
//!
//! - [`claim`]: `UniPoolPairClaim`'s delivery budgets, front and surplus advance, and
//!   `UniPoolPairUtils`' transient reads (parked verdict, flash outstanding);
//! - [`flip`]: `UniPoolPairFlip.flipOnFill` and `UniPoolPairLimitOrder._minTokenAmount`;
//! - [`sweep_plan`]: `UniPoolPairSweepPlan.planSplit` and its closure;
//! - [`sweep`]: `UniPoolPairSweep`, the wall sweep and its fills.
//!
//! The swap's preamble, ported the same way. The accrual:
//!
//! - [`supplyindex`]: the reserve folds, the index accrual and its lend-budget cap, the debt
//!   aggregate, the interest cut's booking and split, the LP pricing basis;
//! - [`interest`]: `UniPoolPairState`'s pure interest math (the utilization rate, the multiplier's
//!   compounding);
//! - [`state_accrual`]: `UniPoolPairState.updateState` and its closure, the reserve inflow fold,
//!   the loan grid's lowest tick, `UniPoolPairUtils._lpSupply`; `UniPoolPairGetters`' interest
//!   parameters and multiplier preview;
//! - [`lending_ticks`]: `UniPoolPairPriceEma`'s lending prices and ticks;
//! - `UniPoolPairUtils._setParked`, `UniPoolPairRepeg`'s checkpoint refresh and oracle advance and
//!   `UniPoolPairRamp`'s checkpoint writers (methods of [`Call`]).
//!
//! The liquidation:
//!
//! - [`liquidate`]: `UniPoolPairLiquidate`'s preamble entry, its bounded settle, the exec walk and
//!   its view twin, the loss legs; `UniPoolPairLiquidateCommit.commit` and
//!   `UniPoolPairLiquidatePreview.planLiquidation` (methods of [`Call`]);
//!   `UniPoolPairClaim.clampSurplusAdvance` ([`claim`]), the commit's write-down.
//!
//! The commit and the whole swap:
//!
//! - [`swap`]: the pair's three exact-in entries over `UniPoolPairSwap._swap`, the pause check, the
//!   fill-tick clamp;
//! - `commit.rs`: the fee split, the curve residual's commit, the gated repeg, the anchor walk, the
//!   share mirror (methods of [`Call`]);
//! - [`repeg`]: `UniPoolPairRepeg.tweakPriceGuarded` and its closure;
//! - `reserve.rs`: the reserve outflow fold, the protocol fee credit and the collateral-fold domain
//!   bound (methods of [`Call`]).
//!
//! Integers are [`U256`], ruint's `Uint<256, 4>`: the type alloy-primitives re-exports as `U256`. A
//! Solidity `int256` is a [`U256`] holding its two's-complement word, as the EVM holds it. A revert
//! is `Err(`[`Revert`]`)`: every function that can revert returns [`Result`], and `?` unwinds it as
//! the EVM unwinds the call; nothing in the module panics (no `unsafe`, no indexing, no unchecked
//! conversion: the lints below hold the library to it), so a panic would be a defect of the port,
//! never a refusal of the pair. The state's grids and the sweep's memory arrays (its collected
//! ticks and the split plan's prices and prefix sums) allocate; the curve math allocates nothing.
#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::indexing_slicing,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::todo,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
    )
)]
#![expect(
    clippy::unnecessary_wraps,
    reason = "every function of the port returns a Result, the source's revert-capable or not, so that a call chains with `?` as the Solidity reverts"
)]
#![expect(
    clippy::redundant_pub_crate,
    reason = "the port's private modules keep the crate-wide visibility of the helpers they share"
)]
#![expect(
    clippy::map_err_ignore,
    reason = "a failed integer conversion is the source's revert (SafeCastLib's Overflow, a memory allocation's Panic), which carries no cause"
)]
#![expect(
    clippy::wildcard_enum_match_arm,
    reason = "Revert::arg: only the two errors with an argument answer Some"
)]
#![expect(
    clippy::struct_excessive_bools,
    reason = "SubBucketFill is the source's memory struct, field for field"
)]

pub mod availability;
pub mod bitmap;
mod call;
pub mod claim;
mod commit;
pub mod curve;
pub mod exec_versions;
pub mod execmath;
pub mod fees;
pub mod fixedpoint;
pub mod flip;
mod getters;
pub mod interest;
pub mod lending_ticks;
pub mod liquidate;
mod liquidate_commit;
mod liquidate_preview;
pub mod price_ema;
mod ramp;
mod ramp_checkpoint;
pub mod repeg;
mod repeg_checkpoint;
mod reserve;
pub mod revert;
mod sides;
pub mod slot;
mod state;
pub mod state_accrual;
pub mod supplyindex;
pub mod swap;
pub mod sweep;
pub mod sweep_plan;
pub mod tickmath;
mod tx_flags;

pub use call::Call;
pub use revert::Revert;
pub use state::{
    Address, Block, CellAt, ExecBucket, ExecGrid, ExecTick, FlashOut, FlipCell, LoanGrid, LoanTick,
    Pair, Side, SpotCache, SpotKey, State, SubBucket, TickData, TickGrid, Token, TxScratch,
};
pub use swap::{Entry, SwapFlow, SwapRequest, SwapResult};

/// The EVM word: ruint's `Uint<256, 4>`, alloy-primitives' `U256`.
pub type U256 = ruint::Uint<256, 4>;

/// A computation of the pair: its value, or the revert it raises.
pub type Result<T> = core::result::Result<T, Revert>;

/// The pair implementation this crate simulates (lowercase hex).
pub const IMPLEMENTATION: &str = "0xe9a6bec51b484f5eb55b0528616e4378fa3080d7";

/// The implementation's runtime codehash (`extcodehash`), the same on Ethereum and Arbitrum.
pub const IMPLEMENTATION_CODEHASH: &str =
    "0xd1fd7ef7ff9b8fbafd3ce61c9d97156c74ab6b58d7ec1595de62a886ff54f27d";

/// The beacon every pair proxies through (the same address on both chains).
pub const PAIR_BEACON: &str = "0xfb483815ce5c3ee47d5c0159c4949cb730db8560";

/// The pair factory (the same address on both chains; pairs come from its `PairCreated` logs).
pub const FACTORY: &str = "0x4bd8a625ecf080ba815baec7107ccc0021a25b85";

#[cfg(test)]
mod tests;
