//! The three pairs' real histories, decoded and transitioned, against their states read on chain.
//!
//! - `assets/deltas.json`: per block and pair, what the indexer streams for the pair from the
//!   `ethereum-unipool-v3` package (its replay of every transaction of the three pairs, from their
//!   creation to 26541583 on Ethereum and 529164429 on Arbitrum; the package's own test checks
//!   those blocks against an end-to-end `substreams run`, change for change).
//! - `assets/states.json`: the pairs' states at the end of each of those blocks (and Ethereum
//!   26531378), read from the chain (storage, logs and `balanceOf` by RPC, every field checked
//!   against the pair's getters), each field under its Solidity name.
//! - `assets/curve_params.json`: `getCurveParams()` answered by each pair at those blocks.
//! - `assets/case_first_swaps.json`: 1295 swaps (a direction and an amount each) on the Ethereum
//!   pair's states, and the pair's answer to each.
//!
//! The expected states are parsed from `assets/states.json` by `expected_state`, with the file's
//! own names, independently of the attribute names the decoder reads.

use std::{collections::HashMap, str::FromStr};

use num_bigint::BigUint;
use serde_json::Value;
use tycho_client::feed::{synchronizer::ComponentWithState, BlockHeader};
use tycho_common::{
    dto::ProtocolStateDelta,
    models::{
        protocol::{ProtocolComponent, ProtocolComponentState},
        token::Token,
        Chain,
    },
    simulation::{
        errors::SimulationError,
        protocol_sim::{Balances, BlockContext, GetAmountOutResult, ProtocolSim},
    },
    Bytes,
};

use super::{
    state::UniPoolV3State,
    storage::{
        BlockRef, ExecBucket, ExecTick, FlipCell, LoanTick, State, SubBucket, TickData, U256,
    },
};
use crate::protocol::models::TryFromWithBlock;

const DELTAS: &str = include_str!("assets/deltas.json");
const STATES: &str = include_str!("assets/states.json");
const CURVE_PARAMS: &str = include_str!("assets/curve_params.json");
const CASE_FIRST_SWAPS: &str = include_str!("assets/case_first_swaps.json");

fn dec(value: &Value) -> U256 {
    U256::from_str(
        value
            .as_str()
            .expect("a decimal string"),
    )
    .expect("a decimal")
}

fn u64_of(value: &Value) -> u64 {
    value
        .as_str()
        .expect("a decimal string")
        .parse()
        .expect("a u64")
}

fn n<T: TryFrom<u64>>(value: &Value) -> T {
    T::try_from(u64_of(value)).unwrap_or_else(|_| panic!("{value} out of range"))
}

fn signed(value: &Value) -> i64 {
    value
        .as_str()
        .expect("a decimal string")
        .parse()
        .expect("an i64")
}

fn address(value: &Value) -> [u8; 20] {
    hex::decode(
        value
            .as_str()
            .unwrap()
            .trim_start_matches("0x"),
    )
    .unwrap()
    .try_into()
    .unwrap()
}

/// `int128` as its two's-complement 256-bit word.
fn int_word(value: &Value) -> U256 {
    let v = value.as_str().unwrap();
    match v.strip_prefix('-') {
        Some(abs) => U256::ZERO.wrapping_sub(U256::from_str(abs).unwrap()),
        None => U256::from_str(v).unwrap(),
    }
}

fn bucket(b: &Value) -> ExecBucket {
    ExecBucket {
        order_norm_shares: dec(&b["orderNormShares"]),
        remaining_factor: dec(&b["remainingFactor"]),
        count: u64_of(&b["count"]),
        scale: u64_of(&b["scale"]),
        output_owed: dec(&b["outputOwed"]),
        filled_yield_value: dec(&b["filledYieldValue"]),
        order_fixed_norm: dec(&b["orderFixedNorm"]),
        resting_shares: dec(&b["restingShares"]),
        order_yield_principal_norm: dec(&b["orderYieldPrincipalNorm"]),
        pot_norm: dec(&b["potNorm"]),
        yield_fill_acc: dec(&b["yieldFillAcc"]),
    }
}

