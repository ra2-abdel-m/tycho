//! The block's changes for the indexer: new pairs, their attribute changes per transaction, the
//! beacon's implementation on every pair, and the pairs' absolute token balances.

use std::collections::{BTreeMap, HashMap};

use anyhow::{Context, Result};
use serde::Deserialize;
use substreams::{
    pb::substreams::StoreDeltas,
    store::{StoreGet, StoreGetArray, StoreGetProto, StoreGetRaw},
};
use substreams_ethereum::pb::eth::v2 as eth;
use tycho_substreams::{
    balances::aggregate_balances_changes,
    prelude::{
        Attribute, BlockBalanceDeltas, BlockChanges, ChangeType, EntityChanges, ImplementationType,
        ProtocolComponent, TransactionChangesBuilder,
    },
};

use crate::{
    layout::Word,
    modules::{
        component_id, index_key, region_key, regions_key, shard_key, slot_key,
        store_implementation::IMPLEMENTATION_KEY,
    },
    pb::unipool::v3::{Pair, PairTx, PairTxs, Pairs, Transaction, Upgrades},
    state::{pair_tx_changes, scalar_slots, Slots},
};

/// The protocol type of every component.
pub const PROTOCOL_TYPE: &str = "unipool_v3_pair";

/// The attribute naming the implementation behind the beacon, 20 bytes.
pub const IMPLEMENTATION_ATTRIBUTE: &str = "implementation";

#[derive(Deserialize)]
struct Params {
    /// The implementation behind the beacon at `initialBlock`, hex without `0x`: what a pair
    /// created before any `Upgraded` this run sees runs.
    implementation: String,
}

/// What `map_protocol_changes` reads from its stores.
pub trait Reads {
    /// A pair slot as of `ordinal` of this block.
    fn slot_at(&self, ordinal: u64, pair: &[u8], slot: &Word) -> Word;
    /// A list of the tick index.
    fn index_list(&self, key: &str) -> Vec<String>;
    /// The beacon's implementation as of `ordinal`, if an `Upgraded` was seen.
    fn implementation_at(&self, ordinal: u64) -> Option<Vec<u8>>;
    /// The pair at a position of the factory's list.
    fn pair_at(&self, index: u64) -> Option<Pair>;
}

struct StoreReads {
    pairs: StoreGetProto<Pair>,
    implementation: StoreGetRaw,
    slots: StoreGetRaw,
    index: StoreGetArray<String>,
}

impl Reads for StoreReads {
    fn slot_at(&self, ordinal: u64, pair: &[u8], slot: &Word) -> Word {
        to_word(
            self.slots
                .get_at(ordinal, slot_key(pair, slot)),
        )
    }

    fn index_list(&self, key: &str) -> Vec<String> {
        self.index
            .get_last(key)
            .unwrap_or_default()
    }

    fn implementation_at(&self, ordinal: u64) -> Option<Vec<u8>> {
        self.implementation
            .get_at(ordinal, IMPLEMENTATION_KEY)
    }

    fn pair_at(&self, index: u64) -> Option<Pair> {
        self.pairs.get_last(index_key(index))
    }
}

/// A stored slot value: 32 bytes as written, or zero when never written.
pub fn to_word(value: Option<Vec<u8>>) -> Word {
    let mut word = [0u8; 32];
    if let Some(value) = value {
        // Firehose writes full words; a shorter value is right-aligned
        let n = value.len().min(32);
        word[32 - n..].copy_from_slice(&value[value.len() - n..]);
    }
    word
}

#[allow(clippy::too_many_arguments)]
#[substreams::handlers::map]
pub fn map_protocol_changes(
    params: String,
    block: eth::Block,
    pairs_created: Pairs,
    upgrades: Upgrades,
    pair_txs: PairTxs,
    balance_deltas: BlockBalanceDeltas,
    pairs: StoreGetProto<Pair>,
    implementation: StoreGetRaw,
    slots: StoreGetRaw,
    index: StoreGetArray<String>,
    balances: StoreDeltas,
) -> Result<BlockChanges> {
    let params: Params = serde_qs::from_str(&params).context("map_protocol_changes params")?;
    let fallback = hex::decode(&params.implementation).context("implementation is not hex")?;
    let reads = StoreReads { pairs, implementation, slots, index };
    Ok(block_changes(
        &block,
        &pairs_created,
        &upgrades,
        &pair_txs,
        balance_deltas,
        balances,
        &reads,
        &fallback,
    ))
}

