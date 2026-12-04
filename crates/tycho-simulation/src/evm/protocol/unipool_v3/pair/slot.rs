// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolPairSlot` (pure over a bucket) on one [`ExecBucket`]'s raw words: the only reader and
//! writer of `outputOwed`, `yieldFillAcc`, `filledYieldValue` and the two norm words. A close parks
//! a slot (its pot under the [`PARKED`] bit of `filledYieldValue`, its accumulator in the norm
//! word). The swap-reached functions are here; `_pot`, `_viewForTest`, `_drawPot`,
//! `_releaseResidue`, `_join`, `_leave`, `_leavePot`, `_clearNorm`, `_placedData` and
//! `_currentView` serve the order and liquidity exits and the getters, and `_bucketData` only feeds
//! an event: none is ported.
//!
//! Ported line by line from `UniPoolPairSlot.sol`. A writer runs every check of the source in the
//! source's order and writes only once none reverted, so a revert leaves the bucket and the sides
//! as they were (on chain the revert unwinds the writes;
//! [`crate::evm::protocol::unipool_v3::pair::State::call`] drops the whole state too).

use ruint::uint;

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::{self, evm, ACC_SCALE},
    revert::PANIC_ASSERT,
    ExecBucket, Result, Revert, Token, U256,
};

/// `UniPoolPairSlot.PARKED` (UniPoolPairSlot.sol:18), `1 << 255`: the tag of a parked custody word.
pub const PARKED: U256 =
    uint!(57896044618658097711785492504343953926634992332820282019728792003956564819968_U256);

/// `type(uint128).max`: an explicit `uint128(x)` keeps these bits.
const MASK_128: U256 = U256::from_limbs([u64::MAX, u64::MAX, 0, 0]);

/// Whether a custody word carries the tag: `word & PARKED != 0`.
///
/// port of UniPoolPairSlot._parked (UniPoolPairSlot.sol:23).
fn parked(word: U256) -> bool {
    !evm::and(word, PARKED).is_zero()
}

/// Asserts a custody word is untagged: `assert(!_parked(word))`, `Panic(0x01)` on a parked word.
///
/// port of UniPoolPairSlot._assertLive (UniPoolPairSlot.sol:29).
fn assert_live(word: U256) -> Result<()> {
    if parked(word) {
        return Err(Revert::Panic(PANIC_ASSERT));
    }
    Ok(())
}

/// `uint128(uint256(x).zeroFloorSub(y))`: an `orderBalance` (a `uint128`) less a residue, floored
/// at zero, the explicit cast keeping the low 128 bits (the value is at most `x`, which a `uint128`
/// field holds).
fn order_balance_less(x: U256, y: U256) -> U256 {
    evm::and(fixedpoint::zero_floor_sub(x, y), MASK_128)
}

impl ExecBucket {
    /// The accumulator advance one fill books on the slot: its kept proceeds per unit of the
    /// members' norm, rounded down (lent: per `orderNormShares`, which a landed lent fill keeps
    /// nonzero; non-lent: per the plain norm `orderFixedNorm`, 0 when it or the proceeds are).
    ///
    /// port of UniPoolPairSlot._advance (UniPoolPairSlot.sol:144).
    fn advance(&self, kept_proceeds: U256, is_lent: bool) -> Result<U256> {
        // if (isLent) return keptProceeds.fullMulDiv(ACC_SCALE, bucket.orderNormShares)
        if is_lent {
            return fixedpoint::full_mul_div(kept_proceeds, ACC_SCALE, self.order_norm_shares);
        }
        let plain_norm = self.order_fixed_norm;
        if !plain_norm.is_zero() && !kept_proceeds.is_zero() {
            return fixedpoint::full_mul_div(kept_proceeds, ACC_SCALE, plain_norm);
        }
        Ok(U256::ZERO)
    }

