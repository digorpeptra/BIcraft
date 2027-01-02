//! Relationship indexes kept by the session between evaluations (`docs/dev/kept-results.md`,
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
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Weak};

use bicraft_vertipaq::CellValue;

use super::super::making::{Making, Taken};
use super::super::store::{CodeIndex, ColData, Kinds};
use super::{ColId, Engine, Fail, Key, NONE, V, rel_texts};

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
    maps: HashMap<MapKey, MapEntry>,
    /// Column → some row holds the blank code (with the column when its address tells it).
    blank_codes: HashMap<Of, (Option<Arc<ColData>>, bool)>,
    /// (many side, one side) of a relationship between columns of the backup → whether some row of
    /// the first has a key the second does not hold, or a blank one. Told by what the backup
    /// says of the columns, so that neither is read again for it once they are evicted.
    orphans: HashMap<(u64, u64), (Option<String>, bool)>,
    /// One step per map read: the least recently used go first ([`RelIndexes::trim`]).
    tick: u64,
    /// One step per change of what is held ([`RelIndexes::version`]).
    changes: u64,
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

/// (source column, target column, keys compared as `=` does).
type MapKey = (Of, Of, bool);

/// The code maps that evaluations beside one another make for all of them, by the model and data, the two columns of
/// the backup and the culture.
#[derive(Default)]
pub(in crate::preview) struct Maps(Making<OfMap, Vec<u32>, 2>);

impl Maps {
    pub(in crate::preview) fn clear(&self) {
        self.0.clear();
    }
}

type OfMap = ((u64, u64), u64, u64, Option<String>);

struct MapEntry {
    /// The columns told by their address.
    held: [Option<Arc<ColData>>; 2],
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

/// The relationship indexes of a state as those of another one start from them (`preview_fork.rs`), all of it
/// held weakly: it keeps neither a map nor a column alive.
#[derive(Default)]
pub(in crate::preview) struct RelSeed {
    key: Option<(u64, u64)>,
    maps: Vec<MapSeed>,
    blank_codes: Vec<(Of, Weakly, bool)>,
    orphans: HashMap<(u64, u64), (Option<String>, bool)>,
}

/// A [`MapEntry`] and its key, held weakly.
struct MapSeed {
    key: MapKey,
    held: [Weakly; 2],
    culture: Option<String>,
    map: Weak<Vec<u32>>,
    unmatched: bool,
}

/// A column an entry may hold ([`Of::hold`]).
type Weakly = Option<Weak<ColData>>;

/// The column of `w` for an entry to hold (`Err`: it is gone, and the entry with it).
fn held(w: &Weakly) -> Result<Option<Arc<ColData>>, ()> {
    w.as_ref().map(|w| w.upgrade().ok_or(())).transpose()
}

impl RelSeed {
    /// The indexes a state starts with: what is still held somewhere.
    pub(in crate::preview) fn start(&self) -> RelIndexes {
        let map = |m: &MapSeed| {
            let [src, dst] = &m.held;
            let entry = MapEntry {
                held: [held(src).ok()?, held(dst).ok()?],
                culture: m.culture.clone(),
                map: m.map.upgrade()?,
                unmatched: m.unmatched,
                used: 0,
            };
            Some((m.key, entry))
        };
        let blank = |(of, c, b): &(Of, Weakly, bool)| Some((*of, (held(c).ok()?, *b)));
        RelIndexes {
            key: self.key,
            maps: self.maps.iter().filter_map(map).collect(),
            blank_codes: self.blank_codes.iter().filter_map(blank).collect(),
            orphans: self.orphans.clone(),
            ..RelIndexes::default()
        }
    }
}

impl RelIndexes {
    /// What the indexes of another state of the same data start from.
    pub(in crate::preview) fn seed(&self) -> RelSeed {
        let weakly = |c: &Option<Arc<ColData>>| c.as_ref().map(Arc::downgrade);
        let map = |(k, e): (&MapKey, &MapEntry)| {
            let [src, dst] = &e.held;
            MapSeed {
                key: *k,
                held: [weakly(src), weakly(dst)],
                culture: e.culture.clone(),
                map: Arc::downgrade(&e.map),
                unmatched: e.unmatched,
            }
        };
        let blank_codes = self.blank_codes.iter();
        RelSeed {
            key: self.key,
            maps: self.maps.iter().map(map).collect(),
            blank_codes: blank_codes.map(|(of, (c, b))| (*of, weakly(c), *b)).collect(),
            orphans: self.orphans.clone(),
        }
    }

