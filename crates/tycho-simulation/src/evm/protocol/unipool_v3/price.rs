//! The price the pair charges at the smallest size, fee included: the spot price.

use tycho_common::simulation::errors::SimulationError;

use super::pair::{
    curve::walk_end_spot,
    fixedpoint::PIPS,
    swap::PAUSE_SWAP,
    sweep::{Ctx, OrderFill, Pass},
    tickmath::price_at_tick,
    Block, Call, Result, Revert, Side, State, U256,
};
use crate::evm::protocol::u256_num::u256_to_f64;

const WAD: f64 = 1e18;

/// What the pair pays for the first unit a swap sells it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarginalPrice {
    is_token0_out: bool,
    /// Token0 for one whole token1, WAD, before the fee.
    price: U256,
    /// The swap's fee on its input, in millionths.
    fee_pips: u32,
}

impl MarginalPrice {
    /// What one whole unit of the token the pair pays out costs in the other token, fee included.
    pub fn in_token_in(&self) -> std::result::Result<f64, SimulationError> {
        let token0_per_token1 = u256_to_f64(self.price)? / WAD;
        let before_fee =
            if self.is_token0_out { 1.0 / token0_per_token1 } else { token0_per_token1 };
        Ok(before_fee / (1.0 - f64::from(self.fee_pips) / u256_to_f64(PIPS)?))
    }
}

/// The price of the smallest swap that takes token0 out (`is_token0_out`) or token1 out, at
/// `block`.
///
/// The steps are the swap's own (`UniPoolPairSwap._swap`), on a copy of the state: its preamble,
/// its fee, then the better of the two prices it fills at first, the best resting order it can
/// deliver and the curve's.
///
/// # Errors
///
/// The pair's revert when it refuses to trade this way, [`Revert::OutputNotHeld`] when it holds
/// nothing to pay out.
pub fn marginal_price(state: &State, is_token0_out: bool, block: Block) -> Result<MarginalPrice> {
    let ((price, fee_pips), _) = state.call(block.timestamp, block.number, |x| {
        x.require_not_paused(PAUSE_SWAP)?;
        x.stabilize_entry_fenced_out(is_token0_out)?;
        let fee_pips = x.swap_fee_pips(is_token0_out, 1)?;
        let price = first_fill_price(x, is_token0_out)?;
        if x.token(Side::of(is_token0_out))
            .balance_of
            .is_zero()
        {
            return Err(Revert::OutputNotHeld);
        }
        Ok((price, fee_pips))
    })?;
    Ok(MarginalPrice { is_token0_out, price, fee_pips })
}

/// The price of a swap's first fill: the best order that fills at a better price than the curve's,
/// or the curve's. The orders and the curve's starting point are those of `UniPoolPairSweep.sweep`.
fn first_fill_price(x: &Call<'_>, is_token0_out: bool) -> Result<U256> {
    let out = Side::of(is_token0_out);
    let (mut ctx, mut pass, mut ticks) = (Ctx::default(), Pass::default(), Vec::new());
    let orders = x.prepare_pass(
        out,
        is_token0_out,
        U256::from(u128::MAX),
        if is_token0_out { U256::ZERO } else { U256::MAX },
        u64::from(x.s.pair.max_fill_ticks),
        U256::from(x.s.pair.lp_swap_fee_pips),
        &mut ctx,
        &mut pass,
        &mut ticks,
    )?;
    let curve = walk_end_spot(&pass.curve, is_token0_out)?;
    if orders == 0 || !x.prepare_delivery_budgets(out, &mut ctx, &mut pass)? {
        return Ok(curve);
    }
    for tick in ticks {
        let order = price_at_tick(tick, ctx.grid)?;
        let beats_the_curve = if is_token0_out { order > curve } else { order < curve };
        if !beats_the_curve {
            break;
        }
        let versions = x.s.exec(out).load(tick)?;
        for is_lent in [false, true] {
            let (fill, _) = x.price_sub_bucket(
                versions,
                &ctx,
                out,
                tick,
                order,
                &pass,
                is_lent,
                &mut OrderFill::default(),
            )?;
            if fill.filled {
                return Ok(order);
            }
        }
    }
    Ok(curve)
}
