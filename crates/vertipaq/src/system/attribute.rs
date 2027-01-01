//! `H$` attribute hierarchies: the sort order of a column's distinct values.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use super::sorting::{Placed, by_whole_keys, kept_of, sort_on_threads, sorted_texts, text_order};
use super::{
    BLANK_DATA_ID, Collation, SystemColumn, SystemTableData, SystemTableError, SystemTableKind, check_rows,
};
use crate::encode::on_threads;
use crate::{CellValue, CodedColumn, FIRST_DATA_ID, TextPool};

/// Texts whose units a thread counts at once.
const COUNTED: usize = 1 << 16;

/// Options of [`build_attribute_hierarchy_with`].
#[derive(Debug, Clone, Copy)]
pub struct AttributeHierarchyOptions<'a> {
    /// Sort-by column (`Column.SortByColumnID`): the sort value of each data id of the column
    /// (the value the sort-by column holds on the rows carrying that id). Members without an
    /// entry sort as blank. `None` sorts by the column's own values.
    pub sort_by: Option<&'a [(u32, CellValue)]>,
    /// Emit `ID_TO_POS` (hash-encoded columns, `MaterializationType` 0). Value-encoded columns
    /// only get `POS_TO_ID` (`MaterializationType` 1, plus a `.hidx` the caller writes).
    pub id_to_pos: bool,
}

impl Default for AttributeHierarchyOptions<'_> {
    fn default() -> Self {
        AttributeHierarchyOptions {
            sort_by: None,
            id_to_pos: true,
        }
    }
}

/// A built attribute hierarchy (`H$` system table plus the `AttributeHierarchyStorage` facts).
#[derive(Debug, Clone, PartialEq)]
pub struct AttributeHierarchy {
    /// The `H$` table: `POS_TO_ID` and, if requested, `ID_TO_POS`.
    pub table: SystemTableData,
    /// `AttributeHierarchyStorage.MaterializationType`: 0 with `ID_TO_POS`, 1 without.
    pub materialization_type: i64,
    /// `AttributeHierarchyStorage.DistinctDataCount`: the number of members (blank included).
    pub distinct_data_count: u64,
    /// `MinValue`: the first non-blank member in sort order (`None` if there is none).
    pub min_value: Option<CellValue>,
    /// `MaxValue`: the last non-blank member in sort order.
    pub max_value: Option<CellValue>,
    /// `StringValueMaxLength`: longest string member in UTF-16 units (0 for other types).
    pub string_value_max_length: u64,
    positions: OfMembers,
}

/// The positions of the members of a hierarchy, found when one is asked for unless they were before: they follow
/// from its members, so that two hierarchies of the same ones do not differ by them.
#[derive(Debug, Clone, Default)]
struct OfMembers(OnceLock<Positions>);

impl PartialEq for OfMembers {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The place of each data id in a list of distinct ones.
#[derive(Debug, Clone)]
enum Positions {
    /// By id, [`Positions::NONE`] for one not in the list: ids close together, as a column's are.
    Table(Vec<u32>),
    /// The ids in ascending order, each with its place: ids far apart.
    Sorted(Vec<(u32, u32)>),
}

impl Positions {
    const NONE: u32 = u32::MAX;

    /// `Err`: an id that is there twice.
    fn of(ids: &[u32]) -> Result<Positions, u32> {
        let len = ids.iter().max().map_or(0, |&m| m as usize).saturating_add(1);
        if len <= ids.len().saturating_mul(4).saturating_add(1024) {
            let mut table = vec![Self::NONE; len];
            for (p, id) in ids.iter().enumerate() {
                match table.get_mut(*id as usize) {
                    Some(slot) if *slot == Self::NONE => *slot = u32::try_from(p).unwrap_or(u32::MAX),
                    _ => return Err(*id),
                }
            }
            return Ok(Positions::Table(table));
        }
        let mut sorted: Vec<(u32, u32)> = ids.iter().copied().zip(0u32..).collect();
        // (the members of a value-encoded column are in the order of their ids)
        if !sorted.is_sorted() {
            sort_on_threads(&mut sorted);
        }
        let mut before = None;
        for (id, _) in &sorted {
            if before.replace(*id) == Some(*id) {
                return Err(*id);
            }
        }
        Ok(Positions::Sorted(sorted))
    }

    fn get(&self, id: u32) -> Option<u32> {
        match self {
            Positions::Table(t) => t.get(id as usize).copied().filter(|&p| p != Self::NONE),
            Positions::Sorted(s) => {
                let at = s.binary_search_by_key(&id, |(id, _)| *id).ok()?;
                s.get(at).map(|(_, p)| *p)
            }
        }
    }

