//! The storage engine side of the evaluator (`docs/storage-engine.md`): what the formula engine
//! ([`super`]) asks of the decoded columns, answered by the kernels of `bicraft-scan` over
//! dictionary codes, in parallel, and kept in a data cache.
//!
//! - **Predicates** ([`Engine::pred`]): the rows of a table visible in a filter context, as a
//!   conjunction of allowed-code bitmaps over its own columns (its filters, and the filters of
//!   the tables that reach it through relationships, propagated over codes) plus row masks,
//!   instead of a materialized mask per filter. The other tables' masks are the evaluator's own.
//! - **Aggregations** ([`Engine::aggregate_storage`]): a filter context splits into a base (most
//!   filters) and single-code filters on columns that map to the aggregated table's rows (its own
//!   columns, or a dimension column reached by one path of many-to-one relationships, through a
//!   code lookup table). One grouped scan under the base computes the aggregation for every
//!   combination of those codes; it is cached (key: aggregation, column, base filters by content,
//!   relationship overrides, grouping columns), so the cells of a `SUMMARIZECOLUMNS`, the rows of
//!   an iterator with context transition or of `RANKX` read one value each from one scan.
//!   The split is exact: the filters are a conjunction, and through a many-to-one path a fact
//!   row is visible under `code = x` exactly when its related row's code is `x` (unmatched rows:
//!   the blank row, code 0).
//! - **Groupings** ([`Engine::combos_storage`]), **visible rows** and **distinct values**: the
//!   same predicates, one parallel scan each.
//!
//! Every result is the one the reference path (each filter context scanned on its own) gives;
//! where an aggregation cannot be split exactly (real-number sums over large groupings use
//! compensated sums, see `docs/storage-engine.md`) or a cache would not fit, the reference path
//! runs.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_scan as scan;
use bicraft_vertipaq::CellValue;

use super::super::store::ColData;
use bicraft_dax::ast::Expr;

#[path = "preview_eval_aggs.rs"]
pub(in crate::preview) mod aggs;

#[path = "preview_eval_blocks.rs"]
pub(super) mod blocks;
#[path = "preview_eval_cells.rs"]
pub(in crate::preview) mod cells;
#[path = "preview_eval_iterx.rs"]
pub(super) mod iterx;
#[path = "preview_eval_linear.rs"]
pub(super) mod linear;
#[path = "preview_eval_refold.rs"]
pub(in crate::preview) mod refold;

use super::factrows::CondRows;
use super::trace;
use super::tuples::{Held, Tuples};
use super::{
    Agg, ColId, Combos, Dir, Engine, Env, FCtx, FKind, Fail, Filter, MAX_FILTER_HOPS, MeasureDef, NONE,
    RelOverride, Scope, Tab, TabId, V, agg_function, as_num, currency, internal, overflow, whole,
};

/// Values of a column per row that make ranking only the values the rows hold worth it
/// ([`Engine::few_ranks`]).
const FEW_ROWS: u64 = 4;

/// The rank of each code of a column that some rows hold, and those codes by rank.
type FewRanks = (Arc<Vec<u32>>, Arc<Vec<u32>>);

/// Cells of the `SUMMARIZECOLUMNS` tables kept between queries.
const MAX_TABLE_CELLS: usize = 40_000_000;
/// Slots of a (group × code) histogram.
const MAX_HISTOGRAM: usize = 1 << 22;
/// Bytes of one cached aggregation.
const MAX_ENTRY_BYTES: usize = 512 << 20;
/// Largest state of a distinct count kept as one bitmap per group; beyond, sorted lists
/// ([`scan::SparseDistinct`]).
const MAX_DENSE_DISTINCT_BYTES: usize = 64 << 20;

#[cfg(test)]
thread_local! {
    /// Tests force the sorted lists (`set_dense_distinct_limit(0)`).
    static DENSE_DISTINCT_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_DENSE_DISTINCT_BYTES) };
}

#[cfg(test)]
pub(super) fn set_dense_distinct_limit(bytes: usize) {
    DENSE_DISTINCT_LIMIT.with(|c| c.set(bytes));
}

fn dense_distinct_limit() -> usize {
    #[cfg(test)]
    {
        DENSE_DISTINCT_LIMIT.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_DENSE_DISTINCT_BYTES
    }
}
/// Bytes of all cached aggregations of one evaluation before the cache is emptied.
const MAX_CACHE_BYTES: usize = 2 << 30;
/// Most codes of a column whose filters (sets of codes) become grouping columns.
pub(super) const MAX_SET_CARD: usize = 1 << 13;
/// Different row filters on one small table whose aggregations are scanned one by one: with more,
/// they share a scan grouped by the table's key ([`Engine::row_codes`]).
pub(super) const ROW_FILTERS: usize = 16;
/// Most groups one aggregation folds together.
const MAX_FOLD: usize = 1 << 14;

/// A distinct-values key: (column, filters by content, overrides, with the blank row).
type ValuesKey = (ColId, Vec<u64>, RelKey, bool);

/// A grouped distinct-values key: (column, grouping column, filters by content, overrides, the
/// [`Wanted`] grouping's fingerprint or 0).
type ByGroupKey = (ColId, ColId, Vec<u64>, RelKey, u64);

/// A grouping key of an aggregation ([`Engine::aggregate_storage`]): the column, the codes its
/// filters allow, its grouping, and those filters.
type AggKey = (ColId, Vec<u32>, Arc<Lut>, Vec<Filter>);

/// Most bytes of one grouped distinct-values bitmap ([`Engine::values_by_group`]).
const MAX_BY_GROUP_ENTRY: usize = 64 << 20;
/// Most bytes of the grouped distinct-values bitmaps kept before they are emptied.
const MAX_BY_GROUP_BYTES: usize = 256 << 20;

/// An iteration's results key: (rows address, the model columns their values are read as,
/// aggregation and column, base filters, overrides).
type EachKey = (usize, Vec<ColId>, usize, Vec<u64>, RelKey);

/// The values `RANKX` ranks among, sorted, and the same without repeats (`DENSE`).
pub(super) struct Ranked {
    all: Among,
    dense: Among,
}

/// Sorted numbers: doubles, or their places when a double does not tell some apart.
enum Among {
    Numbers(Vec<f64>),
    Places(Vec<whole::Place>),
}

impl Ranked {
    /// The places `ys` (no NaN), in any order.
    pub(super) fn new(mut ys: Vec<whole::Place>) -> Ranked {
        if ys.iter().all(|y| y.1 == 0) {
            let mut ys: Vec<f64> = ys.into_iter().map(|y| y.0).collect();
            ys.sort_by(f64::total_cmp);
            let mut dense = ys.clone();
            dense.dedup();
            return Ranked {
                all: Among::Numbers(ys),
                dense: Among::Numbers(dense),
            };
        }
        ys.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        let mut dense = ys.clone();
        dense.dedup();
        Ranked {
            all: Among::Places(ys),
            dense: Among::Places(dense),
        }
    }

    /// How many values come before `x`.
    pub(super) fn better(&self, x: whole::Place, asc: bool, dense: bool) -> usize {
        fn before<T: PartialOrd>(among: &[T], x: &T, asc: bool) -> usize {
            if asc {
                among.partition_point(|y| y < x)
            } else {
                among.len().saturating_sub(among.partition_point(|y| y <= x))
            }
        }
        match if dense { &self.dense } else { &self.all } {
            Among::Numbers(v) => before(v, &x.0, asc),
            Among::Places(v) => before(v, &x, asc),
        }
    }
}

/// A relationship override as a cache key: (relationship, active, direction).
pub(super) type RelKey = Vec<(usize, Option<bool>, Option<u8>)>;

pub(super) fn rel_key(fc: &FCtx) -> RelKey {
    rel_key_of(&fc.rels)
}

pub(super) fn rel_key_of(rels: &[RelOverride]) -> RelKey {
    rels.iter()
        .map(|o| {
            let d = o.dir.map(|d| match d {
                Dir::None => 0,
                Dir::Single => 1,
                Dir::Both => 2,
            });
            (o.rel, o.active, d)
        })
        .collect()
}

/// The rows of a table visible in a filter context: every predicate and every row mask.
#[derive(Clone)]
pub(super) struct PredSet {
    rows: usize,
    codes: Vec<(Arc<ColData>, Arc<Vec<bool>>)>,
    masks: Vec<Arc<Vec<bool>>>,
    /// Whether the table's virtual blank row is visible.
    pub blank: bool,
}

impl PredSet {
    fn all(rows: usize) -> PredSet {
        PredSet {
            rows,
            codes: Vec::new(),
            masks: Vec::new(),
            blank: true,
        }
    }

    fn selection(&self) -> scan::Selection<'_> {
        let none = self.codes.iter().any(|(_, a)| !a.iter().any(|x| *x));
        scan::Selection {
            rows: self.rows,
            preds: self
                .codes
                .iter()
                .map(|(d, a)| scan::Pred {
                    codes: d.codes.col(),
                    allowed: a,
                })
                .collect(),
            masks: self
                .masks
                .iter()
                .map(|m| m.get(..self.rows).unwrap_or(m))
                .collect(),
            none,
        }
    }
}

/// The code of each row's value in one column of a table of values.
enum RowCodes {
    /// Held as codes ([`Engine::tuple_codes`]).
    Known(Arc<Vec<u32>>),
    /// Looked up by key; `None`: a value the column does not have.
    Found(Vec<Option<u32>>),
}

impl RowCodes {
    fn of(&self, row: usize) -> Option<u32> {
        match self {
            RowCodes::Known(codes) => codes.get(row).copied(),
            RowCodes::Found(codes) => codes.get(row).copied().flatten(),
        }
    }
}

/// A column an iterator's body reads, its data, and the lookup table its codes are grouped by
/// (`None`: its own codes).
type BodyPart = (ColId, Arc<ColData>, Option<Arc<Lut>>);

/// The states `acc` of finer groups added into `coarse_n` groups, `map` the group of each; `None`:
/// states whose sum depends on the order (doubles). A state without a group (`usize::MAX`) is
/// dropped, from counts, exact sums and ranks only.
fn coarsen(acc: &Acc, map: &[usize], coarse_n: usize) -> Option<Acc> {
    let sum_u = |v: &[u64]| {
        let mut out = vec![0u64; coarse_n];
        for (f, x) in v.iter().enumerate() {
            if let Some(o) = map.get(f).and_then(|g| out.get_mut(*g)) {
                *o = o.wrapping_add(*x);
            }
        }
        out
    };
    let sum_i = |v: &[i128]| {
        let mut out = vec![0i128; coarse_n];
        for (f, x) in v.iter().enumerate() {
            if let Some(o) = map.get(f).and_then(|g| out.get_mut(*g)) {
                *o = o.saturating_add(*x);
            }
        }
        out
    };
    Some(match acc {
        Acc::Rows(v) => Acc::Rows(sum_u(v)),
        Acc::Blanks(b) => Acc::Blanks(scan::BlankCounts {
            nonblank: sum_u(&b.nonblank),
            blank: sum_u(&b.blank),
        }),
        Acc::Cur { sums, counts } => Acc::Cur {
            sums: sum_i(sums),
            counts: sum_u(counts),
        },
        Acc::Int { sums, counts } => Acc::Int {
            sums: sum_i(sums),
            counts: sum_u(counts),
        },
        Acc::Ranks {
            min,
            max,
            seen,
            order,
        } => {
            let mut lo = vec![u32::MAX; coarse_n];
            let mut hi = vec![0u32; coarse_n];
            let mut sn = vec![false; coarse_n];
            for f in 0..map.len() {
                let (Some(g), Some(true)) = (map.get(f).copied(), seen.get(f).copied()) else {
                    continue;
                };
                if let (Some(a), Some(b), Some(c), Some(x), Some(y)) = (
                    lo.get_mut(g),
                    hi.get_mut(g),
                    sn.get_mut(g),
                    min.get(f),
                    max.get(f),
                ) {
                    *a = (*a).min(*x);
                    *b = (*b).max(*y);
                    *c = true;
                }
            }
            Acc::Ranks {
                min: lo,
                max: hi,
                seen: sn,
                order: order.clone(),
            }
        }
        Acc::Distinct(d) => {
            let mut out = scan::Distinct::new(coarse_n, d.card, MAX_ENTRY_BYTES)?;
            let w = d.words();
            for f in 0..map.len() {
                let Some(g) = map.get(f).copied() else { continue };
                let src = d.bits.get(f * w..f * w + w)?;
                let dst = out.bits.get_mut(g * w..g * w + w)?;
                for (a, b) in dst.iter_mut().zip(src) {
                    *a |= *b;
                }
            }
            Acc::Distinct(out)
        }
        Acc::Sparse(s) => Acc::Sparse(s.coarsen(map, coarse_n)?),
        Acc::Hist(h) => {
            let mut out = scan::Histogram::new(coarse_n, h.card, MAX_HISTOGRAM.max(h.counts.len()))?;
            for f in 0..map.len() {
                let Some(g) = map.get(f).copied() else { continue };
                let src = h.group(f).to_vec();
                let start = g * h.card;
                let dst = out.counts.get_mut(start..start + h.card)?;
                for (a, b) in dst.iter_mut().zip(src) {
                    *a = a.wrapping_add(b);
                }
            }
            Acc::Hist(out)
        }
        // (counted again: one scan costs less than sorting the groups' codes together)
        Acc::Counts(..) | Acc::Float { .. } | Acc::Value(_) | Acc::Values(_) => return None,
    })
}

/// How the rows of a scanned table map to the codes of a grouping column.
pub(super) struct Lut {
    /// The scanned table's column whose codes are mapped (the column itself when it is the
    /// table's own).
    col: ColId,
    /// Its code → the grouping column's code; `None`: the same codes.
    map: Option<Vec<u32>>,
    /// Codes of the grouping column.
    card: usize,
}

/// The codes of a grouping column an export asks for ([`Engine::wanted`]): a grouped scan by that
/// column numbers their groups `1..card` and puts the rows of every other code in group 0, so
/// its states and its cached result hold a group per code asked for instead of one per code of
/// the column (30,000 customers of 1,000,000 at 10 M rows). The groups asked for hold the same
/// rows, so their values are the same, whatever the aggregation; a code that is not asked for
/// (a measure's filter on another customer) is read from the scan by every code.
pub(super) struct Wanted {
    col: ColId,
    /// Each code of the column → its group (`1..card`), 0 when not asked for.
    index: Arc<Vec<u32>>,
    card: usize,
    /// Fingerprint of `col` and `index`, in the cache keys of the scans it groups.
    fp: u64,
    /// The lookup tables made from the grouping's by it: (grouping's, its own), by the
    /// grouping's address (kept alive here).
    luts: HashMap<usize, (Arc<Lut>, Arc<Lut>)>,
}

impl Wanted {
    /// The codes `codes` of column `col` (of `card` codes) asked for; `None` when none is.
    pub(super) fn new(col: ColId, card: usize, codes: impl IntoIterator<Item = u32>) -> Option<Wanted> {
        let mut index = vec![0u32; card];
        for c in codes {
            if let Some(slot) = index.get_mut(c as usize) {
                *slot = 1;
            }
        }
        let mut next = 0u32;
        for slot in &mut index {
            if *slot != 0 {
                next = next.checked_add(1)?;
                *slot = next;
            }
        }
        if next == 0 {
            return None;
        }
        let mut h = std::collections::hash_map::DefaultHasher::new();
        col.hash(&mut h);
        index.hash(&mut h);
        Some(Wanted {
            col,
            index: Arc::new(index),
            card: (next as usize).saturating_add(1),
            fp: h.finish(),
            luts: HashMap::new(),
        })
    }

    /// The group of code `c`, when asked for.
    fn group(&self, c: u32) -> Option<u32> {
        self.index.get(c as usize).copied().filter(|g| *g != 0)
    }

    /// `l` (rows of a table → this column's codes) to this grouping's groups.
    fn lut(&mut self, l: &Arc<Lut>) -> Arc<Lut> {
        let at = Arc::as_ptr(l) as usize;
        if let Some((_, own)) = self.luts.get(&at) {
            return Arc::clone(own);
        }
        let map = match &l.map {
            None => self.index.to_vec(),
            Some(m) => m
                .iter()
                .map(|c| self.index.get(*c as usize).copied().unwrap_or(0))
                .collect(),
        };
        let own = Arc::new(Lut {
            col: l.col,
            map: Some(map),
            card: self.card,
        });
        self.luts.insert(at, (Arc::clone(l), Arc::clone(&own)));
        own
    }
}

/// The state of a cached aggregation, per group.
enum Acc {
    Rows(Vec<u64>),
    Blanks(scan::BlankCounts),
    Distinct(scan::Distinct),
    /// Distinct codes per group as sorted lists, when a bitmap per group would be too large.
    Sparse(scan::SparseDistinct),
    Ranks {
        min: Vec<u32>,
        max: Vec<u32>,
        seen: Vec<bool>,
        /// The codes by rank, when only those the rows hold are ranked ([`Engine::few_ranks`]).
        order: Option<Arc<Vec<u32>>>,
    },
    /// Exact sums of Currency values (1/10 000 units) and their counts.
    Cur {
        sums: Vec<i128>,
        counts: Vec<u64>,
    },
    /// Exact sums of whole numbers and their counts.
    Int {
        sums: Vec<i128>,
        counts: Vec<u64>,
    },
    /// Compensated sums of real numbers and their counts.
    Float {
        sums: Vec<f64>,
        counts: Vec<u64>,
    },
    Hist(scan::Histogram),
    /// The same for groups and codes too many for a histogram: the codes met and their rows, and
    /// each group's result (`None`: an error, reported by the cell that reads it).
    Counts(scan::ValueCounts, Vec<Option<V>>),
    /// The aggregation over the whole column (one group), from its rows per code.
    Value(V),
    /// Each group's result, whose rows cannot be added to another's (`preview_eval_blocks.rs`).
    Values(Vec<V>),
}

struct Entry {
    /// Codes of each grouping column, in key order.
    cards: Vec<usize>,
    acc: Acc,
}

impl Entry {
    fn group(&self, codes: &[u32]) -> Option<usize> {
        let mut g = 0usize;
        for (card, c) in self.cards.iter().zip(codes) {
            let c = *c as usize;
            if c >= (*card).max(1) {
                return None;
            }
            g = g.checked_mul((*card).max(1))?.checked_add(c)?;
        }
        Some(g)
    }

    /// The groups of every combination of the codes `sets` allows of the first grouping columns
    /// with each of `combos`, codes of the last ones.
    fn groups_with(&self, sets: &[Vec<u32>], combos: &[Vec<u32>]) -> Vec<usize> {
        let mut sets = sets.to_vec();
        let first = sets.len();
        let mut groups = Vec::new();
        for combo in combos {
            sets.truncate(first);
            sets.extend(combo.iter().map(|c| vec![*c]));
            groups.extend(self.groups_of(&sets));
        }
        groups
    }

    /// The groups of every combination of the codes `sets` allows of each grouping column.
    fn groups_of(&self, sets: &[Vec<u32>]) -> Vec<usize> {
        let mut groups: Vec<usize> = Vec::new();
        let mut combo = vec![0u32; sets.len()];
        let mut at = vec![0usize; sets.len()];
        if sets.iter().any(Vec::is_empty) {
            return groups;
        }
        loop {
            for (i, s) in sets.iter().enumerate() {
                if let (Some(slot), Some(code)) = (combo.get_mut(i), at.get(i).and_then(|k| s.get(*k))) {
                    *slot = *code;
                }
            }
            if let Some(g) = self.group(&combo) {
                groups.push(g);
            }
            // next combination (the last key varies fastest)
            let mut i = sets.len();
            loop {
                if i == 0 {
                    return groups;
                }
                i -= 1;
                let (Some(k), Some(len)) = (at.get_mut(i), sets.get(i).map(Vec::len)) else {
                    return groups;
                };
                *k += 1;
                if *k < len {
                    break;
                }
                *k = 0;
            }
        }
    }
}

/// Most keys of [`Store::refused`].
const MAX_REFUSED: usize = 4096;

/// Whether the groups `keys` select are few enough to fold.
fn folds(keys: &[AggKey]) -> bool {
    keys.iter()
        .try_fold(1usize, |a, (_, set, _, _)| a.checked_mul(set.len().max(1)))
        .is_some_and(|f| f <= MAX_FOLD)
}

/// Most bytes `sum_by_id` holds over `groups` groups on `threads` workers: per worker and group a
/// sum (up to 16 bytes), its direct and blank counts and its rows (8 each), then the result (24).
fn sum_states(threads: usize, groups: usize) -> usize {
    groups
        .saturating_add(64)
        .saturating_mul(40)
        .saturating_mul(threads.max(1))
        .saturating_add(groups.saturating_mul(24))
}

/// The codes per group of a histogram of `groups` groups over a column of `card` codes, `None`
/// when they would be over [`histogram_limit`] slots (`scan::Histogram::new`'s rule, without
/// allocating it).
fn hist_card(groups: usize, card: usize) -> Option<usize> {
    groups
        .checked_mul(card.max(1))
        .filter(|s| *s <= histogram_limit())
        .map(|_| card.max(1))
}

/// What the grouped scan of [`Engine::vector_plan`] needs to be computed a range of groups at a
/// time ([`Engine::range_entry`]; `docs/beyond-ram.md`, "Groupings by ranges"), when its states
/// for every group do not fit in what the query may use.
pub(super) struct RangePlan {
    agg: Agg,
    c: ColId,
    d: Arc<ColData>,
    n: usize,
    p: PredSet,
    keys: Vec<(ColId, Arc<Lut>)>,
    /// Positions of the grouping columns the scan is keyed by.
    pub(super) pos: Vec<usize>,
    /// Codes of each of them.
    pub(super) cards: Vec<usize>,
    /// Bytes of one group's state.
    pub(super) group_bytes: usize,
}

impl RangePlan {
    /// Its groups.
    pub(super) fn groups(&self) -> usize {
        self.cards
            .iter()
            .fold(1usize, |a, c| a.saturating_mul((*c).max(1)))
    }

    /// The group of a combination of the grouping's codes (by position), as the whole scan's
    /// entry numbers it; `None`: a code the columns do not hold (no row, every value blank).
    pub(super) fn group(&self, combo: &[u32]) -> Option<usize> {
        let mut g = 0usize;
        for (card, p) in self.cards.iter().zip(&self.pos) {
            let c = *combo.get(*p)? as usize;
            if c >= (*card).max(1) {
                return None;
            }
            g = g.checked_mul((*card).max(1))?.checked_add(c)?;
        }
        Some(g)
    }
}

/// The states of the groups `lo..lo + len` of a [`RangePlan`], with their reservation.
pub(super) struct RangeEntry {
    entry: Entry,
    lo: usize,
    len: usize,
    _charge: super::mem::Charge,
}

/// A grouped scan held to read values from ([`Engine::vector_plan`]).
pub(super) struct VecPlan {
    agg: Agg,
    c: ColId,
    d: Arc<ColData>,
    entry: Arc<Entry>,
    /// Positions of the grouping columns the scan is keyed by.
    pos: Vec<usize>,
}

/// A group's value read from a held scan's sums and counts without building it
/// ([`VecPlan::quick`]).
#[derive(Debug, Clone, Copy)]
pub(super) enum Quick {
    Blank,
    /// Currency units (1/10 000).
    Cur(i64),
    /// A sum of whole numbers.
    Whole(i64),
    Num(f64),
}

impl VecPlan {
    /// The group of a combination of the grouping's codes (by position), as
    /// [`Engine::vector_fill`] finds it; `None`: a code the columns do not hold (blank).
    pub(super) fn group_of(&self, combo: &[u32]) -> Option<usize> {
        let mut g = 0usize;
        for (card, p) in self.entry.cards.iter().zip(&self.pos) {
            let c = *combo.get(*p)? as usize;
            if c >= (*card).max(1) {
                return None;
            }
            g = g.checked_mul((*card).max(1))?.checked_add(c)?;
        }
        Some(g)
    }

    /// Whether its values are counted in units, Currency's or ones ([`Quick::Cur`],
    /// [`Quick::Whole`]).
    pub(super) fn in_units(&self) -> bool {
        match self.entry.acc {
            Acc::Cur { .. } => true,
            Acc::Int { .. } => self.agg != Agg::Avg,
            _ => false,
        }
    }

