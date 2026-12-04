//! Replays the three UniPool V3 pairs' real histories through every module, and checks the
//! attributes and balances the indexer would hold against the pairs' states read on chain.
//!
//! Inputs (`tests/fixtures/`):
//!
//! - `history-{ethereum,arbitrum}.json`: every transaction that wrote a pair's storage or moved its
//!   token balances, from the pair's creation to the head read on 04/12/2026 (Ethereum 26558671,
//!   Arbitrum 530191047), fetched by RPC: the block header, the transaction, its receipt logs, and
//!   the pair's storage changes (`debug_traceTransaction`, `prestateTracer` in diff mode). Each
//!   block is rebuilt as a Firehose block with one call per transaction holding the transaction's
//!   logs and the pair's net storage changes: the modules read the last value of a slot per
//!   transaction, which the net diff is.
//! - `states-{ethereum,arbitrum}.json`: the pairs' states at the end of every one of those blocks
//!   (and Ethereum 26531378), read from the chain (storage, logs and `balanceOf` by RPC, every
//!   field checked against the pair's getters), each field under its Solidity name. The file names
//!   each state's source.
//!
//! The modules run as the Substreams engine runs them on one block: maps in graph order, stores
//! read as of an ordinal of the block for `get_at`, at the end of the block for `get_last`, and the
//! balance store's deltas zipped with the deltas that made them. The indexer's view applies each
//! attribute change and refuses a `Creation` of a present attribute, an `Update` or a `Deletion`
//! of an absent one.

use std::{
    collections::{BTreeMap, HashMap},
    str::FromStr,
};

use serde::Deserialize;
use serde_json::Value;
use substreams::{
    pb::substreams::{store_delta::Operation, StoreDelta, StoreDeltas},
    scalar::BigInt,
};
use substreams_ethereum::pb::eth::v2 as eth;
use tycho_substreams::prelude::{BlockChanges, ChangeType};

use crate::{
    layout::{
        Field, Kind, BUCKET_FIELDS, CELL_FIELDS, PAIR_FIELDS, TICK_DATA_FIELDS, TOKEN_FIELDS,
    },
    modules::{
        component_id, index_key,
        map_balance_deltas::balance_deltas,
        map_pair_txs::pair_txs,
        map_pairs_created::pairs_created,
        map_protocol_changes::{block_changes, Reads, IMPLEMENTATION_ATTRIBUTE},
        map_tick_index::tick_index,
        map_upgrades::upgrades,
        pair_key, seen_keys, slot_key,
    },
    pb::unipool::v3::Pair,
};

const FIXTURES: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
const IMPLEMENTATION: &str = "e9a6bec51b484f5eb55b0528616e4378fa3080d7";

