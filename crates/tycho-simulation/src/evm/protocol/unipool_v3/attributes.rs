//! The state attributes of the `ethereum-unipool-v3` Substreams package, decoded into [`State`].
//!
//! Each attribute holds one storage field's bytes as stored: big-endian, the field's own width,
//! two's complement for a signed field, one byte `0`/`1` for a bool, 20 bytes for an address
//! (`protocols/substreams/ethereum-unipool-v3/src/state.rs` lists the entities). An unsigned value
//! is read at most its width wide; a signed one exactly its width, to keep its sign. Names:
//!
//! - pair scalars: their snake-case Solidity name (`price_scale`), `tick_grid/{ln_base,min_tick,
//!   max_tick,range_size}`;
//! - token side `i`: `token{i}/{field}`;
//! - exec tick: `exec{i}/{tick}/populated`, `exec{i}/{tick}/{lent,dead}/{version,tag,<bucket
//!   field>}`;
//! - loan tick: `loans{i}/{tick}/{populated,version,<tick data field>}`;
//! - cell: `cells/{tick}/{total_shares,generation,idle0,idle1}`;
//! - `implementation` (20 bytes) and `paused` are read by the state itself, not here.
//!
//! A tick is in its grid exactly while its `populated` attribute (a cell: `total_shares`) exists:
//! the package creates and deletes all of an entity's attributes together.

use tycho_common::simulation::errors::TransitionError;

use super::pair::{
    Address, CellAt, ExecBucket, ExecTick, FlipCell, LoanTick, Pair, State, SubBucket, TickData,
    Token, U256,
};
use crate::protocol::errors::InvalidSnapshotError;

/// A malformed attribute value.
#[derive(Debug, PartialEq, Eq)]
pub struct AttributeError(pub String);

impl From<AttributeError> for TransitionError {
    fn from(error: AttributeError) -> Self {
        TransitionError::DecodeError(error.0)
    }
}

impl From<AttributeError> for InvalidSnapshotError {
    fn from(error: AttributeError) -> Self {
        InvalidSnapshotError::ValueError(error.0)
    }
}

fn error(name: &str, what: &str, value: &[u8]) -> AttributeError {
    AttributeError(format!("{name}: {what}, got {} bytes", value.len()))
}

/// An unsigned value at most `width` bytes wide.
fn word(name: &str, value: &[u8], width: usize) -> Result<U256, AttributeError> {
    if value.len() > width {
        return Err(error(name, &format!("expected at most {width} bytes"), value));
    }
    U256::try_from_be_slice(value).ok_or_else(|| error(name, "not a uint256", value))
}

/// An unsigned value at most `width` (8 or fewer) bytes wide, as a Rust integer.
fn uint<T: TryFrom<u64>>(name: &str, value: &[u8], width: usize) -> Result<T, AttributeError> {
    let wide = word(name, value, width.min(8))?;
    let narrow: u64 = wide
        .try_into()
        .map_err(|_too_wide| error(name, "wider than 64 bits", value))?;
    T::try_from(narrow)
        .map_err(|_too_wide| error(name, &format!("wider than {width} bytes"), value))
}

/// A signed value exactly `width` bytes wide (two's complement), sign-extended.
fn int(name: &str, value: &[u8], width: usize) -> Result<i64, AttributeError> {
    if value.len() != width || width == 0 || width > 8 {
        return Err(error(name, &format!("expected exactly {width} bytes"), value));
    }
    let fill = if value[0] & 0x80 != 0 { 0xff } else { 0 };
    let mut bytes = [fill; 8];
    bytes[8 - width..].copy_from_slice(value);
    Ok(i64::from_be_bytes(bytes))
}

fn int_as<T: TryFrom<i64>>(name: &str, value: &[u8], width: usize) -> Result<T, AttributeError> {
    T::try_from(int(name, value, width)?).map_err(|_too_wide| error(name, "out of range", value))
}