    /// The value of group `g` (`None`: blank) as [`Engine::value_of`] gives it, when the scan
    /// holds one number per group (sums, averages, row counts). `None` for any other
    /// aggregation, an overflow or a NaN: the caller then builds the values with
    /// [`Engine::vector_fill`], which reports what `value_of` reports.
    pub(super) fn quick(&self, g: Option<usize>) -> Option<Quick> {
        let Some(g) = g else {
            return Some(Quick::Blank);
        };
        let at = |v: &[u64]| v.get(g).copied().unwrap_or(0);
        match &self.entry.acc {
            Acc::Rows(v) => Some(match at(v) {
                0 => Quick::Blank,
                n => Quick::Num(n as f64),
            }),
            Acc::Cur { sums, counts } => {
                let count = at(counts);
                if count == 0 {
                    return Some(Quick::Blank);
                }
                let total = sums.get(g).copied().unwrap_or(0);
                match self.agg {
                    Agg::Avg => currency::div_round(total, i128::from(count)),
                    _ => i64::try_from(total).ok(),
                }
                .map(Quick::Cur)
            }
            Acc::Int { sums, counts } => {
                let count = at(counts);
                if count == 0 {
                    return Some(Quick::Blank);
                }
                let total = sums.get(g).copied().unwrap_or(0);
                match self.agg {
                    Agg::Avg => Some(Quick::Num(total as f64 / count as f64)),
                    _ => i64::try_from(total).ok().map(Quick::Whole),
                }
            }
            Acc::Float { sums, counts } => {
                let count = at(counts);
                if count == 0 {
                    return Some(Quick::Blank);
                }
                let total = sums.get(g).copied().unwrap_or(0.0);
                let x = match self.agg {
                    Agg::Avg => total / count as f64,
                    _ => total,
                };
                (!x.is_nan()).then_some(Quick::Num(x))
            }
            _ => None,
        }
    }
}

#[derive(PartialEq, Eq, Hash)]
struct EntryKey {
    agg: Agg,
    col: ColId,
    groups: Vec<ColId>,
    base: Vec<u64>,
    rels: RelKey,
    /// The [`Wanted`] groupings of its grouping columns (their fingerprints, 0: by code).
    wanted: Vec<u64>,
    /// The terms of a row expression summed as grouped scans (`preview_eval_linear.rs`); empty:
    /// the aggregation of `col`.
    terms: Vec<linear::TermKey>,
}

/// What the storage engine keeps: for one evaluation, and (aggregations, lookup tables, `ALL`
/// tables: what only depends on the model and its data) from one query to the next, as Analysis
/// Services' storage engine cache does, until the model or the data change or `dax.clear_cache`.
#[derive(Default)]
pub(in crate::preview) struct Store {
    /// The model and data the kept results are for.
    pub(in crate::preview) key: u64,
    /// This evaluation added columns of its own (query `COLUMN`s): its results are not kept.
    pub(super) private: bool,
    /// Fingerprint of this evaluation's measures, in the keys of results kept by text.
    pub(super) measures: u64,
    entries: HashMap<EntryKey, Arc<Entry>>,
    /// Sums of terms the grouped scans do not surely give ([`Engine::terms_entry`]).
    refused: std::collections::HashSet<EntryKey>,
    bytes: usize,
    luts: HashMap<(TabId, ColId, RelKey), Option<Arc<Lut>>>,
    reach: HashMap<(TabId, RelKey), Arc<Vec<bool>>>,
    /// `ALL(columns)` tables, by columns: the codes of their rows in each column.
    all: HashMap<Vec<ColId>, Vec<Arc<Vec<u32>>>>,
    /// The same as table values, for this evaluation only: they hold the columns' data, which a
    /// memory budget must be able to release between queries.
    all_tabs: HashMap<Vec<ColId>, Tab>,
    /// [`Engine::each_direct`] results: (rows, body, base filters, overrides) → values; the
    /// rows are kept alive so that their address stays theirs.
    each: HashMap<EachKey, (Tab, Arc<Vec<V>>)>,
    /// Tables of `SUMMARIZECOLUMNS` whose items are all aggregations: (text, base filters,
    /// overrides) → table, with their cells counted.
    tables: HashMap<(String, Vec<u64>, RelKey), Tab>,
    table_cells: usize,
    /// Distinct codes of a column among visible rows ([`Engine::values_codes_storage`]).
    values: HashMap<ValuesKey, Arc<Vec<u32>>>,
    /// Distinct codes of a column per code of another column of its table among visible rows
    /// ([`Engine::values_by_group`]), and their bytes.
    by_group: HashMap<ByGroupKey, Arc<scan::Distinct>>,
    by_group_bytes: usize,
    /// Results of iterators over a model table ([`Engine::iterate_table`]): (function and
    /// expressions, base filters, overrides) → value.
    iters: HashMap<(String, Vec<u64>, RelKey), V>,
    /// Sorted values `RANKX` ranks among ([`Engine::rank_values`]), keyed as `iters`.
    ranks: HashMap<(String, Vec<u64>, RelKey), Arc<Ranked>>,
    /// The rows of a table that have equal rows ([`Engine::equal_rows`]).
    equal: HashMap<TabId, Option<Arc<super::rowmeasure::EqualRows>>>,
    /// Bytes of cached aggregations before the cache is emptied (0: [`MAX_CACHE_BYTES`]); a
    /// memory budget sets a quarter of it (`docs/beyond-ram.md`).
    pub(super) cap: usize,
    /// Content hashes of the bitmaps of filters, by address (the bitmap is kept alive).
    fps: HashMap<usize, (Arc<Vec<bool>>, u64)>,
    /// Its bytes ([`Store::approx_bytes`]), reserved against the process' memory limit (lot 5):
    /// counted as they are kept, within its cap.
    pub(in crate::preview) res: bicraft_mem::Reservation,
}

impl Store {
    fn cap(&self) -> usize {
        if self.cap == 0 {
            MAX_CACHE_BYTES
        } else {
            self.cap.min(MAX_CACHE_BYTES)
        }
    }

    /// Bytes it holds, roughly: the cached aggregations and the kept tables' cells.
    pub(in crate::preview) fn approx_bytes(&self) -> usize {
        let codes: usize = self.all.values().flatten().map(|c| c.len()).sum();
        let equal: usize = self.equal.values().flatten().map(|e| e.rows.len()).sum();
        self.bytes
            .saturating_add(self.table_cells.saturating_mul(std::mem::size_of::<V>()))
            .saturating_add(codes.saturating_mul(4))
            .saturating_add(equal.saturating_mul(8))
            .saturating_add(self.by_group_bytes)
    }

    /// The store a new evaluation starts from: the kept one when it is for the same model and
    /// data, without what is keyed by the previous evaluation's values (addresses).
    pub(super) fn reuse(
        kept: Option<Store>,
        key: u64,
        pool: &'static bicraft_mem::Pool,
        class: bicraft_mem::Class,
    ) -> Store {
        match kept {
            Some(mut s) if s.key == key && !s.private => {
                s.fps.clear();
                s
            }
            _ => Store {
                key,
                res: pool.empty(class),
                ..Store::default()
            },
        }
    }

    /// Drops what this evaluation's table values key: they go with it.
    pub(super) fn end_evaluation(&mut self) {
        self.each.clear();
        self.all_tabs.clear();
    }

    /// The reservation follows the bytes kept; what does not fit under the memory limit is dropped
    /// (the caches are computed again when needed).
    pub(super) fn sync_res(&mut self) {
        let b = self.approx_bytes();
        let have = self.res.bytes();
        if b > have && self.res.try_grow(b.saturating_sub(have)).is_err() {
            self.drop_caches();
            return;
        }
        self.res.set(b);
    }

    /// Drops the cached results (what `dax.clear_cache` drops), for memory: they are computed
    /// again when needed. Returns the bytes released from its reservation.
    pub(in crate::preview) fn drop_caches(&mut self) -> usize {
        let before = self.res.bytes();
        self.entries.clear();
        self.refused.clear();
        self.bytes = 0;
        self.all.clear();
        self.all_tabs.clear();
        self.tables.clear();
        self.table_cells = 0;
        self.values.clear();
        self.by_group.clear();
        self.by_group_bytes = 0;
        self.iters.clear();
        self.ranks.clear();
        self.equal.clear();
        self.res.set(0);
        before
    }
}

impl Engine<'_, '_> {
    fn store_mut(&mut self) -> Result<&mut Store, Fail> {
        match &mut self.store {
            Some(s) => Ok(s),
            None => internal(),
        }
    }

    /// The visible rows of `t` in `fc` as predicates; `None`: all rows (no filter reaches `t`).
    /// The same rows as [`Engine::mask_from`] at the top level.
    pub(super) fn pred(&mut self, fc: &FCtx, t: TabId) -> Result<Option<PredSet>, Fail> {
        if fc.filters.is_empty() {
            return Ok(None);
        }
        let n = self.rows(t)?;
        let mut p = PredSet::all(n);
        let unfolded = self.unfold(fc, t)?;
        // (a filter over a fact table's rows does not keep its blank row)
        let mut any = unfolded.is_some();
        p.blank = !any;
        let fc = unfolded.as_ref().unwrap_or(fc);
        let own: Vec<Filter> = fc.filters.iter().filter(|f| f.table == t).cloned().collect();
        for f in &own {
            any = true;
            match &f.kind {
                FKind::Codes(a) => {
                    let Some(c) = f.cols.first().copied() else {
                        return internal();
                    };
                    let d = self.col(c)?;
                    p.blank &= a.first().copied().unwrap_or(false);
                    p.codes.push((d, Arc::clone(a)));
                }
                FKind::Code(x) => {
                    let Some(c) = f.cols.first().copied() else {
                        return internal();
                    };
                    let d = self.col(c)?;
                    let mut a = vec![false; d.values.len()];
                    if let Some(s) = a.get_mut(*x as usize) {
                        *s = true;
                    }
                    p.blank &= *x == 0;
                    p.codes.push((d, Arc::new(a)));
                }
                FKind::Rows(m) => {
                    let m = if m.len() > n {
                        Arc::clone(m)
                    } else {
                        let mut v = m.as_ref().clone();
                        v.resize(n.saturating_add(1), false);
                        Arc::new(v)
                    };
                    p.blank &= m.get(n).copied().unwrap_or(false);
                    p.masks.push(m);
                }
                FKind::Link(l) => {
                    if let Some(m) = self.link_rows(fc, t, l, n)? {
                        p.masks.push(Arc::new(m));
                    }
                }
                FKind::Cond(k) => {
                    p.blank = false;
                    p.masks.push(self.cond_mask(k)?);
                }
                FKind::Fact(k, i) => {
                    let m = self.fact_mask(k, *i)?;
                    p.blank &= m.get(n).copied().unwrap_or(false);
                    p.masks.push(m);
                }
            }
        }
        let mut visited = vec![false; self.tabs.len()];
        if let Some(v) = visited.get_mut(t) {
            *v = true;
        }
        for r in 0..self.rels.len() {
            let (active, dir) = self.rel_state(fc, r);
            if !active || dir == Dir::None {
                continue;
            }
            let Some(rel) = self.rels.get(r) else {
                continue;
            };
            let (other, t_is_from) = if rel.from_t == t {
                (rel.to_t, true)
            } else if rel.to_t == t {
                (rel.from_t, false)
            } else {
                continue;
            };
            if !t_is_from && dir != Dir::Both {
                continue;
            }
            if visited.get(other).copied().unwrap_or(true) {
                continue;
            }
            let Some(sub) = self.mask_from(fc, other, Some(r), &mut visited, 1)? else {
                continue;
            };
            let (tc, t_ok, t_blank) = self.propagate_codes(r, !t_is_from, &sub)?;
            any = true;
            p.blank &= t_blank;
            let d = self.col(tc)?;
            p.codes.push((d, Arc::new(t_ok)));
        }
        Ok(any.then_some(p))
    }

    /// The mask of [`Engine::mask`] (one more slot: the virtual blank row) from predicates.
    pub(super) fn materialize(&mut self, p: &PredSet) -> Result<Vec<bool>, Fail> {
        self.tick(p.rows)?;
        let rows = p.rows;
        let _mask = self.charge_bytes(
            &move || format!("a row mask of {rows} rows"),
            rows.saturating_add(1),
        )?;
        let sel = p.selection();
        let mut m = scan::mask(&sel, scan::threads_for(p.rows, 0));
        m.push(p.blank);
        Ok(m)
    }

    /// [`Engine::visible_rows`] by one parallel scan.
    pub(super) fn visible_rows_storage(&mut self, fc: &FCtx, t: TabId) -> Result<Vec<u32>, Fail> {
        if !self.tracing() {
            return self.visible_rows_scan(fc, t);
        }
        self.trace_begin(trace::Kind::Rows, t, &[], &[], &fc.filters);
        let r = self.visible_rows_scan(fc, t);
        self.trace_end(r.is_ok(), r.as_ref().ok().map(Vec::len));
        r
    }

    fn visible_rows_scan(&mut self, fc: &FCtx, t: TabId) -> Result<Vec<u32>, Fail> {
        let n = self.rows(t)?;
        self.tick(n)?;
        self.trace_scanned(n);
        let p = self.pred(fc, t)?.unwrap_or_else(|| PredSet::all(n));
        let _rows = self.charge_bytes(
            &move || format!("the visible rows of a table of {n} rows"),
            n.saturating_mul(4),
        )?;
        Ok(scan::rows(&p.selection(), scan::threads_for(n, 0)))
    }

    /// [`Engine::values_codes`] by one parallel scan; `None`: a small table, or a bitmap too
    /// large (the reference path runs).
    pub(super) fn values_codes_storage(
        &mut self,
        fc: &FCtx,
        c: ColId,
        blank_row: bool,
    ) -> Result<Option<Vec<u32>>, Fail> {
        if !self.tracing() {
            return self.values_codes_cached(fc, c, blank_row);
        }
        let t = self.col_table(c)?;
        // a cell's own value, read from its filter: no request to the column store
        if !self.hides_blank(t) {
            self.rows(t)?;
            if let Some(v) = self.values_of_one_code(fc, c, t, blank_row)? {
                return Ok(Some(v));
            }
        }
        self.trace_begin(trace::Kind::Values, t, &[c], &[], &fc.filters);
        let r = self.values_codes_cached(fc, c, blank_row);
        let returned = match &r {
            Ok(Some(v)) => Some(v.len()),
            _ => None,
        };
        self.trace_end(matches!(r, Ok(Some(_))), returned);
        r
    }

    fn values_codes_cached(
        &mut self,
        fc: &FCtx,
        c: ColId,
        blank_row: bool,
    ) -> Result<Option<Vec<u32>>, Fail> {
        let t = self.col_table(c)?;
        // a hidden blank row is listed in filter arguments only: not kept by column
        if self.hides_blank(t) {
            return Ok(None);
        }
        let n = self.rows(t)?;
        // (whatever the size: a scan per cell of a grouping by `c` adds up)
        if let Some(v) = self.values_of_one_code(fc, c, t, blank_row)? {
            return Ok(Some(v));
        }
        if n < 1 << 16 {
            return Ok(None);
        }
        // kept between queries: (column, filters by content, overrides, blank row)
        let mut fps = Vec::with_capacity(fc.filters.len());
        for f in &fc.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let key = (c, fps, rel_key(fc), blank_row);
        if let Some(v) = self.store_mut()?.values.get(&key) {
            let v = v.as_ref().clone();
            self.trace_cache(trace::Cache::Hit);
            self.tick(v.len())?;
            return Ok(Some(v));
        }
        self.trace_cache(trace::Cache::Miss);
        let out = match self.values_by_group(fc, c, t, n)? {
            Some(v) => Some(v),
            None => self.values_codes_scan(fc, c, blank_row, t, n)?,
        };
        if let Some(v) = &out {
            let store = self.store_mut()?;
            if store.values.len() > 4096 {
                store.values.clear();
            }
            store.values.insert(key, Arc::new(v.clone()));
        }
        Ok(out)
    }

    /// Records that the rows visible in `fc` hold exactly `code` in each column of `known`: an
    /// export's group, one combination some row of one table holds under the visual's filters,
    /// narrowed to its codes (`preview_eval_first.rs`). The distinct values of those columns in
    /// `fc` (`VALUES`, the dates of time intelligence) are then read back instead of scanned once
    /// per group.
    pub(super) fn seed_values(&mut self, fc: &FCtx, known: &[(ColId, u32)]) -> Result<(), Fail> {
        if self.store.is_none() {
            return Ok(());
        }
        let mut fps = Vec::with_capacity(fc.filters.len());
        for f in &fc.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let rels = rel_key(fc);
        let store = self.store_mut()?;
        if store.values.len() > 4096 {
            store.values.clear();
        }
        for (c, code) in known {
            // the table's virtual blank row holds the blank code only, which `fc` filters out
            // unless `code` is blank, and then it adds nothing
            for blank_row in [false, true] {
                store
                    .values
                    .insert((*c, fps.clone(), rels.clone(), blank_row), Arc::new(vec![*code]));
            }
        }
        Ok(())
    }

    /// [`Engine::values_codes_storage`] when every filter of `fc` is one code of `c` itself (a
    /// cell of a grouping by `c`, a context transition over its values): that code when some row
    /// holds it, without a scan of the table (`HASONEVALUE` or `VALUES` in each of a big
    /// dimension's cells would otherwise scan it once per cell). `None`: another filter.
    fn values_of_one_code(
        &mut self,
        fc: &FCtx,
        c: ColId,
        t: TabId,
        blank_row: bool,
    ) -> Result<Option<Vec<u32>>, Fail> {
        let mut code = None;
        for f in &fc.filters {
            let FKind::Code(x) = f.kind else {
                return Ok(None);
            };
            if f.table != t || f.cols.as_slice() != [c] {
                return Ok(None);
            }
            match code {
                None => code = Some(x),
                // two different codes of one column: nothing is visible
                Some(y) if y != x => return Ok(Some(Vec::new())),
                Some(_) => {}
            }
        }
        let Some(x) = code else {
            return Ok(None);
        };
        let d = self.col(c)?;
        // the codes some row holds: every code of a value, and code 0 when a row is blank
        let held = if x == 0 {
            match d.codes.known_blank() {
                Some(b) => b,
                None => return Ok(None),
            }
        } else {
            d.values
                .get(x as usize)
                .is_some_and(|v| !matches!(v, CellValue::Null))
        };
        self.tick(1)?;
        let mut out = if held { vec![x] } else { Vec::new() };
        // the virtual blank row is visible only under the blank code
        if blank_row && x == 0 && out.is_empty() && self.has_blank_row(t)? {
            out.push(0);
        }
        Ok(Some(out))
    }

    fn values_codes_scan(
        &mut self,
        fc: &FCtx,
        c: ColId,
        blank_row: bool,
        t: TabId,
        n: usize,
    ) -> Result<Option<Vec<u32>>, Fail> {
        let d = self.col(c)?;
        let card = d.values.len();
        // no filter reaches the table: the codes some row holds, from the dictionary (every code
        // of a value is held by a row of a compressed column, code 0 when a row is blank)
        let pred = self.pred(fc, t)?;
        if pred.is_none()
            && let Some(blank) = d.codes.known_blank()
        {
            self.tick(card)?;
            let mut out: Vec<u32> = Vec::with_capacity(card);
            if blank {
                out.push(0);
            }
            for (k, v) in d.values.iter().enumerate().skip(1) {
                if !matches!(v, CellValue::Null)
                    && let Ok(code) = u32::try_from(k)
                {
                    out.push(code);
                }
            }
            if blank_row && out.first() != Some(&0) && self.has_blank_row(t)? {
                out.insert(0, 0);
            }
            return Ok(Some(out));
        }
        let Some(empty) = scan::Distinct::new(1, card, MAX_ENTRY_BYTES) else {
            return Ok(None);
        };
        self.tick(n)?;
        self.trace_scanned(n);
        let p = pred.unwrap_or_else(|| PredSet::all(n));
        let sel = p.selection();
        let (threads, _sinks) = self.scan_threads(n, card / 8, &move || {
            format!("a scan of the {card} values of a column")
        })?;
        let Some(seen) = scan::scan(&sel, &scan::Key::single(), Some(d.codes.col()), threads, || {
            empty.clone()
        }) else {
            return internal();
        };
        let mut out: Vec<u32> = Vec::new();
        for (w, bits) in seen.bits.iter().enumerate() {
            let mut b = *bits;
            while b != 0 {
                let i = b.trailing_zeros() as usize;
                if let Ok(code) = u32::try_from(w.saturating_mul(64).saturating_add(i)) {
                    out.push(code);
                }
                b &= b - 1;
            }
        }
        if blank_row && p.blank && out.first() != Some(&0) && self.has_blank_row(t)? {
            out.insert(0, 0);
        }
        Ok(Some(out))
    }

    /// [`Engine::values_codes_scan`] in an export's groups ([`Engine::group_values`]): when a
    /// filter of `fc` is one code `x` (not blank) of a column `g` of `t`, the codes of `c` among
    /// the rows the other filters leave whose `g` is `x`, which neither the virtual blank row
    /// (whose `g` is blank) nor a filter on another column changes. With `g` = `c` that is `x`
    /// when those rows hold it ([`Engine::values_codes_cached`] of the other filters, kept);
    /// else one scan of them grouped by `g` serves every code of `g`, where each group would
    /// scan the table once. `None`: no such filter, or a grouping too large to keep.
    fn values_by_group(&mut self, fc: &FCtx, c: ColId, t: TabId, n: usize) -> Result<Option<Vec<u32>>, Fail> {
        if !self.group_values {
            return Ok(None);
        }
        let found = fc
            .filters
            .iter()
            .enumerate()
            .rev()
            .find_map(|(i, f)| match f.kind {
                FKind::Code(x) if x != 0 && f.table == t && f.cols.len() == 1 => {
                    f.cols.first().map(|g| (i, *g, x))
                }
                _ => None,
            });
        let Some((i, g, x)) = found else {
            return Ok(None);
        };
        let mut rest = fc.child();
        if i >= rest.filters.len() {
            return Ok(None);
        }
        rest.filters.remove(i);
        if g == c {
            let Some(held) = self.values_codes_cached(&rest, c, false)? else {
                return Ok(None);
            };
            return Ok(Some(match held.contains(&x) {
                true => vec![x],
                false => Vec::new(),
            }));
        }
        let mut fps = Vec::with_capacity(rest.filters.len());
        for f in &rest.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        // grouped by the codes an export asks for when it asks for `x` ([`Wanted`]): a group per
        // customer asked for instead of one per customer
        let asked = self
            .wanted
            .iter()
            .find(|w| w.col == g)
            .and_then(|w| w.group(x).map(|at| (w.fp, at, w.card, Arc::clone(&w.index))));
        let key = (c, g, fps, rel_key(&rest), asked.as_ref().map_or(0, |a| a.0));
        let x = asked.as_ref().map_or(x, |a| a.1);
        let kept = self.store_mut()?.by_group.get(&key).map(Arc::clone);
        let seen = match kept {
            Some(s) => {
                self.tick(s.words())?;
                s
            }
            None => {
                let (dg, dc) = (self.col(g)?, self.col(c)?);
                let card = dc.values.len();
                let gcard = asked.as_ref().map_or(dg.values.len(), |a| a.2);
                let Some(empty) = scan::Distinct::new(gcard, card, MAX_BY_GROUP_ENTRY) else {
                    return Ok(None);
                };
                let parts = vec![scan::KeyPart {
                    codes: dg.codes.col(),
                    lut: asked.as_ref().map(|a| a.3.as_slice()),
                    card: gcard,
                }];
                let Some(by) = scan::Key::new(parts) else {
                    return Ok(None);
                };
                let pred = self.pred(&rest, t)?;
                self.tick(n)?;
                self.trace_scanned(n);
                let p = pred.unwrap_or_else(|| PredSet::all(n));
                let sel = p.selection();
                let bytes = empty.bits.len().saturating_mul(8);
                let (threads, _sinks) = self.scan_threads(n, bytes, &move || {
                    format!("a scan of the {card} values of a column for each of {gcard} values")
                })?;
                let Some(seen) = scan::scan(&sel, &by, Some(dc.codes.col()), threads, || empty.clone())
                else {
                    return internal();
                };
                let seen = Arc::new(seen);
                let store = self.store_mut()?;
                if store.by_group_bytes.saturating_add(bytes) > MAX_BY_GROUP_BYTES {
                    store.by_group.clear();
                    store.by_group_bytes = 0;
                }
                store.by_group.insert(key, Arc::clone(&seen));
                store.by_group_bytes = store.by_group_bytes.saturating_add(bytes);
                store.sync_res();
                seen
            }
        };
        let w = seen.words();
        let start = (x as usize).saturating_mul(w);
        let Some(bits) = seen.bits.get(start..start.saturating_add(w)) else {
            return Ok(Some(Vec::new()));
        };
        let mut out = Vec::new();
        for (k, word) in bits.iter().enumerate() {
            let mut b = *word;
            while b != 0 {
                let i = b.trailing_zeros() as usize;
                if let Ok(code) = u32::try_from(k.saturating_mul(64).saturating_add(i)) {
                    out.push(code);
                }
                b &= b - 1;
            }
        }
        Ok(Some(out))
    }