    /// The places in the order of their ids.
    fn by_id(&self) -> Vec<u32> {
        match self {
            Positions::Table(t) => t.iter().copied().filter(|&p| p != Self::NONE).collect(),
            Positions::Sorted(s) => s.iter().map(|(_, p)| *p).collect(),
        }
    }
}

/// The same places, however they are held.
impl PartialEq for Positions {
    fn eq(&self, other: &Self) -> bool {
        let len = |p: &Positions| match p {
            Positions::Table(t) => t.iter().filter(|&&p| p != Self::NONE).count(),
            Positions::Sorted(s) => s.len(),
        };
        let held = |id: u32| self.get(id) == other.get(id);
        len(self) == len(other)
            && match self {
                Positions::Table(t) => (0..t.len()).all(|id| u32::try_from(id).is_ok_and(held)),
                Positions::Sorted(s) => s.iter().all(|(id, _)| held(*id)),
            }
    }
}

impl AttributeHierarchy {
    /// Sort position of a data id (`None` if it is not a member).
    pub fn position_of(&self, data_id: u32) -> Option<u32> {
        let none = |_| Positions::Sorted(Vec::new());
        let positions = self
            .positions
            .0
            .get_or_init(|| Positions::of(self.members()).unwrap_or_else(none));
        positions.get(data_id)
    }

    /// Member data ids in sort order: `members()[p]` is the data id at position `p`. The blank
    /// member (data id 2) is included when the column has blanks. They are held once, in the `H$` table.
    pub fn members(&self) -> &[u32] {
        let of = self.table.columns.first().map_or(&[][..], |c| &c.values);
        let count = usize::try_from(self.distinct_data_count).unwrap_or(usize::MAX);
        of.get(..count).unwrap_or_default()
    }

    /// Its `H$` table, all that is written of it: the rest is let go of.
    pub fn into_written(self) -> SystemTableData {
        self.table
    }