    /// Changes with what is held, never with what is only read.
    pub(in crate::preview) fn version(&self) -> u64 {
        self.changes
    }

    /// Takes the entries of `other` it has none for, when they are for the same model and data. Those that
    /// tell a column by its address only for the columns at the addresses `kept`: the others are of one
    /// evaluation, gone with it. Whether it took one.
    pub(in crate::preview) fn absorb(
        &mut self,
        other: RelIndexes,
        kept: &std::collections::HashSet<usize>,
    ) -> bool {
        if other.key.is_none() || (self.key.is_some() && self.key != other.key) {
            return false;
        }
        self.key = other.key;
        #[cfg(test)]
        {
            self.builds = self.builds.saturating_add(other.builds);
        }
        let before = self.changes;
        let lasts = |of: &Of| match of {
            Of::Stored(_) => true,
            Of::At(at) => kept.contains(at),
        };
        for (k, mut e) in other.maps {
            if lasts(&k.0) && lasts(&k.1) && self.maps.len() < MAX_ENTRIES && !self.maps.contains_key(&k) {
                e.used = self.tick;
                self.maps.insert(k, e);
                self.changed();
            }
        }
        for (of, b) in other.blank_codes {
            if lasts(&of) && self.blank_codes.len() < MAX_ENTRIES && !self.blank_codes.contains_key(&of) {
                self.blank_codes.insert(of, b);
                self.changed();
            }
        }
        for (k, o) in other.orphans {
            if self.orphans.len() < MAX_ENTRIES && !self.orphans.contains_key(&k) {
                self.orphans.insert(k, o);
                self.changed();
            }
        }
        self.changes != before
    }

    fn changed(&mut self) {
        self.changes = self.changes.wrapping_add(1);
    }

    /// Drops everything (the data they were built from changed).
    pub(in crate::preview) fn clear(&mut self) {
        self.changed();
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
        self.changed();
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
            self.changed();
        }
    }