/// A state document of `assets/states.json` as a [`State`].
fn expected_state(doc: &Value) -> State {
    let p = &doc["pair"];
    let mut s = State {
        read_at: BlockRef {
            number: u64_of(&doc["readAt"]["number"]),
            timestamp: u64_of(&doc["readAt"]["timestamp"]),
        },
        ..Default::default()
    };
    let pair = &mut s.pair;
    pair.factory = address(&p["factory"]);
    pair.capacity_model = address(&p["capacityModel"]);
    pair.max_borrow_per_tick_bps = n(&p["maxBorrowPerTickBps"]);
    pair.max_borrow_per_tick_range_bps = n(&p["maxBorrowPerTickRangeBps"]);
    pair.liquidation_penalty_bps = n(&p["liquidationPenaltyBps"]);
    pair.tick_buffer = i16::try_from(signed(&p["tickBuffer"])).unwrap();
    pair.fee_collector = address(&p["feeCollector"]);
    pair.burn_fee_pips = n(&p["burnFeePips"]);
    pair.maker_fee_lent_pips = n(&p["makerFeeLentPips"]);
    pair.maker_fee_non_lent_pips = n(&p["makerFeeNonLentPips"]);
    pair.protocol_fee_thresholds = n(&p["protocolFeeThresholds"]);
    pair.precision0 = n(&p["precision0"]);
    pair.precision1 = n(&p["precision1"]);
    pair.borrow_limit_bps = n(&p["borrowLimitBps"]);
    pair.lend_borrow_bps = n(&p["lendBorrowBps"]);
    pair.swap_fee_gamma = n(&p["swapFeeGamma"]);
    pair.swap_price_tolerance_bps = n(&p["swapPriceToleranceBps"]);
    pair.max_fill_ticks = n(&p["maxFillTicks"]);
    pair.invariant_d_ann = n(&p["invariantDAnn"]);
    pair.invariant_d_gamma = n(&p["invariantDGamma"]);
    pair.lp_swap_fee_pips = n(&p["lpSwapFeePips"]);
    pair.lp_swap_out_fee_pips = n(&p["lpSwapOutFeePips"]);
    pair.protocol_swap_fee_pips = n(&p["protocolSwapFeePips"]);
    pair.utilization_fee_max_pips = n(&p["utilizationFeeMaxPips"]);
    pair.utilization_kink_bps = n(&p["utilizationKinkBps"]);
    pair.min_fill_ticks = n(&p["minFillTicks"]);
    pair.future_ann = n(&p["futureAnn"]);
    pair.future_gamma = n(&p["futureGamma"]);
    pair.future_a_gamma_time = n(&p["futureAGammaTime"]);
    pair.price_decay = n(&p["priceDecay"]);
    pair.price_timestamp = n(&p["priceTimestamp"]);
    pair.last_step_timestamp = n(&p["lastStepTimestamp"]);
    pair.ma_time = n(&p["maTime"]);
    pair.allowed_extra_profit = n(&p["allowedExtraProfit"]);
    pair.adjustment_step = n(&p["adjustmentStep"]);
    pair.initial_ann = n(&p["initialAnn"]);
    pair.initial_gamma = n(&p["initialGamma"]);
    pair.initial_a_gamma_time = n(&p["initialAGammaTime"]);
    pair.lent_order_factor_bps = n(&p["lentOrderFactorBps"]);
    pair.price_scale = dec(&p["priceScale"]);
    pair.invariant_d = dec(&p["invariantD"]);
    pair.price_oracle = dec(&p["priceOracle"]);
    pair.last_prices = dec(&p["lastPrices"]);
    pair.xcp_profit = dec(&p["xcpProfit"]);
    pair.virtual_price = dec(&p["virtualPrice"]);
    pair.price_buy = dec(&p["priceBuy"]);
    pair.price_sell = dec(&p["priceSell"]);
    pair.min_token_amount0 = dec(&p["minTokenAmount0"]);
    pair.min_token_amount1 = dec(&p["minTokenAmount1"]);
    pair.next_order_id = dec(&p["nextOrderId"]);
    pair.last_update_timestamp = n(&p["lastUpdateTimestamp"]);
    pair.paused_mask = n(&p["pausedMask"]);
    pair.tick_grid.ln_base = n(&p["tickGrid"]["lnBase"]);
    pair.tick_grid.min_tick = i32::try_from(signed(&p["tickGrid"]["minTick"])).unwrap();
    pair.tick_grid.max_tick = i32::try_from(signed(&p["tickGrid"]["maxTick"])).unwrap();
    pair.tick_grid.range_size = n(&p["tickGrid"]["rangeSize"]);
    pair.next_loan_id = dec(&p["nextLoanId"]);
    pair.locked_liquidity = dec(&p["lockedLiquidity"]);
    pair.lp_supply = dec(&p["lpSupply"]);
    pair.surplus_advance0 = dec(&p["surplusAdvance0"]);
    pair.surplus_advance1 = dec(&p["surplusAdvance1"]);

    for side in 0..2 {
        let t = &doc[format!("token{side}")];
        let token = &mut s.token[side];
        token.token_address = address(&t["tokenAddress"]);
        token.protocol_loan_fee_pips = n(&t["protocolLoanFeePips"]);
        token.protocol_interest_fee_pips = n(&t["protocolInterestFeePips"]);
        token.optimal_point_bps = n(&t["optimalPointBps"]);
        token.lend_factor_bps = n(&t["lendFactorBps"]);
        token.interest_rate_base_bps = n(&t["interestRateBaseBps"]);
        token.interest_rate_optimal_bps = n(&t["interestRateOptimalBps"]);
        token.interest_rate_add_bps = n(&t["interestRateAddBps"]);
        token.lowest_tick = i32::try_from(signed(&t["lowestTick"])).unwrap();
        token.pricing_reserve = dec(&t["pricingReserve"]);
        token.surplus_advanced = t["surplusAdvanced"].as_bool().unwrap();
        token.protocol_fees_accumulated = dec(&t["protocolFeesAccumulated"]);
        token.unrealized_interest_cut = dec(&t["unrealizedInterestCut"]);
        token.interest_multiplier = dec(&t["interestMultiplier"]);
        token.interest_cut_fraction = dec(&t["interestCutFraction"]);
        token.scaled_borrow = dec(&t["scaledBorrow"]);
        token.total_borrowed = dec(&t["totalBorrowed"]);
        token.fronted_yield = int_word(&t["frontedYield"]);
        token.supply_index = dec(&t["supplyIndex"]);
        token.reserve_dust_fraction = dec(&t["reserveDustFraction"]);
        token.total_supply_shares = dec(&t["totalSupplyShares"]);
        token.reserve_shares = dec(&t["reserveShares"]);
        token.reserve_dust = dec(&t["reserveDust"]);
        token.supply_balance = dec(&t["supplyBalance"]);
        token.supply_position_shares = dec(&t["supplyPositionShares"]);
        token.lent_collat_total = dec(&t["lentCollatTotal"]);
        token.collateral_balance = dec(&t["collateralBalance"]);
        token.lent_order_total = dec(&t["lentOrderTotal"]);
        token.order_balance = dec(&t["orderBalance"]);
        token.fill_claims_owed = dec(&t["fillClaimsOwed"]);
        token.balance_of = dec(&t["balanceOf"]);

        for (tick, e) in doc["exec"][format!("token{side}")]
            .as_object()
            .unwrap()
        {
            let sub = |leg: &Value| SubBucket {
                version: u64_of(&leg["version"]),
                tag: n(&leg["tag"]),
                bucket: bucket(&leg["bucket"]),
            };
            s.exec[side].insert(
                tick.parse().unwrap(),
                ExecTick {
                    populated: e["populated"].as_bool().unwrap(),
                    lent: sub(&e["lent"]),
                    dead: sub(&e["dead"]),
                },
            );
        }
        for (tick, l) in doc["loans"][format!("token{side}")]
            .as_object()
            .unwrap()
        {
            let d = &l["data"];
            s.loans[side].insert(
                tick.parse().unwrap(),
                LoanTick {
                    populated: l["populated"].as_bool().unwrap(),
                    version: u64_of(&l["version"]),
                    data: TickData {
                        loans: u64_of(&d["loans"]),
                        scaled_debt: dec(&d["scaledDebt"]),
                        amount: dec(&d["amount"]),
                        collateral: dec(&d["collateral"]),
                        lent_collateral: dec(&d["lentCollateral"]),
                        collateral_shares: dec(&d["collateralShares"]),
                    },
                },
            );
        }
    }
    for (tick, c) in doc["cells"].as_object().unwrap() {
        s.cells.insert(
            tick.parse().unwrap(),
            FlipCell {
                total_shares: dec(&c["totalShares"]),
                generation: u64_of(&c["generation"]),
                idle0: dec(&c["idle0"]),
                idle1: dec(&c["idle1"]),
            },
        );
    }
    s
}

