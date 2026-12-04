use std::{any::Any, collections::HashMap};

use num_bigint::BigUint;
use serde::{Deserialize, Serialize};
use tycho_common::{
    dto::ProtocolStateDelta,
    models::token::Token,
    simulation::{
        errors::{SimulationError, TransitionError},
        protocol_sim::{Balances, BlockContext, GetAmountOutResult, ProtocolSim},
    },
    Bytes,
};

use super::{
    attributes::{apply, delete, AttributeError},
    limits::max_input,
    pair::curve::{current_a_gamma_and_d, Checkpoint, CommittedReserves, Ramp},
    storage::{Address, BlockRef, State, TxScratch, U256},
};

/// `UniPoolPairConstants.PAUSE_SWAP`: the `pausedMask` bit of every swap entry point.
pub const PAUSE_SWAP: u64 = 1;

/// The attribute naming the implementation behind the pairs' beacon.
pub const IMPLEMENTATION_ATTRIBUTE: &str = "implementation";

/// A UniPool V3 pair: its [`State`], the implementation it runs, and the block a quote is for.
///
/// What runs: decoding, transitions, the swap entry's own checks (`UniPoolPairPaused`,
/// `UniPoolPairInvalidAmount`, an input no `SwapParams` encodes) and the curve's `(ann, gamma, D)`
/// at the quote's timestamp (`pair::curve`). Every swap runs, in this order, a preamble
/// (`UniPoolPairSwap.sol:112`: interest accrual, liquidations, the parked fence), the walls and the
/// curve (`:135`), and a commit (`:154`: fee split, reserves, repeg), each of which can revert or
/// write the state; `pair` ports the walls and the curve but not the preamble and the commit
/// yet, so the swap and its price refuse with a [`SimulationError::FatalError`] that says so,
/// never with an estimate, and the search of the limits stops at that refusal (a paused pair,
/// which refuses every input at the entry, has zero limits).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UniPoolV3State {
    state: State,
    implementation: Address,
    /// The block `apply_block` last announced: the time a quote is for.
    execution: Option<BlockRef>,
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

impl UniPoolV3State {
    pub fn new(state: State, implementation: Address) -> Self {
        Self { state, implementation, execution: None }
    }

    pub fn state(&self) -> &State {
        &self.state
    }

    pub fn implementation(&self) -> &Address {
        &self.implementation
    }

    /// The timestamp a quote is for: the announced execution block's, else the state's own.
    pub fn quote_timestamp(&self) -> u64 {
        self.execution
            .map_or(self.state.read_at.timestamp, |block| block.timestamp)
    }

    /// The curve's `(ann, gamma, D)` at `timestamp`, as `UniPoolPairRamp.currentAGammaAndD`
    /// (`UniPoolPairRamp.sol:72`) computes it from the state's ramp, checkpoint and committed
    /// reserves: the value `getCurveParams()` returns on chain.
    pub fn curve_at(&self, timestamp: u64) -> Result<(U256, U256, U256), SimulationError> {
        let pair = &self.state.pair;
        let ramp = Ramp {
            initial_ann: pair.initial_ann,
            initial_gamma: pair.initial_gamma,
            initial_time: pair.initial_a_gamma_time,
            future_ann: pair.future_ann,
            future_gamma: pair.future_gamma,
            future_time: pair.future_a_gamma_time,
        };
        let checkpoint = Checkpoint {
            d: pair.invariant_d,
            ann: pair.invariant_d_ann,
            gamma: pair.invariant_d_gamma,
        };
        let reserves = CommittedReserves {
            reserve0: self.state.token[0].pricing_reserve,
            reserve1: self.state.token[1].pricing_reserve,
            precision0: pair.precision0,
            precision1: pair.precision1,
            price_scale: pair.price_scale,
        };
        current_a_gamma_and_d(&ramp, timestamp, &checkpoint, &reserves)
            .map_err(|revert| SimulationError::InvalidInput(revert.to_string(), None))
    }

    fn side_of(&self, token: &Bytes) -> Option<usize> {
        self.state
            .token
            .iter()
            .position(|t| t.token_address.as_slice() == token.as_ref())
    }

    /// The sides of `token_in` and `token_out`, refused unless the pair trades one for the other.
    fn sides(
        &self,
        token_in: &Bytes,
        token_out: &Bytes,
    ) -> Result<(usize, usize), SimulationError> {
        let (Some(side_in), Some(side_out)) = (self.side_of(token_in), self.side_of(token_out))
        else {
            return Err(SimulationError::InvalidInput(
                format!("the pair does not trade {token_in} for {token_out}"),
                None,
            ));
        };
        if side_in == side_out {
            return Err(SimulationError::InvalidInput("token in is token out".to_string(), None));
        }
        Ok((side_in, side_out))
    }

