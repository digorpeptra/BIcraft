//! `R$` relationship indexes: from-column data id → row of the to-table.
//!
//! The keys are never listed: those of the from column are read a part at a time from wherever they are
//! ([`FromKeys`]), those of the to-table where its rows are ([`ToRows`]), and beside them a row takes ten bytes, or
//! eight when the keys are whole numbers close together ([`Rows`]).

use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Mutex, PoisonError};

use super::collation::TextEquivalence;
use super::{BLANK_DATA_ID, SystemColumn, SystemTableData, SystemTableError, SystemTableKind, check_rows};
use crate::bitpack;
use crate::coded::mixed;
use crate::encode::on_threads;
use crate::{CellRef, CellValue};

/// A built relationship index (`R$` system table plus the `RelationshipIndexStorage` facts).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationshipIndex {
    /// The `R$` table: one `INDEX` column.
    pub table: SystemTableData,
    /// Non-blank from-column values that have no matching to-row (referential-integrity
    /// violations; `RelationshipIndexStorage.Flags` was 1 when this is non-zero, 0 otherwise).
    pub unmatched: u64,
}

impl RelationshipIndex {
    /// `RelationshipIndexStorage.RecordCount`: entries of the index.
    pub fn record_count(&self) -> u64 {
        self.table.record_count()
    }

    /// Logical index: for each data id of the from column (0 ..= last id), the 0-based row of
    /// the to-table with the same key, or −1 (ids 0–2, blank, and keys missing on the to side).
    pub fn index(&self) -> Vec<i64> {
        self.table
            .column("INDEX")
            .map(SystemColumn::logical_values)
            .unwrap_or_default()
    }
}

/// Longest index made whatever the number of keys.
const SHORT_INDEX: usize = 1 << 22;

/// Most entries of a longer index for each key.
const MAX_SPARSENESS: usize = 64;

/// Every distinct data id of the column an index is made for, with its value (blank: id 2), read in parts by several
/// threads.
pub trait FromKeys: Sync {
    /// How many parts they are read in.
    fn parts(&self) -> usize;

