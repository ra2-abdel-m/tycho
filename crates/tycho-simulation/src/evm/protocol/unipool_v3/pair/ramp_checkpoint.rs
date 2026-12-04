// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The checkpoint writers of `UniPoolPairRamp` the swap's preamble reaches through the
//! liquidation's checkpoint refresh. The reads are in
//! [`crate::evm::protocol::unipool_v3::pair::curve`] and `ramp.rs`; `_checkpointD`'s two-argument
//! overload (:106), `_checkpointScaledD` (:129) and the ramp setters are reached by no swap's
//! preamble.
//!
//! Ported line by line from `UniPoolPairRamp.sol`; the writes land in the state the call returns.

use crate::evm::protocol::unipool_v3::pair::{
    curve::CHECKPOINT_UNSOLVED, fixedpoint as fp, Call, Result, U256,
};

impl Call<'_> {
    /// Writes `invariantD` and stamps it with the `(ann, gamma)` it was solved under.
    ///
    /// port of UniPoolPairRamp._checkpointD(Storage,uint256,uint256,uint256)
    /// (UniPoolPairRamp.sol:119).
    ///
    /// # Errors
    ///
    /// `SafeCastLib.Overflow` on an `ann`, then on a `gamma`, past 2^64 (the call's writes unwound
    /// with it).
    pub fn checkpoint_d(&mut self, d: U256, ann: U256, gamma: U256) -> Result<()> {
        // s.invariantD = d; s.invariantDAnn = ann.toUint64(); s.invariantDGamma = gamma.toUint64()
        self.s.pair.invariant_d = d;
        self.s.pair.invariant_d_ann = fp::to_uint64(ann)?;
        self.s.pair.invariant_d_gamma = fp::to_uint64(gamma)?;
        Ok(())
    }

    /// Flags the checkpoint as no longer a solve of the committed reserves (`invariantDGamma`'s
    /// [`crate::evm::protocol::unipool_v3::pair::curve::CHECKPOINT_UNSOLVED`] bit).
    ///
    /// port of UniPoolPairRamp._markCheckpointUnsolved (UniPoolPairRamp.sol:138).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn mark_checkpoint_unsolved(&mut self) -> Result<()> {
        // s.invariantDGamma = s.invariantDGamma | CHECKPOINT_UNSOLVED
        self.s.pair.invariant_d_gamma |= CHECKPOINT_UNSOLVED;
        Ok(())
    }

    /// Clears the ramp re-baseline debt (`futureAGammaTime`) once `block.timestamp` reached it;
    /// mid-ramp, and at zero, it stays.
    ///
    /// port of UniPoolPairRamp._dischargeRampDebt (UniPoolPairRamp.sol:157).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn discharge_ramp_debt(&mut self) -> Result<()> {
        let ramp_debt = self.s.pair.future_a_gamma_time;
        // mid-ramp the debt stays outstanding; zero is already discharged
        if ramp_debt != 0 && self.now >= ramp_debt {
            self.s.pair.future_a_gamma_time = 0;
        }
        Ok(())
    }
}
