// SPDX-License-Identifier: LicenseRef-Fynd-License-1.1
//! `UniPoolPairExecVersions` (pure over a grid) on an [`ExecGrid`].
//!
//! The pair keeps `execVersions[tick >> 1].legs`, one word for two ticks (`2k` and `2k + 1`, the
//! shift flooring below zero too): four 64-bit legs from the low bits, the even tick's lent and
//! non-lent sub-buckets, then the odd tick's; a leg is the sub-bucket's 60-bit version over its
//! 4-bit tag. The state holds each leg as its [`SubBucket`]'s `version` and `tag`, and each
//! sub-bucket's [`ExecBucket`] at that version only; `version_word` and `store_version_word` turn
//! the two ticks' legs into the storage word and back, so the ports below read and write the
//! word as the source does.
//!
//! Ported line by line from `UniPoolPairExecVersions.sol`. [`ExecGrid::find`] and [`ExecGrid::sub`]
//! are the state model's slot access, not ports.

use crate::evm::protocol::unipool_v3::pair::{
    fixedpoint::evm, ExecBucket, ExecGrid, ExecTick, Result, Revert, SubBucket, U256,
};

/// `UniPoolPairExecVersions.MAX_VERSION` (UniPoolPairExecVersions.sol:16), `(1 << 60) − 1`.
pub const MAX_VERSION: u64 = (1 << 60) - 1;

/// `UniPoolPairExecVersions.TAG_BITS` (UniPoolPairExecVersions.sol:19).
pub const TAG_BITS: u32 = 4;

/// `UniPoolPairExecVersions.TAG_MASK` (UniPoolPairExecVersions.sol:22), `2 ** TAG_BITS − 1`.
pub const TAG_MASK: u64 = (1 << TAG_BITS) - 1;

/// `UniPoolPairExecVersions.LEG_MASK` (UniPoolPairExecVersions.sol:25), `type(uint64).max`: a whole
/// leg, in place.
const LEG_MASK: U256 = U256::from_limbs([u64::MAX, 0, 0, 0]);

/// [`TAG_BITS`] as a shift amount.
const TAG_SHIFT: usize = 4;

/// A leg's offset in its version word: 128 for an odd tick (its low bit in two's complement), plus
/// 64 for the non-lent leg.
///
/// port of UniPoolPairExecVersions._shift (UniPoolPairExecVersions.sol:91): `or(shl(7, and(tick,
/// 1)), shl(6, iszero(isLent)))`.
fn shift(tick: i32, is_lent: bool) -> usize {
    let odd = usize::from((tick & 1) != 0);
    let non_lent = usize::from(!is_lent);
    odd.wrapping_shl(7) | non_lent.wrapping_shl(6)
}

/// A sub-bucket's version and tag in a version word: `uint256 leg = word >> _shift(tick, isLent)`,
/// then the 60-bit version over the 4-bit tag. `(version, tag)`.
///
/// port of UniPoolPairExecVersions._leg (UniPoolPairExecVersions.sol:73).
///
/// # Errors
///
/// None: always `Ok`.
pub fn leg(word: U256, tick: i32, is_lent: bool) -> Result<(u64, u8)> {
    let [l0, ..] = evm::shr_u(shift(tick, is_lent), word).into_limbs();
    // (uint232((leg >> TAG_BITS) & MAX_VERSION), uint8(leg & TAG_MASK)): both masks keep bits of
    // the low limb
    let version = l0.wrapping_shr(TAG_BITS) & MAX_VERSION;
    let tag = u8::try_from(l0 & TAG_MASK).unwrap_or_default();
    Ok((version, tag))
}

/// A sub-bucket's 64-bit leg as the state holds it: `version << TAG_BITS | tag` (a version of 60
/// bits and a tag of 4, as every leg read from storage is).
fn leg_word(sb: &SubBucket) -> u64 {
    sb.version.wrapping_shl(TAG_BITS) | u64::from(sb.tag)
}

/// Stores a 64-bit leg into a sub-bucket. A leg whose version changes points the sub-bucket at that
/// version's slot, which is zero: every write of a bucket keys the version its leg holds and a
/// version only rises (`_bump`, or a tag past 4 bits OR-ed into the version bits), so no slot above
/// the current one was ever written.
fn set_leg(sb: &mut SubBucket, l: u64) {
    let version = l.wrapping_shr(TAG_BITS);
    let tag = u8::try_from(l & TAG_MASK).unwrap_or_default();
    if version != sb.version {
        sb.bucket = ExecBucket::default();
    }
    sb.version = version;
    sb.tag = tag;
}

impl ExecGrid {
    /// The index of `tick` in the grid's ascending ticks (`Ok`), or the index it would take
    /// (`Err`).
    ///
    /// # Errors
    ///
    /// `Err` is not a failure: the tick is absent (its storage all zero) and `Err` holds its
    /// insertion point.
    pub fn find(&self, tick: i32) -> core::result::Result<usize, usize> {
        self.ticks
            .binary_search_by(|t| t.tick.cmp(&tick))
    }