    /// The member order of a stored attribute hierarchy: the first `DistinctDataCount` values
    /// of its `H$` table's `POS_TO_ID` column (what [`super::build_user_hierarchy`] needs for a
    /// level). The `H$` table is rebuilt from `members` as written; the statistics
    /// (`min_value`, …) are left empty.
    pub fn from_members(members: Vec<u32>) -> Result<Self, SystemTableError> {
        check_rows(members.len())?;
        let positions = Positions::of(&members).map_err(SystemTableError::DuplicateDataId)?;
        let count = members.len() as u64;
        Ok(AttributeHierarchy {
            table: SystemTableData {
                kind: SystemTableKind::AttributeHierarchy,
                columns: vec![SystemColumn::new("POS_TO_ID", members, 0, 32, 7)],
                records_per_segment: count.max(1),
            },
            materialization_type: 0,
            distinct_data_count: count,
            min_value: None,
            max_value: None,
            string_value_max_length: 0,
            positions: OfMembers(positions.into()),
        })
    }
}

/// Builds the attribute hierarchy of a hash-encoded column sorted by its own values.
///
/// `entries` holds every distinct data id of the column with its value: blank is data id 2
/// with [`CellValue::Null`]. Equivalent shorthand for [`build_attribute_hierarchy_with`] with
/// default options.
pub fn build_attribute_hierarchy(
    entries: &[(u32, CellValue)],
    collation: &Collation,
) -> Result<AttributeHierarchy, SystemTableError> {
    build_attribute_hierarchy_with(entries, collation, &AttributeHierarchyOptions::default())
}

/// Builds an attribute hierarchy (see [`AttributeHierarchyOptions`]).
pub fn build_attribute_hierarchy_with(
    entries: &[(u32, CellValue)],
    collation: &Collation,
    options: &AttributeHierarchyOptions<'_>,
) -> Result<AttributeHierarchy, SystemTableError> {
    check_rows(entries.len())?;
    let mut max_id = BLANK_DATA_ID;
    let mut has_blank = false;
    for (id, value) in entries {
        if *id < BLANK_DATA_ID {
            return Err(SystemTableError::ReservedDataId(*id));
        }
        if (*id == BLANK_DATA_ID) != matches!(value, CellValue::Null) {
            return Err(SystemTableError::BlankMismatch(*id));
        }
        has_blank |= *id == BLANK_DATA_ID;
        max_id = max_id.max(*id);
    }
    let ids: Vec<u32> = entries.iter().map(|(id, _)| *id).collect();
    let places = Positions::of(&ids).map_err(SystemTableError::DuplicateDataId)?;
    let order = match options.sort_by {
        None => number_order(entries, &places).or_else(|| text_order(entries, collation)),
        Some(_) => None,
    };
    let order = order.unwrap_or_else(|| sorted_order(entries, collation, options));
    let members: Vec<u32> = order.iter().filter_map(|&i| ids.get(i).copied()).collect();
    let sorted = order.iter().filter_map(|&i| entries.get(i));
    let mut non_blank_members = sorted.filter(|(id, _)| *id != BLANK_DATA_ID);
    let ends = Ends {
        min_value: non_blank_members.clone().next().map(|(_, v)| v.clone()),
        max_value: non_blank_members.next_back().map(|(_, v)| v.clone()),
        longest: entries
            .iter()
            .filter_map(|(_, v)| match v {
                CellValue::Text(t) => Some(units_of(t)),
                _ => None,
            })
            .max()
            .unwrap_or(0),
    };
    drop((order, places, ids));
    let positions = Positions::of(&members).map_err(SystemTableError::DuplicateDataId)?;
    let positions = OfMembers(positions.into());
    hierarchy_of(members, (has_blank, max_id), ends, options.id_to_pos, positions)
}

/// The UTF-16 units of a text.
fn units_of(t: &str) -> u64 {
    if t.is_ascii() {
        t.len() as u64
    } else {
        t.encode_utf16().count() as u64
    }
}

/// The places of `texts` in the order of `collation`, for [`build_text_hierarchy`]: apart from it, since sorting
/// takes the most memory and needs nothing else of the column.
pub fn text_places(texts: &TextPool, collation: &Collation) -> Vec<u32> {
    let run = sorted_texts(texts, collation);
    let mut places = Vec::with_capacity(run.len().saturating_add(1));
    places.extend(run.into_iter().map(|(.., place)| place));
    places
}

/// [`build_attribute_hierarchy_with`] of a hash-encoded column of texts, sorted by their own values: `texts`
/// are its dictionary, in the order of their ids, and `places` theirs in the order of their values
/// ([`text_places`]); `has_blank`: some row is blank.
pub fn build_text_hierarchy(
    texts: &TextPool,
    places: Vec<u32>,
    has_blank: bool,
) -> Result<AttributeHierarchy, SystemTableError> {
    check_rows(texts.len().saturating_add(1))?;
    let text = |place: Option<&u32>| {
        let text = texts.get(*place? as usize)?;
        Some(CellValue::Text(text.to_string()))
    };
    let longest = on_threads(texts.len().div_ceil(COUNTED), |b| {
        let from = b.saturating_mul(COUNTED);
        let places = from..from.saturating_add(COUNTED).min(texts.len());
        let units = places.map(|place| texts.get(place).map_or(0, units_of));
        units.max().unwrap_or(0)
    });
    let ends = Ends {
        min_value: text(places.first()),
        max_value: text(places.last()),
        longest: longest.into_iter().max().unwrap_or(0),
    };
    let mut members = places;
    for place in &mut members {
        *place = place.saturating_add(FIRST_DATA_ID);
    }
    if has_blank {
        members.insert(0, BLANK_DATA_ID);
    }
    let last = u32::try_from(texts.len()).unwrap_or(u32::MAX);
    let max_id = last.saturating_add(FIRST_DATA_ID - 1);
    // (the places of a pool's texts are all different)
    hierarchy_of(members, (has_blank, max_id), ends, true, OfMembers::default())
}

/// The hierarchy of a column of numbers whose non-blank data ids, `members`, are in the order of their values:
/// those of a value-encoded column, ascending, or [`number_members`]. `ends`: the least and the greatest value.
/// [`build_attribute_hierarchy_with`] makes the same one of the entries.
pub fn build_ordered_hierarchy(
    mut members: Vec<u32>,
    has_blank: bool,
    ends: [Option<CellValue>; 2],
    id_to_pos: bool,
) -> Result<AttributeHierarchy, SystemTableError> {
    check_rows(members.len().saturating_add(1))?;
    let max_id = members.iter().copied().max().unwrap_or(BLANK_DATA_ID);
    if has_blank {
        members.insert(0, BLANK_DATA_ID);
    }
    let [min_value, max_value] = ends;
    let ends = Ends {
        min_value,
        max_value,
        longest: 0,
    };
    hierarchy_of(
        members,
        (has_blank, max_id),
        ends,
        id_to_pos,
        OfMembers::default(),
    )
}

/// The data ids of the distinct values of a column but its blank, in the order of the values: numbers of one
/// kind, each with an id of its own (`ids`, by code). `None` for others.
pub fn number_members(values: &CodedColumn, ids: &[u32]) -> Option<Vec<u32>> {
    let key = &number_keys(values)?;
    let ids = ids
        .get(1..)
        .filter(|ids| ids.len().checked_add(1) == Some(values.distinct_len()))?;
    let parts: Vec<(usize, &[u32])> = (1..).step_by(COUNTED).zip(ids.chunks(COUNTED)).collect();
    // numbers that grow from row to row are in order: nothing is held to sort them
    let grows = on_threads(parts.len(), |i| {
        let (from, ids) = parts.get(i)?;
        let mut last = from.checked_sub(1).filter(|before| *before > 0).map(key);
        for code in *from..from.saturating_add(ids.len()) {
            let now = Some(key(code));
            if last.is_some_and(|last| Some(last) >= now) || now == Some(None) {
                return None;
            }
            last = now;
        }
        Some(())
    });
    if grows.iter().all(Option::is_some) {
        return Some(ids.to_vec());
    }
    // (each written in its place, not held by parts and then together)
    let mut keys: Vec<Placed> = vec![(0, 0); ids.len()];
    let places: Vec<_> = keys.chunks_mut(COUNTED).map(|k| Mutex::new(Some(k))).collect();
    let placed = on_threads(parts.len(), |i| {
        let (from, ids) = parts.get(i)?;
        let places = places.get(i)?.lock().ok()?.take()?;
        for ((code, id), place) in (*from..).zip(*ids).zip(places) {
            *place = (key(code)?, *id);
        }
        Some(())
    });
    drop(places);
    if placed.iter().any(Option::is_none) {
        return None;
    }
    if !keys.is_sorted() {
        sort_on_threads(&mut keys);
    }
    // (in room of their own: collected, they would keep that of the keys)
    let mut members = Vec::with_capacity(keys.len().saturating_add(3));
    members.extend(keys.into_iter().map(|(_, id)| id));
    Some(members)
}

/// What orders the distinct values of a column by code: `None` for one that is no number, or of another kind than the
/// first. `None` for a column of texts or of blanks.
fn number_keys(values: &CodedColumn) -> Option<impl Fn(usize) -> Option<u64> + Sync + '_> {
    if values.pool().is_some() {
        return None;
    }
    // (cells or not, each is read where it is)
    let kind = CellValue::from(values.value(1)?);
    let kind = std::mem::discriminant(&kind);
    Some(move |code: usize| {
        let v = CellValue::from(values.value(u32::try_from(code).ok()?)?);
        let same = std::mem::discriminant(&v) == kind;
        // (whatever its bits, what is no number is stored as one of them)
        let v = match v {
            CellValue::Real(r) | CellValue::DateTime(r) if r.is_nan() => CellValue::Real(f64::NAN),
            v => v,
        };
        number_key(&v).filter(|_| same)
    })
}

