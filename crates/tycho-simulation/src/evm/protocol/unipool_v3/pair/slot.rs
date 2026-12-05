// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolPairSlot`: what a fill writes to a bucket.
//!
//! A close bumps its leg's version before it parks the bucket, so the bucket at the current version
//! is never parked: the source's parked layout, and its asserts that a bucket is live, are left
//! out.

use super::{
    execmath::SCALE_STEP,
    fixedpoint::{self, ACC_SCALE},
    ExecBucket, Result, Token, U256,
};

impl ExecBucket {
    /// The accumulator advance one fill books on the slot: its kept proceeds per unit of the
    /// members' norm, rounded down (lent: per `orderNormShares`, which a landed lent fill keeps
    /// nonzero; non-lent: per the plain norm `orderFixedNorm`, 0 when it or the proceeds are).
    ///
    /// port of UniPoolPairSlot._advance (UniPoolPairSlot.sol:144).
    fn advance(&self, kept_proceeds: U256, is_lent: bool) -> Result<U256> {
        if is_lent {
            return fixedpoint::full_mul_div(kept_proceeds, ACC_SCALE, self.order_norm_shares);
        }
        let plain_norm = self.order_fixed_norm;
        if !plain_norm.is_zero() && !kept_proceeds.is_zero() {
            return fixedpoint::full_mul_div(kept_proceeds, ACC_SCALE, plain_norm);
        }
        Ok(U256::ZERO)
    }

    /// The slot's norm on its leg: `orderNormShares` lent, `orderFixedNorm` (plus `potNorm` when
    /// `has_pot`) non-lent.
    ///
    /// port of UniPoolPairSlot._liveNorm (UniPoolPairSlot.sol:271).
    pub fn live_norm(&self, is_lent: bool, has_pot: bool) -> Result<U256> {
        if is_lent {
            return Ok(self.order_norm_shares);
        }
        if has_pot {
            fixedpoint::add(self.order_fixed_norm, self.pot_norm)
        } else {
            Ok(self.order_fixed_norm)
        }
    }

    /// Books a fill that leaves its slot at its version: custody, pot and accumulator move in
    /// place.
    ///
    /// port of UniPoolPairSlot._bookFill (UniPoolPairSlot.sol:170).
    pub fn book_fill(
        &mut self,
        kept_proceeds: U256,
        custody_debit: U256,
        is_lent: bool,
    ) -> Result<()> {
        crate::evm::protocol::unipool_v3::gas::filling(self, kept_proceeds, is_lent);
        crate::evm::protocol::unipool_v3::gas::count(|work| &mut work.partials);
        self.filled_yield_value =
            fixedpoint::zero_floor_sub(self.filled_yield_value, custody_debit);
        self.output_owed = fixedpoint::add(self.output_owed, kept_proceeds)?;
        let advance = self.advance(kept_proceeds, is_lent)?;
        self.yield_fill_acc = fixedpoint::add(self.yield_fill_acc, advance)?;
        Ok(())
    }

    /// Writes a FRESH slot's custody, its pot norm less `custody_debit`, over its unwritten word.
    ///
    /// port of UniPoolPairSlot._writeFreshCustody (UniPoolPairSlot.sol:182).
    pub fn write_fresh_custody(&mut self, custody_debit: U256) {
        crate::evm::protocol::unipool_v3::gas::fresh_custody(self, custody_debit);
        crate::evm::protocol::unipool_v3::gas::count(|work| &mut work.partials);
        self.filled_yield_value = fixedpoint::zero_floor_sub(self.pot_norm, custody_debit);
    }

    /// Registers a pot booking's custody on the slot.
    ///
    /// port of UniPoolPairSlot._joinPot (UniPoolPairSlot.sol:295).
    pub fn join_pot(&mut self, custody: U256) -> Result<()> {
        crate::evm::protocol::unipool_v3::gas::count(|work| &mut work.joins);
        self.filled_yield_value = fixedpoint::add(self.filled_yield_value, custody)?;
        Ok(())
    }

    /// Zeroes a drained slot's stale accumulator and plain norm as a FRESH pot booking reopens it.
    ///
    /// port of UniPoolPairSlot._clearDrained (UniPoolPairSlot.sol:303).
    pub fn clear_drained(&mut self) {
        self.yield_fill_acc = U256::ZERO;
        self.order_fixed_norm = U256::ZERO;
    }

    /// Floors a rescaled slot's norms by [`SCALE_STEP`].
    ///
    /// port of UniPoolPairSlot._rescaleNorms (UniPoolPairSlot.sol:349).
    pub fn rescale_norms(&mut self, is_lent: bool) -> Result<()> {
        if is_lent {
            self.order_norm_shares = fixedpoint::div(self.order_norm_shares, SCALE_STEP)?;
            self.order_yield_principal_norm =
                fixedpoint::div(self.order_yield_principal_norm, SCALE_STEP)?;
            return Ok(());
        }
        // the total floors whole, so the plain part keeps the unit the two floors of its parts
        // would drop
        let fixed_norm =
            fixedpoint::div(fixedpoint::add(self.order_fixed_norm, self.pot_norm)?, SCALE_STEP)?;
        self.pot_norm = fixedpoint::div(self.pot_norm, SCALE_STEP)?;
        self.order_fixed_norm = fixedpoint::sub(fixed_norm, self.pot_norm)?;
        Ok(())
    }
}

