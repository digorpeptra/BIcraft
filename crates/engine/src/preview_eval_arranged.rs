//! The relation of a window function (`RANK`, `ROWNUMBER`, `INDEX`, `OFFSET`, `WINDOW`) sorted once
//! for every row that asks (`docs/storage-engine.md`, "Ranks within groups"; G833, G846).
//!
//! Role: sort partition row (fast-path)
//!
//! - **What is kept** ([`Arranged`]): the rows by partition then order, each row's place and rank,
//!   and the columns that tell the current row. A row that asks finds its own by a map of the
//!   values of these columns, made once for each set of them that has one value.
//! - **For whom** ([`Asked`]): the arrangement serves another row when nothing it was made of can
//!   differ there. A relation that is a variable is the same table; one of `ALL` or `ALLSELECTED`
//!   does not read the filters of the row; a measure it is ordered by reads them but for those on
//!   the relation's own columns, which the context transition replaces. What is not known to be so is
//!   told apart by every filter there is, or made for each row as before.
//! - **All the rows at once** ([`Engine::each_ranked`]): `ADDCOLUMNS(t, "r", RANK(…, t, …))` reads
//!   the ranks off the arrangement, looking no row up.
//!
//! The general evaluator (no column store) sorts for each row (`preview_eval_window.rs`), and is
//! what the tests compare with.

use std::cell::{OnceCell, RefCell};
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};
use std::hash::BuildHasherDefault;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_scan::pool;
use bicraft_vertipaq::system::TextStorage;

use super::super::super::dq::codes::Mix;
use super::super::super::{Fail, limit, sort, store::ColData, store::Key};
use super::super::mem::Charge;
use super::super::once::inside;
use super::super::storage::{RelKey, pure_function, rel_key};
use super::super::{
    Bind, ColId, Engine, FCtx, FKind, Filter, MAX_EXPR_DEPTH, Narrowed, RowB, Scope, TCol, Tab, TabId, V,
    lineage_at, num, push_row, ranks,
};
use super::{
    Blanks, Clauses, KeysOf, MAX_PAIR_SEARCH, Outer, dax_error, internal_error, no_current_row, outer_in,
};

/// The key of each of some values.
pub(super) type Keys = Vec<Option<Key>>;

type Quick<K, T> = HashMap<K, T, BuildHasherDefault<Mix>>;

/// Arrangements kept in an evaluation: the measures of a visual, each in a few contexts.
const KEPT: usize = limit(16, 2);

/// Cells whose values are looked for one by one before those of all of them are listed.
const FEW_CELLS: usize = limit(8, 1);

/// Rows a task sorts or numbers.
const CHUNK: usize = limit(1 << 14, 8);

/// Rows of a partition from which it is sorted by several threads.
const LARGE: usize = limit(1 << 17, 24);

/// Bytes an arrangement takes for a row, about, beside those of a key column.
const ROW_BYTES: usize = 20;

/// The first number of the values that are not negative, in an order key.
const ZERO: u64 = 1 << 63;

/// The values of a column of the relation: those of its rows, or the different ones and which of
/// them each row has.
#[derive(Clone)]
pub(super) struct Column {
    pub(super) vals: Arc<Vec<V>>,
    at: Option<Arc<Vec<u32>>>,
    /// Each of `vals` has its own key.
    own: bool,
}

impl Column {
    pub(super) fn get(&self, row: usize) -> &V {
        self.vals.get(self.place(row)).unwrap_or(&V::Blank)
    }

    /// Where the value of a row is.
    fn place(&self, row: usize) -> usize {
        match &self.at {
            Some(at) => at.get(row).map_or(usize::MAX, |i| *i as usize),
            None => row,
        }
    }

    /// What `of`, one for each of `vals`, has for a row.
    pub(super) fn of_each<'k>(&self, of: &'k [Option<Key>], row: usize) -> &'k Option<Key> {
        of.get(self.place(row)).unwrap_or(&None)
    }

    /// What `of`, one for each of `vals`, gives each row.
    fn spread<T: Copy + Default>(&self, of: Vec<T>) -> Vec<T> {
        match &self.at {
            Some(at) => at
                .iter()
                .map(|i| of.get(*i as usize).copied().unwrap_or_default())
                .collect(),
            None => of,
        }
    }

    /// Whether every row has the value `other` has there.
    fn same(&self, other: &Column, rows: usize) -> bool {
        Arc::ptr_eq(&self.vals, &other.vals)
            && match (&self.at, &other.at) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (None, None) => true,
                _ => false,
            }
            || (0..rows).all(|r| self.get(r) == other.get(r))
    }

    /// A number for each row, the same for the values that are one stored value, and how many there may be.
    fn numbers(&self, texts: &TextStorage) -> Numbered {
        if self.own
            && let Some(at) = &self.at
        {
            return (Arc::clone(at), self.vals.len());
        }
        let mut found: HashMap<Option<Key>, u32> = HashMap::new();
        let of: Vec<u32> = keys_of(&self.vals, texts)
            .into_iter()
            .map(|k| {
                let next = u32::try_from(found.len()).unwrap_or(u32::MAX);
                *found.entry(k).or_insert(next)
            })
            .collect();
        (Arc::new(self.spread(of)), found.len())
    }

    /// A number for each row that grows as `ORDERBY` orders the values, equal for its ties.
    fn places(&self, lang: super::TextOrder, desc: bool, blanks: Blanks) -> Result<Vec<u64>, Fail> {
        Ok(self.spread(places(lang, &self.vals, desc, blanks)?))
    }
}

type Numbered = (Arc<Vec<u32>>, usize);

/// A column held by codes: the model's column it is, its values, the code of each row.
type Coded = (Option<ColId>, Arc<ColData>, Arc<Vec<u32>>);

/// The values of a clause, and the model's column it is.
type Clause = (Column, Option<ColId>);

/// The columns of the clauses, and those that break the ties of the order.
#[derive(Clone, Copy)]
struct Clausal<'c> {
    part: &'c [Clause],
    order: &'c [Clause],
    matchby: &'c [Clause],
    tie: &'c [Column],
}

/// The key of each value, made on the scan pool.
fn keys_of(vals: &[V], texts: &TextStorage) -> Vec<Option<Key>> {
    let part = |p: usize| {
        let from = p.saturating_mul(CHUNK);
        let some = vals.iter().skip(from).take(CHUNK);
        some.map(|v| v.stored_key(texts)).collect::<Vec<_>>()
    };
    match pool::map(vals.len().div_ceil(CHUNK), part) {
        Some(parts) => parts.into_iter().flatten().collect(),
        None => vals.iter().map(|v| v.stored_key(texts)).collect(),
    }
}

