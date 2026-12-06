// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The pair's state: every storage field a swap reads or writes, both tokens' `balanceOf(pair)`
//! and the transient storage a swap leaves to the next one of its transaction.
//!
//! Fields are named as in Solidity and hold the storage value: a Rust integer up to 64 bits, a
//! [`U256`] past it, in two's complement when signed. A field a swap neither reads nor writes is
//! left out; so is the one slot a swap writes and none reads, a bucket below its leg's version.

use serde::{Deserialize, Serialize};

use super::{curve::Priceability, Result, Revert, U256};

/// A 20-byte account address.
pub type Address = [u8; 20];

/// A token side: a `TokenStorage storage` parameter of the source, `s.token0` or `s.token1`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Token0,
    Token1,
}

impl Side {
    /// The side of `isToken0`.
    pub fn of(is_token0: bool) -> Self {
        if is_token0 {
            Self::Token0
        } else {
            Self::Token1
        }
    }
}

/// Everything a swap reads or writes, for one pair.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct State {
    pub pair: Pair,
    /// `Storage.token0` and `Storage.token1`.
    pub token: [Token; 2],
    /// The limit orders of each side: `exec[0]` holds the makers selling token0, filled by a swap
    /// that takes token0 out.
    pub exec: [ExecGrid; 2],
    /// The loans of each side: `loans[0]` holds those that borrowed token0.
    pub loans: [LoanGrid; 2],
    /// `Storage.flipCell`, ascending by tick.
    pub cells: Vec<CellAt>,
    /// Empty in a state read from the chain.
    pub tx: TxScratch,
}

impl State {
    pub fn token(&self, side: Side) -> &Token {
        let [token0, token1] = &self.token;
        match side {
            Side::Token0 => token0,
            Side::Token1 => token1,
        }
    }

    pub fn token_mut(&mut self, side: Side) -> &mut Token {
        self.tokens_mut(side).0
    }

    /// The side's ledger and the other one's.
    pub fn tokens_mut(&mut self, side: Side) -> (&mut Token, &mut Token) {
        let [token0, token1] = &mut self.token;
        match side {
            Side::Token0 => (token0, token1),
            Side::Token1 => (token1, token0),
        }
    }

    pub fn exec(&self, side: Side) -> &ExecGrid {
        let [exec0, exec1] = &self.exec;
        match side {
            Side::Token0 => exec0,
            Side::Token1 => exec1,
        }
    }

    pub fn exec_mut(&mut self, side: Side) -> &mut ExecGrid {
        let [exec0, exec1] = &mut self.exec;
        match side {
            Side::Token0 => exec0,
            Side::Token1 => exec1,
        }
    }

    pub fn loans(&self, side: Side) -> &LoanGrid {
        let [loans0, loans1] = &self.loans;
        match side {
            Side::Token0 => loans0,
            Side::Token1 => loans1,
        }
    }

    pub fn loans_mut(&mut self, side: Side) -> &mut LoanGrid {
        let [loans0, loans1] = &mut self.loans;
        match side {
            Side::Token0 => loans0,
            Side::Token1 => loans1,
        }
    }

    /// `s.flipCell[tick]` for a writer, inserted zero when absent.
    pub fn cell_mut(&mut self, tick: i32) -> &mut FlipCell {
        let cells = &mut self.cells;
        let i = cells
            .binary_search_by_key(&tick, |c| c.tick)
            .unwrap_or_else(|i| {
                cells.insert(i, CellAt { tick, ..Default::default() });
                i
            });
        &mut cells[i].cell
    }
}