    /// The slot's reward-debt accumulator, on either layout: `yieldFillAcc` while live, the leg's
    /// norm word once parked.
    ///
    /// port of UniPoolPairSlot._acc (UniPoolPairSlot.sol:46).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn acc(&self, is_lent: bool) -> Result<U256> {
        if !parked(self.filled_yield_value) {
            return Ok(self.yield_fill_acc);
        }
        Ok(if is_lent { self.order_norm_shares } else { self.order_fixed_norm })
    }

    /// The slot's custody mirror, on either layout (0 once parked).
    ///
    /// port of UniPoolPairSlot._custody (UniPoolPairSlot.sol:54).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn custody(&self) -> Result<U256> {
        let word = self.filled_yield_value;
        Ok(if parked(word) { U256::ZERO } else { word })
    }

    /// The slot's pot, custody and accumulator, on either layout. `(pot, custody, acc)`.
    ///
    /// port of UniPoolPairSlot._words (UniPoolPairSlot.sol:65).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn words(&self, is_lent: bool) -> Result<(U256, U256, U256)> {
        let word = self.filled_yield_value;
        if !parked(word) {
            return Ok((self.output_owed, word, self.yield_fill_acc));
        }
        // (pot_, acc_) = (word ^ PARKED, isLent ? bucket.orderNormShares : bucket.orderFixedNorm);
        // custody_ stays 0
        let acc = if is_lent { self.order_norm_shares } else { self.order_fixed_norm };
        Ok((evm::xor(word, PARKED), U256::ZERO, acc))
    }

    /// The slot's norm on its leg: `orderNormShares` lent, `orderFixedNorm` (plus `potNorm` when
    /// `has_pot`) non-lent.
    ///
    /// port of UniPoolPairSlot._liveNorm (UniPoolPairSlot.sol:271).
    ///
    /// # Errors
    ///
    /// The checked sum's `Panic(0x11)`.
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

    /// Asserts the slot's custody word is untagged (not parked).
    ///
    /// port of UniPoolPairSlot._assertLiveSlot (UniPoolPairSlot.sol:341).
    ///
    /// # Errors
    ///
    /// `Panic(0x01)` on a parked slot.
    pub fn assert_live_slot(&self) -> Result<()> {
        assert_live(self.filled_yield_value)
    }

    /// Books a fill that leaves its slot at its version: custody, pot and accumulator move in
    /// place.
    ///
    /// port of UniPoolPairSlot._bookFill (UniPoolPairSlot.sol:170).
    ///
    /// # Errors
    ///
    /// In the source's order: `Panic(0x01)` on a parked slot, the pot's checked sum
    /// (`Panic(0x11)`), the advance's `FullMulDivFailed` (a lent slot with no norm among them), the
    /// accumulator's checked sum; nothing is written then.
    pub fn book_fill(
        &mut self,
        kept_proceeds: U256,
        custody_debit: U256,
        is_lent: bool,
    ) -> Result<()> {
        let word = self.filled_yield_value;
        assert_live(word)?;
        // bucket.filledYieldValue = word.zeroFloorSub(custodyDebit); bucket.outputOwed +=
        // keptProceeds
        let filled_yield_value = fixedpoint::zero_floor_sub(word, custody_debit);
        let output_owed = fixedpoint::add(self.output_owed, kept_proceeds)?;
        // _advance reads the norm words, which neither write above touches
        let advance = self.advance(kept_proceeds, is_lent)?;
        // if (isLent || advance != 0) bucket.yieldFillAcc += advance
        let yield_fill_acc = if is_lent || !advance.is_zero() {
            fixedpoint::add(self.yield_fill_acc, advance)?
        } else {
            self.yield_fill_acc
        };
        self.filled_yield_value = filled_yield_value;
        self.output_owed = output_owed;
        self.yield_fill_acc = yield_fill_acc;
        Ok(())
    }

    /// Writes a FRESH slot's custody, its pot norm less `custody_debit`, over its unwritten word.
    ///
    /// port of UniPoolPairSlot._writeFreshCustody (UniPoolPairSlot.sol:182).
    ///
    /// # Errors
    ///
    /// `Panic(0x01)` on a parked slot.
    pub fn write_fresh_custody(&mut self, custody_debit: U256) -> Result<()> {
        assert_live(self.filled_yield_value)?;
        // bucket.filledYieldValue = bucket.potNorm.zeroFloorSub(custodyDebit)
        self.filled_yield_value = fixedpoint::zero_floor_sub(self.pot_norm, custody_debit);
        Ok(())
    }

    /// Registers a pot booking's custody on the slot.
    ///
    /// port of UniPoolPairSlot._joinPot (UniPoolPairSlot.sol:295).
    ///
    /// # Errors
    ///
    /// `Panic(0x01)` on a parked slot, then the checked sum's `Panic(0x11)`; nothing is written
    /// then.
    pub fn join_pot(&mut self, custody: U256) -> Result<()> {
        let word = self.filled_yield_value;
        assert_live(word)?;
        // bucket.filledYieldValue = word + custody
        self.filled_yield_value = fixedpoint::add(word, custody)?;
        Ok(())
    }

    /// Zeroes a drained slot's stale accumulator and plain norm as a FRESH pot booking reopens it.
    ///
    /// port of UniPoolPairSlot._clearDrained (UniPoolPairSlot.sol:303).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn clear_drained(&mut self) -> Result<()> {
        // if (bucket.yieldFillAcc != 0) bucket.yieldFillAcc = 0; if (bucket.orderFixedNorm != 0)
        // bucket.orderFixedNorm = 0
        if !self.yield_fill_acc.is_zero() {
            self.yield_fill_acc = U256::ZERO;
        }
        if !self.order_fixed_norm.is_zero() {
            self.order_fixed_norm = U256::ZERO;
        }
        Ok(())
    }

    /// Floors a rescaled slot's norms by
    /// [`crate::evm::protocol::unipool_v3::pair::execmath::SCALE_STEP`]: `orderNormShares` and
    /// `orderYieldPrincipalNorm` on the lent leg, `orderFixedNorm` (its pot's included) and
    /// `potNorm` on the non-lent one. The `ExecBucketRescaledData` fields it writes, the other
    /// leg's two zero: `(normShares, yieldPrincipalNorm, fixedNorm, potNorm)`.
    ///
    /// port of UniPoolPairSlot._rescaleNorms (UniPoolPairSlot.sol:349).
    ///
    /// # Errors
    ///
    /// `Panic(0x01)` on a parked slot, then (non-lent) the total's checked sum `Panic(0x11)`;
    /// nothing is written then.
    pub fn rescale_norms(&mut self, is_lent: bool) -> Result<(U256, U256, U256, U256)> {
        use crate::evm::protocol::unipool_v3::pair::execmath::SCALE_STEP;
        assert_live(self.filled_yield_value)?;
        if is_lent {
            // d.orderNormShares = bucket.orderNormShares / SCALE_STEP; d.orderYieldPrincipalNorm
            // likewise
            let norm_shares = fixedpoint::div(self.order_norm_shares, SCALE_STEP)?;
            let yield_principal_norm =
                fixedpoint::div(self.order_yield_principal_norm, SCALE_STEP)?;
            self.order_norm_shares = norm_shares;
            self.order_yield_principal_norm = yield_principal_norm;
            return Ok((norm_shares, yield_principal_norm, U256::ZERO, U256::ZERO));
        }
        let pot_norm = self.pot_norm;
        // the total floors whole, so the plain part keeps the unit the two floors of its parts
        // would drop
        let fixed_norm =
            fixedpoint::div(fixedpoint::add(self.order_fixed_norm, pot_norm)?, SCALE_STEP)?;
        let new_pot_norm = fixedpoint::div(pot_norm, SCALE_STEP)?;
        // bucket.orderFixedNorm = d.orderFixedNorm - d.potNorm: a checked difference, never
        // negative (a floor of a sum is at least the floor of a part)
        self.order_fixed_norm = fixedpoint::sub(fixed_norm, new_pot_norm)?;
        self.pot_norm = new_pot_norm;
        Ok((U256::ZERO, U256::ZERO, fixed_norm, new_pot_norm))
    }
}

