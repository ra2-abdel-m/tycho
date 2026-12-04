// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The storage reads of `UniPoolPairRamp.sol`: the arithmetic is the pure core in
//! [`crate::evm::protocol::unipool_v3::pair::curve`] ([`curve::current_a_gamma`],
//! [`curve::current_a_gamma_and_d`], [`curve::solved_checkpoint`]); these methods feed it the
//! pair's fields.

use crate::evm::protocol::unipool_v3::pair::{
    curve::{self, Checkpoint, CommittedReserves, Ramp},
    Call, Result, U256,
};

impl Call<'_> {
    /// The A/gamma ramp window as `UniPoolPairRamp._currentAGamma` (UniPoolPairRamp.sol:45-50)
    /// reads it.
    #[must_use]
    pub const fn ramp(&self) -> Ramp {
        let p = &self.s.pair;
        Ramp {
            initial_ann: p.initial_ann,
            initial_gamma: p.initial_gamma,
            initial_time: p.initial_a_gamma_time,
            future_ann: p.future_ann,
            future_gamma: p.future_gamma,
            future_time: p.future_a_gamma_time,
        }
    }

    /// The `(ann, gamma)` at `block.timestamp`.
    ///
    /// port of UniPoolPairRamp._currentAGamma (UniPoolPairRamp.sol:45): its storage reads.
    ///
    /// # Errors
    ///
    /// `Panic(0x11)` where the source's checked arithmetic overflows (a ramp window the factory
    /// never writes).
    pub fn current_a_gamma(&self) -> Result<(U256, U256)> {
        curve::current_a_gamma(&self.ramp(), self.now)
    }

    /// The current `(ann, gamma, D)`: the checkpoint while its stamp matches, else a re-solve of
    /// the committed reserves, else the checkpoint kept.
    ///
    /// port of UniPoolPairRamp.currentAGammaAndD (UniPoolPairRamp.sol:72): its storage reads.
    ///
    /// # Errors
    ///
    /// The source's checked arithmetic and solver reverts.
    pub fn current_a_gamma_and_d(&self) -> Result<(U256, U256, U256)> {
        let p = &self.s.pair;
        let [t0, t1] = &self.s.token;
        let ck =
            Checkpoint { d: p.invariant_d, ann: p.invariant_d_ann, gamma: p.invariant_d_gamma };
        let res = CommittedReserves {
            reserve0: t0.pricing_reserve,
            reserve1: t1.pricing_reserve,
            precision0: p.precision0,
            precision1: p.precision1,
            price_scale: p.price_scale,
        };
        curve::current_a_gamma_and_d(&self.ramp(), self.now, &ck, &res)
    }

    /// `s.invariantD` when its stamp is `(ann, gamma)` unflagged, else zero.
    ///
    /// port of UniPoolPairRamp._solvedCheckpoint (UniPoolPairRamp.sol:147): its storage reads.
    #[must_use]
    pub fn solved_checkpoint(&self, ann: U256, gamma: U256) -> U256 {
        let p = &self.s.pair;
        let ck =
            Checkpoint { d: p.invariant_d, ann: p.invariant_d_ann, gamma: p.invariant_d_gamma };
        curve::solved_checkpoint(&ck, ann, gamma)
    }
}
