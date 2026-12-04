//! UniPool V3 pairs (protocol system `unipool_v3`), indexed natively by the
//! `ethereum-unipool-v3` Substreams package on Ethereum and Arbitrum.
//!
//! The state (`pair::State`) is every storage field a swap of the pinned implementation
//! `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7` reads or writes, decoded from the package's
//! attributes (`attributes`, `decoder`) and kept current by `delta_transition`. The simulation is
//! `pair`, the pair's Solidity ported line by line and checked against the pair's own answers: a
//! quote (`state`) is the pair's whole swap on that state at the block it executes in.
pub mod attributes;
pub mod decoder;
pub mod gas;
pub mod limits;
pub mod pair;
pub mod price;
pub mod state;

#[cfg(test)]
mod tests;
