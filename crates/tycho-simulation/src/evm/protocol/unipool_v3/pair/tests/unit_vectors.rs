// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The unit vectors of the curve and fixed-point libraries (`FixedPointMathLib`, `SafeCastLib`,
//! `MathUtils`, `CryptoSwapMath`, `UniPoolPairEffectiveState`, `UniPoolPairPriceEma`,
//! `UniPoolPairRamp`): every vector of `assets/` answered by the port and held to the deployed
//! code's answer (its output, or its revert's name and full data), with no tolerance; each file
//! needs its answerer and each answerer its file. `assets/` holds a subset of each function's
//! vectors, every outcome among them. And the harness's own self-test: it refuses every kind of
//! wrong answer.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

use super::cases::{load_unit, UnitVector, Value};
use crate::evm::protocol::unipool_v3::pair::{
    curve::{self, Bracket, Checkpoint, CommittedReserves, Ramp, State},
    fixedpoint as fp, Revert, U256,
};

/// The arguments of one vector, by Solidity name.
type In = BTreeMap<String, Value>;
/// What an answerer returns: the outputs by Solidity name, or why it did not answer.
type Answer = Result<Out, Fail>;

/// An output: a decimal string, a boolean, or a struct of them.
#[derive(Clone, Debug, PartialEq, Eq)]
enum OutVal {
    Str(String),
    Bool(bool),
    Obj(Out),
}
type Out = BTreeMap<String, OutVal>;

/// A call that did not return: the port's revert, or a vector the harness cannot read (a defect,
/// never an answer).
#[derive(Debug)]
enum Fail {
    Revert(Revert),
    Harness(String),
}

impl From<Revert> for Fail {
    fn from(r: Revert) -> Self {
        Self::Revert(r)
    }
}

type UnitFn = fn(&In) -> Answer;

/// A decimal string, its sign kept, as the EVM word (two's complement when negative).
fn word_of(v: &Value) -> Result<U256, Fail> {
    let s = v
        .as_str()
        .ok_or_else(|| Fail::Harness(format!("not a decimal string: {v:?}")))?;
    let (neg, digits) = s
        .strip_prefix('-')
        .map_or((false, s), |d| (true, d));
    let w = U256::from_str_radix(digits, 10)
        .map_err(|e| Fail::Harness(format!("not a uint256: {s:?}: {e}")))?;
    Ok(if neg { w.wrapping_neg() } else { w })
}

fn w(m: &In, k: &str) -> Result<U256, Fail> {
    word_of(
        m.get(k)
            .ok_or_else(|| Fail::Harness(format!("missing input {k}")))?,
    )
}

fn flag(m: &In, k: &str) -> Result<bool, Fail> {
    m.get(k)
        .and_then(Value::as_bool)
        .ok_or_else(|| Fail::Harness(format!("input {k}: not a boolean")))
}

fn u8_of(m: &In, k: &str) -> Result<u8, Fail> {
    let v = w(m, k)?;
    u8::try_from(v).map_err(|_| Fail::Harness(format!("coin index {k} past uint8: {v}")))
}

fn u64_of(m: &In, k: &str) -> Result<u64, Fail> {
    let v = w(m, k)?;
    u64::try_from(v).map_err(|_| Fail::Harness(format!("{k} past uint64: {v}")))
}

fn obj(m: &In, k: &str) -> Result<In, Fail> {
    m.get(k)
        .and_then(Value::as_object)
        .cloned()
        .ok_or_else(|| Fail::Harness(format!("input {k}: not an object")))
}

fn state_of(o: &In) -> Result<State, Fail> {
    Ok(State {
        ann: w(o, "ann")?,
        gamma: w(o, "gamma")?,
        price_scale: w(o, "priceScale")?,
        d: w(o, "d")?,
        precision0: w(o, "precision0")?,
        precision1: w(o, "precision1")?,
        reserve0: w(o, "reserve0")?,
        reserve1: w(o, "reserve1")?,
    })
}

fn bracket_of(o: &In) -> Result<Bracket, Fail> {
    Ok(Bracket {
        lo: w(o, "lo")?,
        hi: w(o, "hi")?,
        p_lo: w(o, "pLo")?,
        p_hi: w(o, "pHi")?,
        f_lo: w(o, "fLo")?,
        f_hi: w(o, "fHi")?,
        side: u64_of(o, "side")?,
        y_lo: w(o, "yLo")?,
        y_hi: w(o, "yHi")?,
    })
}

fn ramp_of(o: &In) -> Result<Ramp, Fail> {
    Ok(Ramp {
        initial_ann: u64_of(o, "initialAnn")?,
        initial_gamma: u64_of(o, "initialGamma")?,
        initial_time: u64_of(o, "initialAGammaTime")?,
        future_ann: u64_of(o, "futureAnn")?,
        future_gamma: u64_of(o, "futureGamma")?,
        future_time: u64_of(o, "futureAGammaTime")?,
    })
}

fn d(v: U256) -> OutVal {
    OutVal::Str(v.to_string())
}

