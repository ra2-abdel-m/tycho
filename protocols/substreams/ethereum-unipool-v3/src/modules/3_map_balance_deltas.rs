//! The pairs' token balance deltas: every `Transfer` of one of a pair's two tokens from or to the
//! pair, and WETH's `Deposit` to and `Withdrawal` from it, through
//! `tycho_substreams::balances::extract_balance_deltas_from_tx`.
//!
//! Every transaction of the block is read, not only those that call a pair: a plain transfer to
//! a pair moves its `balanceOf`, which the pair reads in a swap (`UniPoolPairClaim.sol:32-33`, the
//! walls' delivery budgets), so the simulation needs it. What moves a balance without such a log
//! is in the README.

use std::{cell::RefCell, collections::HashMap};

use anyhow::Result;
use substreams::store::{StoreGet, StoreGetProto};
use substreams_ethereum::pb::eth::v2 as eth;
use tycho_substreams::{
    balances::extract_balance_deltas_from_tx,
    prelude::{BalanceDelta, BlockBalanceDeltas},
};

use crate::{modules::pair_key, pb::unipool::v3::Pair};

/// A pair's two tokens.
type Tokens = [Vec<u8>; 2];

#[substreams::handlers::map]
pub fn map_balance_deltas(
    block: eth::Block,
    pairs: StoreGetProto<Pair>,
) -> Result<BlockBalanceDeltas> {
    // one store read per address the block's transfers name
    let known: RefCell<HashMap<Vec<u8>, Option<Tokens>>> = RefCell::new(HashMap::new());
    let tokens_of = |holder: &[u8]| {
        known
            .borrow_mut()
            .entry(holder.to_vec())
            .or_insert_with(|| {
                pairs
                    .get_last(pair_key(holder))
                    .map(pair_tokens)
            })
            .clone()
    };
    Ok(balance_deltas(&block, tokens_of))
}

/// A pair's two tokens, in its own order.
pub fn pair_tokens(pair: Pair) -> Tokens {
    [pair.token0, pair.token1]
}

/// The deltas of every successful transaction, in block order, keyed by the pair's component id.
/// `tokens_of` gives a pair's two tokens, `None` for any other address.
pub fn balance_deltas(
    block: &eth::Block,
    tokens_of: impl Fn(&[u8]) -> Option<Tokens>,
) -> BlockBalanceDeltas {
    let balance_deltas = block
        .transactions()
        .flat_map(|tx| {
            extract_balance_deltas_from_tx(tx, |token, holder| {
                tokens_of(holder).is_some_and(|tokens| tokens.iter().any(|t| t == token))
            })
        })
        .map(|delta| BalanceDelta {
            // extract_balance_deltas_from_tx names the holder in hex without `0x`
            component_id: format!("0x{}", String::from_utf8_lossy(&delta.component_id))
                .into_bytes(),
            ..delta
        })
        .collect();
    BlockBalanceDeltas { balance_deltas }
}
