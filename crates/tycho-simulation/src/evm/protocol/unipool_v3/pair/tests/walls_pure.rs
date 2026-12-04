// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The walls' pure part against its source's own statements: the bitmap searches against their
//! NatSpec on random grids, the index maps on every int24, the tick id's layout, and the version
//! writers and the slot writers on the source's layout and revert rules.

use crate::evm::protocol::unipool_v3::pair::{
    bitmap::{self, NOT_FOUND},
    exec_versions::MAX_VERSION,
    execmath::{SLOT_DRAINED, SLOT_FRESH, SLOT_OPEN, SLOT_POT},
    revert::{PANIC_ASSERT, PANIC_OVERFLOW},
    slot::{self, PARKED},
    tickmath, ExecBucket, ExecGrid, LoanGrid, Revert, Token, U256,
};

/// SplitMix64: the tests' deterministic random source (no dependency).
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    /// Uniform in `[0, n)`.
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

fn index(tick: i32) -> u64 {
    tickmath::bitmap_index(tick).expect("an index")
}

fn tick_of(index: u64) -> i32 {
    tickmath::tick_from_index(U256::from(index)).expect("a tick")
}

/// The three searches keep the contract `UniPoolBitmap`'s NatSpec states
/// (UniPoolBitmap.sol:102-106, :143-147, :186-192) on random populated sets: `find_last_set` is the
/// highest set index in `[floor_index, up_to]`, `find_first_set` the lowest in `[from,
/// ceil_index]`, `search_start` a start no set bit lies strictly before (the search from it finding
/// what the search from `from` finds), `NOT_FOUND` only when none lies between the bounds; an exec
/// grid and a loan grid with the same bits answer alike.
#[test]
fn bitmap_searches_keep_their_contract() {
    let mut rng = Rng(20_261_202);
    // tick pools that put bits in HOME, beside it, in region 0 across the 0x8000 wrap, and at the
    // domain's ends
    let pools: [(i32, i32); 7] = [
        (-300, 300),
        (-40_000, 40_000),
        (-8_388_608, -8_355_000),
        (8_355_000, 8_388_607),
        (-8_355_840, -8_350_000),
        (-1_531_352, 6_765_297),
        (-70_000, -60_000),
    ];
    let mut queries = 0;
    for _ in 0..400 {
        let (mut g, mut lg) = (ExecGrid::default(), LoanGrid::default());
        for _ in 0..rng.below(40) {
            let (lo, hi) = pools[usize::try_from(rng.below(7)).expect("small")];
            let span = u64::try_from(i64::from(hi) - i64::from(lo) + 1).expect("a span");
            let tick =
                i32::try_from(i64::from(lo) + i64::try_from(rng.below(span)).expect("small"))
                    .expect("int24");
            bitmap::set(&mut g, index(tick)).expect("set");
            bitmap::set(&mut lg, index(tick)).expect("set");
            if rng.below(5) == 0 {
                // a tick the grid holds whose bit is clear (a closed sub-bucket's version keeps it)
                bitmap::unset(&mut g, index(tick)).expect("unset");
                bitmap::unset(&mut lg, index(tick)).expect("unset");
            }
        }
        let mut set: Vec<u64> = g
            .ticks
            .iter()
            .filter(|t| t.populated)
            .map(|t| index(t.tick))
            .collect();
        set.sort_unstable();
        let corners = [
            0, 0x7fff, 0x8000, 0xffff, 0x1_0000, 0x7f_ffff, 0x80_0000, 0x80_ffff, 0x81_0000,
            0xff_ffff,
        ];
        let probe = |rng: &mut Rng| -> u64 {
            match rng.below(4) {
                0 if !set.is_empty() => {
                    let i = set[usize::try_from(rng.below(set.len() as u64)).expect("small")];
                    (i + rng.below(3))
                        .saturating_sub(1)
                        .min(0xff_ffff)
                }
                1 => rng.below(1 << 24),
                2 => 0x80_0000 + rng.below(1 << 16) - (1 << 15),
                _ => corners[usize::try_from(rng.below(10)).expect("small")],
            }
        };
        for _ in 0..60 {
            let (a, b) = (probe(&mut rng), probe(&mut rng));
            queries += 1;
            for (x, y) in [
                (bitmap::find_last_set(&g, a, b), bitmap::find_last_set(&lg, a, b)),
                (bitmap::find_first_set(&g, a, b), bitmap::find_first_set(&lg, a, b)),
                (bitmap::search_start(&g, a, b, true), bitmap::search_start(&lg, a, b, true)),
                (bitmap::search_start(&g, a, b, false), bitmap::search_start(&lg, a, b, false)),
            ] {
                assert_eq!(x, y, "the loan grid's bitmap answers otherwise than the exec grid's at ({a:#x}, {b:#x})");
            }
            let want = set
                .iter()
                .copied()
                .filter(|&i| i >= b && i <= a)
                .max()
                .unwrap_or(NOT_FOUND);
            assert_eq!(
                bitmap::find_last_set(&g, a, b),
                Ok(want),
                "findLastSet({a:#x}, {b:#x}) on {set:?}"
            );
            let want = set
                .iter()
                .copied()
                .filter(|&i| i >= a && i <= b)
                .min()
                .unwrap_or(NOT_FOUND);
            assert_eq!(
                bitmap::find_first_set(&g, a, b),
                Ok(want),
                "findFirstSet({a:#x}, {b:#x}) on {set:?}"
            );
            for down in [false, true] {
                let (lo, hi) = if down { (b, a) } else { (a, b) };
                let any_between = set.iter().any(|&i| i >= lo && i <= hi);
                let start = bitmap::search_start(&g, a, b, down).expect("searchStart");
                if start == NOT_FOUND {
                    assert!(
                        !any_between,
                        "searchStart({a:#x}, {b:#x}, {down}) = NOT_FOUND with a set bit between"
                    );
                    continue;
                }
                for &i in &set {
                    let skipped = if down { i <= a && i > start } else { i >= a && i < start };
                    assert!(
                        !skipped,
                        "searchStart({a:#x}, {b:#x}, {down}) = {start:#x} skips set index {i:#x}"
                    );
                }
                if lo <= hi {
                    let (f1, f2) = if down {
                        (bitmap::find_last_set(&g, a, b), bitmap::find_last_set(&g, start, b))
                    } else {
                        (bitmap::find_first_set(&g, a, b), bitmap::find_first_set(&g, start, b))
                    };
                    assert_eq!(f1, f2, "searchStart({a:#x}, {b:#x}, {down}) = {start:#x}: the search from it differs");
                }
            }
        }
    }
    println!("400 random grids, {queries} queries of each search");
}

