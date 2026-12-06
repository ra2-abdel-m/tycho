use std::{any::Any, collections::HashMap};

use num_bigint::BigUint;
use serde::{Deserialize, Serialize};
use tycho_common::{
    dto::ProtocolStateDelta,
    models::token::Token,
    simulation::{
        errors::{SimulationError, TransitionError},
        protocol_sim::{
            Balances, BlockContext, GetAmountOutResult, PoolSwap, ProtocolSim, QueryPoolSwapParams,
        },
    },
    Bytes,
};

use super::{
    attributes::{apply, apply_balances, delete},
    gas::{counted, swap_gas},
    limits::max_input,
    pair::{Revert, State, SwapResult, TxScratch, IMPLEMENTATION},
    price::marginal_price,
};
use crate::evm::{
    protocol::u256_num::{u256_to_biguint, u256_to_f64},
    query_pool_swap::query_pool_swap,
};

/// The attribute naming the implementation behind the pairs' beacon.
pub const IMPLEMENTATION_ATTRIBUTE: &str = "implementation";

/// A UniPool V3 pair. Every quote is the pair's whole swap, run by `pair` on the pair's state: the
/// output to the wei, or the pair's own revert.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UniPoolV3State {
    /// The id a block's token balances are keyed by.
    pub(super) component_id: String,
    pub(super) state: State,
    pub(super) implementation: Bytes,
    /// When a quote executes: the block `apply_block` announced, else the decoded snapshot's.
    pub(super) timestamp: u64,
}

/// A revert of the pair refuses the input.
fn refusal(revert: Revert) -> SimulationError {
    SimulationError::InvalidInput(revert.to_string(), None)
}

/// Refuses an implementation `pair` does not simulate.
pub fn check_implementation(implementation: &Bytes) -> Result<(), String> {
    if implementation.as_ref() == IMPLEMENTATION.as_slice() {
        return Ok(());
    }
    Err(format!(
        "pair runs implementation {implementation}, the simulator only 0x{}",
        hex::encode(IMPLEMENTATION)
    ))
}

impl UniPoolV3State {
    /// Never before the pair's last write, which no block of the chain precedes: a state a delta
    /// moved past the announced block is quoted at that write.
    fn quote_timestamp(&self) -> u64 {
        self.timestamp
            .max(self.state.pair.last_update_timestamp)
    }

    fn side_of(&self, token: &Bytes) -> Option<usize> {
        self.state
            .token
            .iter()
            .position(|t| t.token_address.as_slice() == token.as_ref())
    }

    /// Whether buying `token_out` with `token_in` takes token0 out.
    fn is_token0_out(&self, token_in: &Bytes, token_out: &Bytes) -> Result<bool, SimulationError> {
        match (self.side_of(token_in), self.side_of(token_out)) {
            (Some(1), Some(0)) => Ok(true),
            (Some(0), Some(1)) => Ok(false),
            _ => Err(SimulationError::InvalidInput(
                format!("the pair does not trade {token_in} for {token_out}"),
                None,
            )),
        }
    }

    fn swap(
        &self,
        amount_in: &BigUint,
        token_in: &Bytes,
        token_out: &Bytes,
    ) -> Result<SwapResult, SimulationError> {
        self.require_known_implementation()?;
        let is_token0_out = self.is_token0_out(token_in, token_out)?;
        // SwapParams.amountIn is a uint128
        let amount_in = u128::try_from(amount_in).map_err(|_too_wide| {
            SimulationError::InvalidInput(
                format!("amount {amount_in} exceeds the uint128 SwapParams.amountIn"),
                None,
            )
        })?;
        self.state
            .swap_exact_in(is_token0_out, amount_in, self.quote_timestamp())
            .map_err(refusal)
    }

    fn require_known_implementation(&self) -> Result<(), SimulationError> {
        check_implementation(&self.implementation).map_err(SimulationError::FatalError)
    }
}

#[typetag::serde]
impl ProtocolSim for UniPoolV3State {
    /// The pair's static swap fee fields, `lpSwapFeePips + protocolSwapFeePips`, as a ratio. A
    /// swap's fee also depends on its direction, its size and the side's utilization (the dynamic
    /// LP fee and the utilization surcharge): `get_amount_out` and `spot_price` charge that one.
    fn fee(&self) -> f64 {
        let pips = self.state.pair.lp_swap_fee_pips + self.state.pair.protocol_swap_fee_pips;
        f64::from(pips) / 1_000_000.0
    }

