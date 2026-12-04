// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolBitmap` (pure over a grid): the three-level 24-bit bitmap of an exec or loan grid
//! (`TokenStorage.execBitmap`, `tickBitmap`) and its bounded searches, with solady 0.1.17's
//! `LibBit.fls` and `ffs` they run on.
//!
//! The bitmap's words (`map[index >> 8]`, `mid[region]`, `top`) are not fields of the state: they
//! are a function of the grid's ticks' `populated` flags (their only writers are `set` and `unset`,
//! one tick each, which keep "a `mid` bit set iff its map word is nonzero" and "a `top` bit set iff
//! its `mid` word is nonzero, [`HOME_REGION`] excepted"). [`Bitmap`] is a grid seen that way, its
//! ticks ascending with their bits; [`ExecGrid`] and [`LoanGrid`] are one. An index below 2^24 is
//! `region << 16 | word << 8 | bit`, and a tick's index is range-inverted
//! ([`crate::evm::protocol::unipool_v3::pair::tickmath::bitmap_index`]): a rising walk of ticks
//! runs down the indices. The ports read the three words as that function (`map_word`, `mid_word`,
//! `top_word`) and otherwise follow the source line by line (`UniPoolBitmap.sol`; `LibBit.sol` of
//! solady 0.1.17, its assembly opcode for opcode over
//! [`crate::evm::protocol::unipool_v3::pair::fixedpoint::evm`]).
//!
//! The domain. Every caller passes an index below 2^24: an index of `_calcBitmapIndex`
//! (UniPoolPairSweep.sol:1594-1595, UniPoolPairLiquidate.sol:1125-1127, :1601, :1664,
//! UniPoolPairState.sol:707, and every `set`/`unset`: UniPoolPairBorrow.sol:272,
//! UniPoolPairFlip.sol:724, :875, :881, UniPoolPairLimitOrder.sol:433, UniPoolPairLimitOrderExit.
//! sol:618, UniPoolPairMoveLoan.sol:318, :326, UniPoolPairRepay.sol:312, UniPoolPairSweep.sol:997,
//! UniPoolPairLiquidate.sol:1832 with a search's found index), or a search's result once it
//! is not `NOT_FOUND` (UniPoolPairSweep.sol:1599, :1605, :1616). So no map word past key `0xffff`
//! is ever written (they read zero), and the one read the state does not hold is `mid[region]` for
//! a region past 255: the slot after the `mid` array that `findLastSet` with `upTo >= 2^24` and
//! `findFirstSet` with `from >= 2^24` load (:118, :161), and that `set` and `unset` with such an
//! index write (:63-65, :90-92). There the port returns
//! [`crate::evm::protocol::unipool_v3::pair::revert::Internal::Unmodeled`] rather than a value the
//! chain might not return. Every other index of the `u64` domain is answered as the source answers
//! it: `floorIndex`, `ceilIndex` and `to` past 2^24 (a `ceilIndex` past it reverts `Panic(0x11)` in
//! `findFirstSet`'s `255 - ceilRegion`, :170), and `searchStart` whatever its bounds.

use ruint::uint;

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::evm::{
        self, add, and, byte, div, iszero, lt, mul, not, or, shl, shl_u, shr, shr_u, sub, xor,
    },
    revert::{Internal, PANIC_ARRAY_INDEX, PANIC_OVERFLOW},
    tickmath, ExecGrid, ExecTick, LoanGrid, LoanTick, Result, Revert, U256,
};

/// `UniPoolBitmap.NOT_FOUND` (UniPoolBitmap.sol:14), `type(uint256).max`: the `u64` maximum stands
/// for it (a found index is below 2^24).
pub const NOT_FOUND: u64 = u64::MAX;

/// `UniPoolBitmap.HOME_REGION` (UniPoolBitmap.sol:17): the region `top` never records and searches
/// always visit.
pub const HOME_REGION: u64 = 0x80;

/// `UniPoolBitmap.HOME_BIT` (UniPoolBitmap.sol:20), `uint256(1) << HOME_REGION`.
const HOME_BIT: U256 = U256::from_limbs([0, 0, 1, 0]);

