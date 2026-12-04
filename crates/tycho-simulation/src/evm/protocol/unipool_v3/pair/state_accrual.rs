// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The swap preamble's entry accrual: `UniPoolPairState.updateState` and its closure (the interest
//! multipliers, the supply indices with their protocol cut and lend-budget cap, the band advance,
//! `lastUpdateTimestamp`), the reserve inflow fold the cap credits through
//! (`_creditReserveInflow`), the loan grid's lowest tick and the side's loan test;
//! `UniPoolPairUtils._lpSupply`; and `UniPoolPairGetters`' interest parameters and multiplier
//! preview (in `getters.rs`). The `SYNC_DIRTY_TSLOT` tags and `ACCRUAL_SPOT_TSLOT` feed events only
//! and are not modelled.
//!
//! A `TokenStorage storage token` parameter is a [`Side`]; a `UniPoolBitmap.Bitmap storage` of the
//! loan grid is the side whose grid it is. Ported line by line from `UniPoolPairState.sol` and
//! `UniPoolPairUtils.sol`: no `unchecked` block, every operator checked (a `uint128` or `uint160`
//! sum in its own width), a call's arguments evaluated left to right, an explicit narrowing
//! `uintN(x)` kept as the mask it is (each one keeps its value on every reachable input:
//! `uint184(mNew)` a multiplier capped at `MAX_INTEREST_MULTIPLIER = 1e54 < 2^184` or a stored
//! `uint184`, `uint72` a fraction below `CUT_FRACTION_SCALE = 1e21`, `uint128` a pot capped at
//! `type(uint128).max` or a cut below it, `uint96` a fraction below RAY, `uint160(shares)` a share
//! count checked below 2^128 the line before). The writes land in the state the call returns. A
//! view is a `&self` method of [`Call`], a writer `&mut self`; `find_lowest_tick` takes the
//! source's `grid` argument.

use crate::evm::protocol::unipool_v3::pair::{
    bitmap,
    call::word,
    fixedpoint::{self as fp, evm, RAY},
    lending_ticks::INT24_MAX,
    revert::PANIC_OVERFLOW,
    supplyindex, tickmath, Call, LoanGrid, Result, Revert, Side, TickGrid, U256,
};

/// `UniPoolPairState.UpdatedState` (UniPoolPairState.sol:41): both interest multipliers and both
/// loans' yield accumulators (token0 loans read token1's supply index, and the reverse).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default, Hash)]
pub struct UpdatedState {
    /// `interestMultiplier0`.
    pub interest_multiplier0: U256,
    /// `interestMultiplier1`.
    pub interest_multiplier1: U256,
    /// `yieldAccumulator0`.
    pub yield_accumulator0: U256,
    /// `yieldAccumulator1`.
    pub yield_accumulator1: U256,
}

