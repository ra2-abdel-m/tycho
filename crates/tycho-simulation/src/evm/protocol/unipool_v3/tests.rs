//! The three pairs' real histories, streamed and decoded, against their states read on chain.
//!
//! - `assets/deltas.json`: per block and pair, what the indexer streams for the pair from the
//!   `ethereum-unipool-v3` package (its replay of every transaction of the three pairs, from their
//!   creation to 26553131 on Ethereum and 529873165 on Arbitrum; the package's own test checks the
//!   indexed state after each of them against the chain's).
//! - `assets/states.json`: the pairs' states at the end of each of those blocks (and Ethereum
//!   26531378), read from the chain (storage, logs and `balanceOf` by RPC, every field checked
//!   against the pair's getters), each field under its Solidity name.
//! - `assets/curve_params.json`: `getCurveParams()` answered by each pair at those blocks.
//! - `assets/transfer_deltas.json`: two more blocks of the Ethereum USDC/USDT pair, after its last
//!   one in `assets/deltas.json`, as the indexer would stream them. They were simulated from that
//!   block (`eth_simulateV1`): liquidity added, USDT orders that lend, USDT loans and the liquidity
//!   burned back; then, a month later, only a transfer of 1,000.000007 USDT to the pair.
//! - `assets/swaps.json`: swaps of the deployed pair, and its answer to each: the output or the
//!   revert. `live` holds swaps on the three pairs' states of `assets/states.json`, `reached` swaps
//!   on states reached by real calls on a fork (loans due, orders filled, a ramp, ...), each with
//!   its state. A sequence is one transaction: its swaps run one after the other at its timestamp.
//!
//! The expected states are parsed from `assets/states.json` by `expected_state`, with the file's
//! own names, independently of the attribute names the decoder reads.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    str::FromStr,
};

use num_bigint::BigUint;
use num_traits::ToPrimitive;
use rstest::rstest;
use serde_json::Value;
use tycho_client::feed::{
    synchronizer::{ComponentWithState, Snapshot, StateSyncMessage},
    BlockHeader, FeedMessage,
};
use tycho_common::{
    dto::ProtocolStateDelta,
    models::{
        blockchain::BlockAggregatedChanges,
        protocol::{
            ComponentBalance, ProtocolComponent, ProtocolComponentState,
            ProtocolComponentStateDelta,
        },
        token::Token,
        Chain,
    },
    simulation::{
        errors::SimulationError,
        protocol_sim::{Balances, BlockContext, ProtocolSim},
    },
    Bytes,
};

use super::{
    pair::{
        self, Block, CellAt, ExecBucket, ExecTick, FlipCell, LoanTick, Revert, State, SubBucket,
        TickData, U256,
    },
    state::{simulated_implementation, UniPoolV3State},
};
use crate::{
    evm::decoder::TychoStreamDecoder, protocol::models::TryFromWithBlock, utils::decimals_scale,
};

const DELTAS: &str = include_str!("assets/deltas.json");
const TRANSFER_DELTAS: &str = include_str!("assets/transfer_deltas.json");
const STATES: &str = include_str!("assets/states.json");
const CURVE_PARAMS: &str = include_str!("assets/curve_params.json");
const SWAPS: &str = include_str!("assets/swaps.json");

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
        read_at: Block {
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
            s.exec[side].ticks.push(ExecTick {
                tick: tick.parse().unwrap(),
                populated: e["populated"].as_bool().unwrap(),
                lent: sub(&e["lent"]),
                dead: sub(&e["dead"]),
            });
        }
        s.exec[side]
            .ticks
            .sort_by_key(|t| t.tick);
        for (tick, l) in doc["loans"][format!("token{side}")]
            .as_object()
            .unwrap()
        {
            let d = &l["data"];
            s.loans[side].ticks.push(LoanTick {
                tick: tick.parse().unwrap(),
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
            });
        }
        s.loans[side]
            .ticks
            .sort_by_key(|t| t.tick);
    }
    for (tick, c) in doc["cells"].as_object().unwrap() {
        s.cells.push(CellAt {
            tick: tick.parse().unwrap(),
            cell: FlipCell {
                total_shares: dec(&c["totalShares"]),
                generation: u64_of(&c["generation"]),
                idle0: dec(&c["idle0"]),
                idle1: dec(&c["idle1"]),
            },
        });
    }
    s.cells.sort_by_key(|c| c.tick);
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

/// A pair's stream, as the indexer sends it and a consumer decodes it.
struct PairStream {
    id: String,
    decoder: TychoStreamDecoder<BlockHeader>,
}

