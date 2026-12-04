//! The pair's storage layout: the compiler's `storageLayout` of `IUniPoolPairCore.Storage` for the
//! implementation `0xe9a6bec51b484f5eb55b0528616e4378fa3080d7`, live behind the beacon on Ethereum
//! from block
//! 26508261 and on Arbitrum from block 528023507, and still live at the heads read on 02/12/2026.
//!
//! Slots are relative to the ERC-7201 namespace [`STORAGE_MAIN`]. A field's `offset` is counted in
//! bytes from the least significant end of its slot, as the compiler counts it. Mapping values sit
//! at `keccak256(key . base)` with the key ABI-encoded to 32 bytes (an `int24` sign-extended).

use hex_literal::hex;
use tiny_keccak::{Hasher, Keccak};

/// A storage slot or word, big-endian.
pub type Word = [u8; 32];

/// `UniPoolPairUtils.STORAGE_MAIN`:
/// `keccak256(abi.encode(uint256(keccak256("UniPoolPair.storage.main")) - 1)) & ~0xff`.
pub const STORAGE_MAIN: Word =
    hex!("437b3950e7479785ca551c4cb45c62a70cbd1a37f13845eeab0b7f480290cd00");

/// `Storage.token0` and `Storage.token1`, each a `TokenStorage`.
pub const TOKEN_BASE: [u64; 2] = [22, 556];
/// `Storage.flipCell`: `mapping(int24 => FlipCell)`.
pub const FLIP_CELL: u64 = 1092;

/// `TokenStorage.tick`: `mapping(TickId => TickData)`.
pub const TOKEN_TICK: u64 = 13;
/// `TokenStorage.tickVersion`: `mapping(int24 => uint232)`.
pub const TOKEN_TICK_VERSION: u64 = 14;
/// `TokenStorage.tickBitmap`: an `UniPoolBitmap.Bitmap`, its `map` mapping first.
pub const TOKEN_TICK_BITMAP: u64 = 15;
/// `TokenStorage.execTick`: `mapping(TickId => ExecBucket)`, the lent sub-buckets.
pub const TOKEN_EXEC_TICK: u64 = 273;
/// `TokenStorage.execVersions`: `mapping(int24 => ExecVersionsSlot)`, keyed by `tick >> 1`.
pub const TOKEN_EXEC_VERSIONS: u64 = 274;
/// `TokenStorage.execBitmap`: an `UniPoolBitmap.Bitmap`, its `map` mapping first.
pub const TOKEN_EXEC_BITMAP: u64 = 275;
/// `TokenStorage.execTickDead`: `mapping(TickId => ExecBucket)`, the non-lent sub-buckets.
pub const TOKEN_EXEC_TICK_DEAD: u64 = 533;

/// Words of an `ExecBucket`, a `TickData` and a `FlipCell`.
pub const BUCKET_WORDS: u64 = 9;
pub const TICK_DATA_WORDS: u64 = 3;
pub const CELL_WORDS: u64 = 2;

/// `UniPoolPairConstants.PAUSE_SWAP`: the `pausedMask` bit that stops every swap entry point.
pub const PAUSE_SWAP: u64 = 1;

/// How a field's bytes read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Uint,
    /// Two's complement at the field's width.
    Int,
    Address,
    Bool,
    /// `TickGrid`: `lnBase` in bits 0-63, `minTick` 64-87, `maxTick` 88-111, `rangeSize` 112-127
    /// (`TickMath._lnBase` … `_rangeSize`); emitted as four attributes.
    TickGrid,
}

/// One value member of a struct.
#[derive(Clone, Copy, Debug)]
pub struct Field {
    /// The Solidity member name.
    pub sol: &'static str,
    /// The attribute name (inside its entity's prefix).
    pub attr: &'static str,
    /// Slot relative to the struct's first slot.
    pub slot: u64,
    /// Bytes from the least significant end of the slot.
    pub offset: u8,
    pub bytes: u8,
    pub kind: Kind,
}

const fn f(
    sol: &'static str,
    attr: &'static str,
    slot: u64,
    offset: u8,
    bytes: u8,
    kind: Kind,
) -> Field {
    Field { sol, attr, slot, offset, bytes, kind }
}

use Kind::{Address, Bool, Int, TickGrid, Uint};

