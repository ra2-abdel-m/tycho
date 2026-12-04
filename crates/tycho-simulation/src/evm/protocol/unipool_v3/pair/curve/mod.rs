// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The exact port of UniPool V3's Curve V2 ("cryptoswap", twocrypto-ng) math: the invariant and
//! balance solvers of `CryptoSwapMath` (Cardano-seeded Newton, the acceptance windows, the verified
//! reuse of a stored D), the spot price, the exact-in and exact-out legs, the dynamic fee rate, the
//! A/gamma ramp interpolation and `UniPoolPairEffectiveState`'s price-to-reserves reconstruction
//! (the fast tier, then the bisection tier).
//!
//! Every function names its Solidity counterpart, file and line, in the deployed implementation's
//! source. It reads no pair storage: the pair-bound callers (the band, the sweep, the repeg) pass
//! the values in.
//!
//! Files, one per Solidity source:
//!
//! | File | Source |
//! | --- | --- |
//! | `cryptoswap.rs` | `CryptoSwapMath`: D and y solvers, Cardano seed, `get_p`, fees, exact-in legs, value units |
//! | `cryptoswap_dx.rs` | `CryptoSwapMath`: the exact-out search (`tryGetDx`: `get_dx` seed, gallop, bisection) |
//! | `cryptoswap_verified.rs` | `CryptoSwapMath`: the stored-D reuse (`_tryGetDVerified`, `_dWithin`, `_yWithin`, `_rootResidual`) |
//! | `effective_state.rs` | `UniPoolPairEffectiveState` whole |
//! | `basis.rs` | `UniPoolPairPriceEma`'s pure part: execution basis, walk end, solve classification |
//! | `ramp.rs` | `UniPoolPairRamp`'s pure core; its storage reads are the [`Checkpoint`] and [`CommittedReserves`] parameters |
//!
//! Every result depends only on the arguments: a stored D ([`try_get_d_verified`]'s candidate,
//! [`solve_d_and_spot`]'s `d_candidate`, [`current_a_gamma_and_d`]'s checkpoint) changes the answer
//! exactly as it does on chain, which is why the caller must pass the checkpoint the state holds.

mod basis;
mod cryptoswap;
mod cryptoswap_dx;
mod cryptoswap_verified;
mod effective_state;
mod ramp;
mod types;

pub use basis::{
    apply_execution_basis, basis_in_domain, execution_basis, execution_basis_at_solved_d,
    execution_pick, get_p_on_cached_d, reconstruct_basis, solve_d_and_spot, spot_from_get_p,
    value_balances, walk_end_spot, walked_anchor,
};
pub use cryptoswap::{
    cardano_y_seed, get_d, get_dx, get_dy, get_dynamic_fee_pips, get_fee_rate, get_p, get_p_unit,
    get_xcp, get_y, get_y_analytic, get_y_seeded, lim_mul, try_dy_at_y, try_get_d,
    try_get_d_seeded, try_get_dy, try_get_dy_on, try_get_y, try_get_y_analytic, try_get_y_seeded,
    try_solve_reserve_d,
};
pub use cryptoswap_dx::try_get_dx;
pub use cryptoswap_verified::{d_within, root_k, root_residual, try_get_d_verified, y_within};
pub use effective_state::{
    bracket, bracket_floor, bracket_hi, bracket_lo, canonical_bracket, canonical_point,
    lattice_price, solve_positioning, try_fast_canonical, try_fast_reconstruct,
    try_reconstruct_for_credit, try_reconstruct_for_debt,
};
pub use ramp::{current_a_gamma, current_a_gamma_and_d, solved_checkpoint, CHECKPOINT_UNSOLVED};
pub use types::*;
