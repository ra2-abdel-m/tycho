//! The gas of a swap, estimated from what it did.
//!
//! A linear model fitted by relative least squares on 443 `eth_estimateGas` answers of
//! `swapWithHint` on the three pairs (9 blocks, both directions, dust to the limit), net of the
//! transaction's intrinsic and calldata gas. Fitted on every other block and read on the others,
//! half of the estimates are within 8% and 93% within 20%; the worst is 40% off. The pairs have no
//! loan yet: [`LOAN_TICK`] is fitted on 495 liquidating swaps of the deployed implementation on a
//! fork.

use super::pair::{ExecGrid, LoanGrid, State, SwapResult};

/// A swap filled by the curve alone: the accrual, the curve, the commit and both token transfers.
const SWAP: u64 = 374_000;
/// Finding how the input splits between the orders on the curve's path and the curve.
const ORDER_SPLIT: u64 = 286_000;
/// Filling the lent or the non-lent orders of one tick.
const ORDER_FILL: u64 = 50_000;
/// Liquidating the loans of one tick.
const LOAN_TICK: u64 = 48_000;

/// The gas of the pair's `swapWithHint` call that took `pre` to `swap.post`, unhinted and the first
/// of its transaction on the pair: a later one, its storage warm, costs less.
pub fn swap_gas(pre: &State, swap: &SwapResult) -> u64 {
    let split = if swap.k_star == 0 { 0 } else { ORDER_SPLIT };
    let mut gas = SWAP + split;
    for side in 0..2 {
        gas += ORDER_FILL * orders_filled(&pre.exec[side], &swap.post.exec[side]);
        gas += LOAN_TICK * loan_ticks_changed(&pre.loans[side], &swap.post.loans[side]);
    }
    gas
}

/// How many lent and non-lent order buckets differ between the two grids.
fn orders_filled(pre: &ExecGrid, post: &ExecGrid) -> u64 {
    post.ticks
        .iter()
        .map(|after| {
            let before = pre
                .find(after.tick)
                .map_or_else(|_absent| Default::default(), |i| pre.ticks[i]);
            u64::from(before.lent != after.lent) + u64::from(before.dead != after.dead)
        })
        .sum()
}

fn loan_ticks_changed(pre: &LoanGrid, post: &LoanGrid) -> u64 {
    post.ticks
        .iter()
        .filter(|after| !pre.ticks.contains(after))
        .map(|_changed| 1)
        .sum()
}
