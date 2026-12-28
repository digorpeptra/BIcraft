//! `R$` relationship indexes: from-column data id → row of the to-table.

use std::collections::HashMap;

use super::collation::{EquivalenceKey, TextEquivalence};
use super::sorting::sort_on_threads;
use super::{BLANK_DATA_ID, SystemColumn, SystemTableData, SystemTableError, SystemTableKind, check_rows};
use crate::CellValue;
use crate::bitpack;
use crate::encode::on_threads;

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

/// Builds the relationship index of a relationship `from` → `to`.
///
/// - `from`: every distinct data id of the from column (the "many" side, or either side of a
///   one-to-one relationship) with its value; blank is data id 2.
/// - `to_rows`: the to column's value on each row of the to-table, in storage row order
///   (partitions concatenated).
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
pub fn build_relationship_index<K: TextEquivalence + Sync + ?Sized>(
    from: &[(u32, CellValue)],
    to_rows: &[CellValue],
    text: &K,
) -> Result<RelationshipIndex, SystemTableError> {
    check_rows(to_rows.len())?;
    if let Some((id, _)) = from.iter().find(|(id, _)| *id < BLANK_DATA_ID) {
        return Err(SystemTableError::ReservedDataId(*id));
    }
    let max_id = from
        .iter()
        .map(|(id, _)| *id)
        .max()
        .unwrap_or(BLANK_DATA_ID)
        .max(BLANK_DATA_ID);
    let len = usize::try_from(max_id)
        .ok()
        .and_then(|m| m.checked_add(1))
        .ok_or(SystemTableError::TooManyRows(usize::MAX))?;
    if len > from.len().saturating_mul(MAX_SPARSENESS).max(SHORT_INDEX) {
        let keys = from.len();
        return Err(SystemTableError::IndexTooLong { keys, last: max_id });
    }
    check_rows(len)?;
    // The width fits any row of the to-table (stored row + 1 ≤ its row count), not just the
    // rows referenced: observed on 200 engine-written indexes whose keys reach only the first
    // rows of the to-table.
    let to_count = u32::try_from(to_rows.len()).map_err(|_| SystemTableError::TooManyRows(to_rows.len()))?;
    let found = Rows::of(to_rows, text).find(from, text);
    // stored with a bias of one: 0 for an id without a row
    let mut stored = vec![0u32; len];
    let mut unmatched = 0u64;
    for ((id, value), row) in from.iter().zip(found) {
        if let Some(slot) = stored.get_mut(*id as usize) {
            *slot = row.wrapping_add(1);
        }
        unmatched += u64::from(row == NO_ROW && !matches!(value, CellValue::Null));
    }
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

/// Keys whose rows a thread looks for at once.
const SOUGHT: usize = if cfg!(test) { 2 } else { 1 << 14 };

/// Texts whose keys are held together, in parts of [`SOUGHT`].
const KEYED: usize = 64;

/// A key that is no text, ordered: numbers of one value are one key, whatever they are stored as.
type Plain = (u8, u64);

/// The first row of the to-table that holds each key.
enum Rows {
    /// Whole numbers close together: the row of each from `least` on.
    Near { least: u64, rows: Vec<u32> },
    /// Keys that are no texts, in order, each with its row.
    Sorted(Vec<(Plain, u32)>),
    /// Texts, or texts and other keys.
    Hashed(HashMap<KeyValue, u32>),
}

impl Rows {
    fn of<K: TextEquivalence + Sync + ?Sized>(to_rows: &[CellValue], text: &K) -> Rows {
        if to_rows.iter().any(|v| matches!(v, CellValue::Text(_))) {
            return Rows::hashed(to_rows, text);
        }
        let keys = || {
            let rows = to_rows.iter().zip(0u32..);
            rows.filter_map(|(v, row)| Some((KeyValue::plain(v)?, row)))
        };
        let ends = keys().try_fold((u64::MAX, 0u64), |(lo, hi), ((class, n), _)| {
            (class == WHOLE).then(|| (lo.min(n), hi.max(n)))
        });
        // (a table of four bytes a number takes less than the sorted keys up to so many a key)
        let most = to_rows.len().saturating_mul(4).saturating_add(1024);
        if let Some((least, last)) = ends
            && let Some(range) = usize::try_from(last.saturating_sub(least))
                .ok()
                .filter(|r| *r < most)
        {
            let mut rows = vec![NO_ROW; range.saturating_add(1)];
            for ((_, n), row) in keys() {
                let slot = usize::try_from(n.saturating_sub(least)).ok();
                if let Some(slot) = slot.and_then(|at| rows.get_mut(at))
                    && *slot == NO_ROW
                {
                    *slot = row;
                }
            }
            return Rows::Near { least, rows };
        }
        let mut sorted: Vec<(Plain, u32)> = Vec::with_capacity(to_rows.len());
        sorted.extend(keys());
        sort_on_threads(&mut sorted);
        // (the first row of each)
        sorted.dedup_by_key(|(key, _)| *key);
        Rows::Sorted(sorted)
    }

    fn hashed<K: TextEquivalence + Sync + ?Sized>(to_rows: &[CellValue], text: &K) -> Rows {
        let mut rows = HashMap::with_capacity(to_rows.len());
        let mut row = 0u32;
        for some in to_rows.chunks(SOUGHT.saturating_mul(KEYED)) {
            let parts: Vec<&[CellValue]> = some.chunks(SOUGHT).collect();
            let keys = on_threads(parts.len(), |i| {
                let part = parts.get(i).copied().unwrap_or_default();
                part.iter().map(|v| KeyValue::of(v, text)).collect::<Vec<_>>()
            });
            for key in keys.into_iter().flatten() {
                if let Some(key) = key {
                    rows.entry(key).or_insert(row);
                }
                row = row.saturating_add(1);
            }
        }
        Rows::Hashed(rows)
    }

    /// The row of each key of `from`, or [`NO_ROW`].
    fn find<K: TextEquivalence + Sync + ?Sized>(&self, from: &[(u32, CellValue)], text: &K) -> Vec<u32> {
        if let Rows::Sorted(rows) = self {
            return joined(rows, from);
        }
        let parts: Vec<&[(u32, CellValue)]> = from.chunks(SOUGHT).collect();
        let row = |value: &CellValue| match self {
            Rows::Near { least, rows } => match KeyValue::plain(value) {
                Some((WHOLE, n)) => {
                    let at = n.checked_sub(*least).and_then(|at| usize::try_from(at).ok());
                    at.and_then(|at| rows.get(at)).copied()
                }
                _ => None,
            },
            Rows::Sorted(_) => None,
            Rows::Hashed(rows) => KeyValue::of(value, text).and_then(|key| rows.get(&key).copied()),
        };
        let found = on_threads(parts.len(), |i| {
            let part = parts.get(i).copied().unwrap_or_default();
            part.iter()
                .map(|(_, v)| row(v).unwrap_or(NO_ROW))
                .collect::<Vec<u32>>()
        });
        found.concat()
    }
}

/// [`Rows::find`] among the sorted keys `rows`: the keys sought are sorted too, and both are gone through
/// together, where a search for each would read places far apart.
fn joined(rows: &[(Plain, u32)], from: &[(u32, CellValue)]) -> Vec<u32> {
    let mut sought: Vec<(Plain, u32)> = Vec::with_capacity(from.len());
    let places = from.iter().zip(0u32..);
    sought.extend(places.filter_map(|((_, v), place)| Some((KeyValue::plain(v)?, place))));
    sort_on_threads(&mut sought);
    let parts: Vec<&[(Plain, u32)]> = sought.chunks(SOUGHT).collect();
    let found = on_threads(parts.len(), |i| {
        let part = parts.get(i).copied().unwrap_or_default();
        let first = part.first().map(|(key, _)| *key);
        let at = rows.partition_point(|(key, _)| Some(*key) < first);
        let mut rows = rows.get(at..).unwrap_or_default().iter().peekable();
        let row = |(key, place): &(Plain, u32)| {
            while rows.next_if(|(k, _)| k < key).is_some() {}
            let row = rows.peek().filter(|(k, _)| k == key);
            (*place, row.map_or(NO_ROW, |(_, row)| *row))
        };
        part.iter().map(row).collect::<Vec<_>>()
    });
    let mut out = vec![NO_ROW; from.len()];
    for (place, row) in found.into_iter().flatten() {
        if let Some(slot) = out.get_mut(place as usize) {
            *slot = row;
        }
    }
    out
}

/// The class of the keys that are whole numbers ([`Plain`]).
const WHOLE: u8 = 0;

/// A hashable join key.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum KeyValue {
    Int(i64),
    Real(u64),
    Bool(bool),
    Text(EquivalenceKey),
}