/// The last region the `mid` array holds (`uint256[256] mid`, UniPoolBitmap.sol:29).
const LAST_REGION: u64 = 0xff;

/// The last map word a tick's bit can be in: the word of index `2^24 − 1`.
const LAST_WORD: u64 = 0xffff;

/// The first index of the bitmap's upper half, whose ticks are `[-8 355 840, 8 388 607]` (indices
/// `[0, 0x7fff]` hold ticks `[-8 388 608, -8 355 841]`): the index map is strictly decreasing on
/// each half.
const UPPER_HALF: u64 = 0x8000;

/// A grid seen as its `UniPoolBitmap`: its ticks ascending, each with its bit. Every tick whose bit
/// is set is in the grid (a grid holds every tick whose storage is not zero), so the bitmap's words
/// are a function of these.
pub trait Bitmap {
    /// The number of ticks the grid holds, set or not.
    fn ticks_len(&self) -> usize;

    /// The `i`-th tick of the grid, ascending, and whether its bit is set; `None` past the end.
    fn tick_at(&self, i: usize) -> Option<(i32, bool)>;

    /// Sets or clears `tick`'s bit. A tick absent from the grid has its bit clear: clearing it
    /// changes nothing, and setting it inserts the tick, every other word of it zero, at its place
    /// in the ascending order.
    fn set_populated(&mut self, tick: i32, populated: bool);
}

/// The index of `tick` in the ascending `ticks` (`Ok`), or where it would go (`Err`).
fn position<T>(
    ticks: &[T],
    tick: i32,
    of: impl Fn(&T) -> i32,
) -> core::result::Result<usize, usize> {
    ticks.binary_search_by(|t| of(t).cmp(&tick))
}

impl Bitmap for ExecGrid {
    fn ticks_len(&self) -> usize {
        self.ticks.len()
    }

    fn tick_at(&self, i: usize) -> Option<(i32, bool)> {
        self.ticks
            .get(i)
            .map(|t| (t.tick, t.populated))
    }

    fn set_populated(&mut self, tick: i32, populated: bool) {
        match position(&self.ticks, tick, |t| t.tick) {
            Ok(i) => {
                if let Some(t) = self.ticks.get_mut(i) {
                    t.populated = populated;
                }
            }
            Err(i) => {
                if populated {
                    self.ticks
                        .insert(i, ExecTick { tick, populated, ..ExecTick::default() });
                }
            }
        }
    }
}

impl Bitmap for LoanGrid {
    fn ticks_len(&self) -> usize {
        self.ticks.len()
    }

    fn tick_at(&self, i: usize) -> Option<(i32, bool)> {
        self.ticks
            .get(i)
            .map(|t| (t.tick, t.populated))
    }

    fn set_populated(&mut self, tick: i32, populated: bool) {
        match position(&self.ticks, tick, |t| t.tick) {
            Ok(i) => {
                if let Some(t) = self.ticks.get_mut(i) {
                    t.populated = populated;
                }
            }
            Err(i) => {
                if populated {
                    self.ticks
                        .insert(i, LoanTick { tick, populated, ..LoanTick::default() });
                }
            }
        }
    }
}

/// The low 64 bits of a word (a bit index or a small count the assembly computes).
fn low64(w: U256) -> u64 {
    let [l0, ..] = w.into_limbs();
    l0
}

/// A `u64` amount as the word an opcode takes.
fn w(x: u64) -> U256 {
    U256::from(x)
}

/// The tick of an index below 2^24 (the index map is a bijection of int24 onto `[0, 2^24)`).
fn tick_of(index: u64) -> i32 {
    tickmath::tick_from_index(w(index)).unwrap_or_default()
}

/// The index of a tick, below 2^24.
fn index_of(tick: i32) -> u64 {
    tickmath::bitmap_index(tick).unwrap_or_default()
}

/// The position of the first tick at or above `tick` in the ascending grid.
fn lower_tick(b: &impl Bitmap, tick: i32) -> usize {
    let (mut lo, mut hi) = (0usize, b.ticks_len());
    while lo < hi {
        let mid = lo.midpoint(hi);
        match b.tick_at(mid) {
            Some((t, _)) if t < tick => lo = mid.wrapping_add(1),
            _ => hi = mid,
        }
    }
    lo
}

