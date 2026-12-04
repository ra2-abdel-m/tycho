// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The pair's state: everything a swap of the pinned implementation reads or writes.
//!
//! The pair's ERC-7201 storage (`IUniPoolPairCore.Storage`) restricted to what the swap path
//! touches, both tokens' `balanceOf(pair)`, the block it was read at, and the transient storage of
//! the transaction in progress. It carries every slot a later swap can read, in the same
//! transaction or after any other call: the grids hold every tick whose storage is not zero. The
//! two slots a swap writes and no swap ever reads (a bucket below its leg's current version,
//! `execScaleAcc`) are left out.
//!
//! Field names are the Solidity storage names in snake case. A field narrower than 64 bits on chain
//! is a Rust integer (`uint24` is `u32`, `int24` is `i32`), a wider one a [`U256`], a signed wider
//! one (`frontedYield`, `int128`) a [`U256`] holding its sign-extended two's-complement EVM word. A
//! [`U256`] field narrower than 256 bits on chain (`pricingReserve` is a `uint128`) holds a value
//! of that width: a reader refuses one past it.

use std::vec::Vec;

use serde::{Deserialize, Serialize};

use crate::evm::protocol::unipool_v3::pair::{curve::Priceability, U256};

/// A 20-byte account address.
pub type Address = [u8; 20];

/// A block, by number and timestamp (`block.timestamp`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct Block {
    /// `block.number`.
    pub number: u64,
    /// `block.timestamp`.
    pub timestamp: u64,
}

/// A token side: a `TokenStorage storage` parameter of the source, `s.token0` or `s.token1`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub enum Side {
    /// `s.token0`.
    Token0,
    /// `s.token1`.
    Token1,
}

impl Side {
    /// The side of `isToken0`.
    #[must_use]
    pub const fn of(is_token0: bool) -> Self {
        if is_token0 {
            Self::Token0
        } else {
            Self::Token1
        }
    }
}

/// Everything a swap of the pinned implementation reads or writes, for one pair (module
/// documentation).
#[derive(Clone, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct State {
    /// The pair-level part of the storage.
    pub pair: Pair,
    /// `Storage.token0` and `Storage.token1` (`TokenStorage`), scalars and balances.
    pub token: [Token; 2],
    /// The two exec (limit-order) grids: `exec[0]` is token0's (makers selling token0, filled by a
    /// token0-out swap).
    pub exec: [ExecGrid; 2],
    /// The two loan grids: `loans[0]` the token0-borrowed loans' ticks.
    pub loans: [LoanGrid; 2],
    /// `Storage.flipCell` entries, ascending by tick: every tick whose cell has shares, idle
    /// tokens or a pot.
    pub cells: Vec<CellAt>,
    /// The block the state was read at (or, after a simulated swap, the block that swap ran in).
    pub read_at: Block,
    /// The transient storage of the transaction in progress: empty in a state read from the chain,
    /// carried from one call to the next of the same transaction.
    pub tx: TxScratch,
}

impl State {
    /// `TokenStorage storage` of `side`.
    #[must_use]
    pub const fn token(&self, side: Side) -> &Token {
        let [token0, token1] = &self.token;
        match side {
            Side::Token0 => token0,
            Side::Token1 => token1,
        }
    }

    /// Clears the transient storage, as the end of a transaction does on chain: the next call
    /// starts a new transaction.
    pub fn end_transaction(&mut self) {
        self.tx = TxScratch::default();
    }
}