/// The two index maps keep their NatSpec on every int24 (UniPoolPairUtils.sol:186-205):
/// `bitmap_index` is below 2^24 and strictly decreasing on `[-8 355 840, 8 388 607]`,
/// `tick_from_index(bitmap_index(t)) == t`, and `tick_from_index` reads only the index's low 24
/// bits (bits past 64 included); the int16 ticks fill HOME (0x80).
#[test]
fn bitmap_index_is_inverted_and_tick_from_index_inverts_it() {
    let mut prev = 1u64 << 24;
    let high = U256::from(0xab_cdefu64) << 24 | U256::from(0x5eu8) << 200;
    for tick in -(1i32 << 23)..1 << 23 {
        let i = index(tick);
        assert!(i < 1 << 24, "bitmap_index({tick}) = {i:#x}, past 24 bits");
        assert_eq!(tick_of(i), tick, "tick_from_index(bitmap_index({tick}))");
        assert_eq!(
            tickmath::tick_from_index(U256::from(i) | high),
            Ok(tick),
            "reads past 24 bits at {tick}"
        );
        if tick >= -8_355_840 {
            assert!(
                i < prev,
                "bitmap_index not strictly decreasing at {tick}: {i:#x} after {prev:#x}"
            );
            prev = i;
        }
    }
    assert_eq!(
        (index(0), index(-32_768), index(32_767)),
        (0x80_7fff, 0x80_ffff, 0x80_0000),
        "int16 ticks in HOME"
    );
}

/// `tick_id` is `or(shl(232, tick), version)` on its corners: the tick's 24-bit two's complement on
/// top, the version untouched below.
#[test]
fn tick_id_layout() {
    let v = U256::from_str_radix("abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123", 16)
        .expect("a word");
    let low = (U256::ONE << 232) - U256::ONE;
    for (tick, top) in [
        (0, 0u64),
        (1, 1),
        (-1, 0xff_ffff),
        (-(1 << 23), 0x80_0000),
        ((1 << 23) - 1, 0x7f_ffff),
        (-49, 0xff_ffcf),
    ] {
        let id = tickmath::tick_id(tick, v).expect("an id");
        assert_eq!((id >> 232, id & low), (U256::from(top), v), "tick_id({tick})");
    }
}