/// The pair's own scalars of `IUniPoolPairCore.Storage` (IUniPoolPairCore.sol:168).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Pair {
    pub maker_fee_lent_pips: u32,     // uint24
    pub maker_fee_non_lent_pips: u32, // uint24

    pub precision0: u64,
    pub precision1: u64,
    pub borrow_limit_bps: u16,
    pub lend_borrow_bps: u16,
    pub swap_fee_gamma: u64,
    pub swap_price_tolerance_bps: u16,
    pub max_fill_ticks: u16,

    pub invariant_d_ann: u64,
    /// `invariantDGamma`; bit 63 is `UniPoolPairRamp.CHECKPOINT_UNSOLVED`.
    pub invariant_d_gamma: u64,
    pub lp_swap_fee_pips: u32,         // uint24
    pub lp_swap_out_fee_pips: u32,     // uint24
    pub protocol_swap_fee_pips: u32,   // uint24
    pub utilization_fee_max_pips: u32, // uint24
    pub utilization_kink_bps: u16,

    pub future_ann: u64,
    pub future_gamma: u64,
    pub future_a_gamma_time: u64,
    pub price_decay: u64,

    pub price_timestamp: u64,     // uint40
    pub last_step_timestamp: u64, // uint40
    pub ma_time: u64,             // uint48
    pub allowed_extra_profit: u64,
    pub adjustment_step: u64,

    pub initial_ann: u64,
    pub initial_gamma: u64,
    pub initial_a_gamma_time: u64,

    pub price_scale: U256,
    pub invariant_d: U256,
    pub price_oracle: U256,
    pub last_prices: U256,
    pub xcp_profit: U256,
    pub virtual_price: U256,
    pub price_buy: U256,
    pub price_sell: U256,

    pub min_token_amount0: U256, // uint128
    pub min_token_amount1: U256, // uint128

    pub last_update_timestamp: u64,
    pub paused_mask: u64,
    pub tick_grid: TickGrid,

    pub lp_supply: U256,
    pub surplus_advance0: U256, // uint128
    pub surplus_advance1: U256, // uint128
}

/// The pair's packed `TickGrid` (UniPoolTypes.sol:19, `TickMath._buildGrid`), unpacked.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct TickGrid {
    pub ln_base: u64,
    pub min_tick: i32, // int24
    pub max_tick: i32, // int24
}

/// The scalars of one `TokenStorage` (UniPoolTypes.sol:106), and the pair's balance of the token.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct Token {
    pub token_address: Address,
    pub protocol_interest_fee_pips: u32, // uint24
    pub optimal_point_bps: u16,
    pub lend_factor_bps: u32,
    pub interest_rate_base_bps: u32,
    pub interest_rate_optimal_bps: u32,
    pub interest_rate_add_bps: u32,
    /// `lowestTick` (int24); `int24.max` while the side has no loan.
    pub lowest_tick: i32,

    pub pricing_reserve: U256, // uint128
    pub surplus_advanced: bool,
    pub protocol_fees_accumulated: U256, // uint128
    pub unrealized_interest_cut: U256,   // uint128
    pub interest_multiplier: U256,       // uint184
    pub interest_cut_fraction: U256,     // uint72
    pub scaled_borrow: U256,
    pub total_borrowed: U256, // uint128
    /// `frontedYield` (int128), its sign-extended two's-complement word.
    pub fronted_yield: U256,
    pub supply_index: U256,
    pub reserve_dust_fraction: U256, // uint96
    pub total_supply_shares: U256,   // uint160
    pub reserve_shares: U256,        // uint128
    pub reserve_dust: U256,          // uint128
    pub supply_balance: U256,        // uint128
    pub lent_collat_total: U256,     // uint128
    pub collateral_balance: U256,    // uint128
    pub lent_order_total: U256,      // uint128
    pub order_balance: U256,         // uint128
    pub fill_claims_owed: U256,

    /// `tokenAddress.balanceOf(pair)`.
    pub balance_of: U256,
}

/// The limit orders of one side, ascending by tick: every tick whose `execBitmap` bit is set or
/// whose storage is not zero.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ExecGrid {
    pub ticks: Vec<ExecTick>,
}

/// One tick of an [`ExecGrid`].
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ExecTick {
    pub tick: i32,
    /// The `execBitmap` bit.
    pub populated: bool,
    /// The orders whose makers lend them out meanwhile (`execTick`).
    pub lent: SubBucket,
    /// The others (`execTickDead`).
    pub dead: SubBucket,
}

/// The orders of one tick and kind, at their current version: the leg of `execVersions` and the
/// bucket stored under that version.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SubBucket {
    pub version: u64, // 60 bits
    pub tag: u8,      // 4 bits
    pub bucket: ExecBucket,
}

/// `UniPoolTypes.ExecBucket` (UniPoolTypes.sol:282), as stored.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct ExecBucket {
    pub order_norm_shares: U256,
    pub remaining_factor: U256, // uint128
    pub count: u64,
    pub scale: u64,
    pub output_owed: U256,
    /// The bucket's custody, held in its side's `order_balance`; bit 255 is
    /// `UniPoolPairSlot.PARKED`.
    pub filled_yield_value: U256,
    pub order_fixed_norm: U256,
    pub resting_shares: U256,
    pub order_yield_principal_norm: U256,
    pub pot_norm: U256,
    pub yield_fill_acc: U256,
}

/// `UniPoolPairExecVersions.MAX_VERSION` (UniPoolPairExecVersions.sol:16).
const MAX_VERSION: u64 = (1 << 60) - 1;

