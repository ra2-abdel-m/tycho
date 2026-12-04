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
    attributes::{apply, delete, AttributeError},
    gas::swap_gas,
    limits::max_input,
    pair::{Address, Block, Entry, Revert, State, SwapRequest, SwapResult, TxScratch, U256},
    price::marginal_price,
};
use crate::evm::{protocol::u256_num::u256_to_biguint, query_pool_swap::query_pool_swap};

/// The attribute naming the implementation behind the pairs' beacon.
pub const IMPLEMENTATION_ATTRIBUTE: &str = "implementation";

/// A UniPool V3 pair: its [`State`], the implementation it runs, and the block a quote is for.
///
/// Every quote is the pair's whole swap (`UniPoolPairSwap.swapWithHint`, run by `pair`) on that
/// state at that block: the output to the wei, or the pair's own revert.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UniPoolV3State {
    /// The id a block's token balances are keyed by.
    component_id: String,
    state: State,
    implementation: Address,
    /// The block `apply_block` last announced: the one a quote executes in.
    execution: Option<Block>,
}

/// The implementation `pair` simulates, as an address.
pub fn simulated_implementation() -> Address {
    let mut out = [0u8; 20];
    // IMPLEMENTATION is "0x" + 40 hex digits, a constant of `pair`
    for (i, byte) in out.iter_mut().enumerate() {
        let hex = super::pair::IMPLEMENTATION
            .get(2 + 2 * i..4 + 2 * i)
            .and_then(|pair| u8::from_str_radix(pair, 16).ok());
        if let Some(value) = hex {
            *byte = value;
        }
    }
    out
}

/// A revert of the pair, or an output past what it holds ([`Revert::OutputNotHeld`]), refuses the
/// input; an internal error is a limit of the simulator.
fn refusal(revert: Revert) -> SimulationError {
    if matches!(revert, Revert::Internal(_)) {
        SimulationError::FatalError(revert.to_string())
    } else {
        SimulationError::InvalidInput(revert.to_string(), None)
    }
}

impl UniPoolV3State {
    pub fn new(component_id: String, state: State, implementation: Address) -> Self {
        Self { component_id, state, implementation, execution: None }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn implementation(&self) -> &Address {
        &self.implementation
    }

    /// The block a quote runs in: the announced execution block, else the one the state was read
    /// at. Never before the pair's last write, which no block of the chain precedes: a state a
    /// delta has moved past the announced block is quoted at that write.
    pub fn quote_block(&self) -> Block {
        let mut block = self
            .execution
            .unwrap_or(self.state.read_at);
        block.timestamp = block
            .timestamp
            .max(self.state.pair.last_update_timestamp);
        block
    }

    fn side_of(&self, token: &Bytes) -> Option<usize> {
        self.state
            .token
            .iter()
            .position(|t| t.token_address.as_slice() == token.as_ref())
    }

    /// Whether buying `token_out` with `token_in` takes token0 out; refused unless the pair trades
    /// one for the other.
    fn is_token0_out(&self, token_in: &Bytes, token_out: &Bytes) -> Result<bool, SimulationError> {
        match (self.side_of(token_in), self.side_of(token_out)) {
            (Some(1), Some(0)) => Ok(true),
            (Some(0), Some(1)) => Ok(false),
            (Some(_), Some(_)) => {
                Err(SimulationError::InvalidInput("token in is token out".to_string(), None))
            }
            _ => Err(SimulationError::InvalidInput(
                format!("the pair does not trade {token_in} for {token_out}"),
                None,
            )),
        }
    }

    /// The pair's swap of `amount_in`, as the executor calls it: `swapWithHint` without a hint,
    /// which changes the gas, never the output.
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
            .swap_exact_in(&SwapRequest {
                is_token0_out,
                amount_in,
                amount_out_min: 0,
                entry: Entry::SwapWithHint { k_star: 0 },
                block: self.quote_block(),
            })
            .map_err(refusal)
    }