/// The version writers keep the source's layout (UniPoolPairExecVersions.sol:9-13, :27-96): four
/// 64-bit legs from the low bits, the even tick's lent and non-lent then the odd tick's, two ticks
/// to a key that floors below zero; a bump moves a leg to `version + 1` untagged, its bucket the
/// new version's (zero) slot, and refuses `MAX_VERSION` with `SafeCastLib.Overflow` writing
/// nothing; a tag keeps the version, and a tag past 4 bits reaches the version bits; a writer
/// inserts an absent tick only when one of its legs becomes nonzero, and never sets its bit.
#[test]
fn exec_versions_writers_keep_the_layout() {
    let mut g = ExecGrid::default();
    assert_eq!(g.read(5, true), Ok((0, 0)));
    assert_eq!(g.load(5), Ok(U256::ZERO));
    g.set_tag(5, true, SLOT_OPEN)
        .expect("setTag");
    assert_eq!(g.ticks.len(), 1, "a tag inserts the tick");
    assert!(!g.ticks[0].populated, "a writer set the bit");
    // tick 5 is odd: its lent leg is bits 128-191, its tag the leg's low nibble
    assert_eq!(g.load(4), Ok(U256::from(u64::from(SLOT_OPEN)) << 128));
    assert_eq!(g.load(5), g.load(4), "ticks 4 and 5 share a word");
    assert_eq!(g.read(4, true), Ok((0, 0)));
    assert_eq!(g.read(5, true), Ok((0, SLOT_OPEN)));
    assert_eq!(g.read(5, false), Ok((0, 0)));

    g.sub(5, true).bucket.output_owed = U256::from(7u8);
    g.bump(5, true, 0).expect("bump");
    assert_eq!(g.read(5, true), Ok((1, 0)), "a bump clears the tag");
    assert_eq!(g.sub(5, true).bucket, ExecBucket::default(), "the new version's slot is zero");
    assert_eq!(g.load(5), Ok(U256::from(1u64 << 4) << 128));

    // a tag keeps the version and the bucket
    g.sub(5, true).bucket.output_owed = U256::from(9u8);
    g.set_tag(5, true, SLOT_POT | SLOT_FRESH)
        .expect("setTag");
    assert_eq!(g.read(5, true), Ok((1, SLOT_POT | SLOT_FRESH)));
    assert_eq!(g.sub(5, true).bucket.output_owed, U256::from(9u8));
    // a tag past 4 bits ORs into the version bits: version 1 | 1 = 1 keeps the bucket, 0x2f raises
    // it to 3
    g.set_tag(5, true, 0x1f)
        .expect("setTag");
    assert_eq!(g.read(5, true), Ok((1, 0xf)));
    assert_eq!(g.sub(5, true).bucket.output_owed, U256::from(9u8));
    g.set_tag(5, true, 0x2f)
        .expect("setTag");
    assert_eq!(g.read(5, true), Ok((3, 0xf)));
    assert_eq!(
        g.sub(5, true).bucket,
        ExecBucket::default(),
        "a raised version points at a zero slot"
    );

    // the version cap
    g.bump(-1, false, MAX_VERSION - 1)
        .expect("bump to the cap");
    assert_eq!(g.read(-1, false), Ok((MAX_VERSION, 0)));
    let before = g.clone();
    assert_eq!(g.bump(-1, false, MAX_VERSION), Err(Revert::Overflow));
    assert_eq!(g, before, "a refused bump wrote");
    // ticks -2 and -1 share key -1: -1 is odd, its non-lent leg bits 192-255
    assert_eq!(g.load(-2), g.load(-1));
    assert_eq!(g.load(-2), Ok(U256::from(MAX_VERSION << 4) << 192));
    assert_eq!(g.read(-2, false), Ok((0, 0)));
    assert_eq!(g.find(-2), Err(0), "a writer inserted the zero pair tick");

    // the four legs of one word
    let mut h = ExecGrid::default();
    h.set_tag(10, true, SLOT_OPEN)
        .expect("setTag");
    h.set_tag(10, false, SLOT_DRAINED)
        .expect("setTag");
    h.set_tag(11, true, SLOT_POT)
        .expect("setTag");
    h.set_tag(11, false, SLOT_FRESH)
        .expect("setTag");
    h.bump(11, false, 0).expect("bump");
    let want = U256::from_limbs([1, 2, 4, 1 << 4]);
    assert_eq!((h.load(10), h.load(11)), (Ok(want), Ok(want)));
    assert_eq!(
        crate::evm::protocol::unipool_v3::pair::exec_versions::leg(want, 11, false),
        Ok((1, 0))
    );
    assert_eq!(
        crate::evm::protocol::unipool_v3::pair::exec_versions::leg(want, 10, false),
        Ok((0, SLOT_DRAINED))
    );
    assert_eq!(
        crate::evm::protocol::unipool_v3::pair::exec_versions::leg(want, -9, true),
        Ok((0, SLOT_POT)),
        "an odd negative tick's leg"
    );
}