/// `IUniPoolPairCore.Storage` (IUniPoolPairCore.sol:168), its scalar fields: slots m+0 … m+21 of
/// the ERC-7201 namespace `UniPoolPair.storage.main`, and the LP and surplus fields after the token
/// sides. The mappings the swap reads are in [`State`] (`exec`, `loans`, `cells`); those it never
/// reads (`orderBatch`, `loanBatch`, `supply0/1`, `nonceBitmap`, `liquidityPosition`,
/// `execScaleAcc`) are not modelled.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct Pair {
    /// `factory`.
    pub factory: Address,
    /// `capacityModel`.
    pub capacity_model: Address,
    /// `maxBorrowPerTickBps`.
    pub max_borrow_per_tick_bps: u32,
    /// `maxBorrowPerTickRangeBps`.
    pub max_borrow_per_tick_range_bps: u32,
    /// `liquidationPenaltyBps`.
    pub liquidation_penalty_bps: u16,
    /// `tickBuffer`.
    pub tick_buffer: i16,

    /// `feeCollector`.
    pub fee_collector: Address,
    /// `burnFeePips` (uint24).
    pub burn_fee_pips: u32,
    /// `makerFeeLentPips` (uint24).
    pub maker_fee_lent_pips: u32,
    /// `makerFeeNonLentPips` (uint24).
    pub maker_fee_non_lent_pips: u32,
    /// `protocolFeeThresholds` (uint24).
    pub protocol_fee_thresholds: u32,

    /// `precision0`.
    pub precision0: u64,
    /// `precision1`.
    pub precision1: u64,
    /// `borrowLimitBps`.
    pub borrow_limit_bps: u16,
    /// `lendBorrowBps`.
    pub lend_borrow_bps: u16,
    /// `swapFeeGamma`.
    pub swap_fee_gamma: u64,
    /// `swapPriceToleranceBps`.
    pub swap_price_tolerance_bps: u16,
    /// `maxFillTicks`.
    pub max_fill_ticks: u16,

    /// `invariantDAnn`.
    pub invariant_d_ann: u64,
    /// `invariantDGamma`; bit 63 is `UniPoolPairRamp.CHECKPOINT_UNSOLVED`.
    pub invariant_d_gamma: u64,
    /// `lpSwapFeePips` (uint24).
    pub lp_swap_fee_pips: u32,
    /// `lpSwapOutFeePips` (uint24).
    pub lp_swap_out_fee_pips: u32,
    /// `protocolSwapFeePips` (uint24).
    pub protocol_swap_fee_pips: u32,
    /// `utilizationFeeMaxPips` (uint24).
    pub utilization_fee_max_pips: u32,
    /// `utilizationKinkBps`.
    pub utilization_kink_bps: u16,
    /// `minFillTicks`.
    pub min_fill_ticks: u16,

    /// `futureAnn`.
    pub future_ann: u64,
    /// `futureGamma`.
    pub future_gamma: u64,
    /// `futureAGammaTime`.
    pub future_a_gamma_time: u64,
    /// `priceDecay`.
    pub price_decay: u64,

    /// `priceTimestamp` (uint40).
    pub price_timestamp: u64,
    /// `lastStepTimestamp` (uint40).
    pub last_step_timestamp: u64,
    /// `maTime` (uint48).
    pub ma_time: u64,
    /// `allowedExtraProfit`.
    pub allowed_extra_profit: u64,
    /// `adjustmentStep`.
    pub adjustment_step: u64,

    /// `initialAnn`.
    pub initial_ann: u64,
    /// `initialGamma`.
    pub initial_gamma: u64,
    /// `initialAGammaTime`.
    pub initial_a_gamma_time: u64,
    /// `lentOrderFactorBps`.
    pub lent_order_factor_bps: u32,

    /// `priceScale`.
    pub price_scale: U256,
    /// `invariantD`.
    pub invariant_d: U256,
    /// `priceOracle`.
    pub price_oracle: U256,
    /// `lastPrices`.
    pub last_prices: U256,
    /// `xcpProfit`.
    pub xcp_profit: U256,
    /// `virtualPrice`.
    pub virtual_price: U256,
    /// `priceBuy`.
    pub price_buy: U256,
    /// `priceSell`.
    pub price_sell: U256,

    /// `minTokenAmount0` (uint128).
    pub min_token_amount0: U256,
    /// `minTokenAmount1` (uint128).
    pub min_token_amount1: U256,
    /// `nextOrderId`.
    pub next_order_id: U256,

    /// `lastUpdateTimestamp`.
    pub last_update_timestamp: u64,
    /// `pausedMask`.
    pub paused_mask: u64,
    /// `tickGrid`.
    pub tick_grid: TickGrid,

    /// `nextLoanId`.
    pub next_loan_id: U256,

    /// `lockedLiquidity` (uint96).
    pub locked_liquidity: U256,
    /// `lpSupply`.
    pub lp_supply: U256,
    /// `surplusAdvance0` (uint128).
    pub surplus_advance0: U256,
    /// `surplusAdvance1` (uint128).
    pub surplus_advance1: U256,
}

/// The pair's packed `TickGrid` (UniPoolTypes.sol:19, `TickMath._buildGrid`), unpacked.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct TickGrid {
    /// `lnBase`.
    pub ln_base: u64,
    /// `minTick` (`int24`).
    pub min_tick: i32,
    /// `maxTick` (`int24`).
    pub max_tick: i32,
    /// `rangeSize`.
    pub range_size: u16,
}