    /// Gives `each` the ids and the values of the part `part`, or says why they cannot be read.
    fn read(&self, part: usize, each: &mut dyn FnMut(u32, CellRef<'_>)) -> Result<(), String>;

    /// How many they are, about, and the largest id.
    fn count_and_last(&self) -> (usize, u32);
}

/// The to column's value on each row of the to-table, in storage row order (partitions concatenated).
pub trait ToRows: Sync {
    fn rows(&self) -> usize;

    /// The value of row `row`, of those there are.
    fn value(&self, row: usize) -> CellRef<'_>;
}

impl FromKeys for [(u32, CellValue)] {
    fn parts(&self) -> usize {
        self.len().div_ceil(SOUGHT)
    }

    fn read(&self, part: usize, each: &mut dyn FnMut(u32, CellRef<'_>)) -> Result<(), String> {
        let from = part.saturating_mul(SOUGHT);
        let to = from.saturating_add(SOUGHT).min(self.len());
        for (id, value) in self.get(from..to).unwrap_or_default() {
            each(*id, value.into());
        }
        Ok(())
    }

    fn count_and_last(&self) -> (usize, u32) {
        (self.len(), self.iter().map(|(id, _)| *id).max().unwrap_or(0))
    }
}

impl ToRows for [CellValue] {
    fn rows(&self) -> usize {
        self.len()
    }

    #[inline]
    fn value(&self, row: usize) -> CellRef<'_> {
        self.get(row).map_or(CellRef::Null, CellRef::from)
    }
}

/// [`build_index_of`] of keys and rows held as cells.
pub fn build_relationship_index<K: TextEquivalence + Sync + ?Sized>(
    from: &[(u32, CellValue)],
    to_rows: &[CellValue],
    text: &K,
) -> Result<RelationshipIndex, SystemTableError> {
    build_index_of(from, to_rows, text)
}

/// Builds the relationship index of a relationship `from` → `to`: the "many" side, or either side of a one-to-one
/// relationship, to the rows of the other.
///
/// Keys match when the values are equal: numbers by value, strings when `text` gives them the
/// same key. Analysis Services matches the stored text of both columns as it identifies values in
/// a column, so pass the model's [`super::TextStorage`] (en-US: `a` = `A` but `à` ≠ `À`); a
/// [`super::Collation`] gives linguistic equivalence. Blank never matches. If the to
/// column holds a key twice, the first row wins. A one-to-one relationship has one index per
/// direction (`RelationshipStorageID` and `RelationshipStorage2ID`).
///
/// The index has an entry for each number up to the largest data id. Ids far more spread than their
/// number ([`crate::encode::far_apart`] tells a writer when to give the column a dictionary instead)
/// are refused before it is allocated.
pub fn build_index_of<F, R, K>(from: &F, to: &R, text: &K) -> Result<RelationshipIndex, SystemTableError>
where
    F: FromKeys + ?Sized,
    R: ToRows + ?Sized,
    K: TextEquivalence + Sync + ?Sized,
{
    check_rows(to.rows())?;
    let (keys, last) = from.count_and_last();
    let last = last.max(BLANK_DATA_ID);
    let len = usize::try_from(last)
        .ok()
        .and_then(|m| m.checked_add(1))
        .ok_or(SystemTableError::TooManyRows(usize::MAX))?;
    if len > keys.saturating_mul(MAX_SPARSENESS).max(SHORT_INDEX) {
        return Err(SystemTableError::IndexTooLong { keys, last });
    }
    check_rows(len)?;
    // The width fits any row of the to-table (stored row + 1 ≤ its row count), not just the
    // rows referenced: observed on 200 engine-written indexes whose keys reach only the first
    // rows of the to-table.
    let to_count = u32::try_from(to.rows()).map_err(|_| SystemTableError::TooManyRows(to.rows()))?;
    let rows = Rows::of(to, text);
    // stored with a bias of one: 0 for an id without a row
    let stored: Vec<AtomicU32> = std::iter::repeat_with(AtomicU32::default).take(len).collect();
    let found = on_threads(from.parts(), |part| rows.find(from, part, &stored));
    let mut unmatched = 0u64;
    for part in found {
        unmatched = unmatched.saturating_add(part?);
    }
    drop(rows);
    let stored: Vec<u32> = stored.into_iter().map(AtomicU32::into_inner).collect();
    let width = bitpack::width_for(stored.iter().copied().max().unwrap_or(0).max(to_count));
    Ok(RelationshipIndex {
        table: SystemTableData {
            kind: SystemTableKind::RelationshipIndex,
            columns: vec![SystemColumn::new("INDEX", stored, -1, width, 3)],
            records_per_segment: (len as u64).max(1),
        },
        unmatched,
    })
}

/// The row of a key the to-table does not have (a table has fewer rows).
const NO_ROW: u32 = u32::MAX;

/// Keys a thread reads at once.
const SOUGHT: usize = if cfg!(test) { 2 } else { 1 << 14 };

/// Keys looked for together: the places of them all are read, then what is there, so that the processor waits for
/// several at once.
const TOGETHER: usize = if cfg!(test) { 3 } else { 256 };

/// Rows of a part of the table of places, about, and the most parts: each is filled by one thread, which goes through
/// all the rows for its own.
const PLACED: usize = if cfg!(test) { 3 } else { 1 << 18 };
const MOST_PARTS: usize = 64;

/// A key that is no text: numbers of one value are one key, whatever they are stored as.
type Plain = (u8, u64);

/// The first row of the to-table that holds each key.
struct Rows<'r, R: ?Sized, K: ?Sized> {
    to: &'r R,
    text: &'r K,
    places: Places,
}

enum Places {
    /// Whole numbers close together: the row of each from `least` on.
    Near {
        least: u64,
        rows: Vec<u32>,
    },
    Hashed(Hashed),
}

/// Rows by the hash of their keys, in open addressing. The hash is another at each run: no file can be made so that
/// its keys all fall in one place.
struct Hashed {
    seeds: RandomState,
    seed: u64,
    /// The hash of each row's key; a blank's is not placed.
    hashes: Vec<u32>,
    /// Where each part of the slots starts, and where the last one ends.
    starts: Vec<usize>,
    /// Rows, [`NO_ROW`] for a free slot: half as many again as there are keys in each part.
    slots: Vec<u32>,
}

impl Hashed {
    fn hash<K: TextEquivalence + ?Sized>(&self, value: CellRef<'_>, text: &K) -> Option<u32> {
        Some(match plain(value) {
            Some(key) => self.hash_plain(key),
            None => {
                let CellRef::Text(t) = value else {
                    return None;
                };
                (self.seeds.hash_one(text.text_key(t)) >> 32) as u32
            }
        })
    }