/// Sets, in `acc`, bit `(index >> shift) & 0xff` of every populated tick whose index lies in `[lo,
/// hi]` (both below 2^24). On one half of the bitmap the index range is the tick range
/// `[tick_of(hi), tick_of(lo)]`, found by a binary search of the ascending ticks.
fn or_populated(b: &impl Bitmap, lo: u64, hi: u64, shift: u32, acc: &mut U256) {
    if lo < UPPER_HALF && hi >= UPPER_HALF {
        or_populated(b, lo, UPPER_HALF.wrapping_sub(1), shift, acc);
        or_populated(b, UPPER_HALF, hi, shift, acc);
        return;
    }
    let (lo_tick, hi_tick) = (tick_of(hi), tick_of(lo));
    let mut i = lower_tick(b, lo_tick);
    while let Some((tick, populated)) = b.tick_at(i) {
        if tick > hi_tick {
            break;
        }
        if populated {
            let bit = index_of(tick).wrapping_shr(shift) & 0xff;
            acc.set_bit(usize::try_from(bit).unwrap_or_default(), true);
        }
        i = i.wrapping_add(1);
    }
}

/// The storage word `map[word_index]` (LibBitmap's flat words, at `keccak256(wordIndex, b.slot)`):
/// bit `i & 0xff` of word `i >> 8` set exactly for the populated ticks. No index past 2^24 is ever
/// set (the module documentation), so a word past `0xffff` is zero. The state model's word, not a
/// port.
#[must_use]
pub fn map_word(b: &impl Bitmap, word_index: u64) -> U256 {
    let mut acc = U256::ZERO;
    if word_index <= LAST_WORD {
        let first = word_index.wrapping_shl(8);
        or_populated(b, first, first | 0xff, 0, &mut acc);
    }
    acc
}

/// The storage word `mid[region]` (`b.slot + 2 + region`): bit `w` set exactly when map word
/// `region << 8 | w` is nonzero. The state model's word, not a port.
///
/// # Errors
///
/// `Unmodeled` for a region past 255: a slot after the `mid` array, which the state does not hold.
pub fn mid_word(b: &impl Bitmap, region: u64) -> Result<U256> {
    mid_word_in(b, region, "UniPoolBitmap.mid")
}

/// [`mid_word`], its `Unmodeled` naming `function`, the reader that loads it.
fn mid_word_in(b: &impl Bitmap, region: u64, function: &'static str) -> Result<U256> {
    if region > LAST_REGION {
        return Err(Revert::Internal(Internal::Unmodeled(function)));
    }
    let mut acc = U256::ZERO;
    let first = region.wrapping_shl(16);
    or_populated(b, first, first | 0xffff, 8, &mut acc);
    Ok(acc)
}

/// `b.mid[region]`, a Solidity array access: `Panic(0x32)` past the array's 256 words.
fn mid_at(b: &impl Bitmap, region: u64) -> Result<U256> {
    if region > LAST_REGION {
        return Err(Revert::Panic(PANIC_ARRAY_INDEX));
    }
    mid_word(b, region)
}

/// The storage word `top` (`b.slot + 1`): bit `r` set exactly when `mid[r]` is nonzero, for every
/// region but [`HOME_REGION`], which it never records. The state model's word, not a port.
#[must_use]
pub fn top_word(b: &impl Bitmap) -> U256 {
    let mut acc = U256::ZERO;
    or_populated(b, 0, 0xff_ffff, 16, &mut acc);
    acc.set_bit(usize::try_from(HOME_REGION).unwrap_or_default(), false);
    acc
}

