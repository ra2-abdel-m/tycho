//! The pair state a swap reads and writes (implementation
//! `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7`): the pair's ERC-7201 storage restricted to what
//! the swap path touches, both tokens' `balanceOf(pair)`, the block it was read at, and the
//! transaction's transient scratch.
//!
//! Field names are the Solidity storage names in snake case. A field narrower than 64 bits on
//! chain is a Rust integer; a wider one a [`U256`], a signed wider one (`fronted_yield`, `int128`)
//! a [`U256`] holding its two's-complement EVM word. The grids are complete: every tick whose
//! storage is not zero.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// The EVM word, ruint's `Uint<256, 4>`: `pair`'s `U256` and alloy-primitives' one.
pub type U256 = super::pair::U256;

/// A 20-byte account address.
pub type Address = [u8; 20];

/// Everything a swap of the pinned implementation reads or writes, for one pair.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct State {
    pub pair: Pair,
    /// `Storage.token0` and `Storage.token1`, scalars and the pair's balance of each.
    pub token: [Token; 2],
    /// The exec (limit-order) grids, by tick: `exec[0]` sells token0.
    pub exec: [BTreeMap<i32, ExecTick>; 2],
    /// The loan grids, by tick: `loans[0]` holds the token0-borrowed loans.
    pub loans: [BTreeMap<i32, LoanTick>; 2],
    /// `Storage.flipCell`, by tick.
    pub cells: BTreeMap<i32, FlipCell>,
    /// The block the state was read at.
    pub read_at: BlockRef,
    /// The transient storage of the transaction in progress: empty between transactions.
    pub tx: TxScratch,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockRef {
    pub number: u64,
    pub timestamp: u64,
}

/// `IUniPoolPairCore.Storage` scalars: slots m+0 … m+20, `lockedLiquidity`, `lpSupply` and the
/// surplus advances.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pair {
    pub factory: Address,
    pub capacity_model: Address,
    pub max_borrow_per_tick_bps: u32,
    pub max_borrow_per_tick_range_bps: u32,
    pub liquidation_penalty_bps: u16,
    pub tick_buffer: i16,

    pub fee_collector: Address,
    pub burn_fee_pips: u32,
    pub maker_fee_lent_pips: u32,
    pub maker_fee_non_lent_pips: u32,
    pub protocol_fee_thresholds: u32,

    pub precision0: u64,
    pub precision1: u64,
    pub borrow_limit_bps: u16,
    pub lend_borrow_bps: u16,
    pub swap_fee_gamma: u64,
    pub swap_price_tolerance_bps: u16,
    pub max_fill_ticks: u16,

    pub invariant_d_ann: u64,
    /// Bit 63 is `UniPoolPairRamp.CHECKPOINT_UNSOLVED`.
    pub invariant_d_gamma: u64,
    pub lp_swap_fee_pips: u32,
    pub lp_swap_out_fee_pips: u32,
    pub protocol_swap_fee_pips: u32,
    pub utilization_fee_max_pips: u32,
    pub utilization_kink_bps: u16,
    pub min_fill_ticks: u16,

    pub future_ann: u64,
    pub future_gamma: u64,
    pub future_a_gamma_time: u64,
    pub price_decay: u64,

    pub price_timestamp: u64,
    pub last_step_timestamp: u64,
    pub ma_time: u64,
    pub allowed_extra_profit: u64,
    pub adjustment_step: u64,

    pub initial_ann: u64,
    pub initial_gamma: u64,
    pub initial_a_gamma_time: u64,
    pub lent_order_factor_bps: u32,

    pub price_scale: U256,
    pub invariant_d: U256,
    pub price_oracle: U256,
    pub last_prices: U256,
    pub xcp_profit: U256,
    pub virtual_price: U256,
    pub price_buy: U256,
    pub price_sell: U256,

    pub min_token_amount0: U256,
    pub min_token_amount1: U256,
    pub next_order_id: U256,

    pub last_update_timestamp: u64,
    pub paused_mask: u64,
    pub tick_grid: TickGrid,

    pub next_loan_id: U256,

    pub locked_liquidity: U256,
    pub lp_supply: U256,
    pub surplus_advance0: U256,
    pub surplus_advance1: U256,
}

