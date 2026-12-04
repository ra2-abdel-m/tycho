//! The implementations the pairs' beacon points to, from its `Upgraded` logs. Every pair is a
//! `BeaconProxy` of that one beacon: an upgrade changes the code of every pair at once, without a
//! log of theirs.

use anyhow::{Context, Result};
use serde::Deserialize;
use substreams_ethereum::{pb::eth::v2 as eth, Event};

use crate::{
    abi::upgradeable_beacon::events::Upgraded,
    pb::unipool::v3::{Upgrade, Upgrades},
};

#[derive(Deserialize)]
struct Params {
    /// The pairs' `UpgradeableBeacon`; hex without `0x`.
    beacon: String,
}

#[substreams::handlers::map]
pub fn map_upgrades(params: String, block: eth::Block) -> Result<Upgrades> {
    let params: Params = serde_qs::from_str(&params).context("map_upgrades params")?;
    let beacon = hex::decode(&params.beacon).context("beacon is not hex")?;
    Ok(upgrades(&block, &beacon))
}

/// Every `Upgraded` the beacon logged in a successful call, in log order.
pub fn upgrades(block: &eth::Block, beacon: &[u8]) -> Upgrades {
    let upgrades = block
        .transactions()
        .flat_map(|tx| {
            tx.logs_with_calls()
                .filter(|(log, _)| log.address == beacon)
                .filter_map(move |(log, _)| {
                    Upgraded::match_and_decode(log).map(|event| Upgrade {
                        implementation: event.implementation,
                        tx: Some(tx.into()),
                        ordinal: log.ordinal,
                    })
                })
        })
        .collect();
    Upgrades { upgrades }
}
