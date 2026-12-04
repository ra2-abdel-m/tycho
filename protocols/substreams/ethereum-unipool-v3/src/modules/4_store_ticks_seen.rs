//! The block in which each tick, shard (`tick >> 8`) and region (`tick >> 16`) of a pair was first
//! named by one of its logs, so `map_tick_index` appends each to the index once.

use substreams::store::{StoreNew, StoreSetIfNotExists, StoreSetIfNotExistsInt64};

use crate::{modules::seen_keys, pb::unipool::v3::PairTxs};

#[substreams::handlers::store]
pub fn store_ticks_seen(pair_txs: PairTxs, store: StoreSetIfNotExistsInt64) {
    let block = i64::try_from(pair_txs.block_number).expect("a block number fits an i64");
    for tx in pair_txs.txs {
        for tick in tx.ticks {
            for key in seen_keys(&tx.pair, tick) {
                store.set_if_not_exists(tx.begin_ordinal, key, &block);
            }
        }
    }
}