    /// The swap entry's own checks in their order, then the swap, not ported yet:
    /// `UniPoolPairSwap.swapWithHint` (`UniPoolPairSwap.sol:84-87`) first requires the swap
    /// unpaused (`UniPoolPairUtils.sol:74`, `UniPoolPairPaused(PAUSE_SWAP)`), then `_swap`
    /// requires a nonzero input (`:106`, `UniPoolPairInvalidAmount()`). Every input that passes
    /// them reaches the preamble (`:112`) before the walls, and the commit (`:154`) after them, so
    /// it is refused here rather than quoted on the walls and the curve alone. A revert of the
    /// pair is an [`SimulationError::InvalidInput`] naming its error.
    fn quote(
        &self,
        amount_in: &BigUint,
        token_in: &Bytes,
        token_out: &Bytes,
    ) -> Result<GetAmountOutResult, SimulationError> {
        self.require_known_implementation()?;
        self.sides(token_in, token_out)?;
        // SwapParams.amountIn is a uint128
        if amount_in.bits() > 128 {
            return Err(SimulationError::InvalidInput(
                format!("amount {amount_in} exceeds the uint128 SwapParams.amountIn"),
                None,
            ));
        }
        if self.state.pair.paused_mask & PAUSE_SWAP != 0 {
            return Err(SimulationError::InvalidInput(
                format!("UniPoolPairPaused({PAUSE_SWAP})"),
                None,
            ));
        }
        if amount_in == &BigUint::ZERO {
            return Err(SimulationError::InvalidInput(
                "UniPoolPairInvalidAmount()".to_string(),
                None,
            ));
        }
        Err(Self::not_ported("swap"))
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

    /// The refusal of every method that needs a whole swap: `pair` does not port the swap's
    /// preamble (`UniPoolPairLiquidate.stabilizeEntryFencedOut`) and commit
    /// (`UniPoolPairSwap._applyFeesAndResidual`) yet, and no swap runs without them.
    fn not_ported(what: &str) -> SimulationError {
        SimulationError::FatalError(format!(
            "UniPool V3 {what} refused: a swap runs a preamble (interest accrual, liquidations, the \
             parked fence) and a commit (fee split, reserves, repeg) the simulator does not port yet"
        ))
    }
}

#[typetag::serde]
impl ProtocolSim for UniPoolV3State {
    /// The pair's static swap fee fields, `lpSwapFeePips + protocolSwapFeePips`, as a ratio. A
    /// swap's fee also depends on its direction, its size and the side's utilization (the dynamic
    /// LP fee and the utilization surcharge), which this number does not model: quotes come from
    /// `get_amount_out` only.
    fn fee(&self) -> f64 {
        let pips = self.state.pair.lp_swap_fee_pips + self.state.pair.protocol_swap_fee_pips;
        f64::from(pips) / 1_000_000.0
    }

    fn spot_price(&self, _base: &Token, _quote: &Token) -> Result<f64, SimulationError> {
        self.require_known_implementation()?;
        Err(Self::not_ported("spot_price"))
    }

    /// The swap of `amount_in`, as `UniPoolV3State::quote` runs it.
    fn get_amount_out(
        &self,
        amount_in: BigUint,
        token_in: &Token,
        token_out: &Token,
    ) -> Result<GetAmountOutResult, SimulationError> {
        self.quote(&amount_in, &token_in.address, &token_out.address)
    }