/// The handler's work, on any [`Reads`]: the state changes, then the absolute balances.
#[allow(clippy::too_many_arguments)]
pub fn block_changes(
    block: &eth::Block,
    pairs_created: &Pairs,
    upgrades: &Upgrades,
    pair_txs: &PairTxs,
    balance_deltas: BlockBalanceDeltas,
    balance_store_deltas: StoreDeltas,
    reads: &impl Reads,
    fallback_implementation: &[u8],
) -> BlockChanges {
    let mut builders =
        state_changes(pairs_created, upgrades, pair_txs, reads, fallback_implementation);
    for (_, (tx, balances)) in aggregate_balances_changes(balance_store_deltas, balance_deltas) {
        let builder = builders
            .entry(tx.index)
            .or_insert_with(|| TransactionChangesBuilder::new(&tx));
        for change in balances
            .values()
            .flat_map(|by_token| by_token.values())
        {
            builder.add_balance_change(change);
        }
    }
    BlockChanges {
        block: Some(block.into()),
        changes: builders
            .into_values()
            .filter_map(TransactionChangesBuilder::build)
            .collect(),
        ..Default::default()
    }
}

/// Everything but the balances, one builder per transaction index.
pub fn state_changes(
    pairs_created: &Pairs,
    upgrades: &Upgrades,
    pair_txs: &PairTxs,
    reads: &impl Reads,
    fallback_implementation: &[u8],
) -> BTreeMap<u64, TransactionChangesBuilder> {
    let mut builders: BTreeMap<u64, TransactionChangesBuilder> = BTreeMap::new();

    // components, with the implementation they run
    let mut created: HashMap<Vec<u8>, (Vec<u8>, u64)> = HashMap::new();
    for pair in &pairs_created.pairs {
        let tx = pair
            .tx
            .as_ref()
            .expect("a pair carries its creation tx");
        created.insert(pair.address.clone(), (tx.hash.clone(), pair.log_ordinal));
        let id = component_id(&pair.address);
        // no contract: the simulation is native and reads no account, so the indexer stores none
        let component = ProtocolComponent::new(&id)
            .with_tokens(&[&pair.token0, &pair.token1])
            .as_swap_type(PROTOCOL_TYPE, ImplementationType::Custom);
        let implementation = reads
            .implementation_at(pair.log_ordinal)
            .unwrap_or_else(|| fallback_implementation.to_vec());
        let b = builder(&mut builders, &pair.tx);
        b.add_protocol_component(&component);
        b.add_entity_change(&EntityChanges {
            component_id: id,
            attributes: vec![Attribute {
                name: IMPLEMENTATION_ATTRIBUTE.to_string(),
                value: implementation,
                change: ChangeType::Creation.into(),
            }],
        });
    }

    // state, per transaction of each pair
    let scalars = scalar_slots();
    let mut known: HashMap<Vec<u8>, Vec<i32>> = HashMap::new();
    for pair_tx in &pair_txs.txs {
        let candidates = known
            .entry(pair_tx.pair.clone())
            .or_insert_with(|| known_ticks(reads, &pair_tx.pair));
        let mut ticks = candidates.clone();
        ticks.extend(&pair_tx.ticks);
        // Deployment assumption: the factory deploys and initializes a pair in one transaction
        // (`createPairWithConfig`; 40 pair slots written in each of the three creations so far),
        // so the transaction of its `PairCreated` is the one that creates its scalars. A pair
        // initialized in a later transaction would carry no scalar attribute until then, and the
        // simulation's decoder refuses a snapshot without them.
        let is_creation = created
            .get(&pair_tx.pair)
            .is_some_and(|(hash, _)| {
                pair_tx
                    .tx
                    .as_ref()
                    .is_some_and(|tx| &tx.hash == hash)
            });
        let changes = tx_changes(pair_tx, reads, &ticks, &scalars, is_creation);
        let id = component_id(&pair_tx.pair);
        let b = builder(&mut builders, &pair_tx.tx);
        if !changes.attributes.is_empty() {
            b.add_entity_change(&EntityChanges {
                component_id: id.clone(),
                attributes: changes.attributes,
            });
        }
        if let Some(paused) = changes.paused {
            b.change_component_pause_state(&id, paused);
        }
    }

    // a new implementation reaches every pair created before it
    for upgrade in &upgrades.upgrades {
        for index in 0.. {
            let Some(pair) = reads.pair_at(index) else { break };
            if created
                .get(&pair.address)
                .is_some_and(|(_, ordinal)| *ordinal > upgrade.ordinal)
            {
                continue;
            }
            let b = builder(&mut builders, &upgrade.tx);
            b.add_entity_change(&EntityChanges {
                component_id: component_id(&pair.address),
                attributes: vec![Attribute {
                    name: IMPLEMENTATION_ATTRIBUTE.to_string(),
                    value: upgrade.implementation.clone(),
                    change: ChangeType::Update.into(),
                }],
            });
        }
    }
    builders
}