/// The pair's packed `TickGrid`, unpacked as `TickMath._lnBase` … `_rangeSize` read it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickGrid {
    pub ln_base: u64,
    pub min_tick: i32,
    pub max_tick: i32,
    pub range_size: u16,
}

/// One `TokenStorage`'s scalars, plus the pair's `balanceOf` in that token.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Token {
    pub token_address: Address,
    pub protocol_loan_fee_pips: u32,
    pub protocol_interest_fee_pips: u32,
    pub optimal_point_bps: u16,
    pub lend_factor_bps: u32,
    pub interest_rate_base_bps: u32,
    pub interest_rate_optimal_bps: u32,
    pub interest_rate_add_bps: u32,
    /// `int24`; `int24.max` while the side has no loan.
    pub lowest_tick: i32,

    pub pricing_reserve: U256,
    pub surplus_advanced: bool,
    pub protocol_fees_accumulated: U256,
    pub unrealized_interest_cut: U256,
    pub interest_multiplier: U256,
    pub interest_cut_fraction: U256,
    pub scaled_borrow: U256,
    pub total_borrowed: U256,
    /// `int128`, its two's-complement 256-bit word.
    pub fronted_yield: U256,
    pub supply_index: U256,
    pub reserve_dust_fraction: U256,
    pub total_supply_shares: U256,
    pub reserve_shares: U256,
    pub reserve_dust: U256,
    pub supply_balance: U256,
    pub supply_position_shares: U256,
    pub lent_collat_total: U256,
    pub collateral_balance: U256,
    pub lent_order_total: U256,
    pub order_balance: U256,
    pub fill_claims_owed: U256,

    /// `tokenAddress.balanceOf(pair)`: the walls' delivery budgets read it.
    pub balance_of: U256,
}

/// One tick of an exec grid: its bitmap bit and both sub-buckets at their current versions.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecTick {
    pub populated: bool,
    pub lent: SubBucket,
    pub dead: SubBucket,
}

/// A sub-bucket's `execVersions` leg and the raw `ExecBucket` words at that version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SubBucket {
    /// 60 bits.
    pub version: u64,
    /// 4 bits.
    pub tag: u8,
    pub bucket: ExecBucket,
}

/// `UniPoolTypes.ExecBucket`, raw storage words.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecBucket {
    pub order_norm_shares: U256,
    pub remaining_factor: U256,
    pub count: u64,
    pub scale: u64,
    pub output_owed: U256,
    /// Bit 255 is `UniPoolPairSlot.PARKED`.
    pub filled_yield_value: U256,
    pub order_fixed_norm: U256,
    pub resting_shares: U256,
    pub order_yield_principal_norm: U256,
    pub pot_norm: U256,
    pub yield_fill_acc: U256,
}

/// One loan tick at its current version.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoanTick {
    pub populated: bool,
    /// `tickVersion` (a `uint232` on chain; the decoder refuses one past 2^64, which `pair`'s
    /// 64-bit version cannot hold).
    pub version: u64,
    pub data: TickData,
}

/// `UniPoolTypes.TickData`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TickData {
    pub loans: u64,
    pub scaled_debt: U256,
    pub amount: U256,
    pub collateral: U256,
    pub lent_collateral: U256,
    pub collateral_shares: U256,
}

/// `UniPoolTypes.FlipCell`.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FlipCell {
    pub total_shares: U256,
    pub generation: u64,
    pub idle0: U256,
    pub idle1: U256,
}

/// The pair's transient storage one call of a transaction leaves to the next: the spot cache, the
/// preamble's parked verdict and the debt-booked marks. Cleared at the end of every transaction.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TxScratch {
    pub spot_cache: Option<SpotCache>,
    pub parked: [bool; 2],
    pub debt_booked: [bool; 2],
}

/// The transaction's one-entry solve cache, keyed on chain by `keccak256(value0, value1, ann,
/// gamma)`; the preimage is kept, which hits exactly when the hash does.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SpotCache {
    pub value0: U256,
    pub value1: U256,
    pub ann: U256,
    pub gamma: U256,
    /// `CryptoSwapMath.Priceability`, as its `u8`.
    pub status: u8,
    pub d: U256,
    pub live_spot_wad: U256,
}