/// The `IUniPoolPairCore.Storage` scalars a swap reads or writes: slots 0 to 20 (the `orderBatch`
/// and `loanBatch` mappings aside), then `lockedLiquidity`, `lpSupply` and the surplus advances.
/// Left out because no swap reads them: `supplyToken0`, `supplyToken1` and `lpToken`, which
/// shares slot 1096 with `lockedLiquidity`.
pub const PAIR_FIELDS: &[Field] = &[
    f("factory", "factory", 0, 0, 20, Address),
    f("capacityModel", "capacity_model", 1, 0, 20, Address),
    f("maxBorrowPerTickBps", "max_borrow_per_tick_bps", 1, 20, 4, Uint),
    f("maxBorrowPerTickRangeBps", "max_borrow_per_tick_range_bps", 1, 24, 4, Uint),
    f("liquidationPenaltyBps", "liquidation_penalty_bps", 1, 28, 2, Uint),
    f("tickBuffer", "tick_buffer", 1, 30, 2, Int),
    f("feeCollector", "fee_collector", 2, 0, 20, Address),
    f("burnFeePips", "burn_fee_pips", 2, 20, 3, Uint),
    f("makerFeeLentPips", "maker_fee_lent_pips", 2, 23, 3, Uint),
    f("makerFeeNonLentPips", "maker_fee_non_lent_pips", 2, 26, 3, Uint),
    f("protocolFeeThresholds", "protocol_fee_thresholds", 2, 29, 3, Uint),
    f("precision0", "precision0", 3, 0, 8, Uint),
    f("precision1", "precision1", 3, 8, 8, Uint),
    f("borrowLimitBps", "borrow_limit_bps", 3, 16, 2, Uint),
    f("lendBorrowBps", "lend_borrow_bps", 3, 18, 2, Uint),
    f("swapFeeGamma", "swap_fee_gamma", 3, 20, 8, Uint),
    f("swapPriceToleranceBps", "swap_price_tolerance_bps", 3, 28, 2, Uint),
    f("maxFillTicks", "max_fill_ticks", 3, 30, 2, Uint),
    f("invariantDAnn", "invariant_d_ann", 4, 0, 8, Uint),
    f("invariantDGamma", "invariant_d_gamma", 4, 8, 8, Uint),
    f("lpSwapFeePips", "lp_swap_fee_pips", 4, 16, 3, Uint),
    f("lpSwapOutFeePips", "lp_swap_out_fee_pips", 4, 19, 3, Uint),
    f("protocolSwapFeePips", "protocol_swap_fee_pips", 4, 22, 3, Uint),
    f("utilizationFeeMaxPips", "utilization_fee_max_pips", 4, 25, 3, Uint),
    f("utilizationKinkBps", "utilization_kink_bps", 4, 28, 2, Uint),
    f("minFillTicks", "min_fill_ticks", 4, 30, 2, Uint),
    f("futureAnn", "future_ann", 5, 0, 8, Uint),
    f("futureGamma", "future_gamma", 5, 8, 8, Uint),
    f("futureAGammaTime", "future_a_gamma_time", 5, 16, 8, Uint),
    f("priceDecay", "price_decay", 5, 24, 8, Uint),
    f("priceTimestamp", "price_timestamp", 6, 0, 5, Uint),
    f("lastStepTimestamp", "last_step_timestamp", 6, 5, 5, Uint),
    f("maTime", "ma_time", 6, 10, 6, Uint),
    f("allowedExtraProfit", "allowed_extra_profit", 6, 16, 8, Uint),
    f("adjustmentStep", "adjustment_step", 6, 24, 8, Uint),
    f("initialAnn", "initial_ann", 7, 0, 8, Uint),
    f("initialGamma", "initial_gamma", 7, 8, 8, Uint),
    f("initialAGammaTime", "initial_a_gamma_time", 7, 16, 8, Uint),
    f("lentOrderFactorBps", "lent_order_factor_bps", 7, 24, 4, Uint),
    f("priceScale", "price_scale", 8, 0, 32, Uint),
    f("invariantD", "invariant_d", 9, 0, 32, Uint),
    f("priceOracle", "price_oracle", 10, 0, 32, Uint),
    f("lastPrices", "last_prices", 11, 0, 32, Uint),
    f("xcpProfit", "xcp_profit", 12, 0, 32, Uint),
    f("virtualPrice", "virtual_price", 13, 0, 32, Uint),
    f("priceBuy", "price_buy", 14, 0, 32, Uint),
    f("priceSell", "price_sell", 15, 0, 32, Uint),
    f("minTokenAmount0", "min_token_amount0", 16, 0, 16, Uint),
    f("minTokenAmount1", "min_token_amount1", 16, 16, 16, Uint),
    f("nextOrderId", "next_order_id", 17, 0, 32, Uint),
    f("lastUpdateTimestamp", "last_update_timestamp", 19, 0, 8, Uint),
    f("pausedMask", "paused_mask", 19, 8, 8, Uint),
    f("tickGrid", "tick_grid", 19, 16, 16, TickGrid),
    f("nextLoanId", "next_loan_id", 20, 0, 32, Uint),
    f("lockedLiquidity", "locked_liquidity", 1096, 20, 12, Uint),
    f("lpSupply", "lp_supply", 1097, 0, 32, Uint),
    f("surplusAdvance0", "surplus_advance0", 1100, 0, 16, Uint),
    f("surplusAdvance1", "surplus_advance1", 1100, 16, 16, Uint),
];