fn bytes(hex_str: &str) -> Bytes {
    Bytes::from_str(hex_str).unwrap()
}

/// The indexer's view of one pair, rebuilt from the streamed deltas.
#[derive(Default)]
struct Indexed {
    attributes: HashMap<String, Bytes>,
    balances: HashMap<Bytes, Bytes>,
}

impl Indexed {
    fn apply(&mut self, delta: &Value) {
        for name in delta["deleted"].as_array().unwrap() {
            self.attributes
                .remove(name.as_str().unwrap());
        }
        for (name, value) in delta["updated"].as_object().unwrap() {
            self.attributes
                .insert(name.clone(), bytes(value.as_str().unwrap()));
        }
        for (token, balance) in delta["balances"].as_object().unwrap() {
            self.balances
                .insert(bytes(token), bytes(balance.as_str().unwrap()));
        }
    }

    fn snapshot(&self, id: &str) -> ComponentWithState {
        ComponentWithState {
            state: ProtocolComponentState::new(id, self.attributes.clone(), self.balances.clone()),
            component: ProtocolComponent {
                id: id.to_string(),
                protocol_system: "unipool_v3".to_string(),
                ..Default::default()
            },
            component_tvl: None,
            entrypoints: vec![],
        }
    }
}

fn header(number: u64, timestamp: u64) -> BlockHeader {
    BlockHeader { number, timestamp, ..Default::default() }
}

