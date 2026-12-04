//! Every pair slot ever written, under `{pair}{slot}`, at the ordinal of its last write in each
//! transaction: read back at a transaction's first ordinal, it is the pair's storage before that
//! transaction. A pair's storage is all zero before its creation (it is created by CREATE2 and has
//! no code before), and the package starts before the first pair, so it holds every nonzero slot.

use substreams::store::{StoreNew, StoreSet, StoreSetRaw};

use crate::{modules::slot_key, pb::unipool::v3::PairTxs};

#[substreams::handlers::store]
pub fn store_pair_slots(pair_txs: PairTxs, store: StoreSetRaw) {
    for tx in pair_txs.txs {
        for write in tx.writes {
            store.set(write.ordinal, slot_key(&tx.pair, &write.slot), &write.value);
        }
    }
}
