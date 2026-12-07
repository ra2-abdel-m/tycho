//! Replays every transaction of the three pairs up to 4 December 2026 through the modules, and
//! checks the attributes and balances the indexer then holds against the pairs' state read on
//! chain.
//!
//! A fixture (`tests/fixtures/`) holds, per block and transaction, the pairs' storage changes
//! (`debug_traceTransaction`, `prestateTracer` in diff mode) and the logs the modules read, and the
//! state of each pair after its last transaction (storage and `balanceOf`, by RPC).

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use substreams::{
    pb::substreams::{store_delta::Operation, StoreDelta, StoreDeltas},
    scalar::BigInt,
};
use substreams_ethereum::pb::eth::v2 as eth;
use tycho_substreams::prelude::{BlockChanges, ChangeType};

use crate::{
    layout::Word,
    modules::{
        component_id, index_key,
        map_balance_deltas::{balance_deltas, pair_tokens},
        map_pair_txs::pair_txs,
        map_pairs_created::pairs_created,
        map_protocol_changes::{block_changes, to_word, Reads},
        map_tick_index::tick_index,
        map_upgrades::upgrades,
        pair_key, seen_keys, slot_key, token_key,
    },
    pb::unipool::v3::Pair,
};

const IMPLEMENTATION: &str = "0xe9a6bec51b484f5eb55b0528616e4378fa3080d7";

/// A word standing for a contract the package does not index, and the topic of `Upgraded(address)`.
const FOREIGN: &str = "0x0000000000000000000000000000000000000000000000000000000000000000";
const UPGRADED: &str = "0xbc7cd75a20ee27fd9adebab32041f755214dbc6bffa90cc0225b39da2e5c2d3b";

#[derive(Deserialize)]
struct History {
    factory: String,
    beacon: String,
    blocks: Vec<HistoryBlock>,
    pairs: BTreeMap<String, Indexed>,
}

#[derive(Deserialize)]
struct HistoryBlock {
    number: u64,
    transactions: Vec<HistoryTx>,
}

#[derive(Deserialize)]
struct HistoryTx {
    index: u32,
    /// Address, slot, value.
    writes: Vec<[String; 3]>,
    logs: Vec<Log>,
}

#[derive(Clone, Deserialize)]
struct Log {
    address: String,
    topics: Vec<String>,
    data: String,
}

/// What the indexer holds for a pair: hex attributes by name, decimal balances by token.
#[derive(Debug, Default, PartialEq, Deserialize)]
struct Indexed {
    attributes: BTreeMap<String, String>,
    balances: BTreeMap<String, String>,
}

fn bytes(hex: &str) -> Vec<u8> {
    hex::decode(hex.trim_start_matches("0x")).expect("fixture hex")
}

fn prefixed(value: &[u8]) -> String {
    format!("0x{}", hex::encode(value))
}

/// The block as Firehose sends it: one call per transaction, ordinals increasing. A contract the
/// modules do not index logs two copies of every log, and an `Upgraded`.
fn firehose_block(block: &HistoryBlock) -> eth::Block {
    let mut ordinal = 0;
    let mut next = || {
        ordinal += 1;
        ordinal
    };
    let transaction_traces = block
        .transactions
        .iter()
        .map(|tx| {
            let begin_ordinal = next();
            let storage_changes = tx
                .writes
                .iter()
                .map(|[address, slot, value]| eth::StorageChange {
                    address: bytes(address),
                    key: bytes(slot),
                    new_value: bytes(value),
                    ordinal: next(),
                    ..Default::default()
                })
                .collect();
            let upgraded = Log {
                address: FOREIGN.into(),
                topics: vec![UPGRADED.into(), FOREIGN.into()],
                data: String::new(),
            };
            let logs: Vec<eth::Log> = tx
                .logs
                .iter()
                .flat_map(|log| {
                    let foreign = Log { address: FOREIGN.into(), ..log.clone() };
                    [log.clone(), foreign.clone(), foreign]
                })
                .chain([upgraded])
                .map(|log| eth::Log {
                    address: bytes(&log.address),
                    topics: log
                        .topics
                        .iter()
                        .map(|t| bytes(t))
                        .collect(),
                    data: bytes(&log.data),
                    ordinal: next(),
                    ..Default::default()
                })
                .collect();
            eth::TransactionTrace {
                hash: vec![u8::try_from(tx.index % 256).unwrap(); 32],
                index: tx.index,
                status: 1,
                begin_ordinal,
                end_ordinal: next(),
                calls: vec![eth::Call {
                    storage_changes,
                    logs: logs.clone(),
                    ..Default::default()
                }],
                receipt: Some(eth::TransactionReceipt { logs, ..Default::default() }),
                ..Default::default()
            }
        })
        .collect();
    let header = eth::BlockHeader { timestamp: Some(Default::default()), ..Default::default() };
    eth::Block {
        number: block.number,
        header: Some(header),
        transaction_traces,
        ..Default::default()
    }
}

/// The package's stores, and the indexer.
#[derive(Default)]
struct Engine {
    pairs: HashMap<String, Pair>,
    slots: HashMap<String, Vec<u8>>,
    /// The block's writes: ordinal, key, value.
    block_slots: Vec<(u64, String, Vec<u8>)>,
    seen: HashMap<String, i64>,
    index: HashMap<String, Vec<String>>,
    balances: HashMap<String, BigInt>,
    indexed: BTreeMap<String, Indexed>,
}