#[derive(Deserialize)]
struct History {
    factory: String,
    beacon: String,
    pairs: Vec<HistoryPair>,
    blocks: Vec<HistoryBlock>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryPair {
    pair: String,
    token0: String,
    token1: String,
    creation_block: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryBlock {
    number: u64,
    hash: String,
    parent_hash: String,
    timestamp: i64,
    transactions: Vec<HistoryTx>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryTx {
    hash: String,
    index: u32,
    status: u64,
    from: String,
    to: Option<String>,
    storage_changes: Vec<HistoryChange>,
    logs: Vec<HistoryLog>,
}

#[derive(Deserialize)]
struct HistoryChange {
    address: String,
    slot: String,
    old: String,
    new: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HistoryLog {
    address: String,
    topics: Vec<String>,
    data: String,
    log_index: u32,
}

fn bytes(hex_str: &str) -> Vec<u8> {
    hex::decode(hex_str.trim_start_matches("0x")).expect("fixture hex")
}

/// A Firehose block: per transaction one call with its net storage changes and its logs, the
/// same logs in the receipt, ordinals increasing through the block.
fn firehose_block(block: &HistoryBlock) -> eth::Block {
    let mut ordinal = 0u64;
    let mut next = || {
        ordinal += 1;
        ordinal
    };
    let transaction_traces = block
        .transactions
        .iter()
        .map(|tx| {
            let begin_ordinal = next();
            let call_begin = next();
            let storage_changes = tx
                .storage_changes
                .iter()
                .map(|change| eth::StorageChange {
                    address: bytes(&change.address),
                    key: bytes(&change.slot),
                    old_value: bytes(&change.old),
                    new_value: bytes(&change.new),
                    ordinal: next(),
                })
                .collect();
            let logs: Vec<eth::Log> = tx
                .logs
                .iter()
                .map(|log| eth::Log {
                    address: bytes(&log.address),
                    topics: log
                        .topics
                        .iter()
                        .map(|t| bytes(t))
                        .collect(),
                    data: bytes(&log.data),
                    index: log.log_index,
                    block_index: log.log_index,
                    ordinal: next(),
                })
                .collect();
            let call_end = next();
            let end_ordinal = next();
            let to = tx
                .to
                .as_deref()
                .map(bytes)
                .unwrap_or_default();
            eth::TransactionTrace {
                hash: bytes(&tx.hash),
                from: bytes(&tx.from),
                to: to.clone(),
                index: tx.index,
                status: if tx.status == 1 { 1 } else { 2 },
                begin_ordinal,
                end_ordinal,
                calls: vec![eth::Call {
                    index: 1,
                    address: to,
                    state_reverted: false,
                    storage_changes,
                    logs: logs.clone(),
                    begin_ordinal: call_begin,
                    end_ordinal: call_end,
                    ..Default::default()
                }],
                receipt: Some(eth::TransactionReceipt { logs, ..Default::default() }),
                ..Default::default()
            }
        })
        .collect();
    eth::Block {
        number: block.number,
        hash: bytes(&block.hash),
        header: Some(eth::BlockHeader {
            number: block.number,
            hash: bytes(&block.hash),
            parent_hash: bytes(&block.parent_hash),
            timestamp: Some(prost_types::Timestamp { seconds: block.timestamp, nanos: 0 }),
            ..Default::default()
        }),
        transaction_traces,
        ..Default::default()
    }
}

/// One component's changes in one block: updated attributes, deleted ones, balances by token.
type Folded =
    (BTreeMap<String, String>, std::collections::BTreeSet<String>, BTreeMap<String, String>);

/// The stores and the indexer's view, as the engine and the indexer hold them.
#[derive(Default)]
struct Engine {
    factory: Vec<u8>,
    beacon: Vec<u8>,
    pairs: HashMap<String, Pair>,
    slots: HashMap<String, Vec<u8>>,
    block_slots: Vec<(u64, String, Vec<u8>)>,
    implementation: Option<Vec<u8>>,
    block_implementation: Vec<(u64, Vec<u8>)>,
    seen: HashMap<String, i64>,
    index: HashMap<String, Vec<String>>,
    balances: HashMap<String, BigInt>,
    /// component id → attribute → value
    attributes: BTreeMap<String, BTreeMap<String, Vec<u8>>>,
    /// component id → token → balance
    component_balances: BTreeMap<String, BTreeMap<Vec<u8>, Vec<u8>>>,
    components: BTreeMap<String, Vec<Vec<u8>>>,
    /// (block, tx hash, attribute changes, balance changes) of every transaction emitted
    emitted: Vec<(u64, String, usize, usize)>,
    /// Every change emitted, one line each: `C`omponent, `A`ttribute, `B`alance (see `dump`).
    lines: Vec<String>,
    /// Per block and component, the changes the indexer would stream: the block's transactions
    /// folded in order into updated and deleted attributes and the last balance of each token.
    deltas: Vec<Value>,
}

impl Reads for Engine {
    fn slot_at(&self, ordinal: u64, pair: &[u8], slot: &[u8; 32]) -> [u8; 32] {
        let key = slot_key(pair, slot);
        let value = self
            .block_slots
            .iter()
            .filter(|(o, k, _)| *o <= ordinal && *k == key)
            .max_by_key(|(o, _, _)| *o)
            .map(|(_, _, v)| v.clone())
            .or_else(|| self.slots.get(&key).cloned());
        crate::modules::map_protocol_changes::to_word(value)
    }

    fn index_list(&self, key: &str) -> Vec<String> {
        self.index
            .get(key)
            .cloned()
            .unwrap_or_default()
    }

    fn implementation_at(&self, ordinal: u64) -> Option<Vec<u8>> {
        self.block_implementation
            .iter()
            .rfind(|(o, _)| *o <= ordinal)
            .map(|(_, v)| v.clone())
            .or_else(|| self.implementation.clone())
    }

    fn pair_at(&self, index: u64) -> Option<Pair> {
        self.pairs
            .get(&index_key(index))
            .cloned()
    }
}

impl Engine {
    fn run(&mut self, block: &eth::Block) -> BlockChanges {
        let created = pairs_created(block, &self.factory);
        let ups = upgrades(block, &self.beacon);
        for pair in &created.pairs {
            self.pairs
                .entry(pair_key(&pair.address))
                .or_insert_with(|| pair.clone());
            self.pairs
                .entry(index_key(pair.index))
                .or_insert_with(|| pair.clone());
        }
        self.block_implementation = ups
            .upgrades
            .iter()
            .map(|u| (u.ordinal, u.implementation.clone()))
            .collect();
        let txs = pair_txs(block, |address| {
            self.pairs
                .contains_key(&pair_key(address))
        });
        let deltas = balance_deltas(block, |holder| {
            self.pairs
                .get(&pair_key(holder))
                .cloned()
                .map(crate::modules::map_balance_deltas::pair_tokens)
        });
        self.block_slots = txs
            .txs
            .iter()
            .flat_map(|tx| {
                tx.writes
                    .iter()
                    .map(|w| (w.ordinal, slot_key(&tx.pair, &w.slot), w.value.clone()))
            })
            .collect();
        let number = i64::try_from(block.number).unwrap();
        for tx in &txs.txs {
            for tick in &tx.ticks {
                for key in seen_keys(&tx.pair, *tick) {
                    self.seen.entry(key).or_insert(number);
                }
            }
        }
        let mut store_deltas = Vec::new();
        for delta in &deltas.balance_deltas {
            let key = format!(
                "{}:{}",
                String::from_utf8(delta.component_id.clone()).unwrap(),
                hex::encode(&delta.token)
            );
            let old = self.balances.get(&key).cloned();
            let new = old.clone().unwrap_or_else(BigInt::zero) +
                BigInt::from_signed_bytes_be(&delta.delta);
            store_deltas.push(StoreDelta {
                operation: if old.is_some() { Operation::Update } else { Operation::Create } as i32,
                ordinal: delta.ord,
                key: key.clone(),
                old_value: old
                    .map(|v| v.to_string().into_bytes())
                    .unwrap_or_default(),
                new_value: new.to_string().into_bytes(),
            });
            self.balances.insert(key, new);
        }
        for entry in tick_index(&txs, |key| self.seen.get(key).copied()).entries {
            self.index
                .entry(entry.key)
                .or_default()
                .push(entry.item);
        }
        let changes = block_changes(
            block,
            &created,
            &ups,
            &txs,
            deltas,
            StoreDeltas { deltas: store_deltas },
            &*self,
            &bytes(IMPLEMENTATION),
        );
        for (_, key, value) in std::mem::take(&mut self.block_slots) {
            self.slots.insert(key, value);
        }
        if let Some((_, implementation)) = self.block_implementation.pop() {
            self.implementation = Some(implementation);
        }
        self.apply(block.number, &changes);
        changes
    }

    /// The indexer's view: components, attributes and balances, with the change types checked.
    fn apply(&mut self, number: u64, changes: &BlockChanges) {
        let timestamp = changes
            .block
            .as_ref()
            .map(|b| b.ts)
            .unwrap_or_default();
        let mut folded: BTreeMap<String, Folded> = BTreeMap::new();
        for tx in &changes.changes {
            for entity in &tx.entity_changes {
                let (updated, deleted, _) = folded
                    .entry(entity.component_id.clone())
                    .or_default();
                for attribute in &entity.attributes {
                    if attribute.change == ChangeType::Deletion as i32 {
                        updated.remove(&attribute.name);
                        deleted.insert(attribute.name.clone());
                    } else {
                        deleted.remove(&attribute.name);
                        updated.insert(
                            attribute.name.clone(),
                            format!("0x{}", hex::encode(&attribute.value)),
                        );
                    }
                }
            }
            for balance in &tx.balance_changes {
                let id = String::from_utf8(balance.component_id.clone()).unwrap();
                folded.entry(id).or_default().2.insert(
                    format!("0x{}", hex::encode(&balance.token)),
                    format!("0x{}", hex::encode(&balance.balance)),
                );
            }
        }
        for (component, (updated, deleted, balances)) in folded {
            self.deltas.push(serde_json::json!({
                "component": component, "block": number, "timestamp": timestamp,
                "updated": updated, "deleted": deleted, "balances": balances,
            }));
        }
        for tx in &changes.changes {
            let hash = hex::encode(&tx.tx.as_ref().unwrap().hash);
            let mut attribute_count = 0;
            for component in &tx.component_changes {
                let tokens: Vec<String> = component
                    .tokens
                    .iter()
                    .map(hex::encode)
                    .collect();
                self.lines
                    .push(format!("C {number} {hash} {} {}", component.id, tokens.join(",")));
                assert!(
                    self.components
                        .insert(component.id.clone(), component.tokens.clone())
                        .is_none(),
                    "{} created twice",
                    component.id
                );
            }
            for entity in &tx.entity_changes {
                assert!(
                    self.components
                        .contains_key(&entity.component_id),
                    "unknown component"
                );
                let attrs = self
                    .attributes
                    .entry(entity.component_id.clone())
                    .or_default();
                for attribute in &entity.attributes {
                    attribute_count += 1;
                    self.lines.push(format!(
                        "A {number} {hash} {} {} {} {}",
                        entity.component_id,
                        attribute.name,
                        attribute.change,
                        hex::encode(&attribute.value)
                    ));
                    let present = attrs.contains_key(&attribute.name);
                    match ChangeType::from_i32(attribute.change).unwrap() {
                        ChangeType::Creation => {
                            assert!(
                                !present,
                                "block {number} tx {hash}: {} created while present",
                                attribute.name
                            );
                            attrs.insert(attribute.name.clone(), attribute.value.clone());
                        }
                        ChangeType::Update => {
                            assert!(
                                present,
                                "block {number} tx {hash}: {} updated while absent",
                                attribute.name
                            );
                            attrs.insert(attribute.name.clone(), attribute.value.clone());
                        }
                        ChangeType::Deletion => {
                            assert!(
                                present,
                                "block {number} tx {hash}: {} deleted while absent",
                                attribute.name
                            );
                            attrs.remove(&attribute.name);
                        }
                        ChangeType::Unspecified => {
                            panic!("unspecified change of {}", attribute.name)
                        }
                    }
                }
            }
            for balance in &tx.balance_changes {
                self.lines.push(format!(
                    "B {number} {hash} {} {} {}",
                    String::from_utf8_lossy(&balance.component_id),
                    hex::encode(&balance.token),
                    hex::encode(&balance.balance)
                ));
                self.component_balances
                    .entry(String::from_utf8(balance.component_id.clone()).unwrap())
                    .or_default()
                    .insert(balance.token.clone(), balance.balance.clone());
            }
            self.emitted
                .push((number, hash, attribute_count, tx.balance_changes.len()));
        }
    }
}

/// `value` at `width` bytes, big-endian, two's complement when signed.
fn fixed(value: &BigInt, width: usize, signed: bool) -> Vec<u8> {
    let raw = if signed { value.to_signed_bytes_be() } else { value.to_bytes_be().1 };
    let fill = if signed && value < &BigInt::zero() { 0xff } else { 0 };
    assert!(
        raw.len() <= width || (raw.len() == width + 1 && raw[0] == 0),
        "{value} wider than {width} bytes"
    );
    let raw = if raw.len() > width { raw[1..].to_vec() } else { raw };
    let mut out = vec![fill; width - raw.len()];
    out.extend(raw);
    out
}

fn decimal(value: &Value) -> BigInt {
    BigInt::from_str(
        value
            .as_str()
            .expect("a decimal string"),
    )
    .expect("a decimal")
}

fn encode(value: &Value, field: &Field) -> Vec<u8> {
    match field.kind {
        Kind::Address => bytes(value.as_str().unwrap()),
        Kind::Bool => vec![u8::from(value.as_bool().unwrap())],
        Kind::Uint => fixed(&decimal(value), usize::from(field.bytes), false),
        Kind::Int => fixed(&decimal(value), usize::from(field.bytes), true),
        Kind::TickGrid => unreachable!("decomposed by the caller"),
    }
}

/// The attributes a state document stands for, under the package's names and encodings.
fn expected_attributes(doc: &Value) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    for field in PAIR_FIELDS {
        let value = &doc["pair"][field.sol];
        if field.kind == Kind::TickGrid {
            for (sol, attr, width, signed) in [
                ("lnBase", "ln_base", 8, false),
                ("minTick", "min_tick", 3, true),
                ("maxTick", "max_tick", 3, true),
                ("rangeSize", "range_size", 2, false),
            ] {
                out.insert(
                    format!("tick_grid/{attr}"),
                    fixed(&decimal(&value[sol]), width, signed),
                );
            }
        } else {
            out.insert(field.attr.to_string(), encode(value, field));
        }
    }
    for side in 0..2 {
        let token = &doc[format!("token{side}")];
        for field in TOKEN_FIELDS {
            out.insert(format!("token{side}/{}", field.attr), encode(&token[field.sol], field));
        }
        for (tick, entry) in doc["exec"][format!("token{side}")]
            .as_object()
            .unwrap()
        {
            let prefix = format!("exec{side}/{tick}/");
            out.insert(format!("{prefix}populated"), encode(&entry["populated"], &BOOL));
            for leg in ["lent", "dead"] {
                let sub = &entry[leg];
                out.insert(
                    format!("{prefix}{leg}/version"),
                    fixed(&decimal(&sub["version"]), 8, false),
                );
                out.insert(format!("{prefix}{leg}/tag"), fixed(&decimal(&sub["tag"]), 1, false));
                for field in BUCKET_FIELDS {
                    out.insert(
                        format!("{prefix}{leg}/{}", field.attr),
                        encode(&sub["bucket"][field.sol], field),
                    );
                }
            }
        }
        for (tick, entry) in doc["loans"][format!("token{side}")]
            .as_object()
            .unwrap()
        {
            let prefix = format!("loans{side}/{tick}/");
            out.insert(format!("{prefix}populated"), encode(&entry["populated"], &BOOL));
            out.insert(format!("{prefix}version"), fixed(&decimal(&entry["version"]), 29, false));
            for field in TICK_DATA_FIELDS {
                out.insert(
                    format!("{prefix}{}", field.attr),
                    encode(&entry["data"][field.sol], field),
                );
            }
        }
    }
    for (tick, cell) in doc["cells"].as_object().unwrap() {
        for field in CELL_FIELDS {
            out.insert(format!("cells/{tick}/{}", field.attr), encode(&cell[field.sol], field));
        }
    }
    out
}

const BOOL: Field = Field { sol: "", attr: "", slot: 0, offset: 0, bytes: 1, kind: Kind::Bool };

/// Replays a chain's history and checks every expected state; returns the engine for the counts.
fn replay(history_file: &str, states: &BTreeMap<String, BTreeMap<u64, Value>>) -> Engine {
    let history: History = serde_json::from_str(
        &std::fs::read_to_string(format!("{FIXTURES}/{history_file}")).unwrap(),
    )
    .unwrap();
    let mut engine = Engine {
        factory: bytes(&history.factory),
        beacon: bytes(&history.beacon),
        ..Default::default()
    };
    // a state at block B is the indexer's view after the last history block at or below B
    let mut pending: Vec<(&HistoryPair, u64, &Value)> = history
        .pairs
        .iter()
        .flat_map(|pair| {
            states
                .get(&pair.pair)
                .into_iter()
                .flat_map(move |s| {
                    s.iter()
                        .map(move |(b, doc)| (pair, *b, doc))
                })
        })
        .collect();
    let expected = pending.len();
    let mut checked = 0;
    let mut check_up_to =
        |engine: &Engine, below: u64, pending: &mut Vec<(&HistoryPair, u64, &Value)>| {
            pending.retain(|(pair, number, doc)| {
                if *number >= below {
                    return true;
                }
                assert!(*number >= pair.creation_block);
                check_state(engine, &bytes(&pair.pair), [&pair.token0, &pair.token1], doc, *number);
                checked += 1;
                false
            });
        };
    for block in &history.blocks {
        check_up_to(&engine, block.number, &mut pending);
        engine.run(&firehose_block(block));
    }
    check_up_to(&engine, u64::MAX, &mut pending);
    assert_eq!(checked, expected);
    dump(&engine, history_file);
    engine
}

/// With `UNIPOOL_V3_REPLAY_DUMP=<dir>`, writes every change the replay emitted, sorted, to
/// `<dir>/<history file>.changes`: the lines an end-to-end `substreams run` of the same blocks
/// must also give.
fn dump(engine: &Engine, history_file: &str) {
    if let Ok(dir) = std::env::var("UNIPOOL_V3_REPLAY_DUMP") {
        let mut lines = engine.lines.clone();
        lines.sort();
        std::fs::write(format!("{dir}/{history_file}.changes"), lines.join("\n") + "\n").unwrap();
        std::fs::write(
            format!("{dir}/{history_file}.deltas.json"),
            serde_json::to_string(&engine.deltas).unwrap(),
        )
        .unwrap();
    }
}

fn check_state(engine: &Engine, pair: &[u8], tokens: [&String; 2], doc: &Value, number: u64) {
    let id = component_id(pair);
    let mut actual = engine
        .attributes
        .get(&id)
        .cloned()
        .unwrap_or_default();
    assert_eq!(
        actual.remove(IMPLEMENTATION_ATTRIBUTE),
        Some(bytes(IMPLEMENTATION)),
        "{id} at {number}: implementation"
    );
    let paused_mask = u64::from_str(
        doc["pair"]["pausedMask"]
            .as_str()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(
        actual.remove("paused"),
        (paused_mask & crate::layout::PAUSE_SWAP != 0).then(|| vec![1u8]),
        "{id} at {number}: paused"
    );
    let expected = expected_attributes(doc);
    let missing: Vec<_> = expected
        .keys()
        .filter(|k| !actual.contains_key(*k))
        .collect();
    let extra: Vec<_> = actual
        .keys()
        .filter(|k| !expected.contains_key(*k))
        .collect();
    let differ: Vec<_> = expected
        .iter()
        .filter(|(k, v)| actual.get(*k).is_some_and(|a| a != *v))
        .map(|(k, v)| format!("{k}: indexed {} chain {}", hex::encode(&actual[k]), hex::encode(v)))
        .collect();
    assert!(
        missing.is_empty() && extra.is_empty() && differ.is_empty(),
        "{id} at {number}: missing {missing:?}, extra {extra:?}, differ {differ:?}"
    );
    for (side, token) in tokens.iter().enumerate() {
        let want = decimal(&doc[format!("token{side}")]["balanceOf"]);
        let got = engine
            .component_balances
            .get(&id)
            .and_then(|b| b.get(&bytes(token)))
            .map(|b| BigInt::from_unsigned_bytes_be(b))
            .unwrap_or_else(BigInt::zero);
        assert_eq!(got, want, "{id} at {number}: balance of token{side}");
    }
}

fn states(file: &str) -> BTreeMap<String, BTreeMap<u64, Value>> {
    let doc: Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{FIXTURES}/{file}")).unwrap())
            .unwrap();
    let by_block = |m: &Value| -> BTreeMap<u64, Value> {
        m.as_object()
            .unwrap()
            .iter()
            .map(|(b, s)| (b.parse().unwrap(), s.clone()))
            .collect()
    };
    match doc.get("pair") {
        Some(pair) => {
            BTreeMap::from([(pair.as_str().unwrap().to_string(), by_block(&doc["states"]))])
        }
        None => doc["states"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(pair, s)| (pair.clone(), by_block(s)))
            .collect(),
    }
}

/// USDC/USDT on Ethereum, 20 transactions from its creation (26527061) to 26553131: the
/// creation (born paused), the unpause, 10 swaps in both directions, two of them filling orders that
/// flip to the other side, a limit order, a supply, two mints, a deposit into 15 cells, the fill-tick
/// bounds and two loan fees. Checked at the end of each of those blocks and at 26531378.
#[test]
fn ethereum_usdc_usdt_history_matches_the_chain() {
    let engine = replay("history-ethereum.json", &states("states-ethereum.json"));
    let attributes: usize = engine.emitted.iter().map(|e| e.2).sum();
    let id = component_id(&bytes("0x61e35fabdd47d136d8684aa7886c435979c5a5f9"));
    eprintln!(
        "ethereum: {} transactions emitted, {attributes} attribute changes, {} attributes held",
        engine.emitted.len(),
        engine.attributes[&id].len()
    );
    assert_eq!(engine.emitted.len(), 20);
}

/// USD₮0/WETH and EV/WETH on Arbitrum, to 529873165: each created paused (529160823, 529163638),
/// unpaused, given a token minimum, then swapped once, and given donations that repeg it. Checked at
/// the end of each of those blocks.
#[test]
fn arbitrum_pairs_histories_match_the_chain() {
    let engine = replay("history-arbitrum.json", &states("states-arbitrum.json"));
    eprintln!("arbitrum: {} transactions emitted", engine.emitted.len());
    assert_eq!(engine.emitted.len(), 11);
}