    /// Drops everything unless it is for this model and data.
    fn sync(&mut self, key: (u64, u64)) {
        if self.key != Some(key) {
            self.changed();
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
        self.changed();
        self.maps.insert(
            (Of::new(src), Of::new(dst), equal),
            MapEntry {
                held: [Of::hold(src), Of::hold(dst)],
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
        self.changed();
        self.blank_codes.insert(Of::new(d), (Of::hold(d), b));
    }
}

/// Builds the code map from `src`'s codes to `dst`'s codes (keys matched as Analysis Services
/// stores them, not case-insensitively).
fn build(src: &ColData, dst: &ColData, keys: &bicraft_vertipaq::system::TextStorage) -> RelMap {
    if let Some(m) = build_ints(src, dst) {
        return m;
    }
    if let Some(map) = rel_texts::map(src, dst, keys) {
        let unmatched = map.iter().skip(1).any(|m| *m == NONE);
        return RelMap {
            map: Arc::new(map),
            unmatched,
        };
    }
    let key = |v: &CellValue| Key::related(v, keys);
    if src.values.len() < dst.values.len() / 2
        && let Some(m) = build_from_few(src, dst, key)
    {
        return m;
    }
    build_by_index(src, dst, key)
}

/// [`build`], each key of `src` looked up among those of `dst`.
fn build_by_index(
    src: &ColData,
    dst: &ColData,
    key: impl Fn(&CellValue) -> Option<Key> + Sync + Copy,
) -> RelMap {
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

/// [`build`] when `src` has far fewer values than `dst`: the index is of its values, and those of `dst` are looked up there on every
/// thread, where an index of `dst` is made by one. `None`: a worker failed.
fn build_from_few(
    src: &ColData,
    dst: &ColData,
    key: impl Fn(&CellValue) -> Option<Key> + Sync + Copy,
) -> Option<RelMap> {
    const PART: usize = 1 << 14;
    let index = CodeIndex::new(&src.values, key);
    let of = |v: &CellValue| key(v).and_then(|k| index.code(&src.values, &k, key));
    // (its file is read by this thread, before those that look its values up)
    dst.values.ready();
    // the first code of `dst` that has the key of each code of `src`, of codes that share one the first alone
    let first: Vec<AtomicU32> = (0..src.values.len()).map(|_| AtomicU32::new(NONE)).collect();
    let codes = dst.values.len();
    let done = bicraft_scan::pool::run(codes.div_ceil(PART), |part| {
        let from = part.saturating_mul(PART);
        for code in from..from.saturating_add(PART).min(codes) {
            if let Some(slot) = dst.values.with(code, of).and_then(|c| first.get(c as usize)) {
                slot.fetch_min(code as u32, Ordering::Relaxed);
            }
        }
    });
    if !done {
        return None;
    }
    let map: Vec<u32> = src.values.each(|v| {
        let slot = of(v).and_then(|c| first.get(c as usize));
        slot.map_or(NONE, |slot| slot.load(Ordering::Relaxed))
    });
    let unmatched = map.iter().skip(1).any(|m| *m == NONE);
    Some(RelMap {
        map: Arc::new(map),
        unmatched,
    })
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

/// `f(from, part)` of the parts of `all`, on every thread when they are many.
fn by_parts<T: Send>(all: &[i64], f: impl Fn(usize, &[i64]) -> T + Sync) -> Vec<T> {
    const PART: usize = 1 << 16;
    let parts: Vec<&[i64]> = all.chunks(PART).collect();
    let one = |i: usize| f(i.saturating_mul(PART), parts.get(i).copied().unwrap_or(&[]));
    let serial = || (0..parts.len()).map(one).collect();
    match parts.len() {
        0 | 1 => serial(),
        n => bicraft_scan::pool::map(n, one).unwrap_or_else(serial),
    }
}

/// What [`build_ints`] reads a blank as: no key is that far from 0.
const BLANK_KEY: i64 = i64::MIN;

/// [`build`] for keys that are whole numbers, or Currency amounts, on both sides, each less than 2^32 from
/// the smallest of `dst`: the places of its keys ([`bicraft_scan::IdTable`]) instead of a hash of each.
/// Keys within ±2^53 only (a hash takes two past them for one when their doubles are). `None`: other keys.
pub(super) fn build_ints(src: &ColData, dst: &ColData) -> Option<RelMap> {
    const EXACT: u64 = 1 << 53;
    // (ten-thousandths: the double of an amount is that of its quotient)
    const EXACT_AMOUNT: u64 = 1 << 50;
    // (told without a value being read, for a column that keeps them as its file does)
    let kinds = [src, dst].map(|d| d.values.kinds());
    let amounts = kinds.iter().find(|k| !k.none());
    let amounts = amounts.is_some_and(|k| k.any(Kinds::CURRENCY));
    let kind = if amounts { Kinds::CURRENCY } else { Kinds::INT };
    if !kinds.iter().all(|k| k.all(kind)) {
        return None;
    }
    let most = if amounts { EXACT_AMOUNT } else { EXACT };
    // each key once, on every thread: those of a file just opened are decoded where they are read
    let held = |d: &ColData| -> Option<Vec<i64>> {
        d.values.ready();
        let read = AtomicBool::new(true);
        let mut all = bicraft_scan::pool::filled(d.values.len(), |from, part| {
            if !d.values.numbers(from, part) {
                read.store(false, Ordering::Relaxed);
            }
        });
        if !read.into_inner() {
            all = d.values.each(|v| match v {
                CellValue::Int(n) | CellValue::Decimal(n) => *n,
                _ => 0,
            });
        }
        if !by_parts(&all, |_, some| some.iter().all(|n| n.unsigned_abs() <= most))
            .into_iter()
            .all(|fit| fit)
        {
            return None;
        }
        for code in d.values.blank_codes() {
            if let Some(n) = all.get_mut(code) {
                *n = BLANK_KEY;
            }
        }
        Some(all)
    };
    let (from, to) = (held(src)?, held(dst)?);
    // the least key and the greatest, whether one is a blank, and whether each is one more than the one before
    let keys = to.get(1..).unwrap_or(&[]);
    let first = keys.first().copied().unwrap_or(0);
    let told = by_parts(keys, |at, some| {
        let (mut lo, mut hi, mut blank, mut follow) = (i64::MAX, i64::MIN, false, true);
        for (want, n) in (0i64..).zip(some) {
            follow &= n.wrapping_sub(want) == first.wrapping_add(at as i64);
            match *n == BLANK_KEY {
                true => blank = true,
                false => (lo, hi) = (lo.min(*n), hi.max(*n)),
            }
        }
        (lo, hi, blank, follow)
    });
    let lo = told
        .iter()
        .map(|t| t.0)
        .min()
        .filter(|lo| *lo != i64::MAX)
        .unwrap_or(0);
    let hi = told
        .iter()
        .map(|t| t.1)
        .max()
        .filter(|hi| *hi != i64::MIN)
        .unwrap_or(lo);
    // (a key's distance from the smallest; those of `src` past any of `dst` are none of its)
    let offset = |n: i64| u32::try_from(n.checked_sub(lo)?).ok();
    offset(hi).filter(|o| *o < u32::MAX)?;
    u32::try_from(to.len()).ok()?;
    let found = |code_of: &(dyn Fn(u32) -> u32 + Sync)| {
        bicraft_scan::pool::table(from.len(), |code| {
            let key = from.get(code).copied().filter(|n| code > 0 && *n != BLANK_KEY);
            match key.and_then(offset).map(code_of) {
                None | Some(0) => NONE,
                Some(code) => code,
            }
        })
    };
    let blank = told.iter().any(|t| t.2);
    let map: Vec<u32> = if !blank && told.iter().all(|t| t.3) {
        // (the keys of a dimension numbered in order: the place of each is its distance)
        found(&|o| if (o as usize) < keys.len() { o + 1 } else { 0 })
    } else if !blank {
        let offsets =
            bicraft_scan::pool::table(keys.len(), |k| keys.get(k).copied().and_then(offset).unwrap_or(0));
        let table = bicraft_scan::IdTable::new(&offsets, |k, _| (k as u32).saturating_add(1));
        found(&|o| table.code(o))
    } else {
        let held = (1u32..).zip(keys).filter(|(_, n)| **n != BLANK_KEY);
        let (codes, offsets): (Vec<u32>, Vec<u32>) =
            held.filter_map(|(code, n)| Some((code, offset(*n)?))).unzip();
        let table = bicraft_scan::IdTable::new(&offsets, |k, _| codes.get(k).copied().unwrap_or(0));
        found(&|o| table.code(o))
    };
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
        // another evaluation may be making it, or hold it (`preview_making.rs`)
        let together = Arc::clone(&self.ctx.st.together);
        let of = src.codes.origin().zip(dst.codes.origin());
        let of = of
            .zip(self.rel_indexes().key)
            .map(|((a, b), key)| (key, a, b, culture.clone()));
        let (s, start, most) = (self.ctx.s, self.start, self.max_time);
        let left = || s.is_cancelled() || start.elapsed() > most;
        let pool = self.ctx.st.memory.pool();
        let mine = match of.map(|of| together.maps.0.take(&of, pool, &left)) {
            Some(Taken::Made(map)) => {
                let unmatched = map.iter().skip(1).any(|m| *m == NONE);
                let m = RelMap { map, unmatched };
                let bytes = m.map.len().saturating_mul(4);
                if self.keep_soft(&|| "the codes a relationship matches".into(), bytes) {
                    self.rel_indexes().keep_map(src, dst, culture.as_deref(), &m);
                }
                return Ok(m);
            }
            Some(Taken::Mine(mine)) => Some(mine),
            Some(Taken::Left) => {
                self.tick(0)?;
                None
            }
            Some(Taken::Alone) | None => None,
        };
        let m = match self.map_of_file(src, dst) {
            Some(m) => m,
            None => {
                let keys = crate::datasrc::relationship_keys(self.model);
                let _keys = self.charge_bytes(
                    &|| "the keys of a relationship".into(),
                    CodeIndex::making_bytes(dst.values.len()),
                )?;
                build(src, dst, &keys)
            }
        };
        if let Some(mine) = mine.filter(|_| self.ctx.st.read_whole()) {
            mine.made(&m.map);
        }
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

    /// The code map that the file of the two columns says ([`super::super::store::VertipaqStore::joined_rows`]), none of their values
    /// being read; `None`: it says none, or their values are read already and are no texts.
    fn map_of_file(&mut self, src: &ColData, dst: &ColData) -> Option<RelMap> {
        #[cfg(test)]
        if !FROM_FILE.get() {
            return None;
        }
        let (from, to) = (src.codes.origin()?, dst.codes.origin()?);
        // (whole numbers on a line over their ids are matched as fast)
        if ![src, dst]
            .iter()
            .any(|d| d.values.texts() || d.values.unread() > 0)
        {
            return None;
        }
        let packed = src.codes.col_packed()?;
        let store = self.ctx.st.store.as_ref()?.as_ref().ok()?;
        let rows = store.joined_rows(from, to, self.model.culture.as_deref())?;
        // the code of each row of the other table (each its own, in their order: one more than the row)
        let own = dst.values.len_at_most() == dst.codes.len().saturating_add(1)
            && dst.values.len() == dst.codes.len().saturating_add(1);
        let column = dst.codes.col();
        let codes = if own {
            Vec::new()
        } else {
            bicraft_scan::pool::filled(dst.codes.len(), |from, out: &mut [u32]| {
                const BLOCK: usize = 1 << 10;
                let mut read = Vec::new();
                for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
                    out.copy_from_slice(column.block(at, out.len(), &mut read));
                }
            })
        };
        let mut map = vec![NONE; src.values.len()];
        for (id, code) in packed.codes_by_id().filter(|(_, code)| *code != 0) {
            // (an id past the index, or a row past the table: not the index of this column)
            let found = match rows.get(id as usize)?.checked_sub(1) {
                Some(row) if own => Some(row.checked_add(1).filter(|c| *c as usize <= dst.codes.len())?),
                Some(row) => Some(*codes.get(row as usize)?).filter(|c| *c != 0),
                None => None,
            };
            if let (Some(to), Some(found)) = (map.get_mut(code as usize), found) {
                *to = found;
            }
        }
        let unmatched = map.iter().skip(1).any(|m| *m == NONE);
        Some(RelMap {
            map: Arc::new(map),
            unmatched,
        })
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
            let idx = self.rel_indexes();
            if idx.orphans.len() >= MAX_ENTRIES {
                idx.orphans.clear();
            }
            idx.changed();
            idx.orphans.insert(key, (culture, b));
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
    static FROM_FILE: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
}

/// Whether the indexes a file holds are read, on this thread (tests).
#[cfg(test)]
pub(in crate::preview) fn set_from_file(read: bool) {
    FROM_FILE.set(read);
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
    /// Some measure asks for `ALLSELECTED` ([`super::window::goes_back`]), or what it may call: a calculation group's
    /// expressions, a function of the model.
    pub(super) allselected: bool,
    /// Something of the model turns a relationship (`CROSSFILTER`, `USERELATIONSHIP`).
    pub(super) turns: bool,
}

/// Whether DAX `text` may turn a relationship.
pub(super) fn turns(text: &str) -> bool {
    let up = text.to_ascii_uppercase();
    up.contains("CROSSFILTER") || up.contains("USERELATIONSHIP")
}

fn measure_facts_of(model: &bicraft_model::SemanticModel, hash: u64) -> MeasureFacts {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // (`text` holds expressions and more: a window function in it may have no relation)
    let names = |text: &str| {
        let up = text.to_ascii_uppercase();
        ["ALLSELECTED", "OFFSET", "INDEX", "WINDOW", "RANK(", "ROWNUMBER"]
            .iter()
            .any(|w| up.contains(w))
    };
    let functions = model.extra.get("functions");
    let mut turned = functions.is_some_and(|f| turns(&f.to_string()));
    let mut allselected = model
        .extra
        .get("functions")
        .is_some_and(|f| names(&f.to_string()));
    for t in &model.tables {
        let group = t.extra.get("calculationGroup");
        allselected = allselected || group.is_some_and(|g| names(&g.to_string()));
        let columns = t.columns.iter().filter_map(|c| c.expression.as_deref());
        let partitions = t.partitions.iter().filter_map(|p| p.expression.as_deref());
        turned = turned
            || group.is_some_and(|g| turns(&g.to_string()))
            || (columns.chain(partitions))
                .chain(t.measures.iter().map(|m| m.expression.as_str()))
                .any(turns);
        for m in &t.measures {
            std::hash::Hash::hash(&(&t.name, &m.name, &m.expression), &mut h);
            let parsed = || {
                let (e, _) = bicraft_dax::parse_expression(&m.expression);
                e.into_iter().collect()
            };
            allselected = allselected || super::window::goes_back(&m.expression, parsed);
        }
    }
    MeasureFacts {
        model: hash,
        fingerprint: std::hash::Hasher::finish(&h),
        allselected,
        turns: turned,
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

#[cfg(test)]
mod tests {
    use bicraft_vertipaq::system::TextStorage;

    use super::*;

    /// The map from few values to many is the one that looking each up gives: values of `dst` that share a key, of `src` that
    /// do, blanks, keys the other side does not have, numbers among texts.
    #[test]
    fn a_map_from_few_values_is_the_one_from_an_index_of_the_many() {
        let column = |cells: Vec<CellValue>| {
            ColData::of_loaded(bicraft_vertipaq::CodedColumn::from_values(cells).unwrap()).unwrap()
        };
        let text = |i: usize| match i % 7 {
            0 => CellValue::Text(format!("KEY {}", i / 3)),
            1 => CellValue::Text(format!("key {} ", i / 3)),
            2 => CellValue::Int((i / 3) as i64),
            _ => CellValue::Text(format!("key {}", i / 3)),
        };
        let keys = bicraft_vertipaq::system::TextStorage::for_culture("en-US", true);
        let key = |v: &CellValue| Key::related(v, &keys);
        let many = column((0..60_000).map(text).collect());
        for step in [1usize, 37, 401] {
            let few = column((0..400).map(|i| text(59_000 + i * step)).collect());
            let got = build_from_few(&few, &many, key).unwrap();
            let want = build_by_index(&few, &many, key);
            assert_eq!(got.map, want.map, "step {step}");
            assert_eq!(got.unmatched, want.unmatched, "step {step}");
            assert!(got.map.iter().any(|code| *code != NONE));
            assert_eq!(build(&few, &many, &keys).map, want.map);
        }
    }

    /// Texts matched by their bytes on every thread give the map that looking each key up does, whichever column is longer: texts
    /// spelled two ways on either side, blanks, texts that the other side has not, languages that tell a case apart or not.
    #[test]
    fn texts_matched_by_their_bytes_give_the_map_of_their_keys() {
        use bicraft_vertipaq::{GrowingColumn, Rows, TextRows};
        let column = |texts: Vec<Option<String>>| {
            let mut rows = TextRows::with_capacity(texts.len());
            for t in &texts {
                match t {
                    Some(t) => assert!(rows.push(t)),
                    None => rows.push_blank(),
                }
            }
            let mut column = GrowingColumn::default();
            let run = &crate::pbix_struct::on_pool;
            column.append_later(Rows::Texts(rows), run).unwrap();
            ColData::of_loaded(column.finish(run).unwrap()).unwrap()
        };
        let text = |i: usize| match i % 11 {
            0 => None,
            1 => Some(format!("KEY of some length {}", i / 3)),
            2 => Some(format!("é{}", i / 3)),
            3 => Some(format!("É{}", i / 3)),
            4 => Some(String::new()),
            5 => Some(format!("{i}")),
            _ => Some(format!("key of some length {}", i / 3)),
        };
        let many = column((0..60_000).map(text).collect());
        let few = column((0..9_000).map(|i| text(50_000 + i * 3)).collect());
        let mut matched = 0;
        for keys in [
            bicraft_vertipaq::system::TextStorage::for_culture("en-US", false),
            bicraft_vertipaq::system::TextStorage::for_culture("fr-FR", false),
            bicraft_vertipaq::system::TextStorage::for_culture("tr-TR", false),
            bicraft_vertipaq::system::TextStorage::exact(),
        ] {
            let key = |v: &CellValue| Key::related(v, &keys);
            for (src, dst) in [(&few, &many), (&many, &few)] {
                let got = rel_texts::map(src, dst, &keys).expect("texts in memory");
                let want = build_by_index(src, dst, key);
                assert_eq!(got, *want.map);
                matched += got.iter().filter(|code| **code != NONE).count();
            }
        }
        assert!(matched > 1_000, "{matched}");
        // (a mark after a letter: the key tells)
        let marked = column(vec![Some("e\u{301}".into())]);
        let french = bicraft_vertipaq::system::TextStorage::for_culture("fr-FR", false);
        assert!(rel_texts::map(&marked, &many, &french).is_none());
    }

    /// Whole numbers and amounts far from one another are related as their keys relate them, but those of which two have the same double.
    #[test]
    fn numbers_far_from_one_another_are_related_as_their_keys_are() {
        let column = |cells: Vec<CellValue>| {
            ColData::of_loaded(bicraft_vertipaq::CodedColumn::from_values(cells).unwrap()).unwrap()
        };
        let keys = TextStorage::for_culture("en-US", false);
        let key = |v: &CellValue| Key::related(v, &keys);
        let far = |i: usize| (i as i64 - 9_000) * 9_999_999_967;
        let of = |kind: fn(i64) -> CellValue, by: usize, n: usize| {
            let cell = |i: usize| {
                if i % 50 == 3 {
                    CellValue::Null
                } else {
                    kind(far(i * by))
                }
            };
            column((0..n).map(cell).collect())
        };
        for kind in [CellValue::Int as fn(i64) -> CellValue, CellValue::Decimal] {
            let (many, few) = (of(kind, 1, 20_000), of(kind, 7, 4_000));
            for (src, dst) in [(&few, &many), (&many, &few)] {
                assert!(build_ints(src, dst).is_none());
                let want = build_by_index(src, dst, key);
                assert!(want.unmatched && want.map.iter().any(|to| *to != NONE));
                assert_eq!(rel_texts::map(src, dst, &keys).unwrap(), *want.map);
            }
        }
        let (whole, amount) = (of(CellValue::Int, 1, 3_000), of(CellValue::Decimal, 1, 3_000));
        assert!(rel_texts::map(&whole, &amount, &keys).is_none());
        let past = column((0..3_000).map(|i| CellValue::Int((1 << 53) + i)).collect());
        assert!(rel_texts::map(&whole, &past, &keys).is_none());
    }

    /// Numbers made to share a hash are left to their keys, and are related all the same.
    #[test]
    fn numbers_made_to_share_a_hash_are_left_to_their_keys() {
        // (the inverse of the constant that the hash multiplies by, found by Newton's steps)
        let by = 0x9e37_79b9_7f4a_7c15u64;
        let back = (0..6).fold(by, |x, _| x.wrapping_mul(2u64.wrapping_sub(by.wrapping_mul(x))));
        let alike = (0u64..1 << 24).map(|low| (0x1234_5678 << 32 | low).wrapping_mul(back));
        let alike = alike.map(|n| n ^ n >> 32).filter(|n| *n < 1 << 53);
        let cells: Vec<CellValue> = alike.take(3_000).map(|n| CellValue::Int(n as i64)).collect();
        assert_eq!(cells.len(), 3_000);
        let column = |cells: Vec<CellValue>| {
            ColData::of_loaded(bicraft_vertipaq::CodedColumn::from_values(cells).unwrap()).unwrap()
        };
        let (many, few) = (
            column(cells.clone()),
            column(cells.into_iter().step_by(2).collect()),
        );
        let keys = TextStorage::for_culture("en-US", false);
        for (src, dst) in [(&few, &many), (&many, &few)] {
            assert!(rel_texts::map(src, dst, &keys).is_none());
            let want = build_by_index(src, dst, |v: &CellValue| Key::related(v, &keys));
            assert_eq!(build(src, dst, &keys).map, want.map);
        }
    }

    /// Texts in memory are related by their bytes as their keys relate them, whichever column has more: texts that differ by their
    /// case, or by a letter beyond ASCII, blanks, texts the other side does not have.
    #[test]
    fn texts_in_memory_are_related_as_their_keys_are() {
        let column = |cells: Vec<CellValue>| {
            ColData::of_loaded(bicraft_vertipaq::CodedColumn::from_values(cells).unwrap()).unwrap()
        };
        let text = |i: usize| match i % 9 {
            0 => CellValue::Text(format!("KEY {}", i / 3)),
            1 => CellValue::Text(format!("É{}", i / 5)),
            2 => CellValue::Text(format!("é{}", i / 5)),
            3 if i.is_multiple_of(7) => CellValue::Null,
            _ => CellValue::Text(format!("key {}", i / 3)),
        };
        for culture in ["en-US", "fr-FR"] {
            let keys = TextStorage::for_culture(culture, false);
            let key = |v: &CellValue| Key::related(v, &keys);
            let many = column((0..50_000).map(text).collect());
            // (in the other case, where they are of letters that have one)
            let other = |cell: CellValue| match cell {
                CellValue::Text(text) => CellValue::Text(text.to_ascii_lowercase()),
                cell => cell,
            };
            let few = column((0..3_000).map(|i| other(text(48_000 + i * 3))).collect());
            for (src, dst) in [(&few, &many), (&many, &few), (&few, &few)] {
                let want = build_by_index(src, dst, key);
                let got = rel_texts::map(src, dst, &keys);
                assert!(got.is_some_and(|got| got == *want.map), "{culture}");
                let made = build(src, dst, &keys);
                assert_eq!((made.map, made.unmatched), (want.map, want.unmatched));
            }
        }
    }
}