/// A signed value exactly `width` bytes wide, as its two's-complement 256-bit word.
fn signed_word(name: &str, value: &[u8], width: usize) -> Result<U256, AttributeError> {
    if value.len() != width || width == 0 || width > 32 {
        return Err(error(name, &format!("expected exactly {width} bytes"), value));
    }
    let fill = if value[0] & 0x80 != 0 { 0xff } else { 0 };
    let mut bytes = [fill; 32];
    bytes[32 - width..].copy_from_slice(value);
    Ok(U256::from_be_bytes(bytes))
}

fn address(name: &str, value: &[u8]) -> Result<Address, AttributeError> {
    value
        .try_into()
        .map_err(|_not_20| error(name, "expected 20 bytes", value))
}

fn boolean(name: &str, value: &[u8]) -> Result<bool, AttributeError> {
    match value {
        [0] => Ok(false),
        [1] => Ok(true),
        _ => Err(error(name, "expected one byte 0 or 1", value)),
    }
}

/// The pair scalars' attribute names: every snapshot carries all of them.
pub const PAIR_ATTRIBUTES: [&str; 61] = [
    "factory",
    "capacity_model",
    "max_borrow_per_tick_bps",
    "max_borrow_per_tick_range_bps",
    "liquidation_penalty_bps",
    "tick_buffer",
    "fee_collector",
    "burn_fee_pips",
    "maker_fee_lent_pips",
    "maker_fee_non_lent_pips",
    "protocol_fee_thresholds",
    "precision0",
    "precision1",
    "borrow_limit_bps",
    "lend_borrow_bps",
    "swap_fee_gamma",
    "swap_price_tolerance_bps",
    "max_fill_ticks",
    "invariant_d_ann",
    "invariant_d_gamma",
    "lp_swap_fee_pips",
    "lp_swap_out_fee_pips",
    "protocol_swap_fee_pips",
    "utilization_fee_max_pips",
    "utilization_kink_bps",
    "min_fill_ticks",
    "future_ann",
    "future_gamma",
    "future_a_gamma_time",
    "price_decay",
    "price_timestamp",
    "last_step_timestamp",
    "ma_time",
    "allowed_extra_profit",
    "adjustment_step",
    "initial_ann",
    "initial_gamma",
    "initial_a_gamma_time",
    "lent_order_factor_bps",
    "price_scale",
    "invariant_d",
    "price_oracle",
    "last_prices",
    "xcp_profit",
    "virtual_price",
    "price_buy",
    "price_sell",
    "min_token_amount0",
    "min_token_amount1",
    "next_order_id",
    "last_update_timestamp",
    "paused_mask",
    "tick_grid/ln_base",
    "tick_grid/min_tick",
    "tick_grid/max_tick",
    "tick_grid/range_size",
    "next_loan_id",
    "locked_liquidity",
    "lp_supply",
    "surplus_advance0",
    "surplus_advance1",
];

/// The token scalars' attribute names, under `token0/` and `token1/`.
pub const TOKEN_ATTRIBUTES: [&str; 30] = [
    "token_address",
    "protocol_loan_fee_pips",
    "protocol_interest_fee_pips",
    "optimal_point_bps",
    "lend_factor_bps",
    "interest_rate_base_bps",
    "interest_rate_optimal_bps",
    "interest_rate_add_bps",
    "lowest_tick",
    "pricing_reserve",
    "surplus_advanced",
    "protocol_fees_accumulated",
    "unrealized_interest_cut",
    "interest_multiplier",
    "interest_cut_fraction",
    "scaled_borrow",
    "total_borrowed",
    "fronted_yield",
    "supply_index",
    "reserve_dust_fraction",
    "total_supply_shares",
    "reserve_shares",
    "reserve_dust",
    "supply_balance",
    "supply_position_shares",
    "lent_collat_total",
    "collateral_balance",
    "lent_order_total",
    "order_balance",
    "fill_claims_owed",
];

/// An exec tick's attribute names under `exec{i}/{tick}/`.
pub fn exec_attributes() -> Vec<String> {
    let mut out = vec!["populated".to_string()];
    for leg in ["lent", "dead"] {
        for field in ["version", "tag"]
            .iter()
            .chain(BUCKET_ATTRIBUTES.iter())
        {
            out.push(format!("{leg}/{field}"));
        }
    }
    out
}

