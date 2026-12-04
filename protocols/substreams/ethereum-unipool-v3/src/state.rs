//! The pair's state as attributes, decoded from its storage before and after a transaction.
//!
//! The attributes are every field a swap of the pinned implementation reads or writes (the state
//! the simulation of a pair works on), each under its Solidity name in snake case and holding its
//! bytes as stored (big-endian, the field's own width, two's complement for a signed field):
//!
//! | entity | attributes |
//! |---|---|
//! | pair | the 58 scalars of [`PAIR_FIELDS`], `tick_grid` as `tick_grid/{ln_base,min_tick,max_tick,range_size}` |
//! | token side `i` | `token{i}/{field}` for the 30 scalars of [`TOKEN_FIELDS`] |
//! | exec tick | `exec{i}/{tick}/populated`, then `lent/` and `dead/` each with `version` (8 bytes), `tag` (1) and the 11 bucket words of [`BUCKET_FIELDS`] at that version |
//! | loan tick | `loans{i}/{tick}/populated`, `version` (29 bytes, the `uint232`), the 6 fields of [`TICK_DATA_FIELDS`] at that version |
//! | cell | `cells/{tick}/{total_shares,generation,idle0,idle1}` |
//!
//! A tick is in a grid, and so has attributes, exactly in these cases: an exec tick when its bitmap
//! bit is set,
//! it is a cell's tick, or a leg or a word of either bucket at its current version is not zero; a
//! loan tick when its bit is set, or its version or its data at that version is not zero; a cell
//! when a word is not zero. A tick that leaves its grid has its attributes deleted.
//!
//! Not emitted, because no swap reads them: `orderBatch`, `loanBatch`, `supply0/1`, `nonceBitmap`,
//! `liquidityPosition`, `execScaleAcc`, a bucket or a tick's data below its current version, the
//! bitmaps' `mid` and `top` words (functions of `populated`), the satellites' addresses.

use std::collections::{BTreeMap, HashMap};

use tycho_substreams::prelude::{Attribute, ChangeType};

use crate::layout::{
    add, bit, bitmap_index, exec_leg, field_attributes, field_bytes, int_key, is_zero,
    loan_version, main_slot, mapping_slot, tick_id, token_slot, uint_key, version_word, Field,
    Word, BUCKET_FIELDS, BUCKET_WORDS, CELL_FIELDS, CELL_WORDS, FLIP_CELL, PAIR_FIELDS, PAUSE_SWAP,
    TICK_DATA_FIELDS, TICK_DATA_WORDS, TOKEN_EXEC_BITMAP, TOKEN_EXEC_TICK, TOKEN_EXEC_TICK_DEAD,
    TOKEN_EXEC_VERSIONS, TOKEN_FIELDS, TOKEN_TICK, TOKEN_TICK_BITMAP, TOKEN_TICK_VERSION,
};

/// Reads the pair's storage at one point of the block.
pub trait Slots {
    fn word(&self, slot: &Word) -> Word;
}

/// A transaction's last writes over the storage before it.
pub struct After<'a, B> {
    pub writes: &'a HashMap<Word, Word>,
    pub before: &'a B,
}

impl<B: Slots> Slots for After<'_, B> {
    fn word(&self, slot: &Word) -> Word {
        match self.writes.get(slot) {
            Some(value) => *value,
            None => self.before.word(slot),
        }
    }
}

/// An entity's attributes, by name.
pub type Attrs = BTreeMap<String, Vec<u8>>;

/// The scalar slots: each slot with the fields it holds and their attribute prefix.
pub fn scalar_slots() -> HashMap<Word, Vec<(&'static str, &'static Field)>> {
    let mut out: HashMap<Word, Vec<(&'static str, &'static Field)>> = HashMap::new();
    for field in PAIR_FIELDS {
        out.entry(main_slot(field.slot))
            .or_default()
            .push(("", field));
    }
    for (side, prefix) in [(0, "token0/"), (1, "token1/")] {
        for field in TOKEN_FIELDS {
            out.entry(token_slot(side, field.slot))
                .or_default()
                .push((prefix, field));
        }
    }
    out
}