    /// What one unit of `base` costs in `quote` at the smallest size, fee included
    /// (`marginal_price`). A pair that refuses to trade this way has no price in it.
    fn spot_price(&self, base: &Token, quote: &Token) -> Result<f64, SimulationError> {
        self.require_known_implementation()?;
        let is_token0_out = self.is_token0_out(&quote.address, &base.address)?;
        let (price, fee_pips) =
            marginal_price(&self.state, is_token0_out, self.quote_timestamp()).map_err(refusal)?;
        let token0_per_token1 = u256_to_f64(price)? / 1e18;
        let before_fee = if is_token0_out { 1.0 / token0_per_token1 } else { token0_per_token1 };
        Ok(before_fee / (1.0 - f64::from(fee_pips) / 1e6))
    }

    /// The swap of `amount_in`, with the state the pair is left in: its storage and the
    /// transaction's transient storage, so that another swap on this pair in the same route is
    /// quoted as the pair executes it.
    fn get_amount_out(
        &self,
        amount_in: BigUint,
        token_in: &Token,
        token_out: &Token,
    ) -> Result<GetAmountOutResult, SimulationError> {
        let (swap, work) = counted(|| self.swap(&amount_in, &token_in.address, &token_out.address));
        let swap = swap?;
        let gas = swap_gas(work, self.state.tx != TxScratch::default());
        Ok(GetAmountOutResult::new(
            u256_to_biguint(swap.amount_out),
            BigUint::from(gas),
            Box::new(Self {
                component_id: self.component_id.clone(),
                state: swap.post,
                implementation: self.implementation.clone(),
                timestamp: self.timestamp,
            }),
        ))
    }

    /// The input `max_input` finds over the swap's own acceptance, which is not monotone, and
    /// that input's output. `(0, 0)` when the pair refuses every input, as a paused pair does.
    fn get_limits(
        &self,
        sell_token: Bytes,
        buy_token: Bytes,
    ) -> Result<(BigUint, BigUint), SimulationError> {
        self.require_known_implementation()?;
        let is_token0_out = self.is_token0_out(&sell_token, &buy_token)?;
        let swap = |amount_in| {
            self.state
                .swap_exact_in(is_token0_out, amount_in, self.quote_timestamp())
        };
        let Some(amount_in) = max_input(|amount_in| swap(amount_in).is_ok()) else {
            return Ok((BigUint::ZERO, BigUint::ZERO));
        };
        let amount_out = swap(amount_in)
            .map_err(refusal)?
            .amount_out;
        Ok((amount_in.into(), u256_to_biguint(amount_out)))
    }

    fn query_pool_swap(&self, params: &QueryPoolSwapParams) -> Result<PoolSwap, SimulationError> {
        query_pool_swap(self, params)
    }

    /// Applies a block's attributes and the pair's balances. A new block starts new transactions,
    /// so the transient storage a quote's `new_state` carried is cleared. The delta is applied to
    /// a copy that replaces the state once all of it applied: a malformed attribute or balance
    /// leaves the state as it was.
    fn delta_transition(
        &mut self,
        delta: ProtocolStateDelta,
        _tokens: &HashMap<Bytes, Token>,
        balances: &Balances,
    ) -> Result<(), TransitionError> {
        let mut next = self.clone();
        for name in &delta.deleted_attributes {
            delete(&mut next.state, name);
        }
        for (name, value) in &delta.updated_attributes {
            if name == IMPLEMENTATION_ATTRIBUTE {
                next.implementation = value.clone();
            }
            apply(&mut next.state, name, value)?;
        }
        // under the state's own id: the delta of a block that changed no attribute carries none
        if let Some(by_token) = balances
            .component_balances
            .get(&self.component_id)
        {
            apply_balances(&mut next.state, by_token)?;
        }
        next.state.tx = TxScratch::default();
        *self = next;
        Ok(())
    }

    fn clone_box(&self) -> Box<dyn ProtocolSim> {
        Box::new(self.clone())
    }

