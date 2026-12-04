//! The largest input `get_limits` reports, searched over the pair's acceptance.
//!
//! A swap of `amountIn` either quotes or the pair refuses it. The pair's acceptance is not
//! monotone in `amountIn`, on its own answers (`eth_call` of `swapWithHint`):
//!
//! - at the top: EV/WETH selling EV at Arbitrum block 529476092 accepts 29820195981163480216147,
//!   refuses the next three inputs and accepts the two after them (`UniPoolPairExcessiveSpread`),
//!   paying 2559081265624453 WETH at each accepted one;
//! - at the bottom: a pair can refuse an input between two it accepts
//!   (`UniPoolPairInsufficientSwapLiquidity` at 25 and 50 between 17 and 101).
//!
//! A bisection between an accepted and a refused input therefore ends at an edge, not always at
//! the largest accepted input. [`max_input`] returns an accepted input whose successor the pair
//! accepts too: one wei below the edge when the acceptance is monotone there, at most
//! [`RAGGED_WINDOW`] wei below it when the edge is ragged. It is never an input the pair refuses.

use num_bigint::BigUint;

/// How many inputs below an edge [`max_input`] looks for two consecutive accepted ones.
pub const RAGGED_WINDOW: u32 = 256;

/// The largest `amountIn` a `SwapParams` encodes (`uint128`).
pub fn max_amount_in() -> BigUint {
    (BigUint::from(1u8) << 128u32) - 1u8
}

