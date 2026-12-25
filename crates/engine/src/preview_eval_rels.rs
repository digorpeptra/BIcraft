//! Relationship indexes kept by the session between evaluations (`docs/storage-engine.md`,
//! "Relationship indexes").
//!
//! A relationship's code map (each code of one end → the code of the other end holding the same
//! key) costs a hash of every key of the dimension: O(dimension rows). Analysis Services builds
//! its relationship indexes when it processes the data, and `ClearCache` keeps them. The session
//! keeps them the same way: built on first use, reused by every later query, warm or cold
//! (`dax.clear_cache` keeps them, as it keeps the decoded columns), and dropped whenever the
//! model or the data changes.
//!
//! Invalidation is strict, on two levels:
//! - the whole set is dropped when the session's model hash or data generation changes (a model
//!   edit, a relationship edit, a refresh, another data source);
//! - each entry is also checked against what it was computed from: the two columns ([`Of`]) and
//!   the culture whose text identity matches the keys. A column of the backup is the same however
//!   often it is read (its codes are numbered in the order its rows meet them), so its entries
//!   outlive a column the memory budget evicts, and the query that reads it again does not read
//!   both columns' values to match their keys again. Other data (a calculation group's rows, a
//!   query's own columns) is known by its address, which the entry keeps from being reused by
//!   holding it.

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_vertipaq::CellValue;

use super::super::store::{CodeIndex, ColData};
use super::{ColId, Engine, Fail, Key, NONE, V};

/// Most entries kept (an entry is a few small vectors; the bound only stops pathological growth,
/// such as data rebuilt by every query).
const MAX_ENTRIES: usize = 4_096;

/// The relationship code maps and blank-key flags of one (model, data).
#[derive(Default)]
pub(in crate::preview) struct RelIndexes {
    /// The model hash and data generation they are for.
    key: Option<(u64, u64)>,
    /// (source column, target column, keys compared as `=` does and not as stored) → the code map from
    /// source to target.
    maps: HashMap<(Of, Of, bool), MapEntry>,
    /// Column → some row holds the blank code (with the column when its address tells it).
    blank_codes: HashMap<Of, (Option<Arc<ColData>>, bool)>,
    /// (many side, one side) of a relationship between columns of the backup → whether some row of
    /// the first has a key the second does not hold, or a blank one. Told by what the backup
    /// says of the columns, so that neither is read again for it once they are evicted.
    orphans: HashMap<(u64, u64), (Option<String>, bool)>,
    /// One step per map read: the least recently used go first ([`RelIndexes::trim`]).
    tick: u64,
    /// Tests: code maps built.
    #[cfg(test)]
    pub(in crate::preview) builds: u64,
}

/// What tells the data of a column.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Of {
    /// A column of the backup ([`super::super::store::Codes::origin`]).
    Stored(u64),
    /// Any other: its address, the column being held while something recognizes it so.
    At(usize),
}

impl Of {
    fn new(c: &Arc<ColData>) -> Of {
        c.codes
            .origin()
            .map_or(Of::At(Arc::as_ptr(c) as usize), Of::Stored)
    }

    /// `c`, when its address is what tells it.
    fn hold(c: &Arc<ColData>) -> Option<Arc<ColData>> {
        c.codes.origin().is_none().then(|| Arc::clone(c))
    }
}

struct MapEntry {
    /// The columns told by their address.
    _held: [Option<Arc<ColData>>; 2],
    culture: Option<String>,
    map: Arc<Vec<u32>>,
    /// Some non-blank source code maps to no target code.
    unmatched: bool,
    used: u64,
}

/// A code map with what [`Engine::has_blank_row`] reads from it.
pub(super) struct RelMap {
    pub(super) map: Arc<Vec<u32>>,
    pub(super) unmatched: bool,
}

impl RelIndexes {
    /// Drops everything (the data they were built from changed).
    pub(in crate::preview) fn clear(&mut self) {
        self.key = None;
        self.maps.clear();
        self.blank_codes.clear();
        self.orphans.clear();
    }

    /// References the entries hold to the column at address `at` (a column the memory budget may
    /// evict: these entries are dropped with it).
    pub(in crate::preview) fn refs(&self, at: usize) -> usize {
        let of = Of::At(at);
        let maps = self
            .maps
            .keys()
            .map(|(src, dst, _)| usize::from(*src == of) + usize::from(*dst == of))
            .sum::<usize>();
        maps + usize::from(self.blank_codes.contains_key(&of))
    }