/// [`super::order_cmp`] as a number for each value.
fn places(lang: super::TextOrder, vals: &[V], desc: bool, blanks: Blanks) -> Result<Vec<u64>, Fail> {
    // (a blank by default is after the negative numbers and before zero, texts and booleans)
    const BLANK: u64 = ZERO - 1;
    const NAN: u64 = 1;
    let simple = vals
        .iter()
        .all(|v| matches!(v, V::Blank | V::Num(_) | V::Date(_) | V::Cur(_)));
    let mut out = Vec::with_capacity(vals.len());
    if vals.iter().all(|v| matches!(v, V::Blank | V::Cur(_))) {
        // (amounts by their ten-thousandths, one less for those below zero, which leaves the blank its place)
        for v in vals {
            out.push(match v {
                V::Cur(n) if *n < 0 => n.saturating_sub(1).cast_unsigned() ^ ZERO,
                V::Cur(n) => n.cast_unsigned() ^ ZERO,
                _ => BLANK,
            });
        }
    } else if simple {
        for v in vals {
            out.push(match num(v)? {
                None => BLANK,
                Some(x) if x.is_nan() => NAN,
                // (-0 is 0)
                Some(x) if x < 0.0 => !x.to_bits(),
                Some(x) => (x + 0.0).to_bits() | ZERO,
            });
        }
    } else {
        let held: Vec<usize> = vals
            .iter()
            .enumerate()
            .filter(|(_, v)| !v.is_blank())
            .map(|(i, _)| i)
            .collect();
        out.resize(vals.len(), BLANK);
        let blank = &V::Blank;
        let mut place = 0u64;
        for (i, other) in ranks::in_order(lang, &held, false, |i| vals.get(i).unwrap_or(blank)) {
            place = place.saturating_add(u64::from(other));
            let negative = match vals.get(i) {
                Some(V::Num(x) | V::Date(x)) => x.is_nan() || *x < 0.0,
                Some(V::Cur(n) | V::Whole(n)) => *n < 0,
                Some(V::Large(n)) => **n < 0,
                _ => false,
            };
            if let Some(slot) = out.get_mut(i) {
                *slot = if negative { place } else { place | ZERO };
            }
        }
    }
    for (x, v) in out.iter_mut().zip(vals) {
        *x = match (v.is_blank(), blanks) {
            (true, Blanks::First) => 0,
            (true, Blanks::Last) => u64::MAX,
            _ if desc => !*x,
            _ => *x,
        };
    }
    Ok(out)
}

/// Lists of rows, one after the other: list `i` is `rows[starts[i]..starts[i + 1]]`.
#[derive(Default)]
struct Lists {
    starts: Vec<u32>,
    rows: Vec<u32>,
}

impl Lists {
    /// The rows of each number of `of`, ascending; `None`: more rows than are counted.
    fn new(of: &[u32], lists: usize) -> Option<Lists> {
        u32::try_from(of.len()).ok()?;
        let mut starts = vec![0u32; lists.checked_add(1)?];
        for x in of {
            let n = starts.get_mut((*x as usize).checked_add(1)?)?;
            *n = n.saturating_add(1);
        }
        let mut sum = 0u32;
        for s in &mut starts {
            sum = sum.saturating_add(*s);
            *s = sum;
        }
        let mut next = starts.clone();
        let mut rows = vec![0u32; of.len()];
        for (r, x) in (0u32..).zip(of) {
            let at = next.get_mut(*x as usize)?;
            *rows.get_mut(*at as usize)? = r;
            *at = at.saturating_add(1);
        }
        Some(Lists { starts, rows })
    }

    fn range(&self, i: usize) -> std::ops::Range<usize> {
        let at = |i: usize| self.starts.get(i).map_or(0, |s| *s as usize);
        at(i)..at(i.saturating_add(1))
    }

    fn get(&self, i: usize) -> &[u32] {
        self.rows.get(self.range(i)).unwrap_or_default()
    }

    fn len(&self) -> usize {
        self.starts.len().saturating_sub(1)
    }
}

/// A column that tells the current row.
struct KeyColumn {
    c: ColId,
    column: Column,
    numbers: OnceCell<Numbered>,
    /// The number of each key.
    found: OnceCell<HashMap<Option<Key>, u32>>,
}

impl KeyColumn {
    fn numbers(&self, texts: &TextStorage) -> &Numbered {
        self.numbers.get_or_init(|| self.column.numbers(texts))
    }

    /// The number of the rows whose key is `k`.
    fn number(&self, k: &Option<Key>, texts: &TextStorage) -> Option<u32> {
        let found = self.found.get_or_init(|| {
            let (of, _) = self.numbers(texts);
            let keys = keys_of(&self.column.vals, texts);
            match &self.column.at {
                Some(at) => {
                    // (a value no row has finds none)
                    let mut met = vec![u32::MAX; keys.len()];
                    for (i, x) in at.iter().zip(of.iter()) {
                        if let Some(m) = met.get_mut(*i as usize) {
                            *m = *x;
                        }
                    }
                    let met = keys.into_iter().zip(met);
                    met.filter(|(_, x)| *x != u32::MAX).collect()
                }
                None => keys.into_iter().zip(of.iter().copied()).collect(),
            }
        });
        found.get(k).copied()
    }
}

/// The rows that some values of the key columns tell.
#[derive(Default)]
struct Sought<'w> {
    /// Every row, as far as columns of one value say.
    all: bool,
    /// Those of a group of an index, and which columns that is by.
    of: Option<(Rc<Index>, u64, u32)>,
    /// The columns that have several values, and the numbers of these.
    free: Vec<(&'w Numbered, HashSet<u32>)>,
}

/// The rows by the numbers of some key columns together.
struct Index {
    levels: Vec<Quick<u64, u32>>,
    lists: Lists,
}

fn pair(a: u32, b: u32) -> u64 {
    u64::from(a) << 32 | u64::from(b)
}

/// A relation sorted into partitions.
pub(super) struct Arranged {
    pub(super) tab: Tab,
    /// The rows of each partition, in order.
    parts: Lists,
    /// Per row: its partition, its place in `parts.rows`.
    part_of: Arc<Vec<u32>>,
    place: Vec<u32>,
    /// Per row: what `RANK` or `ROWNUMBER` gives it.
    ranks: Vec<u32>,
    keys: Vec<KeyColumn>,
    texts: TextStorage,
    /// By the key columns that have one value, a bit each.
    indexes: RefCell<HashMap<u64, Rc<Index>>>,
    /// The ranks told so far, by the columns of an index and the group there.
    told: RefCell<HashMap<(u64, u32), V>>,
    _held: Charge,
}

impl Arranged {
    /// The rows of partition `p` in order.
    pub(super) fn part(&self, p: usize) -> &[u32] {
        self.parts.get(p)
    }

    /// The partition of row `r` and its place there.
    pub(super) fn at(&self, r: usize) -> Option<(usize, usize)> {
        let p = *self.part_of.get(r)? as usize;
        let from = self.parts.range(p).start;
        Some((p, (*self.place.get(r)? as usize).checked_sub(from)?))
    }

    pub(super) fn rank(&self, r: usize) -> Option<usize> {
        self.ranks.get(r).map(|x| *x as usize)
    }

