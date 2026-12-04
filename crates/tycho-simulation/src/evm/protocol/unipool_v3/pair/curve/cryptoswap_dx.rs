// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The exact-out search of `CryptoSwapMath.sol` (:770-:922): Curve `get_dx` seeds a gallop then a
//! bisection over the exact-in leg's own solve, so the answer inverts [`super::try_get_dy`] to the
//! wei.

use super::{
    cryptoswap::{
        check_coins, from_value_unit, to_value_unit, try_dy_at_y, try_get_y, try_solve_reserve_d,
        ONE, TWO, ZERO,
    },
    types::State,
};
use crate::evm::protocol::unipool_v3::pair::{fixedpoint as fp, Result, U256};

/// `CryptoSwapMath.DxSearch` (CryptoSwapMath.sol:96), the search state threaded through the
/// helpers.
struct DxSearch<'a> {
    st: &'a State,
    i: u8,
    j: u8,
    dy: U256,
    d: U256,
    bad: U256,
    good: U256,
    bad_in: U256,
    good_in: U256,
    fenced: bool,
}

/// The smallest raw input `dx >= dx_min` of coin `i` whose [`super::try_get_dy`] output reaches
/// `dy`; `(0, false)` wherever `try_get_dy` refuses.
///
/// port of CryptoSwapMath.tryGetDx (CryptoSwapMath.sol:770).
pub fn try_get_dx(st: &State, i: u8, j: u8, dy: U256, dx_min: U256) -> Result<(U256, bool)> {
    check_coins(i, j)?;
    let (d, solved) = try_solve_reserve_d(st)?;
    if !solved {
        return Ok((ZERO, false));
    }
    let (seed, seeded) = dx_seed(st, i, j, dy, d)?;
    if !seeded {
        return Ok((ZERO, false));
    }
    refine_dx(st, i, j, dy, d, fp::max(seed, dx_min), dx_min)
}

/// Curve `get_dx` (floored) on a caller-solved `d`, failing as a value.
///
/// port of CryptoSwapMath._dxSeed (CryptoSwapMath.sol:791).
fn dx_seed(st: &State, i: u8, j: u8, dy: U256, d: U256) -> Result<(U256, bool)> {
    let mut bal = [st.reserve0, st.reserve1];
    let out = bal
        .get(usize::from(j))
        .copied()
        .unwrap_or(ZERO);
    if dy >= out {
        return Ok((ZERO, false));
    }
    if let Some(slot) = bal.get_mut(usize::from(j)) {
        *slot = fp::sub(out, dy)?;
    }
    let xi = to_value_unit(
        bal.get(usize::from(i))
            .copied()
            .unwrap_or(ZERO),
        i,
        st,
    )?;
    let xj = to_value_unit(
        bal.get(usize::from(j))
            .copied()
            .unwrap_or(ZERO),
        j,
        st,
    )?;
    let (y, ok_y) = try_get_y(st.ann, st.gamma, xj, d)?;
    if !ok_y {
        return Ok((ZERO, false));
    }
    // seed_ = y > xi ? _fromValueUnit(y - xi, i, st) : 0
    if y > xi {
        return Ok((from_value_unit(fp::sub(y, xi)?, i, st)?, true));
    }
    Ok((ZERO, true))
}

/// The search from the `get_dx` seed: gallop, then bisection.
///
/// port of CryptoSwapMath._refineDx (CryptoSwapMath.sol:819).
fn refine_dx(
    st: &State,
    i: u8,
    j: u8,
    dy: U256,
    d: U256,
    seed: U256,
    dx_min: U256,
) -> Result<(U256, bool)> {
    let mut s = DxSearch {
        st,
        i,
        j,
        dy,
        d,
        bad: seed,
        good: seed,
        bad_in: ZERO,
        good_in: ZERO,
        fenced: false,
    };
    let (reaches, in_domain, xi) = probe_dx(&s, seed)?;
    if reaches || !in_domain {
        s.good_in = xi;
        s.fenced = !reaches;
        gallop_down(&mut s, dx_min)?;
    } else {
        s.bad_in = xi;
        gallop_up(&mut s)?;
    }
    bisect_dx(&mut s)?;
    if s.fenced {
        return Ok((ZERO, false));
    }
    Ok((s.good, true))
}

