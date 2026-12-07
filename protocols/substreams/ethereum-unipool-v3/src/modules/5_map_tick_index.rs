//! The ticks, shards and regions of each pair named for the first time in this block: each is
//! appended once to the index, so no list grows past the 256 entries of its level.

use std::collections::HashSet;

use anyhow::Result;
use substreams::store::{StoreGet, StoreGetInt64};

use crate::{
    modules::{region_key, regions_key, seen_keys, shard_key},
    pb::unipool::v3::{PairTxs, TickIndexEntries, TickIndexEntry},
};

#[substreams::handlers::map]
pub fn map_tick_index(pair_txs: PairTxs, seen: StoreGetInt64) -> Result<TickIndexEntries> {
    Ok(tick_index(&pair_txs, |key| seen.get_last(key)))
}

/// `first_seen` gives the block a key of `store_ticks_seen` was first set in.
pub fn tick_index(
    pair_txs: &PairTxs,
    first_seen: impl Fn(&str) -> Option<i64>,
) -> TickIndexEntries {
    let block = i64::try_from(pair_txs.block_number).expect("a block number fits an i64");
    let mut done = HashSet::new();
    let mut entries = Vec::new();
    for tx in &pair_txs.txs {
        for &tick in &tx.ticks {
            let [tick_seen, shard_seen, region_seen] = seen_keys(&tx.pair, tick);
            let (shard, region) = (tick >> 8, tick >> 16);
            for (seen, key, item) in [
                (region_seen, regions_key(&tx.pair), region.to_string()),
                (shard_seen, region_key(&tx.pair, region), shard.to_string()),
                (tick_seen, shard_key(&tx.pair, shard), tick.to_string()),
            ] {
                if first_seen(&seen) == Some(block) && done.insert(seen) {
                    entries.push(TickIndexEntry { key, item, ordinal: tx.begin_ordinal });
                }
            }
        }
    }
    TickIndexEntries { entries }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use crate::pb::unipool::v3::PairTx;

    /// Two ticks named in this block, one of them twice and in a region an earlier block named:
    /// each new tick, shard and region is appended once, the old region not again.
    #[test]
    fn test_appends_each_new_entry_once() {
        let pair = vec![0x11; 20];
        let tx = |ticks: Vec<i32>| PairTx {
            pair: pair.clone(),
            ticks,
            begin_ordinal: 3,
            ..Default::default()
        };
        let pair_txs =
            PairTxs { txs: vec![tx(vec![-49, -49]), tx(vec![-49, 300])], block_number: 10 };
        let mut first_seen: HashMap<String, i64> = HashMap::new();
        for tick in [-49, 300] {
            for key in seen_keys(&pair, tick) {
                first_seen.insert(key, 10);
            }
        }
        // region 0 (tick 300) was named before
        first_seen.insert(seen_keys(&pair, 300)[2].clone(), 4);
        let entries = tick_index(&pair_txs, |key| first_seen.get(key).copied()).entries;
        let got: Vec<(String, String)> = entries
            .into_iter()
            .map(|e| (e.key, e.item))
            .collect();
        let p = hex::encode(&pair);
        assert_eq!(
            got,
            vec![
                (format!("{p}:r"), "-1".to_string()),
                (format!("{p}:r-1"), "-1".to_string()),
                (format!("{p}:s-1"), "-49".to_string()),
                (format!("{p}:r0"), "1".to_string()),
                (format!("{p}:s1"), "300".to_string()),
            ]
        );
    }
}