    /// Where the rows whose key columns have the values `bound` are.
    fn sought(&self, bound: &[Outer]) -> Sought<'_> {
        let mut fixed: Vec<(usize, u32)> = Vec::new();
        let mut free: Vec<(&Numbered, HashSet<u32>)> = Vec::new();
        for (i, (k, o)) in self.keys.iter().zip(bound).enumerate() {
            match o {
                Ok(x) => match k.number(x, &self.texts) {
                    Some(n) if i < 64 => fixed.push((i, n)),
                    Some(n) => free.push((k.numbers(&self.texts), HashSet::from([n]))),
                    None => return Sought::default(),
                },
                Err(set) => {
                    let numbers = set.iter().filter_map(|x| k.number(x, &self.texts));
                    free.push((k.numbers(&self.texts), numbers.collect()));
                }
            }
        }
        if fixed.is_empty() {
            return Sought {
                all: true,
                free,
                ..Sought::default()
            };
        }
        let mask = fixed.iter().fold(0u64, |m, (i, _)| m | 1 << i);
        let Some(index) = self.index(mask) else {
            return Sought::default();
        };
        let mut group = 0u32;
        for (level, (_, n)) in index.levels.iter().zip(&fixed) {
            match level.get(&pair(group, *n)) {
                Some(g) => group = *g,
                None => return Sought::default(),
            }
        }
        Sought {
            all: false,
            of: Some((index, mask, group)),
            free,
        }
    }

    /// The rows whose key columns have the values `bound`, ascending.
    fn current(&self, bound: &[Outer]) -> Vec<usize> {
        self.rows_of(&self.sought(bound))
    }

    fn rows_of(&self, sought: &Sought<'_>) -> Vec<usize> {
        let kept = |r: &usize| {
            let mut free = sought.free.iter();
            free.all(|((of, _), set)| of.get(*r).is_some_and(|n| set.contains(n)))
        };
        match &sought.of {
            Some((index, _, group)) => {
                let rows = index.lists.get(*group as usize).iter();
                rows.map(|r| *r as usize).filter(kept).collect()
            }
            None if sought.all => (0..self.place.len()).filter(kept).collect(),
            None => Vec::new(),
        }
    }

    /// The rank of the rows whose key columns have the values `bound`, and how many rows were read to tell it: those that one value
    /// of each column tells are read once, whoever asks after.
    fn rank_told(&self, bound: &[Outer]) -> (V, usize) {
        let sought = self.sought(bound);
        let known = match &sought.of {
            Some((_, mask, group)) if sought.free.is_empty() => Some((*mask, *group)),
            _ => None,
        };
        if let Some(v) = known.and_then(|k| self.told.borrow().get(&k).cloned()) {
            return (v, 1);
        }
        let rows = self.rows_of(&sought);
        let read = match &sought.of {
            Some((index, _, group)) => index.lists.get(*group as usize).len(),
            None if sought.all => self.place.len(),
            None => 0,
        };
        #[cfg(test)]
        RANKED.with(|n| n.set(n.get().saturating_add(read)));
        let v = self.rank_of(rows.into_iter());
        if let Some(k) = known {
            self.told.borrow_mut().insert(k, v.clone());
        }
        (v, read.saturating_add(1))
    }

    fn index(&self, mask: u64) -> Option<Rc<Index>> {
        if let Some(x) = self.indexes.borrow().get(&mask) {
            return Some(Rc::clone(x));
        }
        let mut group = vec![0u32; self.place.len()];
        let mut levels = Vec::new();
        let mut lists = 1usize;
        for (_, k) in (0..64).zip(&self.keys).filter(|(i, _)| mask >> i & 1 == 1) {
            let mut level: Quick<u64, u32> = Quick::default();
            for (g, n) in group.iter_mut().zip(k.numbers(&self.texts).0.iter()) {
                let next = u32::try_from(level.len()).ok()?;
                *g = *level.entry(pair(*g, *n)).or_insert(next);
            }
            lists = level.len();
            levels.push(level);
        }
        let index = Rc::new(Index {
            levels,
            lists: Lists::new(&group, lists)?,
        });
        self.indexes.borrow_mut().insert(mask, Rc::clone(&index));
        Some(index)
    }

    /// Whether no two rows have the same values in the key columns.
    fn told_apart(&self) -> bool {
        let mut packed = vec![0u64; self.place.len()];
        let mut all = 1u64;
        for k in &self.keys {
            let (of, card) = k.numbers(&self.texts);
            let card = (*card as u64).max(1);
            let Some(more) = all.checked_mul(card) else {
                return false;
            };
            all = more;
            for (p, n) in packed.iter_mut().zip(of.iter()) {
                *p = p.wrapping_mul(card).wrapping_add(u64::from(*n));
            }
        }
        let words = usize::try_from(all / 64).unwrap_or(usize::MAX);
        if words <= packed.len() {
            let mut met = vec![0u64; words.saturating_add(1)];
            return packed.iter().all(|p| {
                let bit = 1u64 << (p % 64);
                let word = usize::try_from(p / 64).ok().and_then(|w| met.get_mut(w));
                word.is_some_and(|w| {
                    let new = *w & bit == 0;
                    *w |= bit;
                    new
                })
            });
        }
        let mut met: HashSet<u64, BuildHasherDefault<Mix>> = HashSet::default();
        met.reserve(packed.len());
        packed.iter().all(|p| met.insert(*p))
    }

    /// The rank of the current rows `rows`: blank without one, or when they disagree (a total row).
    pub(super) fn rank_of(&self, rows: impl Iterator<Item = usize>) -> V {
        let mut found: Option<usize> = None;
        for r in rows {
            match (found, self.rank(r)) {
                (Some(x), Some(v)) if x != v => return V::Blank,
                (_, v) => found = v.or(found),
            }
        }
        found.map_or(V::Blank, |x| V::Num(x as f64))
    }
}

/// A variable an arrangement reads.
#[derive(PartialEq)]
enum Named {
    Value(u8, V),
    /// The address of its rows, which the arrangement holds.
    Table(usize),
}

/// The text of what is read, the filters by content, and the values of the rows around.
type Around = (String, Vec<u64>, Vec<(ColId, V)>);

/// All an arrangement is made of.
#[derive(PartialEq)]
struct Asked {
    total: bool,
    dense: bool,
    keys_of: KeysOf,
    relation: Option<Expr>,
    order: Vec<(Expr, bool, Option<Blanks>)>,
    blanks: Blanks,
    partition: Vec<Expr>,
    matchby: Vec<Expr>,
    names: Vec<(String, Named)>,
    rels: RelKey,
    /// What the filter context, the rows around and the outer filters say, for what reads them.
    around: Option<Around>,
}

/// An arrangement kept, with the tables whose addresses tell it.
pub(in super::super) struct Kept {
    asked: Asked,
    _tables: Vec<Tab>,
    arranged: Rc<Arranged>,
}

/// The cells of some columns that rows show: how many times it was asked, then all of them.
pub(in super::super) enum Shown {
    Asked(usize),
    Rows(Rc<HashSet<Vec<u32>>>),
}

/// The columns, the filters and the relationships cells are shown under.
pub(in super::super) type Cells = Vec<((Vec<ColId>, Vec<u64>, RelKey), Shown)>;

/// What the rows of a relation have, wherever the row that asks is.
struct Source {
    /// The model columns a row filters by once it is a filter context.
    cols: Vec<ColId>,
    /// The names of all its columns, in lower case.
    names: Vec<String>,
    /// A measure is read in its rows.
    measure: bool,
    /// The filters `ALLSELECTED` restores are read.
    outer: bool,
}

/// What is asked, the tables it names, and the relation when its rows are known here.
type AskedFor = (Asked, Vec<Tab>, Option<Source>);

/// Where a table's rows are.
fn address(t: &Tab) -> usize {
    match t {
        Tab::Tuples { rows, .. } => rows.address(),
        Tab::Rows { rows, ext, .. } => match ext {
            Some(e) => Arc::as_ptr(e).addr(),
            None => Arc::as_ptr(rows).addr(),
        },
    }
}

impl Engine<'_, '_> {
    /// The table a variable of `s` holds, when `e` names one.
    pub(super) fn variable_table(&mut self, e: &Expr, s: &Scope) -> Option<Tab> {
        let Expr::Name { name, .. } = e else {
            return None;
        };
        let lower = name.to_lowercase();
        match &s.env.iter().rev().find(|(n, _)| *n == lower)?.1 {
            Bind::T(t) => Some(t.clone()),
            Bind::L(l) => {
                let l = Rc::clone(l);
                self.force_lazy(&l).ok()
            }
            Bind::S(_) | Bind::C(_) | Bind::D(_) => None,
        }
    }

    fn source_of_cols(&self, cols: Vec<ColId>) -> Source {
        let name = |c: &ColId| self.cols.get(*c).map(|i| i.name.to_lowercase());
        Source {
            names: cols.iter().filter_map(name).collect(),
            cols,
            measure: false,
            outer: false,
        }
    }

