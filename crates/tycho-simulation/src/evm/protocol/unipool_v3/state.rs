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
            SwapConstraint,
        },
    },
    Bytes,
};

use super::{
    attributes::{apply, apply_balances, delete},
    gas::{counted, swap_gas},
    limits::{edge_below, max_input},
    pair::{Revert, State, SwapResult, TxScratch, IMPLEMENTATION},
    price::marginal_price,
};
use crate::evm::{
    protocol::u256_num::{u256_to_biguint, u256_to_f64},
    query_pool_swap::{calculate_trade_price, price_to_f64_with_decimals},
};

/// The attribute naming the implementation behind the pairs' beacon.
pub const IMPLEMENTATION_ATTRIBUTE: &str = "implementation";

/// Why `query_pool_swap` refuses a `PoolTargetPrice`.
const TARGET_PRICE_REFUSED: &str = "UniPool V3 does not move a pair's price to a target: the next \
    swap's price is not monotone in a swap's input";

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
pub(super) fn check_implementation(implementation: &Bytes) -> Result<(), String> {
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

    /// `TradeLimitPrice`: an input the pair takes whose rate (`amount_out / amount_in`, decimals
    /// applied) is at least the limit and whose successor's is not, the successor being refused or
    /// under the limit; or the `get_limits` input, when it clears the limit. It need not be the
    /// largest input that clears: the rate is a sawtooth of integer rounding, and a pair refuses
    /// holes of inputs (`limits`). The crate's generic search assumes every input under the limits
    /// taken, and fails on the first refused one it asks; here `edge_below` searches from the
    /// `get_limits` input on "taken, at a rate at least the limit". A zero swap when the search
    /// finds no input that clears. `tolerance`, `min_amount_in` and `max_amount_in` are ignored.
    ///
    /// `PoolTargetPrice` is refused with `InvalidInput`: a pair can quote the next swap of a
    /// transaction above what it quoted before the first (orders, cells and the transaction's
    /// transient storage), so the next swap's price is not monotone in a swap's input and no input
    /// is the one that moves it to a target.
    fn query_pool_swap(&self, params: &QueryPoolSwapParams) -> Result<PoolSwap, SimulationError> {
        let (token_in, token_out) = (params.token_in(), params.token_out());
        let limit = match params.swap_constraint() {
            SwapConstraint::TradeLimitPrice { limit, .. } => limit,
            SwapConstraint::PoolTargetPrice { .. } => {
                return Err(SimulationError::InvalidInput(TARGET_PRICE_REFUSED.into(), None))
            }
        };
        let limit = price_to_f64_with_decimals(limit, token_in.decimals, token_out.decimals)?;
        self.require_known_implementation()?;
        let is_token0_out = self.is_token0_out(&token_in.address, &token_out.address)?;
        let swap = |amount_in| {
            self.state
                .swap_exact_in(is_token0_out, amount_in, self.quote_timestamp())
        };
        let clears = |amount_in: u128| {
            swap(amount_in).is_ok_and(|swap| {
                u256_to_f64(swap.amount_out).is_ok_and(|amount_out| {
                    let amount_in = amount_in as f64;
                    calculate_trade_price(
                        amount_in,
                        amount_out,
                        token_in.decimals,
                        token_out.decimals,
                    ) >= limit
                })
            })
        };
        let Some(amount_in) = max_input(|amount_in| swap(amount_in).is_ok())
            .and_then(|max_in| edge_below(max_in, clears))
        else {
            return Ok(PoolSwap::new(BigUint::ZERO, BigUint::ZERO, self.clone_box(), None));
        };
        let quote = self.get_amount_out(BigUint::from(amount_in), token_in, token_out)?;
        Ok(PoolSwap::new(BigUint::from(amount_in), quote.amount, quote.new_state, None))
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
    use num_traits::ToPrimitive;
    use serde::Deserialize;
    use tycho_common::{models::Chain, simulation::protocol_sim::Price};

    use super::*;
    use crate::evm::query_pool_swap::test_helpers::to_price;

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
    const EV_WETH: &str = "0x701733b745c5313512331cb5dc42da3db657e625";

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

    /// A limit of `rate` whole units of `token_out` per unit of `token_in`, and the rate it is to
    /// `query_pool_swap`.
    fn limit(rate: f64, token_in: &Token, token_out: &Token) -> (QueryPoolSwapParams, f64) {
        let limit = to_price(rate, token_in, token_out);
        let read = price_to_f64_with_decimals(&limit, token_in.decimals, token_out.decimals);
        let constraint = SwapConstraint::TradeLimitPrice {
            limit,
            tolerance: 0.0,
            min_amount_in: None,
            max_amount_in: None,
        };
        (QueryPoolSwapParams::new(token_in.clone(), token_out.clone(), constraint), read.unwrap())
    }

    /// EV/WETH, as streamed to block 529164429, takes 29820195981163480216147 EV, refuses the next
    /// three inputs and takes the one after, as the deployed pair answered `eth_call` at block
    /// 529476092 with no transaction of the pair in between; it refuses every input under 11314771
    /// EV and under 2 wei of WETH. For limits from just under the spot rate to under the rate of
    /// the largest input, in both directions, `TradeLimitPrice` answers an input the pair takes, at
    /// that rate or better, whose successor the pair refuses or pays under the limit for, or the
    /// largest input; and a zero swap above any rate the pair pays.
    #[test]
    fn test_trade_limit_price_ends_at_an_input_the_pair_takes() {
        let state = streamed(EV_WETH, 529164429);
        let [ev, weth] = tokens(&state);
        let takes = |amount: u128, token_in: &Token, token_out: &Token| {
            state
                .get_amount_out(BigUint::from(amount), token_in, token_out)
                .ok()
                .map(|quote| quote.amount)
        };
        let top = 29_820_195_981_163_480_216_147u128;
        let taken = [0, 1, 2, 3, 4].map(|k| takes(top + k, &ev, &weth).is_some());
        assert_eq!(taken, [true, false, false, false, true]);
        assert!(takes(11_314_770, &ev, &weth).is_none());
        assert!(takes(11_314_771, &ev, &weth).is_some());
        assert!(takes(1, &weth, &ev).is_none());
        assert!(takes(2, &weth, &ev).is_some());

        for (token_in, token_out) in [(&ev, &weth), (&weth, &ev)] {
            let rate = |amount: u128, out: &BigUint| {
                let (amount, out) = (amount.to_f64().unwrap(), out.to_f64().unwrap());
                calculate_trade_price(amount, out, token_in.decimals, token_out.decimals)
            };
            let clears = |amount: u128, limit: f64| {
                takes(amount, token_in, token_out).is_some_and(|out| rate(amount, &out) >= limit)
            };
            let spot = state
                .spot_price(token_in, token_out)
                .unwrap();
            let (max_in, max_out) = state
                .get_limits(token_in.address.clone(), token_out.address.clone())
                .unwrap();
            let max_in = max_in.to_u128().unwrap();
            let lowest = rate(max_in, &max_out);
            for share in [1e-12, 1e-9, 1e-6, 1e-3, 0.1, 0.5, 0.9, 1.0, 1.1] {
                let wanted = spot - (spot - lowest) * share;
                let (params, limit) = limit(wanted, token_in, token_out);
                let swap = state.query_pool_swap(&params).unwrap();
                let amount = swap.amount_in().to_u128().unwrap();
                if amount == 0 {
                    assert_eq!(swap.amount_out(), &BigUint::ZERO);
                    continue;
                }
                let out = takes(amount, token_in, token_out).expect("the pair takes the answer");
                assert_eq!(swap.amount_out(), &out);
                assert!(rate(amount, &out) >= limit, "{share}: {amount}");
                assert!(amount == max_in || !clears(amount + 1, limit), "{share}: {amount}");
            }
            let (above, _) = limit(spot * 1.01, token_in, token_out);
            let above = state.query_pool_swap(&above).unwrap();
            assert_eq!(swap_amounts(&above), (BigUint::ZERO, BigUint::ZERO));
        }
    }

    fn swap_amounts(swap: &PoolSwap) -> (BigUint, BigUint) {
        (swap.amount_in().clone(), swap.amount_out().clone())
    }

    /// A target price is refused as an input the pair cannot serve, whatever the pair: no input is
    /// the one that moves its price there. `query_supply_to_price`, which asks `query_pool_swap`
    /// for a target price, answers that no supply reaches it.
    #[test]
    fn test_pool_target_price_is_refused() {
        let state = streamed(USDC_USDT, 26553131);
        let [usdc, usdt] = tokens(&state);
        let constraint = SwapConstraint::PoolTargetPrice {
            target: Price::new(BigUint::from(999u32), BigUint::from(1000u32)),
            tolerance: 1e-4,
            min_amount_in: None,
            max_amount_in: None,
        };
        let params = QueryPoolSwapParams::new(usdc.clone(), usdt.clone(), constraint);
        let refused = state.query_pool_swap(&params);
        assert!(matches!(refused, Err(SimulationError::InvalidInput(_, None))), "{refused:?}");
        let supply = state.query_supply_to_price(&usdc, &usdt, [999, 0, 0, 0], [1000, 0, 0, 0]);
        assert!(matches!(supply, Ok(None)), "{supply:?}");
    }
}