    /// Drops the entries that recognize the column at address `at`.
    pub(in crate::preview) fn forget(&mut self, at: usize) {
        let of = Of::At(at);
        self.maps.retain(|(src, dst, _), _| *src != of && *dst != of);
        self.blank_codes.remove(&of);
    }

    /// Bytes of the code maps.
    pub(in crate::preview) fn bytes(&self) -> usize {
        self.maps
            .values()
            .map(|e| e.map.len().saturating_mul(4))
            .fold(0, usize::saturating_add)
    }

    /// Drops the least recently used code maps until they take at most `bytes`.
    pub(in crate::preview) fn trim(&mut self, bytes: usize) {
        while self.bytes() > bytes {
            let Some(k) = self.maps.iter().min_by_key(|(_, e)| e.used).map(|(k, _)| *k) else {
                return;
            };
            self.maps.remove(&k);
        }
    }

    /// Drops everything unless it is for this model and data.
    fn sync(&mut self, key: (u64, u64)) {
        if self.key != Some(key) {
            self.key = Some(key);
            self.maps.clear();
            self.blank_codes.clear();
            self.orphans.clear();
        }
    }

    fn map(&mut self, src: &Arc<ColData>, dst: &Arc<ColData>, culture: Option<&str>) -> Option<RelMap> {
        self.map_by(src, dst, culture, false)
    }

    /// [`RelIndexes::map`], the keys compared as `=` does when `equal`.
    fn map_by(
        &mut self,
        src: &Arc<ColData>,
        dst: &Arc<ColData>,
        culture: Option<&str>,
        equal: bool,
    ) -> Option<RelMap> {
        self.tick = self.tick.wrapping_add(1);
        let e = self.maps.get_mut(&(Of::new(src), Of::new(dst), equal))?;
        if e.culture.as_deref() != culture {
            return None;
        }
        e.used = self.tick;
        Some(RelMap {
            map: Arc::clone(&e.map),
            unmatched: e.unmatched,
        })
    }

    fn keep_map(&mut self, src: &Arc<ColData>, dst: &Arc<ColData>, culture: Option<&str>, m: &RelMap) {
        self.keep_map_by(src, dst, culture, m, false);
    }

    fn keep_map_by(
        &mut self,
        src: &Arc<ColData>,
        dst: &Arc<ColData>,
        culture: Option<&str>,
        m: &RelMap,
        equal: bool,
    ) {
        if self.maps.len() >= MAX_ENTRIES {
            self.maps.clear();
        }
        self.maps.insert(
            (Of::new(src), Of::new(dst), equal),
            MapEntry {
                _held: [Of::hold(src), Of::hold(dst)],
                culture: culture.map(str::to_string),
                map: Arc::clone(&m.map),
                unmatched: m.unmatched,
                used: self.tick,
            },
        );
    }

    fn blank_code(&self, d: &Arc<ColData>) -> Option<bool> {
        self.blank_codes.get(&Of::new(d)).map(|(_, b)| *b)
    }

    fn keep_blank_code(&mut self, d: &Arc<ColData>, b: bool) {
        if self.blank_codes.len() >= MAX_ENTRIES {
            self.blank_codes.clear();
        }
        self.blank_codes.insert(Of::new(d), (Of::hold(d), b));
    }
}

/// Builds the code map from `src`'s codes to `dst`'s codes (keys matched as Analysis Services
/// stores them, not case-insensitively).
fn build(src: &ColData, dst: &ColData, keys: &bicraft_vertipaq::system::TextStorage) -> RelMap {
    if let Some(m) = build_ints(src, dst) {
        return m;
    }
    let key = |v: &CellValue| Key::related(v, keys);
    let index = CodeIndex::new(&dst.values, key);
    // (its file is read by this thread, before those that look its values up)
    dst.values.ready();
    let map: Vec<u32> = src.values.each(|v| {
        key(v)
            .and_then(|k| index.code(&dst.values, &k, key))
            .unwrap_or(NONE)
    });
    let unmatched = map.iter().skip(1).any(|m| *m == NONE);
    RelMap {
        map: Arc::new(map),
        unmatched,
    }
}

/// The key each text of `d` has under `=` (`None`: a blank), made on the pool; `None`: another kind of value
/// is among them.
fn text_keys(d: &ColData) -> Option<Vec<Option<Key>>> {
    const SHARE: usize = 1 << 12;
    let n = d.values.len();
    let key = |code: usize| match V::of_code(&d.values, u32::try_from(code).ok()?) {
        V::Blank => Some(None),
        v @ V::Text(_) => Some(v.equal_key()),
        _ => None,
    };
    let share = |i: usize| {
        let from = i.saturating_mul(SHARE);
        let codes = from..from.saturating_add(SHARE).min(n);
        codes.map(key).collect::<Option<Vec<_>>>()
    };
    // (the values are read by this thread first)
    d.values.ready();
    let shares = bicraft_scan::pool::map(n.div_ceil(SHARE), share)?;
    Some(shares.into_iter().collect::<Option<Vec<_>>>()?.concat())
}