/// The index of `x`'s most significant set bit, counted from the least significant one; 256 when
/// `x` is zero.
///
/// port of LibBit.fls (solady 0.1.17, LibBit.sol:16), its assembly opcode for opcode.
///
/// # Errors
///
/// None: always `Ok`.
pub fn fls(x: U256) -> Result<u64> {
    // r := or(shl(8, iszero(x)), shl(7, lt(0xffffffffffffffffffffffffffffffff, x)))
    let mut r =
        or(shl_u(8, iszero(x)), shl_u(7, lt(uint!(0xffffffffffffffffffffffffffffffff_U256), x)));
    r = or(r, shl_u(6, lt(uint!(0xffffffffffffffff_U256), shr(r, x))));
    r = or(r, shl_u(5, lt(uint!(0xffffffff_U256), shr(r, x))));
    r = or(r, shl_u(4, lt(uint!(0xffff_U256), shr(r, x))));
    r = or(r, shl_u(3, lt(uint!(0xff_U256), shr(r, x))));
    // r := or(r, byte(and(0x1f, shr(shr(r, x), 0x8421084210842108cc6318c6db6d54be)),
    //     0x0706060506020504060203020504030106050205030304010505030400000000))
    r = or(
        r,
        byte(
            and(uint!(0x1f_U256), shr(shr(r, x), uint!(0x8421084210842108cc6318c6db6d54be_U256))),
            uint!(0x0706060506020504060203020504030106050205030304010505030400000000_U256),
        ),
    );
    Ok(low64(r))
}

/// The index of `x`'s least significant set bit (its trailing zeros); 256 when `x` is zero.
///
/// port of LibBit.ffs (solady 0.1.17, LibBit.sol:53), its assembly opcode for opcode.
///
/// # Errors
///
/// None: always `Ok`.
pub fn ffs(x: U256) -> Result<u64> {
    // x := and(x, add(not(x), 1)): the least significant bit alone
    let x = and(x, add(not(x), U256::ONE));
    // r := shl(5, shr(252, shl(shl(2, shr(250, mul(x, 0xb6db…ffff))), 0x8040…7077))): the upper 3
    // bits
    let r = shl_u(
        5,
        shr_u(
            252,
            shl(
                shl_u(
                    2,
                    shr_u(250, mul(x, uint!(0xb6db6db6ddddddddd34d34d349249249210842108c6318c639ce739cffffffff_U256))),
                ),
                uint!(0x8040405543005266443200005020610674053026020000107506200176117077_U256),
            ),
        ),
    );
    // r := or(r, byte(and(div(0xd76453e0, shr(r, x)), 0x1f), 0x001f…0405)): the lower 5 bits
    let r = or(
        r,
        byte(
            and(div(uint!(0xd76453e0_U256), shr(r, x)), uint!(0x1f_U256)),
            uint!(0x001f0d1e100c1d070f090b19131c1706010e11080a1a141802121b1503160405_U256),
        ),
    );
    Ok(low64(r))
}

/// Sets `index` in the map, its word's `mid` bit and, outside [`HOME_REGION`], its region's `top`
/// bit: on the state, the bit of the tick at `index` (the `mid` and `top` bits follow from the map
/// words).
///
/// port of UniPoolBitmap.set (UniPoolBitmap.sol:51).
///
/// # Errors
///
/// `Unmodeled` for an index of 2^24 or more, whose `mid` word lies past the array (the module
/// documentation).
pub fn set(b: &mut impl Bitmap, index: u64) -> Result<()> {
    if index.wrapping_shr(16) > LAST_REGION {
        return Err(Revert::Internal(Internal::Unmodeled("UniPoolBitmap.set")));
    }
    b.set_populated(tick_of(index), true);
    Ok(())
}

/// Unsets `index`, clearing its word's `mid` bit when the word empties and, outside
/// [`HOME_REGION`], its region's `top` bit when the region empties: on the state, the bit of the
/// tick at `index`.
///
/// port of UniPoolBitmap.unset (UniPoolBitmap.sol:79).
///
/// # Errors
///
/// `Unmodeled` for an index of 2^24 or more (the module documentation).
pub fn unset(b: &mut impl Bitmap, index: u64) -> Result<()> {
    if index.wrapping_shr(16) > LAST_REGION {
        return Err(Revert::Internal(Internal::Unmodeled("UniPoolBitmap.unset")));
    }
    b.set_populated(tick_of(index), false);
    Ok(())
}

