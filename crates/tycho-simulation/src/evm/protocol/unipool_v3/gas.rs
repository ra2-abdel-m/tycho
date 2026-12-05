//! The gas of a swap, from the work it ran.
//!
//! The target is what the swap adds to a route through Tycho's router: the pair's `swapWithHint`
//! called alone with everything cold, less the 24,500 gas the route saves on it (the router has
//! already touched the tokens and the pair), or for a later swap of the same transaction on the
//! pair, the pair's call inside the route. The port counts the steps whose number varies between
//! swaps; each costs a constant, fitted by least squares of the relative error on 1,351 swaps
//! traced on states of the three pairs: live ones, after trades, with orders around the price,
//! with loans, and second swaps of a transaction. An estimate under the measure weighs four times
//! one over it. On 1,351 swaps of other states, half of the estimates are within 3.5%, 9 in 10
//! within 9.4%, and 1% are more than 10% under.

use std::cell::Cell;

/// The steps of a swap whose number varies from one swap to another and drives its gas. The port
/// counts them as it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Work {
    /// Lookups of the curve's spot cache, one before each pricing of the curve.
    pub(super) spot_lookups: u32,
    /// Runs of the curve's solvers.
    pub(super) solves: u32,
    /// Iterations of the curve's solvers.
    pub(super) iterations: u32,
    /// Searches of how the input splits between the orders on its path and the curve.
    pub(super) boundaries: u32,
    /// Ticks of orders filled.
    pub(super) order_ticks: u32,
    /// Ticks of loans liquidated.
    pub(super) loan_ticks: u32,
}

thread_local! {
    /// The work of the swap running on this thread.
    static WORK: Cell<Work> = Cell::new(Work::default());
}

/// Counts one more step of the swap running on this thread.
pub(super) fn count(step: impl FnOnce(&mut Work) -> &mut u32) {
    let mut work = WORK.get();
    *step(&mut work) += 1;
    WORK.set(work);
}

/// What `swap` returns, and the work it ran on this thread.
pub(super) fn counted<T>(swap: impl FnOnce() -> T) -> (T, Work) {
    WORK.take();
    let value = swap();
    (value, WORK.take())
}

/// The accrual, the commit and both token transfers.
const SWAP: u64 = 64_500;
/// What a later swap of the same transaction on the pair saves: the storage the first one warmed.
const WARM: u64 = 113_000;
const SPOT_LOOKUP: u64 = 51_700;
const SOLVE: u64 = 12_700;
const ITERATION: u64 = 2_250;
const BOUNDARY: u64 = 69_600;
const ORDER_TICK: u64 = 67_600;
const LOAN_TICK: u64 = 42_600;

/// The gas a swap that ran `work` adds to a route through Tycho's router; `later` when an earlier
/// swap of the same transaction ran on the pair.
pub(super) fn swap_gas(work: Work, later: bool) -> u64 {
    let gas = SWAP +
        SPOT_LOOKUP * u64::from(work.spot_lookups) +
        SOLVE * u64::from(work.solves) +
        ITERATION * u64::from(work.iterations) +
        BOUNDARY * u64::from(work.boundaries) +
        ORDER_TICK * u64::from(work.order_ticks) +
        LOAN_TICK * u64::from(work.loan_ticks);
    if later {
        gas.saturating_sub(WARM)
    } else {
        gas
    }
}