/// [`build`] for keys that are whole numbers, or Currency amounts, on both sides, each less than 2^32 from
/// the smallest of `dst`: the places of its keys ([`bicraft_scan::IdTable`]) instead of a hash of each.
/// Keys within ±2^53 only (a hash takes two past them for one when their doubles are). `None`: other keys.
fn build_ints(src: &ColData, dst: &ColData) -> Option<RelMap> {
    const EXACT: u64 = 1 << 53;
    // (ten-thousandths: the double of an amount is that of its quotient)
    const EXACT_AMOUNT: u64 = 1 << 50;
    let amounts = [src, dst]
        .iter()
        .find_map(|d| d.values.cells().skip(1).find(|v| !matches!(**v, CellValue::Null)))
        .is_some_and(|v| matches!(*v, CellValue::Decimal(_)));
    let units = |v: &CellValue| match v {
        CellValue::Int(n) if !amounts => Some(*n),
        CellValue::Decimal(n) if amounts => Some(*n),
        _ => None,
    };
    let most = if amounts { EXACT_AMOUNT } else { EXACT };
    let held = |d: &ColData| {
        d.values
            .cells()
            .skip(1)
            .all(|v| matches!(*v, CellValue::Null) || units(&v).is_some_and(|n| n.unsigned_abs() <= most))
    };
    if !held(src) || !held(dst) {
        return None;
    }
    let lo = dst
        .values
        .cells()
        .skip(1)
        .filter_map(|v| units(&v))
        .min()
        .unwrap_or(0);
    // (a key's distance from the smallest; those of `src` past any of `dst` are none of its)
    let offset = |v: &CellValue| u32::try_from(units(v)?.checked_sub(lo)?).ok();
    let mut offsets = Vec::with_capacity(dst.values.len());
    let mut codes = Vec::with_capacity(dst.values.len());
    for (code, v) in dst.values.cells().enumerate().skip(1) {
        if units(&v).is_some() {
            offsets.push(offset(&v).filter(|o| *o < u32::MAX)?);
            codes.push(u32::try_from(code).ok()?);
        }
    }
    let table = bicraft_scan::IdTable::new(&offsets, |k, _| codes.get(k).copied().unwrap_or(0));
    let map: Vec<u32> = src
        .values
        .cells()
        .map(|v| match offset(&v).map(|o| table.code(o)) {
            None | Some(0) => NONE,
            Some(code) => code,
        })
        .collect();
    let unmatched = map.iter().skip(1).any(|m| *m == NONE);
    Some(RelMap {
        map: Arc::new(map),
        unmatched,
    })
}

/// The code map from `src`'s codes to `dst`'s codes ([`Engine::rel_map_of`]), for the row-by-row
/// evaluator.
pub(in crate::preview) fn code_map(
    ctx: &mut super::super::Ctx<'_>,
    src: &Arc<ColData>,
    dst: &Arc<ColData>,
) -> Arc<Vec<u32>> {
    let culture = ctx.model.culture.as_deref();
    let key = (ctx.st.model_hash(ctx.s), ctx.st.generation);
    let kept = &mut ctx.st.rel_indexes;
    kept.sync(key);
    if let Some(m) = kept.map(src, dst, culture) {
        return m.map;
    }
    let m = build(src, dst, &crate::datasrc::relationship_keys(ctx.model));
    kept.keep_map(src, dst, culture, &m);
    m.map
}

impl Engine<'_, '_> {
    /// The session's relationship indexes, synchronized with this model and data once per
    /// evaluation.
    fn rel_indexes(&mut self) -> &mut RelIndexes {
        if !self.rels_synced {
            self.rels_synced = true;
            let s = self.ctx.s;
            let st = &mut *self.ctx.st;
            let key = (st.model_hash(s), st.generation);
            st.rel_indexes.sync(key);
            #[cfg(test)]
            if !KEEP.with(std::cell::Cell::get) {
                st.rel_indexes.clear();
                st.rel_indexes.sync(key);
            }
        }
        &mut self.ctx.st.rel_indexes
    }

