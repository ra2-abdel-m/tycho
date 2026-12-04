// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolPairSupplyIndex`'s three functions the walls read (pure): supply shares to underlying,
//! the fee reserve the pair holds back, and the suppliers' unpaid interest. The rest of the library
//! (the accrual, the LP claim decomposition) is not ported yet.
//!
//! Ported line by line from `UniPoolPairSupplyIndex.sol`, each function keeping its rounding and
//! its reverts (`FullMulDivFailed`, `Panic(0x11)`); every function returns [`Result`].

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::{self, evm, CUT_FRACTION_SCALE, RAY},
    Result, U256,
};

/// Supply shares as underlying at the supply index `l`: `shares·L/RAY`, rounded down.
///
/// port of UniPoolPairSupplyIndex._toUnderlying (UniPoolPairSupplyIndex.sol:51).
///
/// # Errors
///
/// `fullMulDiv`'s `FullMulDivFailed`: a quotient past a word.
pub fn to_underlying(shares: U256, l: U256) -> Result<U256> {
    // underlying_ = shares.fullMulDiv(L, RAY)
    fixedpoint::full_mul_div(shares, l, RAY)
}

/// The protocol fee pot's physically present slice: `protocolFeesAccumulated −
/// unrealizedInterestCut`, clamped at zero.
///
/// port of UniPoolPairSupplyIndex._realizedFeeReserve (UniPoolPairSupplyIndex.sol:324).
///
/// # Errors
///
/// None: always `Ok`.
pub fn realized_fee_reserve(
    protocol_fees_accumulated: U256,
    unrealized_interest_cut: U256,
) -> Result<U256> {
    // reserved_ = protocolFeesAccumulated.zeroFloorSub(unrealizedInterestCut)
    Ok(fixedpoint::zero_floor_sub(protocol_fees_accumulated, unrealized_interest_cut))
}

/// The supplier-net outstanding unpaid interest: `scaledBorrow·M/RAY` rounded down (one less when
/// the carried cut fraction exceeds the product's remainder), less `totalBorrowed`, less
/// `unrealizedInterestCut`, each clamped at zero.
///
/// port of UniPoolPairSupplyIndex._supplierUnpaidInterest (UniPoolPairSupplyIndex.sol:426).
///
/// # Errors
///
/// `fullMulDiv`'s `FullMulDivFailed` (a quotient past a word), then the checked `cutFraction · (RAY
/// / CUT_FRACTION_SCALE)`'s `Panic(0x11)`, in that order.
pub fn supplier_unpaid_interest(
    scaled_borrow: U256,
    m: U256,
    total_borrowed: U256,
    unrealized_interest_cut: U256,
    cut_fraction: U256,
) -> Result<U256> {
    // aggregate debt DOWN: this value caps the outstanding front
    let mut unpaid_interest = fixedpoint::full_mul_div(scaled_borrow, m, RAY)?;
    // if (cutFraction * (RAY / CUT_FRACTION_SCALE) > mulmod(scaledBorrow, M, RAY)): two constants a
    // checked division apart (1e27 / 1e21), then a checked product, compared with the 512-bit
    // remainder
    let carry = fixedpoint::mul(cut_fraction, fixedpoint::div(RAY, CUT_FRACTION_SCALE)?)?;
    if carry > evm::mulmod(scaled_borrow, m, RAY) {
        unpaid_interest = fixedpoint::zero_floor_sub(unpaid_interest, U256::ONE);
    }
    // supplierUnpaid_ =
    // unpaidInterest.zeroFloorSub(totalBorrowed).zeroFloorSub(unrealizedInterestCut)
    Ok(fixedpoint::zero_floor_sub(
        fixedpoint::zero_floor_sub(unpaid_interest, total_borrowed),
        unrealized_interest_cut,
    ))
}
