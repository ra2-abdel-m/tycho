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
//! The port counts the steps whose number varies between swaps; each costs a constant. A solve of
//! the curve costs its steps, each kind its own; loans due cost the plan of their liquidation, each
//! tick it previews, and each pass that settles some, the first one most. The steps that stand
//! alone in a call frame, a storage write or an event were measured there: the read of the order
//! book's budgets, a word a fill writes from zero, a cell's booking, the credit of a protocol fee
//! pot and the event of both pots, a price the accrual moves and, for a later swap, a tick, a
//! booking or a pot an earlier one already reached. The others were fitted on 50,591 swaps traced
//! on 1,588 states of the three pairs (live ones, after trades, with orders and liquidity cells
//! around the price, with loans on one side or both, due or not, with each fee a pair can set, and
//! later swaps of a transaction) by least squares of the relative error, each kind of state, each
//! pair and each direction of a later swap weighing alike, an estimate over the measure weighing
//! six times one under it: where the estimate misses, it reads low.
//!
//! On 31,512 first swaps of 1,704 other states, the median error is -0.9%, half of the estimates
//! are within 1.1% and 9 in 10 within 3.2%. One in 240 is more than 4% over, none more than 9.2%.
//! The low side is longer: 13% under on states built around a case, 27% on states drawn at random.
//! The transfers of the three pairs' tokens cost up to 16,000 gas apart, which the pair's state
//! does not tell: the estimate takes one figure for all, so that the swaps paying EV, the cheapest
//! to transfer, read the highest, +0.4% at the median against -0.3% to -1.4% for the others.
//!
//! A later swap saves what an earlier one of its transaction warmed, each step only when one ran
//! it: the order book's walk and budgets, the fee pots, the loans, the plan and the passes of a
//! liquidation, the ticks filled, booked or previewed again. Of 25,906 later swaps, the median
//! error is -1.6%, half are within 2.4% and 9 in 10 within 7.1%. One in 34 is more than 4% over,
//! one in 14 of those that fill a tick an earlier swap filled or booked into, the most 16.5%. The
//! low side goes to 30%.

use std::cell::{Cell, RefCell};

use serde::{Deserialize, Serialize};

use super::pair::{sweep::OrderFill, ExecBucket, Side, State, Token, U256};

/// The steps of a swap whose number varies from one swap to another and drives its gas. The port
/// counts them as it runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Work {
    /// Lookups of the curve's spot cache, one before each pricing of the curve.
    pub(super) spot_lookups: u32,
    /// Newton steps of the invariant's solver.
    pub(super) d_steps: u32,
    /// Newton steps of a balance's solver.
    pub(super) y_steps: u32,
    /// Cubic seeds a balance's solver starts from.
    pub(super) cubic_seeds: u32,
    /// Points the root-find of the effective state evaluates at a target price.
    pub(super) target_points: u32,
    /// Those of them that lie inside the curve: evaluated to the end.
    pub(super) inner_points: u32,
    /// LP fees of a pair whose fee is dynamic: each solves a balance once more.
    pub(super) dynamic_fees: u32,
    /// Utilization surcharges of a pair that has one, whether its LP fee is static or dynamic:
    /// each reads both sides' free reserves.
    pub(super) surcharges: u32,
    /// Protocol fee pots the swap credits, each once: its own fee's, and those of the sides whose
    /// interest pays a cut.
    pub(super) fee_pots: u32,
    /// Those of them an earlier swap of the transaction credited.
    pub(super) warm_pots: u32,
    /// Those of them written from zero: nothing was credited since the last claim.
    pub(super) fresh_pots: u32,
    /// Sides whose interest accrues: none in the block of the pair's last accrual.
    pub(super) interest_sides: u32,
    /// Prices the accrual and the oracle move: each writes a word, one left as it was does not.
    pub(super) moved_prices: u32,
    /// Re-pegs of the price scale the swap commits, at most one.
    pub(super) repegs: u32,
    /// Reads of the order book's delivery budgets, at most one: the swap reaches the book.
    pub(super) budgets: u32,
    /// Plans of how the input splits between the orders on its path and the curve, at most one.
    pub(super) books: u32,
    /// Searches of that split's boundary.
    pub(super) boundaries: u32,
    /// Ticks of orders the swap's fill reaches.
    pub(super) order_ticks: u32,
    /// Those of them an earlier swap of the transaction filled or booked into.
    pub(super) warm_ticks: u32,
    /// Fills of a tick's orders, lent or not, that consume their slot whole and close it: a tick
    /// holding both kinds fills twice.
    pub(super) closes: u32,
    /// Fills that consume whole a slot holding only a liquidity cell's share: it drains in place.
    pub(super) drains: u32,
    /// Fills that leave their slot resting.
    pub(super) partials: u32,
    /// Storage words the fills write from zero: a slot's first proceeds and accumulator, a fresh
    /// slot's custody and factor, the first claim on the output side.
    pub(super) fill_words: u32,
    /// Liquidity cells' shares a fill books again on the other side of their tick.
    pub(super) bookings: u32,
    /// Those of them booked where an earlier swap of the transaction booked or filled.
    pub(super) warm_bookings: u32,
    /// Those of them booked into a slot that is no longer fresh, one that holds orders or the rest
    /// of a share a fill already took part of: they join its bucket.
    pub(super) joins: u32,
    /// Storage words those bookings write from zero in their slot (its pot, the versions of its
    /// tick pair) or their cell (its idle word).
    pub(super) fresh_words: u32,
    /// Words of the side's bitmap those bookings write from zero, the ones already zero when the
    /// transaction began.
    pub(super) bitmap_words: u32,
    /// Sides holding loans when the swap looks for loans due: each prices its lending tick.
    pub(super) loan_sides: u32,
    /// Plans of a liquidation: a loan may be due.
    pub(super) plans: u32,
    /// Ticks of loans those plans preview, each once per walk of the preview.
    pub(super) previews: u32,
    /// Those of them an earlier swap of the transaction previewed.
    pub(super) warm_previews: u32,
    /// Passes of the liquidation that settle a tick and commit.
    pub(super) passes: u32,
    /// Ticks of loans those passes reach, a tick the gate refuses included.
    pub(super) loan_ticks: u32,
    /// Those of them settled for the first time: their version is written from zero.
    pub(super) fresh_versions: u32,
    /// Walks of the order bitmap of the side the swap takes from, at most one: orders rest on the
    /// side and a tick may fill.
    pub(super) walks: u32,
    /// Ticks those walks collect, best price first, at most `maxFillTicks`.
    pub(super) collected: u32,
    /// Fills of a lent sub-bucket that move something: the lent orders' shares come back to the
    /// lending side.
    pub(super) lent_legs: u32,
}