    #[inline]
    fn hash_plain(&self, (class, bits): Plain) -> u32 {
        (mixed(bits ^ self.seed.rotate_left(class.into())) >> 32) as u32
    }

    /// The part a hash falls in, of `parts`, and where in it, as a share of 2^32.
    #[inline]
    fn part_of(hash: u32, parts: usize) -> (usize, u32) {
        let at = u64::from(hash).wrapping_mul(parts as u64);
        ((at >> 32) as usize, at as u32)
    }

    /// The slots of the part a hash falls in, and the first one looked at.
    #[inline]
    fn place(&self, hash: u32) -> (&[u32], usize) {
        let (part, share) = Self::part_of(hash, self.starts.len().saturating_sub(1));
        let from = self.starts.get(part).copied().unwrap_or(0);
        let to = self.starts.get(part.saturating_add(1)).copied().unwrap_or(from);
        let slots = self.slots.get(from..to).unwrap_or_default();
        (slots, first_slot(share, slots.len()))
    }

    /// The first row whose hash is `hash` and that is the `same` key.
    #[inline]
    fn row(&self, hash: u32, same: impl Fn(u32) -> bool) -> u32 {
        let (slots, first) = self.place(hash);
        let (before, after) = slots.split_at(first.min(slots.len()));
        for row in after.iter().chain(before) {
            if *row == NO_ROW {
                break;
            }
            if self.hashes.get(*row as usize) == Some(&hash) && same(*row) {
                return *row;
            }
        }
        NO_ROW
    }
}

/// The slot, of `slots`, for a hash at `share` of its part.
#[inline]
fn first_slot(share: u32, slots: usize) -> usize {
    (u64::from(share).wrapping_mul(slots as u64) >> 32) as usize
}

impl<'r, R: ToRows + ?Sized, K: TextEquivalence + Sync + ?Sized> Rows<'r, R, K> {
    fn of(to: &'r R, text: &'r K) -> Self {
        let places = Self::near(to).unwrap_or_else(|| Places::Hashed(Self::hashed(to, text)));
        Rows { to, text, places }
    }

    /// The rows by their keys, when these are whole numbers in a range that takes less than their hashes.
    fn near(to: &R) -> Option<Places> {
        let (mut least, mut last) = (u64::MAX, 0u64);
        for row in 0..to.rows() {
            match plain(to.value(row)) {
                Some((WHOLE, n)) => (least, last) = (least.min(n), last.max(n)),
                None if matches!(to.value(row), CellRef::Null) => {}
                _ => return None,
            }
        }
        let most = to.rows().saturating_mul(2).saturating_add(1024);
        let range = usize::try_from(last.checked_sub(least)?)
            .ok()
            .filter(|r| *r < most)?;
        let mut rows = vec![NO_ROW; range.saturating_add(1)];
        for row in 0..to.rows() {
            if let Some((_, n)) = plain(to.value(row))
                && let Ok(at) = usize::try_from(n.saturating_sub(least))
                && let Some(slot) = rows.get_mut(at)
                && *slot == NO_ROW
            {
                *slot = u32::try_from(row).unwrap_or(NO_ROW);
            }
        }
        Some(Places::Near { least, rows })
    }