    /// The existing combinations of `cols` (columns of `t`) visible in `fc`, in the order of
    /// their first row, then the blank row's: [`Engine::combos_table`] by one parallel scan.
    /// `None`: too many combinations for a dense grouping.
    pub(super) fn combos_storage(
        &mut self,
        fc: &FCtx,
        t: TabId,
        cols: &[ColId],
    ) -> Result<Option<Combos>, Fail> {
        if !self.tracing() {
            return self.combos_scan(fc, t, cols);
        }
        self.trace_begin(trace::Kind::Group, t, &[], cols, &fc.filters);
        let r = self.combos_scan(fc, t, cols);
        let returned = match &r {
            Ok(Some(c)) => Some(c.len()),
            _ => None,
        };
        self.trace_end(matches!(r, Ok(Some(_))), returned);
        r
    }

    /// Whether the general evaluator lists the combinations of `cols` (columns of `t`) under `fc`
    /// in the order of their codes rather than of their first rows: [`Engine::combos_scan`]'s
    /// first two ways, one column no filter reaches whose rows hold no blank (an export breaks
    /// ties between values as that order does, `preview_eval_first.rs`).
    pub(super) fn combos_by_code(&mut self, fc: &FCtx, t: TabId, cols: &[ColId]) -> Result<bool, Fail> {
        let ([c], true) = (cols, self.store.is_some()) else {
            return Ok(false);
        };
        if self.pred(fc, t)?.is_some() {
            return Ok(false);
        }
        let d = self.col(*c)?;
        if d.codes.known_blank() == Some(false) {
            return Ok(true);
        }
        Ok(self
            .full_counts(&d)?
            .is_some_and(|counts| counts.first().copied() == Some(0)))
    }

    fn combos_scan(&mut self, fc: &FCtx, t: TabId, cols: &[ColId]) -> Result<Option<Combos>, Fail> {
        let n = self.rows(t)?;
        let datas = cols.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let p = self.pred(fc, t)?;
        // one column, every row: its codes in order are its values in the order of their first
        // row (codes are numbered so), when no value merged into the blank code 0 hides where the
        // blank row's comes. A compressed column without a blank row holds every code 1.. (they
        // are numbered from the distinct values its rows meet): no count needed.
        if let (None, [d]) = (&p, datas.as_slice())
            && d.codes.known_blank() == Some(false)
        {
            let card = u32::try_from(d.values.len()).unwrap_or(u32::MAX);
            let c = self.charge_bytes(
                &move || format!("the {card} values of a grouping column"),
                Combos::bytes_for(1, card as usize),
            )?;
            let mut tuples = Combos::with_capacity(1, card as usize).charged(c);
            for c in 1..card {
                tuples.push_one(c);
            }
            if self.has_blank_row(t)? {
                tuples.push_one(0);
            }
            return Ok(Some(tuples));
        }
        if let (None, [d]) = (&p, datas.as_slice())
            && let Some(counts) = self.full_counts(d)?
            && counts.first().copied() == Some(0)
        {
            let n = counts.len();
            let c = self.charge_bytes(
                &move || format!("the {n} values of a grouping column"),
                Combos::bytes_for(1, n),
            )?;
            let mut tuples = Combos::new(1).charged(c);
            for (c, k) in counts.iter().enumerate() {
                if *k > 0
                    && let Ok(c) = u32::try_from(c)
                {
                    tuples.push_one(c);
                }
            }
            if self.has_blank_row(t)? {
                tuples.push_one(0);
            }
            return Ok(Some(tuples));
        }
        let parts: Vec<scan::KeyPart<'_>> = datas
            .iter()
            .map(|d| scan::KeyPart {
                codes: d.codes.col(),
                lut: None,
                card: d.values.len(),
            })
            .collect();
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        let groups = key.groups();
        if groups.saturating_mul(4) > MAX_ENTRY_BYTES {
            return Ok(None);
        }
        let (states, routed) = self.grouped_scan_charge("a grouping's combinations", n, groups, 4)?;
        self.tick(n)?;
        self.trace_scanned(n);
        let p = p.unwrap_or_else(|| PredSet::all(n));
        let sel = p.selection();
        let Some(first) = scan::scan_groups_within(&sel, &key, None, 4, routed, scan::FirstRow::new) else {
            return internal();
        };
        drop(states);
        let first_charge = self.charge_bytes(
            &move || format!("the scan of a grouping's {groups} combinations"),
            groups.saturating_mul(4),
        )?;
        let zero_seen = key
            .id(&vec![0; cols.len()])
            .is_some_and(|z| first.0.get(z).is_some_and(|f| *f != u32::MAX));
        // (first row, group) of the groups met, then their codes in that order: 8 bytes per
        // group, then 4 per code, the scan's state dropped in between
        let np = first.0.iter().filter(|f| **f != u32::MAX).count();
        let present_charge = self.charge_bytes(
            &move || format!("the first rows of a grouping's {np} combinations"),
            np.saturating_mul(8),
        )?;
        let mut present: Vec<(u32, u32)> = Vec::with_capacity(np);
        for (g, f) in first.0.iter().enumerate() {
            if *f != u32::MAX
                && let Ok(g) = u32::try_from(g)
            {
                present.push((*f, g));
            }
        }
        drop(first);
        drop(first_charge);
        present.sort_unstable();
        let w = cols.len();
        let c = self.charge_bytes(
            &move || format!("the {np} combinations of {w} grouping columns"),
            Combos::bytes_for(w, np),
        )?;
        let mut tuples = Combos::with_capacity(cols.len(), present.len()).charged(c);
        for (_, g) in &present {
            tuples.push(&key.codes(*g as usize));
        }
        drop(present);
        drop(present_charge);
        if p.blank && !zero_seen && self.has_blank_row(t)? {
            tuples.push(&[]);
        }
        Ok(Some(tuples))
    }

    /// The tables whose filters reach `t` in the relationship state of `fc` (the traversal of
    /// [`Engine::mask_from`]).
    pub(super) fn reach(&mut self, fc: &FCtx, t: TabId) -> Result<Arc<Vec<bool>>, Fail> {
        let key = (t, rel_key(fc));
        if let Some(r) = self.store_mut()?.reach.get(&key) {
            return Ok(Arc::clone(r));
        }
        let mut seen = vec![false; self.tabs.len()];
        let mut visited = vec![false; self.tabs.len()];
        let mut paths = Vec::new();
        self.walk(
            fc,
            t,
            None,
            &mut visited,
            0,
            None,
            &mut Vec::new(),
            &mut paths,
            &mut seen,
        );
        let r = Arc::new(seen);
        self.store_mut()?.reach.insert(key, Arc::clone(&r));
        Ok(r)
    }

