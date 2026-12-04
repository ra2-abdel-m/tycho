// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The part of `UniPoolPairGetters` the swap's preamble reaches: a side's interest parameters and
//! its multiplier previewed over an elapsed time. The views a swap never calls are not ported.
//! Ported line by line from `UniPoolPairGetters.sol`: no `unchecked` block, every operator checked.

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::{self as fp, RAY},
    interest::{self, InterestParams, MAX_INTEREST_MULTIPLIER},
    Call, Result, Side, U256,
};

impl Call<'_> {
    /// The side's interest model as storage holds it.
    ///
    /// port of UniPoolPairGetters._getInterestParams (UniPoolPairGetters.sol:63).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn get_interest_params(&self, side: Side) -> Result<InterestParams> {
        let t = self.token(side);
        Ok(InterestParams {
            protocol_interest_fee_pips: t.protocol_interest_fee_pips,
            optimal_point_bps: t.optimal_point_bps,
            interest_rate_base_bps: t.interest_rate_base_bps,
            interest_rate_optimal_bps: t.interest_rate_optimal_bps,
            interest_rate_add_bps: t.interest_rate_add_bps,
        })
    }

    /// The side's interest multiplier after `elapsed` seconds with no action: RAY without debt, the
    /// stored one at `elapsed` 0, `MAX_INTEREST_MULTIPLIER` once saturated, else compounded at the
    /// side's utilization rate (gross borrowed over the side cap rounded down).
    ///
    /// port of UniPoolPairGetters._previewInterestMultiplierElapsed (UniPoolPairGetters.sol:87),
    /// whose `bool isToken0` is the side.
    ///
    /// # Errors
    ///
    /// `uint256(totalBorrowed) + _posFront(token)`'s `Panic(0x11)`, then the side cap's reverts,
    /// then [`interest::calc_interest_multiplier`]'s.
    pub fn preview_interest_multiplier_elapsed(&self, side: Side, elapsed: U256) -> Result<U256> {
        let t = self.token(side);
        let total_borrowed = t.total_borrowed;
        // mirrors _calcInterestMultiplier's first three branches, returning before the reads that
        // price the rate
        if total_borrowed.is_zero() {
            return Ok(RAY);
        }
        let interest_multiplier = t.interest_multiplier;
        if elapsed.is_zero() {
            return Ok(interest_multiplier);
        }
        if interest_multiplier >= MAX_INTEREST_MULTIPLIER {
            return Ok(MAX_INTEREST_MULTIPLIER);
        }
        let params = self.get_interest_params(side)?;
        // the arguments left to right: uint256(totalBorrowed) + Availability._posFront(token), then
        // Availability._sideCap(token, false)
        let gross_borrowed = fp::add(total_borrowed, self.pos_front(side))?;
        let max_borrowable = self.side_cap(side, false)?;
        interest::calc_interest_multiplier(
            elapsed,
            total_borrowed,
            gross_borrowed,
            max_borrowable,
            &params,
            interest_multiplier,
        )
    }
}