    fn hashed(to: &R, text: &K) -> Hashed {
        let seeds = RandomState::new();
        let mut all = Hashed {
            seed: seeds.build_hasher().finish(),
            seeds,
            hashes: Vec::new(),
            starts: Vec::new(),
            slots: Vec::new(),
        };
        let parts = (to.rows() / PLACED).clamp(1, MOST_PARTS);
        let mut hashes = vec![0u32; to.rows()];
        // (blanks are few or none: a list of them)
        let some: Vec<Mutex<&mut [u32]>> = hashes.chunks_mut(SOUGHT).map(Mutex::new).collect();
        let made = on_threads(some.len(), |i| {
            let from = i.saturating_mul(SOUGHT);
            let mut counts = vec![0usize; parts];
            let mut blanks = Vec::new();
            if let Some(out) = some.get(i) {
                let mut out = out.lock().unwrap_or_else(PoisonError::into_inner);
                for (out, row) in out.iter_mut().zip(from..) {
                    let Some(hash) = all.hash(to.value(row), text) else {
                        blanks.push(row);
                        continue;
                    };
                    *out = hash;
                    if let Some(n) = counts.get_mut(Hashed::part_of(hash, parts).0) {
                        *n = n.saturating_add(1);
                    }
                }
            }
            (counts, blanks)
        });
        drop(some);
        let mut counts = vec![0usize; parts];
        let mut blanks = Vec::new();
        for (some, none) in made {
            for (all, n) in counts.iter_mut().zip(some) {
                *all = all.saturating_add(n);
            }
            blanks.extend(none);
        }
        let mut end = 0usize;
        all.starts.push(0);
        for n in &counts {
            end = end.saturating_add(n / 2).saturating_add(*n).saturating_add(1);
            all.starts.push(end);
        }
        let mut slots = vec![NO_ROW; end];
        let mut rest = slots.as_mut_slice();
        let mut shares = Vec::with_capacity(parts);
        for n in &counts {
            let (now, after) =
                rest.split_at_mut((n / 2).saturating_add(*n).saturating_add(1).min(rest.len()));
            shares.push(Mutex::new(now));
            rest = after;
        }
        on_threads(parts, |part| {
            let Some(slots) = shares.get(part) else {
                return;
            };
            let mut slots = slots.lock().unwrap_or_else(PoisonError::into_inner);
            let mut blanks = blanks.iter().peekable();
            for (row, &hash) in (0u32..).zip(&hashes) {
                let (of, share) = Hashed::part_of(hash, parts);
                if of != part {
                    continue;
                }
                while blanks.next_if(|b| **b < row as usize).is_some() {}
                if blanks.peek().is_some_and(|b| **b == row as usize) {
                    continue;
                }
                let mut at = first_slot(share, slots.len());
                while let Some(slot) = slots.get_mut(at) {
                    if *slot == NO_ROW {
                        *slot = row;
                        break;
                    }
                    let there = *slot as usize;
                    // (the first row of a key stays)
                    if hashes.get(there) == Some(&hash)
                        && same_key(to.value(there), to.value(row as usize), text)
                    {
                        break;
                    }
                    at = at.saturating_add(1);
                    if at >= slots.len() {
                        at = 0;
                    }
                }
            }
        });
        drop(shares);
        all.hashes = hashes;
        all.slots = slots;
        all
    }

    /// Writes the row of each key of a part of `from`, plus one, at its id in `stored`; how many have none, the
    /// blank apart.
    fn find<F: FromKeys + ?Sized>(
        &self,
        from: &F,
        part: usize,
        stored: &[AtomicU32],
    ) -> Result<u64, SystemTableError> {
        let mut unmatched = 0u64;
        let mut reserved = None;
        let mut put = |id: u32, row: u32| {
            if let Some(slot) = stored.get(id as usize) {
                slot.store(row.wrapping_add(1), Ordering::Relaxed);
            }
            unmatched = unmatched.saturating_add(u64::from(row == NO_ROW));
        };
        let mut waiting: Vec<(u32, u32, Plain)> = Vec::with_capacity(TOGETHER);
        let read = from.read(part, &mut |id, value| {
            if id < BLANK_DATA_ID {
                reserved.get_or_insert(id);
                return;
            }
            let key = plain(value);
            match (&self.places, key, value) {
                (Places::Near { least, rows }, Some((WHOLE, n)), _) => {
                    let at = n.checked_sub(*least).and_then(|at| usize::try_from(at).ok());
                    put(id, at.and_then(|at| rows.get(at)).copied().unwrap_or(NO_ROW));
                }
                (_, _, CellRef::Null) => {}
                (Places::Near { .. }, ..) => put(id, NO_ROW),
                (Places::Hashed(all), Some(key), _) => {
                    waiting.push((id, all.hash_plain(key), key));
                    if waiting.len() >= TOGETHER {
                        self.placed(all, &mut waiting, &mut put);
                    }
                }
                (Places::Hashed(all), None, _) => {
                    let hash = all.hash(value, self.text).unwrap_or(0);
                    let same = |row: u32| same_key(self.to.value(row as usize), value, self.text);
                    put(id, all.row(hash, same));
                }
            }
        });
        if let Places::Hashed(all) = &self.places {
            self.placed(all, &mut waiting, &mut put);
        }
        read.map_err(SystemTableError::Unread)?;
        match reserved {
            Some(id) => Err(SystemTableError::ReservedDataId(id)),
            None => Ok(unmatched),
        }
    }