    /// The relation `e` when its rows do not depend on the filter context; `None`: they may.
    fn free_source(&mut self, e: &Expr, s: &Scope, depth: usize) -> Option<Source> {
        if depth > MAX_EXPR_DEPTH {
            return None;
        }
        let d = depth.saturating_add(1);
        if let Some(t) = self.variable_table(e, s) {
            let cols = self.tab_cols(&t);
            return Some(Source {
                cols: cols.iter().filter_map(|c| c.lin).collect(),
                names: cols.iter().map(|c| self.tcol_name(c).to_lowercase()).collect(),
                measure: false,
                outer: false,
            });
        }
        let Expr::Call { name, args, .. } = e else {
            return None;
        };
        let up = name.to_ascii_uppercase();
        match (up.as_str(), args.as_slice()) {
            ("ALL" | "ALLNOBLANKROW" | "ALLSELECTED", [Some(Expr::Name { name, .. })]) => {
                let t = self.table_id(name)?;
                let cols = self.tabs.get(t).map(|i| i.cols.clone())?;
                let mut src = self.source_of_cols(cols);
                src.outer = up == "ALLSELECTED";
                Some(src)
            }
            ("ALL" | "ALLNOBLANKROW" | "ALLSELECTED", [Some(_), ..]) => {
                let cols = args.iter().map(|a| self.col_ref(a.as_ref()?));
                let mut src = cols.collect::<Option<Vec<_>>>().map(|c| self.source_of_cols(c))?;
                src.outer = up == "ALLSELECTED";
                Some(src)
            }
            ("CROSSJOIN", [Some(_), ..]) => {
                let mut all = self.source_of_cols(Vec::new());
                for a in args {
                    let one = self.free_source(a.as_ref()?, s, d)?;
                    all.cols.extend(one.cols);
                    all.names.extend(one.names);
                    all.measure |= one.measure;
                    all.outer |= one.outer;
                }
                Some(all)
            }
            ("SUMMARIZE", [Some(of), by @ ..]) if !by.is_empty() => {
                let src = self.free_source(of, s, d)?;
                let by = by.iter().map(|a| self.col_ref(a.as_ref()?));
                let by = by.collect::<Option<Vec<_>>>()?;
                // (a column of another table is reached by the relationships of the filter context)
                if !by.iter().all(|c| src.cols.contains(c)) {
                    return None;
                }
                Some(Source {
                    measure: src.measure,
                    outer: src.outer,
                    ..self.source_of_cols(by)
                })
            }
            ("FILTER", [Some(of), Some(pred)]) => {
                let mut src = self.free_source(of, s, d)?;
                self.read_in_rows(pred, &mut src, s, d).then_some(src)
            }
            ("ADDCOLUMNS", [Some(of), added @ ..]) if !added.is_empty() => {
                let mut src = self.free_source(of, s, d)?;
                let mut names = Vec::new();
                for two in added.chunks(2) {
                    let [Some(Expr::Str { value, .. }), Some(e)] = two else {
                        return None;
                    };
                    if !self.read_in_rows(e, &mut src, s, d) {
                        return None;
                    }
                    names.push(value.to_lowercase());
                }
                src.names.extend(names);
                Some(src)
            }
            _ => None,
        }
    }

    /// Whether `e`, evaluated in each row of `src`, reads its columns, constants, variables and
    /// measures alone (noted in `src`).
    fn read_in_rows(&mut self, e: &Expr, src: &mut Source, s: &Scope, depth: usize) -> bool {
        if depth > MAX_EXPR_DEPTH {
            return false;
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                let of = s.env.iter().rev().find(|(n, _)| *n == lower);
                matches!(of, Some((_, Bind::S(_) | Bind::C(_) | Bind::D(_))))
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                if let Some(c) = self.col_ref(e) {
                    return src.cols.contains(&c);
                }
                if table.is_none() {
                    let lower = name.to_lowercase();
                    if src.names.contains(&lower) {
                        return true;
                    }
                    // (a column an outer iterator added goes before a measure)
                    let added = |b: &RowB| match b {
                        RowB::Tuple { cols, .. } => {
                            cols.iter().any(|c| self.tcol_name(c).to_lowercase() == lower)
                        }
                        RowB::Row { table, .. } => self.tabs.get(*table).is_none_or(|t| t.query),
                    };
                    if s.rc.iter().any(added) {
                        return false;
                    }
                }
                src.measure = true;
                self.measure_def(table.as_deref(), name).is_some() && self.pure_exprs(&[e])
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("CALCULATE") => {
                src.measure = true;
                let [Some(body), filters @ ..] = args.as_slice() else {
                    return false;
                };
                self.direct_agg(body, s.env, 0).is_some()
                    && self.pure_exprs(&[e])
                    && filters
                        .iter()
                        .all(|f| f.as_ref().is_some_and(|f| self.rowless_filter(f, s.env)))
            }
            Expr::Call { name, args, .. } => {
                pure_function(&name.to_ascii_uppercase(), args.len())
                    && args.iter().flatten().all(|a| self.read_in_rows(a, src, s, d))
            }
            Expr::Unary { .. } | Expr::Binary { .. } => {
                inside(e).into_iter().all(|x| self.read_in_rows(x, src, s, d))
            }
            _ => false,
        }
    }

    /// The variables `es` name.
    fn names_in(&mut self, es: &[&Expr], s: &Scope, tables: &mut Vec<Tab>) -> Option<Vec<(String, Named)>> {
        let mut out: Vec<(String, Named)> = Vec::new();
        let mut left: Vec<&Expr> = es.to_vec();
        while let Some(e) = left.pop() {
            // (a variable inside would hide the scope's)
            if matches!(e, Expr::Var { .. }) {
                return None;
            }
            left.extend(inside(e));
            let Expr::Name { name, .. } = e else {
                continue;
            };
            let lower = name.to_lowercase();
            if out.iter().any(|(n, _)| *n == lower) {
                continue;
            }
            let bound = match s.env.iter().rev().find(|(n, _)| *n == lower) {
                None => continue,
                Some((_, Bind::S(v))) => Named::Value(0, v.clone()),
                Some((_, Bind::C(v))) => Named::Value(1, v.clone()),
                Some((_, Bind::D(v))) => Named::Value(2, v.clone()),
                Some((_, Bind::T(_) | Bind::L(_))) => {
                    let t = self.variable_table(e, s)?;
                    let at = address(&t);
                    tables.push(t);
                    Named::Table(at)
                }
            };
            out.push((lower, bound));
        }
        Some(out)
    }