/// Whether the distinct values of a column but its blank are numbers of one kind, which [`number_members`] orders.
pub fn are_numbers_alike(values: &CodedColumn) -> bool {
    let key = number_keys(values);
    key.is_some_and(|key| values.numbers().is_some() || (1..values.distinct_len()).all(|c| key(c).is_some()))
}

/// A word that orders numbers of one kind; `None` for another value.
fn number_key(v: &CellValue) -> Option<u64> {
    // the order of signed numbers as that of unsigned ones
    let signed = |n: i64| n as u64 ^ (1 << 63);
    Some(match v {
        CellValue::Int(n) | CellValue::Decimal(n) => signed(*n),
        CellValue::Real(_) | CellValue::DateTime(_) => {
            // as `f64::total_cmp` orders them
            let bits = number(v)?.to_bits() as i64;
            signed(bits ^ (((bits >> 63) as u64) >> 1) as i64)
        }
        CellValue::Null | CellValue::Text(_) | CellValue::Bool(_) => return None,
    })
}

/// The least and the greatest value of a hierarchy, and the units of its longest text.
struct Ends {
    min_value: Option<CellValue>,
    max_value: Option<CellValue>,
    longest: u64,
}

/// The hierarchy of `members`, data ids up to `max_id` in the order of their values.
fn hierarchy_of(
    members: Vec<u32>,
    (has_blank, max_id): (bool, u32),
    ends: Ends,
    id_to_pos: bool,
    positions: OfMembers,
) -> Result<AttributeHierarchy, SystemTableError> {
    let count = members.len();
    let non_blank = count - usize::from(has_blank);
    let stored_len = non_blank + 3;
    let member_count = u32::try_from(count).unwrap_or(u32::MAX);

    let id_to_pos = if id_to_pos {
        let len = usize::try_from(max_id)
            .ok()
            .and_then(|m| m.checked_add(1))
            .ok_or(SystemTableError::TooManyRows(usize::MAX))?;
        check_rows(len)?;
        let mut id_to_pos = vec![0u32; len];
        if let Some(slot) = id_to_pos.get_mut(1) {
            *slot = member_count;
        }
        for (p, id) in members.iter().enumerate() {
            if let Some(slot) = id_to_pos.get_mut(*id as usize) {
                *slot = u32::try_from(p).unwrap_or(u32::MAX);
            }
        }
        Some(id_to_pos)
    } else {
        None
    };
    let materialization_type = if id_to_pos.is_some() { 0 } else { 1 };
    // (three places more at most: no room is made for as many again)
    let mut pos_to_id = members;
    pos_to_id.reserve_exact(stored_len.saturating_sub(count));
    pos_to_id.resize(stored_len.max(count), 0);
    let mut columns = vec![SystemColumn::new("POS_TO_ID", pos_to_id, 0, 32, 7)];
    columns.extend(id_to_pos.map(|places| SystemColumn::new("ID_TO_POS", places, 0, 32, 5)));

    Ok(AttributeHierarchy {
        table: SystemTableData {
            kind: SystemTableKind::AttributeHierarchy,
            columns,
            records_per_segment: (count as u64).max(1),
        },
        materialization_type,
        distinct_data_count: count as u64,
        min_value: ends.min_value,
        max_value: ends.max_value,
        string_value_max_length: ends.longest,
        positions,
    })
}