impl PairStream {
    /// Starts with the snapshot of the pair at `creation`, the block that creates every attribute.
    async fn start(creation: &Value) -> (Self, UniPoolV3State) {
        let chain = Chain::from_str(creation["chain"].as_str().unwrap()).unwrap();
        let mut decoder = TychoStreamDecoder::new(chain);
        decoder.register_decoder::<UniPoolV3State>("unipool_v3");
        let id = creation["component"]
            .as_str()
            .unwrap()
            .to_string();
        let mut indexed = Indexed::default();
        indexed.apply(creation);
        let states = HashMap::from([(id.clone(), indexed.snapshot(&id))]);
        let stream = Self { id, decoder };
        let state = stream
            .decode(creation, Snapshot { states, vm_storage: HashMap::new() }, None)
            .await;
        (stream, state)
    }

    /// The pair's state after the block of `delta`. What the block did not change is not sent: a
    /// block without an attribute change has no state delta for the pair.
    async fn next(&self, delta: &Value) -> UniPoolV3State {
        let mut changes = BlockAggregatedChanges::default();
        let updated: HashMap<String, Bytes> = delta["updated"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(name, value)| (name.clone(), bytes(value.as_str().unwrap())))
            .collect();
        let deleted: HashSet<String> = delta["deleted"]
            .as_array()
            .unwrap()
            .iter()
            .map(|name| name.as_str().unwrap().to_string())
            .collect();
        if !updated.is_empty() || !deleted.is_empty() {
            changes.state_deltas.insert(
                self.id.clone(),
                ProtocolComponentStateDelta::new(&self.id, updated, deleted),
            );
        }
        for (token, balance) in delta["balances"].as_object().unwrap() {
            let balance = bytes(balance.as_str().unwrap());
            let balance =
                ComponentBalance::new(bytes(token), balance, 0.0, Bytes::default(), &self.id);
            changes
                .component_balances
                .entry(self.id.clone())
                .or_default()
                .insert(balance.token.clone(), balance);
        }
        self.decode(delta, Snapshot::default(), Some(changes))
            .await
    }

    async fn decode(
        &self,
        delta: &Value,
        snapshots: Snapshot,
        deltas: Option<BlockAggregatedChanges>,
    ) -> UniPoolV3State {
        let header = header(delta["block"].as_u64().unwrap(), delta["timestamp"].as_u64().unwrap());
        let message =
            StateSyncMessage { header, snapshots, deltas, removed_components: HashMap::new() };
        let update = self
            .decoder
            .decode(&FeedMessage {
                state_msgs: HashMap::from([("unipool_v3".to_string(), message)]),
                sync_states: HashMap::new(),
            })
            .await
            .expect("the message decodes");
        update.states[&self.id]
            .as_any()
            .downcast_ref::<UniPoolV3State>()
            .expect("a UniPool V3 state")
            .clone()
    }
}

/// For each pair: decoded at every expected block from the indexer's view, and streamed from its
/// creation block's snapshot through every later block, the state equals the chain's;
/// `pair`'s `currentAGammaAndD` on it equals the pair's own `getCurveParams()`.
#[tokio::test]
async fn test_history_decodes_and_streams_to_the_chain_states() {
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
        let mut streamed: Option<(PairStream, UniPoolV3State)> = None;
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
                match streamed.as_mut() {
                    None => streamed = Some(PairStream::start(delta).await),
                    Some((stream, state)) => *state = stream.next(delta).await,
                }
                next += 1;
            }
            let expected = expected_state(doc);
            let read_at = expected.read_at;
            let decoded = decode(indexed.snapshot(pair), read_at.number, read_at.timestamp).await;
            assert_eq!(*decoded.state(), expected, "{pair} decoded at {block}");

            let (_, streamed) = streamed
                .as_ref()
                .expect("a delta at or before the block");
            let mut via_deltas = streamed.state().clone();
            via_deltas.read_at = read_at;
            assert_eq!(via_deltas, expected, "{pair} streamed to {block}");

            let chain = &curve[pair][block.to_string()];
            let (ann, gamma, d) = curve_at(decoded.state(), read_at.timestamp).unwrap();
            assert_eq!(
                (ann, gamma, d),
                (dec(&chain["ann"]), dec(&chain["gamma"]), dec(&chain["invariantD"])),
                "{pair} getCurveParams at {block}"
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 32);
}