fn struct_attrs(prefix: &str, words: &[Word], fields: &[Field]) -> Attrs {
    fields
        .iter()
        .flat_map(|field| field_attributes(prefix, &words[field.slot as usize], field))
        .collect()
}

fn words(s: &impl Slots, base: &Word, n: u64) -> Vec<Word> {
    (0..n)
        .map(|k| s.word(&add(base, k)))
        .collect()
}

/// Where a tick's state lives, for one side.
struct SideSlots {
    versions: Word,
    exec_map: Word,
    loan_map: Word,
    tick_version: Word,
}

fn side_slots(side: usize, tick: i32) -> SideSlots {
    let word_key = uint_key(u64::from(bitmap_index(tick) >> 8));
    SideSlots {
        versions: mapping_slot(
            &int_key(i64::from(tick >> 1)),
            &token_slot(side, TOKEN_EXEC_VERSIONS),
        ),
        exec_map: mapping_slot(&word_key, &token_slot(side, TOKEN_EXEC_BITMAP)),
        loan_map: mapping_slot(&word_key, &token_slot(side, TOKEN_TICK_BITMAP)),
        tick_version: mapping_slot(
            &int_key(i64::from(tick)),
            &token_slot(side, TOKEN_TICK_VERSION),
        ),
    }
}

fn cell_base(tick: i32) -> Word {
    mapping_slot(&int_key(i64::from(tick)), &main_slot(FLIP_CELL))
}

fn bucket_base(side: usize, tick: i32, version: u64, lent: bool) -> Word {
    let base = if lent { TOKEN_EXEC_TICK } else { TOKEN_EXEC_TICK_DEAD };
    mapping_slot(&tick_id(tick, &version_word(version)), &token_slot(side, base))
}

fn tick_data_base(side: usize, tick: i32, version: &Word) -> Word {
    mapping_slot(&tick_id(tick, version), &token_slot(side, TOKEN_TICK))
}

/// Whether a bitmap bit is set: bit `index & 0xff` of `map[index >> 8]`.
fn populated(s: &impl Slots, map_word: &Word, tick: i32) -> bool {
    bit(&s.word(map_word), bitmap_index(tick) & 0xff)
}

/// A cell's attributes, `None` when it holds nothing.
pub fn cell(s: &impl Slots, tick: i32) -> Option<Attrs> {
    let ws = words(s, &cell_base(tick), CELL_WORDS);
    if ws.iter().all(is_zero) {
        return None;
    }
    Some(struct_attrs(&format!("cells/{tick}/"), &ws, CELL_FIELDS))
}

/// An exec tick's attributes, `None` when it is not in the grid.
pub fn exec(s: &impl Slots, side: usize, tick: i32, is_cell: bool) -> Option<Attrs> {
    let slots = side_slots(side, tick);
    let populated = populated(s, &slots.exec_map, tick);
    let versions = s.word(&slots.versions);
    let mut attrs = Attrs::new();
    let mut stored = false;
    for (lent, leg) in [(true, "lent"), (false, "dead")] {
        let (version, tag) = exec_leg(&versions, tick, lent);
        let ws = words(s, &bucket_base(side, tick, version, lent), BUCKET_WORDS);
        stored |= version != 0 || tag != 0 || !ws.iter().all(is_zero);
        let prefix = format!("exec{side}/{tick}/{leg}/");
        attrs.insert(format!("{prefix}version"), version.to_be_bytes().to_vec());
        attrs.insert(format!("{prefix}tag"), vec![tag]);
        attrs.extend(struct_attrs(&prefix, &ws, BUCKET_FIELDS));
    }
    if !populated && !is_cell && !stored {
        return None;
    }
    attrs.insert(format!("exec{side}/{tick}/populated"), vec![u8::from(populated)]);
    Some(attrs)
}