/// The highest set index in `[floor_index, up_to]`, or [`NOT_FOUND`].
///
/// port of UniPoolBitmap.findLastSet (UniPoolBitmap.sol:107).
///
/// # Errors
///
/// `Unmodeled` for `up_to` of 2^24 or more (the module documentation); the `mid` array access's
/// `Panic(0x32)`, which no input reaches (the region is a set bit's).
pub fn find_last_set(b: &impl Bitmap, up_to: u64, floor_index: u64) -> Result<u64> {
    let mut word_index = up_to.wrapping_shr(8);
    let mut word = map_word(b, word_index);
    let mut region = 0u64;
    let mut mid = U256::ZERO;
    // word := and(word, shr(and(not(upTo), 0xff), not(0))): the word's bits at or below upTo's
    word = and(word, shr(w(!up_to & 0xff), U256::MAX));
    if word.is_zero() {
        // mid[region], keeping the region's words strictly below wordIndex
        region = up_to.wrapping_shr(16);
        mid = and(
            mid_word_in(b, region, "UniPoolBitmap.findLastSet")?,
            sub(shl(w(word_index & 0xff), U256::ONE), U256::ONE),
        );
    }
    if word.is_zero() {
        if mid.is_zero() {
            let floor_region = floor_index.wrapping_shr(16);
            if floor_region >= region {
                return Ok(NOT_FOUND);
            }
            // `top` omits HOME: HOME is always a candidate, and the only one whose mid word may be
            // zero regions = (b.top | HOME_BIT) & ~(type(uint256).max << region) &
            // (type(uint256).max << floorRegion)
            let mut regions = and(
                and(or(top_word(b), HOME_BIT), not(shl(w(region), U256::MAX))),
                shl(w(floor_region), U256::MAX),
            );
            loop {
                if regions.is_zero() {
                    return Ok(NOT_FOUND);
                }
                region = fls(regions)?;
                regions = xor(regions, shl(w(region), U256::ONE));
                mid = mid_at(b, region)?;
                if !mid.is_zero() {
                    break;
                }
            }
        }
        // the mid invariant guarantees the word is nonzero
        word_index = region.wrapping_shl(8) | fls(mid)?;
        word = map_word(b, word_index);
    }
    let index = word_index.wrapping_shl(8) | fls(word)?;
    Ok(if index < floor_index { NOT_FOUND } else { index })
}

/// The lowest set index in `[from, ceil_index]`, or [`NOT_FOUND`].
///
/// port of UniPoolBitmap.findFirstSet (UniPoolBitmap.sol:148).
///
/// # Errors
///
/// `Unmodeled` for `from` of 2^24 or more (the module documentation); `Panic(0x11)` from `255 -
/// ceilRegion` when the search reaches the region mask with `ceil_index` of 2^24 or more; the `mid`
/// array access's `Panic(0x32)`, which no input reaches.
pub fn find_first_set(b: &impl Bitmap, from: u64, ceil_index: u64) -> Result<u64> {
    let mut word_index = from.wrapping_shr(8);
    let mut word = map_word(b, word_index);
    let mut region = 0u64;
    let mut mid = U256::ZERO;
    // word := and(word, shl(and(from, 0xff), not(0))): the word's bits at or above from's
    word = and(word, shl(w(from & 0xff), U256::MAX));
    if word.is_zero() {
        // mid[region], keeping the region's words strictly above wordIndex: a shift by 256 (the
        // region's last word) yields 0, exactly "nothing above"
        region = from.wrapping_shr(16);
        let above = add(w(word_index & 0xff), U256::ONE);
        mid = shl(above, shr(above, mid_word_in(b, region, "UniPoolBitmap.findFirstSet")?));
    }
    if word.is_zero() {
        if mid.is_zero() {
            let ceil_region = ceil_index.wrapping_shr(16);
            if ceil_region <= region {
                return Ok(NOT_FOUND);
            }
            // `top` omits HOME: HOME is always a candidate, and the only one whose mid word may be
            // zero regions = (b.top | HOME_BIT) & (type(uint256).max << (region + 1)) &
            // (type(uint256).max >> (255 - ceilRegion)): two checked uint256 operations, left to
            // right
            let above_region = region
                .checked_add(1)
                .ok_or(Revert::Panic(PANIC_OVERFLOW))?;
            let below_ceil = LAST_REGION
                .checked_sub(ceil_region)
                .ok_or(Revert::Panic(PANIC_OVERFLOW))?;
            let mut regions = and(
                and(or(top_word(b), HOME_BIT), shl(w(above_region), U256::MAX)),
                shr(w(below_ceil), U256::MAX),
            );
            loop {
                if regions.is_zero() {
                    return Ok(NOT_FOUND);
                }
                region = ffs(regions)?;
                regions = xor(regions, shl(w(region), U256::ONE));
                mid = mid_at(b, region)?;
                if !mid.is_zero() {
                    break;
                }
            }
        }
        // the mid invariant guarantees the word is nonzero
        word_index = region.wrapping_shl(8) | ffs(mid)?;
        word = map_word(b, word_index);
    }
    let index = word_index.wrapping_shl(8) | ffs(word)?;
    Ok(if index > ceil_index { NOT_FOUND } else { index })
}