impl Work {
    /// Whether the swap emits both fee pots: it credited one, or a liquidation committed.
    fn emits_fees(&self) -> bool {
        self.fee_pots != 0 || self.passes != 0
    }
}

/// How a swap reaches a tick of a side.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Reach {
    /// Fills its orders: some rest on it.
    Fill,
    /// Books a liquidity cell's share into it.
    Booking,
    /// Keeps a cell's share idle on it.
    Idle,
    /// Previews the liquidation of its loans.
    Preview,
    /// Credits the side's protocol fee pot, whatever the tick.
    FeePot,
}

/// A tick of the side `is_token0` a swap reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Reached {
    how: Reach,
    is_token0: bool,
    tick: i32,
}

/// What the earlier swaps of a transaction ran on the pair, nothing before its first one: the
/// storage and the code a later swap finds warm.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[expect(clippy::struct_excessive_bools, reason = "independent steps, any of which may have run")]
pub(super) struct Earlier {
    swapped: bool,
    walked: bool,
    read_budgets: bool,
    booked: bool,
    checked_loans: bool,
    emitted_fees: bool,
    planned: bool,
    settled: bool,
    /// The ticks they reached, in order, each once per way of reaching it.
    reached: Vec<Reached>,
}

impl Earlier {
    /// Whether an earlier swap reached `tick` in one of the ways `how`.
    fn reached(&self, how: &[Reach], is_token0: bool, tick: i32) -> bool {
        self.reached
            .iter()
            .any(|r| how.contains(&r.how) && (r.is_token0, r.tick) == (is_token0, tick))
    }

    /// The ticks of the side `is_token0` that rested on its bitmap when the transaction began,
    /// among those reached: the first swap to reach one filled it.
    fn rested(&self, is_token0: bool) -> Vec<i32> {
        let mut seen: Vec<Reached> = vec![];
        for r in &self.reached {
            let orders = matches!(r.how, Reach::Fill | Reach::Booking);
            if orders && r.is_token0 == is_token0 && seen.iter().all(|s| s.tick != r.tick) {
                seen.push(*r);
            }
        }
        seen.iter()
            .filter(|r| r.how == Reach::Fill)
            .map(|r| r.tick)
            .collect()
    }

    /// With one more swap, that ran `work` and reached `reached`.
    fn and(mut self, work: &Work, reached: Vec<Reached>) -> Self {
        self.swapped = true;
        self.walked |= work.walks != 0;
        self.read_budgets |= work.budgets != 0;
        self.booked |= work.bookings != 0;
        self.checked_loans |= work.loan_sides != 0;
        self.emitted_fees |= work.emits_fees();
        self.planned |= work.plans != 0;
        self.settled |= work.passes != 0;
        for r in reached {
            if !self.reached.contains(&r) {
                self.reached.push(r);
            }
        }
        self
    }
}

