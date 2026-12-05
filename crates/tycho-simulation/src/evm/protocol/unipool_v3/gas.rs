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
//! least squares of the relative error, an estimate under the measure weighing four times one over
//! it. The curve's constants come from 1,351 swaps; the order book's were fitted the same way, the
//! curve's kept, on 5,021 swaps traced on 170 states of the three pairs: live ones, after trades,
//! with loans, with orders and liquidity cells around the price, alone or on the same ticks, before
//! and after a trade crossed them, and second swaps of a transaction. On 6,396 swaps of 208 other
//! states, half of the estimates are within 2.9%, 9 in 10 within 8.2%, and 25 are more than 10%
//! under, in two cases.
//!
//! A first swap that fills orders a trade has just left behind the price (the liquidity cells it
//! flipped) fills them before any plan, and what that fill sets up is priced by no counter: of 103
//! such swaps measured, 11 are more than 10% under, by up to 16%.
//!
//! A later swap is priced as if the first one had warmed what it reads. When it fills orders, its
//! estimate is between what it costs after a first swap that filled orders and after one that
//! filled none: of the 290 such swaps measured, 10 are more than 10% under, by up to 22%, and the
//! median is 7% over. Of 991 later swaps that fill no order, 4 are more than 10% under, by up to
//! 11%.

use std::cell::Cell;

use super::pair::{Side, State};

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
    /// Plans of how the input splits between the orders on its path and the curve, at most one.
    pub(super) books: u32,
    /// Searches of that split's boundary.
    pub(super) boundaries: u32,
    /// Ticks of orders the swap's fill reaches.
    pub(super) order_ticks: u32,
    /// Fills of a tick's orders, lent or not, that consume their slot whole and close it: a tick
    /// holding both kinds fills twice.
    pub(super) closes: u32,
    /// Fills that consume whole a slot holding only a liquidity cell's share: it drains in place.
    pub(super) drains: u32,
    /// Fills that leave their slot resting.
    pub(super) partials: u32,
    /// Liquidity cells' shares a fill books into a slot that is no longer fresh, one that holds
    /// orders or the rest of a share a fill already took part of: they join its bucket.
    pub(super) joins: u32,
    /// Storage words a liquidity cell's share writes from zero as it rests again on the other side
    /// of its tick, once filled.
    pub(super) fresh_words: u32,
    /// Ticks of loans the liquidation reaches, a tick its gate refuses included.
    pub(super) loan_ticks: u32,
}

thread_local! {
    /// Whether `counted` runs on this thread: only then does a step count.
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    /// The work of the swap `counted` runs on this thread.
    static WORK: Cell<Work> = Cell::new(Work::default());
}

/// Counts `n` more steps of the swap `counted` runs on this thread.
fn add(step: impl FnOnce(&mut Work) -> &mut u32, n: u32) {
    if COUNTING.get() {
        let mut work = WORK.get();
        *step(&mut work) += n;
        WORK.set(work);
    }
}

/// Counts one more step of the swap `counted` runs on this thread. The limits and the spot price
/// run the same functions outside it, and count nothing.
pub(super) fn count(step: impl FnOnce(&mut Work) -> &mut u32) {
    add(step, 1);
}

/// The bitmap region `execBitmap` never records in `top`: the one of every 16-bit tick.
const HOME_REGION: i64 = 0x80;

