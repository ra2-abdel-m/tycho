//! UniPool V3 pairs (protocol system `unipool_v3`), indexed natively by the
//! `ethereum-unipool-v3` Substreams package on Ethereum and Arbitrum.
//!
//! The state (`storage::State`) is every storage field a swap of the pinned implementation
//! `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7` reads or writes, decoded from the package's
//! attributes (`attributes`, `decoder`) and kept current by `delta_transition`. The simulation is
//! `pair`, the pair's Solidity ported line by line and checked against the pair's own answers. It
//! carries the curve math, the fees, band and availability, and the walls; a swap also runs a
//! preamble (interest accrual, liquidations, the parked fence) and a commit (fee split, reserves,
//! repeg) that it does not port yet, so `get_amount_out` and `spot_price` refuse (`state`), and
//! `get_limits` runs the search of `limits` over the swap, which stops at that refusal.
pub mod attributes;
pub mod decoder;
pub mod limits;
pub mod pair;
pub mod state;
pub mod storage;

#[cfg(test)]
mod tests;