impl ExecGrid {
    /// The orders of `tick`, zero when the grid does not hold it.
    pub fn sub(&self, tick: i32, is_lent: bool) -> SubBucket {
        match self
            .ticks
            .binary_search_by_key(&tick, |t| t.tick)
        {
            Ok(i) if is_lent => self.ticks[i].lent,
            Ok(i) => self.ticks[i].dead,
            Err(_) => SubBucket::default(),
        }
    }

    /// The orders of `tick` for a writer, inserted zero when absent.
    pub fn sub_mut(&mut self, tick: i32, is_lent: bool) -> &mut SubBucket {
        let t = self.tick_mut(tick);
        if is_lent {
            &mut t.lent
        } else {
            &mut t.dead
        }
    }

    pub fn tick_mut(&mut self, tick: i32) -> &mut ExecTick {
        let ticks = &mut self.ticks;
        let i = ticks
            .binary_search_by_key(&tick, |t| t.tick)
            .unwrap_or_else(|i| {
                ticks.insert(i, ExecTick { tick, ..Default::default() });
                i
            });
        &mut ticks[i]
    }

    /// Sets or clears the tick's `execBitmap` bit.
    pub fn set_populated(&mut self, tick: i32, populated: bool) {
        self.tick_mut(tick).populated = populated;
    }

    /// Moves the orders of `tick` to their next version, whose bucket no one wrote yet.
    ///
    /// port of UniPoolPairExecVersions._bump (UniPoolPairExecVersions.sol:32).
    pub fn bump(&mut self, tick: i32, is_lent: bool) -> Result<()> {
        let sub = self.sub_mut(tick, is_lent);
        if sub.version >= MAX_VERSION {
            return Err(Revert::Overflow);
        }
        *sub = SubBucket { version: sub.version + 1, ..Default::default() };
        Ok(())
    }
}

/// The loans of one side, ascending by tick: every tick whose `tickBitmap` bit is set, or whose
/// version or data is not zero.
#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct LoanGrid {
    pub ticks: Vec<LoanTick>,
}

/// One tick of a [`LoanGrid`], at its current version.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct LoanTick {
    pub tick: i32,
    /// The `tickBitmap` bit.
    pub populated: bool,
    pub version: U256, // uint232
    pub data: TickData,
}

/// `UniPoolTypes.TickData` (UniPoolTypes.sol:224).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct TickData {
    pub loans: u64,
    pub scaled_debt: U256,       // uint192
    pub amount: U256,            // uint128
    pub collateral: U256,        // uint128
    pub lent_collateral: U256,   // uint128
    pub collateral_shares: U256, // uint128
}

impl LoanGrid {
    pub fn tick_mut(&mut self, tick: i32) -> &mut LoanTick {
        let ticks = &mut self.ticks;
        let i = ticks
            .binary_search_by_key(&tick, |t| t.tick)
            .unwrap_or_else(|i| {
                ticks.insert(i, LoanTick { tick, ..Default::default() });
                i
            });
        &mut ticks[i]
    }

    /// The lowest populated tick of `[from, to]`.
    pub fn lowest_populated(&self, from: i32, to: i32) -> Option<&LoanTick> {
        let start = self
            .ticks
            .partition_point(|t| t.tick < from);
        self.ticks[start..]
            .iter()
            .take_while(|t| t.tick <= to)
            .find(|t| t.populated)
    }
}

/// One `Storage.flipCell` entry.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct CellAt {
    pub tick: i32,
    pub cell: FlipCell,
}

/// `UniPoolTypes.FlipCell` (UniPoolTypes.sol:303).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct FlipCell {
    pub idle0: U256, // uint128
    pub idle1: U256, // uint128
}

/// The transient storage a swap leaves to the next one of its transaction. The marks only other
/// calls of the pair leave (a loan taken, a flash loan out) are not here: a route makes none.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct TxScratch {
    /// The last solve of the curve (UniPoolPairPriceEma.sol:63-70).
    pub spot_cache: Option<SpotCache>,
    /// The sides whose due loans the last swap left unliquidated
    /// (`UniPoolPairUtils.PARKED_TSLOT`).
    pub parked: [bool; 2],
}

/// One solve of the curve, and the state it solved.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct SpotCache {
    pub key: SpotKey,
    pub status: Priceability,
    pub d: U256,
    pub live_spot_wad: U256,
}

/// What a solve depends on. The pair keeps its keccak256, equal exactly when this is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct SpotKey {
    pub value0: U256,
    pub value1: U256,
    pub ann: U256,
    pub gamma: U256,
}