/// A block that only transfers tokens to the pair changes its balance and none of its attributes.
/// The streamed state follows it: each USDT output is what the pair pays in the next block, first
/// without the transfer, then after it. The balance sets the budgets the pair fills its orders
/// from, so the larger swaps buy more after the transfer.
#[tokio::test]
async fn test_a_transfer_to_the_pair_reaches_its_quotes() {
    let deltas: Vec<Value> = serde_json::from_str(DELTAS).unwrap();
    let mut history = deltas
        .iter()
        .filter(|delta| delta["component"] == USDC_USDT);
    let (stream, _) = PairStream::start(history.next().unwrap()).await;
    for delta in history {
        stream.next(delta).await;
    }
    let [used, transfer]: [Value; 2] = serde_json::from_str(TRANSFER_DELTAS).unwrap();
    let mut before = stream.next(&used).await;
    let after = stream.next(&transfer).await;
    // the block after the transfer's
    before.apply_block(&BlockContext::new(26553135, 1798935215));
    assert_eq!(after.quote_block(), before.quote_block());

    let [usdc, usdt] = before
        .state()
        .token
        .map(|t| token(&t.token_address));
    for (amount_in, without, with) in [
        (1_000_000_007_u64, "1001283816", "1001283816"),
        (9_999_999_967, "10011729172", "10011729518"),
        (15_000_000_013, "15016473018", "15016473479"),
        (21_000_000_001, "21021916640", "21021917216"),
    ] {
        for (state, expected) in [(&before, without), (&after, with)] {
            let quote = state
                .get_amount_out(BigUint::from(amount_in), &usdc, &usdt)
                .unwrap();
            assert_eq!(quote.amount.to_string(), expected, "{amount_in} USDC");
        }
    }
}

/// Every swap of the three pairs to 04/12/2026, from the pairs' `Swap` logs: the pair, the block,
/// whether token0 came out, the input and the output.
const REAL_SWAPS: [(&str, u64, bool, &str, &str); 12] = [
    (USDC_USDT, 26528358, true, "1000000", "999060"),
    (USDC_USDT, 26528427, true, "1000000", "999059"),
    (USDC_USDT, 26528434, false, "999059", "999964"),
    (USDC_USDT, 26528459, true, "324903", "324597"),
    (USDC_USDT, 26528692, true, "1000000", "999059"),
    (USDC_USDT, 26541366, true, "500000", "499528"),
    (USDC_USDT, 26541583, false, "499528", "499981"),
    (USDC_USDT, 26553105, true, "5315542667", "5310423371"),
    (USDC_USDT, 26553108, true, "5315542667", "5309386937"),
    (USDC_USDT, 26553131, false, "672576004", "673892168"),
    (USDT0_WETH, 529785089, true, "1135653853290645", "1863606"),
    (EV_WETH, 529785040, true, "2176636084050389", "23729880376188708887489"),
];
const USDC_USDT: &str = "0x61e35fabdd47d136d8684aa7886c435979c5a5f9";
const USDT0_WETH: &str = "0xd3c4fb4c2e5d7b833d1cdd13414bc9ee8b0e2341";
const EV_WETH: &str = "0x701733b745c5313512331cb5dc42da3db657e625";

/// Each real swap, quoted on the pair's state before it at its block: the output is the amount the
/// pair paid, and the returned state, once its transaction has ended, is the pair's state after it,
/// field for field.
#[test]
fn test_real_swaps_are_quoted_as_the_pair_paid_them() {
    let states: Value = serde_json::from_str(STATES).unwrap();
    for (pair, block, is_token0_out, amount_in, amount_out) in REAL_SWAPS {
        let by_block = states["states"][pair]
            .as_object()
            .unwrap();
        let before = by_block
            .keys()
            .map(|b| b.parse::<u64>().unwrap())
            .filter(|b| *b < block)
            .max()
            .unwrap();
        let before = expected_state(&by_block[&before.to_string()]);
        let after = expected_state(&by_block[&block.to_string()]);
        let execution = BlockContext::new(block, after.read_at.timestamp);
        let [mut state, mut after] = [before, after]
            .map(|state| UniPoolV3State::new(pair.into(), state, simulated_implementation()));
        assert!(state.apply_block(&execution));
        assert!(after.apply_block(&execution));

        let [token0, token1] = state
            .state()
            .token
            .map(|t| token(&t.token_address));
        let (token_in, token_out) =
            if is_token0_out { (&token1, &token0) } else { (&token0, &token1) };
        let amount_in = BigUint::from_str(amount_in).unwrap();
        let swap = state
            .get_amount_out(amount_in, token_in, token_out)
            .unwrap();
        assert_eq!(swap.amount.to_string(), amount_out, "{pair} at {block}");

        let mut left = swap.new_state;
        assert!(!left.apply_block(&execution));
        assert!(!ProtocolSim::eq(&after, left.as_ref()));
        left.delta_transition(ProtocolStateDelta::default(), &HashMap::new(), &Balances::default())
            .unwrap();
        let left = left
            .as_any()
            .downcast_ref::<UniPoolV3State>()
            .unwrap();
        assert_eq!(left, &after, "{pair} after {block}");
    }
}