    fn as_any(&self) -> &dyn Any {
        self
    }

    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }

    fn eq(&self, other: &dyn ProtocolSim) -> bool {
        other
            .as_any()
            .downcast_ref::<UniPoolV3State>()
            .is_some_and(|other| self == other)
    }

    /// Records the block a quote executes in. Every number a swap computes depends on the time
    /// (band decay, interest and supply indices, the price oracle, the ramp, liquidations falling
    /// due), so a new timestamp changes the quotes.
    fn apply_block(&mut self, block: &BlockContext) -> bool {
        let changed = self.timestamp != block.timestamp();
        self.timestamp = block.timestamp();
        changed
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;
    use tycho_common::models::Chain;

    use super::*;

    /// What the indexer streamed for a pair in one block (`assets/history.json`).
    #[derive(Deserialize)]
    struct Streamed {
        block: u64,
        timestamp: u64,
        updated: HashMap<String, Bytes>,
        deleted: Vec<String>,
        balances: HashMap<Bytes, Bytes>,
    }

    const USDC_USDT: &str = "0x61e35fabdd47d136d8684aa7886c435979c5a5f9";

    /// The pair as the indexer streamed it to the end of `block`, from its creation.
    fn streamed(pair: &str, block: u64) -> UniPoolV3State {
        let mut pairs: HashMap<String, Vec<Streamed>> =
            serde_json::from_str(include_str!("assets/history.json")).unwrap();
        let mut blocks = pairs.remove(pair).unwrap().into_iter();
        let creation = blocks.next().unwrap();
        let mut created = State::default();
        for (name, value) in &creation.updated {
            apply(&mut created, name, value).unwrap();
        }
        apply_balances(&mut created, &creation.balances).unwrap();
        let mut state = UniPoolV3State {
            component_id: pair.to_string(),
            state: created,
            implementation: creation.updated[IMPLEMENTATION_ATTRIBUTE].clone(),
            timestamp: creation.timestamp,
        };
        for next in blocks.take_while(|b| b.block <= block) {
            let mut delta = ProtocolStateDelta::default();
            delta
                .updated_attributes
                .extend(next.updated);
            delta
                .deleted_attributes
                .extend(next.deleted);
            let balances = Balances {
                component_balances: HashMap::from([(pair.to_string(), next.balances)]),
                ..Default::default()
            };
            state
                .delta_transition(delta, &HashMap::new(), &balances)
                .unwrap();
            state.apply_block(&BlockContext::new(next.block, next.timestamp));
        }
        state
    }

    fn tokens(state: &UniPoolV3State) -> [Token; 2] {
        let pair = &state.state.pair;
        let [token0, token1] = &state.state.token;
        [(token0, pair.precision0), (token1, pair.precision1)].map(|(t, precision)| {
            let address = Bytes::from(t.token_address.to_vec());
            let decimals = 18 - precision.ilog10();
            Token::new(&address, "T", decimals, 0, &[Some(0)], Chain::Arbitrum, 100)
        })
    }

    /// A delta whose last attribute does not fit its field moves nothing: not its deleted tick, not
    /// the implementation, not the balance, and not the transient storage of a swap the state is
    /// in the middle of.
    #[test]
    fn test_a_delta_that_does_not_apply_leaves_the_state_as_it_was() {
        let pair = streamed(USDC_USDT, 26553131);
        let [usdc, usdt] = tokens(&pair);
        let quote = pair
            .get_amount_out(BigUint::from(1_000_000_007u32), &usdc, &usdt)
            .unwrap();
        let before = quote
            .new_state
            .as_any()
            .downcast_ref::<UniPoolV3State>()
            .unwrap()
            .clone();
        assert_ne!(before.state.tx, TxScratch::default());
        let tick = before.state.exec[1]
            .ticks
            .first()
            .expect("the pair holds orders")
            .tick;

        let mut delta = ProtocolStateDelta::default();
        delta
            .deleted_attributes
            .insert(format!("exec1/{tick}/populated"));
        delta
            .updated_attributes
            .insert(IMPLEMENTATION_ATTRIBUTE.to_string(), Bytes::from(vec![0x11; 20]));
        delta
            .updated_attributes
            .insert("paused_mask".to_string(), Bytes::from(vec![0xff; 33]));
        let balances = Balances {
            component_balances: HashMap::from([(
                USDC_USDT.to_string(),
                HashMap::from([(usdc.address, Bytes::from(vec![5]))]),
            )]),
            ..Default::default()
        };

        let mut state = before.clone();
        let result = state.delta_transition(delta, &HashMap::new(), &balances);
        assert!(matches!(result, Err(TransitionError::DecodeError(_))), "{result:?}");
        assert_eq!(state, before);
    }
}