    /// The code map from `src`'s codes to `dst`'s codes, built once per (model, data).
    pub(super) fn rel_map_of(&mut self, src: &Arc<ColData>, dst: &Arc<ColData>) -> Result<RelMap, Fail> {
        let culture = self.model.culture.clone();
        if let Some(m) = self.rel_indexes().map(src, dst, culture.as_deref()) {
            return Ok(m);
        }
        let keys = crate::datasrc::relationship_keys(self.model);
        let _keys = self.charge_bytes(
            &|| "the keys of a relationship".into(),
            CodeIndex::making_bytes(dst.values.len()),
        )?;
        let m = build(src, dst, &keys);
        // counted with the query until it ends, then with what the session keeps; a map that does
        // not fit serves this query only
        let bytes = m.map.len().saturating_mul(4);
        if !self.keep_soft(&|| "the codes a relationship matches".into(), bytes) {
            return Ok(m);
        }
        let idx = self.rel_indexes();
        #[cfg(test)]
        {
            idx.builds = idx.builds.saturating_add(1);
        }
        idx.keep_map(src, dst, culture.as_deref(), &m);
        Ok(m)
    }

    /// The code of `dst` that holds each text of `src`, as `=` compares them (the first of those equal to one
    /// another), kept by the session as the maps of relationships are; `None`: another kind of value is
    /// among them.
    pub(super) fn equal_texts(
        &mut self,
        src: &Arc<ColData>,
        dst: &Arc<ColData>,
    ) -> Result<Option<Arc<Vec<u32>>>, Fail> {
        // (`=` is the same in a model of any language)
        if let Some(m) = self.rel_indexes().map_by(src, dst, None, true) {
            return Ok(Some(m.map));
        }
        let n = src.values.len().saturating_add(dst.values.len());
        let _held = self.charge_bytes(
            &|| "the keys of a column's texts".into(),
            super::super::memory::index_bytes(n, true),
        )?;
        self.tick(n)?;
        let (Some(looked), Some(held)) = (text_keys(src), text_keys(dst)) else {
            return Ok(None);
        };
        let mut first: HashMap<Key, u32> = HashMap::with_capacity(held.len());
        for (code, k) in (0u32..).zip(held) {
            if let Some(k) = k {
                first.entry(k).or_insert(code);
            }
        }
        let find = |k: Option<Key>| k.and_then(|k| first.get(&k).copied()).unwrap_or(NONE);
        let m = RelMap {
            map: Arc::new(looked.into_iter().map(find).collect()),
            unmatched: false,
        };
        if self.keep_soft(
            &|| "the codes two columns' texts share".into(),
            m.map.len().saturating_mul(4),
        ) {
            self.rel_indexes().keep_map_by(src, dst, None, &m, true);
        }
        Ok(Some(m.map))
    }

    /// Whether some row at the end `from` (else the end `to`) of relationship `r` has a key the
    /// other end does not hold, or a blank one, computed once per (model, data).
    pub(super) fn has_orphans(&mut self, r: usize, from: bool) -> Result<bool, Fail> {
        let Some(rel) = self.rels.get(r) else {
            return super::internal();
        };
        let (many, one) = if from {
            (rel.from, rel.to)
        } else {
            (rel.to, rel.from)
        };
        let culture = self.model.culture.clone();
        let key = self.column_origin(many).zip(self.column_origin(one));
        if let Some(key) = key
            && let Some((c, b)) = self.rel_indexes().orphans.get(&key)
            && *c == culture
        {
            return Ok(*b);
        }
        let (_, unmatched) = self.rel_entry(r, from)?;
        let data = self.col(many)?;
        let b = self.blank_code_kept(&data)? || unmatched;
        if let Some(key) = key {
            let orphans = &mut self.rel_indexes().orphans;
            if orphans.len() >= MAX_ENTRIES {
                orphans.clear();
            }
            orphans.insert(key, (culture, b));
        }
        Ok(b)
    }

    /// What tells the data of column `c` when it is one of the backup, without reading it.
    fn column_origin(&mut self, c: ColId) -> Option<u64> {
        let info = self.cols.get(c)?;
        let table = self.tabs.get(info.table)?.name.clone();
        let name = info.name.clone();
        self.ctx.stored_origin(&table, &name)
    }

    /// Some row of `d` holds the blank code, computed once per (model, data).
    pub(super) fn blank_code_kept(&mut self, d: &Arc<ColData>) -> Result<bool, Fail> {
        if let Some(b) = self.rel_indexes().blank_code(d) {
            return Ok(b);
        }
        let b = if self.store.is_some() {
            self.has_blank_code(d)?
        } else {
            d.codes.contains(&0)
        };
        self.rel_indexes().keep_blank_code(d, b);
        Ok(b)
    }
}