/// Closes a slot a fill consumes whole: books the fill as [`ExecBucket::book_fill`] does, releases
/// a non-lent slot's custody residue from `input_side.orderBalance` and, with no member, its pot
/// from `output_side.fillClaimsOwed`, then parks the pot and the accumulator (or keeps the live
/// layout when nothing is parked). `bucket` is the slot the fill consumed at the version its leg
/// held before the caller's bump: a copy the state drops (a slot a swap writes and no swap reads);
/// only the two sides' ledgers reach the state.
///
/// port of UniPoolPairSlot._close (UniPoolPairSlot.sol:194).
///
/// # Errors
///
/// In the source's order: `Panic(0x01)` on a parked slot, the pot's checked sum (`Panic(0x11)`),
/// the advance's `FullMulDivFailed`, the accumulator's checked sum; every write follows them, so
/// nothing is written then.
pub fn close(
    input_side: &mut Token,
    output_side: &mut Token,
    bucket: &mut ExecBucket,
    kept_proceeds: U256,
    custody_debit: U256,
    is_lent: bool,
) -> Result<()> {
    let word = bucket.filled_yield_value;
    assert_live(word)?;
    let pot_before = bucket.output_owed;
    let acc_before = bucket.yield_fill_acc;
    let mut pot = fixedpoint::add(pot_before, kept_proceeds)?;
    let acc = fixedpoint::add(acc_before, bucket.advance(kept_proceeds, is_lent)?)?;
    let mut claimants = true;
    if !is_lent {
        let custody_residue = fixedpoint::zero_floor_sub(word, custody_debit);
        if !custody_residue.is_zero() {
            input_side.order_balance =
                order_balance_less(input_side.order_balance, custody_residue);
        }
        if bucket.count == 0 {
            claimants = false;
            if !pot.is_zero() {
                output_side.fill_claims_owed =
                    fixedpoint::zero_floor_sub(output_side.fill_claims_owed, pot);
            }
            pot = U256::ZERO;
        }
    }
    if !claimants || pot >= PARKED {
        // no claimant to park for, or a pot the tag cannot sit above: the slot keeps the live
        // layout
        bucket.filled_yield_value = U256::ZERO;
        if pot != pot_before {
            bucket.output_owed = pot;
        }
        if acc != acc_before {
            bucket.yield_fill_acc = acc;
        }
        return Ok(());
    }
    // ORDERING: the live words are cleared after they were read, so no reader finds the pot or the
    // accumulator in two places
    bucket.filled_yield_value = evm::or(pot, PARKED);
    if is_lent {
        bucket.order_norm_shares = acc;
    } else {
        bucket.order_fixed_norm = acc;
    }
    if !pot_before.is_zero() {
        bucket.output_owed = U256::ZERO;
    }
    if !acc_before.is_zero() {
        bucket.yield_fill_acc = U256::ZERO;
    }
    Ok(())
}