/// Closes a slot a fill consumed whole: releases a non-lent slot's custody residue from
/// `input_side.orderBalance` and, with no member, its pot from `output_side.fillClaimsOwed`. What
/// the source writes to the slot itself is at a version no swap reads again.
///
/// port of UniPoolPairSlot._close (UniPoolPairSlot.sol:194).
pub fn close(
    input_side: &mut Token,
    output_side: &mut Token,
    bucket: &ExecBucket,
    kept_proceeds: U256,
    custody_debit: U256,
    is_lent: bool,
) -> Result<()> {
    crate::evm::protocol::unipool_v3::gas::count(|work| &mut work.closes);
    let pot = fixedpoint::add(bucket.output_owed, kept_proceeds)?;
    if !is_lent {
        let custody_residue = fixedpoint::zero_floor_sub(bucket.filled_yield_value, custody_debit);
        input_side.order_balance =
            fixedpoint::zero_floor_sub(input_side.order_balance, custody_residue);
        if bucket.count == 0 {
            output_side.fill_claims_owed =
                fixedpoint::zero_floor_sub(output_side.fill_claims_owed, pot);
        }
    }
    Ok(())
}

/// Books a memberless non-lent slot's drain in place: its custody residue off
/// `input_side.orderBalance`, its accumulator advanced and its pot residue off
/// `output_side.fillClaimsOwed` (a FRESH slot: its custody is its pot norm, nothing else to book).
///
/// port of UniPoolPairSlot._drain (UniPoolPairSlot.sol:243).
pub fn drain(
    input_side: &mut Token,
    output_side: &mut Token,
    bucket: &mut ExecBucket,
    kept_proceeds: U256,
    custody_debit: U256,
    fresh: bool,
) -> Result<()> {
    crate::evm::protocol::unipool_v3::gas::count(|work| &mut work.drains);
    let custody = if fresh { bucket.pot_norm } else { bucket.filled_yield_value };
    let residue = fixedpoint::zero_floor_sub(custody, custody_debit);
    input_side.order_balance = fixedpoint::zero_floor_sub(input_side.order_balance, residue);
    if fresh {
        return Ok(());
    }
    let advance = bucket.advance(kept_proceeds, false)?;
    bucket.yield_fill_acc = fixedpoint::add(bucket.yield_fill_acc, advance)?;
    let pot_residue = fixedpoint::add(bucket.output_owed, kept_proceeds)?;
    bucket.output_owed = U256::ZERO;
    output_side.fill_claims_owed =
        fixedpoint::zero_floor_sub(output_side.fill_claims_owed, pot_residue);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        super::{fixedpoint::WAD, ExecGrid, Revert},
        *,
    };

    /// What recorded swaps leave out: fills without members, rescales, a last version.
    #[test]
    fn test_rare_bookings() {
        let word = |n: u64| U256::from(n);
        // no plain member: the proceeds join the pot, the accumulator stays
        let mut pot = ExecBucket { pot_norm: WAD, ..Default::default() };
        pot.book_fill(word(7), word(3), false)
            .unwrap();
        assert_eq!((pot.output_owed, pot.yield_fill_acc), (word(7), U256::ZERO));

        let norms = ExecBucket {
            order_norm_shares: SCALE_STEP * word(5),
            order_yield_principal_norm: SCALE_STEP * word(6),
            order_fixed_norm: SCALE_STEP * word(9) - U256::ONE,
            pot_norm: SCALE_STEP * word(2) + U256::ONE,
            ..Default::default()
        };
        let mut lent = norms;
        lent.rescale_norms(true).unwrap();
        assert_eq!((lent.order_norm_shares, lent.order_yield_principal_norm), (word(5), word(6)));
        assert_eq!(lent.order_fixed_norm, norms.order_fixed_norm);
        let mut dead = norms;
        dead.rescale_norms(false).unwrap();
        assert_eq!((dead.order_fixed_norm, dead.pot_norm), (word(9), word(2)));

        // a memberless slot releases its pot, whole when it closes and when it drains
        let slot = ExecBucket {
            filled_yield_value: word(9),
            output_owed: word(4),
            order_fixed_norm: ACC_SCALE,
            ..Default::default()
        };
        let (mut input, mut output) = (Token::default(), Token::default());
        input.order_balance = word(100);
        output.fill_claims_owed = word(100);
        close(&mut input, &mut output, &slot, word(2), word(5), false).unwrap();
        assert_eq!((input.order_balance, output.fill_claims_owed), (word(96), word(94)));
        let mut drained = slot;
        drain(&mut input, &mut output, &mut drained, word(2), word(5), false).unwrap();
        assert_eq!((input.order_balance, output.fill_claims_owed), (word(92), word(88)));
        assert_eq!((drained.output_owed, drained.yield_fill_acc), (U256::ZERO, word(2)));
        drained.clear_drained();
        assert_eq!((drained.yield_fill_acc, drained.order_fixed_norm), (U256::ZERO, U256::ZERO));

        // a leg closes until its last version
        let mut grid = ExecGrid::default();
        grid.sub_mut(-1, true).version = (1 << 60) - 2;
        assert_eq!(grid.bump(-1, true), Ok(()));
        assert_eq!(grid.bump(-1, true), Err(Revert::Overflow));

        // a fresh slot holds its pot norm alone
        let mut fresh =
            ExecBucket { pot_norm: word(9), output_owed: word(4), ..Default::default() };
        drain(&mut input, &mut output, &mut fresh, word(2), word(5), true).unwrap();
        assert_eq!((input.order_balance, output.fill_claims_owed), (word(88), word(88)));
        assert_eq!(fresh.output_owed, word(4));
    }
}