/// One `TokenStorage` (UniPoolTypes.sol:106), its scalar fields (slots t+0 … t+12), plus the pair's
/// `balanceOf` in that token. The mappings are in [`State`] (`exec`, `loans`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct Token {
    /// `tokenAddress`.
    pub token_address: Address,
    /// `protocolLoanFeePips` (uint24).
    pub protocol_loan_fee_pips: u32,
    /// `protocolInterestFeePips` (uint24).
    pub protocol_interest_fee_pips: u32,
    /// `optimalPointBps`.
    pub optimal_point_bps: u16,
    /// `lendFactorBps`.
    pub lend_factor_bps: u32,
    /// `interestRateBaseBps`.
    pub interest_rate_base_bps: u32,
    /// `interestRateOptimalBps`.
    pub interest_rate_optimal_bps: u32,
    /// `interestRateAddBps`.
    pub interest_rate_add_bps: u32,
    /// `lowestTick` (int24); `int24.max` while the side has no loan.
    pub lowest_tick: i32,

    /// `pricingReserve` (uint128).
    pub pricing_reserve: U256,
    /// `surplusAdvanced`.
    pub surplus_advanced: bool,
    /// `protocolFeesAccumulated` (uint128).
    pub protocol_fees_accumulated: U256,
    /// `unrealizedInterestCut` (uint128).
    pub unrealized_interest_cut: U256,
    /// `interestMultiplier` (uint184).
    pub interest_multiplier: U256,
    /// `interestCutFraction` (uint72).
    pub interest_cut_fraction: U256,
    /// `scaledBorrow`.
    pub scaled_borrow: U256,
    /// `totalBorrowed` (uint128).
    pub total_borrowed: U256,
    /// `frontedYield` (int128), its sign-extended two's-complement word.
    pub fronted_yield: U256,
    /// `supplyIndex`.
    pub supply_index: U256,
    /// `reserveDustFraction` (uint96).
    pub reserve_dust_fraction: U256,
    /// `totalSupplyShares` (uint160).
    pub total_supply_shares: U256,
    /// `reserveShares` (uint128).
    pub reserve_shares: U256,
    /// `reserveDust` (uint128).
    pub reserve_dust: U256,
    /// `supplyBalance` (uint128).
    pub supply_balance: U256,
    /// `supplyPositionShares` (uint128).
    pub supply_position_shares: U256,
    /// `lentCollatTotal` (uint128).
    pub lent_collat_total: U256,
    /// `collateralBalance` (uint128).
    pub collateral_balance: U256,
    /// `lentOrderTotal` (uint128).
    pub lent_order_total: U256,
    /// `orderBalance` (uint128).
    pub order_balance: U256,
    /// `fillClaimsOwed`.
    pub fill_claims_owed: U256,

    /// `tokenAddress.balanceOf(pair)`: the wall delivery budgets read it
    /// (UniPoolPairClaim.sol:32).
    pub balance_of: U256,
}

/// One side's exec grid: `TokenStorage.execTick`, `execTickDead`, `execVersions` and `execBitmap`.
#[derive(Clone, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct ExecGrid {
    /// Ascending by tick: every tick whose `execBitmap` bit is set, every tick of a cell, and
    /// every tick whose version legs or current-version bucket words are not zero.
    pub ticks: Vec<ExecTick>,
}

/// One tick of an exec grid: its bitmap bit and both sub-buckets at their current versions.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct ExecTick {
    /// The tick (`int24`).
    pub tick: i32,
    /// The `execBitmap` bit.
    pub populated: bool,
    /// The lent sub-bucket (`execTick`).
    pub lent: SubBucket,
    /// The non-lent sub-bucket (`execTickDead`).
    pub dead: SubBucket,
}

/// One exec sub-bucket: its leg of the `execVersions` word and the `ExecBucket`'s raw storage words
/// at `TickId(tick, version)`.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct SubBucket {
    /// The 60-bit version.
    pub version: u64,
    /// The 4-bit tag.
    pub tag: u8,
    /// The raw storage words (a FRESH slot's stay unwritten and its tag stands for them).
    pub bucket: ExecBucket,
}

/// `UniPoolTypes.ExecBucket` (UniPoolTypes.sol:282), raw storage words.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct ExecBucket {
    /// `orderNormShares`.
    pub order_norm_shares: U256,
    /// `remainingFactor` (uint128).
    pub remaining_factor: U256,
    /// `count`.
    pub count: u64,
    /// `scale`.
    pub scale: u64,
    /// `outputOwed`.
    pub output_owed: U256,
    /// `filledYieldValue`; bit 255 is `UniPoolPairSlot.PARKED`.
    pub filled_yield_value: U256,
    /// `orderFixedNorm`.
    pub order_fixed_norm: U256,
    /// `restingShares`.
    pub resting_shares: U256,
    /// `orderYieldPrincipalNorm`.
    pub order_yield_principal_norm: U256,
    /// `potNorm`.
    pub pot_norm: U256,
    /// `yieldFillAcc`.
    pub yield_fill_acc: U256,
}

/// One side's loan grid: `TokenStorage.tick`, `tickVersion` and `tickBitmap`.
#[derive(Clone, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct LoanGrid {
    /// Ascending by tick: every tick whose `tickBitmap` bit is set, or whose version or `TickData`
    /// at that version is not zero.
    pub ticks: Vec<LoanTick>,
}