/// The `TokenStorage` scalars, slots 0 to 12 of each side.
pub const TOKEN_FIELDS: &[Field] = &[
    f("tokenAddress", "token_address", 0, 0, 20, Address),
    f("protocolLoanFeePips", "protocol_loan_fee_pips", 0, 20, 3, Uint),
    f("protocolInterestFeePips", "protocol_interest_fee_pips", 0, 23, 3, Uint),
    f("optimalPointBps", "optimal_point_bps", 0, 26, 2, Uint),
    f("lendFactorBps", "lend_factor_bps", 0, 28, 4, Uint),
    f("interestRateBaseBps", "interest_rate_base_bps", 1, 0, 4, Uint),
    f("interestRateOptimalBps", "interest_rate_optimal_bps", 1, 4, 4, Uint),
    f("interestRateAddBps", "interest_rate_add_bps", 1, 8, 4, Uint),
    f("lowestTick", "lowest_tick", 1, 12, 3, Int),
    f("pricingReserve", "pricing_reserve", 1, 15, 16, Uint),
    f("surplusAdvanced", "surplus_advanced", 1, 31, 1, Bool),
    f("protocolFeesAccumulated", "protocol_fees_accumulated", 2, 0, 16, Uint),
    f("unrealizedInterestCut", "unrealized_interest_cut", 2, 16, 16, Uint),
    f("interestMultiplier", "interest_multiplier", 3, 0, 23, Uint),
    f("interestCutFraction", "interest_cut_fraction", 3, 23, 9, Uint),
    f("scaledBorrow", "scaled_borrow", 4, 0, 32, Uint),
    f("totalBorrowed", "total_borrowed", 5, 0, 16, Uint),
    f("frontedYield", "fronted_yield", 5, 16, 16, Int),
    f("supplyIndex", "supply_index", 6, 0, 32, Uint),
    f("reserveDustFraction", "reserve_dust_fraction", 7, 0, 12, Uint),
    f("totalSupplyShares", "total_supply_shares", 7, 12, 20, Uint),
    f("reserveShares", "reserve_shares", 8, 0, 16, Uint),
    f("reserveDust", "reserve_dust", 8, 16, 16, Uint),
    f("supplyBalance", "supply_balance", 9, 0, 16, Uint),
    f("supplyPositionShares", "supply_position_shares", 9, 16, 16, Uint),
    f("lentCollatTotal", "lent_collat_total", 10, 0, 16, Uint),
    f("collateralBalance", "collateral_balance", 10, 16, 16, Uint),
    f("lentOrderTotal", "lent_order_total", 11, 0, 16, Uint),
    f("orderBalance", "order_balance", 11, 16, 16, Uint),
    f("fillClaimsOwed", "fill_claims_owed", 12, 0, 32, Uint),
];

/// `ExecBucket`, raw storage words (not the `getExecBucket` view, which a FRESH tag rewrites).
pub const BUCKET_FIELDS: &[Field] = &[
    f("orderNormShares", "order_norm_shares", 0, 0, 32, Uint),
    f("remainingFactor", "remaining_factor", 1, 0, 16, Uint),
    f("count", "count", 1, 16, 8, Uint),
    f("scale", "scale", 1, 24, 8, Uint),
    f("outputOwed", "output_owed", 2, 0, 32, Uint),
    f("filledYieldValue", "filled_yield_value", 3, 0, 32, Uint),
    f("orderFixedNorm", "order_fixed_norm", 4, 0, 32, Uint),
    f("restingShares", "resting_shares", 5, 0, 32, Uint),
    f("orderYieldPrincipalNorm", "order_yield_principal_norm", 6, 0, 32, Uint),
    f("potNorm", "pot_norm", 7, 0, 32, Uint),
    f("yieldFillAcc", "yield_fill_acc", 8, 0, 32, Uint),
];

/// `TickData`.
pub const TICK_DATA_FIELDS: &[Field] = &[
    f("loans", "loans", 0, 0, 8, Uint),
    f("scaledDebt", "scaled_debt", 0, 8, 24, Uint),
    f("amount", "amount", 1, 0, 16, Uint),
    f("collateral", "collateral", 1, 16, 16, Uint),
    f("lentCollateral", "lent_collateral", 2, 0, 16, Uint),
    f("collateralShares", "collateral_shares", 2, 16, 16, Uint),
];