/// What the pair's `getCurveParams()` answers at `timestamp`: the curve's `(ann, gamma, D)`.
fn curve_at(state: &State, timestamp: u64) -> pair::Result<(U256, U256, U256)> {
    state
        .call(timestamp, state.read_at.number, |call| call.current_a_gamma_and_d())
        .map(|(curve, _)| curve)
}

fn token(address: &[u8; 20]) -> Token {
    Token::new(&Bytes::from(address.to_vec()), "T", 6, 0, &[Some(0)], Chain::Ethereum, 100)
}

/// Runs every sequence of `swaps` on `state` through `get_amount_out`, each swap on the state the
/// one before it returned, and holds each answer to the pair's: the output to the wei, or the
/// revert. Counts the answers: the outputs under "output", a revert under its name.
fn check_swaps(
    state: &UniPoolV3State,
    swaps: &Value,
    what: &str,
    counts: &mut BTreeMap<String, usize>,
) {
    let tokens = [0, 1].map(|side: usize| token(&state.state().token[side].token_address));
    for sequence in swaps.as_array().unwrap() {
        let mut state: Box<dyn ProtocolSim> = Box::new(state.clone());
        state.apply_block(&BlockContext::new(0, sequence[0].as_u64().unwrap()));
        for (i, swap) in sequence[1]
            .as_array()
            .unwrap()
            .iter()
            .enumerate()
        {
            let token_out = usize::from(swap[0].as_u64().unwrap() == 0);
            let amount_in = BigUint::from_str(swap[1].as_str().unwrap()).unwrap();
            let expected = swap[2].as_str().unwrap();
            let got = state.get_amount_out(amount_in, &tokens[1 - token_out], &tokens[token_out]);
            let at = format!("{what}, swap {i} of {sequence}");
            let answer = match got {
                Ok(result) => {
                    assert_eq!(result.amount.to_string(), expected, "{at}");
                    state = result.new_state;
                    "output".to_string()
                }
                Err(SimulationError::InvalidInput(revert, None)) => {
                    assert_eq!(revert, expected, "{at}");
                    revert
                }
                Err(other) => panic!("{at}: {other:?}"),
            };
            *counts.entry(answer).or_default() += 1;
        }
    }
}

fn expect_counts(counts: &BTreeMap<String, usize>, expected: &[(&str, usize)]) {
    let expected: BTreeMap<String, usize> = expected
        .iter()
        .map(|(answer, count)| (answer.to_string(), *count))
        .collect();
    assert_eq!(counts, &expected);
}

/// Swaps on the three pairs' own states, from dust to past the pair's depth, alone and several in
/// one transaction: each answered as the deployed pair answered it.
#[test]
fn test_swaps_on_the_pairs_states_match_the_chain() {
    let swaps: Value = serde_json::from_str(SWAPS).unwrap();
    let states: Value = serde_json::from_str(STATES).unwrap();
    let mut counts = BTreeMap::new();
    for case in swaps["live"].as_array().unwrap() {
        let (pair, block) = (case["pair"].as_str().unwrap(), case["block"].as_str().unwrap());
        // the chain's state at the block (the decoding test proves the decoder gives it)
        let state = expected_state(&states["states"][pair][block]);
        let state = UniPoolV3State::new(pair.into(), state, simulated_implementation());
        check_swaps(&state, &case["swaps"], &format!("{pair} at {block}"), &mut counts);
    }
    expect_counts(
        &counts,
        &[
            ("UniPoolPairExcessiveSpread()", 198),
            ("UniPoolPairInsufficientOutput()", 95),
            ("UniPoolPairInsufficientSwapLiquidity()", 277),
            ("UniPoolPairInvalidAmount()", 50),
            ("UniPoolPairPaused(1)", 70),
            ("output", 801),
        ],
    );
}

/// Swaps on states the three pairs have not reached yet (loans to liquidate, orders filled and
/// flipped, a parked side, a ramp, a repeg at its cap, ...), each state left by real calls of the
/// deployed implementation on a fork: each answered as the pair answered it there.
#[test]
fn test_swaps_on_states_reached_on_a_fork_match_the_chain() {
    let swaps: Value = serde_json::from_str(SWAPS).unwrap();
    let mut counts = BTreeMap::new();
    for case in swaps["reached"].as_array().unwrap() {
        let state = UniPoolV3State::new(
            "0x01".into(),
            expected_state(&case["state"]),
            simulated_implementation(),
        );
        check_swaps(&state, &case["swaps"], case["name"].as_str().unwrap(), &mut counts);
    }
    expect_counts(
        &counts,
        &[
            ("UniPoolPairExcessiveSpread()", 72),
            ("UniPoolPairFeeCommitUnpriceable()", 3),
            ("UniPoolPairInsufficientOutput()", 66),
            ("UniPoolPairInsufficientSwapLiquidity()", 72),
            ("UniPoolPairLiquidationParked()", 44),
            ("output", 1117),
        ],
    );
}