    /// Refuses a state this crate cannot simulate exactly.
    fn require_known_implementation(&self) -> Result<(), SimulationError> {
        if self.implementation == simulated_implementation() {
            return Ok(());
        }
        Err(SimulationError::FatalError(format!(
            "pair runs implementation 0x{}, the simulator only {}",
            hex::encode(self.implementation),
            super::pair::IMPLEMENTATION
        )))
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
    /// ([`marginal_price`]). A pair that refuses to trade this way has no price in it.
    fn spot_price(&self, base: &Token, quote: &Token) -> Result<f64, SimulationError> {
        self.require_known_implementation()?;
        let is_token0_out = self.is_token0_out(&quote.address, &base.address)?;
        marginal_price(&self.state, is_token0_out, self.quote_block())
            .map_err(refusal)?
            .in_token_in()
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
        let swap = self.swap(&amount_in, &token_in.address, &token_out.address)?;
        let gas = swap_gas(&self.state, &swap);
        Ok(GetAmountOutResult::new(
            u256_to_biguint(swap.amount_out),
            BigUint::from(gas),
            Box::new(Self {
                component_id: self.component_id.clone(),
                state: swap.post,
                implementation: self.implementation,
                execution: self.execution,
            }),
        ))
    }

    /// The input [`max_input`] finds over the swap's own acceptance, and that input's output.
    ///
    /// The pair's acceptance is not monotone in the input, so the limit is an accepted input
    /// whose successor is accepted too, at most a ragged edge's few wei below the largest
    /// accepted input; below the limit the pair can still refuse an input (a hole at the bottom
    /// of its depth). An input the pair refuses is one the swap answers with
    /// [`SimulationError::InvalidInput`]; any other error stops the search and is returned.
    /// `(0, 0)` when the pair refuses every input the search asks, as a paused pair does.
    fn get_limits(
        &self,
        sell_token: Bytes,
        buy_token: Bytes,
    ) -> Result<(BigUint, BigUint), SimulationError> {
        self.require_known_implementation()?;
        self.is_token0_out(&sell_token, &buy_token)?;
        let limit = max_input(|amount| match self.swap(amount, &sell_token, &buy_token) {
            Ok(_) => Ok(true),
            Err(SimulationError::InvalidInput(..)) => Ok(false),
            Err(error) => Err(error),
        })?;
        let Some(amount_in) = limit else {
            return Ok((BigUint::ZERO, BigUint::ZERO));
        };
        let amount_out = self
            .swap(&amount_in, &sell_token, &buy_token)?
            .amount_out;
        Ok((amount_in, u256_to_biguint(amount_out)))
    }

    fn query_pool_swap(&self, params: &QueryPoolSwapParams) -> Result<PoolSwap, SimulationError> {
        query_pool_swap(self, params)
    }

    /// Applies a block's attributes and the pair's balances. An attribute this version does not
    /// know is ignored, as a newer package may add one. A new block starts new transactions, so
    /// the transient scratch a quote's `new_state` carried is cleared.
    fn delta_transition(
        &mut self,
        delta: ProtocolStateDelta,
        _tokens: &HashMap<Bytes, Token>,
        balances: &Balances,
    ) -> Result<(), TransitionError> {
        for name in &delta.deleted_attributes {
            delete(&mut self.state, name)?;
        }
        for (name, value) in &delta.updated_attributes {
            if name == IMPLEMENTATION_ATTRIBUTE {
                self.implementation = value
                    .as_ref()
                    .try_into()
                    .map_err(|_not_20| AttributeError(format!("{name}: expected 20 bytes")))?;
                continue;
            }
            apply(&mut self.state, name, value)?;
        }
        // under the state's own id: the delta of a block that changed no attribute carries none
        if let Some(by_token) = balances
            .component_balances
            .get(&self.component_id)
        {
            for token in &mut self.state.token {
                if let Some(balance) = by_token.get(&Bytes::from(token.token_address.to_vec())) {
                    token.balance_of = U256::try_from_be_slice(balance).ok_or_else(|| {
                        TransitionError::DecodeError(format!("balance {balance} is not a uint256"))
                    })?;
                }
            }
        }
        self.state.tx = TxScratch::default();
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
        let next = Block { number: block.number(), timestamp: block.timestamp() };
        let changed = self
            .execution
            .is_none_or(|previous| previous.timestamp != next.timestamp);
        self.execution = Some(next);
        changed
    }
}
