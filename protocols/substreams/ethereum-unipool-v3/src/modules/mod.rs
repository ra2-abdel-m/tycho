#[path = "1_map_pairs_created.rs"]
pub mod map_pairs_created;

#[path = "1_map_upgrades.rs"]
pub mod map_upgrades;

#[path = "2_store_pairs.rs"]
pub mod store_pairs;

#[path = "2_store_implementation.rs"]
pub mod store_implementation;

#[path = "3_map_pair_txs.rs"]
pub mod map_pair_txs;

#[path = "3_map_balance_deltas.rs"]
pub mod map_balance_deltas;

#[path = "4_store_pair_slots.rs"]
pub mod store_pair_slots;

#[path = "4_store_ticks_seen.rs"]
pub mod store_ticks_seen;

#[path = "4_store_balances.rs"]
pub mod store_balances;

#[path = "5_map_tick_index.rs"]
pub mod map_tick_index;

#[path = "6_store_tick_index.rs"]
pub mod store_tick_index;

#[path = "7_map_protocol_changes.rs"]
pub mod map_protocol_changes;

/// The store key of a pair, by address.
pub fn pair_key(address: &[u8]) -> String {
    format!("pair:{}", hex::encode(address))
}

/// The store key of the pair at a position of the factory's list.
pub fn index_key(index: u64) -> String {
    format!("index:{index}")
}

/// The store key of a token of some pair, by address.
pub fn token_key(address: &[u8]) -> String {
    format!("token:{}", hex::encode(address))
}

/// A component id: the pair's address, `0x`-prefixed lowercase hex.
pub fn component_id(address: &[u8]) -> String {
    format!("0x{}", hex::encode(address))
}

/// The store key of one pair slot.
pub fn slot_key(pair: &[u8], slot: &[u8]) -> String {
    format!("{}{}", hex::encode(pair), hex::encode(slot))
}

/// The store key of the marker that a naming event of the pair named `tick` (`store_pair_slots`).
pub fn named_key(pair: &[u8], tick: i32) -> String {
    format!("{}:t{tick}", hex::encode(pair))
}

/// The store key of the owner of one pair slot, one of a named tick's own (`owners.rs`).
pub fn owner_key(pair: &[u8], slot: &[u8]) -> String {
    format!("{}:o{}", hex::encode(pair), hex::encode(slot))
}

/// The tick index's keys: a pair's regions (`tick >> 16`), a region's shards (`tick >> 8`), a
/// shard's ticks. Every list holds at most 256 entries.
pub fn regions_key(pair: &[u8]) -> String {
    format!("{}:r", hex::encode(pair))
}

pub fn region_key(pair: &[u8], region: i32) -> String {
    format!("{}:r{region}", hex::encode(pair))
}

pub fn shard_key(pair: &[u8], shard: i32) -> String {
    format!("{}:s{shard}", hex::encode(pair))
}

/// The keys `store_ticks_seen` marks for a tick: the tick, its shard and its region.
pub fn seen_keys(pair: &[u8], tick: i32) -> [String; 3] {
    let p = hex::encode(pair);
    [format!("{p}:t{tick}"), format!("{p}:s{}", tick >> 8), format!("{p}:r{}", tick >> 16)]
}