    /// What tells the arrangement of `c` for the row of `s` from others, the tables it holds, and
    /// what its rows have where they do not depend on the filter context; `None`: it is made for this
    /// row alone.
    fn asked(
        &mut self,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Option<AskedFor>, Fail> {
        let clauses: Vec<&Expr> = c
            .order
            .iter()
            .map(|k| k.expr)
            .chain(c.partition.iter().copied())
            .chain(c.matchby.iter().copied())
            .collect();
        let mut all = clauses.clone();
        all.extend(c.relation);
        let mut tables = Vec::new();
        let Some(names) = self.names_in(&all, s, &mut tables) else {
            return Ok(None);
        };
        let src = match c.relation {
            Some(e) => self.free_source(e, s, 0),
            None => {
                let cols = clauses.iter().map(|e| self.model_col(e));
                let src = cols.collect::<Option<Vec<_>>>().map(|c| self.source_of_cols(c));
                src.map(|src| Source { outer: true, ..src })
            }
        };
        let src = src.and_then(|mut src| {
            let known = clauses.iter().all(|e| self.read_in_rows(e, &mut src, s, 0));
            known.then_some(src)
        });
        let around = match &src {
            Some(src) if !src.measure && !src.outer => None,
            src => {
                let mut rows = Vec::new();
                // (what a relation known here reads of `ALLSELECTED` is told below)
                if src.is_none() && (!s.rc.is_empty() || !self.pure_exprs(&all)) {
                    return Ok(None);
                }
                let free = |c: &ColId| src.as_ref().is_some_and(|x| x.cols.contains(c));
                let read = src.as_ref().is_none_or(|x| x.measure);
                for b in s.rc.iter().filter(|_| read) {
                    match b {
                        RowB::Tuple { cols, vals } => {
                            for (c, v) in cols.iter().zip(vals) {
                                if let Some(c) = c.lin.filter(|c| !free(c)) {
                                    rows.push((c, v.clone()));
                                }
                            }
                        }
                        RowB::Row { table, .. } => {
                            let own = self.tabs.get(*table).map(|t| t.cols.clone()).unwrap_or_default();
                            if !own.iter().all(free) {
                                return Ok(None);
                            }
                        }
                    }
                }
                let mut tag = self.cache_tag(&all, s.fc)?;
                if src.as_ref().is_none_or(|x| x.outer) {
                    let outer = self.outer.child();
                    let of = self.context_fps(&outer)?;
                    tag.push_str(&format!("\u{0}{of:?} {:?}", outer.untold));
                }
                let mut fps = Vec::new();
                for f in s.fc.filters.iter().filter(|_| read) {
                    if f.cols.is_empty() || !f.cols.iter().all(free) {
                        fps.push(self.filter_fp(f)?);
                    }
                }
                fps.sort_unstable();
                Some((tag, fps, rows))
            }
        };
        let own = |es: &[&Expr]| es.iter().map(|e| (*e).clone()).collect::<Vec<_>>();
        let asked = Asked {
            total,
            dense: c.dense,
            keys_of,
            relation: c.relation.cloned(),
            order: c
                .order
                .iter()
                .map(|k| (k.expr.clone(), k.desc, k.blanks))
                .collect(),
            blanks: c.blanks,
            partition: own(&c.partition),
            matchby: own(&c.matchby),
            names,
            rels: rel_key(s.fc),
            around,
        };
        Ok(Some((asked, tables, src)))
    }

    /// The relation of a window function, sorted; made once for the rows that see the same.
    pub(super) fn arranged(
        &mut self,
        f: &str,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Rc<Arranged>, Fail> {
        let asked = self.asked(c, keys_of, total, s)?;
        self.arranged_as(asked.map(|(a, t, _)| (a, t)), (f, c, keys_of, total), s)
    }

    fn arranged_as(
        &mut self,
        asked: Option<(Asked, Vec<Tab>)>,
        (f, c, keys_of, total): (&str, &Clauses, KeysOf, bool),
        s: &Scope,
    ) -> Result<Rc<Arranged>, Fail> {
        let Some((asked, tables)) = asked else {
            return self.arrange(f, c, keys_of, total, s).map(Rc::new);
        };
        if let Some(i) = self.arranged.iter().position(|k| k.asked == asked) {
            // (the last asked stay longest)
            if let Some(rest) = self.arranged.get_mut(i..) {
                rest.rotate_left(1);
            }
            #[cfg(test)]
            READ.with(|n| n.set(n.get().saturating_add(1)));
            return self
                .arranged
                .last()
                .map_or_else(internal_error, |k| Ok(Rc::clone(&k.arranged)));
        }
        let arranged = Rc::new(self.arrange(f, c, keys_of, total, s)?);
        if self.arranged.len() >= KEPT {
            self.arranged.remove(0);
        }
        self.arranged.push(Kept {
            asked,
            _tables: tables,
            arranged: Rc::clone(&arranged),
        });
        Ok(arranged)
    }

    /// The column at `pos` among [`Engine::tab_cols`] of `tab`.
    pub(super) fn column_held(&mut self, tab: &Tab, pos: usize) -> Result<Column, Fail> {
        let coded: Option<Coded> = match tab {
            Tab::Tuples { cols, rows, .. } => rows.held_codes(pos).map(|(d, codes)| {
                (
                    cols.get(pos).and_then(|c| c.lin),
                    Arc::clone(d),
                    Arc::clone(codes),
                )
            }),
            Tab::Rows { table, rows, .. } => match self.value_cols(*table).get(pos).copied() {
                Some(c) => {
                    let d = self.col(c)?;
                    let codes = rows.iter().map(|r| d.codes.get(*r as usize).unwrap_or(0));
                    let codes = Arc::new(codes.collect());
                    Some((Some(c), d, codes))
                }
                None => None,
            },
        };
        self.tick(tab.len())?;
        let (vals, at, own) = match coded {
            Some((lin, d, codes)) if d.values.len() <= codes.len() => {
                d.values.ready();
                let own = match lin {
                    Some(c) if Arc::ptr_eq(&self.col(c)?, &d) => self.own_keys(c)?,
                    _ => false,
                };
                let blank = (1..d.values.len()).any(|i| d.values.is_blank(i));
                let cards = u32::try_from(d.values.len()).unwrap_or(u32::MAX);
                let vals = (0..cards).map(|i| V::of_code(&d.values, i)).collect();
                (vals, Some(codes), own && !blank)
            }
            // (only those met, of a column that may hold millions)
            Some((_, d, codes)) => {
                d.values.ready();
                let vals = codes.iter().map(|i| V::of_code(&d.values, *i)).collect();
                (vals, None, false)
            }
            None => (self.tab_column(tab, pos)?, None, false),
        };
        Ok(Column {
            vals: Arc::new(vals),
            at,
            own,
        })
    }

    /// The values of the clause expression `e` in the rows of `tab`, and the model column it is
    /// (`clause_col` of the general evaluator).
    fn clause_held(&mut self, e: &Expr, tab: &Tab, cols: &[TCol], s: &Scope) -> Result<Clause, Fail> {
        let plain = |vals: Vec<V>| Column {
            vals: Arc::new(vals),
            at: None,
            own: false,
        };
        if let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        {
            let is = match table {
                None => cols
                    .iter()
                    .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name)),
                Some(t) => self.col_id(t, name).and_then(|c| lineage_at(cols, c)),
            };
            if let Some(pos) = is {
                let lin = cols.get(pos).and_then(|c| c.lin);
                return Ok((self.column_held(tab, pos)?, lin));
            }
            if table.as_ref().is_some_and(|t| self.col_id(t, name).is_some()) {
                let c = self.clause_col(e, tab, cols, s)?;
                return Ok((plain(c.vals), c.lin));
            }
        }
        Ok((plain(self.each(tab, e, s)?), None))
    }