    /// The input [`max_input`] finds over the swap's own acceptance, and that input's output.
    ///
    /// The pair's acceptance is not monotone in the input, so the limit is an accepted input
    /// whose successor is accepted too, at most a ragged edge's few wei below the largest
    /// accepted input; below the limit the pair can still refuse an input (a hole at the bottom
    /// of its depth). An input the pair refuses is one the swap answers with
    /// [`SimulationError::InvalidInput`]; any other error stops the search and is returned, as
    /// the swap's refusal while it is not ported. `(0, 0)` when the pair refuses every input the
    /// search asks, as a paused pair does.
    fn get_limits(
        &self,
        sell_token: Bytes,
        buy_token: Bytes,
    ) -> Result<(BigUint, BigUint), SimulationError> {
        self.require_known_implementation()?;
        self.sides(&sell_token, &buy_token)?;
        let limit = max_input(|amount| match self.quote(amount, &sell_token, &buy_token) {
            Ok(_) => Ok(true),
            Err(SimulationError::InvalidInput(..)) => Ok(false),
            Err(error) => Err(error),
        })?;
        let Some(amount_in) = limit else {
            return Ok((BigUint::ZERO, BigUint::ZERO));
        };
        let amount_out = self
            .quote(&amount_in, &sell_token, &buy_token)?
            .amount;
        Ok((amount_in, amount_out))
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
        if let Some(by_token) = balances
            .component_balances
            .get(&delta.component_id)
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
        let next = BlockRef { number: block.number(), timestamp: block.timestamp() };
        let changed = self
            .execution
            .is_none_or(|previous| previous.timestamp != next.timestamp);
        self.execution = Some(next);
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A new block starts new transactions: the scratch a quote's `new_state` carried is cleared.
    #[test]
    fn test_transition_clears_the_transaction_scratch() {
        let mut state = UniPoolV3State::new(State::default(), simulated_implementation());
        state.state.tx.parked = [true, false];
        state.state.tx.debt_booked = [false, true];
        state
            .delta_transition(
                ProtocolStateDelta { component_id: "0x01".into(), ..Default::default() },
                &HashMap::new(),
                &Balances::default(),
            )
            .unwrap();
        assert_eq!(state.state.tx, TxScratch::default());
    }

    const TOKEN0: [u8; 20] = [0x0a; 20];
    const TOKEN1: [u8; 20] = [0x0b; 20];

    fn pair(paused_mask: u64) -> UniPoolV3State {
        let mut state = UniPoolV3State::new(State::default(), simulated_implementation());
        state.state.token[0].token_address = TOKEN0;
        state.state.token[1].token_address = TOKEN1;
        state.state.pair.paused_mask = paused_mask;
        state
    }

    fn limits(state: &UniPoolV3State, sell: [u8; 20], buy: [u8; 20]) -> LimitsResult {
        state.get_limits(Bytes::from(sell.to_vec()), Bytes::from(buy.to_vec()))
    }

    type LimitsResult = Result<(BigUint, BigUint), SimulationError>;

    /// A paused pair refuses every input at the swap entry (`UniPoolPairPaused`), so its limits
    /// are zero in both directions.
    #[test]
    fn test_paused_pair_has_zero_limits() {
        let state = pair(PAUSE_SWAP);
        for (sell, buy) in [(TOKEN0, TOKEN1), (TOKEN1, TOKEN0)] {
            assert_eq!(limits(&state, sell, buy).unwrap(), (BigUint::ZERO, BigUint::ZERO));
        }
    }

    /// The search of an unpaused pair stops at the swap's refusal for its preamble and commit,
    /// and returns it: no limit is reported without a quote behind it. A bit of `pausedMask`
    /// other than `PAUSE_SWAP` does not pause swaps.
    #[test]
    fn test_unpaused_pair_limits_stop_at_the_swap_refusal() {
        for paused_mask in [0, !PAUSE_SWAP] {
            match limits(&pair(paused_mask), TOKEN0, TOKEN1) {
                Err(SimulationError::FatalError(msg)) => {
                    assert!(msg.contains("preamble") && msg.contains("commit"), "{msg}")
                }
                other => panic!("pausedMask {paused_mask}: {other:?}"),
            }
        }
    }

    /// A token the pair does not trade is refused before any search, paused or not.
    #[test]
    fn test_limits_refuse_a_token_the_pair_does_not_trade() {
        for paused_mask in [0, PAUSE_SWAP] {
            let state = pair(paused_mask);
            for (sell, buy) in [([0x0c; 20], TOKEN1), (TOKEN0, TOKEN0)] {
                assert!(
                    matches!(limits(&state, sell, buy), Err(SimulationError::InvalidInput(..))),
                    "pausedMask {paused_mask}"
                );
            }
        }
    }

    /// The static fee fields of the ETH USDC/USDT pair (`lpSwapFeePips` 17,
    /// `protocolSwapFeePips` 0) and of the Arbitrum USD₮0/WETH pair (1000, 0).
    #[test]
    fn test_fee_is_the_static_fee_fields() {
        let mut state = UniPoolV3State::new(State::default(), simulated_implementation());
        state.state.pair.lp_swap_fee_pips = 17;
        assert_eq!(state.fee(), 0.000017);
        state.state.pair.lp_swap_fee_pips = 1000;
        assert_eq!(state.fee(), 0.001);
        state.state.pair.protocol_swap_fee_pips = 500;
        assert_eq!(state.fee(), 0.0015);
    }
}