    /// The sub-bucket of `tick` at its current version (`execTick[TickId(tick, version)]` when
    /// `is_lent`, `execTickDead` otherwise, with its leg), the tick inserted all zero when absent:
    /// for a caller about to write it. A reader of an absent tick reads zero without inserting it
    /// ([`ExecGrid::find`]).
    pub fn sub(&mut self, tick: i32, is_lent: bool) -> &mut SubBucket {
        let i = self.find(tick).unwrap_or_else(|i| {
            self.ticks
                .insert(i, ExecTick { tick, ..ExecTick::default() });
            i
        });
        #[cfg_attr(
            not(test),
            expect(clippy::indexing_slicing, reason = "the tick is at i: found or inserted there")
        )]
        let t = &mut self.ticks[i];
        if is_lent {
            &mut t.lent
        } else {
            &mut t.dead
        }
    }

    /// The storage word `execVersions[key].legs`: the legs of ticks `2·key` (bits 0-127) and `2·key
    /// + 1` (bits 128-255), each lent then non-lent; an absent tick's legs read zero.
    fn version_word(&self, key: i32) -> U256 {
        let even = key.wrapping_mul(2);
        let legs = |tick: i32| match self
            .find(tick)
            .ok()
            .and_then(|i| self.ticks.get(i))
        {
            Some(t) => (leg_word(&t.lent), leg_word(&t.dead)),
            None => (0, 0),
        };
        let (l0, l1) = legs(even);
        let (l2, l3) = legs(even.wrapping_add(1));
        U256::from_limbs([l0, l1, l2, l3])
    }

    /// Writes `w` back as the legs of ticks `2·key` and `2·key + 1`, inserting a tick, all zero,
    /// when one of its legs becomes nonzero.
    fn store_version_word(&mut self, key: i32, w: U256) {
        let [l0, l1, l2, l3] = w.into_limbs();
        let even = key.wrapping_mul(2);
        self.store_legs(even, l0, l1);
        self.store_legs(even.wrapping_add(1), l2, l3);
    }

    fn store_legs(&mut self, tick: i32, lent: u64, dead: u64) {
        if self.find(tick).is_err() && lent == 0 && dead == 0 {
            return;
        }
        set_leg(self.sub(tick, true), lent);
        set_leg(self.sub(tick, false), dead);
    }

    /// Replaces the `mask` bits of `execVersions[key].legs` with `bits` (`versions.legs & ~mask |
    /// bits`: bits outside the mask are OR-ed in, as on chain), the word's other bits kept.
    ///
    /// port of UniPoolPairExecVersions._write (UniPoolPairExecVersions.sol:84).
    fn write(&mut self, key: i32, mask: U256, bits: U256) {
        let word = self.version_word(key);
        self.store_version_word(key, evm::or(evm::and(word, evm::not(mask)), bits));
    }

    /// Moves a sub-bucket to `version + 1`, untagged; its bucket is then the new version's slot,
    /// zero. A caller that still writes the retired slot
    /// ([`crate::evm::protocol::unipool_v3::pair::slot::close`] after the bump,
    /// UniPoolPairSweep.sol:1055-1058) works on a copy taken before the bump: the state drops that
    /// slot.
    ///
    /// port of UniPoolPairExecVersions._bump (UniPoolPairExecVersions.sol:32).
    ///
    /// # Errors
    ///
    /// `SafeCastLib.Overflow` at [`MAX_VERSION`] and above; nothing is written then.
    pub fn bump(&mut self, tick: i32, is_lent: bool, version: u64) -> Result<()> {
        if version >= MAX_VERSION {
            return Err(Revert::Overflow);
        }
        let s = shift(tick, is_lent);
        // _write(side.execVersions[tick >> 1], LEG_MASK << shift, (version + 1) << TAG_BITS <<
        // shift): version + 1 is a checked uint256 sum, at most MAX_VERSION here
        let next = U256::from(version).wrapping_add(U256::ONE);
        let bits = evm::shl_u(s, evm::shl_u(TAG_SHIFT, next));
        self.write(tick.wrapping_shr(1), evm::shl_u(s, LEG_MASK), bits);
        Ok(())
    }

    /// Writes a sub-bucket's occupancy tag (an OR of the
    /// [`crate::evm::protocol::unipool_v3::pair::execmath`] `SLOT_*` bits), its version kept. A tag
    /// past 4 bits reaches the version bits, as `uint256(tag) << shift` OR-ed past `TAG_MASK` does
    /// on chain.
    ///
    /// port of UniPoolPairExecVersions._setTag (UniPoolPairExecVersions.sol:43).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn set_tag(&mut self, tick: i32, is_lent: bool, tag: u8) -> Result<()> {
        let s = shift(tick, is_lent);
        // _write(side.execVersions[tick >> 1], TAG_MASK << shift, uint256(tag) << shift)
        self.write(
            tick.wrapping_shr(1),
            evm::shl_u(s, U256::from(TAG_MASK)),
            evm::shl_u(s, U256::from(tag)),
        );
        Ok(())
    }

    /// A sub-bucket's current version and tag. `(version, tag)`.
    ///
    /// port of UniPoolPairExecVersions._read (UniPoolPairExecVersions.sol:53).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn read(&self, tick: i32, is_lent: bool) -> Result<(u64, u8)> {
        // (version_, tag_) = _leg(_load(side, tick), tick, isLent)
        leg(self.load(tick)?, tick, is_lent)
    }

    /// The tick's version word `execVersions[tick >> 1].legs`, its pair tick's legs included.
    ///
    /// port of UniPoolPairExecVersions._load (UniPoolPairExecVersions.sol:64).
    ///
    /// # Errors
    ///
    /// None: always `Ok`.
    pub fn load(&self, tick: i32) -> Result<U256> {
        // the int24 shift floors: ticks 2k and 2k + 1 share key k below zero too
        Ok(self.version_word(tick.wrapping_shr(1)))
    }
}
