//! Every tick a pair's logs ever named, in three levels: `{pair}:r` lists its regions,
//! `{pair}:r{region}` the region's shards, `{pair}:s{shard}` the shard's ticks.

use substreams::store::{Appender, StoreAppend};

use crate::pb::unipool::v3::TickIndexEntries;

#[substreams::handlers::store]
pub fn store_tick_index(entries: TickIndexEntries, store: StoreAppend<String>) {
    for entry in entries.entries {
        store.append(entry.ordinal, entry.key, entry.item);
    }
}
