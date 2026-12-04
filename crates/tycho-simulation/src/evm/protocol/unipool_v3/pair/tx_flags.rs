// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The transaction flag of `UniPoolPairUtils` the swap's preamble writes: the parked verdict,
//! `PARKED_TSLOT` (bit 0 token0, bit 1 token1), which the state keeps as
//! [`crate::evm::protocol::unipool_v3::pair::TxScratch::parked`]. Its readers are [`Call::parked`]
//! (`UniPoolPairUtils._parked`, UniPoolPairUtils.sol:89) and [`Call::debt_booked_on`]
//! (`_debtBookedOn`, :115), which read the scratch the walls see. `_markDebtBooked` (:99) and
//! `_debtBooked` (:107) serve the borrow and loan-move doors, reached by no swap, and are not
//! ported.
//!
//! Ported from `UniPoolPairUtils.sol`; the write lands in the scratch the call returns.

use crate::evm::protocol::unipool_v3::pair::{Call, Result};

impl Call<'_> {
    /// Records the preamble's parked verdict for the rest of the transaction: both bits of
    /// `PARKED_TSLOT` written.
    ///
    /// port of UniPoolPairUtils._setParked (UniPoolPairUtils.sol:80).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn set_parked(&mut self, parked0: bool, parked1: bool) -> Result<()> {
        // uint256 verdict = (parked0 ? 1 : 0) | (parked1 ? 2 : 0); tstore(PARKED_TSLOT, verdict):
        // the whole word, so both bits are written
        self.s.tx.parked = [parked0, parked1];
        Ok(())
    }
}
