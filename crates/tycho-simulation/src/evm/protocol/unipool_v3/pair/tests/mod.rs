// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The tests of the vendored simulator that run without the full reference vectors: the checked
//! operators against their definition, the revert model, curve vectors answered by the contract,
//! the unit vectors of the curve and fixed-point libraries on a subset of each file (`assets/`,
//! read by [`cases`]), and the state model's, the bitmap's and the slot writers' own rules.
#![expect(
    clippy::redundant_clone,
    reason = "the harness self-test alters a fresh copy of the vector for each wrong answer it tries"
)]
#![expect(
    clippy::let_underscore_must_use,
    reason = "the read-only check calls each function only to see that its inputs come back unchanged"
)]

mod cases;
mod checked;
mod curve_vectors;
mod revert;
mod state;
mod unit_vectors;
mod walls_pure;