/// A loan tick's attributes, `None` when it is not in the grid.
pub fn loan(s: &impl Slots, side: usize, tick: i32) -> Option<Attrs> {
    let slots = side_slots(side, tick);
    let populated = populated(s, &slots.loan_map, tick);
    let version = loan_version(&s.word(&slots.tick_version));
    let ws = words(s, &tick_data_base(side, tick, &version), TICK_DATA_WORDS);
    if !populated && is_zero(&version) && ws.iter().all(is_zero) {
        return None;
    }
    let prefix = format!("loans{side}/{tick}/");
    let mut attrs = struct_attrs(&prefix, &ws, TICK_DATA_FIELDS);
    attrs.insert(format!("{prefix}populated"), vec![u8::from(populated)]);
    // the uint232's 29 bytes
    attrs.insert(format!("{prefix}version"), version[3..].to_vec());
    Some(attrs)
}

/// Every slot whose value a tick's attributes depend on, its buckets and data at the versions
/// `s` holds: a transaction that writes none of them leaves the tick's attributes as they were.
fn tick_slots(s: &impl Slots, tick: i32) -> Vec<Word> {
    let cell = cell_base(tick);
    let mut out: Vec<Word> = (0..CELL_WORDS)
        .map(|k| add(&cell, k))
        .collect();
    for side in 0..2 {
        let slots = side_slots(side, tick);
        let versions = s.word(&slots.versions);
        for lent in [true, false] {
            let (version, _) = exec_leg(&versions, tick, lent);
            let base = bucket_base(side, tick, version, lent);
            out.extend((0..BUCKET_WORDS).map(|k| add(&base, k)));
        }
        let data = tick_data_base(side, tick, &loan_version(&s.word(&slots.tick_version)));
        out.extend((0..TICK_DATA_WORDS).map(|k| add(&data, k)));
        out.extend([slots.versions, slots.exec_map, slots.loan_map, slots.tick_version]);
    }
    out
}

/// Every entity of one tick, by name: the cell, both exec ticks, both loan ticks.
fn tick_entities(s: &impl Slots, tick: i32) -> Vec<Option<Attrs>> {
    let cell = cell(s, tick);
    let is_cell = cell.is_some();
    vec![
        cell,
        exec(s, 0, tick, is_cell),
        exec(s, 1, tick, is_cell),
        loan(s, 0, tick),
        loan(s, 1, tick),
    ]
}

/// The attribute changes from `before` to `after` of one entity: all created when it enters its
/// grid, all deleted when it leaves, the changed ones updated while it stays.
pub fn diff(before: Option<&Attrs>, after: Option<&Attrs>, out: &mut Vec<Attribute>) {
    let attribute = |name: &String, value: &Vec<u8>, change: ChangeType| Attribute {
        name: name.clone(),
        value: value.clone(),
        change: change.into(),
    };
    match (before, after) {
        (None, Some(after)) => {
            out.extend(
                after
                    .iter()
                    .map(|(n, v)| attribute(n, v, ChangeType::Creation)),
            );
        }
        (Some(before), None) => {
            out.extend(
                before
                    .keys()
                    .map(|n| attribute(n, &vec![], ChangeType::Deletion)),
            );
        }
        (Some(before), Some(after)) => out.extend(
            after
                .iter()
                .filter(|(name, value)| before.get(*name) != Some(*value))
                .map(|(n, v)| attribute(n, v, ChangeType::Update)),
        ),
        (None, None) => {}
    }
}

/// What one transaction did to a pair's attributes.
pub struct PairTxChanges {
    pub attributes: Vec<Attribute>,
    /// The swap pause after the transaction, when it changed (or, at creation, when it is on).
    pub paused: Option<bool>,
}

fn swap_paused(s: &impl Slots) -> bool {
    let field = PAIR_FIELDS
        .iter()
        .find(|f| f.sol == "pausedMask")
        .expect("PAIR_FIELDS holds pausedMask");
    let mut mask = [0u8; 8];
    mask.copy_from_slice(field_bytes(&s.word(&main_slot(field.slot)), field));
    u64::from_be_bytes(mask) & PAUSE_SWAP != 0
}