/// Counts the storage words a liquidity cell's booking into its leg of `is_token0` at `tick` is
/// about to write from zero, read from the state before it: a word set from zero costs 20,000
/// gas, one already set 2,900. A booking into the leg's pot writes the slot's pot, the versions
/// of the two ticks that share a word, and the bit of the side's `execBitmap`, whose word, bit of
/// `mid` and bit of `top` are written when the bit is the first one of each; a booking kept idle
/// writes the cell's idle word.
pub(super) fn booking(state: &State, is_token0: bool, tick: i32, idle: bool) {
    if !COUNTING.get() {
        return;
    }
    let fresh: u32 = if idle {
        let cell = state
            .cells
            .binary_search_by_key(&tick, |c| c.tick)
            .map(|i| state.cells[i].cell)
            .unwrap_or_default();
        u32::from(cell.idle0.is_zero() && cell.idle1.is_zero())
    } else {
        let grid = state.exec(Side::of(is_token0));
        let pot = grid
            .sub(tick, false)
            .bucket
            .pot_norm
            .is_zero();
        let unversioned = |t: i32| {
            [false, true].iter().all(|&lent| {
                let leg = grid.sub(t, lent);
                leg.version == 0 && leg.tag == 0
            })
        };
        let pair = tick & !1;
        let versions = unversioned(pair) && unversioned(pair + 1);
        // `UniPoolPairUtils._calcBitmapIndex`: `(0x807fff - tick) mod 2^24`, a word of 256 bits, a
        // region of 256 words
        let index = |t: i32| (0x807fff - i64::from(t)) & 0xff_ffff;
        let at = index(tick);
        let none_set = |same: &dyn Fn(i64) -> bool| {
            !grid
                .ticks
                .iter()
                .any(|t| t.populated && same(index(t.tick)))
        };
        // each is zero when no set bit falls under it: the word, its region (its bit of `mid`) and,
        // outside the home region, every region `top` records
        let word = none_set(&|i| i >> 8 == at >> 8);
        let mid = none_set(&|i| i >> 16 == at >> 16);
        let top = at >> 16 != HOME_REGION && none_set(&|i| i >> 16 != HOME_REGION);
        [pot, versions, word, mid, top]
            .into_iter()
            .map(u32::from)
            .sum()
    };
    add(|work| &mut work.fresh_words, fresh);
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
const BOOK: u64 = 47_600;
const BOUNDARY: u64 = 33_800;
const ORDER_TICK: u64 = 8_300;
const CLOSE: u64 = 41_900;
const DRAIN: u64 = 25_000;
const PARTIAL: u64 = 73_100;
const JOIN: u64 = 39_900;
const FRESH_WORD: u64 = 28_400;
const LOAN_TICK: u64 = 41_500;

/// The gas a swap that ran `work` adds to a route through Tycho's router; `later` when an earlier
/// swap of the same transaction ran on the pair.
pub(super) fn swap_gas(work: Work, later: bool) -> u64 {
    let gas = SWAP +
        SPOT_LOOKUP * u64::from(work.spot_lookups) +
        SOLVE * u64::from(work.solves) +
        ITERATION * u64::from(work.iterations) +
        BOOK * u64::from(work.books) +
        BOUNDARY * u64::from(work.boundaries) +
        ORDER_TICK * u64::from(work.order_ticks) +
        CLOSE * u64::from(work.closes) +
        DRAIN * u64::from(work.drains) +
        PARTIAL * u64::from(work.partials) +
        JOIN * u64::from(work.joins) +
        FRESH_WORD * u64::from(work.fresh_words) +
        LOAN_TICK * u64::from(work.loan_ticks);
    if later {
        gas.saturating_sub(WARM)
    } else {
        gas
    }
}

#[cfg(test)]
mod tests {
    use std::panic;

    use super::{
        super::pair::{CellAt, ExecBucket, ExecTick, FlipCell, SubBucket, U256},
        *,
    };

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

    /// The words a booking into token1's grid at `tick` writes from zero, counted in a quote.
    fn fresh_words(state: &State, tick: i32, idle: bool) -> u32 {
        let ((), work) = counted(|| booking(state, false, tick, idle));
        assert_eq!(work, Work { fresh_words: work.fresh_words, ..Work::default() });
        work.fresh_words
    }

    /// A state whose token1 grid holds `ticks`.
    fn grid(ticks: &[ExecTick]) -> State {
        let mut state = State::default();
        state.exec[1].ticks = ticks.to_vec();
        state
    }

    fn populated(tick: i32) -> ExecTick {
        ExecTick { tick, populated: true, ..ExecTick::default() }
    }

    /// A booking writes from zero the slot's pot, the versions word of its tick pair and, when
    /// its bit is the first one, the bitmap's word, its bit of `mid` and, outside the home region,
    /// of `top`; a booking kept idle, the cell's idle word.
    #[test]
    fn test_a_booking_counts_the_words_it_writes_from_zero() {
        // nothing at all: pot, versions, the word and its `mid` bit (the home region keeps no
        // `top`)
        assert_eq!(fresh_words(&State::default(), 100, false), 4);
        // the tick sharing the versions word holds a version
        let versioned = ExecTick {
            tick: 101,
            lent: SubBucket { version: 1, ..SubBucket::default() },
            ..ExecTick::default()
        };
        assert_eq!(fresh_words(&grid(&[versioned]), 100, false), 3);
        // ticks pair by `tick >> 1`, an arithmetic shift: -3 shares a word with -4, not with -2
        let below = ExecTick {
            tick: -4,
            dead: SubBucket { tag: 1, ..SubBucket::default() },
            ..ExecTick::default()
        };
        assert_eq!(fresh_words(&grid(&[below]), -3, false), 3);
        let above = ExecTick {
            tick: -2,
            dead: SubBucket { tag: 1, ..SubBucket::default() },
            ..ExecTick::default()
        };
        assert_eq!(fresh_words(&grid(&[above]), -3, false), 4);
        // another bit of the same 256-tick word is set: only the slot's pot and versions
        assert_eq!(fresh_words(&grid(&[populated(150)]), 100, false), 2);
        // a set bit in another word of the region: the word, not `mid`
        assert_eq!(fresh_words(&grid(&[populated(400)]), 100, false), 3);
        // the bitmap index runs down from 0x807fff: 0x7fff and 0x7f00 share a word, 0x7eff starts
        // the next
        assert_eq!(fresh_words(&grid(&[populated(0x7fff)]), 0x7f00, false), 2);
        assert_eq!(fresh_words(&grid(&[populated(0x7fff)]), 0x7eff, false), 3);
        // a drained slot keeps its stale pot and its version: nothing is written from zero
        let drained = ExecTick {
            tick: 100,
            dead: SubBucket {
                version: 1,
                tag: 2,
                bucket: ExecBucket { pot_norm: U256::from(7), ..ExecBucket::default() },
            },
            ..ExecTick::default()
        };
        assert_eq!(fresh_words(&grid(&[drained, populated(101)]), 100, false), 0);
        // outside the home region: the region's bit of `top` too, unless another region outside it
        // has one
        assert_eq!(fresh_words(&State::default(), 40_000, false), 5);
        assert_eq!(fresh_words(&grid(&[populated(100)]), 40_000, false), 5);
        assert_eq!(fresh_words(&grid(&[populated(-40_000)]), 40_000, false), 4);
        // the other grid's bits are not this booking's
        let mut other = State::default();
        other.exec[0].ticks = vec![populated(150)];
        assert_eq!(fresh_words(&other, 100, false), 4);
        // kept idle: the cell's idle word, unless it holds idle already
        assert_eq!(fresh_words(&State::default(), 100, true), 1);
        let cell = FlipCell { idle1: U256::from(5), ..FlipCell::default() };
        let idle = State { cells: vec![CellAt { tick: 100, cell }], ..State::default() };
        assert_eq!(fresh_words(&idle, 100, true), 0);
        assert_eq!(fresh_words(&idle, 101, true), 1);
        // outside a quote, nothing counts
        let before = WORK.get();
        booking(&State::default(), false, 100, false);
        assert_eq!(WORK.get(), before);
    }
}
