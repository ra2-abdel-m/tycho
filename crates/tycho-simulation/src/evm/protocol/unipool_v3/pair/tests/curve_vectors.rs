// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! Curve vectors each answered by the contract's `CryptoSwapMath`, re-asserted on the port:
//!
//! - a curve at ann 4e6, gamma 1e16, precision 1, and its `getDy` outputs, from a UniPool V3 pair's
//!   quoter;
//! - `_tryGetD` vectors, from a forge test calling the library;
//! - low-scale `tryGetDx` vectors, from the deployed library on Ethereum by `eth_call`.
//!
//! The unit vectors (`unit_vectors`) check the same functions; these are a first, independent
//! check.

use crate::evm::protocol::unipool_v3::pair::{
    curve::{self, State},
    U256,
};

fn n(s: &str) -> U256 {
    U256::from_str_radix(s, 10).expect("a decimal")
}

fn sample_curve() -> State {
    State {
        ann: n("4000000"),
        gamma: n("10000000000000000"),
        price_scale: n("1002000000000000000"),
        d: n("200903992401470486957793"),
        precision0: n("1"),
        precision1: n("1"),
        reserve0: n("109078677754618215430509"),
        reserve1: n("91652942626146725533271"),
    }
}

#[test]
fn curve_vectors_sample_curve() {
    let st = sample_curve();
    let (d, ok) = curve::try_solve_reserve_d(&st).expect("solves");
    assert!(ok && d == st.d, "trySolveReserveD = ({d}, {ok}), want ({}, true)", st.d);
    let (x0, x1) = curve::value_balances(&st).expect("value balances");
    let p = curve::get_p(st.ann, st.gamma, x0, x1, st.d).expect("get_p");
    assert_eq!(
        curve::spot_from_get_p(p, st.price_scale, false).expect("spot"),
        n("1006650334488063309")
    );
    for (i, j, dx, dy) in [
        (0u8, 1u8, "1000000000000000000", "993392763165960203"),
        (0, 1, "1000000000000000000000", "992466956446451433954"),
        (0, 1, "25000000000000000000000", "22115522608751586657972"),
        (1, 0, "1000000000000000000", "1006649480736478694"),
        (1, 0, "1000000000000000000000", "1005879820895319031423"),
        (1, 0, "25000000000000000000000", "24903979103180870668551"),
    ] {
        let got = curve::get_dy(&st, i, j, n(dx)).expect("get_dy");
        assert_eq!(got, n(dy), "getDy({i}→{j}, {dx})");
        // the exact-out search inverts it to the wei: its answer reaches dy, one wei less falls
        // short
        let (dx_ans, ok) = curve::try_get_dx(&st, i, j, n(dy), U256::ZERO).expect("try_get_dx");
        assert!(ok, "tryGetDx({dy}) refused");
        let reach = curve::get_dy(&st, i, j, dx_ans).expect("reach");
        let short = curve::get_dy(&st, i, j, dx_ans - U256::ONE).expect("short");
        assert!(
            reach >= n(dy) && short < n(dy),
            "tryGetDx({dy}) = {dx_ans}: reaches {reach}, one less gives {short}"
        );
    }
    // a floor above the answer is the answer; an output the reserve cannot supply is refused
    let floor = n("2000000000000000000");
    assert_eq!(
        curve::try_get_dx(&st, 1, 0, n("1006649480736478694"), floor).expect("floor"),
        (floor, true)
    );
    assert_eq!(
        curve::try_get_dx(&st, 1, 0, st.reserve0, U256::ZERO).expect("reserve0"),
        (U256::ZERO, false)
    );
}

