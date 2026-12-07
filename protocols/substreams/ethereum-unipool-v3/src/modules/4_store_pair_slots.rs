//! Every pair slot ever written, under `{pair}{slot}`, at the ordinal of its last write in each
//! transaction: read back at a transaction's first ordinal, it is the pair's storage before that
//! transaction. A pair's storage is all zero before its creation (it is created by CREATE2 and has
//! no code before), and the package starts before the first pair, so it holds every nonzero slot.
//!
//! And which slots are each named tick's own: when a naming event of the pair first names a tick
//! in a block, a marker under `{pair}:t{tick}` and the owner of each of the tick's 9 static slots
//! under `{pair}:o{slot}` (`owners.rs`). A key's value depends on the key alone, so a tick named
//! again writes the same values, and none is ever removed.

use std::collections::HashSet;

use substreams::store::{StoreNew, StoreSet, StoreSetRaw};

use crate::{
    modules::{named_key, owner_key, slot_key},
    owners::static_owners,
    pb::unipool::v3::PairTxs,
};

#[substreams::handlers::store]
pub fn store_pair_slots(pair_txs: PairTxs, store: StoreSetRaw) {
    for (ordinal, key, value) in pair_slot_writes(&pair_txs) {
        store.set(ordinal, key, &value);
    }
}

/// The block's operations, in ordinal order: for each transaction, at its first ordinal, the marker
/// and the 9 static owners of each tick its naming events name for the first time in the block,
/// then its writes. A transaction's writes all come after its first ordinal, so a read at that
/// ordinal stops before them whether or not the store sorts its deltas.
pub fn pair_slot_writes(pair_txs: &PairTxs) -> Vec<(u64, String, Vec<u8>)> {
    let mut named = HashSet::new();
    let mut out = Vec::new();
    for tx in &pair_txs.txs {
        for &tick in &tx.ticks {
            if !named.insert((tx.pair.as_slice(), tick)) {
                continue;
            }
            out.push((tx.begin_ordinal, named_key(&tx.pair, tick), tick.to_be_bytes().to_vec()));
            out.extend(
                static_owners(tick)
                    .into_iter()
                    .map(|(slot, owner)| {
                        (tx.begin_ordinal, owner_key(&tx.pair, &slot), owner.encode())
                    }),
            );
        }
        out.extend(
            tx.writes
                .iter()
                .map(|w| (w.ordinal, slot_key(&tx.pair, &w.slot), w.value.clone())),
        );
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pb::unipool::v3::{PairTx, SlotWrite};

    /// Two transactions of one pair naming -49, then a third naming 451: -49 is registered once,
    /// at the first one's first ordinal, before that transaction's write; every operation's ordinal
    /// is at least the one before it.
    #[test]
    fn test_registers_each_named_tick_once_per_block_before_its_writes() {
        let pair = vec![0x11; 20];
        let tx = |begin: u64, ticks: Vec<i32>| PairTx {
            pair: pair.clone(),
            writes: vec![SlotWrite {
                slot: vec![begin as u8; 32],
                value: vec![1; 32],
                ordinal: begin + 1,
            }],
            ticks,
            begin_ordinal: begin,
            ..Default::default()
        };
        let pair_txs = PairTxs {
            txs: vec![tx(3, vec![-49, -49]), tx(10, vec![-49]), tx(20, vec![451])],
            block_number: 7,
        };
        let ops = pair_slot_writes(&pair_txs);
        assert_eq!(ops.len(), 10 + 1 + 1 + 10 + 1);
        assert!(ops.windows(2).all(|w| w[0].0 <= w[1].0));
        assert_eq!(ops[0], (3, named_key(&pair, -49), (-49i32).to_be_bytes().to_vec()));
        let owners: Vec<_> = static_owners(-49)
            .into_iter()
            .map(|(slot, owner)| (3, owner_key(&pair, &slot), owner.encode()))
            .collect();
        assert_eq!(ops[1..10], owners);
        assert_eq!(ops[10], (4, slot_key(&pair, &[3; 32]), vec![1; 32]));
        assert_eq!(ops[11], (11, slot_key(&pair, &[10; 32]), vec![1; 32]));
        assert_eq!(ops[12], (20, named_key(&pair, 451), 451i32.to_be_bytes().to_vec()));
        assert_eq!(ops[22].0, 21);
    }
}
