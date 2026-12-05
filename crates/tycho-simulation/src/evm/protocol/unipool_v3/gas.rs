//! The gas of a swap, from the work it ran.
//!
//! The target is what the swap adds to a route through Tycho's router: the pair's `swapWithHint`
//! called alone with everything cold, less the 24,500 gas the route saves on it, or for a later
//! swap of the same transaction on the pair, the pair's call inside the route. The route saves
//! that much because its router has already touched the pair and the input token, and holds some
//! of the output token the pair pays it. A router that holds none pays for a new balance instead:
//! buying EV on the EV/WETH pair costs 8,375 more than the call alone, 32,875 more than the
//! target.
//!
//! The port counts the steps whose number varies between swaps; each costs a constant, fitted by
//! least squares of the relative error on 1,351 swaps traced on states of the three pairs: live
//! ones, after trades, with orders and liquidity cells around the price, with loans, and second
//! swaps of a transaction. An estimate under the measure weighs four times one over it. On 1,351
//! swaps of other states, half of the estimates are within 3.4%, 9 in 10 within 9.5%, and 10 are
//! more than 10% under.
//!
//! A later swap is priced as if the first one had warmed what it reads. The order ticks it fills
//! cost more when the first swap filled none: of the 45 such swaps measured, 12 are more than 10%
//! under, by up to 32%; after a first swap that filled orders, they are over by 12% at the median.

use std::cell::Cell;

/// The steps of a swap whose number varies from one swap to another and drives its gas. The port
/// counts them as it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Work {
    /// Lookups of the curve's spot cache, one before each pricing of the curve.
    pub(super) spot_lookups: u32,
    /// Runs of the curve's solvers.
    pub(super) solves: u32,
    /// Iterations of the curve's solvers, and evaluations of the seed one of them starts from.
    pub(super) iterations: u32,
    /// Searches of how the input splits between the orders on its path and the curve.
    pub(super) boundaries: u32,
    /// Ticks of orders the swap's fill reaches.
    pub(super) order_ticks: u32,
    /// Ticks of loans the liquidation reaches, a tick its gate refuses included.
    pub(super) loan_ticks: u32,
    /// Fills of an order tick whose liquidity cell's share rests again on the other side of it.
    pub(super) flips: u32,
}

thread_local! {
    /// Whether `counted` runs on this thread: only then does a step count.
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    /// The work of the swap `counted` runs on this thread.
    static WORK: Cell<Work> = Cell::new(Work::default());
}

/// Counts one more step of the swap `counted` runs on this thread. The limits and the spot price
/// run the same functions outside it, and count nothing.
pub(super) fn count(step: impl FnOnce(&mut Work) -> &mut u32) {
    if COUNTING.get() {
        let mut work = WORK.get();
        *step(&mut work) += 1;
        WORK.set(work);
    }
}

/// What `swap` returns, and the work it ran on this thread.
pub(super) fn counted<T>(swap: impl FnOnce() -> T) -> (T, Work) {
    /// Ends the count when `counted` returns or unwinds.
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            COUNTING.set(false);
        }
    }
    WORK.take();
    COUNTING.set(true);
    let _stop = Stop;
    (swap(), WORK.take())
}

/// The accrual, the commit and both token transfers.
const SWAP: u64 = 61_000;
/// What a later swap of the same transaction on the pair saves: the storage the first one warmed.
const WARM: u64 = 111_500;
const SPOT_LOOKUP: u64 = 54_600;
const SOLVE: u64 = 12_100;
const ITERATION: u64 = 2_180;
const BOUNDARY: u64 = 76_200;
const ORDER_TICK: u64 = 57_800;
const LOAN_TICK: u64 = 41_500;
const FLIP: u64 = 25_800;

/// The gas a swap that ran `work` adds to a route through Tycho's router; `later` when an earlier
/// swap of the same transaction ran on the pair.
pub(super) fn swap_gas(work: Work, later: bool) -> u64 {
    let gas = SWAP +
        SPOT_LOOKUP * u64::from(work.spot_lookups) +
        SOLVE * u64::from(work.solves) +
        ITERATION * u64::from(work.iterations) +
        BOUNDARY * u64::from(work.boundaries) +
        ORDER_TICK * u64::from(work.order_ticks) +
        LOAN_TICK * u64::from(work.loan_ticks) +
        FLIP * u64::from(work.flips);
    if later {
        gas.saturating_sub(WARM)
    } else {
        gas
    }
}

#[cfg(test)]
mod tests {
    use std::panic;

    use super::*;

    fn solve(work: &mut Work) -> &mut u32 {
        &mut work.solves
    }

    /// The limits and the spot price run counted functions outside a quote: nothing counts there,
    /// not even after a quote that unwound.
    #[test]
    fn test_steps_count_only_inside_a_quote() {
        let before = WORK.get();
        count(solve);
        assert_eq!(WORK.get(), before);
        let ((), work) = counted(|| {
            count(solve);
            count(solve);
        });
        assert_eq!(work, Work { solves: 2, ..Work::default() });
        let unwound = panic::catch_unwind(|| {
            counted(|| {
                count(solve);
                panic!("the swap unwinds");
            })
        });
        assert!(unwound.is_err());
        let left = WORK.get();
        count(solve);
        assert_eq!(WORK.get(), left);
    }
}