/// The limits and the spot price on the three pairs' states, both directions. The limit is an input
/// the pair accepts, its successor is accepted too, and its output is the second number. The spot
/// price is the price of a small swap (a thousandth of the limit) to 0.1%, and no more than it: no
/// swap buys cheaper. The numbers are the search's on the pair's own acceptance: EV/WETH selling EV
/// has the ragged edge `limits` describes.
#[rstest]
#[case::usdc_usdt(
    USDC_USDT,
    26553131,
    [("48502789316", "48538572186"), ("1523844688", "1503057341")]
)]
#[case::usdc_usdt_filling_orders_first(
    USDC_USDT,
    26553105,
    [("44013720839", "44026300444"), ("6129381627", "6118364960")]
)]
#[case::usdt0_weth(
    USDT0_WETH,
    529161352,
    [("1951805", "1096367204279117"), ("1142141190196222", "1873583")]
)]
#[case::ev_weth(
    EV_WETH,
    529164429,
    [
        ("29820195981163480216141", "2559081265624453"),
        ("2661614445109340", "28671434742498945615740"),
    ]
)]
fn test_limits_and_spot_price(
    #[case] pair: &str,
    #[case] block: u64,
    #[case] expected: [(&str, &str); 2],
) {
    let states: Value = serde_json::from_str(STATES).unwrap();
    let state = expected_state(&states["states"][pair][block.to_string()]);
    let decimals = [state.pair.precision0, state.pair.precision1].map(|p| 18 - p.ilog10());
    let tokens = [0, 1]
        .map(|side| Token { decimals: decimals[side], ..token(&state.token[side].token_address) });
    let state = UniPoolV3State::new(pair.into(), state, simulated_implementation());
    for (side_in, limits) in expected.into_iter().enumerate() {
        let (token_in, token_out) = (&tokens[side_in], &tokens[1 - side_in]);
        let quote = |amount: &BigUint| {
            state
                .get_amount_out(amount.clone(), token_in, token_out)
                .unwrap()
                .amount
        };
        let (max_in, max_out) = state
            .get_limits(token_in.address.clone(), token_out.address.clone())
            .unwrap();
        assert_eq!((max_in.to_string().as_str(), max_out.to_string().as_str()), limits);
        assert_eq!(quote(&max_in), max_out);
        quote(&(&max_in + 1u8));

        let small = &max_in / 1000u32;
        let paid = small.to_f64().unwrap() / decimals_scale(token_in.decimals);
        let bought = quote(&small).to_f64().unwrap() / decimals_scale(token_out.decimals);
        let spot = state
            .spot_price(token_out, token_in)
            .unwrap();
        let premium = paid / bought / spot - 1.0;
        assert!((-1e-9..1e-3).contains(&premium), "{pair}: spot {spot}, premium {premium}");
    }
}

/// A paused pair refuses every input, so its limits are zero and it has no spot price; its static
/// fee fields still read. A `pausedMask` bit other than the swap's does not pause swaps.
#[test]
fn test_paused_pair_has_zero_limits() {
    let [(_, (paused, token0, token1)), (_, (live, ..))] = paused_and_live();
    for (token_in, token_out) in [(&token0, &token1), (&token1, &token0)] {
        let limits = |state: &UniPoolV3State| {
            state
                .get_limits(token_in.address.clone(), token_out.address.clone())
                .unwrap()
        };
        assert_eq!(limits(&paused), (BigUint::ZERO, BigUint::ZERO));
        assert_eq!(refusal(paused.spot_price(token_out, token_in)), "UniPoolPairPaused(1)");

        let mut others_paused = live.state().clone();
        others_paused.pair.paused_mask = u64::MAX - 1;
        let others_paused =
            UniPoolV3State::new(USDC_USDT.into(), others_paused, simulated_implementation());
        assert_eq!(limits(&others_paused), limits(&live));
        assert_ne!(limits(&live).0, BigUint::ZERO);
    }
    assert_eq!(paused.fee(), 0.000017);
}

/// The fee is the two static fee fields.
#[test]
fn test_fee_is_the_static_fee_fields() {
    let mut state = State::default();
    state.pair.lp_swap_fee_pips = 1000;
    state.pair.protocol_swap_fee_pips = 500;
    assert_eq!(UniPoolV3State::new("0x01".into(), state, simulated_implementation()).fee(), 0.0015);
}