async fn decode(snapshot: ComponentWithState, number: u64, timestamp: u64) -> UniPoolV3State {
    UniPoolV3State::try_from_with_header(
        snapshot,
        header(number, timestamp),
        &HashMap::default(),
        &HashMap::default(),
        &Default::default(),
    )
    .await
    .expect("the snapshot decodes")
}

fn transition(state: &mut UniPoolV3State, id: &str, delta: &Value) {
    let mut update = ProtocolStateDelta { component_id: id.to_string(), ..Default::default() };
    for name in delta["deleted"].as_array().unwrap() {
        update
            .deleted_attributes
            .insert(name.as_str().unwrap().to_string());
    }
    for (name, value) in delta["updated"].as_object().unwrap() {
        update
            .updated_attributes
            .insert(name.clone(), bytes(value.as_str().unwrap()));
    }
    let mut balances = Balances::default();
    let by_token = balances
        .component_balances
        .entry(id.to_string())
        .or_default();
    for (token, balance) in delta["balances"].as_object().unwrap() {
        by_token.insert(bytes(token), bytes(balance.as_str().unwrap()));
    }
    state
        .delta_transition(update, &HashMap::new(), &balances)
        .expect("the delta applies");
}

/// For each pair: decoded at every expected block from the indexer's view, and transitioned from
/// its creation block's snapshot through every later delta, the state equals the chain's;
/// `pair`'s `currentAGammaAndD` on it equals the pair's own `getCurveParams()`.
#[tokio::test]
async fn test_history_decodes_and_transitions_to_the_chain_states() {
    let deltas: Vec<Value> = serde_json::from_str(DELTAS).unwrap();
    let states: Value = serde_json::from_str(STATES).unwrap();
    let curve: Value = serde_json::from_str(CURVE_PARAMS).unwrap();
    let mut checked = 0;
    for (pair, by_block) in states["states"].as_object().unwrap() {
        let pair_deltas: Vec<&Value> = deltas
            .iter()
            .filter(|d| d["component"] == *pair)
            .collect();
        let mut expected_blocks: Vec<(u64, &Value)> = by_block
            .as_object()
            .unwrap()
            .iter()
            .map(|(b, s)| (b.parse().unwrap(), s))
            .collect();
        expected_blocks.sort_by_key(|(b, _)| *b);

        let mut indexed = Indexed::default();
        let mut transitioned: Option<UniPoolV3State> = None;
        let mut next = 0;
        for (block, doc) in expected_blocks {
            while next < pair_deltas.len() &&
                pair_deltas[next]["block"]
                    .as_u64()
                    .unwrap() <=
                    block
            {
                let delta = pair_deltas[next];
                indexed.apply(delta);
                match transitioned.as_mut() {
                    // the creation block's delta creates every attribute: the first snapshot
                    None => {
                        let (number, ts) = (
                            delta["block"].as_u64().unwrap(),
                            delta["timestamp"].as_u64().unwrap(),
                        );
                        transitioned = Some(decode(indexed.snapshot(pair), number, ts).await);
                    }
                    Some(state) => transition(state, pair, delta),
                }
                next += 1;
            }
            let expected = expected_state(doc);
            let read_at = expected.read_at;
            let decoded = decode(indexed.snapshot(pair), read_at.number, read_at.timestamp).await;
            assert_eq!(*decoded.state(), expected, "{pair} decoded at {block}");

            let transitioned = transitioned
                .as_ref()
                .expect("a delta at or before the block");
            let mut via_deltas = transitioned.state().clone();
            via_deltas.read_at = read_at;
            assert_eq!(via_deltas, expected, "{pair} transitioned to {block}");

            let chain = &curve[pair][block.to_string()];
            let (ann, gamma, d) = decoded
                .curve_at(read_at.timestamp)
                .unwrap();
            assert_eq!(
                (ann, gamma, d),
                (dec(&chain["ann"]), dec(&chain["gamma"]), dec(&chain["invariantD"])),
                "{pair} getCurveParams at {block}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 24);
}

fn token(address: &[u8; 20]) -> Token {
    Token::new(&Bytes::from(address.to_vec()), "T", 6, 0, &[Some(0)], Chain::Ethereum, 100)
}

/// Each recorded swap: the entry's own refusals (`UniPoolPairPaused`, `UniPoolPairInvalidAmount`)
/// come out as the chain's, and every swap the chain accepted or refused further on is refused for
/// the swap's preamble and commit: never a number. Each chain answer has its one expected refusal,
/// so a swap the entry refuses on chain is never let through to the not-ported refusal.
#[tokio::test]
async fn test_swaps_refuse_as_the_entry_does_and_never_estimate() {
    let states: Value = serde_json::from_str(STATES).unwrap();
    let pair = "0x61e35fabdd47d136d8684aa7886c435979c5a5f9";
    let cases: Value = serde_json::from_str(CASE_FIRST_SWAPS).unwrap();
    let mut decoded: HashMap<u64, UniPoolV3State> = HashMap::new();
    let mut counts: HashMap<String, usize> = HashMap::new();
    for row in cases["rows"].as_array().unwrap() {
        let block = row[0].as_u64().unwrap();
        let state = match decoded.get(&block) {
            Some(state) => state.clone(),
            None => {
                // the chain's state at the block (the decoding test proves the decoder gives it)
                let doc = &states["states"][pair][block.to_string()];
                let expected = expected_state(doc);
                let state = UniPoolV3State::new(expected, super::state::simulated_implementation());
                decoded.insert(block, state.clone());
                state
            }
        };
        let [token0, token1] =
            [&state.state().token[0], &state.state().token[1]].map(|t| token(&t.token_address));
        let (token_in, token_out) =
            if row[1].as_u64().unwrap() == 1 { (&token1, &token0) } else { (&token0, &token1) };
        let amount_in = BigUint::from_str(row[2].as_str().unwrap()).unwrap();
        let chain = row[3].as_str().unwrap();
        let result = state.get_amount_out(amount_in, token_in, token_out);
        match (chain, &result) {
            ("UniPoolPairPaused", Err(SimulationError::InvalidInput(msg, None))) => {
                assert_eq!(msg, "UniPoolPairPaused(1)")
            }
            ("UniPoolPairInvalidAmount", Err(SimulationError::InvalidInput(msg, None))) => {
                assert_eq!(msg, "UniPoolPairInvalidAmount()")
            }
            (
                "ok" |
                "UniPoolPairInsufficientSwapLiquidity" |
                "UniPoolPairExcessiveSpread" |
                "UniPoolPairInsufficientOutput",
                Err(SimulationError::FatalError(msg)),
            ) => assert_eq!(msg, SWAP_NOT_PORTED, "block {block} {row}"),
            _ => panic!("block {block} {row}: chain {chain}, simulator {result:?}"),
        }
        *counts
            .entry(chain.to_string())
            .or_default() += 1;
    }
    let expected: HashMap<String, usize> = [
        ("ok", 601),
        ("UniPoolPairInsufficientSwapLiquidity", 398),
        ("UniPoolPairExcessiveSpread", 188),
        ("UniPoolPairInsufficientOutput", 72),
        ("UniPoolPairInvalidAmount", 24),
        ("UniPoolPairPaused", 12),
    ]
    .into_iter()
    .map(|(answer, count)| (answer.to_string(), count))
    .collect();
    assert_eq!(counts, expected);
}

/// The refusal of a swap that passes the entry's checks: no swap runs without its preamble and
/// commit, which `pair` does not port yet.
const SWAP_NOT_PORTED: &str = "UniPool V3 swap refused: a swap runs a preamble (interest accrual, \
                               liquidations, the parked fence) and a commit (fee split, reserves, \
                               repeg) the simulator does not port yet";

/// The Ethereum USDC/USDT pair as the chain held it at `block`, from `assets/states.json`.
fn usdc_usdt_at(block: u64) -> (UniPoolV3State, Token, Token) {
    let states: Value = serde_json::from_str(STATES).unwrap();
    let doc = &states["states"]["0x61e35fabdd47d136d8684aa7886c435979c5a5f9"][block.to_string()];
    let state = UniPoolV3State::new(expected_state(doc), super::state::simulated_implementation());
    let [token0, token1] =
        [&state.state().token[0], &state.state().token[1]].map(|t| token(&t.token_address));
    (state, token0, token1)
}

/// The paused pair (block 26527061, `pausedMask` all ones) and the live one (block 26528434,
/// `pausedMask` 0), each with its two tokens.
fn paused_and_live() -> [(&'static str, (UniPoolV3State, Token, Token)); 2] {
    let paused = usdc_usdt_at(26527061);
    assert_eq!(paused.0.state().pair.paused_mask, u64::MAX);
    let live = usdc_usdt_at(26528434);
    assert_eq!(live.0.state().pair.paused_mask, 0);
    [("paused", paused), ("live", live)]
}

fn refusal(result: Result<GetAmountOutResult, SimulationError>) -> String {
    match result {
        Err(SimulationError::InvalidInput(msg, None)) => msg,
        other => panic!("not an entry refusal: {other:?}"),
    }
}

/// A zero input in both directions: the paused pair answers `UniPoolPairPaused(1)`, as the chain
/// does (`swapWithHint` checks the pause before `_swap` checks the amount; two recorded swaps of 0
/// at block 26527061 answer it), and the live pair `UniPoolPairInvalidAmount()`.
#[test]
fn test_zero_amount_is_refused_after_the_pause_check() {
    for (name, (state, token0, token1)) in paused_and_live() {
        let expected =
            if name == "paused" { "UniPoolPairPaused(1)" } else { "UniPoolPairInvalidAmount()" };
        for (token_in, token_out) in [(&token0, &token1), (&token1, &token0)] {
            let result = state.get_amount_out(BigUint::ZERO, token_in, token_out);
            assert_eq!(refusal(result), expected, "{name} pair");
        }
    }
}

/// `SwapParams.amountIn` is a `uint128` and the executor narrows the router's amount with
/// `SafeCast.toUint128` before it calls the pair, so 2^128 is refused by that bound on the paused
/// pair as on the live one, before the pause check; so are 2^192, set only in the fourth 64-bit
/// limb, and 2^256, wider than any uint256. 2^128 - 1 passes the bound: the paused pair answers
/// its pause, the live one reaches the swap, refused as not ported.
#[test]
fn test_input_past_uint128_is_refused_before_the_pause_check() {
    let past: BigUint = BigUint::from(1u8) << 128;
    let max = &past - 1u8;
    for (name, (state, token0, token1)) in paused_and_live() {
        for (token_in, token_out) in [(&token0, &token1), (&token1, &token0)] {
            let result = state.get_amount_out(past.clone(), token_in, token_out);
            assert_eq!(
                refusal(result),
                "amount 340282366920938463463374607431768211456 exceeds the uint128 \
                 SwapParams.amountIn",
                "{name} pair"
            );
            for bits in [192u32, 256] {
                let far = BigUint::from(1u8) << bits;
                let result = state.get_amount_out(far.clone(), token_in, token_out);
                assert_eq!(
                    refusal(result),
                    format!("amount {far} exceeds the uint128 SwapParams.amountIn"),
                    "{name} pair, 2^{bits}"
                );
            }
            let result = state.get_amount_out(max.clone(), token_in, token_out);
            match (name, result) {
                ("paused", Err(SimulationError::InvalidInput(msg, None))) => {
                    assert_eq!(msg, "UniPoolPairPaused(1)")
                }
                ("live", Err(SimulationError::FatalError(msg))) => {
                    assert_eq!(msg, SWAP_NOT_PORTED)
                }
                (_, other) => panic!("{name} pair, 2^128 - 1: {other:?}"),
            }
        }
    }
}

/// A new timestamp changes the quotes, the same one does not; a transition clears the scratch.
#[test]
fn test_apply_block_reports_a_new_timestamp() {
    let mut state = UniPoolV3State::new(State::default(), super::state::simulated_implementation());
    assert!(state.apply_block(&BlockContext::new(10, 100)));
    assert!(!state.apply_block(&BlockContext::new(11, 100)));
    assert!(state.apply_block(&BlockContext::new(12, 112)));
    assert_eq!(state.quote_timestamp(), 112);
}

/// An unknown attribute is ignored; a new implementation stops the quotes.
#[test]
fn test_transition_ignores_unknown_attributes_and_follows_the_implementation() {
    let mut state = UniPoolV3State::new(State::default(), super::state::simulated_implementation());
    let mut delta = ProtocolStateDelta { component_id: "0x01".into(), ..Default::default() };
    delta
        .updated_attributes
        .insert("a_later_attribute".into(), Bytes::from(vec![1]));
    delta
        .updated_attributes
        .insert("implementation".into(), Bytes::from(vec![0x11; 20]));
    state
        .delta_transition(delta, &HashMap::new(), &Balances::default())
        .unwrap();
    let t = token(&[0; 20]);
    assert!(matches!(
        state.get_amount_out(BigUint::from(1u8), &t, &t),
        Err(SimulationError::FatalError(msg)) if msg.contains("implementation 0x1111")
    ));
}

/// A snapshot missing a scalar, or part of a tick, is refused, not read as zero.
#[tokio::test]
async fn test_an_incomplete_snapshot_is_refused() {
    let deltas: Vec<Value> = serde_json::from_str(DELTAS).unwrap();
    let pair = "0x61e35fabdd47d136d8684aa7886c435979c5a5f9";
    let mut indexed = Indexed::default();
    indexed.apply(
        deltas
            .iter()
            .find(|d| d["component"] == pair)
            .unwrap(),
    );
    let decode_err = |snapshot| async {
        UniPoolV3State::try_from_with_header(
            snapshot,
            header(1, 1),
            &HashMap::default(),
            &HashMap::default(),
            &Default::default(),
        )
        .await
        .err()
        .map(|err| err.to_string())
    };

    let mut partial_tick = indexed.snapshot(pair);
    partial_tick
        .state
        .attributes
        .insert("exec0/5/populated".into(), Bytes::from(vec![1]));
    let err = decode_err(partial_tick)
        .await
        .expect("refused");
    assert!(err.contains("exec0/5/lent/version"), "{err}");

    let mut no_scalar = indexed.snapshot(pair);
    no_scalar
        .state
        .attributes
        .remove("price_scale");
    let err = decode_err(no_scalar)
        .await
        .expect("refused");
    assert!(err.contains("price_scale"), "{err}");

    let mut other_implementation = indexed.snapshot(pair);
    other_implementation
        .state
        .attributes
        .insert("implementation".into(), Bytes::from(vec![0x11; 20]));
    let err = decode_err(other_implementation)
        .await
        .expect("refused");
    assert!(err.contains("implementation 0x1111"), "{err}");
}

/// The pair's own `getCurveParams()` mid-ramp, its ramp fields overridden by an eth_call state
/// override at 26541583 (`assets/curve_ramp_probe.json`), its refusal of a ramp past `MAX_A`, and
/// its cached checkpoint served while the stamp matches although the reserves re-solve otherwise:
/// `pair`'s `currentAGammaAndD` on the chain state with the same fields gives the same
/// `(ann, gamma, D)`, `D` re-solved from the reserves, and the same revert.
#[test]
fn test_curve_mid_ramp_matches_the_pair() {
    let states: Value = serde_json::from_str(STATES).unwrap();
    let probes: Value = serde_json::from_str(include_str!("assets/curve_ramp_probe.json")).unwrap();
    let pair = probes["pair"].as_str().unwrap();
    let mut checked = 0;
    for probe in probes["probes"].as_array().unwrap() {
        let block = probe["block"].as_u64().unwrap();
        let mut state = expected_state(&states["states"][pair][block.to_string()]);
        if let Some(ramp) = probe.get("ramp") {
            state.pair.initial_ann = u64_of(&ramp["initialAnn"]);
            state.pair.initial_gamma = u64_of(&ramp["initialGamma"]);
            state.pair.initial_a_gamma_time = u64_of(&ramp["initialAGammaTime"]);
            state.pair.future_ann = u64_of(&ramp["futureAnn"]);
            state.pair.future_gamma = u64_of(&ramp["futureGamma"]);
            state.pair.future_a_gamma_time = u64_of(&ramp["futureAGammaTime"]);
        }
        if let Some(d) = probe.get("invariantD") {
            state.pair.invariant_d = dec(d);
        }
        let sim = UniPoolV3State::new(state, super::state::simulated_implementation());
        let got = sim.curve_at(probe["timestamp"].as_u64().unwrap());
        match (&probe["getCurveParams"], &probe["revert"]) {
            (Value::Object(chain), Value::Null) => assert_eq!(
                got.unwrap(),
                (dec(&chain["ann"]), dec(&chain["gamma"]), dec(&chain["invariantD"])),
                "{}",
                probe["name"]
            ),
            (Value::Null, Value::String(selector)) => {
                // 0x06add2ea is CryptoSwapInvalidInput()
                assert_eq!(selector, "0x06add2ea");
                assert!(matches!(
                    got,
                    Err(SimulationError::InvalidInput(ref msg, None)) if msg == "CryptoSwapInvalidInput()"
                ));
            }
            other => panic!("malformed probe {other:?}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 4);
}