// Test switch: `false` drops the relationship indexes at the start of every evaluation (the
// micro-bench's "rebuilt by every query" column).
#[cfg(test)]
thread_local! {
    static KEEP: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

#[cfg(test)]
pub(super) fn set_keep(keep: bool) {
    KEEP.with(|k| k.set(keep));
}

/// What an evaluation reads from every measure's text, kept by the session for its model.
#[derive(Clone, Copy)]
pub(in crate::preview) struct MeasureFacts {
    /// The model hash they are for.
    model: u64,
    /// Fingerprint of the measures (part of the keys of results kept by expression text).
    pub(super) fingerprint: u64,
    /// Some measure uses `ALLSELECTED`, or what it may call: a calculation group's expressions, a
    /// function of the model.
    pub(super) allselected: bool,
}

fn measure_facts_of(model: &bicraft_model::SemanticModel, hash: u64) -> MeasureFacts {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let names = |text: &str| text.to_ascii_uppercase().contains("ALLSELECTED");
    let mut allselected = model
        .extra
        .get("functions")
        .is_some_and(|f| names(&f.to_string()));
    for t in &model.tables {
        let group = t.extra.get("calculationGroup");
        allselected = allselected || group.is_some_and(|g| names(&g.to_string()));
        for m in &t.measures {
            std::hash::Hash::hash(&(&t.name, &m.name, &m.expression), &mut h);
            allselected = allselected || names(&m.expression);
        }
    }
    MeasureFacts {
        model: hash,
        fingerprint: std::hash::Hasher::finish(&h),
        allselected,
    }
}

impl Engine<'_, '_> {
    /// The facts of this evaluation's measures: the session's, computed once per model, when
    /// the evaluation runs on the session's model itself (no query measure).
    pub(super) fn measure_facts(&mut self) -> MeasureFacts {
        let s = self.ctx.s;
        let own = s.model.as_ref().is_some_and(|m| std::ptr::eq(m, self.model));
        if !own {
            return measure_facts_of(self.model, 0);
        }
        let st = &mut *self.ctx.st;
        let hash = st.model_hash(s);
        if let Some(f) = st.measure_facts
            && f.model == hash
        {
            return f;
        }
        let f = measure_facts_of(self.model, hash);
        st.measure_facts = Some(f);
        f
    }
}

#[cfg(test)]
mod int_keys {
    use super::*;

    fn col(values: Vec<CellValue>) -> ColData {
        ColData::from_stored(values).unwrap()
    }

    fn hashed(src: &ColData, dst: &ColData) -> (Vec<u32>, bool) {
        let keys = bicraft_vertipaq::system::TextStorage::exact();
        let mut index: HashMap<Key, u32> = HashMap::new();
        for (code, v) in dst.values.iter().enumerate().skip(1) {
            if let (Some(k), Ok(code)) = (Key::related(v, &keys), u32::try_from(code)) {
                index.entry(k).or_insert(code);
            }
        }
        let map: Vec<u32> = src
            .values
            .iter()
            .map(|v| {
                Key::related(v, &keys)
                    .and_then(|k| index.get(&k).copied())
                    .unwrap_or(NONE)
            })
            .collect();
        let unmatched = map.iter().skip(1).any(|m| *m == NONE);
        (map, unmatched)
    }

    /// The table of whole-number keys maps every code as the hash of keys does: unknown keys,
    /// blanks, negative keys, keys out of the dimension's range; other keys take the hash.
    #[test]
    fn whole_number_keys_map_as_the_hash() {
        let int = |n: i64| CellValue::Int(n);
        let dst = col((1..=500)
            .rev()
            .map(int)
            .chain([int(-3), CellValue::Null, int(0)])
            .collect());
        let src = col([
            int(7),
            int(-3),
            CellValue::Null,
            int(501),
            int(0),
            int(-9),
            int(250),
            int(7),
        ]
        .into());
        let fast = build_ints(&src, &dst).unwrap();
        assert_eq!((fast.map.as_ref().clone(), fast.unmatched), hashed(&src, &dst));
        // all matched
        let src2 = col(vec![int(3), int(4), CellValue::Null]);
        let fast = build_ints(&src2, &dst).unwrap();
        assert_eq!((fast.map.as_ref().clone(), fast.unmatched), hashed(&src2, &dst));
        assert!(!fast.unmatched);
        // not whole numbers, or too sparse: the hash
        let text = col(vec![CellValue::Text("a".into())]);
        assert!(build_ints(&text, &dst).is_none());
        let sparse = col(vec![int(1), int(1 << 40)]);
        assert!(build_ints(&src, &sparse).is_none());
        let huge = col(vec![int(i64::MAX)]);
        assert!(build_ints(&huge, &dst).is_none());
    }
}