/// The attribute changes of one transaction of a pair: `writes` are the last values of the slots
/// it wrote, `before` the storage before it, `candidates` every tick the pair's logs named so far
/// (this transaction's included). At the pair's creation, `created`, every scalar is created.
pub fn pair_tx_changes(
    before: &impl Slots,
    writes: &HashMap<Word, Word>,
    candidates: &[i32],
    scalars: &HashMap<Word, Vec<(&'static str, &'static Field)>>,
    created: bool,
) -> PairTxChanges {
    let after = After { writes, before };
    let mut attributes = Vec::new();

    // scalars: at creation all of them, then those of each written slot
    let mut scalar_before = Attrs::new();
    let mut scalar_after = Attrs::new();
    for (slot, fields) in scalars {
        if !created && !writes.contains_key(slot) {
            continue;
        }
        let (old, new) = (before.word(slot), after.word(slot));
        for (prefix, field) in fields {
            scalar_before.extend(field_attributes(prefix, &old, field));
            scalar_after.extend(field_attributes(prefix, &new, field));
        }
    }
    diff((!created).then_some(&scalar_before), Some(&scalar_after), &mut attributes);

    // ticks: every candidate one of whose slots the transaction wrote
    let mut ticks = candidates.to_vec();
    ticks.sort_unstable();
    ticks.dedup();
    for tick in ticks {
        if !tick_slots(&after, tick)
            .iter()
            .any(|slot| writes.contains_key(slot))
        {
            continue;
        }
        let olds = if created { vec![None; 5] } else { tick_entities(before, tick) };
        let news = tick_entities(&after, tick);
        for (old, new) in olds.iter().zip(&news) {
            diff(old.as_ref(), new.as_ref(), &mut attributes);
        }
    }

    let paused_after = swap_paused(&after);
    let paused = if created {
        paused_after.then_some(true)
    } else {
        (swap_paused(before) != paused_after).then_some(paused_after)
    };
    PairTxChanges { attributes, paused }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{main_slot, token_slot};

    struct Map(HashMap<Word, Word>);

    impl Slots for Map {
        fn word(&self, slot: &Word) -> Word {
            self.0
                .get(slot)
                .copied()
                .unwrap_or([0; 32])
        }
    }

    fn with_byte(at: usize, value: u8) -> Word {
        let mut w = [0u8; 32];
        w[at] = value;
        w
    }

    #[test]
    fn creation_emits_every_scalar_with_its_width() {
        let empty = Map(HashMap::new());
        let changes = pair_tx_changes(&empty, &HashMap::new(), &[], &scalar_slots(), true);
        // 58 scalars, tick_grid as four, and 30 per token side
        assert_eq!(changes.attributes.len(), 57 + 4 + 2 * 30);
        assert!(changes
            .attributes
            .iter()
            .all(|a| a.change == ChangeType::Creation as i32));
        let width = |name: &str| {
            changes
                .attributes
                .iter()
                .find(|a| a.name == name)
                .map(|a| a.value.len())
        };
        assert_eq!(width("price_scale"), Some(32));
        assert_eq!(width("tick_buffer"), Some(2));
        assert_eq!(width("token1/lowest_tick"), Some(3));
        assert_eq!(width("tick_grid/min_tick"), Some(3));
        assert_eq!(changes.paused, None);
    }

    #[test]
    fn an_unchanged_field_of_a_written_slot_is_not_updated() {
        let slot = main_slot(19);
        let before = Map(HashMap::from([(slot, with_byte(23, 1))]));
        // lastUpdateTimestamp (offset 0, 8 bytes) changes, pausedMask (offset 8) loses PAUSE_SWAP
        let writes = HashMap::from([(slot, with_byte(31, 9))]);
        let changes = pair_tx_changes(&before, &writes, &[], &scalar_slots(), false);
        let names: Vec<&str> = changes
            .attributes
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(names, vec!["last_update_timestamp", "paused_mask"]);
        assert_eq!(changes.paused, Some(false));
    }

    #[test]
    fn a_tick_enters_and_leaves_its_grid() {
        let tick = -49;
        let side = 1;
        let versions = side_slots(side, tick).versions;
        // tick -49 is odd: its lent leg sits at shift 128, the tag in bits 128-131
        let tagged = with_byte(15, 13);
        let empty = Map(HashMap::new());
        let writes = HashMap::from([(versions, tagged)]);
        let entered = pair_tx_changes(&empty, &writes, &[tick], &scalar_slots(), false);
        assert_eq!(entered.attributes.len(), 27);
        assert!(entered
            .attributes
            .iter()
            .all(|a| a.change == ChangeType::Creation as i32 && a.name.starts_with("exec1/-49/")));

        let before = Map(writes);
        let cleared = HashMap::from([(versions, [0u8; 32])]);
        let left = pair_tx_changes(&before, &cleared, &[tick], &scalar_slots(), false);
        assert_eq!(left.attributes.len(), 27);
        assert!(left
            .attributes
            .iter()
            .all(|a| a.change == ChangeType::Deletion as i32));
    }

    #[test]
    fn a_tick_nobody_wrote_is_not_reread() {
        let before = Map(HashMap::from([(token_slot(0, 0), with_byte(31, 1))]));
        let writes = HashMap::from([(token_slot(0, 4), with_byte(31, 2))]);
        let changes = pair_tx_changes(&before, &writes, &[-49, 7], &scalar_slots(), false);
        let names: Vec<&str> = changes
            .attributes
            .iter()
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(names, vec!["token0/scaled_borrow"]);
    }

    /// `tickVersion` is a `uint232` alone in its slot: bits the version does not own are not read
    /// as version (no history so far holds a loan).
    #[test]
    fn a_loan_version_drops_the_top_24_bits() {
        let slots = side_slots(0, 7);
        let mut word = [0u8; 32];
        word[0] = 0xab;
        word[31] = 2;
        let writes = HashMap::from([(slots.tick_version, word)]);
        let changes = pair_tx_changes(&Map(HashMap::new()), &writes, &[7], &scalar_slots(), false);
        let version = changes
            .attributes
            .iter()
            .find(|a| a.name == "loans0/7/version")
            .expect("the tick enters its grid");
        let mut expected = vec![0u8; 29];
        expected[28] = 2;
        assert_eq!(version.value, expected);

        // the same bits over a zero version: the tick holds nothing and stays out
        let mut garbage = [0u8; 32];
        garbage[0] = 0xab;
        let writes = HashMap::from([(slots.tick_version, garbage)]);
        let changes = pair_tx_changes(&Map(HashMap::new()), &writes, &[7], &scalar_slots(), false);
        assert!(changes.attributes.is_empty());
    }

    /// A transaction that writes only a cell's words creates the cell, and puts its tick in both
    /// exec grids (a fill can flip the cell's proceeds onto either side).
    #[test]
    fn a_cell_write_alone_creates_the_cell_and_its_exec_ticks() {
        let tick = 4;
        let mut shares = [0u8; 32];
        shares[31] = 9;
        let writes = HashMap::from([(cell_base(tick), shares)]);
        let changes =
            pair_tx_changes(&Map(HashMap::new()), &writes, &[tick], &scalar_slots(), false);
        let created: Vec<&str> = changes
            .attributes
            .iter()
            .filter(|a| a.change == ChangeType::Creation as i32)
            .map(|a| a.name.as_str())
            .collect();
        assert_eq!(created.len(), 4 + 27 + 27);
        assert!(created.contains(&"cells/4/total_shares"));
        assert!(created.contains(&"exec0/4/populated"));
        assert!(created.contains(&"exec1/4/populated"));
    }

    /// A transaction that writes only a tick's bitmap word still updates `populated`.
    #[test]
    fn a_bitmap_write_alone_updates_populated() {
        let (side, tick) = (1, -49);
        let slots = side_slots(side, tick);
        // in the grid through its dead leg's tag (tick -49 is odd: the dead leg is bits 192-255)
        let before = Map(HashMap::from([(slots.versions, with_byte(7, 13))]));
        let index = bitmap_index(tick) & 0xff;
        let mut map_word = [0u8; 32];
        map_word[31 - (index / 8) as usize] = 1 << (index % 8);
        let writes = HashMap::from([(slots.exec_map, map_word)]);
        let changes = pair_tx_changes(&before, &writes, &[tick], &scalar_slots(), false);
        let updated: Vec<(&str, &[u8], i32)> = changes
            .attributes
            .iter()
            .map(|a| (a.name.as_str(), a.value.as_slice(), a.change))
            .collect();
        assert_eq!(updated, vec![("exec1/-49/populated", &[1u8][..], ChangeType::Update as i32)]);
    }
}