impl Call<'_> {
    /// Accrues the interest multipliers and the supply indices to `block.timestamp` and advances
    /// the band, once per block (the same-block fast path assembles the state from storage unless a
    /// multiplier reset is pending).
    ///
    /// port of UniPoolPairState.updateState (UniPoolPairState.sol:470).
    ///
    /// # Errors
    ///
    /// `Panic(0x11)` when `block.timestamp` precedes `lastUpdateTimestamp`; then, in the source's
    /// order, each side's multiplier preview, each side's accrual, the band advance.
    pub fn update_state(&mut self) -> Result<UpdatedState> {
        // uint256 elapsed = block.timestamp - s.lastUpdateTimestamp
        let elapsed = fp::sub(word(self.now), word(self.s.pair.last_update_timestamp))?;
        // same-block fast path: an exact no-op unless a multiplier RESET is pending
        if elapsed.is_zero() {
            let [t0, t1] = &self.s.token;
            let m0 = t0.interest_multiplier;
            let m1 = t1.interest_multiplier;
            if (m0 == RAY || !t0.total_borrowed.is_zero()) &&
                (m1 == RAY || !t1.total_borrowed.is_zero())
            {
                return Ok(UpdatedState {
                    interest_multiplier0: m0,
                    interest_multiplier1: m1,
                    yield_accumulator0: t1.supply_index,
                    yield_accumulator1: t0.supply_index,
                });
            }
        }
        // capture M_old BEFORE _accrueSupplyIndex overwrites it
        let m_old0 = self
            .token(Side::Token0)
            .interest_multiplier;
        let m_old1 = self
            .token(Side::Token1)
            .interest_multiplier;
        let interest_multiplier0 =
            self.preview_interest_multiplier_elapsed(Side::Token0, elapsed)?;
        let interest_multiplier1 =
            self.preview_interest_multiplier_elapsed(Side::Token1, elapsed)?;
        self.accrue_supply_index(Side::Token0, m_old0, interest_multiplier0)?;
        self.accrue_supply_index(Side::Token1, m_old1, interest_multiplier1)?;
        let state = UpdatedState {
            interest_multiplier0,
            interest_multiplier1,
            yield_accumulator0: self.token(Side::Token1).supply_index,
            yield_accumulator1: self.token(Side::Token0).supply_index,
        };
        // (,, uint256 bandSpot) = PriceEma._advanceBand(s, elapsed): the band spot goes to
        // ACCRUAL_SPOT_TSLOT, read by the events only (module documentation)
        self.advance_band(elapsed)?;
        // _tagSync(SYNC_ACCRUAL): events only; s.lastUpdateTimestamp = block.timestamp.toUint64()
        self.s.pair.last_update_timestamp = fp::to_uint64(word(self.now))?;
        Ok(state)
    }

    /// Books one accrual step of a side: the reset at `m_new < m_old`, nothing at `m_new == m_old`,
    /// else the supply index (capped at the lend budget), the multiplier, the carried cut fraction
    /// and the protocol cut.
    ///
    /// port of UniPoolPairState._accrueSupplyIndex (UniPoolPairState.sol:760).
    ///
    /// # Errors
    ///
    /// [`supplyindex::accrue_supply_index`]'s, then [`Call::write_capped_supply_index`]'s, then
    /// [`supplyindex::book_interest_cut`]'s.
    pub fn accrue_supply_index(&mut self, side: Side, m_old: U256, m_new: U256) -> Result<()> {
        if m_new < m_old {
            // multiplier reset (totalBorrowed == 0): write the tracked unrealized cut off the
            // protocol fee pot
            let t = self.s.token_mut(side);
            // token.interestMultiplier = uint184(mNew); token.interestCutFraction = 0
            t.interest_multiplier = narrow(m_new, MASK_184);
            t.interest_cut_fraction = U256::ZERO;
            if !t.scaled_borrow.is_zero() || !t.unrealized_interest_cut.is_zero() {
                // uint128(SupplyIndex._realizedFeeReserve(token.protocolFeesAccumulated,
                // token.unrealizedInterestCut))
                let realized = supplyindex::realized_fee_reserve(
                    t.protocol_fees_accumulated,
                    t.unrealized_interest_cut,
                )?;
                t.protocol_fees_accumulated = narrow(realized, MASK_128);
                t.unrealized_interest_cut = U256::ZERO;
                t.scaled_borrow = U256::ZERO;
                // _tagSync(SYNC_FEE); _tagDebtSync(isToken0): events only
            }
            return Ok(());
        }
        // no-move guard: at deltaM == 0 every write below would store the value already there
        if m_new == m_old {
            return Ok(());
        }
        let t = self.token(side);
        let (uncapped_l, protocol_cut, cut_fraction) = supplyindex::accrue_supply_index(
            t.supply_index,
            m_old,
            m_new,
            t.scaled_borrow,
            t.total_supply_shares,
            word(t.protocol_interest_fee_pips),
            t.interest_cut_fraction,
        )?;
        self.write_capped_supply_index(side, uncapped_l)?;
        let t = self.s.token_mut(side);
        // token.interestMultiplier = uint184(mNew); token.interestCutFraction = uint72(cutFraction)
        t.interest_multiplier = narrow(m_new, MASK_184);
        t.interest_cut_fraction = narrow(cut_fraction, MASK_72);
        if !protocol_cut.is_zero() {
            let (pot, cut) = supplyindex::book_interest_cut(
                t.protocol_fees_accumulated,
                t.unrealized_interest_cut,
                protocol_cut,
            )?;
            // token.protocolFeesAccumulated = uint128(pot); token.unrealizedInterestCut =
            // uint128(cut)
            t.protocol_fees_accumulated = narrow(pot, MASK_128);
            t.unrealized_interest_cut = narrow(cut, MASK_128);
            // _tagSync(SYNC_FEE): events only
        }
        Ok(())
    }

    /// Writes the index one step leaves once the lent shares' part is capped at the lend budget,
    /// then credits the reserve what the cap takes.
    ///
    /// port of UniPoolPairState._writeCappedSupplyIndex (UniPoolPairState.sol:821).
    ///
    /// # Errors
    ///
    /// [`Call::cap_lent_accrual`]'s, then [`Call::credit_reserve_inflow`]'s.
    pub fn write_capped_supply_index(&mut self, side: Side, uncapped_l: U256) -> Result<()> {
        let index = self.token(side).supply_index;
        let (new_l, reserve_credit, reserve_credit_fraction) =
            self.cap_lent_accrual(side, index, uncapped_l)?;
        self.s.token_mut(side).supply_index = new_l;
        if !(reserve_credit | reserve_credit_fraction).is_zero() {
            // ORDER: after the index write, the fold mints the credit's shares at the index the
            // step leaves
            self.credit_reserve_inflow(side, reserve_credit, reserve_credit_fraction)?;
            // _tagSharesSync(isToken0): events only
        }
        Ok(())
    }

    /// The step `_accrueSupplyIndex` would take at `m_new` before the lend-budget cap: `(uncappedL,
    /// unrealizedCut, cutFraction)`.
    ///
    /// port of UniPoolPairState._previewUncappedAccrual (UniPoolPairState.sol:838).
    ///
    /// # Errors
    ///
    /// [`supplyindex::accrue_supply_index`]'s, then [`supplyindex::book_interest_cut`]'s.
    pub fn preview_uncapped_accrual(&self, side: Side, m_new: U256) -> Result<(U256, U256, U256)> {
        let t = self.token(side);
        let uncapped_l = t.supply_index;
        let m_old = t.interest_multiplier;
        // reset branch: the reset writes the tracked cut and its carried fraction off and leaves L
        // alone
        if m_new < m_old {
            return Ok((uncapped_l, U256::ZERO, U256::ZERO));
        }
        let (uncapped_l, cut, cut_fraction) = supplyindex::accrue_supply_index(
            uncapped_l,
            m_old,
            m_new,
            t.scaled_borrow,
            t.total_supply_shares,
            word(t.protocol_interest_fee_pips),
            t.interest_cut_fraction,
        )?;
        let (_, unrealized_cut) = supplyindex::book_interest_cut(
            t.protocol_fees_accumulated,
            t.unrealized_interest_cut,
            cut,
        )?;
        Ok((uncapped_l, unrealized_cut, cut_fraction))
    }

    /// `UniPoolPairSupplyIndex._capLentAccrual` on the side's share ledger and lend budget: `(newL,
    /// reserveCredit, reserveCreditFraction)`, the identity on an unmoved index and within the
    /// budget.
    ///
    /// port of UniPoolPairState._capLentAccrual (UniPoolPairState.sol:872).
    ///
    /// # Errors
    ///
    /// The lend budget's `FullMulDivFailed`; `lentOrderTotal + lentCollatTotal + supplyBalance`'s
    /// and `uncappedL − index`'s `Panic(0x11)`; [`supplyindex::cap_lent_accrual`]'s; `index +
    /// lentStep`'s `Panic(0x11)`.
    pub fn cap_lent_accrual(
        &self,
        side: Side,
        index: U256,
        uncapped_l: U256,
    ) -> Result<(U256, U256, U256)> {
        // the identity on an unmoved index: the reads it would take are skipped
        if uncapped_l == index {
            return Ok((uncapped_l, U256::ZERO, U256::ZERO));
        }
        let t = self.token(side);
        let lend_budget = self.lend_budget(side, t.pricing_reserve)?;
        // uint256(token.lentOrderTotal) + token.lentCollatTotal + token.supplyBalance
        let lent_total =
            fp::add(fp::add(t.lent_order_total, t.lent_collat_total)?, t.supply_balance)?;
        if lent_total <= lend_budget {
            return Ok((uncapped_l, U256::ZERO, U256::ZERO));
        }
        let (lent_step, reserve_credit, reserve_credit_fraction) = supplyindex::cap_lent_accrual(
            fp::sub(uncapped_l, index)?,
            t.reserve_shares,
            t.total_supply_shares,
            lend_budget,
            lent_total,
        )?;
        Ok((fp::add(index, lent_step)?, reserve_credit, reserve_credit_fraction))
    }

    /// What `_accrueSupplyIndex` would write at `m_new`: `(index, unrealizedCut, cutFraction,
    /// reserveCredit, reserveCreditFraction)`.
    ///
    /// port of UniPoolPairState._previewSupplyAccrual (UniPoolPairState.sol:583).
    ///
    /// # Errors
    ///
    /// [`Call::preview_uncapped_accrual`]'s, then [`Call::cap_lent_accrual`]'s.
    pub fn preview_supply_accrual(
        &self,
        side: Side,
        m_new: U256,
    ) -> Result<(U256, U256, U256, U256, U256)> {
        let (uncapped_l, unrealized_cut, cut_fraction) =
            self.preview_uncapped_accrual(side, m_new)?;
        let (index, reserve_credit, reserve_credit_fraction) =
            self.cap_lent_accrual(side, self.token(side).supply_index, uncapped_l)?;
        Ok((index, unrealized_cut, cut_fraction, reserve_credit, reserve_credit_fraction))
    }

    /// Folds a pricing-reserve inflow (`amount` raw units and `added_fraction`, RAY) into the
    /// side's reserve shares, total supply shares and banked dust: the LP basis rises by exactly
    /// the inflow. Every check runs before the writes.
    ///
    /// port of UniPoolPairState._creditReserveInflow (UniPoolPairState.sol:53).
    ///
    /// # Errors
    ///
    /// [`supplyindex::fold_reserve_inflow`]'s; then the minted shares' `SafeCastLib.Overflow` (past
    /// 2^128), the `uint128` reserve shares' and the `uint160` total supply shares' checked
    /// additions' `Panic(0x11)`, the new dust's `SafeCastLib.Overflow`.
    pub fn credit_reserve_inflow(
        &mut self,
        side: Side,
        amount: U256,
        added_fraction: U256,
    ) -> Result<()> {
        let t = self.token(side);
        let (shares, new_dust, new_fraction) = supplyindex::fold_reserve_inflow(
            amount,
            added_fraction,
            t.reserve_dust,
            t.reserve_dust_fraction,
            t.supply_index,
        )?;
        // uint128 reserveSharesAfter = token.reserveShares + shares.toUint128(): a checked uint128
        // addition
        let reserve_shares_after =
            checked_add_bits(t.reserve_shares, fp::to_uint128(shares)?, 128)?;
        // uint160 totalSupplySharesAfter = token.totalSupplyShares + uint160(shares): a checked
        // uint160 addition
        let total_supply_shares_after =
            checked_add_bits(t.total_supply_shares, narrow(shares, MASK_160), 160)?;
        let reserve_dust_after = fp::to_uint128(new_dust)?;
        let t = self.s.token_mut(side);
        t.reserve_shares = reserve_shares_after;
        t.reserve_dust = reserve_dust_after;
        t.total_supply_shares = total_supply_shares_after;
        // token.reserveDustFraction = uint96(newFraction)
        t.reserve_dust_fraction = narrow(new_fraction, MASK_96);
        Ok(())
    }

    /// The lowest populated tick of the side's loan grid at or above `search_start`, bounded by
    /// `grid`'s `maxTick`; `int24.max` when none. The swap path passes the pair's own grid
    /// (UniPoolPairLiquidateCommit.sol:118).
    ///
    /// port of UniPoolPairState._findLowestTick (UniPoolPairState.sol:701), its bitmap the side's
    /// `tickBitmap` (and `call.findLowestTick` on the pair's grid).
    ///
    /// # Errors
    ///
    /// [`bitmap::find_last_set`]'s (none for an `int24` start: its index is below 2^24).
    pub fn find_lowest_tick(&self, side: Side, search_start: i32, grid: TickGrid) -> Result<i32> {
        let floor_index = tickmath::bitmap_index(tickmath::max_tick(grid)?)?;
        let index = bitmap::find_last_set(
            self.loan_grid(side),
            tickmath::bitmap_index(search_start)?,
            floor_index,
        )?;
        if index == bitmap::NOT_FOUND {
            return Ok(INT24_MAX);
        }
        tickmath::tick_from_index(U256::from(index))
    }

    /// Whether the side holds an open loan: `lowestTick` is `int24.max` exactly while its loan
    /// bitmap is empty.
    ///
    /// port of UniPoolPairState._hasLoans (UniPoolPairState.sol:717).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn has_loans(&self, side: Side) -> Result<bool> {
        Ok(self.token(side).lowest_tick != INT24_MAX)
    }

    /// The LP total supply the pair keeps.
    ///
    /// port of UniPoolPairUtils._lpSupply (UniPoolPairUtils.sol:209).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn lp_supply(&self) -> Result<U256> {
        Ok(self.s.pair.lp_supply)
    }

    /// The loan grid of `side` (`TokenStorage.tick`, `tickVersion`, `tickBitmap`).
    const fn loan_grid(&self, side: Side) -> &LoanGrid {
        let [loans0, loans1] = &self.s.loans;
        match side {
            Side::Token0 => loans0,
            Side::Token1 => loans1,
        }
    }
}