#[test]
fn curve_vectors_try_get_d() {
    for (ann, gamma, x0, x1, value, ok) in [
        (
            "40000000",
            "20000000000000000",
            "1000000000000000000000000",
            "5000000000000000000000",
            "333540847732088340328553",
            true,
        ),
        (
            "400000000",
            "20000000000000000",
            "1000000000000000000000000",
            "5000000000000000000000",
            "553506675081625515571248",
            true,
        ),
        (
            "40000000",
            "50000000000000000",
            "1000000000000000000000000",
            "5000000000000000000000",
            "0",
            false,
        ),
        (
            "400000000",
            "50000000000000000",
            "1000000000000000000000000",
            "50000000000000000000000",
            "1018647432201934526130192",
            true,
        ),
        (
            "400000000",
            "200000000000000000",
            "1000000000000000000000000",
            "100000000000000000000000",
            "1098953162536134302535213",
            true,
        ),
        (
            "400000000",
            "200000000000000000",
            "1000000000000000000000000",
            "50000000000000000000000",
            "0",
            false,
        ),
        (
            "400000000",
            "200000000000000000",
            "60000000000000000",
            "30000000000000000",
            "89999319600989119",
            false,
        ),
        (
            "400000000",
            "200000000000000000",
            "1000000000000000",
            "300000000000000",
            "1299920427802509",
            false,
        ),
        ("213172075", "144467139459463024", "281472829236712", "79226349137", "0", false),
    ] {
        let got = curve::try_get_d(n(ann), n(gamma), n(x0), n(x1)).expect("try_get_d");
        assert_eq!(got, (n(value), ok), "tryGetD({ann}, {gamma}, {x0}, {x1})");
    }
}

#[test]
fn curve_vectors_low_scale_try_get_dx() {
    let st =
        |ann: &str, gamma: &str, ps: &str, d: &str, p0: &str, p1: &str, r0: &str, r1: &str| State {
            ann: n(ann),
            gamma: n(gamma),
            price_scale: n(ps),
            d: n(d),
            precision0: n(p0),
            precision1: n(p1),
            reserve0: n(r0),
            reserve1: n(r1),
        };
    for (i, (s, dy, dx)) in [
        (
            st(
                "4000",
                "10000000000",
                "20000",
                "34641047834800890721523",
                "1000000000000",
                "1",
                "10000000000",
                "1500000000000000006424300000000000000",
            ),
            "9990032",
            "1499999881379964753800000000000000",
        ),
        (
            st(
                "4000",
                "10000000000",
                "1000000",
                "34641047834800890721523",
                "1000000000000",
                "1",
                "10000000000",
                "30000000000000000128486000000000000",
            ),
            "9990032",
            "29999997627599295076000000000000",
        ),
        (
            st(
                "4000000",
                "10000000000000000",
                "20000",
                "37173983299035921774692",
                "1",
                "1",
                "10000000000000000007919",
                "1500000000000000006424300000000000000",
            ),
            "13024716905983",
            "1499999999625000000000000000",
        ),
        (
            st(
                "400000000",
                "200000000000000000",
                "20000",
                "39998313614376216634360",
                "1",
                "1",
                "10000000000000000007919",
                "1500000000000000006424300000000000000",
            ),
            "29975117929261105560",
            "1500000000000000013850000000000000",
        ),
        (
            st(
                "400000000",
                "200000000000000000",
                "20000",
                "39998313614376216634360",
                "1",
                "1",
                "10000000000000000007919",
                "1500000000000000006424300000000000000",
            ),
            "29975117929261105561",
            "1499999999999999985700000000000000",
        ),
        (
            st(
                "400000000",
                "200000000000000000",
                "1000000",
                "39998313614376216634360",
                "1",
                "1",
                "10000000000000000007919",
                "30000000000000000128486000000000000",
            ),
            "29975290961559",
            "29999999997527000000000000",
        ),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!(
            curve::try_get_dx(&s, 1, 0, n(dy), U256::ZERO).expect("try_get_dx"),
            (n(dx), true),
            "vector {i}"
        );
    }
}

/// The convention every caller relies on: the state and operands passed in come back unchanged
/// (here the types hold it: `&State` is shared, `U256` is `Copy`).
#[test]
fn inputs_are_read_only() {
    let st = State {
        ann: n("400000000"),
        gamma: n("100000000000000000"),
        price_scale: n("999077518424654568"),
        d: n("10459315437831300182765"),
        precision0: n("1000000000000"),
        precision1: n("1000000000000"),
        reserve0: n("5148676343"),
        reserve1: n("5315542648"),
    };
    let before = st;
    let (buy, sell, dx) = (n("1001074107729751938"), n("997077804906479564"), n("1000000000"));
    let _ = curve::execution_basis(&st, true, buy, sell);
    let _ = curve::execution_basis(&st, false, buy, sell);
    let _ = curve::try_get_dy(&st, 1, 0, dx);
    let _ = curve::try_get_dx(&st, 0, 1, dx, U256::ZERO);
    let _ = curve::get_dynamic_fee_pips(&st, 0, dx, dx, dx, dx);
    let _ = curve::walk_end_spot(&st, true);
    assert_eq!(st, before);
}