    /// Evaluates the relation and the clauses and sorts the partitions, as [`Engine::sorted`] does.
    fn arrange(
        &mut self,
        f: &str,
        c: &Clauses,
        keys_of: KeysOf,
        total: bool,
        s: &Scope,
    ) -> Result<Arranged, Fail> {
        let tab = self.relation(f, c, s)?;
        let cols = self.tab_cols(&tab);
        if keys_of == KeysOf::Clauses && !cols.iter().any(|c| c.lin.is_some()) {
            return dax_error(no_current_row(f));
        }
        let n = tab.len();
        self.tick(n)?;
        let columns = c
            .partition
            .len()
            .saturating_add(c.order.len())
            .saturating_add(cols.len());
        let bytes = n.saturating_mul(columns.saturating_mul(4).saturating_add(ROW_BYTES));
        let held = self.charge_bytes(
            &move || format!("the {n} rows of a window function in order"),
            bytes,
        )?;
        #[cfg(test)]
        MADE.with(|n| n.set(n.get().saturating_add(1)));
        let texts = self.text_keys();
        let lang = self.lang;
        let mut part = Vec::with_capacity(c.partition.len());
        for e in &c.partition {
            part.push(self.clause_held(e, &tab, &cols, s)?);
        }
        let mut order: Vec<Clause> = Vec::new();
        let mut dirs = Vec::new();
        if c.order.is_empty() {
            for (pos, col) in cols.iter().enumerate() {
                if col.lin.is_some() && part.iter().any(|(_, lin)| *lin == col.lin) {
                    continue;
                }
                order.push((self.column_held(&tab, pos)?, col.lin));
                dirs.push((false, c.blanks));
            }
        } else {
            for k in &c.order {
                order.push(self.clause_held(k.expr, &tab, &cols, s)?);
                dirs.push((k.desc, k.blanks.unwrap_or(c.blanks)));
            }
        }
        let mut matchby = Vec::with_capacity(c.matchby.len());
        for e in &c.matchby {
            let m = self.clause_held(e, &tab, &cols, s)?;
            if m.1.is_none() && !matches!(e, Expr::Column { .. }) {
                return dax_error(format!("{f}() MATCHBY takes columns"));
            }
            matchby.push(m);
        }
        self.tick(n.saturating_mul(dirs.len().max(1)))?;
        let (part_of, count) = match part.as_slice() {
            [] => (Arc::new(vec![0u32; n]), usize::from(n > 0)),
            [(one, _)] => one.numbers(&texts),
            many => {
                let numbers: Vec<_> = many.iter().map(|(p, _)| p.numbers(&texts)).collect();
                together(&numbers, n)
            }
        };
        // (`MATCHBY` and `PARTITIONBY` tell the rows apart, whatever the order does)
        if !matchby.is_empty() {
            let mut own = vec![(Arc::clone(&part_of), count)];
            own.extend(matchby.iter().map(|(m, _)| m.numbers(&texts)));
            if together(&own, n).1 < n {
                return dax_error(format!(
                    "{f}() MATCHBY columns do not identify the rows of the relation"
                ));
            }
        }
        let Some(mut parts) = Lists::new(&part_of, count) else {
            return internal_error();
        };
        let mut keys = Vec::with_capacity(order.len());
        for ((o, _), (desc, blanks)) in order.iter().zip(&dirs) {
            keys.push(o.places(lang, *desc, *blanks)?);
        }
        sort_parts(&mut parts, &keys);
        let mut tie: Vec<Column> = Vec::new();
        if total {
            let of: Vec<Numbered> = order.iter().map(|(o, _)| o.numbers(&texts)).collect();
            let tied = Tied::of(&parts, &keys, of);
            if !matchby.is_empty() {
                if !tied.apart(&[]) {
                    tie = matchby.iter().map(|(m, _)| m.clone()).collect();
                }
            } else if !tied.apart(&[]) {
                let mut own = Vec::with_capacity(cols.len());
                for pos in 0..cols.len() {
                    let column = self.column_held(&tab, pos)?;
                    let numbers = column.numbers(&texts);
                    own.push((column, numbers));
                }
                let Some(found) = self.tie_breakers(&tied, &own)? else {
                    return dax_error(format!(
                        "{f}() cannot tell the rows of its relation apart: add MATCHBY or ORDERBY columns"
                    ));
                };
                let of = |i: &usize| own.get(*i).map(|(c, _)| c.clone());
                tie = found.iter().filter_map(of).collect();
            }
            if !tie.is_empty() {
                self.tick(n.saturating_mul(tie.len()))?;
                for t in &tie {
                    keys.push(t.places(lang, false, Blanks::Default)?);
                }
                sort_parts(&mut parts, &keys);
            }
        }
        let clausal = Clausal {
            part: &part,
            order: &order,
            matchby: &matchby,
            tie: &tie,
        };
        let key_cols = self.telling(f, (&tab, &cols, n), clausal, keys_of)?;
        let (place, ranks) = ranked(&parts, &keys, (total, c.dense));
        Ok(Arranged {
            tab,
            parts,
            part_of,
            place,
            ranks,
            keys: key_cols,
            texts,
            indexes: RefCell::default(),
            told: RefCell::default(),
            _held: held,
        })
    }

    /// The fewest columns of `own` that tell apart the rows `tied` holds.
    fn tie_breakers(&mut self, tied: &Tied, own: &[(Column, Numbered)]) -> Result<Option<Vec<usize>>, Fail> {
        let of = |i: usize| own.get(i).map(|(_, n)| n.clone());
        for i in 0..own.len() {
            self.tick(tied.rows.len())?;
            if tied.apart(&of(i).into_iter().collect::<Vec<_>>()) {
                return Ok(Some(vec![i]));
            }
        }
        if own.len() <= MAX_PAIR_SEARCH {
            for i in 0..own.len() {
                for j in i.saturating_add(1)..own.len() {
                    self.tick(tied.rows.len())?;
                    if tied.apart(&of(i).into_iter().chain(of(j)).collect::<Vec<_>>()) {
                        return Ok(Some(vec![i, j]));
                    }
                }
            }
        }
        let all: Vec<Numbered> = own.iter().map(|(_, n)| n.clone()).collect();
        Ok(tied.apart(&all).then(|| (0..own.len()).collect()))
    }

    /// The columns that tell the current row (the notes of `preview_eval_window.rs`).
    fn telling(
        &mut self,
        f: &str,
        (tab, cols, n): (&Tab, &[TCol], usize),
        Clausal {
            part,
            order,
            matchby,
            tie,
        }: Clausal<'_>,
        keys_of: KeysOf,
    ) -> Result<Vec<KeyColumn>, Fail> {
        let mut keys: Vec<KeyColumn> = Vec::new();
        let push = |keys: &mut Vec<KeyColumn>, c: ColId, column: Column| {
            if !keys.iter().any(|k| k.c == c) {
                keys.push(KeyColumn {
                    c,
                    column,
                    numbers: OnceCell::new(),
                    found: OnceCell::new(),
                });
            }
        };
        let mut relation = false;
        if !matchby.is_empty() && keys_of != KeysOf::Partition {
            for (column, lin) in matchby.iter().chain(part) {
                if let Some(c) = lin {
                    push(&mut keys, *c, column.clone());
                }
            }
        } else {
            if keys_of != KeysOf::Relation {
                for (column, lin) in part {
                    if let Some(c) = lin {
                        push(&mut keys, *c, column.clone());
                    }
                }
            }
            relation = keys_of == KeysOf::Relation
                || keys_of == KeysOf::Clauses && order.iter().any(|(_, lin)| lin.is_none());
            if keys_of == KeysOf::Clauses && !relation {
                for (column, lin) in order {
                    if let Some(c) = lin {
                        push(&mut keys, *c, column.clone());
                    }
                }
                // the tie-breakers ROWNUMBER appended identify the row too
                for (pos, col) in cols.iter().enumerate().filter(|_| !tie.is_empty()) {
                    let Some(c) = col.lin else { continue };
                    let column = self.column_held(tab, pos)?;
                    if tie.iter().any(|t| t.same(&column, n)) {
                        push(&mut keys, c, column);
                    }
                }
            }
        }
        if relation {
            for (pos, col) in cols.iter().enumerate() {
                if let Some(c) = col.lin
                    && !keys.iter().any(|k| k.c == c)
                {
                    let column = self.column_held(tab, pos)?;
                    push(&mut keys, c, column);
                }
            }
            if keys.is_empty() && keys_of == KeysOf::Relation {
                return dax_error(no_current_row(f));
            }
        }
        Ok(keys)
    }