/// The gas of swaps of USDC/USDT at Ethereum 26541365, against the node's `eth_estimateGas` of each
/// (net of the intrinsic and calldata gas): curve alone, one tick of orders, then eleven.
#[rstest]
#[case::curve(1, "92975957", 355_722)]
#[case::one_tick_of_orders(1, "844643646", 721_528)]
#[case::curve_other_way(0, "46951688", 368_638)]
#[case::five_ticks_of_orders(0, "25147442845", 1_641_721)]
fn test_gas_is_close_to_the_nodes_estimate(
    #[case] side_in: usize,
    #[case] amount_in: &str,
    #[case] estimate: u64,
) {
    let (mut state, token0, token1) = usdc_usdt_at(26535749);
    state.apply_block(&BlockContext::new(26541365, 1796201651));
    let tokens = [&token0, &token1];
    let gas = state
        .get_amount_out(BigUint::from_str(amount_in).unwrap(), tokens[side_in], tokens[1 - side_in])
        .unwrap()
        .gas
        .to_f64()
        .unwrap();
    let error = gas / estimate as f64 - 1.0;
    assert!(error.abs() < 0.06, "gas {gas}, estimate {estimate}");
}

/// A quoted state and the state a quote returns, its transaction's scratch included, read back from
/// JSON as they were.
#[test]
fn test_states_survive_json() {
    let (state, token0, token1) = usdc_usdt_at(26553131);
    let swap = state
        .get_amount_out(BigUint::from(1_000_000u32), &token0, &token1)
        .unwrap();
    let after = swap
        .new_state
        .as_any()
        .downcast_ref::<UniPoolV3State>()
        .unwrap();
    assert!(after.state().tx.spot_cache.is_some());
    for state in [&state, after] {
        let json = serde_json::to_string(state as &dyn ProtocolSim).unwrap();
        let read: Box<dyn ProtocolSim> = serde_json::from_str(&json).unwrap();
        assert!(ProtocolSim::eq(state, read.as_ref()));
    }
}

/// The recorded state named `name` of `assets/swaps.json`, with its two tokens.
fn reached(name: &str) -> (State, [Token; 2]) {
    let swaps: Value = serde_json::from_str(SWAPS).unwrap();
    let case = swaps["reached"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == name)
        .unwrap();
    let state = expected_state(&case["state"]);
    let tokens = [0, 1].map(|side: usize| token(&state.token[side].token_address));
    (state, tokens)
}

/// The best order may be one whose maker lends it: with the other orders of the state gone, the
/// price is still the first order's, the one a small swap pays.
#[test]
fn test_spot_price_of_a_lent_order() {
    let (mut state, tokens) = reached("orders on both sides");
    for order in state
        .exec
        .iter_mut()
        .flat_map(|grid| &mut grid.ticks)
    {
        order.dead.tag = 0;
    }
    let state = UniPoolV3State::new("0x01".into(), state, simulated_implementation());
    let [usdt, weth] = tokens;
    let weth = Token { decimals: 18, ..weth };
    let spot = state.spot_price(&weth, &usdt).unwrap();
    let bought = state
        .get_amount_out(BigUint::from(10_000_000u32), &usdt, &weth)
        .unwrap()
        .amount
        .to_f64()
        .unwrap();
    let premium = 10.0 / (bought / 1e18) / spot - 1.0;
    assert!((-1e-9..1e-4).contains(&premium), "spot {spot}, premium {premium}");
}

/// The gas of swaps that liquidate loans and that fill lent orders, against the call's own gas on
/// the fork that reached the state.
#[rstest]
#[case::loans("loans due by price", 1796081868, "99999877", 2_207_025)]
#[case::lent_orders("flipped liquidity cells", 1796082048, "3476560104", 1_205_662)]
fn test_gas_is_close_to_the_calls(
    #[case] name: &str,
    #[case] timestamp: u64,
    #[case] amount_in: &str,
    #[case] measured: u64,
) {
    let (state, [token0, token1]) = reached(name);
    let mut state = UniPoolV3State::new("0x01".into(), state, simulated_implementation());
    state.apply_block(&BlockContext::new(0, timestamp));
    let gas = state
        .get_amount_out(BigUint::from_str(amount_in).unwrap(), &token1, &token0)
        .unwrap()
        .gas
        .to_f64()
        .unwrap();
    let error = gas / measured as f64 - 1.0;
    assert!(error.abs() < 0.06, "gas {gas}, measured {measured}");
}