impl KeyValue {
    fn of<K: TextEquivalence + ?Sized>(value: &CellValue, text: &K) -> Option<KeyValue> {
        match value {
            CellValue::Text(t) => Some(KeyValue::Text(text.text_key(t))),
            _ => KeyValue::untexted(value),
        }
    }

    /// The key of a value that is neither a blank nor a text.
    fn untexted(value: &CellValue) -> Option<KeyValue> {
        Some(match value {
            CellValue::Null | CellValue::Text(_) => return None,
            CellValue::Int(n) => KeyValue::Int(*n),
            CellValue::Bool(b) => KeyValue::Bool(*b),
            CellValue::Decimal(d) if d % 10_000 == 0 => KeyValue::Int(d / 10_000),
            CellValue::Decimal(d) => KeyValue::real(*d as f64 / 10_000.0),
            CellValue::Real(r) | CellValue::DateTime(r) => KeyValue::real(*r),
        })
    }

    /// [`KeyValue::untexted`], ordered.
    fn plain(value: &CellValue) -> Option<Plain> {
        Some(match KeyValue::untexted(value)? {
            KeyValue::Int(n) => (WHOLE, n as u64 ^ (1 << 63)),
            KeyValue::Real(bits) => (1, bits),
            KeyValue::Bool(b) => (2, u64::from(b)),
            KeyValue::Text(_) => return None,
        })
    }

    fn real(r: f64) -> KeyValue {
        if r.fract() == 0.0 && r.abs() < 9.0e18 {
            KeyValue::Int(r as i64)
        } else {
            KeyValue::Real(r.to_bits())
        }
    }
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

    /// G838: whichever way the rows are found (numbers close together, sorted keys, texts), each id has the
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
            ways[match Rows::of(&to, &text) {
                Rows::Near { .. } => 0,
                Rows::Sorted(_) => 1,
                Rows::Hashed(_) => 2,
            }] += 1;
            let r = build_relationship_index(&from, &to, &text).unwrap();
            let last = from.iter().map(|(id, _)| *id).max().unwrap();
            let mut want = vec![-1i64; last as usize + 1];
            let mut unmatched = 0;
            for (id, v) in &from {
                let Some(key) = KeyValue::of(v, &text) else {
                    continue;
                };
                match to
                    .iter()
                    .position(|t| KeyValue::of(t, &text).as_ref() == Some(&key))
                {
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
