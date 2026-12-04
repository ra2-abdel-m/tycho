// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The revert model: one revert of the pair, the custom error or `Panic(uint256)` a call raises,
//! with its revert data.
//!
//! A Solidity revert unwinds the whole call: no write survives and the caller sees one error. The
//! port returns it as `Err(Revert)` and propagates it with `?`, so the math reads line by line like
//! the Solidity it ports. Two reverts are the same when their full revert data ([`Revert::data`])
//! is: a different error is a different decision path, a mismatch even when both refuse.
//!
//! Each error is a variant: `==` compares the selector and the argument (`Panic(0x11)` is not
//! `Panic(0x12)`), and a pattern matches any argument (`matches!(e,
//! Revert::UniPoolPairPaused(_))`).
//!
//! Two variants are no revert of the pair; neither has a selector or revert data of its own:
//!
//! - [`Revert::OutputNotHeld`], a refusal of the output token: the swap reverts on the chain with
//!   the token's data, which is the token's code's, not the pair's;
//! - [`Revert::Internal`], a limit of the port: a read of storage the state model does not hold
//!   ([`Internal::Unmodeled`]). The pair never answers it.

use core::fmt;

use crate::evm::protocol::unipool_v3::pair::U256;

/// One revert of the pinned implementation's swap path, named exactly as the contract names it.
/// Selectors are keccak256 of the signature (`cast sig`), checked against the pair's revert data.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Revert {
    // IUniPoolPairCore errors (IUniPoolPairCore.sol).
    /// `UniPoolPairPaused(uint64 flag)`: the swap's pause bit is set.
    UniPoolPairPaused(u64),
    /// `UniPoolPairInvalidAmount()`: a zero input.
    UniPoolPairInvalidAmount,
    /// `UniPoolPairInvalidTo()`: a zero recipient.
    UniPoolPairInvalidTo,
    /// `UniPoolPairLiquidationParked()`: the preamble left the OUT side parked.
    UniPoolPairLiquidationParked,
    /// `UniPoolPairLiquidationUnpriceable()`.
    UniPoolPairLiquidationUnpriceable,
    /// `UniPoolPairFeeExceedsMax()`: the resolved total fee reaches 100 %.
    UniPoolPairFeeExceedsMax,
    /// `UniPoolPairInsufficientOutput()`: a zero output, or one under the floor.
    UniPoolPairInsufficientOutput,
    /// `UniPoolPairInsufficientSwapLiquidity()`.
    UniPoolPairInsufficientSwapLiquidity,
    /// `UniPoolPairInsufficientLiquidity()`.
    UniPoolPairInsufficientLiquidity,
    /// `UniPoolPairCollateralReserveOverflow()`: the fold domain bound.
    UniPoolPairCollateralReserveOverflow,
    /// `UniPoolPairFeeCommitUnpriceable()`: a wall harvest's fee leaves the domain.
    UniPoolPairFeeCommitUnpriceable,
    /// `UniPoolPairExcessiveSpread()`: the committed spot past the lagged anchor.
    UniPoolPairExcessiveSpread,
    /// `UniPoolPairVirtualPriceDecreased()`.
    UniPoolPairVirtualPriceDecreased,
    /// `UniPoolPairInsufficientInput()`: the pair did not receive exactly `amountIn`.
    UniPoolPairInsufficientInput,
    /// `UniPoolPairStateBorrowedExceedsMax()`.
    UniPoolPairStateBorrowedExceedsMax,
    /// `UniPoolPairLentCapacityExceeded()`.
    UniPoolPairLentCapacityExceeded,
    /// `UniPoolPairCollateralOverflow()`.
    UniPoolPairCollateralOverflow,

    // CryptoSwapMath errors (CryptoSwapMath.sol:52-59).
    /// `CryptoSwapConvergence()`: a Newton solve did not settle within its cap.
    CryptoSwapConvergence,
    /// `CryptoSwapInvalidInput()`: inputs outside the curve's safe domain.
    CryptoSwapInvalidInput,
    /// `CryptoSwapInvalidCoin()`.
    CryptoSwapInvalidCoin,
    /// `CryptoSwapInvalidSolve()`: a solve inconsistent with the reserves.
    CryptoSwapInvalidSolve,

    // TickMath errors (TickMath.sol:24-30).
    /// `TickMathInvalidTick()`.
    TickMathInvalidTick,
    /// `TickMathInvalidPrice()`.
    TickMathInvalidPrice,
    /// `TickMathInvalidGrid()`.
    TickMathInvalidGrid,

    // solady 0.1.17 errors (FixedPointMathLib.sol:13-50, SafeCastLib.sol:14).
    /// `FixedPointMathLib.FullMulDivFailed()`: a 512-bit quotient past 2^256, or `d == 0`.
    FullMulDivFailed,
    /// `FixedPointMathLib.MulDivFailed()`: `x·y` past 2^256, or `d == 0`.
    MulDivFailed,
    /// `FixedPointMathLib.DivFailed()`: a division by zero.
    DivFailed,
    /// `FixedPointMathLib.ExpOverflow()`.
    ExpOverflow,
    /// `FixedPointMathLib.LnWadUndefined()`.
    LnWadUndefined,
    /// `SafeCastLib.Overflow()`.
    Overflow,

    /// `Panic(uint256 code)`: 0x01 assert, 0x11 arithmetic over/underflow, 0x12 division or modulo
    /// by zero, 0x21 enum conversion, 0x32 array index out of bounds.
    Panic(u64),

    /// Not an error of the pair: the output token refuses the pair's transfer
    /// (UniPoolPairSwap.sol:158), because the swap delivers more than the pair holds. It comes
    /// after every check of the pair, on a balance under the pair's ledger: the token's issuer
    /// destroyed tokens the pair held, or the pair's own flash loan is out (`TxScratch::flash`).
    /// The chain's revert data is the token's own (`Error("ERC20: transfer amount exceeds
    /// balance")` for USDC, none for USDT), so [`Revert::data`] is empty here.
    OutputNotHeld,

    /// Not a revert of the pair: a defect of the port (module documentation). Never a contract
    /// outcome.
    Internal(Internal),
}