/// One loan tick at its current version.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct LoanTick {
    /// The tick (`int24`).
    pub tick: i32,
    /// The `tickBitmap` bit.
    pub populated: bool,
    /// `tickVersion` (a `uint232` in storage; a reader refuses one past 2^64).
    pub version: u64,
    /// The `TickData` at that version.
    pub data: TickData,
}

/// `UniPoolTypes.TickData` (UniPoolTypes.sol:224).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct TickData {
    /// `loans`.
    pub loans: u64,
    /// `scaledDebt` (uint192).
    pub scaled_debt: U256,
    /// `amount` (uint128).
    pub amount: U256,
    /// `collateral` (uint128).
    pub collateral: U256,
    /// `lentCollateral` (uint128).
    pub lent_collateral: U256,
    /// `collateralShares` (uint128).
    pub collateral_shares: U256,
}

/// One `Storage.flipCell` entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct CellAt {
    /// The tick (`int24`).
    pub tick: i32,
    /// The cell.
    pub cell: FlipCell,
}

/// `UniPoolTypes.FlipCell` (UniPoolTypes.sol:303).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct FlipCell {
    /// `totalShares` (uint128).
    pub total_shares: U256,
    /// `generation`.
    pub generation: u64,
    /// `idle0` (uint128).
    pub idle0: U256,
    /// `idle1` (uint128).
    pub idle1: U256,
}

/// The pair's transient storage one call of a transaction leaves to the next: the spot cache
/// (`UniPoolPairPriceEma`, `SPOT_CACHE_*_TSLOT`), the preamble's parked verdict
/// (`UniPoolPairUtils.PARKED_TSLOT`), the debt-booked marks (`UniPoolPairUtils.DEBT_BOOKED_TSLOT`)
/// and the flash loan outstanding (`UniPoolPairUtils.FLASH_OUT_TOKEN_TSLOT`,
/// `FLASH_OUT_AMOUNT_TSLOT`). The chain clears it when the transaction ends; so does
/// [`State::end_transaction`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct TxScratch {
    /// The spot cache; `None` while its key slot holds zero (the transaction's start).
    pub spot_cache: Option<SpotCache>,
    /// The parked verdict, per side (bit 0 token0, bit 1 token1).
    pub parked: [bool; 2],
    /// The debt-booked marks, per side.
    pub debt_booked: [bool; 2],
    /// The pair's own flash loan in progress; zero outside a flash.
    pub flash: FlashOut,
}

/// The pair's own flash loan in progress (`UniPoolPairFlash.flashLoan`,
/// UniPoolPairFlash.sol:106-117): the token and the principal its callback holds, as
/// `UniPoolPairUtils._setFlashOutstanding` (UniPoolPairUtils.sol:51) stores them. A swap run inside
/// that callback (the callback holds no reentrancy lock, UniPoolPairFlash.sol:25-27) reads it in
/// every wall delivery budget: `UniPoolPairClaim._backingBalance` (UniPoolPairClaim.sol:32-34) adds
/// the amount to `balanceOf` when the token matches (`UniPoolPairUtils._flashOutstanding`,
/// UniPoolPairUtils.sol:60). The flash's end stores zero in both slots (UniPoolPairFlash.sol:117),
/// the state outside a flash.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct FlashOut {
    /// `FLASH_OUT_TOKEN_TSLOT`: the token out on the flash (a clean address: the slot's only
    /// writer stores one).
    pub token: Address,
    /// `FLASH_OUT_AMOUNT_TSLOT`: its outstanding principal, a full word.
    pub amount: U256,
}

/// The transaction's one-entry solve cache (UniPoolPairPriceEma.sol:63-70): the key of the state it
/// holds and that state's solve.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash, Serialize, Deserialize)]
pub struct SpotCache {
    /// The solve's key (`SPOT_CACHE_KEY_TSLOT`), as its preimage.
    pub key: SpotKey,
    /// The cached classification (`SPOT_CACHE_STATUS_TSLOT`).
    pub status: Priceability,
    /// The cached invariant (`SPOT_CACHE_D_TSLOT`).
    pub d: U256,
    /// The cached value-unit `get_p` (`SPOT_CACHE_GETP_TSLOT`).
    pub live_spot_wad: U256,
}

/// A spot-cache key: `keccak256(abi.encode(value0, value1, ann, gamma))` on chain
/// (UniPoolPairPriceEma.sol:1127), carried as its preimage. Two keys are equal exactly when their
/// preimages are, so the cache hits exactly when the chain's does (a keccak256 collision aside).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash, Serialize, Deserialize)]
pub struct SpotKey {
    /// The value-unit balance of coin0.
    pub value0: U256,
    /// The value-unit balance of coin1 at the price scale.
    pub value1: U256,
    /// The ramp-live `ann`.
    pub ann: U256,
    /// The ramp-live `gamma`.
    pub gamma: U256,
}