    /// The current rows of `w` for the row of `s`, ascending.
    pub(super) fn current_rows(&mut self, w: &Arranged, s: &Scope) -> Result<Vec<usize>, Fail> {
        let mut bound = Vec::with_capacity(w.keys.len());
        // (the columns no row around has: the cell of a visual filters them)
        let mut filtered = Vec::new();
        for (i, k) in w.keys.iter().enumerate() {
            let own = s.rc.iter().rev().find_map(|b| outer_in(self, b, k.c));
            if own.is_none() {
                filtered.push((i, k.c));
            }
            bound.push(own.map(|v| Ok(v.stored_key(&w.texts))));
        }
        while let Some((_, c)) = filtered.first().copied() {
            let t = self.col_table(c)?;
            let mut of_table = Vec::new();
            for (i, c) in std::mem::take(&mut filtered) {
                match self.col_table(c)? == t {
                    true => of_table.push((i, c)),
                    false => filtered.push((i, c)),
                }
            }
            let cols: Vec<ColId> = of_table.iter().map(|(_, c)| *c).collect();
            let cell = self.cell_shown(t, &cols, s.fc)?;
            for (at, (i, c)) in of_table.into_iter().enumerate() {
                let value = match &cell {
                    Some(Some(codes)) => {
                        let v = self.value_of_code(c, codes.get(at).copied().unwrap_or(0))?;
                        Ok(v.stored_key(&w.texts))
                    }
                    Some(None) => Err(HashSet::new()),
                    None => self.outer_value(c, &w.texts, s)?,
                };
                if let Some(slot) = bound.get_mut(i) {
                    *slot = Some(value);
                }
            }
        }
        let bound: Vec<Outer> = bound.into_iter().flatten().collect();
        let current = w.current(&bound);
        self.tick(current.len().saturating_add(1))?;
        Ok(current)
    }

    /// The one code `fc` leaves of each of the columns `cols` of `t`, when it filters each by one, or that
    /// it leaves none; `None`: it is to be looked for. The rows of `t` say whether some has them all, under
    /// the other filters: they are read once for the cells that differ by these codes alone.
    fn cell_shown(&mut self, t: TabId, cols: &[ColId], fc: &FCtx) -> Result<Option<Option<Vec<u32>>>, Fail> {
        let mut base = fc.child();
        let mut codes = Vec::with_capacity(cols.len());
        for c in cols {
            let one = |f: &Filter| match f.kind {
                FKind::Code(x) if f.cols.as_slice() == [*c] => Some(x),
                _ => None,
            };
            match base.filters.iter().position(|f| one(f).is_some()) {
                Some(i) => codes.extend(one(&base.filters.remove(i))),
                None => return Ok(None),
            }
        }
        let reach = self.reach(fc, t)?;
        base.filters
            .retain(|f| reach.get(f.table).copied().unwrap_or(true));
        let (fps, rels) = self.context_fps(&base)?;
        let asked = (cols.to_vec(), fps, rels);
        let shown = match self.shown.iter_mut().position(|(a, _)| *a == asked) {
            Some(i) => i,
            None => {
                if self.shown.len() >= KEPT {
                    self.shown.remove(0);
                }
                self.shown.push((asked, Shown::Asked(0)));
                self.shown.len().saturating_sub(1)
            }
        };
        let made = match self.shown.get_mut(shown).map(|(_, x)| x) {
            Some(Shown::Rows(rows)) => Rc::clone(rows),
            Some(Shown::Asked(times)) if *times < FEW_CELLS => {
                *times = times.saturating_add(1);
                return Ok(None);
            }
            _ => {
                let combos = self.combos(&base, cols, Narrowed::All, None)?;
                let n = combos.len();
                let bytes = n.saturating_mul(cols.len().saturating_mul(4).saturating_add(40));
                self.keep_charge(
                    &move || format!("the {n} cells a window function may be in"),
                    bytes,
                )?;
                let rows: HashSet<Vec<u32>> = combos.iter().map(<[u32]>::to_vec).collect();
                let rows = Rc::new(rows);
                if let Some((_, x)) = self.shown.get_mut(shown) {
                    *x = Shown::Rows(Rc::clone(&rows));
                }
                rows
            }
        };
        Ok(Some(made.contains(&codes).then_some(codes)))
    }

    /// `RANK` or `ROWNUMBER` in every row of `t`, when one arrangement serves them all; `None`: each row
    /// asks for itself (it fails there too, and says it as it would).
    pub(super) fn each_ranked(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Option<Vec<V>>, Fail> {
        let Expr::Call { name, args, .. } = body else {
            return Ok(None);
        };
        let up = name.to_ascii_uppercase();
        if !matches!(up.as_str(), "RANK" | "ROWNUMBER") || t.len() == 0 || self.store.is_none() {
            return Ok(None);
        }
        let mut rc = s.rc.to_vec();
        push_row(t, 0, &mut rc);
        let first = Scope { rc: &rc, ..*s };
        let rank = up == "RANK";
        let Ok(c) = self.clauses(args, 0, &up, &first, rank) else {
            return Ok(None);
        };
        // `ALLSELECTED` restores what it does in the rows ([`Engine::each_with`])
        let saved = match self.shadow {
            true => {
                let shown = self.shadow_of(s.fc, t)?;
                Some(std::mem::replace(&mut self.outer, shown))
            }
            false => None,
        };
        let r = self.ranks_of_rows(t, (&up, &c, KeysOf::Clauses, !rank), s, &first);
        if let Some(outer) = saved {
            self.outer = outer;
        }
        r.or_else(|e| match e {
            Fail::Dax { .. } => Ok(None),
            e => Err(e),
        })
    }

    fn ranks_of_rows(
        &mut self,
        t: &Tab,
        call: (&str, &Clauses, KeysOf, bool),
        s: &Scope,
        first: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some((asked, tables, Some(src))) = self.asked(call.1, call.2, call.3, first)? else {
            return Ok(None);
        };
        let cols = self.tab_cols(t);
        // (a measure reads the row's own values, but for those the relation's replace)
        if src.measure && !cols.iter().filter_map(|c| c.lin).all(|c| src.cols.contains(&c)) {
            return Ok(None);
        }
        let w = self.arranged_as(Some((asked, tables)), call, first)?;
        let n = t.len();
        self.tick(n)?;
        let own = |k: &KeyColumn| cols.iter().position(|c| c.lin == Some(k.c));
        let places: Vec<Option<usize>> = w.keys.iter().map(own).collect();
        let same = address(t) == address(&w.tab) && n == w.tab.len();
        if same && places.iter().all(Option::is_some) && w.told_apart() {
            #[cfg(test)]
            AT_ONCE.with(|n| n.set(n.get().saturating_add(1)));
            return Ok(Some(w.ranks.iter().map(|r| V::Num(f64::from(*r))).collect()));
        }
        // the key of each row, column by column
        let mut bound: Vec<Result<(Column, Keys), Outer>> = Vec::new();
        for (k, place) in w.keys.iter().zip(&places) {
            bound.push(match place {
                Some(pos) => {
                    let column = self.column_held(t, *pos)?;
                    let keys = keys_of(&column.vals, &w.texts);
                    Ok((column, keys))
                }
                None => Err(self.outer_value(k.c, &w.texts, s)?),
            });
        }
        let _ranks = self.charge_bytes(
            &move || format!("the ranks of {n} rows"),
            n.saturating_mul(std::mem::size_of::<V>()),
        )?;
        let mut out = Vec::with_capacity(n);
        let mut read = 0usize;
        for r in 0..n {
            let row: Vec<Outer> = bound
                .iter()
                .map(|b| match b {
                    Ok((column, keys)) => {
                        let at = column
                            .at
                            .as_ref()
                            .map_or(Some(r), |at| Some(*at.get(r)? as usize));
                        Ok(at.and_then(|i| keys.get(i).cloned()).flatten())
                    }
                    Err(o) => o.clone(),
                })
                .collect();
            // (the rows equal to one may be most of them, and as many ask)
            let (rank, some) = w.rank_told(&row);
            out.push(rank);
            read = read.saturating_add(some);
            if read >= CHUNK {
                self.tick(std::mem::take(&mut read))?;
            }
        }
        #[cfg(test)]
        AT_ONCE.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some(out))
    }
}