fn bucket() -> ExecBucket {
    ExecBucket {
        order_norm_shares: U256::from(3_000_000_007u64),
        remaining_factor: U256::from(10u64).pow(U256::from(27u8)),
        count: 2,
        scale: 0,
        output_owed: U256::from(1_234_567u64),
        filled_yield_value: U256::from(5_000_011u64),
        order_fixed_norm: U256::from(4_000_000_009u64),
        resting_shares: U256::from(77u8),
        order_yield_principal_norm: U256::from(2_999_999u64),
        pot_norm: U256::from(1_000_003u64),
        yield_fill_acc: U256::from(42u8),
    }
}

fn sides() -> (Token, Token) {
    let input = Token {
        order_balance: U256::from(9_000_000u64),
        lent_order_total: U256::from(5u8),
        ..Token::default()
    };
    let output = Token { fill_claims_owed: U256::from(8_000_000u64), ..Token::default() };
    (input, output)
}

/// The slot writers revert as the source does and write nothing then (on chain the revert unwinds
/// them): a parked slot's `Panic(0x01)` before anything else, the checked sums' `Panic(0x11)`, the
/// lent advance's `FullMulDivFailed` on a slot without norm; and they keep the source's layout on
/// the paths that return: a close parks the pot under `PARKED` with the accumulator in the leg's
/// norm word, keeps the live layout without claimants or for a pot at the tag, and a FRESH drain
/// books only the custody residue.
#[test]
fn slot_writers_revert_as_the_source_and_write_nothing_then() {
    let k = U256::from(1_000_000u64);
    // a parked slot refuses every live writer first
    let mut parked = bucket();
    parked.filled_yield_value = PARKED | U256::from(5u8);
    let p0 = parked;
    assert_eq!(parked.book_fill(k, k, false), Err(Revert::Panic(PANIC_ASSERT)));
    assert_eq!(parked.write_fresh_custody(k), Err(Revert::Panic(PANIC_ASSERT)));
    assert_eq!(parked.join_pot(k), Err(Revert::Panic(PANIC_ASSERT)));
    assert_eq!(parked.rescale_norms(true), Err(Revert::Panic(PANIC_ASSERT)));
    assert_eq!(parked.assert_live_slot(), Err(Revert::Panic(PANIC_ASSERT)));
    let (mut i, mut o) = sides();
    let (i0, o0) = (i, o);
    assert_eq!(
        slot::close(&mut i, &mut o, &mut parked, k, k, false),
        Err(Revert::Panic(PANIC_ASSERT))
    );
    assert_eq!(
        slot::drain(&mut i, &mut o, &mut parked, k, k, true),
        Err(Revert::Panic(PANIC_ASSERT))
    );
    assert_eq!((parked, &i, &o), (p0, &i0, &o0), "a refused writer wrote");
    // the readers' parked layout
    assert_eq!(parked.words(true), Ok((U256::from(5u8), U256::ZERO, p0.order_norm_shares)));
    assert_eq!(parked.acc(false), Ok(p0.order_fixed_norm));
    assert_eq!(parked.custody(), Ok(U256::ZERO));

    // the pot's checked sum reverts before the advance, and nothing moves
    let mut b = bucket();
    b.output_owed = U256::MAX;
    let b0 = b;
    assert_eq!(b.book_fill(U256::ONE, k, true), Err(Revert::Panic(PANIC_OVERFLOW)));
    assert_eq!(
        slot::close(&mut i, &mut o, &mut b, U256::ONE, k, false),
        Err(Revert::Panic(PANIC_OVERFLOW))
    );
    assert_eq!(
        slot::drain(&mut i, &mut o, &mut b, U256::ONE, k, false),
        Err(Revert::Panic(PANIC_OVERFLOW))
    );
    assert_eq!((b, &i, &o), (b0, &i0, &o0), "a reverted writer wrote");
    // a FRESH drain books no pot: the same bucket drains
    assert_eq!(slot::drain(&mut i, &mut o, &mut b, U256::ONE, U256::ZERO, true), Ok(()));
    assert_eq!(
        i.order_balance,
        i0.order_balance - b0.pot_norm,
        "a FRESH drain releases its pot norm as custody"
    );
    assert_eq!((b, &o), (b0, &o0));

    // a lent advance on a slot without norm: FullMulDivFailed, after the pot sum
    let mut b = bucket();
    b.order_norm_shares = U256::ZERO;
    let b0 = b;
    assert_eq!(b.book_fill(k, k, true), Err(Revert::FullMulDivFailed));
    assert_eq!(b, b0);
    // a non-lent advance on a slot without plain norm is zero: the accumulator stays
    let mut b = bucket();
    b.order_fixed_norm = U256::ZERO;
    b.book_fill(k, U256::from(11u8), false)
        .expect("bookFill");
    assert_eq!(
        (b.yield_fill_acc, b.output_owed),
        (bucket().yield_fill_acc, bucket().output_owed + k)
    );
    assert_eq!(b.filled_yield_value, bucket().filled_yield_value - U256::from(11u8));

    // checked sums of the other writers
    let mut b = bucket();
    b.filled_yield_value = U256::MAX >> 1;
    let b0 = b;
    assert_eq!(b.join_pot(U256::MAX >> 1), Ok(()), "2^255 − 2 fits");
    let mut b = b0;
    assert_eq!(b.join_pot(U256::MAX), Err(Revert::Panic(PANIC_OVERFLOW)));
    assert_eq!(b, b0);
    let mut b = bucket();
    b.order_fixed_norm = U256::MAX;
    let b0 = b;
    assert_eq!(b.rescale_norms(false), Err(Revert::Panic(PANIC_OVERFLOW)));
    assert_eq!(b.live_norm(false, true), Err(Revert::Panic(PANIC_OVERFLOW)));
    assert_eq!(b.live_norm(false, false), Ok(U256::MAX));
    assert_eq!(b, b0);

    // rescale: the non-lent total floors whole, the plain part keeps the unit the two floors drop
    let mut b = bucket();
    let (n, y, f, p) = b.rescale_norms(false).expect("rescale");
    assert_eq!((n, y), (U256::ZERO, U256::ZERO));
    assert_eq!(f, U256::from((4_000_000_009u64 + 1_000_003) / 1_000_000));
    assert_eq!(p, U256::ONE);
    assert_eq!((b.order_fixed_norm, b.pot_norm), (f - p, p));
    let mut b = bucket();
    let (n, y, f, p) = b.rescale_norms(true).expect("rescale");
    assert_eq!((n, y, f, p), (U256::from(3_000u64), U256::from(2u8), U256::ZERO, U256::ZERO));

    // a close with claimants parks; without them (non-lent, count 0) it keeps the live layout and
    // releases the pot
    let (mut i, mut o) = sides();
    let mut b = bucket();
    slot::close(&mut i, &mut o, &mut b, k, U256::from(11u8), true).expect("close");
    let adv = k * U256::from(10u64).pow(U256::from(39u8)) / bucket().order_norm_shares;
    assert_eq!(b.filled_yield_value, PARKED | (bucket().output_owed + k));
    assert_eq!(
        (b.order_norm_shares, b.output_owed, b.yield_fill_acc),
        (bucket().yield_fill_acc + adv, U256::ZERO, U256::ZERO)
    );
    assert_eq!((&i, &o), (&sides().0, &sides().1), "a lent close moves neither ledger");
    let mut b = bucket();
    b.count = 0;
    slot::close(&mut i, &mut o, &mut b, k, U256::from(11u8), false).expect("close");
    assert_eq!(b.filled_yield_value, U256::ZERO);
    assert_eq!(b.output_owed, U256::ZERO, "a memberless close's pot is released");
    assert_eq!(
        i.order_balance,
        sides().0.order_balance - (bucket().filled_yield_value - U256::from(11u8))
    );
    assert_eq!(o.fill_claims_owed, sides().1.fill_claims_owed - (bucket().output_owed + k));
    // a pot at the tag cannot park: the live layout keeps it
    let mut b = bucket();
    b.output_owed = PARKED - U256::ONE;
    slot::close(&mut i, &mut o, &mut b, U256::ONE, U256::ZERO, true).expect("close");
    assert_eq!((b.filled_yield_value, b.output_owed), (U256::ZERO, PARKED));
    // writeFreshCustody and clearDrained
    let mut b = bucket();
    b.write_fresh_custody(U256::from(3u8))
        .expect("writeFreshCustody");
    assert_eq!(b.filled_yield_value, bucket().pot_norm - U256::from(3u8));
    b.clear_drained().expect("clearDrained");
    assert_eq!((b.yield_fill_acc, b.order_fixed_norm), (U256::ZERO, U256::ZERO));
}