/// `FlipCell`.
pub const CELL_FIELDS: &[Field] = &[
    f("totalShares", "total_shares", 0, 0, 16, Uint),
    f("generation", "generation", 0, 16, 8, Uint),
    f("idle0", "idle0", 1, 0, 16, Uint),
    f("idle1", "idle1", 1, 16, 16, Uint),
];

/// A field's bytes in its slot's word.
pub fn field_bytes<'a>(word: &'a Word, field: &Field) -> &'a [u8] {
    let end = 32 - usize::from(field.offset);
    &word[end - usize::from(field.bytes)..end]
}

/// The attributes of one field: `(name, value)`, the value its bytes as stored. A `TickGrid` gives
/// four: `ln_base` (8 bytes), `min_tick` and `max_tick` (3 bytes, `int24`), `range_size` (2).
pub fn field_attributes(prefix: &str, word: &Word, field: &Field) -> Vec<(String, Vec<u8>)> {
    let bytes = field_bytes(word, field);
    match field.kind {
        Kind::TickGrid => vec![
            (format!("{prefix}{}/ln_base", field.attr), bytes[8..16].to_vec()),
            (format!("{prefix}{}/min_tick", field.attr), bytes[5..8].to_vec()),
            (format!("{prefix}{}/max_tick", field.attr), bytes[2..5].to_vec()),
            (format!("{prefix}{}/range_size", field.attr), bytes[0..2].to_vec()),
        ],
        _ => vec![(format!("{prefix}{}", field.attr), bytes.to_vec())],
    }
}

pub fn keccak(data: &[u8]) -> Word {
    let mut hasher = Keccak::v256();
    hasher.update(data);
    let mut out = [0u8; 32];
    hasher.finalize(&mut out);
    out
}

/// `base + k`, wrapping at 2^256 as slot arithmetic does.
pub fn add(base: &Word, k: u64) -> Word {
    let mut out = *base;
    let mut carry = u128::from(k);
    for byte in out.iter_mut().rev() {
        if carry == 0 {
            break;
        }
        let sum = u128::from(*byte) + (carry & 0xff);
        *byte = (sum & 0xff) as u8;
        carry = (carry >> 8) + (sum >> 8);
    }
    out
}

/// The slot of the pair's namespace at `k`.
pub fn main_slot(k: u64) -> Word {
    add(&STORAGE_MAIN, k)
}

/// The first slot of side `side`'s `TokenStorage`.
pub fn token_slot(side: usize, k: u64) -> Word {
    add(&STORAGE_MAIN, TOKEN_BASE[side] + k)
}

/// `keccak256(key . base)`.
pub fn mapping_slot(key: &Word, base: &Word) -> Word {
    let mut preimage = [0u8; 64];
    preimage[..32].copy_from_slice(key);
    preimage[32..].copy_from_slice(base);
    keccak(&preimage)
}

/// A signed key, sign-extended to 32 bytes as `abi.encode(int24)` does.
pub fn int_key(value: i64) -> Word {
    let fill = if value < 0 { 0xff } else { 0 };
    let mut out = [fill; 32];
    out[24..].copy_from_slice(&value.to_be_bytes());
    out
}

/// An unsigned key.
pub fn uint_key(value: u64) -> Word {
    let mut out = [0u8; 32];
    out[24..].copy_from_slice(&value.to_be_bytes());
    out
}

/// `TickId(tick, version)`: the tick's 24 bits on top of a `uint232` version.
pub fn tick_id(tick: i32, version: &Word) -> Word {
    let mut out = *version;
    let t = (tick as u32) & 0x00ff_ffff;
    out[0] = (t >> 16) as u8;
    out[1] = (t >> 8) as u8;
    out[2] = t as u8;
    out
}

/// `UniPoolPairUtils._calcBitmapIndex`: `(0x807fff - tick) mod 2^24`; its `map` word is
/// `index >> 8`, its bit `index & 0xff`.
pub fn bitmap_index(tick: i32) -> u32 {
    (0x0080_7fff_i64 - i64::from(tick)).rem_euclid(1 << 24) as u32
}

/// Whether bit `bit` (0 = least significant) of a word is set.
pub fn bit(word: &Word, bit: u32) -> bool {
    let byte = 31 - (bit / 8) as usize;
    word[byte] >> (bit % 8) & 1 == 1
}