/// Solidity's explicit narrowing `uintN(x)` (N < 256): the bits of `mask` (`2^N − 1`), no check.
fn narrow(x: U256, mask: U256) -> U256 {
    evm::and(x, mask)
}

/// `2^72 − 1`, the mask of a `uint72`.
const MASK_72: U256 = U256::from_limbs([u64::MAX, 0xff, 0, 0]);

/// `2^96 − 1`, the mask of a `uint96`.
const MASK_96: U256 = U256::from_limbs([u64::MAX, 0xffff_ffff, 0, 0]);

/// `2^128 − 1`, the mask of a `uint128`.
const MASK_128: U256 = U256::from_limbs([u64::MAX, u64::MAX, 0, 0]);

/// `2^160 − 1`, the mask of a `uint160`.
const MASK_160: U256 = U256::from_limbs([u64::MAX, u64::MAX, 0xffff_ffff, 0]);

/// `2^184 − 1`, the mask of a `uint184`.
const MASK_184: U256 = U256::from_limbs([u64::MAX, u64::MAX, 0x00ff_ffff_ffff_ffff, 0]);

/// Solidity 0.8's checked `a + b` in a `uintN` type (N = `bits` < 256, `a` and `b` values of that
/// type): `Panic(0x11)` when the sum needs more than `bits` bits.
fn checked_add_bits(a: U256, b: U256, bits: usize) -> Result<U256> {
    let sum = fp::add(a, b)?;
    if sum.bit_len() > bits {
        return Err(Revert::Panic(PANIC_OVERFLOW));
    }
    Ok(sum)
}
