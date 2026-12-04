// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The receiver of every storage-bound function, and a call's post-state.

use crate::evm::protocol::unipool_v3::pair::{
    state::{Side, State, Token},
    Result, U256,
};

/// One entry point's execution on a state: the receiver of every storage-bound function of the
/// port.
///
/// A Solidity `IUniPoolPairCore.Storage storage s` parameter is [`Call::s`] (the transaction's
/// transient storage included, `s.tx`), a `TokenStorage storage` parameter is a [`Side`],
/// `block.timestamp` is [`Call::now`] and `block.number` [`Call::num`]. A function that reverts
/// returns `Err` and may leave a write it made before the revert in `s`, where the EVM unwinds it:
/// run a call through [`State::call`], which hands the post-state back only when the call returns,
/// to keep the EVM's semantics.
#[derive(Debug)]
pub struct Call<'a> {
    /// `IUniPoolPairCore.Storage storage s`, plus the transaction's transient storage (`s.tx`).
    pub s: &'a mut State,
    /// `block.timestamp`.
    pub now: u64,
    /// `block.number`.
    pub num: u64,
}

impl<'a> Call<'a> {
    /// A call on `s` at block `(num, now)`.
    pub const fn new(s: &'a mut State, now: u64, num: u64) -> Self {
        Self { s, now, num }
    }

    /// `TokenStorage storage` of `side`.
    #[must_use]
    pub const fn token(&self, side: Side) -> &Token {
        self.s.token(side)
    }
}

impl State {
    /// Runs `f` as one call on this state at block `(num, now)`: its value and the state it leaves
    /// (storage and the transaction's transient storage, so the next call of the same transaction
    /// runs on it), or its revert, which leaves no write anywhere (the EVM unwinds a reverted
    /// call's writes, transient ones included). `self` never changes.
    ///
    /// # Errors
    ///
    /// The call's revert.
    pub fn call<T>(
        &self,
        now: u64,
        num: u64,
        f: impl FnOnce(&mut Call<'_>) -> Result<T>,
    ) -> Result<(T, Self)> {
        let mut post = self.clone();
        let value = f(&mut Call::new(&mut post, now, num))?;
        Ok((value, post))
    }
}

/// A storage integer narrower than 256 bits, widened to the `uint256` Solidity computes it in.
#[inline]
pub(crate) fn word(v: impl Into<u64>) -> U256 {
    U256::from(v.into())
}