/// A defect of the port, never an outcome of the pair.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Hash)]
pub enum Internal {
    /// A read of storage the state model does not hold, named by the function that would load it:
    /// `UniPoolBitmap`'s `mid` word past its 256-word array, which an index of 2^24 or more
    /// reaches and no caller passes (`bitmap`'s documentation); an exec sub-bucket at a version
    /// below its leg's current one (a retired slot), which only a caller-supplied version word
    /// names, every swap path keying its slots by the version it has just read. The port reports
    /// it rather than answer a value the chain might not return.
    Unmodeled(&'static str),
}

impl fmt::Display for Internal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unmodeled(function) => write!(f, "a read the state does not hold: {function}"),
        }
    }
}

/// `Panic(0x01)`: a failed `assert`.
pub const PANIC_ASSERT: u64 = 0x01;
/// `Panic(0x11)`: a checked arithmetic over- or underflow.
pub const PANIC_OVERFLOW: u64 = 0x11;
/// `Panic(0x12)`: a division or modulo by zero.
pub const PANIC_DIV_BY_ZERO: u64 = 0x12;
/// `Panic(0x21)`: an enum conversion out of range.
pub const PANIC_ENUM: u64 = 0x21;
/// `Panic(0x32)`: an array index out of bounds.
pub const PANIC_ARRAY_INDEX: u64 = 0x32;

