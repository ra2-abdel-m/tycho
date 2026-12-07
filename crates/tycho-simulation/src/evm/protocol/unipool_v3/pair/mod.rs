// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The UniPool V3 pair's swap, ported from the Solidity of the implementation
//! `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7`, line by line: [`State::swap_exact_in`] answers as
//! the pair does, to the wei, in what it pays, why it refuses and the state it leaves.
//!
//! One file per library of the source. A function names the one it ports as `port of
//! Library.function (File.sol:line)`, reads and writes the pair's storage through [`Call`], and
//! returns a revert as an `Err`. A `uint256` is a [`U256`], an `int256` its two's-complement word.
//!
//! A `File.sol:line` is a line of the implementation's source as verified on Sourcify (the Arbitrum
//! implementation, at the same address, has the same code hash):
//! <https://repo.sourcify.dev/1/0xe9a6bec51b484f5eb55b0528616e4378fa3080d7>.

pub mod availability;
mod call;
pub mod claim;
mod commit;
pub mod curve;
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
pub mod repeg;
mod repeg_checkpoint;
mod reserve;
pub mod revert;
pub mod slot;
mod state;
pub mod state_accrual;
pub mod supplyindex;
pub mod swap;
pub mod sweep;
pub mod sweep_plan;
pub mod tickmath;

pub use call::Call;
pub use revert::Revert;
pub use state::*;
pub use swap::SwapResult;

/// The EVM word: ruint's `Uint<256, 4>`, alloy-primitives' `U256`.
pub type U256 = ruint::Uint<256, 4>;

/// A computation of the pair: its value, or the revert it raises.
pub type Result<T> = core::result::Result<T, Revert>;

/// The pair implementation the module simulates.
pub const IMPLEMENTATION: Address = hex_literal::hex!("e9a6bec51b484f5eb55b0528616e4378fa3080d7");