impl Reads for Engine {
    fn slot_at(&self, ordinal: u64, pair: &[u8], slot: &Word) -> Word {
        let key = slot_key(pair, slot);
        let written = self
            .block_slots
            .iter()
            .rfind(|(o, k, _)| *o <= ordinal && *k == key)
            .map(|(_, _, value)| value);
        to_word(
            written
                .or_else(|| self.slots.get(&key))
                .cloned(),
        )
    }

    fn index_list(&self, key: &str) -> Vec<String> {
        self.index
            .get(key)
            .cloned()
            .unwrap_or_default()
    }

    fn implementation_at(&self, _ordinal: u64) -> Vec<u8> {
        bytes(IMPLEMENTATION)
    }

    fn pair_at(&self, index: u64) -> Option<Pair> {
        self.pairs
            .get(&index_key(index))
            .cloned()
    }
}

impl Engine {
    /// Runs the modules on a block, in graph order, and indexes what they emit.
    fn run(&mut self, block: &eth::Block, factory: &[u8], beacon: &[u8]) {
        let created = pairs_created(block, factory);
        for pair in &created.pairs {
            let known = self
                .pairs
                .insert(pair_key(&pair.address), pair.clone());
            assert!(known.is_none(), "created twice");
            self.pairs
                .insert(index_key(pair.index), pair.clone());
            for token in [&pair.token0, &pair.token1] {
                self.pairs
                    .entry(token_key(token))
                    .or_insert_with(|| pair.clone());
            }
        }
        let txs = pair_txs(block, |address| {
            self.pairs
                .contains_key(&pair_key(address))
        });
        for tx in &txs.txs {
            for write in &tx.writes {
                let key = slot_key(&tx.pair, &write.slot);
                self.block_slots
                    .push((write.ordinal, key, write.value.clone()));
            }
            for key in tx
                .ticks
                .iter()
                .flat_map(|tick| seen_keys(&tx.pair, *tick))
            {
                self.seen
                    .entry(key)
                    .or_insert(i64::try_from(block.number).unwrap());
            }
        }
        for entry in tick_index(&txs, |key| self.seen.get(key).copied()).entries {
            self.index
                .entry(entry.key)
                .or_default()
                .push(entry.item);
        }
        let deltas = balance_deltas(
            block,
            |token| {
                self.pairs
                    .contains_key(&token_key(token))
            },
            |holder| {
                self.pairs
                    .get(&pair_key(holder))
                    .cloned()
                    .map(pair_tokens)
            },
        );
        let mut store_deltas = Vec::new();
        for delta in &deltas.balance_deltas {
            let id = String::from_utf8(delta.component_id.clone()).unwrap();
            let key = format!("{id}:{}", hex::encode(&delta.token));
            let balance = self
                .balances
                .entry(key.clone())
                .or_insert_with(BigInt::zero);
            *balance = balance.clone() + BigInt::from_signed_bytes_be(&delta.delta);
            store_deltas.push(StoreDelta {
                operation: Operation::Update as i32,
                ordinal: delta.ord,
                key,
                new_value: balance.to_string().into_bytes(),
                ..Default::default()
            });
        }
        let changes = block_changes(
            block,
            &created,
            &upgrades(block, beacon),
            &txs,
            deltas,
            StoreDeltas { deltas: store_deltas },
            &*self,
        );
        for (_, key, value) in std::mem::take(&mut self.block_slots) {
            self.slots.insert(key, value);
        }
        self.index_changes(&changes);
        for pair in &created.pairs {
            let attributes = &self.indexed[&component_id(&pair.address)].attributes;
            assert_eq!(attributes["paused"], "0x01", "the factory creates a pair paused");
        }
    }

    /// An attribute is created while absent, and updated or deleted while present.
    fn index_changes(&mut self, changes: &BlockChanges) {
        for tx in &changes.changes {
            for entity in &tx.entity_changes {
                let held = self
                    .indexed
                    .entry(entity.component_id.clone())
                    .or_default();
                for attribute in &entity.attributes {
                    let change = ChangeType::from_i32(attribute.change).unwrap();
                    let before = match change {
                        ChangeType::Deletion => held.attributes.remove(&attribute.name),
                        _ => held
                            .attributes
                            .insert(attribute.name.clone(), prefixed(&attribute.value)),
                    };
                    let created = change == ChangeType::Creation;
                    assert_eq!(before.is_none(), created, "{} {change:?}", attribute.name);
                }
            }
            for balance in &tx.balance_changes {
                let id = String::from_utf8(balance.component_id.clone()).unwrap();
                self.indexed
                    .entry(id)
                    .or_default()
                    .balances
                    .insert(
                        prefixed(&balance.token),
                        BigInt::from_unsigned_bytes_be(&balance.balance).to_string(),
                    );
            }
        }
    }
}

fn replay(history: &str) {
    let mut history: History = serde_json::from_str(history).unwrap();
    let mut engine = Engine::default();
    for block in &history.blocks {
        engine.run(&firehose_block(block), &bytes(&history.factory), &bytes(&history.beacon));
    }
    for pair in history.pairs.values_mut() {
        pair.attributes
            .insert("implementation".into(), IMPLEMENTATION.into());
    }
    assert_eq!(engine.indexed, history.pairs);
}

/// USDC/USDT: created paused, unpaused, ten swaps in both directions, two of them filling orders
/// that flip to the other side, a limit order, liquidity added three ways and settings changed.
#[test]
fn test_ethereum_history_matches_the_chain() {
    replay(include_str!("../tests/fixtures/ethereum.json"));
}

/// USD₮0/WETH and EV/WETH: created paused, unpaused, swapped and given donations that move the
/// price.
#[test]
fn test_arbitrum_history_matches_the_chain() {
    replay(include_str!("../tests/fixtures/arbitrum.json"));
}