/// The places of `entries` in the order of the sort-by column's values, of their own then of
/// their ids.
fn sorted_order(
    entries: &[(u32, CellValue)],
    collation: &Collation,
    options: &AttributeHierarchyOptions<'_>,
) -> Vec<usize> {
    let sort_keys: Option<HashMap<u32, &CellValue>> = options
        .sort_by
        .map(|keys| keys.iter().map(|(id, v)| (*id, v)).collect());

    // each text's key is made once, not at every comparison
    let own = Ranked::of(entries.iter().map(|(_, v)| v), collation);
    let by = sort_keys.as_ref().map(|keys| {
        let key = |(id, _): &(u32, CellValue)| keys.get(id).copied().unwrap_or(&CellValue::Null);
        Ranked::of(entries.iter().map(key), collation)
    });
    let mut order: Vec<usize> = (0..entries.len()).collect();
    order.sort_by(|&a, &b| {
        let id = |i: usize| entries.get(i).map(|e| e.0);
        by.as_ref()
            .map_or(Ordering::Equal, |by| by.compare(a, b))
            .then_with(|| own.compare(a, b))
            .then_with(|| id(a).cmp(&id(b)))
    });
    order
}

/// [`sorted_order`] by their own values when they are blanks and numbers of one kind, whose bits
/// give the order [`compare_values`] does; `None` for others.
///
/// `places`: where each id is in `entries`. The ids of a value-encoded column are in the order of
/// its values: that order is tried before the entries are sorted.
fn number_order(entries: &[(u32, CellValue)], places: &Positions) -> Option<Vec<usize>> {
    let kind = |v: &CellValue| std::mem::discriminant(v);
    let first = entries
        .iter()
        .map(|(_, v)| v)
        .find(|v| !matches!(v, CellValue::Null))?;
    let mut blank = None;
    let mut keys: Vec<Placed> = Vec::with_capacity(entries.len());
    for (i, (id, v)) in entries.iter().enumerate() {
        let key = match v {
            // the lowest id, and one alone
            CellValue::Null => {
                blank = Some(i);
                0
            }
            v if kind(v) != kind(first) => return None,
            v => number_key(v)?,
        };
        keys.push((key, *id));
    }
    let by_id = places.by_id();
    let key = |i: &u32| keys.get(*i as usize).map(|(key, _)| *key);
    let after_blank = by_id.iter().skip(usize::from(blank.is_some()));
    if by_id.len() == keys.len() && after_blank.is_sorted_by_key(key) {
        return Some(by_id.into_iter().map(|i| i as usize).collect());
    }
    if let Some(i) = blank {
        keys.swap_remove(i);
    }
    sort_on_threads(&mut keys);
    let place = |(_, id): &Placed| places.get(*id).map(|i| i as usize);
    blank
        .map(Some)
        .into_iter()
        .chain(keys.iter().map(place))
        .collect()
}

/// Values to sort, each text with the bytes that order it ([`Collation::sort_bytes`]).
struct Ranked<'a> {
    values: Vec<&'a CellValue>,
    /// The bytes of value `i`: `bytes[ends[i - 1]..ends[i]]`; none for a value that is no text.
    bytes: Vec<u8>,
    ends: Vec<usize>,
    /// Most bytes kept of one text's: a text with that many has more, made again when two texts
    /// start alike.
    most: usize,
    collation: &'a Collation,
}

impl<'a> Ranked<'a> {
    fn of(values: impl Iterator<Item = &'a CellValue>, collation: &'a Collation) -> Self {
        let values: Vec<&CellValue> = values.collect();
        let most = kept_of(values.len());
        let mut out = Ranked {
            ends: Vec::with_capacity(values.len()),
            values,
            bytes: Vec::new(),
            most,
            collation,
        };
        for v in &out.values {
            if let CellValue::Text(t) = v {
                let from = out.bytes.len();
                collation.sort_bytes(t, &mut out.bytes);
                out.bytes.truncate(from.saturating_add(most));
            }
            out.ends.push(out.bytes.len());
        }
        out
    }

