// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The revert model: errors compare by selector and argument, the data is the chain's revert data,
//! and the port's internal errors (a stub's, a read the state does not hold) are no revert of the
//! pair.

use crate::evm::protocol::unipool_v3::pair::{
    revert::{PANIC_DIV_BY_ZERO, PANIC_OVERFLOW},
    Revert,
};

#[test]
fn errors_compare_by_selector_then_argument() {
    assert!(
        matches!(Revert::UniPoolPairPaused(1), Revert::UniPoolPairPaused(_)),
        "a pause with a flag is a pause"
    );
    assert_eq!(Revert::Panic(PANIC_OVERFLOW), Revert::Panic(PANIC_OVERFLOW));
    assert_ne!(Revert::Panic(PANIC_OVERFLOW), Revert::Panic(PANIC_DIV_BY_ZERO));
    assert_ne!(
        Revert::UniPoolPairExcessiveSpread.selector(),
        Revert::UniPoolPairInsufficientSwapLiquidity.selector()
    );
}

#[test]
fn data_is_the_chains_revert_data() {
    assert_eq!(format!("{:#x}", Revert::UniPoolPairInsufficientSwapLiquidity.data()), "0xdca9e934");
    assert_eq!(
        format!("{:#x}", Revert::Panic(PANIC_OVERFLOW).data()),
        "0x4e487b710000000000000000000000000000000000000000000000000000000000000011"
    );
    assert_eq!(
        format!("{:#x}", Revert::UniPoolPairPaused(2).data()),
        "0xa0215cc10000000000000000000000000000000000000000000000000000000000000002"
    );
    assert_eq!(Revert::Panic(PANIC_OVERFLOW).to_string(), "Panic(17)");
    assert_eq!(Revert::CryptoSwapInvalidInput.to_string(), "CryptoSwapInvalidInput()");
}

/// The typed internal errors are no revert of the pair: no selector, no revert data, a name no
/// revert of the pair has, and each compares by its kind and the function it names; a search past
/// the bitmap's `mid` array answers one.
#[test]
fn an_internal_error_is_no_revert() {
    use crate::evm::protocol::unipool_v3::pair::revert::Internal;
    let e = Revert::Internal(Internal::NotPorted("UniPoolPairSweep.sweep"));
    assert_eq!(e.name(), "Internal");
    assert_eq!(e.selector(), [0, 0, 0, 0]);
    assert_eq!(e.arg(), None);
    assert_eq!(format!("{:#x}", e.data()), "0x");
    assert!(e.data().as_bytes().is_empty());
    assert_eq!(e.to_string(), "Internal(not ported yet: UniPoolPairSweep.sweep)");
    assert_ne!(e, Revert::Internal(Internal::NotPorted("UniPoolPairSweep.fillAtTick")));
    let u = Revert::Internal(Internal::Unmodeled("UniPoolBitmap.findLastSet"));
    assert_eq!((u.name(), u.selector(), u.arg()), ("Internal", [0, 0, 0, 0], None));
    assert!(u.data().as_bytes().is_empty());
    assert_eq!(
        u.to_string(),
        "Internal(a read the state does not hold: UniPoolBitmap.findLastSet)"
    );
    assert_ne!(u, Revert::Internal(Internal::NotPorted("UniPoolBitmap.findLastSet")));
    let past = crate::evm::protocol::unipool_v3::pair::bitmap::find_last_set(
        &crate::evm::protocol::unipool_v3::pair::ExecGrid::default(),
        1 << 24,
        0,
    );
    assert_eq!(past, Err(u), "a search from past 2^24 reads mid past its array");
}
