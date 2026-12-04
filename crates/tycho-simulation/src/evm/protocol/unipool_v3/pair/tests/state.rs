// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The state model: a clone shares nothing, the end of a transaction clears the scratch (the flash
//! loan outstanding included), and the grid model's own operations (the bitmap's view of a grid, an
//! exec grid's slot access) keep every grid ascending, a tick present exactly when one of its words
//! is not zero.

use crate::evm::protocol::unipool_v3::pair::{
    bitmap::Bitmap, CellAt, ExecGrid, ExecTick, FlashOut, LoanGrid, LoanTick, State, U256,
};

/// A write to a clone's grids, cells or scalars never reaches the state it was cloned from.
#[test]
fn clone_shares_nothing() {
    let mut s = State::default();
    s.exec[0].ticks = vec![ExecTick { tick: -49, populated: true, ..ExecTick::default() }];
    s.exec[1].ticks = vec![ExecTick { tick: -34, populated: true, ..ExecTick::default() }];
    s.loans[0].ticks =
        vec![LoanTick { tick: 7, populated: true, version: 1, ..LoanTick::default() }];
    s.cells = vec![CellAt { tick: -49, ..CellAt::default() }];
    s.token[0].pricing_reserve = U256::from(5u8);
    let before = s.clone();

    let mut c = s.clone();
    c.exec[0].ticks[0].dead.bucket.pot_norm = U256::from(1u8);
    c.exec[1].ticks[0].populated = false;
    c.loans[0].ticks[0].version = 2;
    c.cells[0].cell.generation = 3;
    c.token[0].pricing_reserve = U256::from(6u8);
    assert_eq!(s, before, "a write to the clone reached the source");
}

/// `end_transaction` clears every transient word, as the end of a transaction does on chain.
#[test]
fn end_transaction_clears_the_scratch() {
    let mut s = State::default();
    s.tx.parked = [true, false];
    s.tx.debt_booked = [false, true];
    s.tx.spot_cache = Some(crate::evm::protocol::unipool_v3::pair::SpotCache {
        key: crate::evm::protocol::unipool_v3::pair::SpotKey::default(),
        status: crate::evm::protocol::unipool_v3::pair::curve::Priceability::Priced,
        d: U256::from(1u8),
        live_spot_wad: U256::from(1u8),
    });
    s.tx.flash = FlashOut { token: [0xa0; 20], amount: U256::from(1_000_000_001u64) };
    s.end_transaction();
    assert_eq!(
        s.tx,
        crate::evm::protocol::unipool_v3::pair::TxScratch::default(),
        "end_transaction left transient storage behind"
    );
}

/// The bitmap's view of a grid: ticks ascending with their bits; setting an absent tick's bit
/// inserts it in order, clearing an absent one changes nothing, clearing a present one keeps the
/// tick (its other words may not be zero).
#[test]
fn a_grid_seen_as_its_bitmap() {
    let mut g = ExecGrid::default();
    for t in [5, -3, 9, 0] {
        g.set_populated(t, true);
    }
    let seen: Vec<_> = (0..g.ticks_len())
        .filter_map(|i| g.tick_at(i))
        .collect();
    assert_eq!(seen, vec![(-3, true), (0, true), (5, true), (9, true)]);
    assert_eq!(g.tick_at(4), None);
    g.set_populated(7, false);
    assert_eq!(g.ticks_len(), 4, "clearing an absent tick inserted it");
    g.set_populated(0, false);
    assert_eq!(g.tick_at(1), Some((0, false)), "clearing a present tick dropped it");
    g.set_populated(0, true);
    assert_eq!(g.tick_at(1), Some((0, true)));

    let mut l = LoanGrid::default();
    for t in [100, -200, 50] {
        l.set_populated(t, true);
    }
    let seen: Vec<_> = (0..l.ticks_len())
        .filter_map(|i| l.tick_at(i))
        .collect();
    assert_eq!(seen, vec![(-200, true), (50, true), (100, true)]);
    l.set_populated(1, false);
    assert_eq!(l.ticks_len(), 3);
}

/// An exec grid's slot access: `find` is the tick's index or its insertion point; `sub` inserts an
/// absent tick all zero, in order, and returns the requested leg, the same slot on a second access.
#[test]
fn an_exec_grids_slot_access() {
    let mut g = ExecGrid::default();
    g.set_populated(4, true);
    g.set_populated(-4, true);
    assert_eq!(g.find(-4), Ok(0));
    assert_eq!(g.find(0), Err(1));
    assert_eq!(g.find(8), Err(2));
    g.sub(0, true).version = 3;
    g.sub(0, false).tag = 1;
    let ticks: Vec<i32> = g.ticks.iter().map(|t| t.tick).collect();
    assert_eq!(ticks, vec![-4, 0, 4]);
    let t = &g.ticks[1];
    assert!(!t.populated, "a slot access set the bit");
    assert_eq!((t.lent.version, t.lent.tag, t.dead.version, t.dead.tag), (3, 0, 0, 1));
    g.sub(0, true).version += 1;
    assert_eq!(g.ticks.len(), 3, "a second access inserted the tick again");
    assert_eq!(g.ticks[1].lent.version, 4);
}