/// Walks `s.good` down to an in-domain input that falls short, or to `dx_min`.
///
/// port of CryptoSwapMath._gallopDown (CryptoSwapMath.sol:845).
fn gallop_down(s: &mut DxSearch<'_>, dx_min: U256) -> Result<()> {
    let seed = s.good;
    // for (uint256 step = 1; s.good != dxMin; step <<= 1): a shift is never checked, it wraps to
    // zero
    let mut step = ONE;
    while s.good != dx_min {
        // probe = seed > dxMin + step ? seed - step : dxMin
        let probe = if seed > fp::add(dx_min, step)? { fp::sub(seed, step)? } else { dx_min };
        let (reaches, in_domain, xi) = probe_dx(s, probe)?;
        // if (!reaches && !(s.fenced && !inDomain)): the source's own shape
        #[expect(clippy::nonminimal_bool, reason = "the source's condition, kept as written")]
        let falls_short = !reaches && !(s.fenced && !in_domain);
        if falls_short {
            s.bad = probe;
            s.bad_in = xi;
            return Ok(());
        }
        s.good = probe;
        s.good_in = xi;
        s.fenced = !reaches;
        step = fp::evm::shl_u(1, step);
    }
    s.bad = s.good;
    Ok(())
}

/// Walks `s.bad` up to an input that reaches `dy` or lies past the `y` solve's domain.
///
/// port of CryptoSwapMath._gallopUp (CryptoSwapMath.sol:861).
fn gallop_up(s: &mut DxSearch<'_>) -> Result<()> {
    let seed = s.bad;
    let mut step = ONE;
    loop {
        let probe = fp::add(seed, step)?;
        let (reaches, in_domain, xi) = probe_dx(s, probe)?;
        if reaches || !in_domain {
            s.good = probe;
            s.good_in = xi;
            s.fenced = !reaches;
            return Ok(());
        }
        s.bad = probe;
        s.bad_in = xi;
        step = fp::evm::shl_u(1, step);
    }
}

/// Bisects `(s.bad, s.good)`; while fenced, a probe past the domain lowers the fence.
///
/// port of CryptoSwapMath._bisectDx (CryptoSwapMath.sol:878).
fn bisect_dx(s: &mut DxSearch<'_>) -> Result<()> {
    // while (s.good - s.bad > 1)
    while fp::sub(s.good, s.bad)? > ONE {
        // mid = s.bad + (s.good - s.bad) / 2
        let mid = fp::add(s.bad, fp::div(fp::sub(s.good, s.bad)?, TWO)?)?;
        let (reaches, in_domain, xi) = probe_dx(s, mid)?;
        if reaches || (s.fenced && !in_domain) {
            s.good = mid;
            s.good_in = xi;
            s.fenced = !reaches;
        } else {
            s.bad = mid;
            s.bad_in = xi;
        }
    }
    Ok(())
}

/// Probes `dx`, read from `s.bad` or `s.good` when it leaves the same IN balance.
///
/// port of CryptoSwapMath._probeDx (CryptoSwapMath.sol:893).
fn probe_dx(s: &DxSearch<'_>, dx: U256) -> Result<(bool, bool, U256)> {
    // xi_ = _toValueUnit((s.i == 0 ? s.st.reserve0 : s.st.reserve1) + dx, s.i, s.st)
    let reserve = if s.i == 0 { s.st.reserve0 } else { s.st.reserve1 };
    let xi = to_value_unit(fp::add(reserve, dx)?, s.i, s.st)?;
    if xi == s.bad_in {
        return Ok((false, true, xi));
    }
    if xi == s.good_in {
        return Ok((!s.fenced, !s.fenced, xi));
    }
    let (reaches, in_domain) = reaches_at(s.st, s.i, s.j, s.dy, s.d, dx, xi)?;
    Ok((reaches, in_domain, xi))
}

/// The exact-in leg at the IN balance `xi` against `dy`, the `y` solve's domain verdict kept apart.
///
/// port of CryptoSwapMath._reachesAt (CryptoSwapMath.sol:912).
fn reaches_at(
    st: &State,
    i: u8,
    j: u8,
    dy: U256,
    d: U256,
    dx: U256,
    xi: U256,
) -> Result<(bool, bool)> {
    let (y, in_domain) = try_get_y(st.ann, st.gamma, xi, d)?;
    if !in_domain {
        return Ok((false, false));
    }
    let (got, priced) = try_dy_at_y(st, i, j, dx, y)?;
    Ok((priced && got >= dy, true))
}