thread_local! {
    /// Whether `counted` runs on this thread: only then does a step count.
    static COUNTING: Cell<bool> = const { Cell::new(false) };
    /// The work of the swap `counted` runs on this thread.
    static WORK: Cell<Work> = Cell::new(Work::default());
    /// What the earlier swaps of its transaction ran.
    static EARLIER: RefCell<Earlier> = RefCell::default();
    /// The ticks it reached.
    static REACHED: RefCell<Vec<Reached>> = const { RefCell::new(vec![]) };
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

/// Records a tick the swap reaches; whether an earlier swap of its transaction reached it in one of
/// the ways `warm`.
fn reach(how: Reach, is_token0: bool, tick: i32, warm: &[Reach]) -> bool {
    if !COUNTING.get() {
        return false;
    }
    REACHED.with_borrow_mut(|reached| reached.push(Reached { how, is_token0, tick }));
    EARLIER.with_borrow(|earlier| earlier.reached(warm, is_token0, tick))
}

/// Counts a tick of orders the fill of the side `is_token0` reaches.
pub(super) fn order_tick(is_token0: bool, tick: i32) {
    let warm = reach(Reach::Fill, is_token0, tick, &[Reach::Fill, Reach::Booking]);
    add(|work| &mut work.order_ticks, 1);
    add(|work| &mut work.warm_ticks, u32::from(warm));
}

/// Counts a tick of loans of the side `is_token0` the plan of a liquidation previews.
pub(super) fn preview(is_token0: bool, tick: i32) {
    let warm = reach(Reach::Preview, is_token0, tick, &[Reach::Preview]);
    add(|work| &mut work.previews, 1);
    add(|work| &mut work.warm_previews, u32::from(warm));
}

/// Counts a protocol fee about to be credited to the pot of `token`, on the side `is_token0`. The
/// pot shares its word with the part of it no borrower has paid yet.
pub(super) fn fee_pot(is_token0: bool, token: &Token) {
    let credited = Reached { how: Reach::FeePot, is_token0, tick: 0 };
    if REACHED.with_borrow(|reached| reached.contains(&credited)) {
        return;
    }
    let warm = reach(Reach::FeePot, is_token0, 0, &[Reach::FeePot]);
    let empty = token
        .protocol_fees_accumulated
        .is_zero() &&
        token.unrealized_interest_cut.is_zero();
    add(|work| &mut work.fee_pots, 1);
    add(|work| &mut work.warm_pots, u32::from(warm));
    add(|work| &mut work.fresh_pots, u32::from(empty));
}

/// Counts a price about to be written over `before`: a word written with its own value costs a
/// read.
pub(super) fn moved_price(before: U256, after: U256) {
    add(|work| &mut work.moved_prices, u32::from(before != after));
}

/// The bitmap region `execBitmap` never records in `top`: the one of every 16-bit tick.
const HOME_REGION: i64 = 0x80;

/// Counts a liquidity cell's booking into its leg of `is_token0` at `tick`, and the storage words
/// it is about to write from zero, read from the state before it: a word set from zero costs
/// 20,000 gas, one already set 2,900, and one that was set when the transaction began 100. A
/// booking into the leg's pot writes the slot's pot, the versions of the two ticks that share a
/// word, and the bit of the side's `execBitmap`, whose word, bit of `mid` and bit of `top` are
/// written when the bit is the first one of each; a booking kept idle writes the cell's idle word.
pub(super) fn booking(state: &State, is_token0: bool, tick: i32, idle: bool) {
    if !COUNTING.get() {
        return;
    }
    let (fresh, bitmap) = if idle {
        let cell = state
            .cells
            .binary_search_by_key(&tick, |c| c.tick)
            .map(|i| state.cells[i].cell)
            .unwrap_or_default();
        (u32::from(cell.idle0.is_zero() && cell.idle1.is_zero()), 0)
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
        // the bits set now, and those an earlier swap of the transaction found set and cleared
        let bits: Vec<i64> = grid
            .ticks
            .iter()
            .filter(|t| t.populated)
            .map(|t| t.tick)
            .chain(EARLIER.with_borrow(|earlier| earlier.rested(is_token0)))
            .map(index)
            .collect();
        let none_set = |same: &dyn Fn(i64) -> bool| !bits.iter().any(|&bit| same(bit));
        // each is zero when no set bit falls under it: the word, its region (its bit of `mid`) and,
        // outside the home region, every region `top` records
        let word = none_set(&|i| i >> 8 == at >> 8);
        let mid = none_set(&|i| i >> 16 == at >> 16);
        let top = at >> 16 != HOME_REGION && none_set(&|i| i >> 16 != HOME_REGION);
        (u32::from(pot) + u32::from(versions), u32::from(word) + u32::from(mid) + u32::from(top))
    };
    let warm = if idle {
        reach(Reach::Idle, is_token0, tick, &[Reach::Idle])
    } else {
        reach(Reach::Booking, is_token0, tick, &[Reach::Fill, Reach::Booking])
    };
    add(|work| &mut work.bookings, 1);
    add(|work| &mut work.warm_bookings, u32::from(warm));
    add(|work| &mut work.fresh_words, fresh);
    add(|work| &mut work.bitmap_words, bitmap);
}

/// Counts the storage words a fill that leaves `bucket` resting is about to write from zero: its
/// proceeds, when the slot holds none yet, and its accumulator, when it is zero and the fill
/// advances it (the members hold a norm).
pub(super) fn filling(bucket: &ExecBucket, kept_proceeds: U256, is_lent: bool) {
    if !COUNTING.get() || kept_proceeds.is_zero() {
        return;
    }
    let norm = if is_lent { bucket.order_norm_shares } else { bucket.order_fixed_norm };
    let proceeds = bucket.output_owed.is_zero();
    let acc = bucket.yield_fill_acc.is_zero() && !norm.is_zero();
    add(|work| &mut work.fill_words, u32::from(proceeds) + u32::from(acc));
}

/// Counts the storage words a fill that leaves a FRESH `bucket` resting is about to write from
/// zero: its custody, over a word never written, and the word of its factor and scale, when its
/// tag carried them alone.
pub(super) fn fresh_custody(bucket: &ExecBucket, custody_debit: U256) {
    if !COUNTING.get() {
        return;
    }
    let custody = bucket.filled_yield_value.is_zero() && bucket.pot_norm > custody_debit;
    let factor = bucket.remaining_factor.is_zero() && bucket.count == 0 && bucket.scale == 0;
    add(|work| &mut work.fill_words, u32::from(custody) + u32::from(factor));
}

/// Counts the output side's claims word (`fillClaimsOwed`) a fill reserving `fill`'s output is
/// about to write from zero: when nothing is owed there yet.
pub(super) fn claiming(state: &State, is_token0_out: bool, fill: &OrderFill) {
    if !COUNTING.get() ||
        fill.kept_proceeds.is_zero() ||
        (fill.filled_input.is_zero() && fill.maker_output.is_zero())
    {
        return;
    }
    let owed = state
        .token(Side::of(!is_token0_out))
        .fill_claims_owed;
    add(|work| &mut work.fill_words, u32::from(owed.is_zero()));
}

/// Counts a walk of the order bitmap, which searches it only when a tick may fill.
pub(super) fn walk(max_fill_ticks: u16) {
    if max_fill_ticks != 0 {
        add(|work| &mut work.walks, 1);
    }
}

/// Counts the ticks a walk of the order bitmap collected.
pub(super) fn collected(ticks: u64) {
    add(|work| &mut work.collected, u32::try_from(ticks).unwrap_or(u32::MAX));
}

/// Counts the fill of a sub-bucket when it is lent and moves something.
pub(super) fn lent_leg(is_lent: bool, fill: &OrderFill) {
    if is_lent && !(fill.filled_input.is_zero() && fill.maker_output.is_zero()) {
        add(|work| &mut work.lent_legs, 1);
    }
}

/// Counts the sides holding loans when the swap looks for loans due.
pub(super) fn loan_sides(loans0: bool, loans1: bool) {
    add(|work| &mut work.loan_sides, u32::from(loans0) + u32::from(loans1));
}

/// Counts an LP fee the pair computes dynamically: its `swapFeeGamma` is not the static 0.
pub(super) fn dynamic_fee(swap_fee_gamma: u64) {
    if swap_fee_gamma != 0 {
        count(|work| &mut work.dynamic_fees);
    }
}

/// What `swap` returns, the work it ran on this thread, and what the next swap of its transaction
/// finds run, `earlier` being what it finds itself.
pub(super) fn counted<T>(earlier: &Earlier, swap: impl FnOnce() -> T) -> (T, Work, Earlier) {
    /// Ends the count when `counted` returns or unwinds.
    struct Stop;
    impl Drop for Stop {
        fn drop(&mut self) {
            COUNTING.set(false);
        }
    }
    WORK.take();
    REACHED.take();
    EARLIER.set(earlier.clone());
    COUNTING.set(true);
    let _stop = Stop;
    let swapped = swap();
    let work = WORK.take();
    (
        swapped,
        work,
        EARLIER
            .take()
            .and(&work, REACHED.take()),
    )
}

/// The entry, the band, the checkpoint, the commit and both token transfers.
const SWAP: u64 = 181_760;
/// What a later swap of the same transaction on the pair saves on them: the storage and the code an
/// earlier one warmed.
const WARM: u64 = 146_760;
const SPOT_LOOKUP: u64 = 16_470;
/// What each lookup of the spot cache costs a later swap on top: the more it prices the curve,
/// the more of its path the earlier ones left cold, as on a swap back the other way.
const LATER_LOOKUP: u64 = 3_260;
const D_STEP: u64 = 2_590;
const Y_STEP: u64 = 2_250;
const CUBIC_SEED: u64 = 14_330;
const TARGET_POINT: u64 = 3_080;
/// What a point inside the curve costs on top: its product of balances, its side of the root.
const INNER_POINT: u64 = 1_750;
/// The fee's own solve and its call of the fee library: a static rate is read without it.
const DYNAMIC_FEE: u64 = 11_850;
/// Both sides' free reserves, the band projected and the ramp priced twice, in the fee library.
const SURCHARGE: u64 = 13_480;
/// A credit of a side's protocol fee pot, and the event that emits both pots.
const FEE_POT: u64 = 3_400;
const FEE_EVENT: u64 = 6_120;
/// What they save when an earlier swap credited the same pot, or emitted both.
const WARM_POT: u64 = 2_800;
const WARM_FEE_EVENT: u64 = 4_000;
const FRESH_POT: u64 = 17_100;
const INTEREST_SIDE: u64 = 13_950;
/// A word written with another value rather than its own: 2,900 gas rather than 100.
const MOVED_PRICE: u64 = 2_800;
const REPEG: u64 = 6_330;
const BUDGETS: u64 = 25_100;
/// What the budgets and the first tick of a later swap save when an earlier one read them too.
const WARM_BUDGETS: u64 = 20_400;
const BOOK: u64 = 21_370;
const BOUNDARY: u64 = 3_990;
const ORDER_TICK: u64 = 9_370;
/// What a tick saves when an earlier swap filled it or booked into it: its slot is warm, and
/// already written.
const WARM_TICK: u64 = 8_100;
const CLOSE: u64 = 34_290;
const DRAIN: u64 = 20_680;
const PARTIAL: u64 = 24_880;
const FILL_WORD: u64 = 20_300;
/// The first booking of a transaction: the flip's library is cold.
const FLIP: u64 = 12_800;
const BOOKING: u64 = 19_100;
/// What a booking saves where an earlier swap booked or filled: 11,100 of its 19,100 where it
/// filled, 8,500 where it booked.
const WARM_BOOKING: u64 = 9_300;
const JOIN: u64 = 6_800;
const FRESH_WORD: u64 = 15_700;
const BITMAP_WORD: u64 = 26_400;
const LOAN_SIDE: u64 = 3_420;
/// What checking for loans due saves when an earlier swap checked them too.
const WARM_LOANS: u64 = 10_070;
/// The plan of a liquidation: its libraries and its solves, whether it is then refused or settled.
const PLAN: u64 = 29_160;
const WARM_PLAN: u64 = 12_210;
const PREVIEW: u64 = 12_610;
const WARM_PREVIEW: u64 = 7_910;
/// The first pass of a liquidation that settles: the commit and the checkpoint are cold.
const SETTLE: u64 = 45_640;
const WARM_SETTLE: u64 = 3_790;
/// Each pass after it: the same words, already written.
const LATER_PASS: u64 = 22_130;
const LOAN_TICK: u64 = 8_620;
const FRESH_VERSION: u64 = 19_040;
const WALK: u64 = 4_780;
const WARM_WALK: u64 = 5_440;
const COLLECTED: u64 = 1_060;
const LENT_LEG: u64 = 5_520;

/// The part of a swap's gas its bookings of liquidity cells' shares cost, the call frames of the
/// flip's library: measured on those frames.
pub(super) fn flip_gas(work: Work, earlier: &Earlier) -> u64 {
    FLIP * u64::from(work.bookings != 0 && !earlier.booked) +
        BOOKING * u64::from(work.bookings) +
        JOIN * u64::from(work.joins) +
        FRESH_WORD * u64::from(work.fresh_words) +
        BITMAP_WORD * u64::from(work.bitmap_words) -
        WARM_BOOKING * u64::from(work.warm_bookings)
}

/// The gas a swap that ran `work` after the `earlier` ones of its transaction adds to a route
/// through Tycho's router.
pub(super) fn swap_gas(work: Work, earlier: &Earlier) -> u64 {
    let gas = SWAP +
        SPOT_LOOKUP * u64::from(work.spot_lookups) +
        D_STEP * u64::from(work.d_steps) +
        Y_STEP * u64::from(work.y_steps) +
        CUBIC_SEED * u64::from(work.cubic_seeds) +
        TARGET_POINT * u64::from(work.target_points) +
        INNER_POINT * u64::from(work.inner_points) +
        DYNAMIC_FEE * u64::from(work.dynamic_fees) +
        SURCHARGE * u64::from(work.surcharges) +
        FEE_POT * u64::from(work.fee_pots) +
        FEE_EVENT * u64::from(work.emits_fees()) +
        FRESH_POT * u64::from(work.fresh_pots) +
        INTEREST_SIDE * u64::from(work.interest_sides) +
        MOVED_PRICE * u64::from(work.moved_prices) +
        REPEG * u64::from(work.repegs) +
        BUDGETS * u64::from(work.budgets) +
        BOOK * u64::from(work.books) +
        BOUNDARY * u64::from(work.boundaries) +
        ORDER_TICK * u64::from(work.order_ticks) +
        CLOSE * u64::from(work.closes) +
        DRAIN * u64::from(work.drains) +
        PARTIAL * u64::from(work.partials) +
        FILL_WORD * u64::from(work.fill_words) +
        flip_gas(work, earlier) +
        LOAN_SIDE * u64::from(work.loan_sides) +
        PLAN * u64::from(work.plans != 0) +
        PREVIEW * u64::from(work.previews) +
        SETTLE * u64::from(work.passes != 0) +
        LATER_PASS * u64::from(work.passes.saturating_sub(1)) +
        LOAN_TICK * u64::from(work.loan_ticks) +
        FRESH_VERSION * u64::from(work.fresh_versions) +
        WALK * u64::from(work.walks) +
        COLLECTED * u64::from(work.collected) +
        LENT_LEG * u64::from(work.lent_legs);
    if !earlier.swapped {
        return gas;
    }
    let warm = WARM +
        WARM_WALK * u64::from(work.walks != 0 && earlier.walked) +
        WARM_BUDGETS * u64::from(work.budgets != 0 && earlier.read_budgets) +
        WARM_LOANS * u64::from(work.loan_sides != 0 && earlier.checked_loans) +
        WARM_POT * u64::from(work.warm_pots) +
        WARM_FEE_EVENT * u64::from(work.emits_fees() && earlier.emitted_fees) +
        WARM_PLAN * u64::from(work.plans != 0 && earlier.planned) +
        WARM_SETTLE * u64::from(work.passes != 0 && earlier.settled) +
        WARM_TICK * u64::from(work.warm_ticks) +
        WARM_PREVIEW * u64::from(work.warm_previews);
    gas + LATER_LOOKUP * u64::from(work.spot_lookups) - warm
}

#[cfg(test)]
mod tests {
    use std::panic;

    use super::{
        super::pair::{CellAt, ExecTick, FlipCell, SubBucket},
        *,
    };

    fn step(work: &mut Work) -> &mut u32 {
        &mut work.d_steps
    }

    /// What `swap` returns as the first swap of its transaction, and the work it ran.
    fn first<T>(swap: impl FnOnce() -> T) -> (T, Work) {
        let (swapped, work, _) = counted(&Earlier::default(), swap);
        (swapped, work)
    }

    /// The limits and the spot price run counted functions outside a quote: nothing counts there,
    /// not even after a quote that unwound.
    #[test]
    fn test_steps_count_only_inside_a_quote() {
        let before = WORK.get();
        count(step);
        assert_eq!(WORK.get(), before);
        let ((), work) = first(|| {
            count(step);
            count(step);
        });
        assert_eq!(work, Work { d_steps: 2, ..Work::default() });
        let unwound = panic::catch_unwind(|| {
            first(|| {
                count(step);
                panic!("the swap unwinds");
            })
        });
        assert!(unwound.is_err());
        let left = WORK.get();
        count(step);
        assert_eq!(WORK.get(), left);
    }

    /// The words a booking into token1's grid at `tick` writes from zero, in its slot or cell and
    /// in the bitmap, counted in a quote.
    fn fresh_words(state: &State, tick: i32, idle: bool) -> (u32, u32) {
        let ((), work) = first(|| booking(state, false, tick, idle));
        let words = (work.fresh_words, work.bitmap_words);
        let only =
            Work { bookings: 1, fresh_words: words.0, bitmap_words: words.1, ..Work::default() };
        assert_eq!(work, only);
        words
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
        // nothing at all: pot and versions, the word and its `mid` bit (the home region keeps no
        // `top`)
        assert_eq!(fresh_words(&State::default(), 100, false), (2, 2));
        // the tick sharing the versions word holds a version
        let versioned = ExecTick {
            tick: 101,
            lent: SubBucket { version: 1, ..SubBucket::default() },
            ..ExecTick::default()
        };
        assert_eq!(fresh_words(&grid(&[versioned]), 100, false), (1, 2));
        // ticks pair by `tick >> 1`, an arithmetic shift: -3 shares a word with -4, not with -2
        let below = ExecTick {
            tick: -4,
            dead: SubBucket { tag: 1, ..SubBucket::default() },
            ..ExecTick::default()
        };
        assert_eq!(fresh_words(&grid(&[below]), -3, false), (1, 2));
        let above = ExecTick {
            tick: -2,
            dead: SubBucket { tag: 1, ..SubBucket::default() },
            ..ExecTick::default()
        };
        assert_eq!(fresh_words(&grid(&[above]), -3, false), (2, 2));
        // another bit of the same 256-tick word is set: only the slot's pot and versions
        assert_eq!(fresh_words(&grid(&[populated(150)]), 100, false), (2, 0));
        // a set bit in another word of the region: the word, not `mid`
        assert_eq!(fresh_words(&grid(&[populated(400)]), 100, false), (2, 1));
        // the bitmap index runs down from 0x807fff: 0x7fff and 0x7f00 share a word, 0x7eff starts
        // the next
        assert_eq!(fresh_words(&grid(&[populated(0x7fff)]), 0x7f00, false), (2, 0));
        assert_eq!(fresh_words(&grid(&[populated(0x7fff)]), 0x7eff, false), (2, 1));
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
        assert_eq!(fresh_words(&grid(&[drained, populated(101)]), 100, false), (0, 0));
        // outside the home region: the region's bit of `top` too, unless another region outside it
        // has one
        assert_eq!(fresh_words(&State::default(), 40_000, false), (2, 3));
        assert_eq!(fresh_words(&grid(&[populated(100)]), 40_000, false), (2, 3));
        assert_eq!(fresh_words(&grid(&[populated(-40_000)]), 40_000, false), (2, 2));
        // the other grid's bits are not this booking's
        let mut other = State::default();
        other.exec[0].ticks = vec![populated(150)];
        assert_eq!(fresh_words(&other, 100, false), (2, 2));
        // kept idle: the cell's idle word, unless it holds idle already
        assert_eq!(fresh_words(&State::default(), 100, true), (1, 0));
        let cell = FlipCell { idle1: U256::from(5), ..FlipCell::default() };
        let idle = State { cells: vec![CellAt { tick: 100, cell }], ..State::default() };
        assert_eq!(fresh_words(&idle, 100, true), (0, 0));
        assert_eq!(fresh_words(&idle, 101, true), (1, 0));
        // outside a quote, nothing counts
        let before = WORK.get();
        booking(&State::default(), false, 100, false);
        assert_eq!(WORK.get(), before);
    }

    /// The fill words `fill` counts in a quote, and nothing else.
    fn fill_words(fill: impl FnOnce()) -> u32 {
        let ((), work) = first(fill);
        assert_eq!(work, Work { fill_words: work.fill_words, ..Work::default() });
        work.fill_words
    }

    /// A fill leaving its slot resting writes its proceeds from zero when it holds none, and its
    /// accumulator when it is zero and the members hold a norm; a fresh slot's partial fill, its
    /// custody and its factor's word; a reserved output, the output side's first claim.
    #[test]
    fn test_a_fill_counts_the_words_it_writes_from_zero() {
        let word = |n: u64| U256::from(n);
        let never = ExecBucket { order_fixed_norm: word(9), ..ExecBucket::default() };
        assert_eq!(fill_words(|| filling(&never, word(3), false)), 2);
        // nothing kept: nothing written
        assert_eq!(fill_words(|| filling(&never, U256::ZERO, false)), 0);
        // no plain member: the accumulator stays
        assert_eq!(fill_words(|| filling(&ExecBucket::default(), word(3), false)), 1);
        let filled = ExecBucket { output_owed: word(4), yield_fill_acc: word(5), ..never };
        assert_eq!(fill_words(|| filling(&filled, word(3), false)), 0);
        // a lent slot's norm is its shares
        let lent = ExecBucket { order_norm_shares: word(2), ..ExecBucket::default() };
        assert_eq!(fill_words(|| filling(&lent, word(3), true)), 2);
        assert_eq!(fill_words(|| filling(&lent, word(3), false)), 1);

        let fresh = ExecBucket { pot_norm: word(9), ..ExecBucket::default() };
        assert_eq!(fill_words(|| fresh_custody(&fresh, word(3))), 2);
        // the whole pot debited: the custody word stays zero
        assert_eq!(fill_words(|| fresh_custody(&fresh, word(9))), 1);
        // a drained slot reopened FRESH keeps its stale custody and factor
        let reopened =
            ExecBucket { filled_yield_value: word(1), remaining_factor: word(8), ..fresh };
        assert_eq!(fill_words(|| fresh_custody(&reopened, word(3))), 0);
        assert_eq!(fill_words(|| fresh_custody(&ExecBucket { scale: 1, ..fresh }, word(3))), 1);
        assert_eq!(fill_words(|| fresh_custody(&ExecBucket { count: 1, ..fresh }, word(3))), 1);

        let fill =
            OrderFill { filled_input: word(2), kept_proceeds: word(3), ..OrderFill::default() };
        let mut state = State::default();
        assert_eq!(fill_words(|| claiming(&state, true, &fill)), 1);
        // the output side is the other one
        state.token[1].fill_claims_owed = word(1);
        assert_eq!(fill_words(|| claiming(&state, true, &fill)), 0);
        assert_eq!(fill_words(|| claiming(&state, false, &fill)), 1);
        // a fill that moved nothing, or kept nothing, reserves nothing
        let none = OrderFill { kept_proceeds: word(3), ..OrderFill::default() };
        assert_eq!(fill_words(|| claiming(&State::default(), true, &none)), 0);
        let moved =
            OrderFill { maker_output: word(2), kept_proceeds: word(3), ..OrderFill::default() };
        assert_eq!(fill_words(|| claiming(&State::default(), true, &moved)), 1);
        let kept_none = OrderFill { kept_proceeds: U256::ZERO, ..fill };
        assert_eq!(fill_words(|| claiming(&State::default(), true, &kept_none)), 0);

        // outside a quote, nothing counts
        let before = WORK.get();
        filling(&never, word(3), false);
        fresh_custody(&fresh, word(3));
        claiming(&State::default(), true, &fill);
        assert_eq!(WORK.get(), before);
    }

    /// A walk counts only when a tick may fill, with the ticks it collected; a lent fill only when
    /// it moves something; the check for loans due, each side holding loans.
    #[test]
    fn test_walks_lent_fills_and_loan_checks_count_on_their_own_predicates() {
        let ((), work) = first(|| {
            walk(0);
            walk(1);
            collected(7);
            collected(0);
        });
        assert_eq!(work, Work { walks: 1, collected: 7, ..Work::default() });
        let word = |n: u64| U256::from(n);
        let taken = OrderFill { filled_input: word(2), ..OrderFill::default() };
        let delivered = OrderFill { maker_output: word(2), ..OrderFill::default() };
        let ((), work) = first(|| {
            lent_leg(true, &taken);
            lent_leg(true, &delivered);
            lent_leg(false, &taken);
            lent_leg(true, &OrderFill::default());
        });
        assert_eq!(work, Work { lent_legs: 2, ..Work::default() });
        let ((), work) = first(|| {
            loan_sides(true, true);
            loan_sides(false, true);
            loan_sides(true, false);
            loan_sides(false, false);
        });
        assert_eq!(work, Work { loan_sides: 4, ..Work::default() });
        // outside a quote, nothing counts
        let before = WORK.get();
        walk(1);
        collected(3);
        lent_leg(true, &taken);
        loan_sides(true, true);
        assert_eq!(WORK.get(), before);
    }

    /// A dynamic LP fee counts when the pair's fee is dynamic, a price when it moves.
    #[test]
    fn test_fees_and_prices_count_on_their_own_predicates() {
        let ((), work) = first(|| {
            dynamic_fee(0);
            dynamic_fee(1);
            moved_price(U256::from(5), U256::from(5));
            moved_price(U256::from(5), U256::from(4));
        });
        assert_eq!(work, Work { dynamic_fees: 1, moved_prices: 1, ..Work::default() });
        // outside a quote, nothing counts
        let before = WORK.get();
        dynamic_fee(1);
        moved_price(U256::ZERO, U256::from(4));
        assert_eq!(WORK.get(), before);
    }

    /// A swap credits a pot once, from zero when nothing is left in its word, the part no borrower
    /// has paid included; the pot is warm for the next swap of the transaction, each side its own.
    #[test]
    fn test_a_fee_pot_counts_once_a_side() {
        let empty = Token::default();
        let paid = Token { protocol_fees_accumulated: U256::ONE, ..empty };
        let unpaid = Token { unrealized_interest_cut: U256::ONE, ..empty };
        let pots = |earlier: &Earlier, credits: &[(bool, Token)]| {
            let credit = || {
                for (is_token0, token) in credits {
                    fee_pot(*is_token0, token);
                }
            };
            let ((), work, next) = counted(earlier, credit);
            let (all, warm, fresh) = (work.fee_pots, work.warm_pots, work.fresh_pots);
            let only =
                Work { fee_pots: all, warm_pots: warm, fresh_pots: fresh, ..Work::default() };
            assert_eq!(work, only);
            ((all, warm, fresh), next)
        };
        let none = Earlier::default();
        assert_eq!(pots(&none, &[(false, empty)]).0, (1, 0, 1));
        assert_eq!(pots(&none, &[(false, paid)]).0, (1, 0, 0));
        assert_eq!(pots(&none, &[(false, unpaid)]).0, (1, 0, 0));
        // an interest cut, then the swap's own fee, in the same pot and in the other one
        assert_eq!(pots(&none, &[(false, empty), (false, paid)]).0, (1, 0, 1));
        let (both, next) = pots(&none, &[(true, paid), (false, empty)]);
        assert_eq!(both, (2, 0, 1));
        assert_eq!(pots(&next, &[(false, paid)]).0, (1, 1, 0));
        let (_, next) = pots(&none, &[(true, paid)]);
        assert_eq!(pots(&next, &[(false, paid)]).0, (1, 0, 0));
        // outside a quote, nothing counts
        let before = WORK.get();
        fee_pot(true, &empty);
        assert_eq!(WORK.get(), before);
        assert!(REACHED.take().is_empty());
    }

    /// A tick, a share or a loan tick is warm when an earlier swap of the transaction reached it on
    /// the same side: an order's fill or booking warms both, a share kept idle only another one, a
    /// preview only another one. What the swap itself reached is not.
    #[test]
    fn test_what_an_earlier_swap_reached_is_warm() {
        let state = grid(&[populated(100)]);
        let swap = || {
            order_tick(false, 100);
            order_tick(false, 100);
            booking(&state, true, 100, false);
            booking(&state, true, 7, true);
            preview(true, 3);
        };
        let ((), work, earlier) = counted(&Earlier::default(), swap);
        let warm = |work: Work| (work.warm_ticks, work.warm_bookings, work.warm_previews);
        assert_eq!((work.order_ticks, work.bookings, work.previews), (2, 2, 1));
        assert_eq!(warm(work), (0, 0, 0));
        assert_eq!(earlier.reached.len(), 4, "{earlier:?}");

        let ((), work, again) = counted(&earlier, swap);
        assert_eq!(warm(work), (2, 2, 1));
        assert_eq!(again, earlier);
        let after = |swap: &dyn Fn()| warm(counted(&earlier, swap).1);
        // back the other way: the ticks booked are filled, the ticks filled are booked
        assert_eq!(after(&|| order_tick(true, 100)), (1, 0, 0));
        assert_eq!(after(&|| booking(&state, false, 100, false)), (0, 1, 0));
        // another tick, another side, or another way
        assert_eq!(after(&|| order_tick(false, 101)), (0, 0, 0));
        assert_eq!(after(&|| order_tick(true, 7)), (0, 0, 0));
        assert_eq!(after(&|| booking(&state, true, 7, false)), (0, 0, 0));
        assert_eq!(after(&|| booking(&state, true, 100, true)), (0, 0, 0));
        assert_eq!(after(&|| preview(false, 3)), (0, 0, 0));
        assert_eq!(after(&|| preview(true, 100)), (0, 0, 0));

        // outside a quote, nothing is reached
        order_tick(false, 200);
        assert!(REACHED.take().is_empty());
    }

    /// A bitmap word an earlier swap of the transaction emptied held a bit when it began: setting
    /// one there again writes nothing from zero. One an earlier swap filled did not, even once
    /// emptied.
    #[test]
    fn test_a_bitmap_word_emptied_in_the_transaction_is_not_written_from_zero() {
        let words = |earlier: &Earlier, tick| {
            counted(earlier, || booking(&State::default(), false, tick, false))
                .1
                .bitmap_words
        };
        let after = |swap: &dyn Fn()| counted(&Earlier::default(), swap).2;
        assert_eq!(words(&Earlier::default(), 100), 2);
        let filled = after(&|| order_tick(false, 100));
        assert_eq!(words(&filled, 100), 0);
        // the tick's word, its region, then another side's
        assert_eq!(words(&filled, 150), 0);
        assert_eq!(words(&filled, 400), 1);
        assert_eq!(words(&after(&|| order_tick(true, 100)), 100), 2);
        // booked first, then filled: zero when the transaction began
        let booked = after(&|| booking(&State::default(), false, 100, false));
        let emptied = counted(&booked, || order_tick(false, 100)).2;
        assert_eq!(words(&emptied, 100), 2);
        // filled first, then booked and filled again
        let again = counted(&filled, || booking(&State::default(), false, 100, false)).2;
        assert_eq!(words(&again, 100), 0);
    }

    /// The earlier swaps of a transaction, one that ran `work`.
    fn after(work: Work) -> Earlier {
        Earlier::default().and(&work, vec![])
    }

    /// A later swap saves what an earlier one of its transaction warmed, and of what only some
    /// swaps run, what an earlier one ran too: the order book's walk and budgets, the flip's
    /// library, the check of the loans, the fee pots' event, the plan and the passes of a
    /// liquidation. Each lookup of the spot cache costs it more.
    #[test]
    fn test_a_later_swap_saves_what_an_earlier_one_ran() {
        let curve = Work { spot_lookups: 2, d_steps: 20, y_steps: 10, ..Work::default() };
        let saved = |work: Work, earlier: Work| {
            swap_gas(work, &Earlier::default()) - swap_gas(work, &after(earlier))
        };
        let always = WARM - 2 * LATER_LOOKUP;
        assert_eq!(saved(curve, curve), always);
        let back = Work { spot_lookups: 3, ..curve };
        assert_eq!(saved(back, curve), always - LATER_LOOKUP);
        for (ran, warm) in [
            (Work { walks: 1, collected: 3, ..curve }, WARM_WALK),
            (Work { budgets: 1, order_ticks: 1, partials: 1, ..curve }, WARM_BUDGETS),
            (Work { bookings: 2, ..curve }, FLIP),
            (Work { loan_sides: 2, ..curve }, WARM_LOANS),
            (Work { fee_pots: 1, ..curve }, WARM_FEE_EVENT),
            (Work { plans: 1, previews: 2, ..curve }, WARM_PLAN),
            (Work { passes: 3, loan_ticks: 4, ..curve }, WARM_SETTLE + WARM_FEE_EVENT),
        ] {
            assert_eq!(saved(ran, ran), always + warm, "{ran:?}");
            assert_eq!(saved(ran, curve), always, "{ran:?}");
            assert_eq!(saved(curve, ran), always, "{ran:?}");
            // two swaps before it, whichever ran it
            for (one, two) in [(ran, curve), (curve, ran)] {
                let earlier = after(one).and(&two, vec![]);
                let gas = swap_gas(ran, &earlier);
                assert_eq!(swap_gas(ran, &Earlier::default()) - gas, always + warm, "{ran:?}");
            }
        }
        let reached = Work { order_ticks: 3, bookings: 2, previews: 4, fee_pots: 2, ..curve };
        let warm =
            Work { warm_ticks: 3, warm_bookings: 2, warm_previews: 4, warm_pots: 1, ..reached };
        let earlier = after(curve);
        assert_eq!(
            swap_gas(reached, &earlier) - swap_gas(warm, &earlier),
            3 * WARM_TICK + 2 * WARM_BOOKING + 4 * WARM_PREVIEW + WARM_POT
        );
        assert_eq!(swap_gas(Work::default(), &earlier), SWAP - WARM);
    }

    /// A liquidation costs its plan and its first settling pass once, each later pass less.
    #[test]
    fn test_a_liquidation_pays_its_first_pass_once() {
        let gas = |plans, passes| {
            swap_gas(Work { plans, passes, ..Work::default() }, &Earlier::default()) - SWAP
        };
        assert_eq!(gas(1, 0), PLAN);
        assert_eq!(gas(2, 0), PLAN);
        assert_eq!(gas(1, 1), PLAN + SETTLE + FEE_EVENT);
        assert_eq!(gas(1, 4), PLAN + SETTLE + FEE_EVENT + 3 * LATER_PASS);
    }

    /// The gas of a swap that runs every step the port counts, first and later in its transaction:
    /// the fitted prices, pinned, which only a refit changes.
    #[test]
    fn test_a_swap_running_every_step_costs_the_fitted_prices() {
        let every = Work {
            spot_lookups: 3,
            d_steps: 20,
            y_steps: 14,
            cubic_seeds: 2,
            target_points: 4,
            inner_points: 3,
            dynamic_fees: 1,
            surcharges: 1,
            fee_pots: 2,
            warm_pots: 1,
            fresh_pots: 1,
            interest_sides: 2,
            moved_prices: 3,
            repegs: 1,
            budgets: 1,
            books: 1,
            boundaries: 1,
            order_ticks: 2,
            warm_ticks: 1,
            closes: 1,
            drains: 1,
            partials: 1,
            fill_words: 2,
            bookings: 2,
            warm_bookings: 1,
            joins: 1,
            fresh_words: 2,
            bitmap_words: 1,
            loan_sides: 2,
            plans: 1,
            previews: 3,
            warm_previews: 2,
            passes: 2,
            loan_ticks: 2,
            fresh_versions: 1,
            walks: 1,
            collected: 6,
            lent_legs: 1,
        };
        let cold =
            Work { warm_ticks: 0, warm_bookings: 0, warm_previews: 0, warm_pots: 0, ..every };
        assert_eq!(swap_gas(cold, &Earlier::default()), 958_470);
        assert_eq!(swap_gas(every, &after(every)), 716_760);
    }
}