/// An input the pair accepts, near the largest one, searched with `accepts` (`Ok(true)` when
/// the swap of that input quotes, `Ok(false)` when the pair refuses it; an `Err` stops the search):
///
/// 1. `2^128 - 1` if it is accepted;
/// 2. else halving from `2^128 - 1` to the first accepted input, and bisecting between it and the
///    refused input above it to an edge `e`: `e` accepted, `e + 1` refused;
/// 3. the largest `l` with `e - RAGGED_WINDOW <= l < e`, `l` and `l + 1` both accepted; `e` itself
///    when there is none.
///
/// `None` when the pair accepts none of the inputs halving reaches (`2^k - 1`, `k = 128..1`).
pub fn max_input<E>(
    mut accepts: impl FnMut(&BigUint) -> Result<bool, E>,
) -> Result<Option<BigUint>, E> {
    let mut refused = max_amount_in();
    if accepts(&refused)? {
        return Ok(Some(refused));
    }
    let mut accepted = &refused >> 1u32;
    loop {
        if accepted == BigUint::ZERO {
            return Ok(None);
        }
        if accepts(&accepted)? {
            break;
        }
        refused = accepted.clone();
        accepted >>= 1u32;
    }
    while &refused - &accepted > BigUint::from(1u8) {
        let mid: BigUint = (&accepted + &refused) >> 1u32;
        if accepts(&mid)? {
            accepted = mid;
        } else {
            refused = mid;
        }
    }
    let edge = accepted;
    // `above_accepted` is whether `candidate + 1` is accepted, as the edge is
    let mut above_accepted = true;
    let mut candidate = edge.clone();
    for _ in 0..RAGGED_WINDOW {
        if candidate == BigUint::ZERO {
            break;
        }
        candidate -= 1u8;
        let accepted_here = accepts(&candidate)?;
        if accepted_here && above_accepted {
            return Ok(Some(candidate));
        }
        above_accepted = accepted_here;
    }
    Ok(Some(edge))
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use super::*;

    fn search(accepts: impl Fn(&BigUint) -> bool) -> Option<BigUint> {
        max_input::<()>(|amount| Ok(accepts(amount))).unwrap()
    }

    /// Monotone acceptance: one wei below the largest accepted input, whose successor is it.
    #[test]
    fn test_monotone_acceptance_gives_one_wei_below_the_edge() {
        let edge = BigUint::from(1_000_000_007u64);
        let limit = search(|amount| amount <= &edge).unwrap();
        assert_eq!(limit, BigUint::from(1_000_000_006u64));
    }

    #[test]
    fn test_every_input_accepted_gives_the_uint128_bound() {
        assert_eq!(max_amount_in(), BigUint::from(u128::MAX));
        assert_eq!(search(|_| true), Some(max_amount_in()));
    }

    #[test]
    fn test_no_input_accepted_gives_none() {
        assert_eq!(search(|_| false), None);
    }

    /// Dust-sized acceptance with a hole, as at the bottom of a pair: only 17 and 101 to 200.
    #[test]
    fn test_small_acceptance_with_a_hole() {
        let limit = search(|amount| {
            amount == &BigUint::from(17u8) ||
                (&BigUint::from(101u8) <= amount && amount <= &BigUint::from(200u8))
        });
        assert_eq!(limit, Some(BigUint::from(199u8)));
    }

    /// The edge of EV/WETH selling EV at Arbitrum block 529476092, as the pair answers it from 63
    /// wei below `top` to 32 wei above (`eth_call` of `swapWithHint`): refused at -4 and from +1
    /// to +3 and +6 on, accepted at every other offset. Below the window every input the search
    /// asks is accepted and above it every one refused, as on the pair's answers there. The
    /// search ends on an accepted input whose successor is accepted, 11 wei below the largest
    /// accepted one (+5), all of them paying the same output.
    #[test]
    fn test_ragged_edge_on_the_pairs_answers() {
        let top = BigUint::from_str("29820195981163480216147").unwrap();
        let refused_offsets = [-4i64, 1, 2, 3];
        let accepts = |amount: &BigUint| {
            if amount + 63u8 < top {
                return true;
            }
            if amount > &(&top + 32u8) {
                return false;
            }
            let offset = if amount >= &top {
                i64::try_from(amount - &top).unwrap()
            } else {
                -i64::try_from(&top - amount).unwrap()
            };
            offset <= 5 && !refused_offsets.contains(&offset)
        };
        let limit = search(accepts).unwrap();
        assert_eq!(limit, &top - 6u8);
        assert!(accepts(&limit) && accepts(&(&limit + 1u8)));
    }

    /// An isolated accepted input the bisection lands on, the inputs within the window below it
    /// all refused: the edge itself. Halving stops at 2^20 - 1, the first bisection step asks
    /// 3 * 2^19 - 1.
    #[test]
    fn test_isolated_edge_is_reported_as_is() {
        let isolated = BigUint::from(3u64 * (1 << 19) - 1);
        let limit = search(|amount| amount == &isolated || amount < &BigUint::from(1u64 << 20));
        assert_eq!(limit, Some(isolated));
    }

    /// The input the first bisection step asks after halving stops at 2^20 - 1.
    fn first_bisection_step() -> BigUint {
        BigUint::from(3u64 * (1 << 19) - 1)
    }

    /// Accepts every input below 2^20, the first bisection step `e`, and `e - offset` for each of
    /// `offsets`: the bisection ends on `e`.
    fn edge_with(offsets: &[u32]) -> impl Fn(&BigUint) -> bool {
        let edge = first_bisection_step();
        let accepted: Vec<BigUint> = offsets
            .iter()
            .map(|offset| &edge - *offset)
            .chain([edge.clone()])
            .collect();
        move |amount: &BigUint| amount < &BigUint::from(1u64 << 20) || accepted.contains(amount)
    }

    /// The edge's predecessor refused: the search steps over it to two consecutive accepted inputs.
    #[test]
    fn test_steps_over_a_refused_predecessor() {
        let limit = search(edge_with(&[2, 3]));
        assert_eq!(limit, Some(first_bisection_step() - 3u8));
    }

    /// The deepest pair the window reaches, `e - 256` and the input above it, is found; one wei
    /// deeper is past the window, and the edge is reported.
    #[test]
    fn test_the_window_ends_256_wei_below_the_edge() {
        let deepest = search(edge_with(&[256, 255]));
        assert_eq!(deepest, Some(first_bisection_step() - 256u32));
        let past = search(edge_with(&[257, 256]));
        assert_eq!(past, Some(first_bisection_step()));
    }

    /// Only the input 1 accepted: the search stops at zero instead of stepping below it.
    #[test]
    fn test_only_one_wei_accepted() {
        assert_eq!(search(|amount| amount == &BigUint::from(1u8)), Some(BigUint::from(1u8)));
    }

    /// Halving never asks 0, which no swap accepts (`UniPoolPairInvalidAmount`).
    #[test]
    fn test_zero_is_never_asked() {
        assert_eq!(search(|amount| amount == &BigUint::ZERO), None);
    }

    /// Halving asks `2^127 - 1` right after `2^128 - 1`, so it starts bisecting from the largest
    /// `2^k - 1` the pair accepts: a refused input that a bisection from a lower start would land
    /// on (`7 * 2^124 - 1`) is never asked.
    #[test]
    fn test_halving_steps_one_bit_at_a_time() {
        let hole = (BigUint::from(7u8) << 124u32) - 1u8;
        let top = (BigUint::from(1u8) << 127u32) - 1u8;
        let limit = search(|amount| amount <= &top && amount != &hole);
        assert_eq!(limit, Some(top - 1u8));
    }

    #[test]
    fn test_an_error_stops_the_search() {
        let mut calls = 0;
        let result = max_input(|_| {
            calls += 1;
            if calls == 3 {
                Err("not ported")
            } else {
                Ok(false)
            }
        });
        assert_eq!(result, Err("not ported"));
        assert_eq!(calls, 3);
    }
}