/// Where a search from `from` toward `to` (down: to lower indices) can start, read from the
/// summaries: `from`, or the near end of the nearest populated word past `from`'s; [`NOT_FOUND`]
/// only when no bit between the two is set.
///
/// port of UniPoolBitmap.searchStart (UniPoolBitmap.sol:193).
///
/// # Errors
///
/// None on any `u64` bounds: the regions it loads are set bits of a mask within 256 (the module
/// documentation).
pub fn search_start(b: &impl Bitmap, from: u64, to: u64, down: bool) -> Result<u64> {
    let mut region = from.wrapping_shr(16);
    let mut mid = U256::ZERO;
    let mut regions = U256::ZERO;
    // the words of from's region from its word on, that word included: it is not read
    let word_bit = from.wrapping_shr(8) & 0xff;
    let mut words = shl(w(word_bit), U256::MAX);
    if down {
        words = shr(w(word_bit ^ 0xff), U256::MAX);
    }
    // HOME, which `top` omits, reads its mid word first; any other region reads `top` first
    let mut near = region;
    if region == HOME_REGION {
        mid = and(mid_word_in(b, HOME_REGION, "UniPoolBitmap.searchStart")?, words);
        near = region.wrapping_add(1);
        if down {
            near = region.wrapping_sub(1);
        }
    }
    // the candidate regions left between the bounds: `top | HOME_BIT` over [lo, hi]
    if mid.is_zero() {
        let (mut lo, mut hi) = (near, to.wrapping_shr(16));
        if down {
            (lo, hi) = (hi, near);
        }
        if lo <= hi {
            regions = and(
                or(top_word(b), HOME_BIT),
                and(shr(w(hi ^ 0xff), U256::MAX), shl(w(lo), U256::MAX)),
            );
        }
    }
    while mid.is_zero() {
        if regions.is_zero() {
            return Ok(NOT_FOUND);
        }
        let r = fls(nearest(regions, down))?;
        // region r, nearest first and once: its mid word, cut to `words` in from's region; region
        // then steps to r
        regions = xor(regions, shl(w(r), U256::ONE));
        mid = mid_word_in(b, r, "UniPoolBitmap.searchStart")?;
        if r == region {
            mid = and(mid, words);
        }
        region = r;
    }
    let mut start = region.wrapping_shl(16) | fls(nearest(mid, down))?.wrapping_shl(8);
    // the word's near end, its top bit going down; from itself in from's own word
    if down {
        start |= 0xff;
    }
    if down != (start < from) {
        start = from;
    }
    Ok(start)
}

/// `x` going down, its lowest bit alone going up: either way [`fls`] finds the nearest bit.
///
/// port of UniPoolBitmap._nearest (UniPoolBitmap.sol:249): `x_ := x; if iszero(down) { x_ := and(x,
/// sub(0, x)) }`.
fn nearest(x: U256, down: bool) -> U256 {
    if down {
        x
    } else {
        and(x, evm::sub(U256::ZERO, x))
    }
}