/// A side whose due loans the swap's preamble leaves parked cannot come out: its limits are zero
/// and its price is the pair's refusal. The other direction trades.
#[test]
fn test_a_parked_side_has_no_price() {
    let (state, [token0, token1]) = reached("a parked side");
    let mut state = UniPoolV3State::new("0x01".into(), state, simulated_implementation());
    state.apply_block(&BlockContext::new(0, 1796088767));
    assert_eq!(refusal(state.spot_price(&token0, &token1)), "UniPoolPairLiquidationParked()");
    let limits = |token_in: &Token, token_out: &Token| {
        state
            .get_limits(token_in.address.clone(), token_out.address.clone())
            .unwrap()
    };
    assert_eq!(limits(&token1, &token0), (BigUint::ZERO, BigUint::ZERO));
    assert_ne!(limits(&token0, &token1).0, BigUint::ZERO);
    assert!(state
        .spot_price(&token1, &token0)
        .is_ok());
}

/// A pair can hold less of a token than it accounts for, once the token's issuer destroyed some of
/// it. A swap is refused when the pair holds one unit less than its output, and pays it when the
/// pair holds exactly that: both as the deployed pair answers at 26553131 (`eth_call`, its balance
/// of the output token overridden). The limits end at what the pair holds; holding nothing, it has
/// no limits and no price.
#[test]
fn test_an_output_the_pair_does_not_hold_is_refused() {
    let (live, usdc, usdt) = usdc_usdt_at(26553131);
    let amount_in = BigUint::from(1_000_000_007u32);
    for (side_out, token_in, token_out, output) in
        [(0, &usdt, &usdc, 992_751_611u32), (1, &usdc, &usdt, 1_001_090_322)]
    {
        let holding = |balance: u32| {
            let mut state = live.state().clone();
            state.token[side_out].balance_of = U256::from(balance);
            UniPoolV3State::new(USDC_USDT.into(), state, simulated_implementation())
        };
        let exact = holding(output);
        let swap = exact
            .get_amount_out(amount_in.clone(), token_in, token_out)
            .unwrap();
        assert_eq!(swap.amount, BigUint::from(output));

        let short = holding(output - 1);
        let quote = |amount: BigUint| short.get_amount_out(amount, token_in, token_out);
        assert_eq!(refusal(quote(amount_in.clone())), "OutputNotHeld()");
        let limits = |state: &UniPoolV3State| {
            state
                .get_limits(token_in.address.clone(), token_out.address.clone())
                .unwrap()
        };
        let (max_in, max_out) = limits(&short);
        assert_eq!(quote(max_in.clone()).unwrap().amount, max_out);
        quote(&max_in + 1u8).unwrap();
        assert_eq!(refusal(quote(max_in + 2u8)), "OutputNotHeld()");
        short
            .spot_price(token_out, token_in)
            .unwrap();

        let empty = holding(0);
        assert_eq!(limits(&empty), (BigUint::ZERO, BigUint::ZERO));
        assert_eq!(refusal(empty.spot_price(token_out, token_in)), "OutputNotHeld()");
    }
}

/// What the simulator cannot answer is a fatal error of every method, never taken for a refusal of
/// the pair: here a loan tick whose version the liquidation would move past the 64 bits it holds.
#[test]
fn test_a_limit_of_the_simulator_is_fatal() {
    let (mut state, [token0, token1]) = reached("loans due by price");
    for loan in state
        .loans
        .iter_mut()
        .flat_map(|grid| &mut grid.ticks)
    {
        loan.version = u64::MAX;
    }
    let state = UniPoolV3State::new("0x01".into(), state, simulated_implementation());
    let fatal = |error: SimulationError| {
        assert!(
            matches!(&error, SimulationError::FatalError(m) if m.contains("a loan tick version past")),
            "{error:?}"
        );
    };
    fatal(
        state
            .get_amount_out(BigUint::from(1_000_000u32), &token0, &token1)
            .unwrap_err(),
    );
    fatal(
        state
            .get_limits(token0.address.clone(), token1.address.clone())
            .unwrap_err(),
    );
    fatal(
        state
            .spot_price(&token1, &token0)
            .unwrap_err(),
    );
}

/// The Ethereum USDC/USDT pair as the chain held it at `block`, from `assets/states.json`.
fn usdc_usdt_at(block: u64) -> (UniPoolV3State, Token, Token) {
    let states: Value = serde_json::from_str(STATES).unwrap();
    let doc = &states["states"][USDC_USDT][block.to_string()];
    let state =
        UniPoolV3State::new(USDC_USDT.into(), expected_state(doc), simulated_implementation());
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

fn refusal<T: std::fmt::Debug>(result: Result<T, SimulationError>) -> String {
    match result {
        Err(SimulationError::InvalidInput(msg, None)) => msg,
        other => panic!("not a refusal: {other:?}"),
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
/// its pause, the live one that no curve prices it, as the pair does (`eth_call` of `swapWithHint`
/// at block 26528434, both directions: `0xdca9e934`).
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
            let expected = if name == "paused" {
                "UniPoolPairPaused(1)"
            } else {
                "UniPoolPairInsufficientSwapLiquidity()"
            };
            assert_eq!(refusal(result), expected, "{name} pair, 2^128 - 1");
        }
    }
}