    /// The order of the texts `a` (`x`) and `b` (`y`) by their bytes.
    fn by_bytes(&self, (a, x): (usize, &str), (b, y): (usize, &str)) -> Ordering {
        let (ka, kb) = (self.key(a), self.key(b));
        // (a key cut short has `most` bytes: it is decided by them unless the other starts so too)
        if ka != kb || ka.len() < self.most {
            return ka.cmp(kb);
        }
        by_whole_keys(x, y, self.collation)
    }

    fn key(&self, i: usize) -> &[u8] {
        let from = i.checked_sub(1).and_then(|p| self.ends.get(p)).copied();
        let to = self.ends.get(i).copied().unwrap_or(0);
        self.bytes.get(from.unwrap_or(0)..to).unwrap_or_default()
    }

    /// The order [`compare_values`] gives values `a` and `b`.
    fn compare(&self, a: usize, b: usize) -> Ordering {
        match (self.values.get(a), self.values.get(b)) {
            (Some(CellValue::Text(x)), Some(CellValue::Text(y))) => self
                .by_bytes((a, x), (b, y))
                .then_with(|| x.encode_utf16().cmp(y.encode_utf16())),
            // a text beside another value: the kind decides
            (Some(x), Some(y)) => compare_values(x, y, &Collation::Ordinal),
            _ => Ordering::Equal,
        }
    }
}

/// Sort order of two cell values in an attribute hierarchy: blank first, then numbers (and
/// dates) by value, strings by `collation`, booleans `false` < `true`.
pub fn compare_values(a: &CellValue, b: &CellValue, collation: &Collation) -> Ordering {
    fn rank(v: &CellValue) -> u8 {
        match v {
            CellValue::Null => 0,
            CellValue::Int(_) | CellValue::Real(_) | CellValue::DateTime(_) | CellValue::Decimal(_) => 1,
            CellValue::Text(_) => 2,
            CellValue::Bool(_) => 3,
        }
    }
    match (a, b) {
        (CellValue::Int(x), CellValue::Int(y)) | (CellValue::Decimal(x), CellValue::Decimal(y)) => x.cmp(y),
        (CellValue::Text(x), CellValue::Text(y)) => collation.compare(x, y),
        (CellValue::Bool(x), CellValue::Bool(y)) => x.cmp(y),
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => x.total_cmp(&y),
            _ => rank(a).cmp(&rank(b)),
        },
    }
}

