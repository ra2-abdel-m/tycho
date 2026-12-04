// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolPairState.updateState`, the interest every call of the pair accrues first, and the
//! ledger functions it and the commits share.

use super::{
    call::word,
    fixedpoint::{self as fp, RAY},
    lending_ticks::INT24_MAX,
    supplyindex, Call, Result, Side, U256,
};

/// `UniPoolPairState.UpdatedState` (UniPoolPairState.sol:41): both interest multipliers.
#[derive(Clone, Copy, Debug, Default)]
pub struct UpdatedState {
    pub interest_multiplier0: U256,
    pub interest_multiplier1: U256,
}

impl Call<'_> {
    /// Accrues the interest multipliers and the supply indices to `block.timestamp` and advances
    /// the band, once per block (the same-block fast path assembles the state from storage unless a
    /// multiplier reset is pending).
    ///
    /// port of UniPoolPairState.updateState (UniPoolPairState.sol:470).
    pub fn update_state(&mut self) -> Result<UpdatedState> {
        let elapsed = fp::sub(word(self.now), word(self.s.pair.last_update_timestamp))?;
        // same-block fast path: an exact no-op unless a multiplier RESET is pending
        if elapsed.is_zero() {
            let [t0, t1] = &self.s.token;
            let m0 = t0.interest_multiplier;
            let m1 = t1.interest_multiplier;
            if (m0 == RAY || !t0.total_borrowed.is_zero()) &&
                (m1 == RAY || !t1.total_borrowed.is_zero())
            {
                return Ok(UpdatedState { interest_multiplier0: m0, interest_multiplier1: m1 });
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
        let state = UpdatedState { interest_multiplier0, interest_multiplier1 };
        self.advance_band(elapsed)?;
        self.s.pair.last_update_timestamp = fp::to_uint64(word(self.now))?;
        Ok(state)
    }

    /// Books one accrual step of a side: the reset at `m_new < m_old`, nothing at `m_new == m_old`,
    /// else the supply index (capped at the lend budget), the multiplier, the carried cut fraction
    /// and the protocol cut.
    ///
    /// port of UniPoolPairState._accrueSupplyIndex (UniPoolPairState.sol:760).
    pub fn accrue_supply_index(&mut self, side: Side, m_old: U256, m_new: U256) -> Result<()> {
        if m_new < m_old {
            // multiplier reset (totalBorrowed == 0): write the tracked unrealized cut off the
            // protocol fee pot
            let t = self.s.token_mut(side);
            t.interest_multiplier = m_new;
            t.interest_cut_fraction = U256::ZERO;
            if !t.scaled_borrow.is_zero() || !t.unrealized_interest_cut.is_zero() {
                // uint128(SupplyIndex._realizedFeeReserve(token.protocolFeesAccumulated,
                // token.unrealizedInterestCut))
                let realized = supplyindex::realized_fee_reserve(
                    t.protocol_fees_accumulated,
                    t.unrealized_interest_cut,
                );
                t.protocol_fees_accumulated = realized;
                t.unrealized_interest_cut = U256::ZERO;
                t.scaled_borrow = U256::ZERO;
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
        t.interest_multiplier = m_new;
        t.interest_cut_fraction = cut_fraction;
        if !protocol_cut.is_zero() {
            let (pot, cut) = supplyindex::book_interest_cut(
                t.protocol_fees_accumulated,
                t.unrealized_interest_cut,
                protocol_cut,
            )?;
            // token.protocolFeesAccumulated = uint128(pot); token.unrealizedInterestCut =
            // uint128(cut)
            t.protocol_fees_accumulated = pot;
            t.unrealized_interest_cut = cut;
        }
        Ok(())
    }

    /// Writes the index one step leaves once the lent shares' part is capped at the lend budget,
    /// then credits the reserve what the cap takes.
    ///
    /// port of UniPoolPairState._writeCappedSupplyIndex (UniPoolPairState.sol:821).
    pub fn write_capped_supply_index(&mut self, side: Side, uncapped_l: U256) -> Result<()> {
        let index = self.token(side).supply_index;
        let (new_l, reserve_credit, reserve_credit_fraction) =
            self.cap_lent_accrual(side, index, uncapped_l)?;
        self.s.token_mut(side).supply_index = new_l;
        if !(reserve_credit | reserve_credit_fraction).is_zero() {
            // ORDER: after the index write, the fold mints the credit's shares at the index the
            // step leaves
            self.credit_reserve_inflow(side, reserve_credit, reserve_credit_fraction)?;
        }
        Ok(())
    }

    /// The step `_accrueSupplyIndex` would take at `m_new` before the lend-budget cap: `(uncappedL,
    /// unrealizedCut, cutFraction)`.
    ///
    /// port of UniPoolPairState._previewUncappedAccrual (UniPoolPairState.sol:838).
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
        let reserve_shares_after = fp::add128(t.reserve_shares, fp::to_uint128(shares)?)?;
        // uint160 totalSupplySharesAfter = token.totalSupplyShares + uint160(shares): a checked
        // uint160 addition
        let total_supply_shares_after = fp::add(t.total_supply_shares, shares)?;
        let reserve_dust_after = fp::to_uint128(new_dust)?;
        let t = self.s.token_mut(side);
        t.reserve_shares = reserve_shares_after;
        t.reserve_dust = reserve_dust_after;
        t.total_supply_shares = total_supply_shares_after;
        t.reserve_dust_fraction = new_fraction;
        Ok(())
    }

    /// The lowest populated loan tick of the side from `search_start` up; `int24.max` when none.
    ///
    /// port of UniPoolPairState._findLowestTick (UniPoolPairState.sol:701).
    pub fn find_lowest_tick(&self, side: Side, search_start: i32) -> i32 {
        let max_tick = self.s.pair.tick_grid.max_tick;
        self.s
            .loans(side)
            .lowest_populated(search_start, max_tick)
            .map_or(INT24_MAX, |t| t.tick)
    }

    /// Whether the side holds an open loan: `lowestTick` is `int24.max` exactly while its loan
    /// bitmap is empty.
    ///
    /// port of UniPoolPairState._hasLoans (UniPoolPairState.sol:717).
    pub fn has_loans(&self, side: Side) -> bool {
        self.token(side).lowest_tick != INT24_MAX
    }

    /// The LP total supply the pair keeps.
    ///
    /// port of UniPoolPairUtils._lpSupply (UniPoolPairUtils.sol:209).
    pub fn lp_supply(&self) -> U256 {
        self.s.pair.lp_supply
    }
}