/// Books a memberless non-lent slot's drain in place: its custody residue off
/// `input_side.orderBalance`, its accumulator advanced and its pot residue off
/// `output_side.fillClaimsOwed` (a FRESH slot: its custody is its pot norm, nothing else to book).
///
/// port of UniPoolPairSlot._drain (UniPoolPairSlot.sol:243).
///
/// # Errors
///
/// In the source's order: `Panic(0x01)` on a parked slot, then (not FRESH) the advance's
/// `FullMulDivFailed`, the accumulator's checked sum and the pot residue's checked sum
/// (`Panic(0x11)`); nothing is written then.
pub fn drain(
    input_side: &mut Token,
    output_side: &mut Token,
    bucket: &mut ExecBucket,
    kept_proceeds: U256,
    custody_debit: U256,
    fresh: bool,
) -> Result<()> {
    let mut word = bucket.filled_yield_value;
    assert_live(word)?;
    // a FRESH slot's custody is its pot norm, and it holds no plain norm, pot or accumulator to
    // book or release
    if fresh {
        word = bucket.pot_norm;
    }
    let residue = fixedpoint::zero_floor_sub(word, custody_debit);
    if fresh {
        if !residue.is_zero() {
            input_side.order_balance = order_balance_less(input_side.order_balance, residue);
        }
        return Ok(());
    }
    // the checks the source runs after its orderBalance write, run first here so that a revert
    // writes nothing
    let advance = bucket.advance(kept_proceeds, false)?;
    let yield_fill_acc = if advance.is_zero() {
        bucket.yield_fill_acc
    } else {
        fixedpoint::add(bucket.yield_fill_acc, advance)?
    };
    let owed = bucket.output_owed;
    let pot_residue = fixedpoint::add(owed, kept_proceeds)?;
    // the writes, in the source's order
    if !residue.is_zero() {
        input_side.order_balance = order_balance_less(input_side.order_balance, residue);
    }
    if !advance.is_zero() {
        bucket.yield_fill_acc = yield_fill_acc;
    }
    if !owed.is_zero() {
        bucket.output_owed = U256::ZERO;
    }
    if !pot_residue.is_zero() {
        output_side.fill_claims_owed =
            fixedpoint::zero_floor_sub(output_side.fill_claims_owed, pot_residue);
    }
    Ok(())
}