/// One number for each different combination of `numbers`.
fn together(numbers: &[Numbered], rows: usize) -> Numbered {
    let mut group = vec![0u32; rows];
    let mut count = 1usize;
    for (of, _) in numbers {
        let mut level: Quick<u64, u32> = Quick::default();
        for (g, n) in group.iter_mut().zip(of.iter()) {
            let next = u32::try_from(level.len()).unwrap_or(u32::MAX);
            *g = *level.entry(pair(*g, *n)).or_insert(next);
        }
        count = level.len();
    }
    (Arc::new(group), count)
}

/// Sorts the rows of each part by `keys`, ties by row.
fn sort_parts(parts: &mut Lists, keys: &[Vec<u64>]) {
    let Some((first, rest)) = keys.split_first() else {
        return;
    };
    let key = |of: &[u64], r: u32| of.get(r as usize).copied().unwrap_or(0);
    let order = |a: &(u64, u32), b: &(u64, u32)| -> Ordering {
        let next = || {
            let by = rest.iter().map(|k| key(k, a.1).cmp(&key(k, b.1)));
            by.fold(Ordering::Equal, Ordering::then)
        };
        a.0.cmp(&b.0).then_with(next).then(a.1.cmp(&b.1))
    };
    // the parts shared out by their rows, a large one alone on every thread
    let mut shares: Vec<std::ops::Range<usize>> = Vec::new();
    let (mut from, mut rows) = (0usize, 0usize);
    for p in 0..parts.len() {
        let len = parts.range(p).len();
        if rows > 0 && (len >= LARGE || rows >= CHUNK) {
            shares.push(from..p);
            (from, rows) = (p, 0);
        }
        rows = rows.saturating_add(len);
        if len >= LARGE {
            shares.push(from..p.saturating_add(1));
            (from, rows) = (p.saturating_add(1), 0);
        }
    }
    shares.push(from..parts.len());
    let part = |p: usize| -> Vec<u32> {
        let mut held: Vec<(u64, u32)> = parts.get(p).iter().map(|r| (key(first, *r), *r)).collect();
        held.sort_unstable_by(order);
        held.into_iter().map(|(_, r)| r).collect()
    };
    let one = |share: &std::ops::Range<usize>| -> Vec<u32> {
        match share.len() {
            1 if parts.range(share.start).len() >= LARGE => {
                let rows = parts.get(share.start);
                let of = |i: usize| rows.get(i).map_or((0, 0), |r| (key(first, *r), *r));
                let sorted = sort::ordered(rows.len(), of, order);
                sorted.iter().map(|i| of(*i as usize).1).collect()
            }
            _ => share.clone().flat_map(part).collect(),
        }
    };
    let large = |s: &std::ops::Range<usize>| s.len() == 1 && parts.range(s.start).len() >= LARGE;
    let small = pool::map(shares.len(), |i| shares.get(i).filter(|s| !large(s)).map(one));
    let mut small = small.unwrap_or_default().into_iter();
    let mut sorted = Vec::with_capacity(parts.rows.len());
    for s in &shares {
        match small.next().flatten() {
            Some(rows) => sorted.extend(rows),
            None => sorted.extend(one(s)),
        }
    }
    parts.rows = sorted;
}

/// Each row's place in `parts.rows`, and its rank: one more than the rows (or, `dense`, than the different
/// keys) before those it is tied with, or its place (`total`: no two rows are tied).
fn ranked(parts: &Lists, keys: &[Vec<u64>], (total, dense): (bool, bool)) -> (Vec<u32>, Vec<u32>) {
    let n = parts.rows.len();
    let (mut place, mut ranks) = (vec![0u32; n], vec![0u32; n]);
    let mut at = 0u32;
    for p in 0..parts.len() {
        let (mut rank, mut count) = (0u32, 0u32);
        let mut before = None;
        for r in parts.get(p) {
            count = count.saturating_add(1);
            if total || before.is_none_or(|b| !tied(keys, b, *r)) {
                rank = if dense && !total {
                    rank.saturating_add(1)
                } else {
                    count
                };
            }
            before = Some(*r);
            if let (Some(a), Some(b)) = (place.get_mut(*r as usize), ranks.get_mut(*r as usize)) {
                (*a, *b) = (at, rank);
            }
            at = at.saturating_add(1);
        }
    }
    (place, ranks)
}

/// Whether the order leaves the rows `a` and `b` of a partition together.
fn tied(keys: &[Vec<u64>], a: u32, b: u32) -> bool {
    keys.iter().all(|k| k.get(a as usize) == k.get(b as usize))
}

/// The rows an order leaves tied: only they can be the same row.
struct Tied {
    /// Each with the number of its run.
    rows: Vec<(u32, u32)>,
    /// The numbers of their order keys: values the order holds for equal may be different ones.
    order: Vec<Numbered>,
}

impl Tied {
    fn of(parts: &Lists, keys: &[Vec<u64>], order: Vec<Numbered>) -> Tied {
        let mut rows: Vec<(u32, u32)> = Vec::new();
        let mut run = 0u32;
        for p in 0..parts.len() {
            for run_rows in parts.get(p).chunk_by(|a, b| tied(keys, *a, *b)) {
                if run_rows.len() > 1 {
                    rows.extend(run_rows.iter().map(|r| (run, *r)));
                    run = run.saturating_add(1);
                }
            }
        }
        Tied { rows, order }
    }

    /// Whether the numbers `extra`, beside those of the order keys, tell these rows apart.
    fn apart(&self, extra: &[Numbered]) -> bool {
        let mut group: Vec<u32> = self.rows.iter().map(|(run, _)| *run).collect();
        for (of, _) in self.order.iter().chain(extra) {
            let mut level: Quick<u64, u32> = Quick::default();
            for (g, (_, r)) in group.iter_mut().zip(&self.rows) {
                let next = u32::try_from(level.len()).unwrap_or(u32::MAX);
                let n = of.get(*r as usize).copied().unwrap_or(0);
                *g = *level.entry(pair(*g, n)).or_insert(next);
            }
            if level.len() == self.rows.len() {
                return true;
            }
        }
        self.rows.is_empty()
    }
}

#[cfg(test)]
thread_local! {
    /// Arrangements made, read again, and read for every row of a table at once, on this thread.
    static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static AT_ONCE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Rows read to tell the ranks of others.
    static RANKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Rows read to tell the ranks of the rows of tables, since it was last asked on this thread.
#[cfg(test)]
pub(in super::super) fn rows_ranked() -> usize {
    RANKED.with(|n| n.replace(0))
}

/// Arrangements made, read again, and read for all the rows of a table so far on this thread.
#[cfg(test)]
pub(in super::super) fn arranged_so_far() -> (usize, usize, usize) {
    (
        MADE.with(std::cell::Cell::get),
        READ.with(std::cell::Cell::get),
        AT_ONCE.with(std::cell::Cell::get),
    )
}