/// A token the pair does not trade, on either side, and the same token on both sides are refused
/// before the pair's own checks, on the paused pair as on the live one, by every method that takes
/// the tokens.
#[test]
fn test_tokens_the_pair_does_not_trade_are_refused() {
    let foreign = token(&[0x0c; 20]);
    for (name, (state, token0, token1)) in paused_and_live() {
        let not_traded = |token_in: &Token, token_out: &Token| {
            format!("the pair does not trade {} for {}", token_in.address, token_out.address)
        };
        let same = "token in is token out".to_string();
        for (token_in, token_out, expected) in [
            (&foreign, &token0, not_traded(&foreign, &token0)),
            (&foreign, &token1, not_traded(&foreign, &token1)),
            (&token0, &foreign, not_traded(&token0, &foreign)),
            (&token1, &foreign, not_traded(&token1, &foreign)),
            (&foreign, &foreign, not_traded(&foreign, &foreign)),
            (&token0, &token0, same.clone()),
            (&token1, &token1, same),
        ] {
            let at = format!("{name} pair, {} for {}", token_in.address, token_out.address);
            let quote = state.get_amount_out(BigUint::from(1_000_000u32), token_in, token_out);
            assert_eq!(refusal(quote), expected, "{at}");
            let limits = state.get_limits(token_in.address.clone(), token_out.address.clone());
            assert_eq!(refusal(limits), expected, "{at}");
            assert_eq!(refusal(state.spot_price(token_out, token_in)), expected, "{at}");
        }
    }
}

/// A new timestamp changes the quotes, the same one does not.
#[test]
fn test_apply_block_reports_a_new_timestamp() {
    let mut state =
        UniPoolV3State::new("0x01".into(), State::default(), simulated_implementation());
    assert!(state.apply_block(&BlockContext::new(10, 100)));
    assert!(!state.apply_block(&BlockContext::new(11, 100)));
    assert!(state.apply_block(&BlockContext::new(12, 112)));
    assert_eq!(state.quote_block(), Block { number: 12, timestamp: 112 });
}

/// A quote runs in the announced block, else in the one the state was read at, and never before the
/// pair's last write: a delta newer than the announced block moves the quote to its write.
#[test]
fn test_quotes_never_run_before_the_pairs_last_write() {
    let mut state = State { read_at: Block { number: 9, timestamp: 90 }, ..Default::default() };
    state.pair.last_update_timestamp = 80;
    let mut state = UniPoolV3State::new("0x01".into(), state, simulated_implementation());
    assert_eq!(state.quote_block(), Block { number: 9, timestamp: 90 });
    state.apply_block(&BlockContext::new(10, 100));
    let mut delta = ProtocolStateDelta { component_id: "0x01".into(), ..Default::default() };
    delta
        .updated_attributes
        .insert("last_update_timestamp".into(), Bytes::from(vec![104]));
    state
        .delta_transition(delta, &HashMap::new(), &Balances::default())
        .unwrap();
    assert_eq!(state.quote_block(), Block { number: 10, timestamp: 104 });
}

/// An unknown attribute is ignored; a new implementation stops the quotes.
#[test]
fn test_transition_ignores_unknown_attributes_and_follows_the_implementation() {
    let mut state =
        UniPoolV3State::new("0x01".into(), State::default(), simulated_implementation());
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

    for (present, missing) in [
        ("exec0/5/populated", "exec0/5/lent/version"),
        ("exec1/5/populated", "exec1/5/lent/version"),
        ("loans0/5/populated", "loans0/5/version"),
        ("loans1/5/populated", "loans1/5/version"),
        ("cells/5/generation", "cells/5/total_shares"),
    ] {
        let mut partial_tick = indexed.snapshot(pair);
        partial_tick
            .state
            .attributes
            .insert(present.into(), Bytes::from(vec![1]));
        let err = decode_err(partial_tick)
            .await
            .expect("refused");
        assert!(err.contains(missing), "{present}: {err}");
    }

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
        let got = curve_at(&state, probe["timestamp"].as_u64().unwrap());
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
                assert_eq!(got, Err(Revert::CryptoSwapInvalidInput));
            }
            other => panic!("malformed probe {other:?}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 4);
}