fn number(v: &CellValue) -> Option<f64> {
    match v {
        CellValue::Int(n) => Some(*n as f64),
        CellValue::Real(r) | CellValue::DateTime(r) => Some(if *r == 0.0 { 0.0 } else { *r }),
        CellValue::Decimal(d) => Some(*d as f64 / 10_000.0),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> CellValue {
        CellValue::Text(s.to_string())
    }

    #[test]
    fn layout_without_blank() {
        let entries = [
            (3, CellValue::Int(30)),
            (4, CellValue::Int(10)),
            (5, CellValue::Int(20)),
        ];
        let h = build_attribute_hierarchy(&entries, &Collation::default()).unwrap();
        assert_eq!(h.members(), [4, 5, 3]);
        assert_eq!(h.table.columns[0].values, [4, 5, 3, 0, 0, 0]);
        assert_eq!(h.table.columns[1].values, [0, 3, 0, 2, 0, 1]);
        assert_eq!(h.table.records_per_segment, 3);
        assert_eq!(h.min_value, Some(CellValue::Int(10)));
        assert_eq!(h.max_value, Some(CellValue::Int(30)));
    }

    /// Long texts, of which only the start of the sort key is kept, are in the order
    /// [`compare_values`] gives: alike up to a cut, one the start of another, differing by case.
    #[test]
    fn long_texts_are_in_the_order_of_compare_values() {
        let mut entries: Vec<(u32, CellValue)> = Vec::new();
        for i in 0..90u32 {
            let end = ["", "b", "B", "é", "-c"][i as usize % 5];
            // each start with every end, so that the order of the ends decides
            let n = i / 5;
            let start = "abcdefgh".repeat(1 + n as usize % 3);
            entries.push((3 + i, text(&format!("{start}{}{end}", (n * 7) % 18))));
        }
        for culture in ["en-US", "da-DK"] {
            let c = Collation::for_culture(culture);
            let h = build_attribute_hierarchy(&entries, &c).unwrap();
            let mut want: Vec<&(u32, CellValue)> = entries.iter().collect();
            want.sort_by(|a, b| compare_values(&a.1, &b.1, &c).then(a.0.cmp(&b.0)));
            let want: Vec<u32> = want.iter().map(|e| e.0).collect();
            assert_eq!(h.members(), want, "{culture}");
        }
    }

    /// The members are in the order [`compare_values`] gives, for values of every kind, by their
    /// own values and by another column's.
    #[test]
    fn members_are_in_the_order_of_compare_values() {
        let words = [
            "b", "B", "a-b", "ab", "'ab", "é", "e", "ß", "ss", "", "z", "10", "9", "Ω", "ω", "å", "aa",
        ];
        let mut entries = vec![(2, CellValue::Null)];
        for (i, w) in words.iter().enumerate() {
            entries.push((3 + 3 * i as u32, text(w)));
            entries.push((4 + 3 * i as u32, CellValue::Int((i as i64 * 7) % 5)));
            entries.push((5 + 3 * i as u32, CellValue::Bool(i % 2 == 0)));
        }
        let sort_by: Vec<(u32, CellValue)> = entries
            .iter()
            .map(|(id, _)| (*id, text(words[*id as usize % 4])))
            .collect();
        for culture in ["en-US", "fr-FR", "da-DK"] {
            let c = Collation::for_culture(culture);
            for by in [None, Some(sort_by.as_slice())] {
                let options = AttributeHierarchyOptions {
                    sort_by: by,
                    id_to_pos: true,
                };
                let h = build_attribute_hierarchy_with(&entries, &c, &options).unwrap();
                let value = |id: u32| &entries.iter().find(|e| e.0 == id).unwrap().1;
                let key = |id: u32| by.map(|b| &b.iter().find(|e| e.0 == id).unwrap().1);
                for w in h.members().windows(2) {
                    let first = match (key(w[0]), key(w[1])) {
                        (Some(a), Some(b)) => compare_values(a, b, &c),
                        _ => Ordering::Equal,
                    };
                    let o = first.then_with(|| compare_values(value(w[0]), value(w[1]), &c));
                    assert!(o.then(w[0].cmp(&w[1])).is_lt(), "{culture} {w:?}");
                }
            }
        }
    }

    /// Numbers of one kind sorted by their bits are in the order of [`compare_values`], blanks,
    /// both zeros, infinities and values that are no number included; numbers of two kinds are left
    /// to it.
    #[test]
    fn numbers_sorted_by_their_bits_are_in_the_same_order() {
        let c = Collation::default();
        let general = |e: &[(u32, CellValue)]| sorted_order(e, &c, &AttributeHierarchyOptions::default());
        let ints = [5, -5, 0, i64::MAX, i64::MIN, -1, 1 << 53, (1 << 53) + 1];
        let reals = [
            1.5,
            -1.5,
            0.0,
            -0.0,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NAN,
            -f64::NAN,
            5e-324,
            -5e-324,
        ];
        let columns: [Vec<CellValue>; 4] = [
            ints.map(CellValue::Int).to_vec(),
            ints.map(CellValue::Decimal).to_vec(),
            reals.map(CellValue::Real).to_vec(),
            reals.map(CellValue::DateTime).to_vec(),
        ];
        for (i, values) in columns.iter().enumerate() {
            // ids in the order of the rows, then against it, a blank between them
            for turned in [false, true] {
                let mut entries: Vec<(u32, CellValue)> = (3..).zip(values.iter().cloned()).collect();
                entries.insert(4, (2, CellValue::Null));
                if turned {
                    entries.reverse();
                }
                assert_eq!(by_number(&entries), Some(general(&entries)), "{entries:?}");
                let mixed = columns[(i + 1) % 4].first().cloned().unwrap();
                entries.push((90, mixed));
                assert_eq!(by_number(&entries), None);
            }
        }
        assert_eq!(by_number(&[(3, text("a"))]), None);
        // ids in the order of the values, as value encoding gives them, but for two of them; the
        // entries in another order; ids close together, then far apart
        for (step, swapped) in [(1, false), (1, true), (1000, false), (1000, true)] {
            let mut entries: Vec<(u32, CellValue)> = (0..500)
                .map(|i| (3 + i * step, CellValue::Int(i64::from(i) / 2 - 9)))
                .collect();
            if swapped {
                entries[250].0 = 3 + 7 * step;
                entries[7].0 = 3 + 250 * step;
            }
            entries.push((2, CellValue::Null));
            let entries: Vec<_> = (0..501).map(|i| entries[i * 7 % 501].clone()).collect();
            assert_eq!(by_number(&entries), Some(general(&entries)), "{step} {swapped}");
        }
    }

    /// Texts sorted by the words of their keys are in the order of [`compare_values`], then of their
    /// ids: long common starts, texts of one key, one that starts another, several threads.
    #[test]
    fn texts_sorted_by_words_are_in_the_same_order() {
        let mut seed = 0x9E37_79B9_7F4A_7C15u64;
        let mut below = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            ((seed >> 20) % n as u64) as usize
        };
        let starts = [
            "",
            "",
            "https://example.org/a-long-common-start/of/links?id=",
            "SN-",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ];
        let letters = [
            "a", "A", "b", "é", "e\u{301}", "-", "'", "1", "ß", "ss", "Ω", "中", "😀", " ", "\0",
        ];
        for round in 0..280 {
            let start = starts[round % starts.len()];
            let few = 2 + below(letters.len() - 1);
            let mut entries: Vec<(u32, CellValue)> = Vec::new();
            for i in 0..below(400) {
                let len = if below(40) == 0 { 300 } else { below(9) };
                let end: String = (0..len).map(|_| letters[below(few)]).collect();
                // or two starts, then as many bytes alike as a window of the keys has, or about
                let end = if round % 7 == 5 {
                    let alike = "c".repeat(round / 7);
                    format!("{}{alike}{}", ["a", "b"][below(2)], below(90))
                } else {
                    end
                };
                // or a start shared by the texts whose keys are made together, not by the others
                let start = if round % 7 == 6 {
                    starts[2 + i / 8 % 3]
                } else {
                    start
                };
                entries.push((3 + i as u32, text(&format!("{start}{end}"))));
            }
            if below(2) == 0 {
                entries.insert(below(entries.len() + 1), (2, CellValue::Null));
            }
            let c = [
                Collation::for_culture("en-US"),
                Collation::for_culture("da-DK"),
                Collation::Ordinal,
            ][below(3)];
            let general = sorted_order(&entries, &c, &AttributeHierarchyOptions::default());
            match text_order(&entries, &c) {
                Some(order) => assert_eq!(order, general, "round {round}"),
                None => assert!(entries.iter().all(|(_, v)| *v == CellValue::Null)),
            }
            entries.push((900, CellValue::Int(1)));
            assert_eq!(text_order(&entries, &c), None);
        }
    }

    /// Texts alike in the part that is held of their keys are told apart by the part that follows, not by their whole
    /// keys made again for each comparison.
    #[test]
    fn texts_alike_for_long_are_not_keyed_at_each_comparison() {
        // (two starts: the texts of each wait together, beyond what the first window says)
        let of = |i: u32| {
            format!(
                "{}{}{:03}",
                ["a", "b"][i as usize % 2],
                "c".repeat(60),
                i * 7919 % 1000
            )
        };
        let entries: Vec<(u32, CellValue)> = (0..400).map(|i| (3 + i, text(&of(i)))).collect();
        let c = Collation::for_culture("en-US");
        let before = super::super::sorting::WHOLE.get();
        let order = text_order(&entries, &c).unwrap();
        let made = super::super::sorting::WHOLE.get() - before;
        assert!(made < entries.len(), "{made} keys made");
        assert_eq!(
            order,
            sorted_order(&entries, &c, &AttributeHierarchyOptions::default())
        );
    }

    fn by_number(entries: &[(u32, CellValue)]) -> Option<Vec<usize>> {
        let ids: Vec<u32> = entries.iter().map(|e| e.0).collect();
        number_order(entries, &Positions::of(&ids).unwrap())
    }

    #[test]
    fn blank_sorts_first_and_takes_a_reserved_slot() {
        let entries = [(3, text("b")), (2, CellValue::Null), (4, text("a"))];
        let h = build_attribute_hierarchy(&entries, &Collation::default()).unwrap();
        assert_eq!(h.members(), [2, 4, 3]);
        assert_eq!(h.table.columns[0].values, [2, 4, 3, 0, 0]);
        assert_eq!(h.table.columns[1].values, [0, 3, 0, 2, 1]);
        assert_eq!(h.distinct_data_count, 3);
        assert_eq!(h.string_value_max_length, 1);
    }

    #[test]
    fn rejects_bad_ids() {
        let c = Collation::default();
        assert_eq!(
            build_attribute_hierarchy(&[(1, CellValue::Int(1))], &c),
            Err(SystemTableError::ReservedDataId(1))
        );
        assert_eq!(
            build_attribute_hierarchy(&[(3, CellValue::Int(1)), (3, CellValue::Int(2))], &c),
            Err(SystemTableError::DuplicateDataId(3))
        );
        // ids far apart are held in another way
        let far = [3u32, 4_000_000_000, 70, 4_000_000_000].map(|id| (id, CellValue::Int(1)));
        assert_eq!(
            build_attribute_hierarchy(&far, &c),
            Err(SystemTableError::DuplicateDataId(4_000_000_000))
        );
        assert_eq!(
            build_attribute_hierarchy(&[(2, CellValue::Int(1))], &c),
            Err(SystemTableError::BlankMismatch(2))
        );
    }
}