    /// Looks for the keys `waiting`, (id, hash, key), and empties them.
    fn placed(&self, all: &Hashed, waiting: &mut Vec<(u32, u32, Plain)>, put: &mut impl FnMut(u32, u32)) {
        let mut first = [NO_ROW; TOGETHER];
        for (first, (_, hash, _)) in first.iter_mut().zip(waiting.iter()) {
            let (slots, at) = all.place(*hash);
            *first = slots.get(at).copied().unwrap_or(NO_ROW);
        }
        let mut alike = [false; TOGETHER];
        for ((alike, first), (_, hash, _)) in alike.iter_mut().zip(&first).zip(waiting.iter()) {
            *alike = all.hashes.get(*first as usize) == Some(hash);
        }
        let same = |row: u32, key: Plain| plain(self.to.value(row as usize)) == Some(key);
        for ((id, hash, key), (first, alike)) in waiting.drain(..).zip(first.into_iter().zip(alike)) {
            let row = match first {
                NO_ROW => NO_ROW,
                _ if alike && same(first, key) => first,
                _ => all.row(hash, |row| same(row, key)),
            };
            put(id, row);
        }
    }
}

/// Whether two values, neither of them blank, are one key.
fn same_key<K: TextEquivalence + ?Sized>(a: CellRef<'_>, b: CellRef<'_>, text: &K) -> bool {
    match (a, b) {
        (CellRef::Text(a), CellRef::Text(b)) => a == b || text.text_key(a) == text.text_key(b),
        _ => plain(a).is_some_and(|a| plain(b) == Some(a)),
    }
}

/// The class of the keys that are whole numbers ([`Plain`]).
const WHOLE: u8 = 0;

/// The key of a value that is neither a blank nor a text. A whole number is a [`WHOLE`] one however it is stored.
#[inline]
fn plain(value: CellRef<'_>) -> Option<Plain> {
    let whole = |n: i64| (WHOLE, n as u64 ^ (1 << 63));
    let real = |r: f64| match r.fract() == 0.0 && (i64::MIN as f64..-(i64::MIN as f64)).contains(&r) {
        true => whole(r as i64),
        false => (1, r.to_bits()),
    };
    Some(match value {
        CellRef::Null | CellRef::Text(_) => return None,
        CellRef::Int(n) => whole(n),
        CellRef::Bool(b) => (2, u64::from(b)),
        CellRef::Decimal(d) if d % 10_000 == 0 => whole(d / 10_000),
        CellRef::Decimal(d) => real(d as f64 / 10_000.0),
        CellRef::Real(r) | CellRef::DateTime(r) => real(r),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::system::{Collation, TextStorage};

    #[test]
    fn maps_ids_to_rows_plus_one() {
        // to rows: 3, 1, 5, 2, 4
        let to: Vec<CellValue> = [3, 1, 5, 2, 4].iter().map(|&v| CellValue::Int(v)).collect();
        let from = [
            (3, CellValue::Int(2)),
            (4, CellValue::Int(7)),
            (5, CellValue::Int(1)),
            (2, CellValue::Null),
        ];
        let r = build_relationship_index(&from, &to, &Collation::default()).unwrap();
        assert_eq!(r.index(), [-1, -1, -1, 3, -1, 1]);
        assert_eq!(r.table.columns[0].values, [0, 0, 0, 4, 0, 2]);
        assert_eq!(r.table.columns[0].width, 3);
        assert_eq!(r.unmatched, 1);
    }

    #[test]
    fn an_index_far_longer_than_its_keys_is_not_made() {
        let from = [(3, CellValue::Int(3)), (u32::MAX - 1, CellValue::Int(9))];
        let r = build_relationship_index(&from, &[CellValue::Int(3)], &Collation::default());
        assert!(
            matches!(r, Err(SystemTableError::IndexTooLong { keys: 2, .. })),
            "{r:?}"
        );
    }

    /// G838: whichever way the rows are found (numbers close together, hashes of numbers, of texts), each id has the
    /// first row whose key is its value's.
    #[test]
    fn every_way_finds_the_first_row_of_each_key() {
        let text = TextStorage::for_culture("en-US", false);
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut ways = [0; 3];
        for round in 0..2_000 {
            // (few numbers, far ones, numbers of all kinds, texts, texts among numbers)
            let kind = round % 5;
            let mut value = || match (kind, next(12)) {
                (_, 0) => CellValue::Null,
                (0, n) => CellValue::Int(n as i64 - 5),
                (1, n) => CellValue::Int((n as i64 - 6) * 700_000_000_000_000_000),
                (2, n @ 1..4) => CellValue::Real(n as f64 / 2.0),
                (2, n @ 4..6) => CellValue::Decimal(n as i64 * 5_000),
                (2, 6) => CellValue::Bool(true),
                (2, 7) => CellValue::Real(f64::NAN),
                (2, 8) => CellValue::DateTime(-0.0),
                (4, n @ 1..6) => CellValue::Int(n as i64),
                (3 | 4, n) => CellValue::Text(["a", "A", "b", "é", "É", "1"][n as usize % 6].into()),
                (_, n) => CellValue::Int(n as i64),
            };
            let to: Vec<CellValue> = (0..9).map(|_| value()).collect();
            let from: Vec<(u32, CellValue)> = (3..12)
                .map(|id| (id, value()))
                .filter(|(_, v)| !matches!(v, CellValue::Null))
                .chain([(2, CellValue::Null)])
                .collect();
            let texts = to.iter().any(|v| matches!(v, CellValue::Text(_)));
            ways[match Rows::of(to.as_slice(), &text).places {
                Places::Near { .. } => 0,
                Places::Hashed(_) if !texts => 1,
                Places::Hashed(_) => 2,
            }] += 1;
            let r = build_relationship_index(&from, &to, &text).unwrap();
            let last = from.iter().map(|(id, _)| *id).max().unwrap();
            let mut want = vec![-1i64; last as usize + 1];
            let mut unmatched = 0;
            for (id, v) in &from {
                if matches!(v, CellValue::Null) {
                    continue;
                }
                match to.iter().position(|t| same_key(t.into(), v.into(), &text)) {
                    Some(row) => want[*id as usize] = row as i64,
                    None => unmatched += 1,
                }
            }
            assert_eq!((r.index(), r.unmatched), (want, unmatched), "{from:?} {to:?}");
        }
        assert!(ways.iter().all(|n| *n > 300), "{ways:?}");
    }

    #[test]
    fn string_keys_ignore_case() {
        let to = [CellValue::Text("abc".into()), CellValue::Text("Déf".into())];
        let from = [
            (3, CellValue::Text("ABC".into())),
            (4, CellValue::Text("déf".into())),
            (5, CellValue::Text("DEF".into())),
        ];
        let r = build_relationship_index(&from, &to, &Collation::default()).unwrap();
        assert_eq!(r.index(), [-1, -1, -1, 0, 1, -1]);
    }

    #[test]
    fn stored_text_keys_follow_the_culture() {
        let t = |s: &str| CellValue::Text(s.into());
        // en-US: only ASCII case merges, so `À` and `à` are two keys; the stored (trimmed)
        // values of both sides are compared.
        let to = [t("À"), t("à"), t("a"), t("Ω")];
        let from = [(3, t("à")), (4, t("À")), (5, t("A")), (6, t("ω"))];
        let us = TextStorage::for_culture("en-US", false);
        let r = build_relationship_index(&from, &to, &us).unwrap();
        assert_eq!(r.index(), [-1, -1, -1, 1, 0, 2, -1]);
        assert_eq!(r.unmatched, 1);
        // fr-FR: case variants are one value.
        let fr = TextStorage::for_culture("fr-FR", false);
        let r = build_relationship_index(&from, &[t("À"), t("Ω")], &fr).unwrap();
        assert_eq!(r.index(), [-1, -1, -1, 0, 0, -1, 1]);
    }
}
