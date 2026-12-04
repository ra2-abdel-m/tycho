//! Every pair, by address (`pair:{address}`) and by its position in the factory's list
//! (`index:{n}`), the second for the fan-out of a beacon upgrade.

use substreams::store::{StoreNew, StoreSetIfNotExists, StoreSetIfNotExistsProto};

use crate::{
    modules::{index_key, pair_key},
    pb::unipool::v3::{Pair, Pairs},
};

#[substreams::handlers::store]
pub fn store_pairs(pairs: Pairs, store: StoreSetIfNotExistsProto<Pair>) {
    for pair in pairs.pairs {
        store.set_if_not_exists(pair.log_ordinal, pair_key(&pair.address), &pair);
        store.set_if_not_exists(pair.log_ordinal, index_key(pair.index), &pair);
    }
}
