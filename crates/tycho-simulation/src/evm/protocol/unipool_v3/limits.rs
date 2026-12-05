//! The largest input `get_limits` reports.
//!
//! The pair's acceptance is not monotone in the input. Near the top, EV/WETH selling EV at Arbitrum
//! block 529476092 accepts 29820195981163480216147, refuses the next three inputs and accepts the
//! two after them (`eth_call` of `swapWithHint`); at the bottom, a pair can refuse an input between
//! two it accepts. So a bisection ends at an edge, not always at the largest accepted input.

/// How many inputs below an edge [`max_input`] looks for two consecutive accepted ones.
const RAGGED_WINDOW: u128 = 256;

/// An input near the largest one `accepts` takes, whose successor it takes too:
///
/// 1. the largest `uint128` if it is accepted;
/// 2. else halving from it to the first accepted input, and bisecting up to an edge: an accepted
///    input whose successor is refused;
/// 3. the first two consecutive accepted inputs under the edge, within [`RAGGED_WINDOW`] of it; the
///    edge when there are none.
///
/// `None` when halving finds no accepted input.
pub fn max_input(accepts: impl Fn(u128) -> bool) -> Option<u128> {
    if accepts(u128::MAX) {
        return Some(u128::MAX);
    }
    let mut refused = u128::MAX;
    let mut edge = refused >> 1;
    while edge != 0 && !accepts(edge) {
        refused = edge;
        edge >>= 1;
    }
    if edge == 0 {
        return None;
    }
    while refused - edge > 1 {
        let mid = edge + (refused - edge) / 2;
        if accepts(mid) {
            edge = mid;
        } else {
            refused = mid;
        }
    }
    // whether the input above the candidate is accepted, as the edge is
    let mut above_accepted = true;
    for candidate in (edge.saturating_sub(RAGGED_WINDOW)..edge).rev() {
        let accepted = accepts(candidate);
        if accepted && above_accepted {
            return Some(candidate);
        }
        above_accepted = accepted;
    }
    Some(edge)
}

#[cfg(test)]
mod tests {
    use rstest::rstest;

    use super::*;

    /// The largest input EV/WETH accepts at that block.
    const TOP: u128 = 29820195981163480216152;
    /// The first input halving asks.
    const HALF: u128 = u128::MAX >> 1;
    /// The input halving stops at on a pair that accepts everything up to it.
    const HALVED: u128 = (1 << 20) - 1;
    /// The input the first bisection step then asks.
    const STEP: u128 = 3 * (1 << 19) - 1;

    /// `accepted` lists the ranges of inputs the pair accepts, bounds included.
    #[rstest]
    #[case::up_to_an_edge(&[(1, 1_000_000_007)], Some(1_000_000_006))]
    #[case::everything(&[(1, u128::MAX)], Some(u128::MAX))]
    #[case::nothing(&[(0, 0)], None)]
    #[case::one_wei(&[(1, 1)], Some(1))]
    #[case::the_first_half(&[(HALF - 1, HALF)], Some(HALF - 1))]
    #[case::a_hole_at_the_bottom(&[(17, 17), (101, 200)], Some(199))]
    #[case::ev_weth(&[(1, TOP - 10), (TOP - 8, TOP - 5), (TOP - 1, TOP)], Some(TOP - 11))]
    #[case::an_isolated_edge(&[(1, HALVED), (STEP, STEP)], Some(STEP))]
    #[case::a_refused_predecessor(&[(1, HALVED), (STEP - 3, STEP - 2), (STEP, STEP)], Some(STEP - 3))]
    #[case::the_end_of_the_window(
        &[(1, HALVED), (STEP - 256, STEP - 255), (STEP, STEP)],
        Some(STEP - 256)
    )]
    #[case::past_the_window(&[(1, HALVED), (STEP - 257, STEP - 256), (STEP, STEP)], Some(STEP))]
    fn test_max_input(#[case] accepted: &[(u128, u128)], #[case] expected: Option<u128>) {
        let accepts = |amount| {
            accepted
                .iter()
                .any(|(low, high)| (*low..=*high).contains(&amount))
        };
        assert_eq!(max_input(accepts), expected);
    }
}