/// An int256 word as a signed decimal.
fn signed(v: U256) -> OutVal {
    if v.bit(255) {
        OutVal::Str(format!("-{}", v.wrapping_neg()))
    } else {
        OutVal::Str(v.to_string())
    }
}

fn b(v: bool) -> OutVal {
    OutVal::Bool(v)
}

fn out<const N: usize>(pairs: [(&str, OutVal); N]) -> Answer {
    Ok(pairs
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect())
}

fn state_out(s: &State) -> OutVal {
    OutVal::Obj(
        [
            ("ann", d(s.ann)),
            ("gamma", d(s.gamma)),
            ("priceScale", d(s.price_scale)),
            ("d", d(s.d)),
            ("precision0", d(s.precision0)),
            ("precision1", d(s.precision1)),
            ("reserve0", d(s.reserve0)),
            ("reserve1", d(s.reserve1)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect(),
    )
}

fn bracket_out(x: &Bracket) -> OutVal {
    OutVal::Obj(
        [
            ("lo", d(x.lo)),
            ("hi", d(x.hi)),
            ("pLo", d(x.p_lo)),
            ("pHi", d(x.p_hi)),
            ("fLo", d(x.f_lo)),
            ("fHi", d(x.f_hi)),
            ("side", OutVal::Str(x.side.to_string())),
            ("yLo", d(x.y_lo)),
            ("yHi", d(x.y_hi)),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v))
        .collect(),
    )
}

fn checkpoint_of(o: &In) -> Result<Checkpoint, Fail> {
    Ok(Checkpoint {
        d: w(o, "invariantD")?,
        ann: u64_of(o, "invariantDAnn")?,
        gamma: u64_of(o, "invariantDGamma")?,
    })
}

/// The answerers, by `Library/file stem`.
fn answerers() -> BTreeMap<&'static str, UnitFn> {
    let mut m: BTreeMap<&'static str, UnitFn> = BTreeMap::new();
    // FixedPointMathLib
    m.insert("FixedPointMathLib/fullMulDiv", |i| {
        out([("z", d(fp::full_mul_div(w(i, "x")?, w(i, "y")?, w(i, "d")?)?))])
    });
    m.insert("FixedPointMathLib/fullMulDivUp", |i| {
        out([("z", d(fp::full_mul_div_up(w(i, "x")?, w(i, "y")?, w(i, "d")?)?))])
    });
    m.insert("FixedPointMathLib/mulDiv", |i| {
        out([("z", d(fp::mul_div(w(i, "x")?, w(i, "y")?, w(i, "d")?)?))])
    });
    m.insert("FixedPointMathLib/mulDivUp", |i| {
        out([("z", d(fp::mul_div_up(w(i, "x")?, w(i, "y")?, w(i, "d")?)?))])
    });
    m.insert("FixedPointMathLib/divUp", |i| out([("z", d(fp::div_up(w(i, "x")?, w(i, "d")?)?))]));
    m.insert("FixedPointMathLib/zeroFloorSub", |i| {
        out([("z", d(fp::zero_floor_sub(w(i, "x")?, w(i, "y")?)))])
    });
    m.insert("FixedPointMathLib/saturatingSub", |i| {
        out([("z", d(fp::saturating_sub(w(i, "x")?, w(i, "y")?)))])
    });
    m.insert("FixedPointMathLib/saturatingAdd", |i| {
        out([("z", d(fp::saturating_add(w(i, "x")?, w(i, "y")?)))])
    });
    m.insert("FixedPointMathLib/saturatingMul", |i| {
        out([("z", d(fp::saturating_mul(w(i, "x")?, w(i, "y")?)))])
    });
    m.insert("FixedPointMathLib/dist", |i| out([("z", d(fp::dist(w(i, "x")?, w(i, "y")?)))]));
    m.insert("FixedPointMathLib/min", |i| out([("z", d(fp::min(w(i, "x")?, w(i, "y")?)))]));
    m.insert("FixedPointMathLib/max", |i| out([("z", d(fp::max(w(i, "x")?, w(i, "y")?)))]));
    m.insert("FixedPointMathLib/distInt256", |i| {
        out([("z", d(fp::sdist(w(i, "x")?, w(i, "y")?)))])
    });
    m.insert("FixedPointMathLib/minInt256", |i| {
        out([("z", signed(fp::smin(w(i, "x")?, w(i, "y")?)))])
    });
    m.insert("FixedPointMathLib/maxInt256", |i| {
        out([("z", signed(fp::smax(w(i, "x")?, w(i, "y")?)))])
    });
    m.insert("FixedPointMathLib/sqrt", |i| out([("z", d(fp::sqrt(w(i, "x")?)))]));
    m.insert("FixedPointMathLib/cbrt", |i| out([("z", d(fp::cbrt(w(i, "x")?)))]));
    m.insert("FixedPointMathLib/sqrtWad", |i| out([("z", d(fp::sqrt_wad(w(i, "x")?)))]));
    m.insert("FixedPointMathLib/cbrtWad", |i| out([("z", d(fp::cbrt_wad(w(i, "x")?)))]));
    m.insert("FixedPointMathLib/log2", |i| out([("r", d(fp::log2(w(i, "x")?)))]));
    m.insert("FixedPointMathLib/expWad", |i| out([("r", signed(fp::exp_wad(w(i, "x")?)?))]));
    m.insert("FixedPointMathLib/lnWad", |i| out([("r", signed(fp::ln_wad(w(i, "x")?)?))]));
    // SafeCastLib
    m.insert("SafeCastLib/toUint128", |i| out([("result", d(fp::to_uint128(w(i, "x")?)?))]));
    m.insert("SafeCastLib/toUint64", |i| {
        out([("result", OutVal::Str(fp::to_uint64(w(i, "x")?)?.to_string()))])
    });
    m.insert("SafeCastLib/toUint40", |i| {
        out([("result", OutVal::Str(fp::to_uint40(w(i, "x")?)?.to_string()))])
    });
    m.insert("SafeCastLib/toUint24", |i| {
        out([("result", OutVal::Str(fp::to_uint24(w(i, "x")?)?.to_string()))])
    });
    m.insert("SafeCastLib/toUint16", |i| {
        out([("result", OutVal::Str(fp::to_uint16(w(i, "x")?)?.to_string()))])
    });
    m.insert("SafeCastLib/toInt256", |i| out([("result", signed(fp::to_int256(w(i, "x")?)?))]));
    m.insert("SafeCastLib/toInt128", |i| out([("result", signed(fp::to_int128(w(i, "x")?)?))]));
    m.insert("SafeCastLib/toUint256", |i| out([("result", d(fp::to_uint256(w(i, "x")?)?))]));
    // MathUtils
    m.insert("MathUtils/fullMulDiv", |i| {
        out([("z", d(fp::math_full_mul_div(w(i, "x")?, w(i, "y")?, w(i, "d")?)?))])
    });
    m.insert("MathUtils/mulDivChecked", |i| {
        out([("z", d(fp::mul_div_checked(w(i, "x")?, w(i, "y")?, w(i, "d")?)?))])
    });
    m.insert("MathUtils/mulDivUnchecked", |i| {
        out([("z", d(fp::mul_div_unchecked(w(i, "x")?, w(i, "y")?, w(i, "d")?)?))])
    });
    m.insert("MathUtils/rawSub", |i| out([("z", d(fp::raw_sub128(w(i, "x")?, w(i, "y")?)))]));
    // CryptoSwapMath: D
    m.insert("CryptoSwapMath/_getD", |i| {
        out([("d", d(curve::get_d(w(i, "ann")?, w(i, "gamma")?, w(i, "x0")?, w(i, "x1")?)?))])
    });
    m.insert("CryptoSwapMath/_tryGetD", |i| {
        let (v, ok) = curve::try_get_d(w(i, "ann")?, w(i, "gamma")?, w(i, "x0")?, w(i, "x1")?)?;
        out([("d", d(v)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_tryGetDSeeded", |i| {
        let (v, ok) = curve::try_get_d_seeded(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "x0")?,
            w(i, "x1")?,
            w(i, "dSeed")?,
        )?;
        out([("d", d(v)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_tryGetDVerified", |i| {
        let (v, ok) = curve::try_get_d_verified(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "x0")?,
            w(i, "x1")?,
            w(i, "dCandidate")?,
        )?;
        out([("d", d(v)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_dWithin", |i| {
        let within = curve::d_within(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "x0")?,
            w(i, "x1")?,
            w(i, "d")?,
            w(i, "below")?,
            w(i, "above")?,
        )?;
        out([("within", b(within))])
    });
    m.insert("CryptoSwapMath/_yWithin", |i| {
        let within = curve::y_within(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "x")?,
            w(i, "d")?,
            w(i, "y")?,
            w(i, "below")?,
            w(i, "above")?,
        )?;
        out([("within", b(within))])
    });
    m.insert("CryptoSwapMath/_rootK", |i| {
        out([("k", OutVal::Str(curve::root_k(w(i, "bound")?)?.to_string()))])
    });
    m.insert("CryptoSwapMath/_rootResidual", |i| {
        let r = curve::root_residual(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "x0")?,
            w(i, "x1")?,
            w(i, "d")?,
            flag(i, "up")?,
            u64_of(i, "k")?,
        );
        out([("r", signed(r))])
    });
    // CryptoSwapMath: y
    m.insert("CryptoSwapMath/_getY", |i| {
        out([("y", d(curve::get_y(w(i, "ann")?, w(i, "gamma")?, w(i, "x")?, w(i, "d")?)?))])
    });
    m.insert("CryptoSwapMath/_tryGetY", |i| {
        let (y, ok) = curve::try_get_y(w(i, "ann")?, w(i, "gamma")?, w(i, "x")?, w(i, "d")?)?;
        out([("y", d(y)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_getYSeeded", |i| {
        out([(
            "y",
            d(curve::get_y_seeded(
                w(i, "ann")?,
                w(i, "gamma")?,
                w(i, "x")?,
                w(i, "d")?,
                w(i, "ySeed")?,
            )?),
        )])
    });
    m.insert("CryptoSwapMath/_tryGetYSeeded", |i| {
        let (y, ok) = curve::try_get_y_seeded(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "x")?,
            w(i, "d")?,
            w(i, "ySeed")?,
        )?;
        out([("y", d(y)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/getYAnalytic", |i| {
        out([(
            "y",
            d(curve::get_y_analytic(w(i, "ann")?, w(i, "gamma")?, w(i, "x")?, w(i, "d")?)?),
        )])
    });
    m.insert("CryptoSwapMath/tryGetYAnalytic", |i| {
        let (y, ok) =
            curve::try_get_y_analytic(w(i, "ann")?, w(i, "gamma")?, w(i, "x")?, w(i, "d")?)?;
        out([("y", d(y)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_cardanoYSeed", |i| {
        out([(
            "ySeed",
            d(curve::cardano_y_seed(w(i, "ann")?, w(i, "gamma")?, w(i, "x")?, w(i, "d")?)?),
        )])
    });
    m.insert("CryptoSwapMath/_limMul", |i| out([("limMul", d(curve::lim_mul(w(i, "gamma")?)?))]));
    // CryptoSwapMath: prices and fees
    m.insert("CryptoSwapMath/_getP", |i| {
        out([(
            "p",
            d(curve::get_p(w(i, "ann")?, w(i, "gamma")?, w(i, "x0")?, w(i, "x1")?, w(i, "d")?)?),
        )])
    });
    m.insert("CryptoSwapMath/_getPUnit", |i| {
        out([(
            "p",
            d(curve::get_p_unit(
                w(i, "gamma")?,
                w(i, "nnag2")?,
                w(i, "k0")?,
                w(i, "u0")?,
                w(i, "u1")?,
            )?),
        )])
    });
    m.insert("CryptoSwapMath/_getXcp", |i| {
        out([("xcp", d(curve::get_xcp(w(i, "d")?, w(i, "priceScale")?)?))])
    });
    m.insert("CryptoSwapMath/_getFeeRate", |i| {
        let f = curve::get_fee_rate(
            w(i, "midFeePips")?,
            w(i, "outFeePips")?,
            w(i, "feeGamma")?,
            w(i, "x0")?,
            w(i, "x1")?,
        )?;
        out([("feePips", d(f))])
    });
    m.insert("CryptoSwapMath/_getDynamicFeePips", |i| {
        let st = state_of(&obj(i, "st")?)?;
        let f = curve::get_dynamic_fee_pips(
            &st,
            u8_of(i, "i")?,
            w(i, "dx")?,
            w(i, "midFeePips")?,
            w(i, "outFeePips")?,
            w(i, "feeGamma")?,
        )?;
        out([("feePips", d(f))])
    });
    // CryptoSwapMath: legs
    m.insert("CryptoSwapMath/_trySolveReserveD", |i| {
        let (v, ok) = curve::try_solve_reserve_d(&state_of(&obj(i, "st")?)?)?;
        out([("d", d(v)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_getDy", |i| {
        out([(
            "dy",
            d(curve::get_dy(
                &state_of(&obj(i, "st")?)?,
                u8_of(i, "i")?,
                u8_of(i, "j")?,
                w(i, "dx")?,
            )?),
        )])
    });
    m.insert("CryptoSwapMath/tryGetDy", |i| {
        let (dy, ok) = curve::try_get_dy(
            &state_of(&obj(i, "st")?)?,
            u8_of(i, "i")?,
            u8_of(i, "j")?,
            w(i, "dx")?,
        )?;
        out([("dy", d(dy)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/tryGetDyOn", |i| {
        let st = state_of(&obj(i, "st")?)?;
        let (dy, ok) = curve::try_get_dy_on(
            &st,
            u8_of(i, "i")?,
            u8_of(i, "j")?,
            w(i, "dx")?,
            w(i, "reserveD")?,
        )?;
        out([("dy", d(dy)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_tryDyAtY", |i| {
        let st = state_of(&obj(i, "st")?)?;
        let (dy, ok) =
            curve::try_dy_at_y(&st, u8_of(i, "i")?, u8_of(i, "j")?, w(i, "dx")?, w(i, "y")?)?;
        out([("dy", d(dy)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/tryGetDx", |i| {
        let st = state_of(&obj(i, "st")?)?;
        let (dx, ok) =
            curve::try_get_dx(&st, u8_of(i, "i")?, u8_of(i, "j")?, w(i, "dy")?, w(i, "dxMin")?)?;
        out([("dx", d(dx)), ("ok", b(ok))])
    });
    m.insert("CryptoSwapMath/_getDx", |i| {
        out([(
            "dx",
            d(curve::get_dx(
                &state_of(&obj(i, "st")?)?,
                u8_of(i, "i")?,
                u8_of(i, "j")?,
                w(i, "dy")?,
            )?),
        )])
    });
    // UniPoolPairEffectiveState
    m.insert("UniPoolPairEffectiveState/bracket", |i| {
        out([("b", bracket_out(&curve::bracket(w(i, "ann")?, w(i, "gamma")?, w(i, "d")?)?))])
    });
    m.insert("UniPoolPairEffectiveState/bracketLo", |i| {
        let (lo, y_lo, p_lo) = curve::bracket_lo(w(i, "ann")?, w(i, "gamma")?, w(i, "d")?)?;
        out([("lo", d(lo)), ("yLo", d(y_lo)), ("pLo", d(p_lo))])
    });
    m.insert("UniPoolPairEffectiveState/bracketHi", |i| {
        let (hi, y_hi, p_hi) = curve::bracket_hi(w(i, "ann")?, w(i, "gamma")?, w(i, "d")?)?;
        out([("hi", d(hi)), ("yHi", d(y_hi)), ("pHi", d(p_hi))])
    });
    m.insert("UniPoolPairEffectiveState/_canonicalBracket", |i| {
        let (lo, hi, p_lo, p_hi) =
            curve::canonical_bracket(w(i, "ann")?, w(i, "gamma")?, w(i, "d")?)?;
        out([("lo", d(lo)), ("hi", d(hi)), ("pLo", d(p_lo)), ("pHi", d(p_hi))])
    });
    m.insert("UniPoolPairEffectiveState/_bracketFloor", |i| {
        out([("floor", d(curve::bracket_floor(w(i, "gamma")?, w(i, "d")?)?))])
    });
    m.insert("UniPoolPairEffectiveState/solvePositioning", |i| {
        let bk = bracket_of(&obj(i, "b")?)?;
        out([(
            "b",
            bracket_out(&curve::solve_positioning(
                w(i, "ann")?,
                w(i, "gamma")?,
                w(i, "d")?,
                w(i, "targetP")?,
                bk,
            )?),
        )])
    });
    m.insert("UniPoolPairEffectiveState/tryFastReconstruct", |i| {
        let (ok, x0, x1, p) = curve::try_fast_reconstruct(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "d")?,
            w(i, "targetP")?,
            flag(i, "favorCredit")?,
            w(i, "uWarm")?,
        )?;
        out([("ok", b(ok)), ("x0", d(x0)), ("x1", d(x1)), ("p", d(p))])
    });
    m.insert("UniPoolPairEffectiveState/canonicalPoint", |i| {
        let (ok, x0, x1) = curve::canonical_point(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "d")?,
            w(i, "targetP")?,
            flag(i, "favorCredit")?,
            w(i, "xGuess")?,
        )?;
        out([("ok", b(ok)), ("x0", d(x0)), ("x1", d(x1))])
    });
    m.insert("UniPoolPairEffectiveState/tryFastCanonical", |i| {
        let (ok, x0, x1) = curve::try_fast_canonical(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "d")?,
            w(i, "targetP")?,
            flag(i, "favorCredit")?,
            w(i, "uWarm")?,
        )?;
        out([("ok", b(ok)), ("x0", d(x0)), ("x1", d(x1))])
    });
    m.insert("UniPoolPairEffectiveState/_tryReconstructForCredit", |i| {
        let (ok, x0, x1) = curve::try_reconstruct_for_credit(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "d")?,
            w(i, "targetP")?,
        )?;
        out([("ok", b(ok)), ("x0", d(x0)), ("x1", d(x1))])
    });
    m.insert("UniPoolPairEffectiveState/_tryReconstructForDebt", |i| {
        let (ok, x0, x1) = curve::try_reconstruct_for_debt(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "d")?,
            w(i, "targetP")?,
        )?;
        out([("ok", b(ok)), ("x0", d(x0)), ("x1", d(x1))])
    });
    m.insert("UniPoolPairEffectiveState/_latticePrice", |i| {
        let (p, y, priced) =
            curve::lattice_price(w(i, "ann")?, w(i, "gamma")?, w(i, "d")?, w(i, "x0")?)?;
        out([("p", d(p)), ("y", d(y)), ("priced", b(priced))])
    });
    // UniPoolPairPriceEma
    m.insert("UniPoolPairPriceEma/executionBasis", |i| {
        let c = state_of(&obj(i, "curve")?)?;
        let st = curve::execution_basis(
            &c,
            flag(i, "isToken0Out")?,
            w(i, "priceBuy")?,
            w(i, "priceSell")?,
        )?;
        out([("curve", state_out(&st))])
    });
    m.insert("UniPoolPairPriceEma/executionBasisAtSolvedD", |i| {
        let c = state_of(&obj(i, "curve")?)?;
        let st = curve::execution_basis_at_solved_d(
            &c,
            flag(i, "isToken0Out")?,
            w(i, "priceBuy")?,
            w(i, "priceSell")?,
            w(i, "solvedD")?,
        )?;
        out([("curve", state_out(&st))])
    });
    m.insert("UniPoolPairPriceEma/_walkEndSpot", |i| {
        out([(
            "spot",
            d(curve::walk_end_spot(&state_of(&obj(i, "curve")?)?, flag(i, "isToken0Out")?)?),
        )])
    });
    m.insert("UniPoolPairPriceEma/_spotFromGetP", |i| {
        out([(
            "spot",
            d(curve::spot_from_get_p(w(i, "getPWad")?, w(i, "priceScale")?, flag(i, "roundUp")?)?),
        )])
    });
    m.insert("UniPoolPairPriceEma/_executionPick", |i| {
        let p = curve::execution_pick(
            w(i, "getP")?,
            w(i, "priceScale")?,
            flag(i, "isToken0Out")?,
            w(i, "anchor")?,
        )?;
        out([("pick", d(p))])
    });
    m.insert("UniPoolPairPriceEma/_walkedAnchor", |i| {
        out([(
            "anchor",
            d(curve::walked_anchor(
                w(i, "anchor")?,
                w(i, "walkEnd")?,
                w(i, "spot")?,
                flag(i, "isToken0Out")?,
            )),
        )])
    });
    m.insert("UniPoolPairPriceEma/_solveDAndSpot", |i| {
        let (status, dd, spot) = curve::solve_d_and_spot(
            w(i, "ann")?,
            w(i, "gamma")?,
            w(i, "value0")?,
            w(i, "value1")?,
            U256::ZERO,
        )?;
        out([
            ("status", OutVal::Str((status as u8).to_string())),
            ("d", d(dd)),
            ("liveSpotWad", d(spot)),
        ])
    });
    // spotWadAndD (UniPoolPairPriceEma.sol:573) is a storage reader: its unit file (the pure
    // harness's ramp `r` and committed fields `c`, the cache a miss: the harness runs at an empty
    // address) is answered by the port's storage-bound function, on a state holding exactly those
    // fields, every other one zero
    m.insert("UniPoolPairPriceEma/spotWadAndD", |i| {
        let c = obj(i, "c")?;
        let r = ramp_of(&obj(i, "r")?)?;
        let ck = checkpoint_of(&c)?;
        let mut st = crate::evm::protocol::unipool_v3::pair::State::default();
        st.pair.initial_ann = r.initial_ann;
        st.pair.initial_gamma = r.initial_gamma;
        st.pair.initial_a_gamma_time = r.initial_time;
        st.pair.future_ann = r.future_ann;
        st.pair.future_gamma = r.future_gamma;
        st.pair.future_a_gamma_time = r.future_time;
        st.pair.invariant_d = ck.d;
        st.pair.invariant_d_ann = ck.ann;
        st.pair.invariant_d_gamma = ck.gamma;
        st.pair.precision0 = u64_of(&c, "precision0")?;
        st.pair.precision1 = u64_of(&c, "precision1")?;
        st.pair.price_scale = w(&c, "priceScale")?;
        for (k, side) in [("pricingReserve0", 0), ("pricingReserve1", 1)] {
            let v = w(&c, k)?;
            if v.bit_len() > 128 {
                return Err(Fail::Harness(format!("{k} past uint128: {v}")));
            }
            st.token[side].pricing_reserve = v;
        }
        let x = crate::evm::protocol::unipool_v3::pair::Call::new(
            &mut st,
            u64_of(i, "blockTimestamp")?,
            0,
        );
        let (spot, dd) = x.spot_wad_and_d(flag(i, "roundUp")?)?;
        out([("spot", d(spot)), ("d", d(dd))])
    });
    // UniPoolPairRamp
    m.insert("UniPoolPairRamp/_currentAGamma", |i| {
        let (ann, gamma) =
            curve::current_a_gamma(&ramp_of(&obj(i, "r")?)?, u64_of(i, "blockTimestamp")?)?;
        out([("ann", d(ann)), ("gamma", d(gamma))])
    });
    m.insert("UniPoolPairRamp/currentAGammaAndD", |i| {
        let c = obj(i, "c")?;
        let res = CommittedReserves {
            reserve0: w(&c, "pricingReserve0")?,
            reserve1: w(&c, "pricingReserve1")?,
            precision0: u64_of(&c, "precision0")?,
            precision1: u64_of(&c, "precision1")?,
            price_scale: w(&c, "priceScale")?,
        };
        let (ann, gamma, dd) = curve::current_a_gamma_and_d(
            &ramp_of(&obj(i, "r")?)?,
            u64_of(i, "blockTimestamp")?,
            &checkpoint_of(&c)?,
            &res,
        )?;
        out([("ann", d(ann)), ("gamma", d(gamma)), ("d", d(dd))])
    });
    m.insert("UniPoolPairRamp/_solvedCheckpoint", |i| {
        let ck = Checkpoint {
            d: w(i, "invariantD")?,
            ann: u64_of(i, "invariantDAnn")?,
            gamma: u64_of(i, "invariantDGamma")?,
        };
        out([("d", d(curve::solved_checkpoint(&ck, w(i, "ann")?, w(i, "gamma")?)))])
    });
    m
}

/// The libraries whose unit directories this harness answers whole.
const LIBRARIES: [&str; 7] = [
    "FixedPointMathLib",
    "SafeCastLib",
    "MathUtils",
    "CryptoSwapMath",
    "UniPoolPairEffectiveState",
    "UniPoolPairPriceEma",
    "UniPoolPairRamp",
];

/// The functions of those libraries whose vectors are not copied here: the band decay and the two
/// lending prices, which the whole swaps reach.
const ANSWERED_ELSEWHERE: [&str; 3] = [
    "UniPoolPairPriceEma/_calcDecayedPrice",
    "UniPoolPairPriceEma/_bandOnlyLendingPrice",
    "UniPoolPairPriceEma/_lendingPriceCore",
];

fn expected(v: &Value) -> OutVal {
    match v {
        Value::Bool(b) => OutVal::Bool(*b),
        Value::Object(o) => OutVal::Obj(
            o.iter()
                .map(|(k, x)| (k.clone(), expected(x)))
                .collect(),
        ),
        Value::String(s) => OutVal::Str(s.clone()),
        other => OutVal::Str(format!("{other:?}")),
    }
}

/// Runs one vector: `None` when the port answers exactly as the oracle did, else what differs.
fn answer(f: UnitFn, v: &UnitVector) -> Option<String> {
    let got = f(&v.input);
    match (&v.revert, got) {
        (_, Err(Fail::Harness(e))) => Some(format!("harness: {e}")),
        (Some(want), Err(Fail::Revert(r))) => {
            let data = format!("{:#x}", r.data());
            (r.name() != want.name || data != want.data).then(|| {
                format!("want revert {} {}, got {} {data}", want.name, want.data, r.name())
            })
        }
        (Some(want), Ok(out)) => Some(format!("want revert {}, got {out:?}", want.name)),
        (None, Err(Fail::Revert(r))) => Some(format!("want {:?}, got revert {r}", v.out)),
        (None, Ok(out)) => {
            let want: Out = v
                .out
                .iter()
                .flatten()
                .map(|(k, x)| (k.clone(), expected(x)))
                .collect();
            (out != want).then(|| format!("want {want:?}, got {out:?}"))
        }
    }
}

fn unit_root() -> PathBuf {
    super::cases::dir()
        .join(crate::evm::protocol::unipool_v3::pair::IMPLEMENTATION)
        .join("unit")
}

fn json_files(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .is_some_and(|x| x == "json")
                })
                .collect()
        })
        .unwrap_or_default();
    out.sort();
    out
}

/// Every vector of every unit file of the curve and fixed-point libraries, answered exactly.
#[test]
fn unit_vectors() {
    let fns = answerers();
    let mut seen = std::collections::BTreeSet::new();
    let mut failures = Vec::new();
    let (mut files, mut vectors, mut reverts) = (0usize, 0usize, 0usize);
    for lib in LIBRARIES {
        let paths = json_files(&unit_root().join(lib));
        assert!(!paths.is_empty(), "no unit file under {lib}");
        for path in paths {
            let stem = format!(
                "{lib}/{}",
                path.file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default()
            );
            if ANSWERED_ELSEWHERE.contains(&stem.as_str()) {
                continue;
            }
            let Some((key, f)) = fns.get_key_value(stem.as_str()) else {
                failures.push(format!("{stem}: no answerer for this unit file"));
                continue;
            };
            seen.insert(*key);
            let file = load_unit(&path).unwrap_or_else(|e| panic!("{e}"));
            files += 1;
            let mut fails = 0;
            for (i, v) in file.vectors.iter().enumerate() {
                vectors += 1;
                reverts += usize::from(v.revert.is_some());
                if let Some(msg) = answer(*f, v) {
                    fails += 1;
                    if fails <= 5 {
                        failures.push(format!(
                            "{stem} vector {i} ({}): {msg}",
                            v.note.as_deref().unwrap_or("")
                        ));
                    }
                }
            }
            if fails > 0 {
                failures.push(format!("{stem}: {fails} of {} vectors differ", file.vectors.len()));
            }
        }
    }
    for stem in fns.keys() {
        if !seen.contains(stem) {
            failures.push(format!("{stem}: answerer without a unit file"));
        }
    }
    println!(
        "{files} unit files, {vectors} vectors ({reverts} reverts) answered; {} failures",
        failures.len()
    );
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The harness refuses wrong answers: on real vectors of real files (an output, a struct output, a
/// revert), each answer altered alone (an output one wei off, a key missing, an extra key, a
/// boolean flipped, a struct field off, another revert, other revert data, an output where the
/// chain reverted, a revert where it answered) is reported as a mismatch, and the vectors
/// themselves are accepted.
#[test]
fn harness_refuses_wrong_answers() {
    let fns = answerers();
    let pick = |stem: &str, revert: bool| -> (UnitFn, UnitVector) {
        let (lib, name) = stem.split_once('/').expect("a stem");
        let file = load_unit(
            unit_root()
                .join(lib)
                .join(format!("{name}.json")),
        )
        .expect("the unit file");
        let v = file
            .vectors
            .into_iter()
            .find(|v| v.revert.is_some() == revert)
            .expect("a vector of that kind");
        (*fns.get(stem).expect("an answerer"), v)
    };
    let mut refused = 0;
    let mut check = |f: UnitFn, v: &UnitVector, what: &str| {
        assert!(answer(f, v).is_some(), "{what}: the harness accepted a wrong answer");
        refused += 1;
    };

    // an output with two returns: tryGetDy (dy, ok)
    let (f, v) = pick("CryptoSwapMath/tryGetDy", false);
    assert_eq!(answer(f, &v), None, "the vector itself");
    let outv = v.out.clone().expect("out");
    let mut x = v.clone();
    let dy = outv
        .get("dy")
        .and_then(Value::as_str)
        .expect("dy")
        .parse::<u128>()
        .expect("a small dy");
    x.out
        .as_mut()
        .expect("out")
        .insert("dy".into(), Value::String((dy + 1).to_string()));
    check(f, &x, "dy one wei over");
    let mut x = v.clone();
    x.out
        .as_mut()
        .expect("out")
        .insert("dy".into(), Value::String(dy.saturating_sub(1).to_string()));
    if dy > 0 {
        check(f, &x, "dy one wei under");
    }
    let mut x = v.clone();
    x.out
        .as_mut()
        .expect("out")
        .remove("ok");
    check(f, &x, "a return missing");
    let mut x = v.clone();
    x.out
        .as_mut()
        .expect("out")
        .insert("extra".into(), Value::String("0".into()));
    check(f, &x, "an extra return");
    let mut x = v.clone();
    let ok = outv
        .get("ok")
        .and_then(Value::as_bool)
        .expect("ok");
    x.out
        .as_mut()
        .expect("out")
        .insert("ok".into(), Value::Bool(!ok));
    check(f, &x, "a flag flipped");
    let mut x = v.clone();
    x.out = None;
    x.revert = Some(super::cases::RevertData {
        name: "CryptoSwapInvalidInput".into(),
        selector: "0x06add2ea".into(),
        data: "0x06add2ea".into(),
    });
    check(f, &x, "a revert where it answered");

    // a struct output: executionBasis (curve)
    let (f, v) = pick("UniPoolPairPriceEma/executionBasis", false);
    assert_eq!(answer(f, &v), None, "the vector itself");
    let mut x = v.clone();
    if let Some(Value::Object(c)) = x
        .out
        .as_mut()
        .expect("out")
        .get_mut("curve")
    {
        let r0 = c
            .get("reserve0")
            .and_then(Value::as_str)
            .expect("reserve0")
            .to_owned();
        let bumped = U256::from_str_radix(&r0, 10)
            .expect("reserve0")
            .wrapping_add(U256::ONE);
        c.insert("reserve0".into(), Value::String(bumped.to_string()));
    }
    check(f, &x, "a struct field one wei off");

    // a revert: getYAnalytic
    let (f, v) = pick("CryptoSwapMath/getYAnalytic", true);
    assert_eq!(answer(f, &v), None, "the vector itself");
    let rev = v.revert.clone().expect("revert");
    let mut x = v.clone();
    x.revert =
        Some(super::cases::RevertData { name: "CryptoSwapConvergence".into(), ..rev.clone() });
    check(f, &x, "another revert's name");
    let mut x = v.clone();
    x.revert = Some(super::cases::RevertData { data: format!("{}00", rev.data), ..rev.clone() });
    check(f, &x, "other revert data");
    let mut x = v.clone();
    x.revert = None;
    x.out = Some(
        [("y".to_owned(), Value::String("0".into()))]
            .into_iter()
            .collect(),
    );
    check(f, &x, "an output where the chain reverted");

    // a Panic's code is part of its data: Panic(0x11) is not Panic(0x12)
    let (f, v) = pick("SafeCastLib/toUint128", true);
    let mut x = v.clone();
    x.revert = Some(super::cases::RevertData {
        name: "Panic".into(),
        selector: "0x4e487b71".into(),
        data: "0x4e487b710000000000000000000000000000000000000000000000000000000000000011".into(),
    });
    check(f, &x, "a Panic for an Overflow");
    let (f, v) = pick("CryptoSwapMath/_getXcp", true);
    if v.revert
        .as_ref()
        .is_some_and(|r| r.name == "Panic")
    {
        let mut x = v.clone();
        let rev = x.revert.clone().expect("revert");
        let other = if rev.data.ends_with("11") { "12" } else { "11" };
        x.revert = Some(super::cases::RevertData {
            data: format!("{}{other}", &rev.data[..rev.data.len() - 2]),
            ..rev
        });
        check(f, &x, "another Panic code");
    }
    println!("{refused} wrong answers refused");
}