/// The builder of a transaction, created on first use.
fn builder<'a>(
    builders: &'a mut BTreeMap<u64, TransactionChangesBuilder>,
    tx: &Option<Transaction>,
) -> &'a mut TransactionChangesBuilder {
    let tx: tycho_substreams::prelude::Transaction = tx
        .as_ref()
        .expect("every message of the package carries its transaction")
        .into();
    builders
        .entry(tx.index)
        .or_insert_with(|| TransactionChangesBuilder::new(&tx))
}

struct BeforeTx<'a, R> {
    reads: &'a R,
    pair: &'a [u8],
    ordinal: u64,
}

impl<R: Reads> Slots for BeforeTx<'_, R> {
    fn word(&self, slot: &Word) -> Word {
        self.reads
            .slot_at(self.ordinal, self.pair, slot)
    }
}

fn tx_changes(
    pair_tx: &PairTx,
    reads: &impl Reads,
    ticks: &[i32],
    scalars: &HashMap<Word, Vec<(&'static str, &'static crate::layout::Field)>>,
    is_creation: bool,
) -> crate::state::PairTxChanges {
    let writes: HashMap<Word, Word> = pair_tx
        .writes
        .iter()
        .map(|write| (to_word(Some(write.slot.clone())), to_word(Some(write.value.clone()))))
        .collect();
    let before = BeforeTx { reads, pair: &pair_tx.pair, ordinal: pair_tx.begin_ordinal };
    pair_tx_changes(&before, &writes, ticks, scalars, is_creation)
}