const BUCKET_ATTRIBUTES: [&str; 11] = [
    "order_norm_shares",
    "remaining_factor",
    "count",
    "scale",
    "output_owed",
    "filled_yield_value",
    "order_fixed_norm",
    "resting_shares",
    "order_yield_principal_norm",
    "pot_norm",
    "yield_fill_acc",
];

/// A loan tick's attribute names under `loans{i}/{tick}/`.
pub const LOAN_ATTRIBUTES: [&str; 8] = [
    "populated",
    "version",
    "loans",
    "scaled_debt",
    "amount",
    "collateral",
    "lent_collateral",
    "collateral_shares",
];

/// A cell's attribute names under `cells/{tick}/`.
pub const CELL_ATTRIBUTES: [&str; 4] = ["total_shares", "generation", "idle0", "idle1"];

/// Where an attribute belongs.
#[derive(Debug, PartialEq, Eq)]
pub enum Target<'a> {
    Pair(&'a str),
    Token(usize, &'a str),
    Exec(usize, i32, &'a str),
    Loan(usize, i32, &'a str),
    Cell(i32, &'a str),
    /// Not a state field: `implementation`, `paused`, or a name this version does not know.
    Other,
}

fn side(digit: &str) -> Option<usize> {
    match digit {
        "0" => Some(0),
        "1" => Some(1),
        _ => None,
    }
}

/// Parses an attribute name. A name of a known family with a malformed tick or side is an error;
/// an unknown name is [`Target::Other`], which a transition ignores.
pub fn target(name: &str) -> Result<Target<'_>, AttributeError> {
    let tick = |t: &str| {
        t.parse::<i32>()
            .map_err(|err| AttributeError(format!("{name}: tick is not an int24: {err}")))
            .and_then(|t| {
                if (-(1 << 23)..(1 << 23)).contains(&t) {
                    Ok(t)
                } else {
                    Err(AttributeError(format!("{name}: tick is not an int24")))
                }
            })
    };
    if let Some(rest) = name.strip_prefix("token") {
        if let Some((s, field)) = rest.split_once('/') {
            if let Some(s) = side(s) {
                return Ok(Target::Token(s, field));
            }
        }
        return Ok(Target::Other);
    }
    for (prefix, is_exec) in [("exec", true), ("loans", false)] {
        if let Some(rest) = name.strip_prefix(prefix) {
            let Some((s, rest)) = rest.split_once('/') else { return Ok(Target::Other) };
            let Some(s) = side(s) else { return Ok(Target::Other) };
            let Some((t, field)) = rest.split_once('/') else {
                return Err(AttributeError(format!("{name}: no field after the tick")));
            };
            let t = tick(t)?;
            return Ok(if is_exec { Target::Exec(s, t, field) } else { Target::Loan(s, t, field) });
        }
    }
    if let Some(rest) = name.strip_prefix("cells/") {
        let Some((t, field)) = rest.split_once('/') else {
            return Err(AttributeError(format!("{name}: no field after the tick")));
        };
        return Ok(Target::Cell(tick(t)?, field));
    }
    if PAIR_ATTRIBUTES.contains(&name) {
        return Ok(Target::Pair(name));
    }
    Ok(Target::Other)
}

/// An entry of one of the state's grids, which keep their entries ascending by tick.
trait AtTick: Default {
    fn tick(&self) -> i32;
    fn zero_at(tick: i32) -> Self;
}

impl AtTick for ExecTick {
    fn tick(&self) -> i32 {
        self.tick
    }

    fn zero_at(tick: i32) -> Self {
        Self { tick, ..Default::default() }
    }
}

impl AtTick for LoanTick {
    fn tick(&self) -> i32 {
        self.tick
    }

    fn zero_at(tick: i32) -> Self {
        Self { tick, ..Default::default() }
    }
}

impl AtTick for CellAt {
    fn tick(&self) -> i32 {
        self.tick
    }

    fn zero_at(tick: i32) -> Self {
        Self { tick, ..Default::default() }
    }
}

fn position<T: AtTick>(grid: &[T], tick: i32) -> Result<usize, usize> {
    grid.binary_search_by_key(&tick, AtTick::tick)
}

fn get<T: AtTick>(grid: &mut [T], tick: i32) -> Option<&mut T> {
    position(grid, tick)
        .ok()
        .and_then(|i| grid.get_mut(i))
}

/// The grid's entry at `tick`, inserted all zero when absent.
fn entry<T: AtTick>(grid: &mut Vec<T>, tick: i32) -> &mut T {
    let i = position(grid, tick).unwrap_or_else(|i| {
        grid.insert(i, T::zero_at(tick));
        i
    });
    &mut grid[i]
}

fn remove<T: AtTick>(grid: &mut Vec<T>, tick: i32) {
    if let Ok(i) = position(grid, tick) {
        grid.remove(i);
    }
}

/// Sets the field an attribute names. Returns `false` for an attribute that is not a state field.
pub fn apply(state: &mut State, name: &str, value: &[u8]) -> Result<bool, AttributeError> {
    match target(name)? {
        Target::Pair(field) => set_pair(&mut state.pair, field, name, value),
        Target::Token(s, field) => set_token(&mut state.token[s], field, name, value),
        Target::Exec(s, t, field) => {
            set_exec(entry(&mut state.exec[s].ticks, t), field, name, value)
        }
        Target::Loan(s, t, field) => {
            set_loan(entry(&mut state.loans[s].ticks, t), field, name, value)
        }
        Target::Cell(t, field) => {
            set_cell(&mut entry(&mut state.cells, t).cell, field, name, value)
        }
        Target::Other => Ok(false),
    }
}

/// Removes what a deleted attribute held: a tick or a cell leaves its grid with its `populated`
/// (`total_shares`) attribute; any other deleted field reads zero, as absent storage does.
pub fn delete(state: &mut State, name: &str) -> Result<(), AttributeError> {
    match target(name)? {
        Target::Exec(s, t, "populated") => {
            remove(&mut state.exec[s].ticks, t);
        }
        Target::Loan(s, t, "populated") => {
            remove(&mut state.loans[s].ticks, t);
        }
        Target::Cell(t, "total_shares") => {
            remove(&mut state.cells, t);
        }
        Target::Exec(s, t, field) => {
            if let Some(tick) = get(&mut state.exec[s].ticks, t) {
                set_exec(tick, field, name, &[])?;
            }
        }
        Target::Loan(s, t, field) => {
            if let Some(tick) = get(&mut state.loans[s].ticks, t) {
                set_loan(tick, field, name, &[])?;
            }
        }
        Target::Cell(t, field) => {
            if let Some(at) = get(&mut state.cells, t) {
                set_cell(&mut at.cell, field, name, &[])?;
            }
        }
        Target::Pair(field) => {
            set_pair(&mut state.pair, field, name, &zero(name))?;
        }
        Target::Token(s, field) => {
            set_token(&mut state.token[s], field, name, &zero(name))?;
        }
        Target::Other => {}
    }
    Ok(())
}

/// The zero of a field whose width the decoder checks exactly (signed fields, addresses, bools).
fn zero(name: &str) -> Vec<u8> {
    let width = match name.rsplit('/').next().unwrap_or(name) {
        "tick_buffer" => 2,
        "lowest_tick" | "min_tick" | "max_tick" => 3,
        "fronted_yield" => 16,
        "factory" | "capacity_model" | "fee_collector" | "token_address" => 20,
        "surplus_advanced" => 1,
        _ => 0,
    };
    vec![0; width]
}

fn set_pair(p: &mut Pair, field: &str, name: &str, v: &[u8]) -> Result<bool, AttributeError> {
    match field {
        "factory" => p.factory = address(name, v)?,
        "capacity_model" => p.capacity_model = address(name, v)?,
        "max_borrow_per_tick_bps" => p.max_borrow_per_tick_bps = uint(name, v, 4)?,
        "max_borrow_per_tick_range_bps" => p.max_borrow_per_tick_range_bps = uint(name, v, 4)?,
        "liquidation_penalty_bps" => p.liquidation_penalty_bps = uint(name, v, 2)?,
        "tick_buffer" => p.tick_buffer = int_as(name, v, 2)?,
        "fee_collector" => p.fee_collector = address(name, v)?,
        "burn_fee_pips" => p.burn_fee_pips = uint(name, v, 3)?,
        "maker_fee_lent_pips" => p.maker_fee_lent_pips = uint(name, v, 3)?,
        "maker_fee_non_lent_pips" => p.maker_fee_non_lent_pips = uint(name, v, 3)?,
        "protocol_fee_thresholds" => p.protocol_fee_thresholds = uint(name, v, 3)?,
        "precision0" => p.precision0 = uint(name, v, 8)?,
        "precision1" => p.precision1 = uint(name, v, 8)?,
        "borrow_limit_bps" => p.borrow_limit_bps = uint(name, v, 2)?,
        "lend_borrow_bps" => p.lend_borrow_bps = uint(name, v, 2)?,
        "swap_fee_gamma" => p.swap_fee_gamma = uint(name, v, 8)?,
        "swap_price_tolerance_bps" => p.swap_price_tolerance_bps = uint(name, v, 2)?,
        "max_fill_ticks" => p.max_fill_ticks = uint(name, v, 2)?,
        "invariant_d_ann" => p.invariant_d_ann = uint(name, v, 8)?,
        "invariant_d_gamma" => p.invariant_d_gamma = uint(name, v, 8)?,
        "lp_swap_fee_pips" => p.lp_swap_fee_pips = uint(name, v, 3)?,
        "lp_swap_out_fee_pips" => p.lp_swap_out_fee_pips = uint(name, v, 3)?,
        "protocol_swap_fee_pips" => p.protocol_swap_fee_pips = uint(name, v, 3)?,
        "utilization_fee_max_pips" => p.utilization_fee_max_pips = uint(name, v, 3)?,
        "utilization_kink_bps" => p.utilization_kink_bps = uint(name, v, 2)?,
        "min_fill_ticks" => p.min_fill_ticks = uint(name, v, 2)?,
        "future_ann" => p.future_ann = uint(name, v, 8)?,
        "future_gamma" => p.future_gamma = uint(name, v, 8)?,
        "future_a_gamma_time" => p.future_a_gamma_time = uint(name, v, 8)?,
        "price_decay" => p.price_decay = uint(name, v, 8)?,
        "price_timestamp" => p.price_timestamp = uint(name, v, 5)?,
        "last_step_timestamp" => p.last_step_timestamp = uint(name, v, 5)?,
        "ma_time" => p.ma_time = uint(name, v, 6)?,
        "allowed_extra_profit" => p.allowed_extra_profit = uint(name, v, 8)?,
        "adjustment_step" => p.adjustment_step = uint(name, v, 8)?,
        "initial_ann" => p.initial_ann = uint(name, v, 8)?,
        "initial_gamma" => p.initial_gamma = uint(name, v, 8)?,
        "initial_a_gamma_time" => p.initial_a_gamma_time = uint(name, v, 8)?,
        "lent_order_factor_bps" => p.lent_order_factor_bps = uint(name, v, 4)?,
        "price_scale" => p.price_scale = word(name, v, 32)?,
        "invariant_d" => p.invariant_d = word(name, v, 32)?,
        "price_oracle" => p.price_oracle = word(name, v, 32)?,
        "last_prices" => p.last_prices = word(name, v, 32)?,
        "xcp_profit" => p.xcp_profit = word(name, v, 32)?,
        "virtual_price" => p.virtual_price = word(name, v, 32)?,
        "price_buy" => p.price_buy = word(name, v, 32)?,
        "price_sell" => p.price_sell = word(name, v, 32)?,
        "min_token_amount0" => p.min_token_amount0 = word(name, v, 16)?,
        "min_token_amount1" => p.min_token_amount1 = word(name, v, 16)?,
        "next_order_id" => p.next_order_id = word(name, v, 32)?,
        "last_update_timestamp" => p.last_update_timestamp = uint(name, v, 8)?,
        "paused_mask" => p.paused_mask = uint(name, v, 8)?,
        "tick_grid/ln_base" => p.tick_grid.ln_base = uint(name, v, 8)?,
        "tick_grid/min_tick" => p.tick_grid.min_tick = int_as(name, v, 3)?,
        "tick_grid/max_tick" => p.tick_grid.max_tick = int_as(name, v, 3)?,
        "tick_grid/range_size" => p.tick_grid.range_size = uint(name, v, 2)?,
        "next_loan_id" => p.next_loan_id = word(name, v, 32)?,
        "locked_liquidity" => p.locked_liquidity = word(name, v, 12)?,
        "lp_supply" => p.lp_supply = word(name, v, 32)?,
        "surplus_advance0" => p.surplus_advance0 = word(name, v, 16)?,
        "surplus_advance1" => p.surplus_advance1 = word(name, v, 16)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn set_token(t: &mut Token, field: &str, name: &str, v: &[u8]) -> Result<bool, AttributeError> {
    match field {
        "token_address" => t.token_address = address(name, v)?,
        "protocol_loan_fee_pips" => t.protocol_loan_fee_pips = uint(name, v, 3)?,
        "protocol_interest_fee_pips" => t.protocol_interest_fee_pips = uint(name, v, 3)?,
        "optimal_point_bps" => t.optimal_point_bps = uint(name, v, 2)?,
        "lend_factor_bps" => t.lend_factor_bps = uint(name, v, 4)?,
        "interest_rate_base_bps" => t.interest_rate_base_bps = uint(name, v, 4)?,
        "interest_rate_optimal_bps" => t.interest_rate_optimal_bps = uint(name, v, 4)?,
        "interest_rate_add_bps" => t.interest_rate_add_bps = uint(name, v, 4)?,
        "lowest_tick" => t.lowest_tick = int_as(name, v, 3)?,
        "pricing_reserve" => t.pricing_reserve = word(name, v, 16)?,
        "surplus_advanced" => t.surplus_advanced = boolean(name, v)?,
        "protocol_fees_accumulated" => t.protocol_fees_accumulated = word(name, v, 16)?,
        "unrealized_interest_cut" => t.unrealized_interest_cut = word(name, v, 16)?,
        "interest_multiplier" => t.interest_multiplier = word(name, v, 23)?,
        "interest_cut_fraction" => t.interest_cut_fraction = word(name, v, 9)?,
        "scaled_borrow" => t.scaled_borrow = word(name, v, 32)?,
        "total_borrowed" => t.total_borrowed = word(name, v, 16)?,
        "fronted_yield" => t.fronted_yield = signed_word(name, v, 16)?,
        "supply_index" => t.supply_index = word(name, v, 32)?,
        "reserve_dust_fraction" => t.reserve_dust_fraction = word(name, v, 12)?,
        "total_supply_shares" => t.total_supply_shares = word(name, v, 20)?,
        "reserve_shares" => t.reserve_shares = word(name, v, 16)?,
        "reserve_dust" => t.reserve_dust = word(name, v, 16)?,
        "supply_balance" => t.supply_balance = word(name, v, 16)?,
        "supply_position_shares" => t.supply_position_shares = word(name, v, 16)?,
        "lent_collat_total" => t.lent_collat_total = word(name, v, 16)?,
        "collateral_balance" => t.collateral_balance = word(name, v, 16)?,
        "lent_order_total" => t.lent_order_total = word(name, v, 16)?,
        "order_balance" => t.order_balance = word(name, v, 16)?,
        "fill_claims_owed" => t.fill_claims_owed = word(name, v, 32)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn set_bucket(
    b: &mut ExecBucket,
    field: &str,
    name: &str,
    v: &[u8],
) -> Result<bool, AttributeError> {
    match field {
        "order_norm_shares" => b.order_norm_shares = word(name, v, 32)?,
        "remaining_factor" => b.remaining_factor = word(name, v, 16)?,
        "count" => b.count = uint(name, v, 8)?,
        "scale" => b.scale = uint(name, v, 8)?,
        "output_owed" => b.output_owed = word(name, v, 32)?,
        "filled_yield_value" => b.filled_yield_value = word(name, v, 32)?,
        "order_fixed_norm" => b.order_fixed_norm = word(name, v, 32)?,
        "resting_shares" => b.resting_shares = word(name, v, 32)?,
        "order_yield_principal_norm" => b.order_yield_principal_norm = word(name, v, 32)?,
        "pot_norm" => b.pot_norm = word(name, v, 32)?,
        "yield_fill_acc" => b.yield_fill_acc = word(name, v, 32)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn set_sub_bucket(
    b: &mut SubBucket,
    field: &str,
    name: &str,
    v: &[u8],
) -> Result<bool, AttributeError> {
    match field {
        "version" => {
            // a 60-bit leg
            let version: u64 = uint(name, v, 8)?;
            if version >> 60 != 0 {
                return Err(error(name, "wider than the 60-bit leg", v));
            }
            b.version = version;
        }
        "tag" => {
            let tag: u8 = uint(name, v, 1)?;
            if tag > 0xf {
                return Err(error(name, "wider than the 4-bit tag", v));
            }
            b.tag = tag;
        }
        _ => return set_bucket(&mut b.bucket, field, name, v),
    }
    Ok(true)
}

fn set_exec(t: &mut ExecTick, field: &str, name: &str, v: &[u8]) -> Result<bool, AttributeError> {
    if field == "populated" {
        t.populated = if v.is_empty() { false } else { boolean(name, v)? };
        return Ok(true);
    }
    match field.split_once('/') {
        Some(("lent", rest)) => set_sub_bucket(&mut t.lent, rest, name, v),
        Some(("dead", rest)) => set_sub_bucket(&mut t.dead, rest, name, v),
        _ => Ok(false),
    }
}

fn set_tick_data(
    d: &mut TickData,
    field: &str,
    name: &str,
    v: &[u8],
) -> Result<bool, AttributeError> {
    match field {
        "loans" => d.loans = uint(name, v, 8)?,
        "scaled_debt" => d.scaled_debt = word(name, v, 24)?,
        "amount" => d.amount = word(name, v, 16)?,
        "collateral" => d.collateral = word(name, v, 16)?,
        "lent_collateral" => d.lent_collateral = word(name, v, 16)?,
        "collateral_shares" => d.collateral_shares = word(name, v, 16)?,
        _ => return Ok(false),
    }
    Ok(true)
}

fn set_loan(t: &mut LoanTick, field: &str, name: &str, v: &[u8]) -> Result<bool, AttributeError> {
    match field {
        "populated" => t.populated = if v.is_empty() { false } else { boolean(name, v)? },
        "version" => {
            // the uint232's 29 bytes; a version past 2^64 does not fit the state's u64
            let version = word(name, v, 29)?;
            t.version = version
                .try_into()
                .map_err(|_too_wide| error(name, "a version past 2^64", v))?;
        }
        _ => return set_tick_data(&mut t.data, field, name, v),
    }
    Ok(true)
}

fn set_cell(c: &mut FlipCell, field: &str, name: &str, v: &[u8]) -> Result<bool, AttributeError> {
    match field {
        "total_shares" => c.total_shares = word(name, v, 16)?,
        "generation" => c.generation = uint(name, v, 8)?,
        "idle0" => c.idle0 = word(name, v, 16)?,
        "idle1" => c.idle1 = word(name, v, 16)?,
        _ => return Ok(false),
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    #[rstest]
    #[case::pair("price_scale", Target::Pair("price_scale"))]
    #[case::token("token1/lowest_tick", Target::Token(1, "lowest_tick"))]
    #[case::exec("exec0/-49/lent/pot_norm", Target::Exec(0, -49, "lent/pot_norm"))]
    #[case::loan("loans1/7/version", Target::Loan(1, 7, "version"))]
    #[case::cell("cells/-49/idle0", Target::Cell(-49, "idle0"))]
    #[case::implementation("implementation", Target::Other)]
    #[case::unknown("some_later_attribute", Target::Other)]
    fn test_target(#[case] name: &str, #[case] expected: Target<'static>) {
        assert_eq!(target(name).unwrap(), expected);
    }

    #[rstest]
    #[case::not_a_tick("exec0/x/populated")]
    #[case::past_int24("cells/8388608/idle0")]
    #[case::no_field("loans0/7")]
    fn test_target_refuses(#[case] name: &str) {
        assert!(target(name).is_err());
    }

    #[test]
    fn test_signed_fields_keep_their_sign() {
        let mut state = State::default();
        apply(&mut state, "token1/lowest_tick", &[0xff, 0xff, 0xcf]).unwrap();
        apply(&mut state, "tick_buffer", &[0xff, 0xfe]).unwrap();
        let mut negative_one = [0xff; 16];
        negative_one[15] = 0xff;
        apply(&mut state, "token0/fronted_yield", &negative_one).unwrap();
        assert_eq!(state.token[1].lowest_tick, -49);
        assert_eq!(state.pair.tick_buffer, -2);
        assert_eq!(state.token[0].fronted_yield, U256::MAX);
    }

    #[rstest]
    #[case::too_wide("burn_fee_pips", vec![1, 0, 0, 0])]
    #[case::signed_short("tick_buffer", vec![1])]
    #[case::address_short("factory", vec![1; 19])]
    #[case::bool_two("token0/surplus_advanced", vec![2])]
    #[case::leg_past_60_bits("exec0/1/lent/version", vec![0x10, 0, 0, 0, 0, 0, 0, 0])]
    #[case::tag_past_4_bits("exec0/1/dead/tag", vec![0x10])]
    #[case::loan_version_past_64_bits("loans0/1/version", vec![1, 0, 0, 0, 0, 0, 0, 0, 0])]
    fn test_apply_refuses_malformed_values(#[case] name: &str, #[case] value: Vec<u8>) {
        assert!(apply(&mut State::default(), name, &value).is_err());
    }

    /// The simulator searches the grids by bisection, so attributes arriving in any order keep them
    /// ascending by tick.
    #[test]
    fn test_grids_stay_ascending() {
        let mut state = State::default();
        for tick in [7, -49, 0, 12, -50] {
            apply(&mut state, &format!("exec0/{tick}/populated"), &[1]).unwrap();
            apply(&mut state, &format!("loans1/{tick}/version"), &[3]).unwrap();
            apply(&mut state, &format!("cells/{tick}/idle1"), &[5]).unwrap();
        }
        delete(&mut state, "cells/0/total_shares").unwrap();
        let exec: Vec<i32> = state.exec[0]
            .ticks
            .iter()
            .map(|t| t.tick)
            .collect();
        let loans: Vec<i32> = state.loans[1]
            .ticks
            .iter()
            .map(|t| t.tick)
            .collect();
        let cells: Vec<i32> = state
            .cells
            .iter()
            .map(|c| c.tick)
            .collect();
        assert_eq!(exec, [-50, -49, 0, 7, 12]);
        assert_eq!(loans, exec);
        assert_eq!(cells, [-50, -49, 7, 12]);
    }

    #[test]
    fn test_deleting_populated_removes_the_tick() {
        let mut state = State::default();
        apply(&mut state, "exec1/-49/populated", &[1]).unwrap();
        apply(&mut state, "exec1/-49/dead/tag", &[13]).unwrap();
        delete(&mut state, "exec1/-49/dead/tag").unwrap();
        assert_eq!(state.exec[1].ticks[0].dead.tag, 0);
        delete(&mut state, "exec1/-49/populated").unwrap();
        assert!(state.exec[1].ticks.is_empty());
    }
}
