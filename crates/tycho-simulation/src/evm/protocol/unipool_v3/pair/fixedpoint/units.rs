// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The shared fixed-point units of `UniPoolConstants.sol`, transcribed.

use ruint::uint;

use crate::evm::protocol::unipool_v3::pair::U256;

/// 1e18, the fixed-point one of the curve, price and LP math (UniPoolConstants.sol:9).
pub const WAD: U256 = uint!(1000000000000000000_U256);
/// 1e27, the one of interest multipliers, supply indices and rates (UniPoolConstants.sol:11).
pub const RAY: U256 = uint!(1000000000000000000000000000_U256);
/// 1e4, the basis-point divisor (UniPoolConstants.sol:13).
pub const BPS: U256 = uint!(10000_U256);
/// RAY / BPS = 1e23 (UniPoolConstants.sol:15).
pub const BPS_TO_RAY: U256 = uint!(100000000000000000000000_U256);
/// 1e6, the divisor of every fee (UniPoolConstants.sol:19).
pub const PIPS: U256 = uint!(1000000_U256);
/// PIPS / BPS = 100 (UniPoolConstants.sol:21).
pub const BPS_TO_PIPS: U256 = uint!(100_U256);
/// 1e39, the reward-debt accumulators' scale (UniPoolConstants.sol:23).
pub const ACC_SCALE: U256 = uint!(1000000000000000000000000000000000000000_U256);
/// 1e21, the protocol interest cut remainder's scale (UniPoolConstants.sol:25).
pub const CUT_FRACTION_SCALE: U256 = uint!(1000000000000000000000_U256);
/// 1e3, the smallest scaled-debt slice a loan books (UniPoolConstants.sol:27).
pub const MIN_SCALED_DEBT: U256 = uint!(1000_U256);
/// 1e3 raw units, the smallest collateral a loan may post (UniPoolConstants.sol:33).
pub const MIN_COLLATERAL_RAW_UNITS: U256 = uint!(1000_U256);