    /// The traversal of [`Engine::mask_from`] from `x`: marks the tables it visits in `seen` and
    /// records in `paths` each way it reaches `target` (relationship, and whether the hop goes
    /// from a many side to a one side), stopping after two.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn walk(
        &self,
        fc: &FCtx,
        x: TabId,
        via: Option<usize>,
        visited: &mut [bool],
        depth: usize,
        target: Option<TabId>,
        cur: &mut Vec<(usize, bool)>,
        paths: &mut Vec<Vec<(usize, bool)>>,
        seen: &mut [bool],
    ) {
        if let Some(s) = seen.get_mut(x) {
            *s = true;
        }
        if depth > 0 && target == Some(x) {
            paths.push(cur.clone());
        }
        if paths.len() > 1 || depth >= MAX_FILTER_HOPS {
            return;
        }
        if let Some(v) = visited.get_mut(x) {
            *v = true;
        }
        for r in 0..self.rels.len() {
            if via == Some(r) {
                continue;
            }
            let (active, dir) = self.rel_state(fc, r);
            if !active || dir == Dir::None {
                continue;
            }
            let Some(rel) = self.rels.get(r) else {
                continue;
            };
            let (other, x_is_from) = if rel.from_t == x {
                (rel.to_t, true)
            } else if rel.to_t == x {
                (rel.from_t, false)
            } else {
                continue;
            };
            if !x_is_from && dir != Dir::Both {
                continue;
            }
            if visited.get(other).copied().unwrap_or(true) {
                continue;
            }
            cur.push((r, x_is_from && rel.to_one));
            self.walk(
                fc,
                other,
                Some(r),
                visited,
                depth.saturating_add(1),
                target,
                cur,
                paths,
                seen,
            );
            cur.pop();
        }
        if let Some(v) = visited.get_mut(x) {
            *v = false;
        }
    }

    /// How the rows of `t` map to the codes of column `g` in the relationship state of `fc`;
    /// `None` when a filter on `g` does not reach `t` through exactly one many-to-one path.
    /// The columns an iterator's body reads ([`Engine::row_deps`]) as the parts of its grouping
    /// key: each column's own codes, except a foreign key read only through `RELATED`, which is
    /// keyed by the codes of the related columns it reads (through the many-to-one lookup table
    /// of [`Engine::group_lut`]). `SUMX(Ventes, IF(RELATED(Client[Fidelite]) = "Oui", …))` then
    /// has as many combinations as loyalty values, not customers. The body evaluated in a row
    /// of each combination reads the same values, since `RELATED` reads them on the row its key
    /// finds and the lookup table maps every key to that row's codes. Only without relationship
    /// overrides (`RELATED` follows the model's active relationships).
    fn body_parts(
        &mut self,
        fc: &FCtx,
        t: TabId,
        body: &Expr,
        env: &Env,
        deps: &[ColId],
    ) -> Result<Vec<BodyPart>, Fail> {
        let mut reads = (Vec::new(), Vec::new());
        if fc.rels.is_empty() {
            self.body_reads(fc, body, t, env, &mut reads, 0)?;
        }
        let (direct, related) = reads;
        let mut out = Vec::with_capacity(deps.len());
        for c in deps {
            let targets: Vec<ColId> = related
                .iter()
                .filter(|(fk, _)| fk == c)
                .map(|(_, g)| *g)
                .collect();
            let mut luts = Vec::new();
            if !fc.rels.is_empty() || direct.contains(c) || targets.is_empty() {
                luts.clear();
            } else {
                for g in targets {
                    match self.group_lut(fc, t, g)? {
                        Some(l) if l.col == *c && l.map.is_some() => luts.push(l),
                        _ => {
                            luts.clear();
                            break;
                        }
                    }
                }
            }
            let d = self.col(*c)?;
            if luts.is_empty() {
                out.push((*c, d, None));
            } else {
                for l in luts {
                    out.push((*c, Arc::clone(&d), Some(l)));
                }
            }
        }
        Ok(out)
    }

    /// The columns of `t` an expression reads directly, and the (foreign key, column) of each
    /// `RELATED` it reads, in `reads` (for [`Engine::body_parts`]).
    fn body_reads(
        &mut self,
        fc: &FCtx,
        e: &Expr,
        t: TabId,
        env: &Env,
        reads: &mut (Vec<ColId>, Vec<(ColId, ColId)>),
        depth: usize,
    ) -> Result<(), Fail> {
        if depth > 64 {
            return Ok(());
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RELATED") => {
                let mut fk = Vec::new();
                if self.row_deps(fc, e, t, env, &mut fk, 0)?
                    && let (
                        [fk],
                        [
                            Some(Expr::Column {
                                table: Some(tn),
                                name,
                                ..
                            }),
                        ],
                    ) = (fk.as_slice(), args.as_slice())
                    && let Some(g) = self.col_id(tn, name)
                {
                    reads.1.push((*fk, g));
                }
            }
            Expr::Column { .. } => {
                let mut cols = Vec::new();
                if self.row_deps(fc, e, t, env, &mut cols, 0)? {
                    reads.0.extend(cols);
                }
            }
            Expr::Unary { operand, .. } => self.body_reads(fc, operand, t, env, reads, d)?,
            Expr::Binary { lhs, rhs, .. } => {
                self.body_reads(fc, lhs, t, env, reads, d)?;
                self.body_reads(fc, rhs, t, env, reads, d)?;
            }
            Expr::Chain { operands, .. } => {
                for x in operands {
                    self.body_reads(fc, x, t, env, reads, d)?;
                }
            }
            Expr::Call { args, .. } => {
                for a in args.iter().flatten() {
                    self.body_reads(fc, a, t, env, reads, d)?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    fn group_lut(&mut self, fc: &FCtx, t: TabId, g: ColId) -> Result<Option<Arc<Lut>>, Fail> {
        let key = (t, g, rel_key(fc));
        if let Some(l) = self.store_mut()?.luts.get(&key) {
            return Ok(l.clone());
        }
        let l = self.build_lut(fc, t, g)?.map(Arc::new);
        self.store_mut()?.luts.insert(key, l.clone());
        Ok(l)
    }

    fn build_lut(&mut self, fc: &FCtx, t: TabId, g: ColId) -> Result<Option<Lut>, Fail> {
        let gt = self.col_table(g)?;
        let gd = self.col(g)?;
        let card = gd.values.len();
        if gt == t {
            return Ok(Some(Lut {
                col: g,
                map: None,
                card,
            }));
        }
        let mut seen = vec![false; self.tabs.len()];
        let mut visited = vec![false; self.tabs.len()];
        let mut paths = Vec::new();
        self.walk(
            fc,
            t,
            None,
            &mut visited,
            0,
            Some(gt),
            &mut Vec::new(),
            &mut paths,
            &mut seen,
        );
        let [path] = paths.as_slice() else {
            return Ok(None);
        };
        if path.is_empty() || !path.iter().all(|(_, n1)| *n1) {
            return Ok(None);
        }
        // From the grouping column's table back to `t`: the group code of each row of the table
        // at the many end of each hop (0: no related row, the blank row).
        let mut per_row: Vec<u32> = gd.codes.plain().to_vec();
        for (i, (r, _)) in path.iter().enumerate().rev() {
            let Some(rel) = self.rels.get(*r) else {
                return internal();
            };
            let (from, to) = (rel.from, rel.to);
            let key = self.col(to)?;
            let mut row_of = vec![NONE; key.values.len()];
            for (row, k) in key.codes.iter().enumerate() {
                if *k == 0 {
                    continue;
                }
                let Some(slot) = row_of.get_mut(*k as usize) else {
                    continue;
                };
                if *slot != NONE {
                    // duplicate keys on the one side: not a function of the key
                    return Ok(None);
                }
                *slot = u32::try_from(row).unwrap_or(NONE);
            }
            let map = self.rel_map(*r, true)?;
            let by_code: Vec<u32> = map
                .iter()
                .map(|k| {
                    if *k == NONE {
                        return 0;
                    }
                    row_of
                        .get(*k as usize)
                        .filter(|row| **row != NONE)
                        .and_then(|row| per_row.get(*row as usize))
                        .copied()
                        .unwrap_or(0)
                })
                .collect();
            if i == 0 {
                return Ok(Some(Lut {
                    col: from,
                    map: Some(by_code),
                    card,
                }));
            }
            let fd = self.col(from)?;
            per_row = fd
                .codes
                .iter()
                .map(|c| by_code.get(*c as usize).copied().unwrap_or(0))
                .collect();
        }
        Ok(None)
    }

    /// Content hash of a filter (bitmaps hashed once per allocation).
    pub(super) fn filter_fp(&mut self, f: &Filter) -> Result<u64, Fail> {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        f.table.hash(&mut h);
        f.cols.hash(&mut h);
        let bits = match &f.kind {
            FKind::Code(x) => {
                0u8.hash(&mut h);
                x.hash(&mut h);
                None
            }
            FKind::Codes(a) => {
                1u8.hash(&mut h);
                Some(a)
            }
            FKind::Rows(m) => {
                2u8.hash(&mut h);
                Some(m)
            }
            FKind::Link(l) => {
                3u8.hash(&mut h);
                let fp = l.fp.get_or_init(|| {
                    let mut lh = std::collections::hash_map::DefaultHasher::new();
                    (l.to, &l.hops, &l.rows, &l.cols).hash(&mut lh);
                    lh.finish()
                });
                fp.hash(&mut h);
                None
            }
            FKind::Cond(k) => {
                5u8.hash(&mut h);
                k.fp.hash(&mut h);
                None
            }
            FKind::Fact(k, i) => {
                4u8.hash(&mut h);
                i.hash(&mut h);
                self.fact_fp(k)?.hash(&mut h);
                None
            }
        };
        if let Some(b) = bits {
            let addr = Arc::as_ptr(b) as usize;
            let store = self.store_mut()?;
            let fp = match store.fps.get(&addr) {
                Some((_, fp)) => *fp,
                None => {
                    let mut bh = std::collections::hash_map::DefaultHasher::new();
                    b.hash(&mut bh);
                    let fp = bh.finish();
                    store.fps.insert(addr, (Arc::clone(b), fp));
                    fp
                }
            };
            fp.hash(&mut h);
        }
        Ok(h.finish())
    }

    /// Currency values per code of a Currency column (as `currency_aggregate` reads them);
    /// `None` when a value does not convert.
    fn cur_codes(&mut self, d: &ColData) -> Option<Arc<Vec<Option<i64>>>> {
        d.derived
            .get()
            .currency
            .get_or_init(|| {
                let mut out = Vec::with_capacity(d.values.len());
                for v in &d.values {
                    out.push(match v {
                        CellValue::Decimal(x) => Some(*x),
                        CellValue::Null => None,
                        other => Some(as_num(other).and_then(currency::from_f64)?),
                    });
                }
                Some(Arc::new(out))
            })
            .clone()
    }

    /// The rows per code of the whole column, computed once per decoded column (one parallel
    /// scan); `None` when the column has too many codes for it.
    pub(super) fn full_counts(&mut self, d: &ColData) -> Result<Option<Arc<Vec<u64>>>, Fail> {
        let dv = d.derived.get();
        if let Some(v) = dv.counts.get() {
            return Ok(v.clone());
        }
        let card = d.values.len();
        self.keep_charge(&|| "a column's rows per value".into(), card.saturating_mul(8))?;
        let n = d.codes.len();
        self.tick(n)?;
        self.trace_scanned(n);
        // a compressed column counts its RLE runs one step per run
        if let Some(p) = d.codes.as_packed()
            && card.saturating_mul(8) <= MAX_ENTRY_BYTES
        {
            let v = Some(Arc::new(p.counts_parallel(card, scan::configured_threads())));
            return Ok(dv.counts.get_or_init(|| v).clone());
        }
        let v = match scan::Histogram::new(1, card, MAX_ENTRY_BYTES / 8) {
            Some(h) => {
                let (threads, _sinks) = self.scan_threads(n, card.saturating_mul(8), &move || {
                    format!("a histogram of the {card} values of a column")
                })?;
                let r = scan::scan(
                    &scan::Selection::all(n),
                    &scan::Key::single(),
                    Some(d.codes.col()),
                    threads,
                    || h.clone(),
                );
                match r {
                    Some(h) => Some(Arc::new(h.counts)),
                    None => return internal(),
                }
            }
            None => None,
        };
        Ok(dv.counts.get_or_init(|| v).clone())
    }

    /// Whether some row of column `d` has the blank code 0, from its rows per code.
    pub(super) fn has_blank_code(&mut self, d: &ColData) -> Result<bool, Fail> {
        if let Some(b) = d.codes.known_blank() {
            return Ok(b);
        }
        Ok(match self.full_counts(d)? {
            Some(c) => c.first().copied().unwrap_or(0) > 0,
            None => d.codes.contains(&0),
        })
    }

    /// Whole-number values per code of `c` when every number of the column is whole and a sum
    /// over all its rows stays exact in a double; `None` otherwise.
    fn int_codes(&mut self, c: ColId, d: &ColData) -> Result<Option<Arc<Vec<Option<i64>>>>, Fail> {
        let dv = d.derived.get();
        if let Some(v) = dv.ints.get() {
            return Ok(v.clone());
        }
        let nums = self.nums(c)?;
        self.keep_charge(
            &|| "a column's whole numbers".into(),
            nums.len().saturating_mul(16),
        )?;
        let limit = 9_007_199_254_740_992.0 / (d.codes.len() as f64 + 1.0);
        let v = dv
            .ints
            .get_or_init(|| {
                let mut out = Vec::with_capacity(nums.len());
                for x in nums.iter() {
                    match x {
                        None => out.push(None),
                        Some(x) if x.fract() == 0.0 && x.abs() <= limit => out.push(Some(*x as i64)),
                        Some(_) => return None,
                    }
                }
                Some(Arc::new(out))
            })
            .clone();
        Ok(v)
    }

    /// The values per code of a column of whole numbers, however large: their sums are kept in 128
    /// bits.
    fn whole_codes(&mut self, d: &ColData) -> Result<Arc<Vec<Option<i64>>>, Fail> {
        let dv = d.derived.get();
        if dv.wholes.get().is_none() {
            self.keep_charge(
                &|| "a column's whole numbers".into(),
                d.values.len().saturating_mul(16),
            )?;
        }
        let of = |v: &CellValue| match v {
            CellValue::Int(n) => Some(*n),
            _ => None,
        };
        Ok(Arc::clone(
            dv.wholes
                .get_or_init(|| Arc::new(d.values.iter().map(of).collect())),
        ))
    }

    /// [`Engine::aggregate`] through the storage engine; `None`: the reference path runs.
    pub(super) fn aggregate_storage(&mut self, agg: Agg, c: ColId, fc: &FCtx) -> Result<Option<V>, Fail> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        let d = self.col(c)?;
        let (mut keys, mut base) = self.split_filters(fc, t, Self::fold_bytes(agg, d.values.len()))?;
        // the first or last value of these rows alone: groups would need the column's ranks
        if matches!(agg, Agg::Min | Agg::Max) && self.ends_by_comparing(&d) {
            base.extend(keys.drain(..).flat_map(|(_, _, _, filters)| filters));
        }
        // a grouping too large for one scan, or too many groups to fold: its largest columns
        // go back to the base
        let per_group = Self::group_bytes(agg, d.values.len());
        loop {
            let groups = keys
                .iter()
                .try_fold(1usize, |a, (_, _, l, _)| a.checked_mul(l.card.max(1)));
            if groups.is_some_and(|g| {
                g <= scan::MAX_GROUPS && g.saturating_mul(per_group) <= MAX_ENTRY_BYTES && folds(&keys)
            }) {
                break;
            }
            if !self.drop_largest(&mut keys, &mut base) {
                return Ok(None);
            }
        }
        let sets: Vec<Vec<u32>> = keys.iter().map(|(_, s, _, _)| s.clone()).collect();
        let mut luts: Vec<(ColId, Arc<Lut>)> = keys.into_iter().map(|(g, _, l, _)| (g, l)).collect();
        let combos = self.split_combos((agg, d.values.len()), t, fc, &sets, &mut luts, &mut base)?;
        let Some(entry) = self.entry(agg, c, &d, t, n, fc, base, &luts)? else {
            return Ok(None);
        };
        let groups = match &combos {
            None => entry.groups_of(&sets),
            Some(k) => entry.groups_with(&sets, k.combos()),
        };
        self.tick(groups.len().max(1))?;
        self.fold(agg, c, &d, &entry, &groups).map(Some)
    }

    /// The filters of `fc` that reach `t`, as the grouping columns of a scan shared by the
    /// contexts that differ only in their codes, and the others (its base). `fold`: the bytes
    /// folding one group reads ([`Engine::fold_bytes`]).
    fn split_filters(
        &mut self,
        fc: &FCtx,
        t: TabId,
        fold: usize,
    ) -> Result<(Vec<AggKey>, Vec<Filter>), Fail> {
        let unfolded = self.unfold(fc, t)?;
        let fc = unfolded.as_ref().unwrap_or(fc);
        let reach = self.reach(fc, t)?;
        // the filters that become grouping columns (one code, or a set of codes of a column with
        // few values: time intelligence, slicers), each with its filters; the rest is the base.
        // Several such filters on one column (a visual filter on a grouping column, then a
        // group's code) are one key of the codes they all allow: the filters are a conjunction,
        // so the key is exact, and the group's code stays out of the base, which keeps one
        // grouped scan for every group (G160)
        let mut sets: Vec<(ColId, Vec<u32>, Vec<Filter>)> = Vec::new();
        let mut base: Vec<Filter> = Vec::new();
        for f in &fc.filters {
            if !reach.get(f.table).copied().unwrap_or(true) {
                // a filter that does not reach the table changes nothing
                continue;
            }
            let set: Option<(ColId, Vec<u32>)> = match (&f.kind, f.cols.as_slice()) {
                (FKind::Code(x), [g]) => Some((*g, vec![*x])),
                (FKind::Codes(a), [g]) if a.len() <= MAX_SET_CARD => Some((
                    *g,
                    a.iter()
                        .enumerate()
                        .filter(|(_, ok)| **ok)
                        .filter_map(|(i, _)| u32::try_from(i).ok())
                        .collect(),
                )),
                // (folding a value per row of the small table must cost less than a scan)
                (FKind::Rows(m), _) if f.table != t && fold.saturating_mul(m.len()) <= self.rows(t)? => {
                    self.row_codes(f, m)?
                }
                _ => None,
            };
            if let Some((g, set)) = set {
                match sets.iter_mut().find(|(k, _, _)| *k == g) {
                    Some((_, kept, fs)) => {
                        // both ascending
                        kept.retain(|code| set.binary_search(code).is_ok());
                        fs.push(f.clone());
                    }
                    None => sets.push((g, set, vec![f.clone()])),
                }
                continue;
            }
            base.push(f.clone());
        }
        let mut keys: Vec<AggKey> = Vec::new();
        for (g, set, fs) in sets {
            match self.group_lut(fc, t, g)? {
                Some(l) => {
                    let (l, set) = self.wanted_lut(g, l, set);
                    keys.push((g, set, l, fs));
                }
                None => base.extend(fs),
            }
        }
        Ok((keys, base))
    }

    /// Moves a condition over a few combinations of values of `t`'s columns ([`CondRows::combos`])
    /// from the base `base` to the grouping `luts`, whose groups `sets` selects: each cell's
    /// condition keeps its own combinations (`Sales[Qty] * Sales[Discount] > MAX(…)`), and one
    /// scan grouped by the columns serves them all. `None`: there is none, or too many groups.
    fn split_combos(
        &mut self,
        (agg, card): (Agg, usize),
        t: TabId,
        fc: &FCtx,
        sets: &[Vec<u32>],
        luts: &mut Vec<(ColId, Arc<Lut>)>,
        base: &mut Vec<Filter>,
    ) -> Result<Option<Arc<CondRows>>, Fail> {
        if Self::fold_bytes(agg, card) > 0 {
            return Ok(None);
        }
        let of = |f: &Filter| match &f.kind {
            FKind::Cond(k) if f.table == t && !k.combos().is_empty() => Some(Arc::clone(k)),
            _ => None,
        };
        let Some((i, k)) = base.iter().enumerate().find_map(|(i, f)| Some((i, of(f)?))) else {
            return Ok(None);
        };
        let cols = base.get(i).map(|f| Arc::clone(&f.cols)).unwrap_or_default();
        if luts.iter().any(|(g, _)| cols.contains(g)) {
            return Ok(None);
        }
        let mut own = Vec::with_capacity(cols.len());
        for c in cols.iter() {
            match self.group_lut(fc, t, *c)? {
                Some(l) => own.push((*c, l)),
                None => return Ok(None),
            }
        }
        let folded = sets
            .iter()
            .fold(k.combos().len(), |a, s| a.saturating_mul(s.len()));
        let groups = luts
            .iter()
            .chain(&own)
            .fold(1usize, |a, (_, l)| a.saturating_mul(l.card.max(1)));
        if folded > MAX_FOLD || groups > MAX_HISTOGRAM {
            return Ok(None);
        }
        base.remove(i);
        luts.extend(own);
        Ok(Some(k))
    }

    /// The filter `f` on the rows `m` of a small table (`FILTER(ALL('Date'), …)`, a running total)
    /// as a set of codes, ascending, of the table's key: a column a relationship finds its rows by
    /// that holds one value per row, none blank, so each row is one code and the virtual blank row,
    /// the last of `m`, code 0. `None`: no such key, or few different filters met on the table so
    /// far ([`ROW_FILTERS`]): one filter in every cell keeps a scan without the key's groups.
    fn row_codes(&mut self, f: &Filter, m: &Arc<Vec<bool>>) -> Result<Option<(ColId, Vec<u32>)>, Fail> {
        let n = m.len().saturating_sub(1);
        if n == 0 || n > MAX_SET_CARD {
            return Ok(None);
        }
        let fp = self.filter_fp(f)?;
        let met = self.row_filters.entry(f.table).or_default();
        if met.len() < ROW_FILTERS && !met.contains(&fp) {
            met.push(fp);
        }
        if met.contains(&fp) {
            return Ok(None);
        }
        let keys: Vec<ColId> = self
            .rels
            .iter()
            .filter_map(|r| {
                if r.to_t == f.table && r.to_one {
                    Some(r.to)
                } else if r.from_t == f.table && r.from_one {
                    Some(r.from)
                } else {
                    None
                }
            })
            .collect();
        for k in keys {
            let d = self.col(k)?;
            if d.codes.len() != n {
                continue;
            }
            let mut set: Vec<u32> = Vec::new();
            if m.last() == Some(&true) {
                set.push(0);
            }
            // (codes are numbered in the order the rows first hold them: they ascend when each row
            // holds a value of its own, none blank)
            let mut last = 0u32;
            let one_each = d.codes.iter().zip(m.iter()).all(|(code, kept)| {
                if *kept {
                    set.push(*code);
                }
                *code > std::mem::replace(&mut last, *code)
            });
            if one_each {
                return Ok(Some((k, set)));
            }
        }
        Ok(None)
    }

    pub(super) fn kept_equal_rows(
        &mut self,
        t: TabId,
    ) -> Result<Option<Option<Arc<super::rowmeasure::EqualRows>>>, Fail> {
        Ok(self.store_mut()?.equal.get(&t).cloned())
    }

    pub(super) fn keep_equal_rows(
        &mut self,
        t: TabId,
        e: Option<Arc<super::rowmeasure::EqualRows>>,
    ) -> Result<(), Fail> {
        self.store_mut()?.equal.insert(t, e);
        Ok(())
    }

    /// Moves the largest grouping column of `keys` (one filtered to several codes first) back to
    /// the base; `false`: there is none.
    fn drop_largest(&self, keys: &mut Vec<AggKey>, base: &mut Vec<Filter>) -> bool {
        let Some(i) = keys
            .iter()
            .enumerate()
            .max_by_key(|(_, (k, set, l, _))| (set.len() > 1, self.slow.contains(k), l.card))
            .map(|(i, _)| i)
        else {
            return false;
        };
        let (_, _, _, fs) = keys.remove(i);
        base.extend(fs);
        true
    }

    /// The grouping by `g` through `l` of an aggregation filtered to `set` (codes of `g`): by the
    /// codes an export asks for ([`Wanted`]) when it asks for each of `set`, with `set` as their
    /// groups; else `l` and `set`.
    fn wanted_lut(&mut self, g: ColId, l: Arc<Lut>, set: Vec<u32>) -> (Arc<Lut>, Vec<u32>) {
        if let Some(w) = self.wanted.iter_mut().find(|w| w.col == g)
            && let Some(groups) = set.iter().map(|c| w.group(*c)).collect::<Option<Vec<u32>>>()
        {
            return (w.lut(&l), groups);
        }
        (l, set)
    }

    /// The [`Wanted`] fingerprint of each of `keys` (0: grouped by code), for a cache key.
    fn wanted_fps(&self, keys: &[(ColId, Arc<Lut>)]) -> Vec<u64> {
        keys.iter()
            .map(|(g, l)| {
                self.wanted
                    .iter()
                    .find(|w| w.col == *g && w.luts.values().any(|(_, own)| Arc::ptr_eq(own, l)))
                    .map_or(0, |w| w.fp)
            })
            .collect()
    }

    /// The aggregation over several groups of a cached scan (their rows together).
    fn fold(&mut self, agg: Agg, c: ColId, d: &ColData, e: &Entry, groups: &[usize]) -> Result<V, Fail> {
        match groups {
            [] => return Ok(V::Blank),
            [g] => return self.value_of(agg, c, d, e, *g),
            _ => {}
        }
        let blank_or = |n: u64| if n == 0 { V::Blank } else { V::Num(n as f64) };
        let sum = |v: &[u64]| {
            groups
                .iter()
                .map(|g| v.get(*g).copied().unwrap_or(0))
                .fold(0u64, u64::saturating_add)
        };
        let sum_i = |v: &[i128]| {
            groups
                .iter()
                .map(|g| v.get(*g).copied().unwrap_or(0))
                .fold(0i128, i128::saturating_add)
        };
        Ok(match &e.acc {
            Acc::Rows(v) => blank_or(sum(v)),
            Acc::Blanks(b) => match agg {
                Agg::CountBlank => blank_or(sum(&b.blank)),
                _ => blank_or(sum(&b.nonblank)),
            },
            Acc::Sparse(s) => {
                let (n, blank) = s.count_union(groups, self.mem.room());
                match agg {
                    Agg::DistinctNoBlank => blank_or(n.saturating_sub(u64::from(blank))),
                    _ => blank_or(n),
                }
            }
            Acc::Distinct(s) => {
                let (n, blank) = s.count_union(groups);
                match agg {
                    Agg::DistinctNoBlank => blank_or(n.saturating_sub(u64::from(blank))),
                    _ => blank_or(n),
                }
            }
            Acc::Ranks {
                min,
                max,
                seen,
                order,
            } => {
                let live: Vec<usize> = groups
                    .iter()
                    .copied()
                    .filter(|g| seen.get(*g).copied().unwrap_or(false))
                    .collect();
                let r = if agg == Agg::Min {
                    live.iter().filter_map(|g| min.get(*g)).min()
                } else {
                    live.iter().filter_map(|g| max.get(*g)).max()
                };
                let Some(r) = r else {
                    return Ok(V::Blank);
                };
                let code = self.code_of_rank(d, order.as_ref(), *r);
                d.values.get(code as usize).map_or(V::Blank, V::of_cell)
            }
            Acc::Cur { sums, counts } => {
                let count = sum(counts);
                if count == 0 {
                    return Ok(V::Blank);
                }
                let total = sum_i(sums);
                let r = match agg {
                    Agg::Avg => currency::div_round(total, i128::from(count)),
                    _ => i64::try_from(total).ok(),
                };
                return r.map_or_else(overflow, |x| Ok(V::Cur(x)));
            }
            Acc::Int { sums, counts } => {
                let count = sum(counts);
                if count == 0 {
                    return Ok(V::Blank);
                }
                let total = sum_i(sums);
                match agg {
                    Agg::Avg => V::Num(total as f64 / count as f64),
                    _ => V::whole_result(total),
                }
            }
            Acc::Float { sums, counts } => {
                let count = sum(counts);
                if count == 0 {
                    return Ok(V::Blank);
                }
                let mut total = 0.0;
                let mut comp = 0.0;
                for g in groups {
                    scan::neumaier(&mut total, &mut comp, sums.get(*g).copied().unwrap_or(0.0));
                }
                let total = scan::compensated(total, comp);
                match agg {
                    Agg::Avg => V::Num(total / count as f64),
                    _ => V::Num(total),
                }
            }
            Acc::Value(v) => v.clone(),
            Acc::Values(_) => return internal(),
            Acc::Counts(k, _) => {
                let mut counts = vec![0u64; d.values.len()];
                for (code, n) in groups.iter().flat_map(|g| k.group(*g)) {
                    if let Some(c) = counts.get_mut(code as usize) {
                        *c = c.saturating_add(n);
                    }
                }
                return self.finish(agg, c, d, &counts);
            }
            Acc::Hist(h) => {
                let mut counts = vec![0u64; h.card];
                for g in groups {
                    for (a, b) in counts.iter_mut().zip(h.group(*g)) {
                        *a = a.saturating_add(*b);
                    }
                }
                return self.finish(agg, c, d, &counts);
            }
        })
    }

    /// The cached scan of `agg(c)` under `base` (filters of `fc`'s relationship state) grouped by
    /// `keys`, computed on first use; `None`: the reference path runs. A request of the query
    /// detail when it is on (`preview_eval_trace.rs`).
    #[allow(clippy::too_many_arguments)]
    fn entry(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        t: TabId,
        n: usize,
        fc: &FCtx,
        base: Vec<Filter>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Arc<Entry>>, Fail> {
        if !self.tracing() {
            return self.entry_scan(agg, c, d, t, n, fc, base, keys);
        }
        let groups: Vec<ColId> = keys.iter().map(|(g, _)| *g).collect();
        self.trace_begin(trace::Kind::Aggregate(agg), t, &[c], &groups, &base);
        let r = self.entry_scan(agg, c, d, t, n, fc, base, keys);
        let returned = match &r {
            Ok(Some(e)) => Some(e.cards.iter().fold(1usize, |a, k| a.saturating_mul((*k).max(1)))),
            _ => None,
        };
        self.trace_end(matches!(r, Ok(Some(_))), returned);
        r
    }

    #[allow(clippy::too_many_arguments)]
    fn entry_scan(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        t: TabId,
        n: usize,
        fc: &FCtx,
        base: Vec<Filter>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Arc<Entry>>, Fail> {
        let mut fps = Vec::with_capacity(base.len());
        for f in &base {
            fps.push(self.filter_fp(f)?);
        }
        let mut sorted = fps.clone();
        sorted.sort_unstable();
        let key = EntryKey {
            agg,
            col: c,
            groups: keys.iter().map(|(g, _)| *g).collect(),
            base: sorted,
            rels: rel_key(fc),
            wanted: self.wanted_fps(keys),
            terms: Vec::new(),
        };
        let base_fc = FCtx {
            filters: base,
            rels: fc.rels.clone(),
            applied: fc.applied,
            memo: Default::default(),
        };
        self.cached_entry(key, |eng| {
            if let Some(e) = eng.refold((agg, c), (t, n), &base_fc, &fps, keys)? {
                eng.trace_cache(trace::Cache::Derived);
                return Ok(Some(e));
            }
            eng.compute(agg, c, d, t, n, &base_fc, keys)
        })
    }

    /// The entry of `key`: kept, folded from a finer one, or computed by `make` and kept.
    fn cached_entry(
        &mut self,
        key: EntryKey,
        make: impl FnOnce(&mut Self) -> Result<Option<Entry>, Fail>,
    ) -> Result<Option<Arc<Entry>>, Fail> {
        if let Some(e) = self.store_mut()?.entries.get(&key) {
            let e = Arc::clone(e);
            self.trace_cache(trace::Cache::Hit);
            return Ok(Some(e));
        }
        // a cached scan of the same aggregation under the same filters grouped by more columns:
        // its groups folded together (subtotals, totals beside a grouping)
        if let Some(e) = self.fold_from_finer(&key) {
            self.trace_cache(trace::Cache::Derived);
            let e = Arc::new(e);
            let bytes = entry_bytes(&e);
            self.keep_charge(&|| "a grouped scan's result".into(), bytes)?;
            let store = self.store_mut()?;
            store.bytes = store.bytes.saturating_add(bytes);
            store.entries.insert(key, Arc::clone(&e));
            return Ok(Some(e));
        }
        self.trace_cache(trace::Cache::Miss);
        let Some(e) = make(self)? else {
            if !key.terms.is_empty() {
                let refused = &mut self.store_mut()?.refused;
                if refused.len() >= MAX_REFUSED {
                    refused.clear();
                }
                refused.insert(key);
            }
            return Ok(None);
        };
        let e = Arc::new(e);
        let bytes = entry_bytes(&e);
        // counted with the query until it ends (then with what the session keeps)
        self.keep_charge(&|| "a grouped scan's result".into(), bytes)?;
        let store = self.store_mut()?;
        if store.bytes.saturating_add(bytes) > store.cap() {
            store.entries.clear();
            store.bytes = 0;
        }
        store.bytes = store.bytes.saturating_add(bytes);
        store.entries.insert(key, Arc::clone(&e));
        Ok(Some(e))
    }

    /// The entry of `key` from a cached entry of the same aggregation, column, base and overrides
    /// grouped by a superset of its columns, its groups folded (exact aggregations only: not the
    /// compensated sums of doubles, whose result would depend on the order).
    fn fold_from_finer(&mut self, key: &EntryKey) -> Option<Entry> {
        let store = self.store.as_ref()?;
        let (fine_key, fine) = store
            .entries
            .iter()
            .filter(|(k, _)| {
                k.agg == key.agg
                    && k.col == key.col
                    && k.terms == key.terms
                    && k.base == key.base
                    && k.rels == key.rels
                    && k.groups.len() > key.groups.len()
                    && key.groups.iter().zip(&key.wanted).all(|(g, w)| {
                        // the same groups of the columns kept (a column folded away may have been
                        // grouped by the codes asked for: its groups hold every row together)
                        k.groups
                            .iter()
                            .position(|x| x == g)
                            .is_some_and(|p| k.wanted.get(p) == Some(w))
                    })
            })
            .min_by_key(|(_, e)| e.cards.iter().product::<usize>())?;
        let pos: Vec<usize> = key
            .groups
            .iter()
            .filter_map(|g| fine_key.groups.iter().position(|x| x == g))
            .collect();
        let cards: Vec<usize> = pos.iter().filter_map(|p| fine.cards.get(*p).copied()).collect();
        let fine_n: usize = fine.cards.iter().map(|c| (*c).max(1)).product();
        let coarse_n: usize = cards.iter().map(|c| (*c).max(1)).product();
        // the coarse group of each fine group
        let mut map = Vec::with_capacity(fine_n);
        let mut codes = vec![0usize; fine.cards.len()];
        for _ in 0..fine_n {
            let mut g = 0usize;
            for p in &pos {
                let c = codes.get(*p).copied().unwrap_or(0);
                let card = fine.cards.get(*p).copied().unwrap_or(1).max(1);
                g = g * card + c;
            }
            map.push(g);
            // next fine combination (the last column varies fastest)
            for i in (0..codes.len()).rev() {
                let card = fine.cards.get(i).copied().unwrap_or(1).max(1);
                if let Some(c) = codes.get_mut(i) {
                    *c += 1;
                    if *c < card {
                        break;
                    }
                    *c = 0;
                }
            }
        }
        coarsen(&fine.acc, &map, coarse_n).map(|acc| Entry { cards, acc })
    }

    /// Bytes per group of the state of `agg` over a column of `card` codes.
    fn group_bytes(agg: Agg, card: usize) -> usize {
        match agg {
            // a bitmap per group up to `MAX_DENSE_DISTINCT_BYTES`, else sorted lists whose size
            // follows the rows, not the groups
            Agg::Distinct | Agg::DistinctNoBlank => card.div_ceil(8).clamp(1, 16),
            // (a histogram up to `MAX_HISTOGRAM`, else lists too)
            Agg::Median | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP => {
                card.saturating_mul(8).clamp(1, 64)
            }
            _ => 24,
        }
    }

    /// Bytes read to fold one group of `agg` over a column of `card` codes, beyond a few numbers:
    /// its bitmap of values, or its count of each.
    fn fold_bytes(agg: Agg, card: usize) -> usize {
        match agg {
            Agg::Distinct | Agg::DistinctNoBlank => card.div_ceil(8),
            Agg::Median | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP => card.saturating_mul(8),
            _ => 0,
        }
    }

    /// `e` as one aggregation that only its filter context decides: `AGG(T[c])`,
    /// `COUNTROWS(T)`, or a measure whose expression is one of those (the model has no
    /// calculation group, which could change a measure's expression).
    pub(super) fn direct_agg(&mut self, e: &Expr, env: &Env, depth: usize) -> Option<(Agg, ColId)> {
        if self.store.is_none() || !self.groups.is_empty() || depth > 16 {
            return None;
        }
        match e {
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if up == "COUNTROWS" {
                    let Some(Expr::Name { name, .. }) = args.first().and_then(Option::as_ref) else {
                        return None;
                    };
                    if args.len() != 1 || env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                        return None;
                    }
                    let t = self.table_id(name)?;
                    let c = self.value_cols(t).first().copied()?;
                    return self.col(c).is_ok().then_some((Agg::CountRows, c));
                }
                let agg = agg_function(&up, args.len())?;
                let [
                    Some(
                        col @ Expr::Column {
                            table: Some(t),
                            name,
                            variation: None,
                            ..
                        },
                    ),
                ] = args.as_slice()
                else {
                    return None;
                };
                let c = self.col_id(t, name)?;
                let _ = col;
                Some((agg, c))
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let def = self.measure_def(table.as_deref(), name)?;
                let body = def.expr.as_ref()?;
                self.direct_agg(body, &Env::new(), depth.saturating_add(1))
            }
            _ => None,
        }
    }

    /// `agg(c)` for each combination of codes of `groups` (columns of `combos`), each in `fc`
    /// plus one filter per grouping column: one grouped scan. `None`: the cells are evaluated one
    /// by one.
    pub(super) fn vector_agg(
        &mut self,
        agg: Agg,
        c: ColId,
        fc: &FCtx,
        groups: &[ColId],
        combos: &Combos,
    ) -> Result<Option<Vec<V>>, Fail> {
        self.vector_rows(agg, c, fc, groups, combos.len(), |i, pos, out| {
            let Some(combo) = combos.get(i) else {
                return false;
            };
            for (o, p) in out.iter_mut().zip(pos) {
                match combo.get(*p) {
                    Some(x) => *o = *x,
                    None => return false,
                }
            }
            true
        })
    }

    /// Fills the cache with the sums (and averages) of several compressed columns of one table
    /// over the same filters and grouping, computed in one pass, before the items read them one
    /// by one ([`Engine::vector_agg`]).
    pub(super) fn prefetch_sums(
        &mut self,
        aggs: &[(Agg, ColId)],
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<(), Fail> {
        if !self.tracing() {
            return self.prefetch_sums_scan(aggs, fc, groups);
        }
        let Some(t) = aggs.first().map(|(_, c)| self.col_table(*c)).transpose()? else {
            return Ok(());
        };
        let cols: Vec<ColId> = aggs.iter().map(|(_, c)| *c).collect();
        self.trace_begin(trace::Kind::Sums, t, &cols, groups, &fc.filters);
        let r = self.prefetch_sums_scan(aggs, fc, groups);
        // listed only when it read something: most calls find nothing to share
        self.trace_end_if_worked(r.is_ok());
        r
    }

    fn prefetch_sums_scan(&mut self, aggs: &[(Agg, ColId)], fc: &FCtx, groups: &[ColId]) -> Result<(), Fail> {
        let wanted: Vec<(Agg, ColId)> = aggs
            .iter()
            .copied()
            .filter(|(a, _)| matches!(a, Agg::Sum | Agg::Avg))
            .collect();
        let Some((_, first)) = wanted.first().copied() else {
            return Ok(());
        };
        let t = self.col_table(first)?;
        if wanted.len() < 2 || wanted.iter().any(|(_, c)| self.col_table(*c).ok() != Some(t)) {
            return Ok(());
        }
        let n = self.rows(t)?;
        let reach = self.reach(fc, t)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::new();
        for g in groups {
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let Some(l) = self.group_lut(fc, t, *g)? else {
                return Ok(());
            };
            keys.push((*g, l));
        }
        let groups_n = keys
            .iter()
            .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)));
        if groups_n.is_none_or(|g| g > (1 << 16)) {
            return Ok(());
        }
        let base: Vec<Filter> = fc
            .filters
            .iter()
            .filter(|f| reach.get(f.table).copied().unwrap_or(true))
            .cloned()
            .collect();
        let mut fps = Vec::with_capacity(base.len());
        for f in &base {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        // the columns to sum: compressed, Currency or whole numbers, read by id
        struct Col {
            agg: Agg,
            c: ColId,
            d: Arc<ColData>,
            cur: bool,
            affine: Option<(i64, i64)>,
            table: Option<(Vec<i64>, Vec<bool>)>,
        }
        let mut cols: Vec<Col> = Vec::new();
        for (agg, c) in wanted {
            let key = EntryKey {
                agg,
                col: c,
                groups: keys.iter().map(|(g, _)| *g).collect(),
                base: fps.clone(),
                rels: rel_key(fc),
                wanted: vec![0; keys.len()],
                terms: Vec::new(),
            };
            if self.store_mut()?.entries.contains_key(&key) {
                continue;
            }
            let d = self.col(c)?;
            let cur = d.kinds().0;
            let per_code = if cur {
                self.cur_codes(&d)
            } else {
                self.int_codes(c, &d)?
            };
            let Some(per_code) = per_code else {
                continue;
            };
            let Some(packed) = d.codes.col_packed() else {
                continue;
            };
            let affine = d.codes.affine().map(|(_, a, b)| (a, b));
            let table = if affine.is_some() {
                None
            } else if packed.lut().len() <= (1 << 20) {
                let mut values = Vec::with_capacity(packed.lut().len());
                let mut valid = Vec::with_capacity(packed.lut().len());
                for code in packed.lut() {
                    let v = per_code.get(*code as usize).copied().flatten();
                    values.push(v.unwrap_or(0));
                    valid.push(v.is_some());
                }
                Some((values, valid))
            } else {
                continue;
            };
            cols.push(Col {
                agg,
                c,
                d: Arc::clone(&d),
                cur,
                affine,
                table,
            });
        }
        if cols.len() < 2 {
            return Ok(());
        }
        let base_fc = FCtx {
            filters: base,
            rels: fc.rels.clone(),
            applied: fc.applied,
            memo: Default::default(),
        };
        let p = self.pred(&base_fc, t)?.unwrap_or_else(|| PredSet::all(n));
        // an aggregation covers these sums: each is read from it (`Engine::compute_with`)
        if let Some(first) = cols.first()
            && self
                .agg_entry(first.agg, first.c, &first.d, n, Some(&p), &keys)?
                .is_some()
        {
            self.trace_cache(trace::Cache::Aggregation);
            return Ok(());
        }
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in &keys {
            datas.push(self.col(l.col)?);
        }
        self.tick(n)?;
        self.trace_scanned(n);
        let results = {
            let parts: Vec<scan::KeyPart<'_>> = keys
                .iter()
                .zip(&datas)
                .map(|((_, l), dd)| scan::KeyPart {
                    codes: dd.codes.col(),
                    lut: l.map.as_deref(),
                    card: l.card,
                })
                .collect();
            let Some(key) = scan::Key::new(parts) else {
                return Ok(());
            };
            let sel = p.selection();
            let mut spec: Vec<(&scan::Packed, scan::IdValues<'_>)> = Vec::new();
            for col in &cols {
                let Some(packed) = col.d.codes.col_packed() else {
                    return Ok(());
                };
                let vals = match (&col.affine, &col.table) {
                    (Some(_), _) => scan::IdValues::Affine {
                        first: bicraft_vertipaq::FIRST_DATA_ID,
                    },
                    (None, Some((values, valid))) => scan::IdValues::Table { values, valid },
                    (None, None) => return Ok(()),
                };
                spec.push((packed, vals));
            }
            let (g, ns) = (key.groups(), spec.len());
            self.trace_returned(g);
            let (threads, _sinks) = self.scan_threads(n, g.saturating_mul(24 * ns), &move || {
                format!("the grouped sums of {ns} columns ({g} groups)")
            })?;
            match scan::sum_by_id_multi(&sel, &key, &spec, threads) {
                Some(r) => r,
                None => return internal(),
            }
        };
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        for (col, (sums, counts)) in cols.iter().zip(results) {
            let sums: Vec<i128> = match col.affine {
                Some((a, b)) => sums
                    .iter()
                    .zip(&counts)
                    .map(|(s, n)| {
                        i128::from(a)
                            .saturating_mul(i128::from(*n))
                            .saturating_add(i128::from(b).saturating_mul(*s))
                    })
                    .collect(),
                None => sums,
            };
            let acc = if col.cur {
                Acc::Cur { sums, counts }
            } else {
                Acc::Int { sums, counts }
            };
            let e = Arc::new(Entry {
                cards: cards.clone(),
                acc,
            });
            let key = EntryKey {
                agg: col.agg,
                col: col.c,
                groups: keys.iter().map(|(g, _)| *g).collect(),
                base: fps.clone(),
                rels: rel_key(fc),
                wanted: vec![0; keys.len()],
                terms: Vec::new(),
            };
            let bytes = entry_bytes(&e);
            self.keep_charge(&|| "a grouped scan's result".into(), bytes)?;
            let store = self.store_mut()?;
            if store.bytes.saturating_add(bytes) > store.cap() {
                store.entries.clear();
                store.bytes = 0;
            }
            store.bytes = store.bytes.saturating_add(bytes);
            store.entries.insert(key, e);
        }
        Ok(())
    }

    /// `agg(c)` for `count` rows whose codes of `groups` (by position in `groups`) `codes_at`
    /// writes (`false`: a value a column does not hold, nothing visible).
    fn vector_rows(
        &mut self,
        agg: Agg,
        c: ColId,
        fc: &FCtx,
        groups: &[ColId],
        count: usize,
        codes_at: impl Fn(usize, &[usize], &mut [u32]) -> bool,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Some(plan) = self.vector_plan(agg, c, fc, groups)? else {
            return Ok(None);
        };
        self.vector_fill(&plan, count, codes_at).map(Some)
    }

    /// The grouped scan of `agg(c)` by `groups` in `fc` that [`Engine::vector_rows`] reads its
    /// values from (`None`: the cells are evaluated one by one). Held, it is read again without
    /// looking it up (the storage cache may drop it meanwhile).
    pub(super) fn vector_plan(
        &mut self,
        agg: Agg,
        c: ColId,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<VecPlan>, Fail> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        let d = self.col(c)?;
        let reach = self.reach(fc, t)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::new();
        let mut pos = Vec::new();
        for (gi, g) in groups.iter().enumerate() {
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let Some(l) = self.group_lut(fc, t, *g)? else {
                return Ok(None);
            };
            keys.push((*g, l));
            pos.push(gi);
        }
        let groups_n = keys
            .iter()
            .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)));
        match groups_n {
            Some(g)
                if g <= scan::MAX_GROUPS
                    && g.saturating_mul(Self::group_bytes(agg, d.values.len())) <= MAX_ENTRY_BYTES => {}
            _ => return Ok(None),
        }
        let base: Vec<Filter> = fc
            .filters
            .iter()
            .filter(|f| reach.get(f.table).copied().unwrap_or(true))
            .cloned()
            .collect();
        let Some(entry) = self.entry(agg, c, &d, t, n, fc, base, &keys)? else {
            return Ok(None);
        };
        Ok(Some(VecPlan {
            agg,
            c,
            d,
            entry,
            pos,
        }))
    }

    /// The values of `plan` for `count` rows (see [`Engine::vector_rows`]).
    pub(super) fn vector_fill(
        &mut self,
        plan: &VecPlan,
        count: usize,
        codes_at: impl Fn(usize, &[usize], &mut [u32]) -> bool,
    ) -> Result<Vec<V>, Fail> {
        self.tick(count)?;
        let mut out = Vec::with_capacity(count);
        let mut codes = vec![0u32; plan.pos.len()];
        for i in 0..count {
            let g = if codes_at(i, &plan.pos, &mut codes) {
                plan.entry.group(&codes)
            } else {
                None
            };
            out.push(match g {
                None => V::Blank,
                Some(g) => self.value_of(plan.agg, plan.c, &plan.d, &plan.entry, g)?,
            });
        }
        Ok(out)
    }

    /// The value of group `g` of `plan` (`None`: blank), as [`Engine::vector_fill`] gives it.
    pub(super) fn plan_value(&mut self, plan: &VecPlan, g: Option<usize>) -> Result<V, Fail> {
        match g {
            None => Ok(V::Blank),
            Some(g) => self.value_of(plan.agg, plan.c, &plan.d, &plan.entry, g),
        }
    }

    /// [`Engine::vector_plan`] without its scan: what [`Engine::range_entry`] needs to compute it
    /// a range of groups at a time. `None` where `vector_plan` gives `None` (the shape is not one
    /// grouped scan).
    pub(super) fn range_plan(
        &mut self,
        agg: Agg,
        c: ColId,
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<Option<RangePlan>, Fail> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        let d = self.col(c)?;
        let reach = self.reach(fc, t)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::new();
        let mut pos = Vec::new();
        for (gi, g) in groups.iter().enumerate() {
            if !reach.get(self.col_table(*g)?).copied().unwrap_or(true) {
                continue;
            }
            let Some(l) = self.group_lut(fc, t, *g)? else {
                return Ok(None);
            };
            keys.push((*g, l));
            pos.push(gi);
        }
        let group_bytes = Self::group_bytes(agg, d.values.len());
        let groups_n = keys
            .iter()
            .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)));
        match groups_n {
            Some(g) if g <= scan::MAX_GROUPS && g.saturating_mul(group_bytes) <= MAX_ENTRY_BYTES => {}
            _ => return Ok(None),
        }
        let base: Vec<Filter> = fc
            .filters
            .iter()
            .filter(|f| reach.get(f.table).copied().unwrap_or(true))
            .cloned()
            .collect();
        let base_fc = FCtx {
            filters: base,
            rels: fc.rels.clone(),
            applied: fc.applied,
            memo: Default::default(),
        };
        let p = self.pred(&base_fc, t)?.unwrap_or_else(|| PredSet::all(n));
        let cards = keys.iter().map(|(_, l)| l.card).collect();
        Ok(Some(RangePlan {
            agg,
            c,
            d,
            n,
            p,
            keys,
            pos,
            cards,
            group_bytes,
        }))
    }

    /// The states of the groups `lo..lo + len` of `plan` (one grouped scan restricted to them),
    /// reserved while they are held. `None`: the reference path would run.
    pub(super) fn range_entry(
        &mut self,
        plan: &RangePlan,
        lo: usize,
        len: usize,
    ) -> Result<Option<RangeEntry>, Fail> {
        let Some(entry) = self.scan_entry_in(
            plan.agg,
            plan.c,
            &plan.d,
            plan.n,
            &plan.p,
            &plan.keys,
            Some((lo, len)),
        )?
        else {
            return Ok(None);
        };
        let held = len.min(plan.groups().saturating_sub(lo));
        let bytes = entry_bytes(&entry);
        let charge = self.charge_bytes(
            &move || {
                format!(
                    "the states of the groups {lo} to {} of a grouping",
                    lo.saturating_add(held)
                )
            },
            bytes,
        )?;
        Ok(Some(RangeEntry {
            entry,
            lo,
            len: held,
            _charge: charge,
        }))
    }

    /// The value of group `g` (numbered as the whole scan numbers it) from the states of its
    /// range; blank outside the range.
    pub(super) fn range_value(&mut self, plan: &RangePlan, e: &RangeEntry, g: usize) -> Result<V, Fail> {
        match g.checked_sub(e.lo).filter(|x| *x < e.len) {
            Some(x) => self.value_of(plan.agg, plan.c, &plan.d, &e.entry, x),
            None => Ok(V::Blank),
        }
    }

    /// `body` for each row of `t`: a column added to `t`, or a measure (context transition) that
    /// is one aggregation ([`Engine::direct_agg`]) or made of one ([`Engine::each_composed`])
    /// over a table of values of model columns: the rows' filters replace those of `s` on the
    /// same columns, then one grouped scan.
    pub(super) fn each_direct(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Option<Vec<V>>, Fail> {
        if self.store.is_none() {
            return Ok(None);
        }
        if let Some(v) = self.added_values(t, body) {
            self.tick(v.len())?;
            return Ok(Some(v.as_ref().clone()));
        }
        let Some(cols) = self.direct_rows(t, s)? else {
            return match t {
                Tab::Rows { .. } => self.each_cells(t, body, s),
                Tab::Tuples { .. } => Ok(None),
            };
        };
        if let Expr::Column { table, name, .. } = body
            && self.measure_def(table.as_deref(), name).is_some()
            && let Some((agg, c)) = self.direct_agg(body, s.env, 0)
        {
            return self.each_agg(t, &cols, agg, c, s);
        }
        match self.each_composed(t, &cols, body, s, 0)? {
            Some(v) => Ok(Some(v)),
            None => self.each_cells(t, body, s),
        }
    }

    /// [`Engine::each_direct`] for the items of `ADDCOLUMNS` or the keys of `TOPN`: the values of each, `None`
    /// unless every one has them.
    pub(super) fn each_direct_items(
        &mut self,
        t: &Tab,
        items: &[&Expr],
        s: &Scope,
    ) -> Result<Option<Vec<Vec<V>>>, Fail> {
        if items.is_empty() || self.store.is_none() {
            return Ok(None);
        }
        let mut cols_out: Vec<Vec<V>> = Vec::with_capacity(items.len());
        for e in items {
            match self.each_direct(t, e, s)? {
                Some(v) => cols_out.push(v),
                None => return Ok(None),
            }
        }
        Ok(Some(cols_out))
    }

    /// The lineage columns of a table of values iterated with context transition from `s`, when
    /// the storage engine can take it: no outer row context, no calculation group, each from a
    /// distinct model column (the columns an iterator added filter nothing).
    fn direct_rows(&mut self, t: &Tab, s: &Scope) -> Result<Option<Vec<ColId>>, Fail> {
        if self.store.is_none() || !self.groups.is_empty() || !s.rc.is_empty() {
            return Ok(None);
        }
        let Tab::Tuples { cols, .. } = t else {
            return Ok(None);
        };
        let mut lin = Vec::with_capacity(cols.len());
        for c in cols.iter() {
            match c.lin {
                Some(l) if !lin.contains(&l) => lin.push(l),
                Some(_) => return Ok(None),
                None => {}
            }
        }
        Ok((!lin.is_empty()).then_some(lin))
    }

    /// For the context transition over the values of `k`, a column with one row per value (a
    /// key), drops the filters of `fc` on `k`'s table when every iterated value's row passes them:
    /// each row's context then selects that one row of the table with or without them (and so
    /// filters what it relates to the same way), so the values are the same, and one grouped scan
    /// serves every cell of a grouping by another column of that table
    /// (`SUMMARIZECOLUMNS(Client[Segment], "m", AVERAGEX(VALUES(Client[ClientKey]), [CA]))`).
    fn drop_implied_filters(&mut self, t: &Tab, k: ColId, fc: &mut FCtx) -> Result<(), Fail> {
        let dt = self.col_table(k)?;
        if !fc.filters.iter().any(|f| f.table == dt) {
            return Ok(());
        }
        let Some(codes) = self.tuple_codes(t, k)? else {
            return Ok(());
        };
        if codes.contains(&0) {
            return Ok(());
        }
        // one row per value: as many codes as rows and no blank
        let d = self.col(k)?;
        let n = self.rows(dt)?;
        if d.values.len() != n.saturating_add(1) || self.blank_code_kept(&d)? {
            return Ok(());
        }
        let own = FCtx {
            filters: fc.filters.iter().filter(|f| f.table == dt).cloned().collect(),
            ..FCtx::default()
        };
        let visible = self.values_codes(&own, k, false)?;
        let mut seen = vec![false; d.values.len()];
        for v in &visible {
            if let Some(x) = seen.get_mut(*v as usize) {
                *x = true;
            }
        }
        self.tick(codes.len())?;
        if codes
            .iter()
            .all(|c| seen.get(*c as usize).copied().unwrap_or(false))
        {
            fc.filters.retain(|f| f.table != dt);
        }
        Ok(())
    }

    pub(super) fn each_agg(
        &mut self,
        t: &Tab,
        cols: &[ColId],
        agg: Agg,
        c: ColId,
        s: &Scope,
    ) -> Result<Option<Vec<V>>, Fail> {
        let Tab::Tuples { cols: held, rows, .. } = t else {
            return Ok(None);
        };
        // the context of every row: the filters of `s` without those on the iterated columns
        // (as the context transition removes them), then one filter per column
        let set: std::collections::HashSet<ColId> = cols.iter().copied().collect();
        let mut fc = s.fc.child();
        self.remove_cols(&mut fc.filters, &set)?;
        if let [k] = cols {
            self.drop_implied_filters(t, *k, &mut fc)?;
        }
        let (fps, rels) = self.context_fps(&fc)?;
        let memo = (rows.address(), cols.to_vec(), (agg as usize) << 32 ^ c, fps, rels);
        if let Some((_, v)) = self.store_mut()?.each.get(&memo) {
            let v = Arc::clone(v);
            self.tick(v.len())?;
            return Ok(Some(v.as_ref().clone()));
        }
        let mut codes: Vec<RowCodes> = Vec::with_capacity(cols.len());
        for col in cols {
            codes.push(match self.tuple_codes(t, *col)? {
                Some(known) => RowCodes::Known(known),
                None => {
                    let at = held.iter().position(|x| x.lin == Some(*col)).unwrap_or(0);
                    let mut found = Vec::with_capacity(rows.len());
                    for r in rows.iter() {
                        found.push(self.code_of(*col, r.get(at).unwrap_or(&V::Blank))?);
                    }
                    RowCodes::Found(found)
                }
            });
        }
        let out = self.vector_rows(agg, c, &fc, cols, rows.len(), |i, pos, out| {
            for (o, p) in out.iter_mut().zip(pos) {
                match codes.get(*p).and_then(|k| k.of(i)) {
                    Some(x) => *o = x,
                    None => return false,
                }
            }
            true
        })?;
        if let Some(v) = &out {
            let store = self.store_mut()?;
            if store.each.len() > 4096 {
                store.each.clear();
            }
            store.each.insert(memo, (t.clone(), Arc::new(v.clone())));
        }
        Ok(out)
    }

    /// What tells a filter context from another in the caches: its filters' fingerprints, in
    /// order, and its relationship overrides.
    pub(super) fn context_fps(&mut self, fc: &FCtx) -> Result<(Vec<u64>, RelKey), Fail> {
        let mut fps = Vec::with_capacity(fc.filters.len());
        for f in &fc.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        Ok((fps, rel_key(fc)))
    }

    /// `ALL(cols)` (columns of one table) by one parallel scan, kept for the evaluation (the same
    /// table value each time, which the caches above key on). `None`: the reference path.
    pub(super) fn all_tuples_storage(&mut self, cols: &[ColId]) -> Result<Option<Tab>, Fail> {
        if !self.tracing() {
            return self.all_tuples_cached(cols);
        }
        let Some(t) = cols.first().map(|c| self.col_table(*c)).transpose()? else {
            return self.all_tuples_cached(cols);
        };
        self.trace_begin(trace::Kind::All, t, &[], cols, &[]);
        let r = self.all_tuples_cached(cols);
        let returned = match &r {
            Ok(Some(Tab::Tuples { rows, .. })) => Some(rows.len()),
            _ => None,
        };
        self.trace_end(matches!(r, Ok(Some(_))), returned);
        r
    }

    fn all_tuples_cached(&mut self, cols: &[ColId]) -> Result<Option<Tab>, Fail> {
        if self.store.is_none() {
            return Ok(None);
        }
        // a hidden blank row is listed in filter arguments only: not kept by columns
        for c in cols {
            if self.hides_blank(self.col_table(*c)?) {
                return Ok(None);
            }
        }
        if let Some(t) = self.store_mut()?.all_tabs.get(cols) {
            let t = t.clone();
            self.trace_cache(trace::Cache::Hit);
            return Ok(Some(t));
        }
        if let Some(codes) = self.store_mut()?.all.get(cols).cloned() {
            self.trace_cache(trace::Cache::Hit);
            return self.all_tab(cols, codes).map(Some);
        }
        let Some(first) = cols.first().copied() else {
            return Ok(None);
        };
        let t = self.col_table(first)?;
        for c in cols {
            if self.col_table(*c)? != t {
                return Ok(None);
            }
        }
        self.trace_cache(trace::Cache::Miss);
        let Some(keys) = self.combos_storage(&FCtx::default(), t, cols)? else {
            return Ok(None);
        };
        let code = |i: usize| move |k: &[u32]| k.get(i).copied().unwrap_or(0);
        let codes: Vec<Arc<Vec<u32>>> = (0..cols.len())
            .map(|i| Arc::new(keys.iter().map(code(i)).collect()))
            .collect();
        self.store_mut()?.all.insert(cols.to_vec(), codes.clone());
        self.all_tab(cols, codes).map(Some)
    }

    /// The table of `ALL(cols)` whose rows are `codes`, the same one for the whole evaluation.
    fn all_tab(&mut self, cols: &[ColId], codes: Vec<Arc<Vec<u32>>>) -> Result<Tab, Fail> {
        let mut held = Vec::with_capacity(cols.len());
        for (c, codes) in cols.iter().zip(codes) {
            held.push(Held::Codes {
                col: *c,
                data: self.col(*c)?,
                codes,
            });
        }
        let tab = Tab::Tuples {
            cols: Arc::new(cols.iter().map(|c| super::TCol::of(*c)).collect()),
            rows: Tuples::of_cols(held),
            levels: None,
        };
        self.store_mut()?.all_tabs.insert(cols.to_vec(), tab.clone());
        Ok(tab)
    }

    /// The columns of `t` an expression reads in a row context of `t` (for `RELATED`, the column
    /// of `t` the relationship starts from), when it reads nothing else: literals, scalar
    /// variables, columns of `t`, `RELATED`, operators and pure scalar functions. `false`:
    /// something else (a measure, an aggregation, a table…).
    pub(super) fn row_deps(
        &mut self,
        fc: &FCtx,
        e: &Expr,
        t: TabId,
        env: &Env,
        out: &mut Vec<ColId>,
        depth: usize,
    ) -> Result<bool, Fail> {
        if depth > 64 {
            return Ok(false);
        }
        // a part of the running `FILTER` condition that reads no row
        if self.is_part(e, fc, env) {
            return Ok(true);
        }
        let d = depth.saturating_add(1);
        Ok(match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                matches!(
                    env.iter().rev().find(|(n, _)| *n == lower),
                    Some((_, super::Bind::S(_) | super::Bind::C(_)))
                )
            }
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                if self.measure_def(table.as_deref(), name).is_some() {
                    return Ok(false);
                }
                let c = match table {
                    Some(tn) => self.col_id(tn, name),
                    None => self.tabs.get(t).and_then(|info| {
                        info.cols.iter().copied().find(|c| {
                            self.cols
                                .get(*c)
                                .is_some_and(|i| i.name.eq_ignore_ascii_case(name))
                        })
                    }),
                };
                match c {
                    Some(c) if self.col_table(c)? == t => {
                        if !out.contains(&c) {
                            out.push(c);
                        }
                        true
                    }
                    _ => false,
                }
            }
            Expr::Unary { operand, .. } => self.row_deps(fc, operand, t, env, out, d)?,
            Expr::Binary { op, lhs, rhs, .. } => {
                !op.eq_ignore_ascii_case("IN")
                    && self.row_deps(fc, lhs, t, env, out, d)?
                    && self.row_deps(fc, rhs, t, env, out, d)?
            }
            Expr::Chain { operands, .. } => {
                for x in operands {
                    if !self.row_deps(fc, x, t, env, out, d)? {
                        return Ok(false);
                    }
                }
                true
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if up == "RELATED" {
                    let [
                        Some(Expr::Column {
                            table: Some(tn),
                            name,
                            variation: None,
                            ..
                        }),
                    ] = args.as_slice()
                    else {
                        return Ok(false);
                    };
                    let Some(target) = self.col_id(tn, name).map(|c| self.col_table(c)).transpose()? else {
                        return Ok(false);
                    };
                    // the first hop of the many-to-one path from `t` to the column's table
                    let path = self.expanded_in(fc, t);
                    let Some(mut at) = path.iter().position(|(x, _)| *x == target) else {
                        return Ok(false);
                    };
                    let first = loop {
                        let Some((_, Some((r, from)))) = path.get(at) else {
                            return Ok(false);
                        };
                        if *from == t {
                            break *r;
                        }
                        match path.iter().position(|(x, _)| x == from) {
                            Some(p) => at = p,
                            None => return Ok(false),
                        }
                    };
                    let Some(rel) = self.rels.get(first) else {
                        return Ok(false);
                    };
                    if !out.contains(&rel.from) {
                        out.push(rel.from);
                    }
                    return Ok(true);
                }
                if !pure_function(&up, args.len()) {
                    return Ok(false);
                }
                for a in args.iter().flatten() {
                    if !self.row_deps(fc, a, t, env, out, d)? {
                        return Ok(false);
                    }
                }
                true
            }
            _ => false,
        })
    }

    /// The rows of a model table grouped by the codes of the columns `body` reads
    /// ([`Engine::row_deps`]): (row count, one row) per combination met, `body` evaluated in that
    /// row, plus the virtual blank row's value when listed. `None`: the reference path.
    #[allow(clippy::type_complexity)]
    fn tally_by_codes(
        &mut self,
        t: &Tab,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<(Vec<(V, u64)>, Option<V>)>, Fail> {
        let Tab::Rows {
            table,
            rows,
            ext: None,
        } = t
        else {
            return Ok(None);
        };
        if self.store.is_none() || rows.len() < 64 {
            return Ok(None);
        }
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, body, *table, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        let n = self.rows(*table)?;
        let datas = self.body_parts(s.fc, *table, body, s.env, &deps)?;
        let parts: Vec<scan::KeyPart<'_>> = datas
            .iter()
            .map(|(_, d, l)| scan::KeyPart {
                codes: d.codes.col(),
                lut: l.as_ref().and_then(|l| l.map.as_deref()),
                card: l.as_ref().map_or(d.values.len(), |l| l.card),
            })
            .collect();
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        let groups = key.groups();
        if groups > (1 << 22) {
            return Ok(None);
        }
        self.tick(rows.len())?;
        let real: Vec<u32>;
        let (list, blank): (&[u32], bool) = match rows.last() {
            Some(r) if *r as usize >= n => {
                real = rows.iter().copied().filter(|r| (*r as usize) < n).collect();
                (&real, true)
            }
            _ => (rows.as_slice(), false),
        };
        let (threads, _sinks) = self.scan_threads(list.len(), groups.saturating_mul(12), &move || {
            format!("a count of {groups} groups")
        })?;
        if self.tracing() {
            self.trace_begin(trace::Kind::Iterate, *table, &deps, &[], &s.fc.filters);
            self.trace_scanned(list.len());
        }
        let tally = scan::scan_list(list, &key, None, threads, || scan::Tally::new(groups));
        self.trace_tally(tally.as_ref());
        let Some(tally) = tally else {
            return internal();
        };
        drop(key);
        let mut reps: Vec<(u32, u64)> = tally
            .first
            .iter()
            .zip(&tally.counts)
            .filter(|(f, _)| **f != u32::MAX)
            .map(|(f, c)| (*f, *c))
            .collect();
        // in the order of their first row, as the reference meets them
        reps.sort_unstable();
        if blank {
            reps.push((u32::try_from(n).unwrap_or(u32::MAX), 1));
        }
        let rep_tab = Tab::rows_of(*table, reps.iter().map(|(r, _)| *r).collect());
        let vals = self.each_row(&rep_tab, body, s)?;
        let mut out: Vec<(V, u64)> = vals.into_iter().zip(reps.iter().map(|(_, c)| *c)).collect();
        let blank_val = if blank { out.pop().map(|(v, _)| v) } else { None };
        Ok(Some((out, blank_val)))
    }

    /// `SUMX` / `AVERAGEX` / `MINX` / `MAXX` / `COUNTX` / `COUNTAX` over the rows of a model table
    /// whose expression reads only some of its columns: once per combination of their codes,
    /// weighted by its rows (as `iterate_agg` over every row; `src`: the table's expression).
    /// `None`: the reference path.
    pub(super) fn iterate_by_codes(
        &mut self,
        f: &str,
        t: &Tab,
        src: &Expr,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        let Some((mut vals, blank)) = self.tally_by_codes(t, body, s)? else {
            return Ok(None);
        };
        if let Some(b) = blank {
            vals.push((b, 1));
        }
        self.weighted(f, vals, src, body).map(Some)
    }

    /// Whether expressions depend only on the filter context they are evaluated in, the model
    /// and its data (what a result kept by text needs): no clock, no random value, no user, no
    /// `ALLSELECTED` (which reads the context of an outer iteration), in them or in the
    /// measures they use.
    pub(super) fn pure_args(&mut self, args: &[Option<Expr>]) -> bool {
        let mut seen = std::collections::HashSet::new();
        args.iter().flatten().all(|e| self.pure_expr(e, 0, &mut seen))
    }

    /// [`Engine::pure_args`] of expressions given by reference.
    pub(super) fn pure_exprs(&mut self, es: &[&Expr]) -> bool {
        let mut seen = std::collections::HashSet::new();
        es.iter().all(|e| self.pure_expr(e, 0, &mut seen))
    }

    fn pure_expr(&mut self, e: &Expr, depth: usize, seen: &mut std::collections::HashSet<String>) -> bool {
        if depth > 200 {
            return false;
        }
        let d = depth + 1;
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Bool { .. } | Expr::Name { .. } => true,
            Expr::Column { table, name, .. } => {
                let key = format!("{}\u{0}{}", table.as_deref().unwrap_or(""), name.to_lowercase());
                if seen.contains(&key) {
                    return true;
                }
                match self.measure_def(table.as_deref(), name) {
                    Some(def) => {
                        seen.insert(key);
                        match &def.expr {
                            Some(body) => self.pure_expr(body, d, seen),
                            None => false,
                        }
                    }
                    None => true,
                }
            }
            Expr::Unary { operand, .. } => self.pure_expr(operand, d, seen),
            Expr::Binary { lhs, rhs, .. } => self.pure_expr(lhs, d, seen) && self.pure_expr(rhs, d, seen),
            Expr::Chain { operands, .. } => operands.iter().all(|x| self.pure_expr(x, d, seen)),
            Expr::Var { bindings, body, .. } => {
                bindings.iter().all(|b| self.pure_expr(&b.value, d, seen)) && self.pure_expr(body, d, seen)
            }
            Expr::TableCtor { rows, .. } => rows.iter().all(|r| self.pure_expr(r, d, seen)),
            Expr::Tuple { items, .. } => items.iter().all(|r| self.pure_expr(r, d, seen)),
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                let impure = matches!(
                    up.as_str(),
                    "TODAY"
                        | "NOW"
                        | "UTCNOW"
                        | "UTCTODAY"
                        | "ALLSELECTED"
                        | "RAND"
                        | "RANDBETWEEN"
                        | "USERNAME"
                        | "USERPRINCIPALNAME"
                        | "USEROBJECTID"
                        | "USERCULTURE"
                        | "CUSTOMDATA"
                        | "SELECTEDMEASURE"
                        | "SELECTEDMEASURENAME"
                        | "ISSELECTEDMEASURE"
                        | "SELECTEDMEASUREFORMATSTRING"
                );
                !impure && args.iter().flatten().all(|a| self.pure_expr(a, d, seen))
            }
        }
    }

    /// The cache key of a table function's result in the filter context of `s`: its text, the
    /// filters by content and the relationship overrides; `None` when variables are in scope.
    pub(super) fn table_cache_key(
        &mut self,
        f: &str,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<(String, Vec<u64>, RelKey)>, Fail> {
        if self.store.is_none() || !s.env.is_empty() || !s.rc.is_empty() || !self.groups.is_empty() {
            return Ok(None);
        }
        let mut fps = Vec::with_capacity(s.fc.filters.len());
        for flt in &s.fc.filters {
            fps.push(self.filter_fp(flt)?);
        }
        fps.sort_unstable();
        let m = self.cache_tag()?;
        Ok(Some((format!("{m}\u{0}{f}\u{0}{args:?}"), fps, rel_key(s.fc))))
    }

    /// The measures' fingerprint in the keys of results kept by text, marked while View as's
    /// hidden blank rows are listed (filter arguments), whose results differ.
    fn cache_tag(&mut self) -> Result<String, Fail> {
        let m = self.store_mut()?.measures;
        Ok(if self.show_hidden_blank {
            format!("{m}+hidden blank")
        } else {
            m.to_string()
        })
    }

    pub(super) fn cached_table(&mut self, k: &(String, Vec<u64>, RelKey)) -> Result<Option<Tab>, Fail> {
        let t = self.store_mut()?.tables.get(k).cloned();
        if let Some(t) = &t {
            self.tick(t.len())?;
        }
        Ok(t)
    }

    pub(super) fn keep_table(&mut self, k: (String, Vec<u64>, RelKey), t: &Tab) -> Result<(), Fail> {
        let cells = match t {
            Tab::Tuples { cols, rows, .. } => rows.len().saturating_mul(cols.len().max(1)),
            Tab::Rows { rows, .. } => rows.len(),
        };
        let store = self.store_mut()?;
        if store.table_cells.saturating_add(cells) > MAX_TABLE_CELLS {
            store.tables.clear();
            store.table_cells = 0;
        }
        if cells <= MAX_TABLE_CELLS {
            store.table_cells = store.table_cells.saturating_add(cells);
            store.tables.insert(k, t.clone());
        }
        Ok(())
    }

    /// `SUMX(T, body)` or `SUMX(FILTER(T, pred), body)` (and the other iterators) over a model
    /// table `T` whose `body` and `pred` read only some of its columns, `pred` at most one: the
    /// visible rows as a selection, `pred` once per code of its column (an allowed-code bitmap
    /// joined to the selection), `body` once per combination of its columns' codes weighted by
    /// its rows. Two scans, no list of rows. `None`: the general path.
    /// `COUNTROWS` of a grouping of one fact column by one aggregation of that table
    /// (`SUMMARIZECOLUMNS(t[g], "x", SUM(t[c]))`, or `COUNTROWS(t)`, possibly under
    /// `CALCULATETABLE`): the groups whose aggregation is not blank are the distinct values of
    /// `t[g]` over the visible rows (whose `t[c]` is not blank), counted without building them.
    pub(super) fn count_grouping(&mut self, e: &Expr, s: &Scope) -> Result<Option<V>, Fail> {
        if self.store.is_none() || !self.groups.is_empty() || !s.rc.is_empty() {
            return Ok(None);
        }
        // kept between queries as the iterators' results (text and filter context)
        let m = self.cache_tag()?;
        let key = if !s.env.is_empty() {
            None
        } else {
            let mut fps = Vec::with_capacity(s.fc.filters.len());
            for flt in &s.fc.filters {
                fps.push(self.filter_fp(flt)?);
            }
            fps.sort_unstable();
            Some((format!("{m}\u{0}COUNTROWS\u{0}{e:?}"), fps, rel_key(s.fc)))
        };
        if let Some(k) = &key
            && let Some(v) = self.store_mut()?.iters.get(k)
        {
            let v = v.clone();
            self.tick(1)?;
            return Ok(Some(v));
        }
        let v = self.count_grouping_scan(e, s)?;
        if let (Some(k), Some(v)) = (key, &v)
            && self.pure_exprs(&[e])
        {
            let store = self.store_mut()?;
            if store.iters.len() > 4096 {
                store.iters.clear();
            }
            store.iters.insert(k, v.clone());
        }
        Ok(v)
    }

    fn count_grouping_scan(&mut self, e: &Expr, s: &Scope) -> Result<Option<V>, Fail> {
        let Expr::Call { name, args, .. } = e else {
            return Ok(None);
        };
        if name.eq_ignore_ascii_case("CALCULATETABLE") {
            let Some(Some(inner)) = args.first() else {
                return Ok(None);
            };
            let fc = self.calc_ctx(args, s)?;
            let scope = Scope {
                fc: &fc,
                rc: &[],
                ..*s
            };
            return self.count_grouping_scan(inner, &scope);
        }
        if !name.eq_ignore_ascii_case("SUMMARIZECOLUMNS") {
            return Ok(None);
        }
        let [Some(g @ Expr::Column { .. }), Some(Expr::Str { .. }), Some(item)] = args.as_slice() else {
            return Ok(None);
        };
        let Ok(g) = self.col_arg(g, &[], "SUMMARIZECOLUMNS") else {
            return Ok(None);
        };
        let t = self.col_table(g)?;
        // the item, through measure references (expressions held by their definitions: column
        // references resolve by the expression's address)
        let mut def: Option<Rc<MeasureDef>> = None;
        for _ in 0..8 {
            let next = {
                let cur = match &def {
                    Some(d) => match d.expr.as_ref() {
                        Some(x) => x,
                        None => return Ok(None),
                    },
                    None => item,
                };
                match cur {
                    Expr::Column {
                        table,
                        name,
                        variation: None,
                        ..
                    } if table.as_deref().is_none_or(|tn| self.col_id(tn, name).is_none()) => {
                        Some((table.clone(), name.clone()))
                    }
                    _ => None,
                }
            };
            let Some((tn, mn)) = next else {
                break;
            };
            let Some(d) = self.measure_def(tn.as_deref(), &mn) else {
                break;
            };
            def = Some(d);
        }
        let item: &Expr = match &def {
            Some(d) => match d.expr.as_ref() {
                Some(x) => x,
                None => return Ok(None),
            },
            None => item,
        };
        let Expr::Call {
            name: f, args: fa, ..
        } = item
        else {
            return Ok(None);
        };
        let summed = match (f.to_ascii_uppercase().as_str(), fa.as_slice()) {
            ("SUM", [Some(c @ Expr::Column { .. })]) => {
                let Ok(c) = self.col_arg(c, &[], "SUM") else {
                    return Ok(None);
                };
                if self.col_table(c)? != t {
                    return Ok(None);
                }
                Some(c)
            }
            ("COUNTROWS", [Some(Expr::Name { name, .. })]) if self.table_id(name) == Some(t) => None,
            _ => return Ok(None),
        };
        let n = self.rows(t)?;
        let mut p = self.pred(s.fc, t)?.unwrap_or_else(|| PredSet::all(n));
        if let Some(c) = summed {
            let d = self.col(c)?;
            // numbers only (a sum of anything else fails as the reference does)
            if !d.values.iter().all(|v| {
                matches!(
                    v,
                    CellValue::Null | CellValue::Int(_) | CellValue::Decimal(_) | CellValue::Real(_)
                )
            }) {
                return Ok(None);
            }
            if self.has_blank_code(&d)? || d.values.iter().skip(1).any(|v| matches!(v, CellValue::Null)) {
                let keep: Vec<bool> = d.values.iter().map(|v| !matches!(v, CellValue::Null)).collect();
                p.codes.push((Arc::clone(&d), Arc::new(keep)));
            }
        }
        let dg = self.col(g)?;
        let Some(entry) = self.compute_with(Agg::Distinct, g, &dg, n, Some(p), &[])? else {
            return Ok(None);
        };
        self.value_of(Agg::Distinct, g, &dg, &entry, 0).map(Some)
    }

    /// The values `RANKX(ALL(...), body)` ranks among, sorted (and without repeats, for `DENSE`),
    /// kept between rows and queries: for a table of `ALL` over columns of one table, the
    /// context transition replaces the filters on those columns, so the filters on them are left
    /// out of the key unless a filter argument reads them ([`Engine::ranks_by_outer`]). `None`: not
    /// that form, or a value that does not sort (NaN).
    pub(super) fn rank_values(
        &mut self,
        args: &[Option<Expr>],
        s: &Scope,
    ) -> Result<Option<Arc<Ranked>>, Fail> {
        if self.store.is_none() || !s.rc.is_empty() || !s.env.is_empty() {
            return Ok(None);
        }
        let (Some(Some(src)), Some(Some(body))) = (args.first(), args.get(1)) else {
            return Ok(None);
        };
        let Some(cols) = self.all_columns(src) else {
            return Ok(None);
        };
        // a body that transitions the row context into filters (a measure, CALCULATE): without
        // it the filters on the ranked columns would still apply to each row
        let transitions = match body {
            Expr::Call { name, .. } => name.eq_ignore_ascii_case("CALCULATE"),
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                table.as_deref().is_none_or(|tn| self.col_id(tn, name).is_none())
                    && self.measure_def(table.as_deref(), name).is_some()
            }
            _ => false,
        };
        if !transitions {
            return Ok(None);
        }
        let outer = self.ranks_by_outer(body, s.env);
        let m = self.cache_tag()?;
        let mut fps = Vec::with_capacity(s.fc.filters.len());
        for f in &s.fc.filters {
            if !outer && !f.cols.is_empty() && f.cols.iter().all(|c| cols.contains(c)) {
                continue;
            }
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let key = (
            format!("{m}\u{0}RANKX\u{0}{src:?}\u{0}{body:?}"),
            fps,
            rel_key(s.fc),
        );
        if let Some(r) = self.store_mut()?.ranks.get(&key) {
            return Ok(Some(Arc::clone(r)));
        }
        let t = self.table(src, s)?;
        let vals = self.each(&t, body, s)?;
        let mut ys = Vec::with_capacity(vals.len());
        for v in &vals {
            let y = super::place_of(v)?;
            if y.0.is_nan() {
                return Ok(None);
            }
            ys.push(y);
        }
        let r = Arc::new(Ranked::new(ys));
        // kept only when the clock, the user or ALLSELECTED cannot change it
        if !self.pure_exprs(&[src, body]) {
            return Ok(Some(r));
        }
        let store = self.store_mut()?;
        if store.ranks.len() > 4096 {
            store.ranks.clear();
        }
        store.ranks.insert(key, Arc::clone(&r));
        Ok(Some(r))
    }

    pub(super) fn iterate_table(
        &mut self,
        f: &str,
        src: &Expr,
        body: &Expr,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        if self.store.is_none() {
            return Ok(None);
        }
        // kept between queries when no variable is in scope (the expressions' text and the
        // filter context decide the result)
        let m = self.cache_tag()?;
        let text = format!("{m}\u{0}{f}\u{0}{src:?}\u{0}{body:?}");
        let key = if !s.env.is_empty() {
            None
        } else {
            let mut fps = Vec::with_capacity(s.fc.filters.len());
            for flt in &s.fc.filters {
                fps.push(self.filter_fp(flt)?);
            }
            fps.sort_unstable();
            Some((text, fps, rel_key(s.fc)))
        };
        if let Some(k) = &key
            && let Some(v) = self.store_mut()?.iters.get(k)
        {
            let v = v.clone();
            self.tick(1)?;
            return Ok(Some(v));
        }
        let v = match self.iterate_table_scan(f, src, body, s)? {
            Some(v) => Some(v),
            None => self.iterate_blocks(f, src, body, s)?,
        };
        if let (Some(k), Some(v)) = (key, &v)
            && self.pure_exprs(&[src, body])
        {
            let store = self.store_mut()?;
            if store.iters.len() > 4096 {
                store.iters.clear();
            }
            store.iters.insert(k, v.clone());
        }
        Ok(v)
    }

    fn iterate_table_scan(&mut self, f: &str, src: &Expr, body: &Expr, s: &Scope) -> Result<Option<V>, Fail> {
        if self.store.is_none() {
            return Ok(None);
        }
        let (name, pred) = match src {
            Expr::Name { name, .. } => (name, None),
            Expr::Call {
                name: fname, args, ..
            } if fname.eq_ignore_ascii_case("FILTER") => match args.as_slice() {
                [Some(Expr::Name { name, .. }), Some(p)] => (name, Some(p)),
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        if s.env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
            return Ok(None);
        }
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let mut body_deps = Vec::new();
        if !self.row_deps(s.fc, body, t, s.env, &mut body_deps, 0)? {
            return Ok(None);
        }
        let mut pred_deps = Vec::new();
        if let Some(p) = pred
            && (!self.row_deps(s.fc, p, t, s.env, &mut pred_deps, 0)? || pred_deps.len() > 1)
        {
            return Ok(None);
        }
        // a sum of exact products: its terms' grouped scans, shared with the other cells
        if pred.is_none() || pred_deps.len() == 1 {
            let pred = pred.zip(pred_deps.first().copied());
            if let Some(v) = self.terms_total(f, body, pred, t, s)? {
                return Ok(Some(v));
            }
        }
        let n = self.rows(t)?;
        let mut p = self.pred(s.fc, t)?.unwrap_or_else(|| PredSet::all(n));
        self.tick(n)?;
        if let Some(pe) = pred {
            // the predicate once per value of its column (or once, without one), in the order
            // of their first visible row
            let dcol = match pred_deps.first() {
                Some(c) => Some(self.col(*c)?),
                None => None,
            };
            // the predicate depends on its column's value alone: once per code of the column,
            // read on the code's first row of the table (visible or not: only the visible rows
            // are then kept); an error falls back to the visible values alone
            let mut by_code = None;
            if let Some(d) = &dcol
                && let Some(first) = d.first_rows()
            {
                let mut reps: Vec<(u32, u32)> = first
                    .iter()
                    .enumerate()
                    .filter(|(_, r)| **r != u32::MAX)
                    .filter_map(|(g, r)| u32::try_from(g).ok().map(|g| (*r, g)))
                    .collect();
                reps.sort_unstable();
                let rep_tab = Tab::rows_of(t, reps.iter().map(|(r, _)| *r).collect());
                if let Ok(vals) = self.each_with(&rep_tab, s, |eng, inner| eng.scalar(pe, inner)) {
                    let mut keep = vec![false; d.values.len()];
                    let mut ok = true;
                    for ((_, code), v) in reps.iter().zip(&vals) {
                        match (keep.get_mut(*code as usize), super::truth(v)) {
                            (Some(k), Ok(b)) => *k = b,
                            _ => ok = false,
                        }
                    }
                    if ok {
                        by_code = Some(keep);
                    }
                }
            }
            if let (Some(d), Some(keep)) = (&dcol, by_code) {
                p.codes.push((Arc::clone(d), Arc::new(keep)));
            } else {
                let reps: Vec<(u32, u32)> = {
                    let sel = p.selection();
                    let (key, groups) = match &dcol {
                        Some(d) => {
                            let Some(k) = scan::Key::new(vec![scan::KeyPart {
                                codes: d.codes.col(),
                                lut: None,
                                card: d.values.len(),
                            }]) else {
                                return Ok(None);
                            };
                            let g = k.groups();
                            (k, g)
                        }
                        None => (scan::Key::single(), 1),
                    };
                    let n = sel.rows;
                    let (_states, routed) =
                        self.grouped_scan_charge("the first rows of values", n, groups, 4)?;
                    let Some(first) =
                        scan::scan_groups_within(&sel, &key, None, 4, routed, scan::FirstRow::new)
                    else {
                        return internal();
                    };
                    let mut reps: Vec<(u32, u32)> = first
                        .0
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| **r != u32::MAX)
                        .filter_map(|(g, r)| u32::try_from(g).ok().map(|g| (*r, g)))
                        .collect();
                    reps.sort_unstable();
                    let _ = groups;
                    reps
                };
                let rep_tab = Tab::rows_of(t, reps.iter().map(|(r, _)| *r).collect());
                let vals = self.each_with(&rep_tab, s, |eng, inner| eng.scalar(pe, inner))?;
                match &dcol {
                    Some(d) => {
                        let mut keep = vec![false; d.values.len()];
                        for ((_, code), v) in reps.iter().zip(&vals) {
                            if let Some(k) = keep.get_mut(*code as usize) {
                                *k = super::truth(v)?;
                            }
                        }
                        p.codes.push((Arc::clone(d), Arc::new(keep)));
                    }
                    None => {
                        let mut keep_all = true;
                        if let Some(v) = vals.first() {
                            keep_all = super::truth(v)?;
                        }
                        if !keep_all {
                            return self.weighted(f, Vec::new(), src, body).map(Some);
                        }
                    }
                }
            }
        }
        // `SUMX(T, T[a] * RELATED(D[b]))`: the sums of `a` grouped by `b`, times `b`
        if f == "SUMX"
            && let Some(v) = self.related_product(body, t, n, &p, s.fc)?
        {
            return Ok(Some(v));
        }
        // `SUMX(T, IF(cond, T[a]))`, `cond` reading few values: the sums of `a` by those values
        if f == "SUMX"
            && let Some(v) = self.conditional_sum(body, t, n, &p, s)?
        {
            return Ok(Some(v));
        }
        // a body that is one column of the table: the aggregation of that column over the kept
        // rows (as the iterator adds its values: exact for Currency and whole numbers)
        if let Some(agg) = self.column_body(f, body, t)? {
            let d = match body_deps.first() {
                Some(c) => self.col(*c)?,
                None => return internal(),
            };
            let c = body_deps.first().copied().unwrap_or(0);
            let Some(e) = self.compute_iterated(agg, c, &d, (t, n), p, &[], s.fc)? else {
                return Ok(None);
            };
            return self.value_of(agg, c, &d, &e, 0).map(Some);
        }
        // the body once per combination of the values it reads among the kept rows
        let datas = self.body_parts(s.fc, t, body, s.env, &body_deps)?;
        let reps: Vec<(u32, u64)> = {
            let parts: Vec<scan::KeyPart<'_>> = datas
                .iter()
                .map(|(_, d, l)| scan::KeyPart {
                    codes: d.codes.col(),
                    lut: l.as_ref().and_then(|l| l.map.as_deref()),
                    card: l.as_ref().map_or(d.values.len(), |l| l.card),
                })
                .collect();
            let Some(key) = scan::Key::new(parts) else {
                return Ok(None);
            };
            if key.groups() > (1 << 22) {
                return Ok(None);
            }
            let sel = p.selection();
            let (n, g) = (sel.rows, key.groups());
            let (_states, routed) = self.grouped_scan_charge("a tally of combinations", n, g, 12)?;
            if self.tracing() {
                self.trace_begin(trace::Kind::Iterate, t, &body_deps, &[], &s.fc.filters);
                self.trace_scanned(n);
            }
            let tally = scan::scan_groups_within(&sel, &key, None, 12, routed, scan::Tally::new);
            self.trace_tally(tally.as_ref());
            let Some(tally) = tally else {
                return internal();
            };
            let mut reps: Vec<(u32, u64)> = tally
                .first
                .iter()
                .zip(&tally.counts)
                .filter(|(f, _)| **f != u32::MAX)
                .map(|(f, c)| (*f, *c))
                .collect();
            reps.sort_unstable();
            reps
        };
        let rep_tab = Tab::rows_of(t, reps.iter().map(|(r, _)| *r).collect());
        let vals = self.each_row(&rep_tab, body, s)?;
        let vals: Vec<(V, u64)> = vals.into_iter().zip(reps.iter().map(|(_, c)| *c)).collect();
        self.weighted(f, vals, src, body).map(Some)
    }

    /// The aggregation an iterator over `t` computes when its body is one column of `t` holding
    /// Currency or whole numbers: the same result as adding the rows' values one by one.
    fn column_body(&mut self, f: &str, body: &Expr, t: TabId) -> Result<Option<Agg>, Fail> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = body
        else {
            return Ok(None);
        };
        if self.measure_def(table.as_deref(), name).is_some() {
            return Ok(None);
        }
        let c = match table {
            Some(tn) => self.col_id(tn, name),
            None => self.tabs.get(t).and_then(|info| {
                info.cols.iter().copied().find(|c| {
                    self.cols
                        .get(*c)
                        .is_some_and(|i| i.name.eq_ignore_ascii_case(name))
                })
            }),
        };
        let Some(c) = c.filter(|c| self.col_table(*c).is_ok_and(|ct| ct == t)) else {
            return Ok(None);
        };
        let d = self.col(c)?;
        let (_, all_cur, all_int) = d.kinds();
        let exact = all_cur || all_int;
        Ok(match f {
            "SUMX" if exact => Some(Agg::Sum),
            "AVERAGEX" if exact => Some(Agg::Avg),
            "MINX" if exact => Some(Agg::Min),
            "MAXX" if exact => Some(Agg::Max),
            "COUNTX" | "COUNTAX" => Some(Agg::Count),
            _ => None,
        })
    }

    /// A column of `t` named by `e` (not a measure), or `None`.
    pub(super) fn own_column(&mut self, e: &Expr, t: TabId) -> Option<ColId> {
        let Expr::Column {
            table,
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        if self.measure_def(table.as_deref(), name).is_some() {
            return None;
        }
        let c = match table {
            Some(tn) => self.col_id(tn, name),
            None => self.tabs.get(t).and_then(|info| {
                info.cols.iter().copied().find(|c| {
                    self.cols
                        .get(*c)
                        .is_some_and(|i| i.name.eq_ignore_ascii_case(name))
                })
            }),
        };
        c.filter(|c| self.col_table(*c).is_ok_and(|ct| ct == t))
    }

    /// `SUMX(T, T[a] * RELATED(D[b]))` over the rows `p` keeps (no relationship override): the
    /// sums of `a` grouped by `b` through the many-to-one path, each times its `b`, exactly as
    /// the iterator adds its products: whole numbers and Currency only, and every product exact
    /// in a double (Currency × whole number is Currency, whole × whole a whole number).
    fn related_product(
        &mut self,
        body: &Expr,
        t: TabId,
        n: usize,
        p: &PredSet,
        fc: &FCtx,
    ) -> Result<Option<V>, Fail> {
        let Expr::Binary { op, lhs, rhs, .. } = body else {
            return Ok(None);
        };
        if op != "*" || !rel_key(fc).is_empty() {
            return Ok(None);
        }
        let related = |e: &Expr| match e {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("RELATED") => match args.as_slice() {
                [Some(c @ Expr::Column { .. })] => Some(c.clone()),
                _ => None,
            },
            _ => None,
        };
        let (a, r) = match (
            self.own_column(lhs, t),
            related(rhs),
            self.own_column(rhs, t),
            related(lhs),
        ) {
            (Some(a), Some(r), _, _) => (a, r),
            (_, _, Some(a), Some(r)) => (a, r),
            _ => return Ok(None),
        };
        let Expr::Column {
            table: Some(rt),
            name: rn,
            ..
        } = &r
        else {
            return Ok(None);
        };
        let Some(b) = self.col_id(rt, rn) else {
            return Ok(None);
        };
        if self.col_table(b)? == t {
            return Ok(None);
        }
        let da = self.col(a)?;
        let db = self.col(b)?;
        let (_, a_cur, a_int) = da.kinds();
        let (_, b_cur, b_int) = db.kinds();
        let a_vals = if a_cur && !a_int {
            self.cur_codes(&da)
        } else if a_int {
            self.int_codes(a, &da)?
        } else {
            None
        };
        let b_vals = if b_cur && !b_int {
            self.cur_codes(&db)
        } else if b_int {
            self.int_codes(b, &db)?
        } else {
            None
        };
        let (Some(a_vals), Some(b_vals)) = (a_vals, b_vals) else {
            return Ok(None);
        };
        let (a_is_cur, b_is_cur) = (a_cur && !a_int, b_cur && !b_int);
        if a_is_cur && b_is_cur {
            // Currency × Currency is a double
            return Ok(None);
        }
        // every product, and every partial sum, exact in a double
        let max = |v: &[Option<i64>]| v.iter().flatten().map(|x| x.unsigned_abs()).max().unwrap_or(0);
        let bound = u128::from(max(&a_vals))
            .saturating_mul(u128::from(max(&b_vals)))
            .saturating_mul(n as u128);
        if bound >= 1u128 << 53 {
            return Ok(None);
        }
        let Some(lut) = self.group_lut(fc, t, b)? else {
            return Ok(None);
        };
        let Some(e) = self.compute_iterated(Agg::Sum, a, &da, (t, n), p.clone(), &[(b, lut)], fc)? else {
            return Ok(None);
        };
        let (sums, counts) = match &e.acc {
            Acc::Cur { sums, counts } | Acc::Int { sums, counts } => (sums, counts),
            _ => return Ok(None),
        };
        let mut total = 0i128;
        let mut any = false;
        for (code, (sa, k)) in sums.iter().zip(counts).enumerate() {
            if *k == 0 {
                continue;
            }
            let Some(Some(bv)) = b_vals.get(code).copied() else {
                // a blank `b` (or the blank row of unmatched keys): blank products
                continue;
            };
            any = true;
            total = total.saturating_add(sa.saturating_mul(i128::from(bv)));
        }
        if !any {
            return Ok(Some(V::Blank));
        }
        if a_is_cur || b_is_cur {
            return i64::try_from(total).map_or_else(|_| overflow(), |x| Ok(Some(V::Cur(x))));
        }
        Ok(Some(V::whole_result(total)))
    }

    /// `SUMX(T, IF(cond, T[a]))` (or `IF(cond, T[a], BLANK())`) where `a` holds Currency or whole
    /// numbers and `cond` reads only columns of `T` and `RELATED` columns of few values: the sums
    /// of `a` grouped by the values `cond` reads (one grouped scan), `cond` evaluated once per
    /// combination met (on a row that has it), and the sums of the combinations where it holds
    /// added. The reference adds `a` on the rows where `cond` holds: the same rows, the same
    /// exact sums (Currency, or whole numbers whose partial sums stay exact in a double).
    fn conditional_sum(
        &mut self,
        body: &Expr,
        t: TabId,
        n: usize,
        p: &PredSet,
        s: &Scope,
    ) -> Result<Option<V>, Fail> {
        let Expr::Call { name, args, .. } = body else {
            return Ok(None);
        };
        if !name.eq_ignore_ascii_case("IF") || !rel_key(s.fc).is_empty() {
            return Ok(None);
        }
        let (cond, value) = match args.as_slice() {
            [Some(c), Some(v)] => (c, v),
            [Some(c), Some(v), Some(Expr::Call { name, args, .. })]
                if name.eq_ignore_ascii_case("BLANK") && args.is_empty() =>
            {
                (c, v)
            }
            _ => return Ok(None),
        };
        let Some(a) = self.own_column(value, t) else {
            return Ok(None);
        };
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, cond, t, s.env, &mut deps, 0)? || deps.is_empty() {
            return Ok(None);
        }
        let da = self.col(a)?;
        let (_, a_cur, a_int) = da.kinds();
        let vals = if a_cur && !a_int {
            self.cur_codes(&da)
        } else if a_int {
            self.int_codes(a, &da)?
        } else {
            None
        };
        let Some(vals) = vals else {
            return Ok(None);
        };
        let is_cur = a_cur && !a_int;
        // whole numbers: every partial sum exact in a double, as the reference adds them
        let max = vals.iter().flatten().map(|x| x.unsigned_abs()).max().unwrap_or(0);
        if !is_cur && u128::from(max).saturating_mul(n as u128) >= 1u128 << 53 {
            return Ok(None);
        }
        // the grouping: the values `cond` reads (a foreign key read through `RELATED` by the
        // related values), each as a lookup table from a column of `T`
        let parts = self.body_parts(s.fc, t, cond, s.env, &deps)?;
        let mut keys: Vec<(ColId, Arc<Lut>)> = Vec::with_capacity(parts.len());
        for (c, d, l) in &parts {
            let l = match l {
                Some(l) => Arc::clone(l),
                None => Arc::new(Lut {
                    col: *c,
                    map: None,
                    card: d.values.len(),
                }),
            };
            keys.push((l.col, l));
        }
        let groups = keys
            .iter()
            .try_fold(1usize, |g, (_, l)| g.checked_mul(l.card.max(1)));
        if groups.is_none_or(|g| g > 1 << 16) {
            return Ok(None);
        }
        // one row of each combination met, in the reference's order
        let reps: Vec<(u32, usize)> = {
            let key_parts: Vec<scan::KeyPart<'_>> = parts
                .iter()
                .map(|(_, d, l)| scan::KeyPart {
                    codes: d.codes.col(),
                    lut: l.as_ref().and_then(|l| l.map.as_deref()),
                    card: l.as_ref().map_or(d.values.len(), |l| l.card),
                })
                .collect();
            let Some(key) = scan::Key::new(key_parts) else {
                return Ok(None);
            };
            let sel = p.selection();
            let g = key.groups();
            let (_states, routed) =
                self.grouped_scan_charge("the first rows of combinations", sel.rows, g, 4)?;
            let Some(first) = scan::scan_groups_within(&sel, &key, None, 4, routed, scan::FirstRow::new)
            else {
                return internal();
            };
            let mut reps: Vec<(u32, usize)> = first
                .0
                .iter()
                .enumerate()
                .filter(|(_, r)| **r != u32::MAX)
                .map(|(g, r)| (*r, g))
                .collect();
            reps.sort_unstable();
            reps
        };
        let Some(e) = self.compute_iterated(Agg::Sum, a, &da, (t, n), p.clone(), &keys, s.fc)? else {
            return Ok(None);
        };
        let rep_tab = Tab::rows_of(t, reps.iter().map(|(r, _)| *r).collect());
        let holds = self.each_with(&rep_tab, s, |eng, inner| eng.scalar(cond, inner))?;
        let (sums, counts) = match &e.acc {
            Acc::Cur { sums, counts } | Acc::Int { sums, counts } => (sums, counts),
            _ => return Ok(None),
        };
        let mut total = 0i128;
        let mut any = false;
        for ((_, g), h) in reps.iter().zip(&holds) {
            if !super::truth(h)? {
                continue;
            }
            if counts.get(*g).copied().unwrap_or(0) > 0 {
                any = true;
                total = total.saturating_add(sums.get(*g).copied().unwrap_or(0));
            }
        }
        if !any {
            return Ok(Some(V::Blank));
        }
        if is_cur {
            return i64::try_from(total).map_or_else(|_| overflow(), |x| Ok(Some(V::Cur(x))));
        }
        Ok(Some(V::whole_result(total)))
    }

    /// An iterator's aggregation (`SUMX`…, as `iterate_agg`) of values each counted for some rows.
    /// `src` and `body`: the iterator's arguments.
    fn weighted(&mut self, f: &str, vals: Vec<(V, u64)>, src: &Expr, body: &Expr) -> Result<V, Fail> {
        let present: Vec<(V, u64)> = vals.into_iter().filter(|(v, _)| !v.is_blank()).collect();
        let count: u64 = present.iter().map(|(_, n)| *n).fold(0, u64::saturating_add);
        Ok(match f {
            "COUNTX" | "COUNTAX" => {
                if count == 0 {
                    V::Blank
                } else {
                    V::Num(count as f64)
                }
            }
            "MINX" | "MAXX" => {
                let mut best: Option<V> = None;
                for (v, _) in present {
                    let better = match &best {
                        None => true,
                        Some(b) => {
                            let o = super::order_vals(self.lang, &v, b)?;
                            if f == "MINX" {
                                o == std::cmp::Ordering::Less
                            } else {
                                o == std::cmp::Ordering::Greater
                            }
                        }
                    };
                    if better {
                        best = Some(v);
                    }
                }
                best.unwrap_or(V::Blank)
            }
            _ if !present.is_empty() && present.iter().all(|(v, _)| matches!(v, V::Cur(_))) => {
                let total: i128 = present
                    .iter()
                    .map(|(v, n)| match v {
                        V::Cur(x) => i128::from(*x).saturating_mul(i128::from(*n)),
                        _ => 0,
                    })
                    .fold(0, i128::saturating_add);
                let r = if f == "AVERAGEX" {
                    currency::div_round(total, i128::from(count))
                } else {
                    i64::try_from(total).ok()
                };
                return r.map_or_else(overflow, |x| Ok(V::Cur(x)));
            }
            _ => {
                let (mut sum, mut comp) = (0.0f64, 0.0f64);
                let mut k = 0u64;
                let mut size = 0.0;
                for (v, n) in &present {
                    if let Some(x) = super::num(v)? {
                        scan::neumaier(&mut sum, &mut comp, x * *n as f64);
                        size += (x * *n as f64).abs();
                        k = k.saturating_add(*n);
                    }
                }
                if matches!(f, "SUMX" | "AVERAGEX")
                    && whole::is_past(size)
                    && let Some(v) = self.whole_iterated(f, present.iter().map(|(v, n)| (v, *n)), src, body)
                {
                    return Ok(v);
                }
                let sum = scan::compensated(sum, comp);
                match (k, f) {
                    (0, _) => V::Blank,
                    (_, "AVERAGEX") => V::Num(sum / k as f64),
                    _ => V::Num(sum),
                }
            }
        })
    }

    /// `FILTER` over the rows of a model table whose predicate reads only some of its columns:
    /// comparisons through the columns' order ([`Engine::filter_by_order`]), or the predicate
    /// once per combination of their codes. `None`: the reference path.
    pub(super) fn filter_by_codes(&mut self, t: &Tab, pred: &Expr, s: &Scope) -> Result<Option<Tab>, Fail> {
        let Tab::Rows {
            table,
            rows,
            ext: None,
        } = t
        else {
            return Ok(None);
        };
        if self.store.is_none() || rows.len() < 64 {
            return Ok(None);
        }
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, pred, *table, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        if let Some(kept) = self.filter_by_order(*table, rows, pred, s)? {
            return Ok(Some(Tab::rows_of(*table, kept)));
        }
        let n = self.rows(*table)?;
        let datas = deps.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let parts: Vec<scan::KeyPart<'_>> = datas
            .iter()
            .map(|d| scan::KeyPart {
                codes: d.codes.col(),
                lut: None,
                card: d.values.len(),
            })
            .collect();
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        let groups = key.groups();
        if groups > (1 << 22) {
            return Ok(None);
        }
        self.tick(rows.len())?;
        let (threads, _sinks) = self.scan_threads(rows.len(), groups.saturating_mul(4), &move || {
            format!("the first rows of {groups} groups")
        })?;
        let real: Vec<u32> = rows.iter().copied().filter(|r| (*r as usize) < n).collect();
        let Some(first) = scan::scan_list(&real, &key, None, threads, || scan::FirstRow::new(groups)) else {
            return internal();
        };
        let mut reps: Vec<(u32, usize)> = first
            .0
            .iter()
            .enumerate()
            .filter(|(_, f)| **f != u32::MAX)
            .map(|(g, f)| (*f, g))
            .collect();
        reps.sort_unstable();
        let blank_listed = real.len() < rows.len();
        let mut rep_rows: Vec<u32> = reps.iter().map(|(r, _)| *r).collect();
        if blank_listed {
            rep_rows.push(u32::try_from(n).unwrap_or(u32::MAX));
        }
        let rep_tab = Tab::rows_of(*table, rep_rows);
        let vals = self.each_row(&rep_tab, pred, s)?;
        let mut keep_group = vec![false; groups];
        for ((_, g), v) in reps.iter().zip(&vals) {
            if let Some(k) = keep_group.get_mut(*g) {
                *k = super::truth(v)?;
            }
        }
        let keep_blank = match (blank_listed, vals.get(reps.len())) {
            (true, Some(v)) => super::truth(v)?,
            _ => false,
        };
        // the blank row, when listed, is listed last (as ALL lists it): the others in parallel
        let blank_last = rows
            .iter()
            .position(|r| (*r as usize) >= n)
            .is_none_or(|i| i + 1 == rows.len());
        let kept: Vec<u32> = if blank_last {
            let threads = scan::threads_for(rows.len(), 0);
            let mut kept = scan::filter_list(&real, &key, &keep_group, threads);
            if blank_listed && keep_blank {
                kept.push(u32::try_from(n).unwrap_or(u32::MAX));
            }
            kept
        } else {
            rows.iter()
                .copied()
                .filter(|r| {
                    if (*r as usize) >= n {
                        keep_blank
                    } else {
                        keep_group.get(key.of_row(*r as usize)).copied().unwrap_or(false)
                    }
                })
                .collect()
        };
        Ok(Some(Tab::rows_of(*table, kept)))
    }

    /// An expression over the rows of a model table that reads only some of its columns
    /// ([`Engine::row_deps`]), evaluated once per distinct combination of their codes (in a row
    /// that has it) instead of once per row. `None`: the reference path.
    pub(super) fn each_by_codes(&mut self, t: &Tab, body: &Expr, s: &Scope) -> Result<Option<Vec<V>>, Fail> {
        let Tab::Rows {
            table,
            rows,
            ext: None,
        } = t
        else {
            return Ok(None);
        };
        if self.store.is_none() || rows.len() < 64 {
            return Ok(None);
        }
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, body, *table, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        let n = self.rows(*table)?;
        let datas = deps.iter().map(|c| self.col(*c)).collect::<Result<Vec<_>, _>>()?;
        let parts: Vec<scan::KeyPart<'_>> = datas
            .iter()
            .map(|d| scan::KeyPart {
                codes: d.codes.col(),
                lut: None,
                card: d.values.len(),
            })
            .collect();
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        if key.groups() > (1 << 22) {
            return Ok(None);
        }
        self.tick(rows.len())?;
        // slot of each group (its first row's result), NONE until met
        let mut slot = vec![NONE; key.groups()];
        let mut reps: Vec<u32> = Vec::new();
        let mut row_slot: Vec<u32> = Vec::with_capacity(rows.len());
        for r in rows.iter() {
            if *r as usize >= n {
                // the virtual blank row: its own slot
                row_slot.push(u32::try_from(reps.len()).unwrap_or(NONE));
                reps.push(*r);
                continue;
            }
            let g = key.of_row(*r as usize);
            let Some(s) = slot.get_mut(g) else {
                return internal();
            };
            if *s == NONE {
                *s = u32::try_from(reps.len()).unwrap_or(NONE);
                reps.push(*r);
            }
            row_slot.push(*s);
        }
        drop(key);
        let rep_tab = Tab::rows_of(*table, reps);
        let vals = self.each_row(&rep_tab, body, s)?;
        let out: Option<Vec<V>> = row_slot.iter().map(|i| vals.get(*i as usize).cloned()).collect();
        match out {
            Some(v) => Ok(Some(v)),
            None => internal(),
        }
    }

    /// One grouped scan of `t` under `base` for the grouping columns of `keys`.
    #[allow(clippy::too_many_arguments)]
    fn compute(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        t: TabId,
        n: usize,
        base: &FCtx,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        let p = self.pred(base, t)?;
        self.compute_with(agg, c, d, n, p, keys)
    }

    /// [`Engine::compute_with`] for a row iterator over the `n` rows of `t`, listed in the query
    /// detail when it is on: its scan is not kept as [`Engine::entry`]'s are.
    #[allow(clippy::too_many_arguments)]
    fn compute_iterated(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        (t, n): (TabId, usize),
        p: PredSet,
        keys: &[(ColId, Arc<Lut>)],
        fc: &FCtx,
    ) -> Result<Option<Entry>, Fail> {
        if self.tracing() {
            let groups: Vec<ColId> = keys.iter().map(|(g, _)| *g).collect();
            self.trace_begin(trace::Kind::Aggregate(agg), t, &[c], &groups, &fc.filters);
        }
        let r = self.compute_with(agg, c, d, n, Some(p), keys);
        let returned = match &r {
            Ok(Some(e)) => Some(e.cards.iter().fold(1usize, |a, k| a.saturating_mul((*k).max(1)))),
            _ => None,
        };
        self.trace_end(returned.is_some(), returned);
        r
    }

    /// [`Engine::compute`] over the rows `p` selects (`None`: every row).
    fn compute_with(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        n: usize,
        p: Option<PredSet>,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        // no filter, no grouping: what the column's values alone answer (every code of a column
        // is met by some row, but codes whose value is blank: their rows have code 0)
        if p.is_none() && keys.is_empty() {
            let blank_or = |k: usize| if k == 0 { V::Blank } else { V::Num(k as f64) };
            let v = match agg {
                Agg::CountRows => Some(blank_or(n)),
                Agg::Min | Agg::Max | Agg::Distinct | Agg::DistinctNoBlank
                    if d.codes.known_blank().is_some() =>
                {
                    let blank = self.has_blank_code(d)?;
                    let present = |v: &CellValue| !matches!(v, CellValue::Null);
                    Some(match agg {
                        Agg::Min | Agg::Max => {
                            // the first (last) value in sort order that some row holds
                            self.end_code(d, agg == Agg::Max)
                                .and_then(|k| d.values.get(k as usize))
                                .map_or(V::Blank, V::of_cell)
                        }
                        _ => {
                            let dv = d.derived.get();
                            let held = *dv
                                .nonblank
                                .get_or_init(|| d.values.iter().skip(1).filter(|v| present(v)).count());
                            let n = held + usize::from(blank && agg == Agg::Distinct);
                            blank_or(n)
                        }
                    })
                }
                _ => None,
            };
            if let Some(v) = v {
                return Ok(Some(Entry {
                    cards: Vec::new(),
                    acc: Acc::Value(v),
                }));
            }
        }
        // no filter, no grouping: the rows per code of the whole column, kept with the column,
        // when they are already counted or the aggregation needs them (a scan is faster
        // otherwise)
        let needs_counts = match agg {
            Agg::Median | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP => true,
            Agg::Sum | Agg::Avg => !d.kinds().0 && self.int_codes(c, d)?.is_none(),
            _ => false,
        };
        // (or the column is mostly runs of one value: counting is one step per run)
        let runs = || {
            d.codes
                .col_packed()
                .is_some_and(|pk| pk.run_rows().saturating_mul(4) >= pk.rows().saturating_mul(3))
        };
        if p.is_none()
            && keys.is_empty()
            && (needs_counts || d.derived.get().counts.get().is_some() || runs())
            && let Some(full) = self.full_counts(d)?
        {
            let v = self.finish(agg, c, d, &full)?;
            return Ok(Some(Entry {
                cards: Vec::new(),
                acc: Acc::Value(v),
            }));
        }
        // the first or last value of some rows of a column of many: from the values they hold
        if let (Agg::Min | Agg::Max, true, Some(rows)) = (agg, keys.is_empty(), p.as_ref())
            && self.ends_by_comparing(d)
        {
            let met = self.scan_entry_in(Agg::Distinct, c, d, n, rows, keys, None)?;
            let end = |met: usize, held: &(dyn Fn(u32) -> bool + Sync)| {
                self.end_code_among(d, agg == Agg::Max, (met, n), held)
            };
            let code = match met.map(|e| e.acc) {
                Some(Acc::Distinct(s)) => {
                    Some(end(usize::try_from(s.count(0).0).unwrap_or(usize::MAX), &|k| {
                        s.bits
                            .get((k / 64) as usize)
                            .is_some_and(|w| w & (1u64 << (k % 64)) != 0)
                    }))
                }
                Some(Acc::Sparse(s)) => {
                    let codes = s.group(0);
                    Some(end(codes.len(), &|k| codes.binary_search(&k).is_ok()))
                }
                _ => None,
            };
            if let Some(code) = code {
                let v = code
                    .and_then(|k| d.values.get(k as usize))
                    .map_or(V::Blank, V::of_cell);
                return Ok(Some(Entry {
                    cards: Vec::new(),
                    acc: Acc::Value(v),
                }));
            }
        }
        // a report-derived aggregation that covers the scan exactly (`preview_eval_aggs.rs`)
        if let Some(e) = self.agg_entry(agg, c, d, n, p.as_ref(), keys)? {
            self.trace_cache(trace::Cache::Aggregation);
            return Ok(Some(e));
        }
        let p = p.unwrap_or_else(|| PredSet::all(n));
        self.scan_entry(agg, c, d, n, p, keys)
    }

    /// The rank of each code the rows `p` hold among them, and those codes by rank: what a `MIN` or
    /// `MAX` by group reads when the rows are few beside the values of a column that is not
    /// ranked. `None`: the column's own ranks cost less, or are made.
    fn few_ranks(&mut self, c: ColId, d: &ColData, n: usize, p: &PredSet) -> Result<Option<FewRanks>, Fail> {
        let card = d.values.len();
        if (p.codes.is_empty() && p.masks.is_empty()) || !self.ends_by_comparing(d) {
            return Ok(None);
        }
        let rows = match self
            .scan_entry_in(Agg::CountRows, c, d, n, p, &[], None)?
            .map(|e| e.acc)
        {
            Some(Acc::Rows(v)) => v.first().copied().unwrap_or(0),
            _ => return Ok(None),
        };
        if rows.saturating_mul(FEW_ROWS) > card as u64 {
            return Ok(None);
        }
        let held: Vec<u32> = match self
            .scan_entry_in(Agg::Distinct, c, d, n, p, &[], None)?
            .map(|e| e.acc)
        {
            Some(Acc::Distinct(s)) => (0..u32::try_from(card).unwrap_or(u32::MAX))
                .filter(|k| {
                    let word = s.bits.get((k / 64) as usize);
                    word.is_some_and(|w| w & (1u64 << (k % 64)) != 0)
                })
                .collect(),
            Some(Acc::Sparse(s)) => s.group(0).to_vec(),
            _ => return Ok(None),
        };
        let _held = self.charge_bytes(&|| "the sort ranks of some values".into(), card.saturating_mul(4))?;
        let order = self.codes_in_order(d, &held);
        let mut ranks = vec![0u32; card];
        for (rank, code) in (0u32..).zip(&order) {
            if let Some(r) = ranks.get_mut(*code as usize) {
                *r = rank;
            }
        }
        Ok(Some((Arc::new(ranks), Arc::new(order))))
    }

    /// The code of rank `rank`: among those of `order`, or of the whole column.
    pub(super) fn code_of_rank(&self, d: &ColData, order: Option<&Arc<Vec<u32>>>, rank: u32) -> u32 {
        let code = match order {
            Some(o) => o.get(rank as usize).copied(),
            None => self.rank_table(d).1.get(rank as usize).copied(),
        };
        code.unwrap_or(0)
    }

    /// The grouped scan of [`Engine::compute_with`] over the fact.
    fn scan_entry(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        n: usize,
        p: PredSet,
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        self.scan_entry_in(agg, c, d, n, &p, keys, None)
    }

    /// [`Engine::scan_entry`], over the groups `lo..lo + len` only when `range` is
    /// `Some((lo, len))` (`docs/beyond-ram.md`, "Groupings by ranges"): the entry then holds those
    /// groups, numbered from 0, each with the state the whole scan gives it. The kernel is chosen
    /// from the whole grouping, as without a range, so the values are the same: integer sums,
    /// counts, ranks, bitmaps and histograms do not depend on the order of the rows, and double
    /// sums go through the same morsels merged in the same order.
    #[allow(clippy::too_many_arguments)]
    fn scan_entry_in(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        n: usize,
        p: &PredSet,
        keys: &[(ColId, Arc<Lut>)],
        range: Option<(usize, usize)>,
    ) -> Result<Option<Entry>, Fail> {
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            datas.push(self.col(l.col)?);
        }
        let parts: Vec<scan::KeyPart<'_>> = keys
            .iter()
            .zip(&datas)
            .map(|((_, l), dd)| scan::KeyPart {
                codes: dd.codes.col(),
                lut: l.map.as_deref(),
                card: l.card,
            })
            .collect();
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        // the kernels are chosen from the whole grouping; the states hold `groups` groups
        let whole = key.groups();
        let (lo, groups) = match range {
            Some((lo, len)) => (lo, len.min(whole.saturating_sub(lo))),
            None => (0, whole),
        };
        let card = d.values.len();
        // per-code value tables first (they borrow `self`)
        let (ranks, order) = match agg {
            Agg::Min | Agg::Max => {
                let few = match range {
                    None => self.few_ranks(c, d, n, p)?,
                    Some(_) => None,
                };
                match few {
                    Some((ranks, order)) => (Some(ranks), Some(order)),
                    None => (Some(self.ranks(c)?), None),
                }
            }
            _ => (None, None),
        };
        let sums = match agg {
            Agg::Sum | Agg::Avg => {
                if d.kinds().0 {
                    match self.cur_codes(d) {
                        Some(v) => Some((true, v)),
                        None => return Ok(None),
                    }
                } else {
                    let whole = match self.int_codes(c, d)? {
                        None if d.kinds().2 => Some(self.whole_codes(d)?),
                        v => v,
                    };
                    whole.map(|v| (false, v))
                }
            }
            _ => None,
        };
        let floats = match (agg, &sums) {
            (Agg::Sum | Agg::Avg, None) => Some(self.nums(c)?),
            _ => None,
        };
        // each branch reserves its scan's states (and routed rows) against the query's cap
        let label = if self.mem.on() {
            format!("a {agg:?}")
        } else {
            String::new()
        };
        self.tick(n)?;
        self.trace_scanned(n);
        let sel = p.selection();
        let values = Some(d.codes.col());
        let failed = || Fail::Unsupported("a storage scan failed".into());
        // by ranges: the workers' states held to a quarter of what the query may still use
        let max_states = match range {
            Some(_) => (self.mem.room() / 4).max(1),
            None => usize::MAX,
        };
        // one grouped scan: every group, or those of the range
        macro_rules! grouped {
            ($values:expr, $gb:expr, $routed:expr, $make:expr) => {
                match range {
                    None => scan::scan_groups_within(&sel, &key, $values, $gb, $routed, $make),
                    Some(_) => scan::scan_groups_range(
                        &sel, &key, $values, $gb, $routed, lo, groups, max_states, $make,
                    ),
                }
            };
        }
        let acc = match agg {
            Agg::CountRows => {
                let (_states, routed) = self.grouped_scan_charge_in(&label, n, groups, 8, max_states)?;
                Acc::Rows(grouped!(None, 8, routed, scan::Counts::new).ok_or_else(failed)?.0)
            }
            Agg::Count | Agg::CountBlank => {
                let (_states, routed) = self.grouped_scan_charge_in(&label, n, groups, 16, max_states)?;
                Acc::Blanks(grouped!(values, 16, routed, scan::BlankCounts::new).ok_or_else(failed)?)
            }
            Agg::Distinct | Agg::DistinctNoBlank
                if groups
                    .checked_mul(card.max(1).div_ceil(64))
                    .and_then(|w| w.checked_mul(8))
                    .is_none_or(|b| b > dense_distinct_limit()) =>
            {
                // too many groups for a bitmap each: the (group, code) pairs met, sorted
                let _pairs = self.charge_bytes(
                    &move || format!("the distinct values of {groups} groups"),
                    n.saturating_mul(16),
                )?;
                let (_states, routed) = self.grouped_scan_charge(&label, n, groups, 8)?;
                let pairs = scan::scan_groups_within(&sel, &key, values, 8, routed, |len| {
                    scan::DistinctPairs::new(len, card)
                })
                .ok_or_else(failed)?;
                Acc::Sparse(pairs.finish())
            }
            Agg::Distinct | Agg::DistinctNoBlank => {
                // (the bitmaps of every group: within the cap of one cached aggregation)
                let words = card.max(1).div_ceil(64);
                if whole
                    .checked_mul(words)
                    .and_then(|w| w.checked_mul(8))
                    .is_none_or(|b| b > MAX_ENTRY_BYTES)
                {
                    return Ok(None);
                }
                let (_states, routed) =
                    self.grouped_scan_charge_in(&label, n, groups, words.saturating_mul(8), max_states)?;
                Acc::Distinct(
                    grouped!(values, words.saturating_mul(8), routed, |len| {
                        scan::Distinct::new(len, card, usize::MAX)
                            .unwrap_or_else(|| scan::Distinct::empty(card))
                    })
                    .ok_or_else(failed)?,
                )
            }
            Agg::Min | Agg::Max => {
                let Some(ranks) = ranks else {
                    return internal();
                };
                let (_states, routed) = self.grouped_scan_charge_in(&label, n, groups, 9, max_states)?;
                let r =
                    grouped!(values, 9, routed, |len| scan::Ranks::new(len, &ranks)).ok_or_else(failed)?;
                Acc::Ranks {
                    min: r.min,
                    max: r.max,
                    seen: r.seen,
                    order,
                }
            }
            Agg::Sum | Agg::Avg => {
                // the id-keyed paths below need whole rows and at most 65,536 groups
                let by_id = range.is_none() && groups <= (1 << 16);
                let affine = if by_id { d.codes.affine() } else { None };
                let small_lut = if by_id {
                    d.codes.col_packed().filter(|p| p.lut().len() <= (1 << 20))
                } else {
                    None
                };
                match (&sums, &floats, affine, small_lut) {
                    // a value-encoded column: sums of its data ids, no lookup per row
                    (Some((is_cur, _)), _, Some((packed, a, b)), _) => {
                        let threads = scan::threads_for(n, groups.saturating_mul(24));
                        let _states = self.charge_bytes(
                            &move || format!("the grouped sums of {groups} groups"),
                            sum_states(threads, groups),
                        )?;
                        let first = bicraft_vertipaq::FIRST_DATA_ID;
                        let (ids, counts) =
                            scan::sum_by_id(&sel, &key, packed, scan::IdValues::Affine { first }, threads)
                                .ok_or_else(failed)?;
                        let sums: Vec<i128> = ids
                            .iter()
                            .zip(&counts)
                            .map(|(s, n)| {
                                i128::from(a)
                                    .saturating_mul(i128::from(*n))
                                    .saturating_add(i128::from(b).saturating_mul(*s))
                            })
                            .collect();
                        if *is_cur {
                            Acc::Cur { sums, counts }
                        } else {
                            Acc::Int { sums, counts }
                        }
                    }
                    // a compressed column with a small dictionary: its values by data id
                    (Some((is_cur, per_code)), _, _, Some(packed)) => {
                        let mut values = Vec::with_capacity(packed.lut().len());
                        let mut valid = Vec::with_capacity(packed.lut().len());
                        for code in packed.lut() {
                            let v = per_code.get(*code as usize).copied().flatten();
                            values.push(v.unwrap_or(0));
                            valid.push(v.is_some());
                        }
                        let threads = scan::threads_for(n, groups.saturating_mul(24));
                        let _states = self.charge_bytes(
                            &move || format!("the grouped sums of {groups} groups"),
                            sum_states(threads, groups),
                        )?;
                        let (sums, counts) = scan::sum_by_id(
                            &sel,
                            &key,
                            packed,
                            scan::IdValues::Table {
                                values: &values,
                                valid: &valid,
                            },
                            threads,
                        )
                        .ok_or_else(failed)?;
                        if *is_cur {
                            Acc::Cur { sums, counts }
                        } else {
                            Acc::Int { sums, counts }
                        }
                    }
                    // a value-encoded column by many groups: the sums of its data ids, routed
                    // through the radix partitions (no id → code or value table per row)
                    (Some((is_cur, _)), _, None, None)
                        if range.is_none()
                            && let Some((packed, a, b)) = d.codes.affine() =>
                    {
                        let (_states, routed) =
                            self.grouped_scan_charge_in(&label, n, groups, 24, max_states)?;
                        let first = bicraft_vertipaq::FIRST_DATA_ID;
                        let r = scan::scan_groups_ids_within(&sel, &key, packed, 24, routed, |len| {
                            scan::IdSums::new(len, scan::IdValues::Affine { first })
                        })
                        .ok_or_else(failed)?;
                        let sums: Vec<i128> = r
                            .sums
                            .iter()
                            .zip(&r.counts)
                            .map(|(s, n)| {
                                i128::from(a)
                                    .saturating_mul(i128::from(*n))
                                    .saturating_add(i128::from(b).saturating_mul(*s))
                            })
                            .collect();
                        if *is_cur {
                            Acc::Cur {
                                sums,
                                counts: r.counts,
                            }
                        } else {
                            Acc::Int {
                                sums,
                                counts: r.counts,
                            }
                        }
                    }
                    (Some((is_cur, per_code)), _, _, _) => {
                        let (_states, routed) =
                            self.grouped_scan_charge_in(&label, n, groups, 24, max_states)?;
                        let r = grouped!(values, 24, routed, |len| scan::IntSums::new(len, per_code))
                            .ok_or_else(failed)?;
                        if *is_cur {
                            Acc::Cur {
                                sums: r.sums,
                                counts: r.counts,
                            }
                        } else {
                            Acc::Int {
                                sums: r.sums,
                                counts: r.counts,
                            }
                        }
                    }
                    // (a histogram of every group by code when it fits, else ordered double sums)
                    (None, Some(nums), _, _) => match hist_card(whole, card) {
                        Some(hc) => {
                            let (_states, routed) = self.grouped_scan_charge_in(
                                &label,
                                n,
                                groups,
                                hc.saturating_mul(8),
                                max_states,
                            )?;
                            Acc::Hist(
                                grouped!(values, hc.saturating_mul(8), routed, |len| {
                                    scan::Histogram::new(len, hc, usize::MAX)
                                        .unwrap_or_else(|| scan::Histogram::empty(hc))
                                })
                                .ok_or_else(failed)?,
                            )
                        }
                        None => {
                            // sums of doubles depend on their order: one sink per morsel, merged in
                            // row order, the same bits on any number of threads (and by ranges)
                            if whole.saturating_mul(24).saturating_mul(scan::morsel_count(n))
                                > MAX_ENTRY_BYTES
                            {
                                return Ok(None);
                            }
                            let _ordered = self.charge_bytes(
                                &move || format!("the ordered sums of {groups} groups"),
                                groups.saturating_mul(24).saturating_mul(scan::morsel_count(n)),
                            )?;
                            let threads = scan::threads_for(n, groups.saturating_mul(24));
                            let make = || scan::FloatSums::new(groups, nums);
                            let r = match range {
                                None => scan::scan_ordered(&sel, &key, values, threads, make),
                                Some(_) => {
                                    scan::scan_ordered_range(&sel, &key, values, threads, lo, groups, make)
                                }
                            }
                            .ok_or_else(failed)?;
                            let sums = (0..groups).map(|g| r.total(g)).collect();
                            Acc::Float {
                                sums,
                                counts: r.counts,
                            }
                        }
                    },
                    _ => return internal(),
                }
            }
            Agg::Median | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP => {
                let Some(hc) = hist_card(whole, card) else {
                    if range.is_some() {
                        return Ok(None);
                    }
                    let nums = self.spread_nums(agg, c, d)?;
                    let refused = self.mem.refused;
                    let what = move || format!("the values of {groups} groups over {n} rows");
                    let Ok(_held) = self.charge_bytes(&what, n.saturating_mul(24)) else {
                        self.mem.refused = refused;
                        return Ok(None);
                    };
                    let counts = scan::value_counts(&sel, &key, d.codes.col()).ok_or_else(failed)?;
                    if counts.bytes() > MAX_ENTRY_BYTES {
                        return Ok(None);
                    }
                    let nums = nums.as_deref().map(Vec::as_slice);
                    // (the groups of a task: about 4,096 rows)
                    let step = groups.div_ceil(n.div_ceil(1 << 12).max(1)).max(1);
                    let values = scan::pool::map(groups.div_ceil(step), |i| {
                        let from = i.saturating_mul(step);
                        let of = from..from.saturating_add(step).min(groups);
                        of.map(|g| super::spread(agg, d, nums, counts.group(g)).ok())
                            .collect::<Vec<_>>()
                    });
                    let values = values.ok_or_else(failed)?.concat();
                    #[cfg(test)]
                    COUNTS.with(|c| c.set(c.get().saturating_add(1)));
                    return Ok(Some(Entry {
                        cards,
                        acc: Acc::Counts(counts, values),
                    }));
                };
                let (_states, routed) =
                    self.grouped_scan_charge_in(&label, n, groups, hc.saturating_mul(8), max_states)?;
                Acc::Hist(
                    grouped!(values, hc.saturating_mul(8), routed, |len| {
                        scan::Histogram::new(len, hc, usize::MAX)
                            .unwrap_or_else(|| scan::Histogram::empty(hc))
                    })
                    .ok_or_else(failed)?,
                )
            }
        };
        Ok(Some(Entry { cards, acc }))
    }

    /// The aggregation of group `g` of a cached scan, as [`Engine::finish`] computes it.
    fn value_of(&mut self, agg: Agg, c: ColId, d: &ColData, e: &Entry, g: usize) -> Result<V, Fail> {
        let blank_or = |n: u64| if n == 0 { V::Blank } else { V::Num(n as f64) };
        let at = |v: &[u64]| v.get(g).copied().unwrap_or(0);
        Ok(match &e.acc {
            Acc::Rows(v) => blank_or(at(v)),
            Acc::Blanks(b) => match agg {
                Agg::CountBlank => blank_or(at(&b.blank)),
                _ => blank_or(at(&b.nonblank)),
            },
            Acc::Sparse(s) => {
                let (n, blank) = s.count(g);
                match agg {
                    Agg::DistinctNoBlank => blank_or(n.saturating_sub(u64::from(blank))),
                    _ => blank_or(n),
                }
            }
            Acc::Distinct(s) => {
                let (n, blank) = s.count(g);
                match agg {
                    Agg::DistinctNoBlank => blank_or(n.saturating_sub(u64::from(blank))),
                    _ => blank_or(n),
                }
            }
            Acc::Ranks {
                min,
                max,
                seen,
                order,
            } => {
                if !seen.get(g).copied().unwrap_or(false) {
                    return Ok(V::Blank);
                }
                let r = if agg == Agg::Min { min.get(g) } else { max.get(g) };
                let code = r.map_or(0, |r| self.code_of_rank(d, order.as_ref(), *r));
                d.values.get(code as usize).map_or(V::Blank, V::of_cell)
            }
            Acc::Cur { sums, counts } => {
                let count = at(counts);
                if count == 0 {
                    return Ok(V::Blank);
                }
                let total = sums.get(g).copied().unwrap_or(0);
                let r = match agg {
                    Agg::Avg => currency::div_round(total, i128::from(count)),
                    _ => i64::try_from(total).ok(),
                };
                return r.map_or_else(overflow, |x| Ok(V::Cur(x)));
            }
            Acc::Int { sums, counts } => {
                let count = at(counts);
                if count == 0 {
                    return Ok(V::Blank);
                }
                let total = sums.get(g).copied().unwrap_or(0);
                match agg {
                    Agg::Avg => V::Num(total as f64 / count as f64),
                    _ => V::whole_result(total),
                }
            }
            Acc::Float { sums, counts } => {
                let count = at(counts);
                if count == 0 {
                    return Ok(V::Blank);
                }
                let total = sums.get(g).copied().unwrap_or(0.0);
                match agg {
                    Agg::Avg => V::Num(total / count as f64),
                    _ => V::Num(total),
                }
            }
            Acc::Hist(h) => {
                let counts = h.group(g).to_vec();
                return self.finish(agg, c, d, &counts);
            }
            Acc::Counts(k, values) => {
                if let Some(Some(v)) = values.get(g) {
                    return Ok(v.clone());
                }
                let nums = self.spread_nums(agg, c, d)?;
                return super::spread(agg, d, nums.as_deref().map(Vec::as_slice), k.group(g));
            }
            Acc::Value(v) => v.clone(),
            Acc::Values(v) => v.get(g).cloned().unwrap_or(V::Blank),
        })
    }
}