impl Revert {
    /// The Solidity error's name, e.g. `"UniPoolPairInsufficientSwapLiquidity"`, or `"Panic"`.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::UniPoolPairPaused(_) => "UniPoolPairPaused",
            Self::UniPoolPairInvalidAmount => "UniPoolPairInvalidAmount",
            Self::UniPoolPairInvalidTo => "UniPoolPairInvalidTo",
            Self::UniPoolPairLiquidationParked => "UniPoolPairLiquidationParked",
            Self::UniPoolPairLiquidationUnpriceable => "UniPoolPairLiquidationUnpriceable",
            Self::UniPoolPairFeeExceedsMax => "UniPoolPairFeeExceedsMax",
            Self::UniPoolPairInsufficientOutput => "UniPoolPairInsufficientOutput",
            Self::UniPoolPairInsufficientSwapLiquidity => "UniPoolPairInsufficientSwapLiquidity",
            Self::UniPoolPairInsufficientLiquidity => "UniPoolPairInsufficientLiquidity",
            Self::UniPoolPairCollateralReserveOverflow => "UniPoolPairCollateralReserveOverflow",
            Self::UniPoolPairFeeCommitUnpriceable => "UniPoolPairFeeCommitUnpriceable",
            Self::UniPoolPairExcessiveSpread => "UniPoolPairExcessiveSpread",
            Self::UniPoolPairVirtualPriceDecreased => "UniPoolPairVirtualPriceDecreased",
            Self::UniPoolPairInsufficientInput => "UniPoolPairInsufficientInput",
            Self::UniPoolPairStateBorrowedExceedsMax => "UniPoolPairStateBorrowedExceedsMax",
            Self::UniPoolPairLentCapacityExceeded => "UniPoolPairLentCapacityExceeded",
            Self::UniPoolPairCollateralOverflow => "UniPoolPairCollateralOverflow",
            Self::CryptoSwapConvergence => "CryptoSwapConvergence",
            Self::CryptoSwapInvalidInput => "CryptoSwapInvalidInput",
            Self::CryptoSwapInvalidCoin => "CryptoSwapInvalidCoin",
            Self::CryptoSwapInvalidSolve => "CryptoSwapInvalidSolve",
            Self::TickMathInvalidTick => "TickMathInvalidTick",
            Self::TickMathInvalidPrice => "TickMathInvalidPrice",
            Self::TickMathInvalidGrid => "TickMathInvalidGrid",
            Self::FullMulDivFailed => "FullMulDivFailed",
            Self::MulDivFailed => "MulDivFailed",
            Self::DivFailed => "DivFailed",
            Self::ExpOverflow => "ExpOverflow",
            Self::LnWadUndefined => "LnWadUndefined",
            Self::Overflow => "Overflow",
            Self::Panic(_) => "Panic",
            Self::OutputNotHeld => "OutputNotHeld",
            Self::Internal(_) => "Internal",
        }
    }

    /// The first four bytes of the revert data: keccak256 of the error's signature (zero for
    /// [`Revert::OutputNotHeld`] and [`Revert::Internal`], which have no revert data of the pair).
    #[must_use]
    pub const fn selector(&self) -> [u8; 4] {
        match self {
            Self::UniPoolPairPaused(_) => [0xa0, 0x21, 0x5c, 0xc1],
            Self::UniPoolPairInvalidAmount => [0x04, 0x7d, 0x07, 0x74],
            Self::UniPoolPairInvalidTo => [0x36, 0x7a, 0xf6, 0xd2],
            Self::UniPoolPairLiquidationParked => [0x3c, 0x95, 0x3a, 0xd4],
            Self::UniPoolPairLiquidationUnpriceable => [0x29, 0x54, 0x3b, 0xad],
            Self::UniPoolPairFeeExceedsMax => [0x3f, 0x0d, 0x9d, 0xa5],
            Self::UniPoolPairInsufficientOutput => [0xf6, 0x74, 0x7d, 0x88],
            Self::UniPoolPairInsufficientSwapLiquidity => [0xdc, 0xa9, 0xe9, 0x34],
            Self::UniPoolPairInsufficientLiquidity => [0x81, 0x5e, 0xb9, 0xb9],
            Self::UniPoolPairCollateralReserveOverflow => [0x40, 0xe4, 0x15, 0xb7],
            Self::UniPoolPairFeeCommitUnpriceable => [0xdb, 0xfe, 0x6c, 0x13],
            Self::UniPoolPairExcessiveSpread => [0xdf, 0xde, 0x5b, 0x3e],
            Self::UniPoolPairVirtualPriceDecreased => [0x89, 0x5e, 0x04, 0x06],
            Self::UniPoolPairInsufficientInput => [0x9a, 0x26, 0x0b, 0x26],
            Self::UniPoolPairStateBorrowedExceedsMax => [0x31, 0xca, 0x6a, 0x9c],
            Self::UniPoolPairLentCapacityExceeded => [0xe6, 0x09, 0xd0, 0xb3],
            Self::UniPoolPairCollateralOverflow => [0x20, 0x86, 0x12, 0xb4],
            Self::CryptoSwapConvergence => [0x4c, 0xc6, 0xd6, 0x13],
            Self::CryptoSwapInvalidInput => [0x06, 0xad, 0xd2, 0xea],
            Self::CryptoSwapInvalidCoin => [0x96, 0x4b, 0x59, 0x4a],
            Self::CryptoSwapInvalidSolve => [0xec, 0xd9, 0xa8, 0xdf],
            Self::TickMathInvalidTick => [0x14, 0x01, 0x0a, 0xc3],
            Self::TickMathInvalidPrice => [0xf9, 0x14, 0xd3, 0x2c],
            Self::TickMathInvalidGrid => [0xb4, 0xa8, 0x30, 0x84],
            Self::FullMulDivFailed => [0xae, 0x47, 0xf7, 0x02],
            Self::MulDivFailed => [0xad, 0x25, 0x1c, 0x27],
            Self::DivFailed => [0x65, 0x24, 0x4e, 0x4e],
            Self::ExpOverflow => [0xa3, 0x7b, 0xfe, 0xc9],
            Self::LnWadUndefined => [0x16, 0x15, 0xe6, 0x38],
            Self::Overflow => [0x35, 0x27, 0x8d, 0x12],
            Self::Panic(_) => [0x4e, 0x48, 0x7b, 0x71],
            Self::OutputNotHeld | Self::Internal(_) => [0, 0, 0, 0],
        }
    }

    /// The error's one static argument, as its ABI word: `Panic`'s code, `UniPoolPairPaused`'s
    /// flag. Every revert of the swap path carries at most one.
    #[must_use]
    pub fn arg(&self) -> Option<U256> {
        match self {
            Self::UniPoolPairPaused(v) | Self::Panic(v) => Some(U256::from(*v)),
            _ => None,
        }
    }

    /// The revert data as the chain returns it: the selector, then the argument as a 32-byte
    /// big-endian word. Empty for [`Revert::OutputNotHeld`], whose data is the token's, and for
    /// [`Revert::Internal`], which no call returns.
    #[must_use]
    pub fn data(&self) -> RevertData {
        if let Self::OutputNotHeld | Self::Internal(_) = self {
            return RevertData { bytes: [0u8; 36], len: 0 };
        }
        let selector = self.selector();
        let word = self
            .arg()
            .map(|a| a.to_be_bytes::<32>());
        let mut bytes = [0u8; 36];
        for (dst, src) in bytes.iter_mut().zip(
            selector
                .iter()
                .chain(word.iter().flatten()),
        ) {
            *dst = *src;
        }
        RevertData { bytes, len: if word.is_some() { 36 } else { 4 } }
    }
}

/// A revert's data: the selector and at most one ABI word, on the stack.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct RevertData {
    bytes: [u8; 36],
    len: usize,
}

impl RevertData {
    /// The bytes, `0x`-less.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        self.bytes
            .get(..self.len)
            .unwrap_or(&[])
    }
}

impl fmt::LowerHex for RevertData {
    /// `0x`-prefixed lowercase hex with the alternate flag (`{:#x}`).
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if f.alternate() {
            f.write_str("0x")?;
        }
        for b in self.as_bytes() {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

impl fmt::Display for Revert {
    /// The name, then the argument in decimal: `Panic(17)`, `CryptoSwapInvalidInput()`; an internal
    /// error by what it is: `Internal(a read the state does not hold: UniPoolBitmap.findLastSet)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Internal(i) = self {
            return write!(f, "Internal({i})");
        }
        match self.arg() {
            Some(a) => write!(f, "{}({a})", self.name()),
            None => write!(f, "{}()", self.name()),
        }
    }
}

impl core::error::Error for Revert {}
