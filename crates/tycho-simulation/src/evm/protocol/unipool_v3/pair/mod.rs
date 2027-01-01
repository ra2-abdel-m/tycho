// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The UniPool V3 pair's swap, ported from the Solidity of the pair's implementation line by line:
//! [`State::swap_exact_in`] answers as the pair does, to the wei, in what it pays, why it refuses
//! and the state it leaves.
//!
//! One file per library of the source. A function names the one it ports as `port of
//! Library.function (File.sol:line)`, reads and writes the pair's storage through [`Call`], and
//! returns a revert as an `Err`. A `uint256` is a [`U256`], an `int256` its two's-complement word.
//!
//! A `File.sol:line` is a line of the source of the implementation named below.

mod availability;
mod call;
mod claim;
mod commit;
pub(super) mod curve;
mod execmath;
mod fees;
mod fixedpoint;
mod flip;
mod getters;
mod interest;
mod lending_ticks;
mod liquidate;
mod liquidate_commit;
mod liquidate_preview;
mod price_ema;
mod ramp;
mod repeg;
mod repeg_checkpoint;
mod reserve;
mod revert;
mod slot;
mod state;
mod state_accrual;
mod supplyindex;
mod swap;
pub(super) mod sweep;
mod sweep_plan;
pub(super) mod tickmath;

pub(super) use call::Call;
pub(super) use revert::Revert;
pub(super) use state::*;
pub(super) use swap::SwapResult;

/// The EVM word: ruint's `Uint<256, 4>`, alloy-primitives' `U256`.
pub(super) type U256 = ruint::Uint<256, 4>;

/// A computation of the pair: its value, or the revert it raises.
pub(super) type Result<T> = core::result::Result<T, Revert>;

/// The pair implementation the module simulates, on Ethereum. A pair is quoted while it runs the
/// one of its own chain, and refused while it runs any other.
pub(super) const IMPLEMENTATION: Address =
    hex_literal::hex!("31ea5a457b226536a867b9af7f86dc6d17339612");
/// The same code on Arbitrum.
pub(super) const ARBITRUM_IMPLEMENTATION: Address =
    hex_literal::hex!("4ea6aeec4d46860e4f2646ac07ad1d3eae486129");