/// [`MAX_HISTOGRAM`], or the limit a test sets.
fn histogram_limit() -> usize {
    #[cfg(test)]
    {
        HISTOGRAM.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_HISTOGRAM
    }
}

#[cfg(test)]
thread_local! {
    /// The scans that gave lists of values ([`Acc::Counts`]), for the tests.
    static COUNTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    static HISTOGRAM: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_HISTOGRAM) };
}

/// Caps the histograms of this thread's scans at `slots`, for small tables to take what comes
/// after them.
#[cfg(test)]
pub(super) fn set_histogram_limit(slots: usize) {
    HISTOGRAM.with(|h| h.set(slots));
}

/// Scans that gave lists of values so far on this thread.
#[cfg(test)]
pub(super) fn counts_hits() -> usize {
    COUNTS.with(std::cell::Cell::get)
}

fn entry_bytes(e: &Entry) -> usize {
    match &e.acc {
        Acc::Rows(v) => v.len() * 8,
        Acc::Blanks(b) => b.blank.len() * 16,
        Acc::Distinct(s) => s.bits.len() * 8,
        Acc::Sparse(s) => s.bytes(),
        Acc::Ranks { min, order, .. } => min.len() * 9 + order.as_ref().map_or(0, |o| o.len() * 4),
        Acc::Cur { sums, .. } | Acc::Int { sums, .. } => sums.len() * 24,
        Acc::Float { sums, .. } => sums.len() * 16,
        Acc::Hist(h) => h.counts.len() * 8,
        Acc::Counts(k, v) => k.bytes() + v.len() * std::mem::size_of::<Option<V>>(),
        Acc::Value(_) => 0,
        Acc::Values(v) => v.len() * std::mem::size_of::<V>(),
    }
}

/// Whether function `up` with `n` arguments is a pure function of their values.
pub(super) fn pure_function(up: &str, n: usize) -> bool {
    matches!(
        up,
        "IF" | "DIVIDE"
            | "ABS"
            | "ROUND"
            | "INT"
            | "SIGN"
            | "AND"
            | "OR"
            | "NOT"
            | "ISBLANK"
            | "COALESCE"
            | "BLANK"
            | "TRUE"
            | "FALSE"
            | "SWITCH"
            | "YEAR"
            | "MONTH"
            | "DAY"
            | "QUARTER"
            | "DATE"
            | "CURRENCY"
    ) || (up == "MIN" || up == "MAX") && n == 2
        || super::math::handles(up)
        || super::text::handles(up)
}