/// Every tick of the pair's index.
fn known_ticks(reads: &impl Reads, pair: &[u8]) -> Vec<i32> {
    let parse = |item: &String| -> i32 {
        item.parse()
            .expect("the tick index holds decimal integers")
    };
    let mut ticks = Vec::new();
    for region in reads
        .index_list(&regions_key(pair))
        .iter()
        .map(parse)
    {
        for shard in reads
            .index_list(&region_key(pair, region))
            .iter()
            .map(parse)
        {
            ticks.extend(
                reads
                    .index_list(&shard_key(pair, shard))
                    .iter()
                    .map(parse),
            );
        }
    }
    ticks
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        layout::{
            add, int_key, mapping_slot, tick_id, token_slot, version_word, TOKEN_EXEC_TICK_DEAD,
            TOKEN_EXEC_VERSIONS,
        },
        pb::unipool::v3::{SlotWrite, Upgrade},
    };

    #[derive(Default)]
    struct Mock {
        slots: HashMap<(Vec<u8>, Word), Word>,
        index: HashMap<String, Vec<String>>,
        pairs: Vec<Pair>,
        implementation: Option<Vec<u8>>,
    }

    impl Reads for Mock {
        fn slot_at(&self, _ordinal: u64, pair: &[u8], slot: &Word) -> Word {
            self.slots
                .get(&(pair.to_vec(), *slot))
                .copied()
                .unwrap_or([0; 32])
        }
        fn index_list(&self, key: &str) -> Vec<String> {
            self.index
                .get(key)
                .cloned()
                .unwrap_or_default()
        }
        fn implementation_at(&self, _ordinal: u64) -> Option<Vec<u8>> {
            self.implementation.clone()
        }
        fn pair_at(&self, index: u64) -> Option<Pair> {
            self.pairs
                .get(usize::try_from(index).ok()?)
                .cloned()
        }
    }

    fn tx(index: u64) -> Option<Transaction> {
        Some(Transaction {
            hash: vec![u8::try_from(index).unwrap(); 32],
            index,
            ..Default::default()
        })
    }

    fn attributes(
        builders: BTreeMap<u64, TransactionChangesBuilder>,
        index: u64,
    ) -> Vec<(String, String, i32)> {
        let mut out: Vec<(String, String, i32)> = builders
            .into_iter()
            .filter(|(i, _)| *i == index)
            .filter_map(|(_, b)| b.build())
            .flat_map(|changes| changes.entity_changes)
            .flat_map(|entity| {
                entity
                    .attributes
                    .into_iter()
                    .map(move |a| (entity.component_id.clone(), a.name, a.change))
            })
            .collect();
        out.sort();
        out
    }

    /// A tick an earlier block named, written now by a transaction whose logs name nothing (a
    /// fill of a wall already in the bitmap): its attributes still change, through the index.
    #[test]
    fn rereads_an_indexed_tick_a_transaction_writes_without_naming_it() {
        let pair = vec![0x11; 20];
        let p = hex::encode(&pair);
        let versions = mapping_slot(&int_key(-25), &token_slot(1, TOKEN_EXEC_VERSIONS));
        let mut tagged = [0u8; 32];
        tagged[7] = 13; // tick -49 is odd: its dead leg is bits 192-255
        let pot = add(
            &mapping_slot(&tick_id(-49, &version_word(0)), &token_slot(1, TOKEN_EXEC_TICK_DEAD)),
            7,
        );
        let mock = Mock {
            slots: HashMap::from([((pair.clone(), versions), tagged)]),
            index: HashMap::from([
                (format!("{p}:r"), vec!["-1".to_string()]),
                (format!("{p}:r-1"), vec!["-1".to_string()]),
                (format!("{p}:s-1"), vec!["-49".to_string()]),
            ]),
            ..Default::default()
        };
        let pair_txs = PairTxs {
            txs: vec![PairTx {
                tx: tx(3),
                pair: pair.clone(),
                writes: vec![SlotWrite {
                    slot: pot.to_vec(),
                    value: [5u8; 32].to_vec(),
                    ordinal: 4,
                }],
                begin_ordinal: 2,
                end_ordinal: 6,
                ..Default::default()
            }],
            block_number: 10,
        };
        let builders =
            state_changes(&Pairs::default(), &Upgrades::default(), &pair_txs, &mock, &[0; 20]);
        assert_eq!(
            attributes(builders, 3),
            vec![(
                component_id(&pair),
                "exec1/-49/dead/pot_norm".to_string(),
                ChangeType::Update as i32
            )]
        );
    }

    /// An upgrade reaches every pair created before it, not one created later in the block; that
    /// one is created with the implementation as of its own creation, and its creation
    /// transaction creates every scalar.
    #[test]
    fn an_upgrade_reaches_the_pairs_created_before_it() {
        let old = Pair {
            address: vec![0xaa; 20],
            index: 0,
            log_ordinal: 1,
            tx: tx(1),
            ..Default::default()
        };
        let new = Pair {
            address: vec![0xbb; 20],
            token0: vec![1; 20],
            token1: vec![2; 20],
            index: 1,
            log_ordinal: 60,
            tx: tx(7),
        };
        let mock = Mock {
            pairs: vec![old.clone(), new.clone()],
            implementation: Some(vec![0x99; 20]),
            ..Default::default()
        };
        let upgrades = Upgrades {
            upgrades: vec![Upgrade { implementation: vec![0x99; 20], tx: tx(5), ordinal: 50 }],
        };
        let creation = PairTxs {
            txs: vec![PairTx {
                tx: tx(7),
                pair: new.address.clone(),
                begin_ordinal: 55,
                end_ordinal: 70,
                ..Default::default()
            }],
            block_number: 10,
        };
        let pairs = Pairs { pairs: vec![new.clone()] };

        let fanned = attributes(state_changes(&pairs, &upgrades, &creation, &mock, &[0; 20]), 5);
        assert_eq!(
            fanned,
            vec![(
                component_id(&old.address),
                IMPLEMENTATION_ATTRIBUTE.to_string(),
                ChangeType::Update as i32
            )]
        );

        let created = attributes(state_changes(&pairs, &upgrades, &creation, &mock, &[0; 20]), 7);
        // 61 pair and 60 token attributes, and the implementation
        assert_eq!(created.len(), 61 + 60 + 1);
        assert!(created
            .iter()
            .all(|(id, _, change)| *id == component_id(&new.address) &&
                *change == ChangeType::Creation as i32));
    }

    /// A pair's component has the pair's address as id, its tokens in the pair's own order, and no
    /// contract: the indexer links a component's contracts to accounts it stores, and this package
    /// stores none.
    #[test]
    fn creates_a_component_without_contracts() {
        let pair = Pair {
            address: vec![0xbb; 20],
            token0: vec![2; 20],
            token1: vec![1; 20],
            index: 0,
            log_ordinal: 3,
            tx: tx(1),
        };
        let mock = Mock { pairs: vec![pair.clone()], ..Default::default() };
        let pairs = Pairs { pairs: vec![pair.clone()] };
        let components: Vec<_> =
            state_changes(&pairs, &Upgrades::default(), &PairTxs::default(), &mock, &[0; 20])
                .into_values()
                .filter_map(|b| b.build())
                .flat_map(|changes| changes.component_changes)
                .collect();
        assert_eq!(components.len(), 1);
        assert_eq!(components[0].id, component_id(&pair.address));
        assert_eq!(components[0].tokens, vec![pair.token0, pair.token1]);
        assert!(components[0].contracts.is_empty());
    }
}