/// `UniPoolPairExecVersions._leg`: the 64-bit leg of `tick`'s sub-bucket in its versions word, at
/// shift `((tick & 1) << 7) | (!isLent << 6)`: the version in its bits 4-63, the tag in 0-3.
pub fn exec_leg(versions: &Word, tick: i32, lent: bool) -> (u64, u8) {
    let shift = (((tick & 1) as u32) << 7) | if lent { 0 } else { 64 };
    let start = 32 - (shift / 8) as usize - 8;
    let mut leg = [0u8; 8];
    leg.copy_from_slice(&versions[start..start + 8]);
    let leg = u64::from_be_bytes(leg);
    (leg >> 4, (leg & 0xf) as u8)
}

/// A 60-bit exec version as a `uint232` word for [`tick_id`].
pub fn version_word(version: u64) -> Word {
    uint_key(version)
}

/// `tickVersion` is a `uint232` alone in its slot: the top 24 bits are not the version.
pub fn loan_version(word: &Word) -> Word {
    let mut out = *word;
    out[..3].fill(0);
    out
}

pub fn is_zero(word: &Word) -> bool {
    word.iter().all(|b| *b == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every field fits its slot, no two fields of a slot overlap, and the counts are the
    /// layout's: 58 pair scalars, 30 token scalars, 11 bucket, 6 tick-data and 4 cell members.
    #[test]
    fn tables_match_the_layout_counts() {
        for (fields, count) in [
            (PAIR_FIELDS, 58),
            (TOKEN_FIELDS, 30),
            (BUCKET_FIELDS, 11),
            (TICK_DATA_FIELDS, 6),
            (CELL_FIELDS, 4),
        ] {
            assert_eq!(fields.len(), count);
            for a in fields {
                assert!(usize::from(a.offset) + usize::from(a.bytes) <= 32, "{}", a.sol);
                for b in fields {
                    if a.sol != b.sol && a.slot == b.slot {
                        let (a0, a1) = (a.offset, a.offset + a.bytes);
                        let (b0, b1) = (b.offset, b.offset + b.bytes);
                        assert!(a1 <= b0 || b1 <= a0, "{} overlaps {}", a.sol, b.sol);
                    }
                }
            }
        }
    }

    #[test]
    fn storage_main_is_the_namespace() {
        // keccak256(abi.encode(uint256(keccak256("UniPoolPair.storage.main")) - 1)) & ~0xff
        let inner = keccak(b"UniPoolPair.storage.main");
        let mut minus_one = inner;
        for byte in minus_one.iter_mut().rev() {
            if *byte == 0 {
                *byte = 0xff;
            } else {
                *byte -= 1;
                break;
            }
        }
        let mut slot = keccak(&minus_one);
        slot[31] = 0;
        assert_eq!(slot, STORAGE_MAIN);
    }

    #[test]
    fn slot_arithmetic_carries() {
        let mut base = [0u8; 32];
        base[31] = 0xff;
        base[30] = 0xff;
        let out = add(&base, 1);
        assert_eq!(out[29], 1);
        assert_eq!(out[30], 0);
        assert_eq!(out[31], 0);
        assert_eq!(add(&[0xff; 32], 1), [0u8; 32]);
    }

    #[test]
    fn keys_encode_like_abi_encode() {
        assert_eq!(int_key(-1), [0xff; 32]);
        assert_eq!(int_key(-49)[31], 0xcf);
        assert_eq!(int_key(5)[31], 5);
        let id = tick_id(-49, &version_word(3));
        assert_eq!(&id[..3], &[0xff, 0xff, 0xcf]);
        assert_eq!(id[31], 3);
    }

    #[test]
    fn bitmap_index_inverts() {
        assert_eq!(bitmap_index(0), 0x807fff);
        assert_eq!(bitmap_index(-49), 0x807fff + 49);
        assert_eq!(bitmap_index(0x807fff), 0);
    }

    #[test]
    fn exec_legs_follow_the_shift() {
        // tick 0 lent: bits 0-63; tick 0 dead: 64-127; tick 1 lent: 128-191; tick 1 dead: 192-255
        let mut w = [0u8; 32];
        w[31] = (5 << 4) | 3; // version 5, tag 3 at shift 0
        w[23] = 13; // tag 13 at shift 64
        w[15] = 1 << 4; // version 1 at shift 128
        w[7] = 2; // tag 2 at shift 192
        assert_eq!(exec_leg(&w, 0, true), (5, 3));
        assert_eq!(exec_leg(&w, 0, false), (0, 13));
        assert_eq!(exec_leg(&w, 1, true), (1, 0));
        assert_eq!(exec_leg(&w, -1, false), (0, 2));
    }
}
