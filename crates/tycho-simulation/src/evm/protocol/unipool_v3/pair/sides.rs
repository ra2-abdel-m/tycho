// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! The state model's slot access for the walls (not ports): a side's ledger and exec grid by
//! [`Side`], both sides' ledgers at once, a flip cell by tick, and an exec sub-bucket's slot at a
//! version.

use crate::evm::protocol::unipool_v3::pair::{
    revert::Internal,
    state::{CellAt, ExecBucket, ExecGrid, FlipCell, Side, State, Token},
    Result, Revert, U256,
};

/// The all-zero `ExecBucket`: an exec slot whose storage was never written.
pub(crate) const ZERO_BUCKET: ExecBucket = ExecBucket {
    order_norm_shares: U256::ZERO,
    remaining_factor: U256::ZERO,
    count: 0,
    scale: 0,
    output_owed: U256::ZERO,
    filled_yield_value: U256::ZERO,
    order_fixed_norm: U256::ZERO,
    resting_shares: U256::ZERO,
    order_yield_principal_norm: U256::ZERO,
    pot_norm: U256::ZERO,
    yield_fill_acc: U256::ZERO,
};

impl State {
    /// `TokenStorage storage` of `side`, for a writer.
    pub(crate) const fn token_mut(&mut self, side: Side) -> &mut Token {
        let [token0, token1] = &mut self.token;
        match side {
            Side::Token0 => token0,
            Side::Token1 => token1,
        }
    }

    /// Both sides' ledgers for a writer of two: `(side, side.other())`.
    pub(crate) const fn tokens_mut(&mut self, side: Side) -> (&mut Token, &mut Token) {
        let [token0, token1] = &mut self.token;
        match side {
            Side::Token0 => (token0, token1),
            Side::Token1 => (token1, token0),
        }
    }

    /// The exec grid of `side` (`TokenStorage.execTick`, `execTickDead`, `execVersions`,
    /// `execBitmap`).
    #[must_use]
    pub(crate) const fn exec(&self, side: Side) -> &ExecGrid {
        let [exec0, exec1] = &self.exec;
        match side {
            Side::Token0 => exec0,
            Side::Token1 => exec1,
        }
    }

    /// The exec grid of `side`, for a writer.
    pub(crate) const fn exec_mut(&mut self, side: Side) -> &mut ExecGrid {
        let [exec0, exec1] = &mut self.exec;
        match side {
            Side::Token0 => exec0,
            Side::Token1 => exec1,
        }
    }

    /// The exec sub-bucket `(side, tick, is_lent)` at `version` (`execTick[TickId(tick, version)]`
    /// when `is_lent`, `execTickDead` otherwise), as storage reads it: the grid's slot at the leg's
    /// current version, zero at a version above it (no write has reached a version its leg has not
    /// got to: `_bump` writes `version + 1` and every write keys the slot by the leg's current
    /// version) and at an absent tick (all its storage is zero).
    ///
    /// # Errors
    ///
    /// [`Revert::Internal`]`(`[`Internal::Unmodeled`]`)` at a version below the leg's current one:
    /// a retired slot, which the state does not carry.
    pub(crate) fn slot(
        &self,
        side: Side,
        tick: i32,
        is_lent: bool,
        version: u64,
    ) -> Result<&ExecBucket> {
        let g = self.exec(side);
        let Some(t) = g
            .find(tick)
            .ok()
            .and_then(|i| g.ticks.get(i))
        else {
            return Ok(&ZERO_BUCKET)
        };
        let sub = if is_lent { &t.lent } else { &t.dead };
        if version == sub.version {
            Ok(&sub.bucket)
        } else if version > sub.version {
            Ok(&ZERO_BUCKET)
        } else {
            Err(Revert::Internal(Internal::Unmodeled(
                "UniPoolPairSweep._priceSubBucket: an exec sub-bucket below its leg's current version",
            )))
        }
    }

    /// `s.flipCell[tick]` as a storage pointer for a writer: the cell, inserted in tick order when
    /// absent (a mapping read of an absent key is the zero cell).
    pub(crate) fn cell_mut(&mut self, tick: i32) -> &mut FlipCell {
        let i = match self
            .cells
            .binary_search_by(|c| c.tick.cmp(&tick))
        {
            Ok(i) => i,
            Err(i) => {
                self.cells
                    .insert(i, CellAt { tick, cell: FlipCell::default() });
                i
            }
        };
        #[cfg_attr(
            not(test),
            expect(clippy::indexing_slicing, reason = "the cell is at i: found or inserted there")
        )]
        &mut self.cells[i].cell
    }
}
