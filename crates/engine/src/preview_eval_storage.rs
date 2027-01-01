//! The storage engine side of the evaluator (`docs/dev/engine.md`, "Asking the store"): what the formula engine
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
//! compensated sums, see `docs/dev/engine.md`, "Sums of doubles") or a cache would not fit, the reference path
//! runs.

use bicraft_env::seams::Seam;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::sync::Arc;

use bicraft_scan as scan;
use bicraft_scan::pool::Once as _;
use bicraft_vertipaq::CellValue;

use super::super::making::{Making, Mine, Taken};
use super::super::store::{Codes, ColData, DerivedSet};
use crate::preview::general::limits;
use crate::preview::{bound, limit, seam};
use bicraft_dax::ast::Expr;

#[path = "preview_eval_aggs.rs"]
pub(in crate::preview) mod aggs;

#[path = "preview_eval_batch_lists_store.rs"]
pub(in crate::preview::general) mod batch_lists;
#[path = "preview_eval_blocks.rs"]
pub(super) mod blocks;
#[path = "preview_eval_brought.rs"]
pub(super) mod brought;
#[path = "preview_eval_cells.rs"]
pub(in crate::preview) mod cells;
#[path = "preview_eval_codemap.rs"]
mod codemap;
#[path = "preview_eval_combined.rs"]
pub(in crate::preview::general) mod combined;
#[path = "preview_eval_entries.rs"]
mod entries;
#[path = "preview_eval_families.rs"]
pub(super) mod families;
#[path = "preview_eval_fan.rs"]
pub(in crate::preview::general) mod fan;
#[path = "preview_eval_fewrows.rs"]
pub(in crate::preview) mod fewrows;
#[path = "preview_eval_found.rs"]
pub(super) mod found;
#[path = "preview_eval_fused.rs"]
pub(in crate::preview::general) mod fused;
#[path = "preview_eval_itershared.rs"]
pub(in crate::preview::general) mod itershared;
#[path = "preview_eval_iterx.rs"]
pub(super) mod iterx;
#[path = "preview_eval_keyed.rs"]
pub(super) mod keyed;
#[path = "preview_eval_lent.rs"]
pub(in crate::preview) mod lent;
#[path = "preview_eval_linear.rs"]
pub(super) mod linear;
#[path = "preview_eval_numbered.rs"]
pub(super) mod numbered;
#[path = "preview_eval_refold.rs"]
pub(in crate::preview) mod refold;
#[path = "preview_eval_rowlist.rs"]
pub(in crate::preview::general) mod rowlist;
#[path = "preview_eval_running.rs"]
pub(super) mod running;
#[path = "preview_eval_total.rs"]
mod total;

use codemap::CodeMap;
use found::Found;
use numbered::Numbered;
use total::Total;

use super::factrows::CondRows;
use super::trace;
use super::tuples::{Held, Tuples};
use super::{
    Agg, ColId, Combos, Dir, Engine, Env, FCtx, FKind, Fail, Filter, MAX_FILTER_HOPS, MeasureDef, NONE,
    RelOverride, Scale, Scope, Tab, TabId, V, agg_function, as_num, currency, deviation, held_codes,
    internal, whole,
};

/// Values of a column per row that make ranking only the values the rows hold worth it
/// ([`Engine::few_ranks`]).
const FEW_ROWS: u64 = 4;
/// Values of a column of doubles from which on its numbers are made by row for the questions that come back to it.
const MANY_REALS: usize = crate::preview::limit(scan::RealValues::MANY, 200);

/// The rank of each code of a column that some rows hold, and those codes by rank.
type FewRanks = (Arc<Vec<u32>>, Arc<Vec<u32>>);

/// Cells of the `SUMMARIZECOLUMNS` tables kept between queries.
const MAX_TABLE_CELLS: usize = 40_000_000;
/// Slots of a (group × code) histogram.
const MAX_HISTOGRAM: usize = 1 << 22;
/// Bytes of one cached aggregation.
const MAX_ENTRY_BYTES: usize = 512 << 20;

/// Rows of a list below which each is evaluated, not each combination of what an expression reads.
pub(super) const SHORT_LIST: usize = 64;
/// Largest state of a distinct count kept as one bitmap per group; beyond, sorted lists
/// ([`scan::SparseDistinct`]).
const MAX_DENSE_DISTINCT_BYTES: usize = 64 << 20;
/// Bytes per row of the (group, code) pairs sorted for those lists.
const PAIR_BYTES: usize = 16;

#[cfg(test)]
thread_local! {
    /// Tests force the sorted lists (`set_dense_distinct_limit(0)`).
    static DENSE_DISTINCT_LIMIT: std::cell::Cell<usize> = const { std::cell::Cell::new(MAX_DENSE_DISTINCT_BYTES) };
}

#[cfg(test)]
pub(in crate::preview) fn set_dense_distinct_limit(bytes: usize) {
    DENSE_DISTINCT_LIMIT.with(|c| c.set(bytes));
}

fn dense_distinct_limit() -> usize {
    #[cfg(test)]
    {
        DENSE_DISTINCT_LIMIT.with(|c| bound(c.get(), 0))
    }
    #[cfg(not(test))]
    {
        MAX_DENSE_DISTINCT_BYTES
    }
}
/// Rows of a compressed column read at once by a loop over all of them.
const READ_ROWS: usize = 2048;

/// Bytes of all cached aggregations of one evaluation before the cache is emptied.
const MAX_CACHE_BYTES: usize = 2 << 30;
/// Codes of a column whose filters (sets of codes) become grouping columns whatever the rows;
/// with more, when the table has [`ROWS_PER_CODE`] rows for each ([`Engine::split_filters`]).
pub(super) const MAX_SET_CARD: usize = 1 << 13;
/// Different filters on many codes of a column, or on the rows of a small table, whose
/// aggregations are scanned one by one: with more, they share a scan grouped by the column or
/// the table's key ([`Engine::split_filters`]).
pub(super) const ROW_FILTERS: usize = 16;
/// The same where that scan has few groups beside the rows ([`ROWS_PER_CODE`]): it costs about
/// what one of theirs does.
const FEW_FILTERS: Seam = Seam::new("storage::FEW_FILTERS", 2);
/// Groups one aggregation folds together whatever the rows ([`most_folded`]).
const MAX_FOLD: Seam = Seam::new("storage::MAX_FOLD", 1 << 14);
/// Rows of the scanned table per code of a set, or per group folded, that make a grouped scan and
/// its folds cost less than one more scan of the rows.
const ROWS_PER_CODE: Seam = Seam::new("storage::ROWS_PER_CODE", 8);

/// Rows a scan reads while one group is found among numbered ones ([`numbered`]).
const ROWS_PER_LOOKUP: Seam = Seam::new("storage::ROWS_PER_LOOKUP", 64);

/// Most codes of a set, over a table of `rows` rows, that become a grouping column.
pub(super) fn most_codes(rows: usize) -> usize {
    (rows / ROWS_PER_CODE.get()).max(bound(limit(MAX_SET_CARD, MAX_SET_CARD / 16), 8))
}

/// Most groups one aggregation over a table of `rows` rows folds together.
fn most_folded(rows: usize) -> usize {
    (rows / ROWS_PER_CODE.get()).max(bound(MAX_FOLD.get(), 4))
}

/// A distinct-values key: (column, filters by content, overrides, with the blank row).
type ValuesKey = (ColId, Vec<u64>, RelKey, bool);

/// A grouped distinct-values key: (column, grouping column, filters by content, overrides, the
/// [`Wanted`] grouping's fingerprint or 0).
type ByGroupKey = (ColId, ColId, Vec<u64>, RelKey, u64);

/// The groups of a list of combinations in the scans numbered so.
pub(super) type Numbers = (Arc<Numbered>, Arc<Vec<u32>>);

/// A grouping key of an aggregation ([`Engine::aggregate_storage`]): the column, the codes its
/// filters allow, its grouping, and those filters.
pub(super) type AggKey = (ColId, Vec<u32>, Arc<Lut>, Vec<Filter>);

/// Values of a column for each one a slicer keeps, and rows of the table scanned, from which its first choice is
/// a filter of the scan ([`Engine::first_choice`]).
const SLICED: Seam = Seam::new("storage::SLICED", 4);
const SLICED_ROWS: Seam = seam("storage::SLICED_ROWS", 1 << 18, 64);

/// Data ids from which a column of numbers is held one a row for its sums ([`Engine::held_by_value`]): their
/// table is past the second-level cache of a core.
const BY_VALUE_FROM: Seam = seam("storage::BY_VALUE_FROM", 1 << 17, 64);
/// Most rows for each id for that: beyond, the table is far smaller than the rows.
const BY_VALUE_ROWS: Seam = Seam::new("storage::BY_VALUE_ROWS", 32);
/// Rows from which a column whose codes are not compressed (a table of at most a million rows) has them so, however few its
/// numbers: the sums of a word a group ([`scan::SumScan`]) read compressed ids alone.
const BY_VALUE_PLAIN: Seam = seam("storage::BY_VALUE_PLAIN", 1 << 16, 32);

/// Whether the numbers of `d` are worth holding one a row for its sums.
fn worth_a_row(d: &ColData) -> bool {
    let (len, n) = (d.values.len(), d.codes.len());
    match d.codes.as_packed() {
        Some(p) => !p.is_lazy() && len > BY_VALUE_FROM.get().max(n / BY_VALUE_ROWS.get()),
        None => n >= BY_VALUE_PLAIN.get() || len > BY_VALUE_FROM.get().max(n / BY_VALUE_ROWS.get()),
    }
}

/// Groups of a scan that reads them whatever they are, and most of one that they are made for.
const MAX_BY_VALUE_GROUPS: usize = 1 << 14;
const MAX_BY_VALUE_GROUPS_MADE: usize = 1 << 23;

/// The numbers one a row of a column, when a scan of `groups` groups adds them up sooner than it looks each up: the words of the
/// groups are emptied once in so many rows ([`scan::ByValue::rows_a_word`]), which must cost no more than reading these.
fn by_value_serves(d: &DerivedSet, groups: usize) -> Option<&scan::ByValue> {
    let held = d.by_value.get()?.as_deref()?;
    let few = groups <= bound(MAX_BY_VALUE_GROUPS, 2);
    (few || groups as u64 <= held.rows_a_word()).then_some(held)
}

/// Most bytes of one grouped distinct-values bitmap ([`Engine::values_by_group`]).
const MAX_BY_GROUP_ENTRY: usize = 64 << 20;
/// Most bytes of the grouped distinct-values bitmaps kept before they are emptied.
const MAX_BY_GROUP_BYTES: usize = 256 << 20;

/// An iteration's results key: (rows address, the model columns their values are read as,
/// aggregation and column, base filters, overrides).
type EachKey = (usize, Vec<ColId>, (Agg, ColId), Vec<u64>, RelKey);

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
    /// Numbers between two, of columns of many.
    limits: Vec<Arc<limits::Limits>>,
    masks: Vec<Arc<Vec<bool>>>,
    /// Whether the table's virtual blank row is visible.
    pub blank: bool,
    /// The rows they keep, or where the next scan notes them ([`Engine::shared_rows`]).
    kept: Option<Arc<KnownRows>>,
    found: Option<Arc<scan::Found>>,
}

impl PredSet {
    pub(in crate::preview::general) fn all(rows: usize) -> PredSet {
        PredSet {
            rows,
            codes: Vec::new(),
            limits: Vec::new(),
            masks: Vec::new(),
            blank: true,
            kept: None,
            found: None,
        }
    }

    /// Keeps only the rows of `mask`.
    fn mask(&mut self, mask: Arc<Vec<bool>>) {
        (self.kept, self.found) = (None, None);
        self.masks.push(mask);
    }

    /// The filter `allowed` on `d`. Two of one column (its two bounds) are one: a scan makes the bits and the
    /// zones of each filter from all the values of its column, which may be as many as the rows.
    fn hold(&mut self, d: Arc<ColData>, allowed: Arc<Vec<bool>>) {
        let same =
            |(c, a): &&mut (Arc<ColData>, Arc<Vec<bool>>)| Arc::ptr_eq(c, &d) && a.len() == allowed.len();
        match self.codes.iter_mut().find(same) {
            Some((_, a)) if Arc::ptr_eq(a, &allowed) => {}
            Some((_, a)) => {
                let both = a.iter().zip(allowed.iter()).map(|(x, y)| x & y);
                *a = Arc::new(both.collect());
            }
            None => self.codes.push((d, allowed)),
        }
    }

    /// The filter `of`; two of one column are one.
    fn hold_limits(&mut self, of: &Arc<limits::Limits>) {
        for held in &mut self.limits {
            if let Some(both) = held.and(of) {
                *held = Arc::new(both);
                return;
            }
        }
        self.limits.push(Arc::clone(of));
    }

    /// The rows these filters keep, looked for among the few that some of them are known to keep: a condition of a
    /// measure beside the slicers reads the rows of these alone. `None`: there are none, or not few.
    fn among_known(
        &self,
        shared: &[(SharedKey, Shared)],
        (t, fps, rels): &SharedKey,
    ) -> Option<scan::RowSet> {
        if !self.limits.is_empty() {
            return None;
        }
        let known = shared.iter().filter_map(|((of, some, under), held)| {
            let fewer = of == t && under == rels && some.len() < fps.len();
            match held {
                Shared::Known(k) if fewer && some.iter().all(|f| fps.contains(f)) => Some(k),
                _ => None,
            }
        });
        let least = known.min_by_key(|k| k.set.len())?;
        if least.set.len().saturating_mul(FEW_AMONG.get()) > self.rows {
            return None;
        }
        let mut read = Vec::with_capacity(self.codes.len());
        for (d, allowed) in &self.codes {
            read.push((least.set.codes_of(d.codes.col())?, allowed));
        }
        let mut rows = least.set.iter();
        #[cfg(test)]
        AMONG_KNOWN.with(|n| n.set(n.get().saturating_add(1)));
        Some(least.set.among(|i| {
            let row = rows.next().unwrap_or(usize::MAX);
            let holds = |(codes, allowed): &(Vec<u32>, &Arc<Vec<bool>>)| {
                let code = codes.get(i).map_or(usize::MAX, |c| *c as usize);
                allowed.get(code).copied().unwrap_or(false)
            };
            read.iter().all(holds) && self.masks.iter().all(|m| m.get(row).copied().unwrap_or(false))
        }))
    }

    /// Keeps only the rows whose code in `d` is allowed. The rows known, or being noted, are those of the
    /// filters without this one ([`Engine::shared_rows`]): they are not read, nor noted, any more.
    pub(super) fn narrow(&mut self, d: Arc<ColData>, allowed: Arc<Vec<bool>>) {
        self.hold(d, allowed);
        self.kept = None;
        self.found = None;
    }

    /// [`PredSet::narrow`], as one filter with those on the same column: its rows are looked up once.
    fn narrow_same(&mut self, d: Arc<ColData>, allowed: Vec<bool>) {
        let mut allowed = allowed;
        self.codes.retain(|(c, a)| {
            let same = Arc::ptr_eq(c, &d) && a.len() == allowed.len();
            if same {
                allowed.iter_mut().zip(a.iter()).for_each(|(x, y)| *x &= *y);
            }
            !same
        });
        self.narrow(d, Arc::new(allowed));
    }

    /// Which codes of the column `d` each filter on it allows.
    fn allowed_of(&self, d: &Arc<ColData>) -> Vec<&[bool]> {
        let on = self.codes.iter().filter(|(c, _)| Arc::ptr_eq(c, d));
        on.map(|(_, a)| a.as_slice())
            .filter(|a| a.len() == d.values.len())
            .collect()
    }

    pub(in crate::preview::general) fn selection(&self) -> scan::Selection<'_> {
        // (a few of the codes of a large column: the others are passed over together)
        let any = |a: &[bool]| a.chunks(256).any(|c| c.iter().fold(false, |any, x| any | x));
        let mut none = self.codes.iter().any(|(_, a)| !any(a));
        let mut preds: Vec<scan::Pred<'_>> = self
            .codes
            .iter()
            .map(|(d, a)| scan::Pred {
                codes: d.codes.col(),
                allowed: a,
            })
            .collect();
        let mut spans = Vec::with_capacity(self.limits.len());
        for l in &self.limits {
            match l.span() {
                Some(s) => {
                    none |= s.ends.0 > s.ends.1 && s.below == 0;
                    spans.push(s);
                }
                None => preds.push(l.pred()),
            }
        }
        scan::Selection {
            rows: self.rows,
            preds,
            spans,
            masks: self
                .masks
                .iter()
                .map(|m| m.get(..self.rows).unwrap_or(m))
                .collect(),
            none,
            kept: self.kept.as_ref().map(|k| &k.set),
            found: self.found.as_deref(),
        }
    }
}

/// Fewest rows of a table whose rows kept by filters are shared: below, reading a filter's column
/// again costs no more.
const SHARED_ROWS_MIN: Seam = seam("storage::SHARED_ROWS_MIN", 1 << 16, 1);
/// Rows of the table for each row kept from which the rows kept are read alone
/// ([`Engine::few_rows_known`]).
const FEW_KNOWN: Seam = Seam::new("storage::FEW_KNOWN", 8);
/// Rows of the table for each row that some of the filters keep, from which those that all of them keep are looked for
/// among these ([`Engine::shared_rows`]).
const FEW_AMONG: Seam = Seam::new("storage::FEW_AMONG", 32);
/// Sets of rows noted in a row for nobody, after which only filters asked for before are noted.
const MAX_UNREAD: usize = 4;
/// Filters remembered as asked for once.
const MAX_ASKED: Seam = Seam::new("storage::MAX_ASKED", 64);
/// Most sets of rows kept.
const MAX_SHARED_ROWS: usize = 8;

/// The table, the fingerprints of the filters and the relationship overrides.
type SharedKey = (TabId, Vec<u64>, RelKey);

/// Rows of the table for each row kept from which the columns read there are held.
const FEW_HELD: Seam = Seam::new("storage::FEW_HELD", 3);
/// Times known rows are read before the columns read there are held.
const HELD_FROM: Seam = seam("storage::HELD_FROM", 1, 0);
/// Most bytes of the columns kept for one set of rows.
const MAX_KNOWN_BYTES: usize = 64 << 20;

/// The rows some filters keep and, where they are few, the codes of the columns read there.
struct KnownRows {
    set: scan::RowSet,
    /// How many times they were asked for since they are known.
    read: std::sync::atomic::AtomicUsize,
    columns: std::sync::Mutex<HashMap<ColId, Arc<Vec<u32>>>>,
}

impl KnownRows {
    fn new(set: scan::RowSet) -> KnownRows {
        KnownRows {
            set,
            read: Default::default(),
            columns: Default::default(),
        }
    }

    fn few(&self) -> bool {
        self.set.len().saturating_mul(FEW_HELD.get()) <= self.set.rows()
    }

    /// Bytes held.
    fn bytes(&self) -> usize {
        let columns = self.columns.lock().map_or(0, |c| c.len());
        self.set
            .bytes()
            .saturating_add(columns.saturating_mul(self.set.len()).saturating_mul(4))
    }

    /// The codes of `c`, whose data is `d`, in these rows: read once for the measures and the visuals
    /// that share them. `None`: they would take too much.
    fn codes(&self, c: ColId, d: &ColData) -> Option<Arc<Vec<u32>>> {
        let bytes = self.set.len().saturating_mul(4);
        let room = |held: usize| held.saturating_add(1).saturating_mul(bytes) <= MAX_KNOWN_BYTES;
        {
            let columns = self.columns.lock().ok()?;
            if let Some(codes) = columns.get(&c) {
                return Some(Arc::clone(codes));
            }
            if !room(columns.len()) {
                return None;
            }
        }
        // (read outside the lock: by a loop, which another question may wait for)
        let codes = Arc::new(self.set.codes_of(d.codes.col())?);
        let mut columns = self.columns.lock().ok()?;
        if room(columns.len()) {
            return Some(Arc::clone(columns.entry(c).or_insert(codes)));
        }
        Some(codes)
    }
}

/// The columns of a scan in the few rows known ([`KnownRows::codes`]).
struct FewCodes {
    keys: Vec<Arc<Vec<u32>>>,
    values: Arc<Vec<u32>>,
}

/// The rows some filters keep ([`Engine::shared_rows`]).
enum Shared {
    Noted(Arc<scan::Found>),
    Known(Arc<KnownRows>),
}

impl Shared {
    fn bytes(&self) -> usize {
        match self {
            Shared::Noted(f) => f.bytes(),
            Shared::Known(k) => k.bytes(),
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

/// A column an iterator's body is grouped by, the data of the column of the scanned table it is read
/// through, and the lookup table from the codes of that one (`None`: it is that column).
type BodyPart = (ColId, Arc<ColData>, Option<Arc<Lut>>);

/// The states `acc` of finer groups added into `coarse_n` groups, `map` the group of each; `None`:
/// states whose sum depends on the order (doubles). A state without a group (`usize::MAX`) is
/// dropped, from counts, exact sums, ranks and the rows of each value only.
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
    let sums = |v: &scan::Sums| {
        let (mut sums, mut counts) = (vec![0i128; coarse_n], vec![0u64; coarse_n]);
        for (g, (x, n)) in map.iter().zip(v.iter()) {
            if let (Some(s), Some(k)) = (sums.get_mut(*g), counts.get_mut(*g)) {
                *s = s.saturating_add(x);
                *k = k.wrapping_add(n);
            }
        }
        scan::Sums::new(sums, counts)
    };
    Some(match acc {
        Acc::Rows(v) => Acc::Rows(sum_u(v)),
        Acc::Blanks(b) => Acc::Blanks(scan::BlankCounts {
            nonblank: sum_u(&b.nonblank),
            blank: sum_u(&b.blank),
        }),
        Acc::Cur(v) => Acc::Cur(sums(v)),
        Acc::Int(v) => Acc::Int(sums(v)),
        Acc::Real(grid, v) => Acc::Real(*grid, sums(v)),
        Acc::Moments(grid, v) => {
            let mut all = vec![scan::Moments::default(); coarse_n];
            for (g, m) in map.iter().zip(v) {
                if let Some(a) = all.get_mut(*g) {
                    a.merge(m);
                }
            }
            Acc::Moments(*grid, all)
        }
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
        Acc::Distinct(d) => Acc::Distinct(d.coarsen(map, coarse_n, MAX_ENTRY_BYTES)?),
        Acc::Sparse(s) => Acc::Sparse(s.coarsen(map, coarse_n)?),
        Acc::Hist(h, _) => {
            let mut out = scan::Histogram::new(coarse_n, h.card, MAX_HISTOGRAM.max(h.counts.len()))?;
            // the fine groups of each coarse one (some are of none)
            let mut of: Vec<Vec<usize>> = vec![Vec::new(); coarse_n];
            for (f, g) in map.iter().enumerate() {
                if let Some(of) = of.get_mut(*g) {
                    of.push(f);
                }
            }
            for (of, own) in of.iter().zip(out.counts.chunks_mut(h.card.max(1))) {
                scan::pool::parts(own, of.len(), |from, own| {
                    for f in of {
                        let fine = h.group(*f).get(from..).unwrap_or(&[]);
                        for (a, b) in own.iter_mut().zip(fine) {
                            *a = a.wrapping_add(*b);
                        }
                    }
                })?;
            }
            Acc::Hist(out, Found::default())
        }
        Acc::Counts(k, _) => Acc::Hist(found::lists_together(k, map, coarse_n)?, Found::default()),
        Acc::Numbers(..) | Acc::Value(_) | Acc::Values(_) => return None,
    })
}

/// How the rows of a scanned table map to the codes of a grouping column.
#[derive(Debug)]
pub(super) struct Lut {
    /// The scanned table's column whose codes are mapped (the column itself when it is the
    /// table's own).
    col: ColId,
    /// Its code → the grouping column's code; `None`: the same codes.
    map: Option<CodeMap>,
    /// Codes of the grouping column.
    pub(super) card: usize,
    /// The rows' codes are these numbers instead, for the rows they were made for
    /// (`preview_eval_numbered.rs`).
    ids: Option<Arc<scan::Combined>>,
    /// What it groups by when that is not the grouping column's codes (0: it is), for a cache key.
    fp: u64,
    /// [`Lut::one_each`], once asked.
    one_each: std::sync::OnceLock<bool>,
}

impl Lut {
    /// The codes that lead to another table's column (none: the column is the scanned table's).
    pub(super) fn keys(&self) -> usize {
        self.map.as_deref().map_or(0, |m| m.len())
    }

    /// The codes of the scanned table's own column `col`, `card` of them.
    fn own(col: ColId, card: usize) -> Lut {
        Lut {
            col,
            map: None,
            card,
            ids: None,
            fp: 0,
            one_each: Default::default(),
        }
    }

    /// Makes its codes, when they are not.
    pub(super) fn make(&self) {
        let _ = self.map.as_deref();
    }

    /// The grouping column's code by its code; `None`: the same.
    fn map_codes(&self) -> Option<&[u32]> {
        self.map.as_deref()
    }

    /// The scanned table's column it reads.
    pub(super) fn reads(&self) -> ColId {
        self.col
    }

    /// Whether the codes of that column are those of the grouping column.
    fn reads_itself(&self) -> bool {
        self.map.is_none() && !self.numbers_rows()
    }

    /// The codes `codes` of that column made those of the grouping column.
    pub(super) fn grouped(&self, codes: &mut [u32]) {
        if let Some(map) = &self.map {
            for c in codes {
                *c = map.at(*c);
            }
        }
    }

    /// Whether its codes are numbers made for the rows or for several columns read as one, not the codes
    /// of the grouping column: what knows a column by its codes cannot take them.
    pub(super) fn numbers_rows(&self) -> bool {
        self.ids.is_some() || self.fp != 0
    }

    /// Whether its codes are numbers made for the rows, which no column's codes tell: they are not read through a column.
    pub(super) fn has_ids(&self) -> bool {
        self.ids.is_some()
    }

    /// A key of a scan by it, `d` being its column.
    pub(super) fn part<'a>(&'a self, d: &'a ColData) -> scan::KeyPart<'a> {
        scan::KeyPart {
            codes: match &self.ids {
                Some(ids) => scan::Col::Plain(ids.ids()),
                None => d.codes.col(),
            },
            lut: self.map.as_deref(),
            card: self.card,
        }
    }

    /// [`Lut::one_each`], a code 0 (a key without a row, a blank) from code 0 alone.
    pub(super) fn one_key_each(&self) -> bool {
        let codes = self.map.as_deref().unwrap_or_default();
        !codes.is_empty() && codes.iter().skip(1).all(|c| *c != 0) && self.one_each()
    }

    /// Whether each code of the grouping column comes from one code of `col` at most (a key and the
    /// foreign key that names it), so that a row of the one tells the other. Code 0 aside.
    fn one_each(&self) -> bool {
        *self.one_each.once(|| {
            let mut met = vec![false; self.card];
            let codes = self.map.as_deref().unwrap_or_default();
            codes.iter().filter(|c| **c != 0).all(|c| {
                met.get_mut(*c as usize)
                    .is_none_or(|m| !std::mem::replace(m, true))
            })
        })
    }
}

/// The codes of a grouping column an export asks for ([`Engine::wanted`]): a grouped scan by that
/// column numbers their groups `1..card` and puts the rows of every other code in group 0, so
/// its states and its cached result hold a group per code asked for instead of one per code of
/// the column (30,000 customers of 1,000,000 at 10 M rows). The groups asked for hold the same
/// rows, so their values are the same, whatever the aggregation; a code that is not asked for
/// (a measure's filter on another customer) is read from the scan by every code.
#[derive(Clone)]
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
            map: Some(map.into()),
            card: self.card,
            ids: None,
            fp: 0,
            one_each: Default::default(),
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
    Cur(scan::Sums),
    /// Exact sums of whole numbers and their counts.
    Int(scan::Sums),
    /// Exact sums of real numbers, as multiples of the last bit of their column's values, and their counts.
    Real(scan::Grid, scan::Sums),
    /// How many numbers each group has, their exact sum and that of their squares, in the
    /// units of their column's grid.
    Moments(Scale, Vec<scan::Moments>),
    /// The rows of each code, and what the aggregations read from them gave.
    Hist(scan::Histogram, Found),
    /// The same as lists of the codes met, where groups and codes are too many for a histogram, or
    /// more than the rows ([`found::lists_cost_less`]).
    Counts(scan::ValueCounts, Found),
    /// The numbers of each group in no order, for a median or a percentile of each group alone
    /// ([`Engine::numbers_by_group`]).
    Numbers(found::Numbers, Found),
    /// The aggregation over the whole column (one group), from its rows per code.
    Value(V),
    /// Each group's result, whose rows cannot be added to another's (`preview_eval_blocks.rs`).
    Values(Vec<V>),
}

struct Entry {
    /// Codes of each grouping column, in key order.
    cards: Vec<usize>,
    /// How its groups are numbered, when they are not every combination of those codes.
    by: Option<Arc<Numbered>>,
    acc: Acc,
}

impl Entry {
    #[inline]
    fn group(&self, codes: &[u32]) -> Option<usize> {
        if let Some(by) = &self.by {
            return numbered_group(by, codes);
        }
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

    /// Its grouping columns.
    fn columns(&self) -> usize {
        self.by.as_ref().map_or(self.cards.len(), |by| by.columns())
    }

    /// The code of each grouping column in group `g`, into `out` ([`Numbered::codes`]).
    fn codes(&self, g: usize, w: &mut numbered::Work, out: &mut [u32]) {
        match &self.by {
            Some(by) => by.codes(g, w, out),
            None => iterx::decode(&self.cards, g, out),
        }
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
        groups_of(sets, |combo| self.group(combo))
    }
}

/// The groups `group` gives of every combination of the codes `sets` allows of each grouping column.
fn groups_of(sets: &[Vec<u32>], group: impl Fn(&[u32]) -> Option<usize>) -> Vec<usize> {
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
        if let Some(g) = group(&combo) {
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

/// The group of `codes` in a scan numbered `by` (a call of its own, so that [`Entry::group`] stays small
/// in the loops over many cells).
#[inline(never)]
fn numbered_group(by: &Numbered, codes: &[u32]) -> Option<usize> {
    by.group(|k| codes.get(k).copied())
}

/// Most conditions of [`Store::conditions`].
const MAX_CONDITIONS: usize = 64;

/// The part of the kept results their codes may take.
const CONDITIONS_SHARE: usize = 8;

/// Most keys of [`Store::refused`].
const MAX_REFUSED: usize = 4096;

/// A column, the codes its filters allow, ascending, and those filters.
type FilterSet = (ColId, Vec<u32>, Vec<Filter>);

/// Adds the filter `f`, on the codes `set` of column `g`, to `sets`.
fn add_set(sets: &mut Vec<FilterSet>, g: ColId, set: Vec<u32>, f: &Filter) {
    match sets.iter_mut().find(|(k, _, _)| *k == g) {
        Some((_, kept, fs)) => {
            // both ascending
            kept.retain(|code| set.binary_search(code).is_ok());
            fs.push(f.clone());
        }
        None => sets.push((g, set, vec![f.clone()])),
    }
}

/// The bits set in a bitmap of codes, ascending.
fn codes_in(bits: &[u64]) -> Vec<u32> {
    let mut out = Vec::with_capacity(bits.iter().map(|w| w.count_ones() as usize).sum());
    for (k, word) in (0u32..).zip(bits) {
        let mut b = *word;
        while b != 0 {
            out.push(k.saturating_mul(64).saturating_add(b.trailing_zeros()));
            b &= b - 1;
        }
    }
    out
}

/// The codes a filter allows, ascending.
fn codes_of(allowed: &[bool]) -> Vec<u32> {
    (0u32..)
        .zip(allowed)
        .filter(|(_, ok)| **ok)
        .map(|(code, _)| code)
        .collect()
}

/// Whether the groups `keys` select are few enough to fold, over a table of `rows` rows, in a scan
/// they group with `own` more groups.
fn folds(keys: &[AggKey], own: usize, rows: usize) -> bool {
    let groups = keys
        .iter()
        .try_fold(own, |a, (_, _, l, _)| a.checked_mul(l.card.max(1)));
    let most = match numbered::every(groups, 8, rows) {
        true => most_folded(rows),
        // (each is looked for among the numbers)
        false => (rows / ROWS_PER_LOOKUP.get()).max(bound(MAX_FOLD.get(), 4)),
    };
    keys.iter()
        .try_fold(1usize, |a, (_, set, _, _)| a.checked_mul(set.len().max(1)))
        .is_some_and(|f| f <= most)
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

/// Groups a scan could have, for each row its filters leave, from which only the combinations those
/// rows hold are given one.
const GROUPS_PER_ROW_LEFT: Seam = Seam::new("storage::GROUPS_PER_ROW_LEFT", 8);

/// What the grouped scan of [`Engine::vector_plan`] needs to be computed a range of groups at a
/// time ([`Engine::range_entry`]; `docs/dev/memory-and-files.md`, "Groupings by ranges"), when its states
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
#[derive(Debug, Clone, Copy, Default)]
pub(super) enum Quick {
    #[default]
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
    #[inline]
    pub(super) fn group_of(&self, combo: &[u32]) -> Option<usize> {
        if let Some(by) = &self.entry.by {
            return self.numbered_group(by, combo);
        }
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

    /// (a call of its own, so that [`VecPlan::group_of`] stays small in the loops over many groups)
    #[inline(never)]
    fn numbered_group(&self, by: &Numbered, combo: &[u32]) -> Option<usize> {
        by.group(|k| combo.get(*self.pos.get(k)?).copied())
    }

    /// The only grouping column that decides its groups, by position, and its codes: a group is one
    /// of them. `None`: there are several, or the groups are numbered.
    pub(super) fn one_column(&self) -> Option<(usize, usize)> {
        match (self.pos.as_slice(), self.entry.cards.as_slice()) {
            ([p], [card]) if self.entry.by.is_none() => Some((*p, (*card).max(1))),
            _ => None,
        }
    }

    /// [`VecPlan::group_of`] the combination `i` of `combos`, known when they were listed from the
    /// groups of this scan.
    #[inline]
    pub(super) fn group_at(&self, combos: &Combos, i: usize) -> Option<usize> {
        match &self.entry.by {
            None => self.group_of(combos.get(i)?),
            Some(_) => self.numbered_at(combos, i),
        }
    }

    #[inline(never)]
    fn numbered_at(&self, combos: &Combos, i: usize) -> Option<usize> {
        match self.listed(combos.numbers.as_ref()) {
            Some(groups) => groups.get(i).map(|g| *g as usize),
            None => self.group_of(combos.get(i)?),
        }
    }

    /// The groups of a list of combinations, when `numbers` are of this scan.
    pub(super) fn listed<'a>(&self, numbers: Option<&'a Numbers>) -> Option<&'a [u32]> {
        let (of, groups) = numbers?;
        let own = self.entry.by.as_ref()?;
        Arc::ptr_eq(own, of).then_some(groups)
    }

    /// Whether its values are counted in units, Currency's or ones ([`Quick::Cur`],
    /// [`Quick::Whole`]).
    pub(super) fn in_units(&self) -> bool {
        match self.entry.acc {
            Acc::Cur(_) => true,
            Acc::Int(_) => self.agg != Agg::Avg,
            _ => false,
        }
    }

    /// How many rows gave a value to group `g` of a sum, an average or a count; `None`: the scan does not
    /// tell.
    pub(super) fn rows_held(&self, g: Option<usize>) -> Option<u64> {
        let Some(g) = g else {
            return Some(0);
        };
        let at = |v: &[u64]| v.get(g).copied().unwrap_or(0);
        match &self.entry.acc {
            Acc::Rows(v) => Some(at(v)),
            Acc::Blanks(b) => Some(at(&b.nonblank)),
            Acc::Cur(sums) | Acc::Int(sums) | Acc::Real(_, sums) => Some(sums.get(g).1),
            Acc::Moments(_, v) => Some(v.get(g).map_or(0, scan::Moments::count)),
            _ => None,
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
            Acc::Cur(sums) => {
                let (total, count) = sums.get(g);
                if count == 0 {
                    return Some(Quick::Blank);
                }
                match self.agg {
                    Agg::Avg => currency::div_round(total, i128::from(count)),
                    _ => i64::try_from(total).ok(),
                }
                .map(Quick::Cur)
            }
            Acc::Int(sums) => {
                let (total, count) = sums.get(g);
                if count == 0 {
                    return Some(Quick::Blank);
                }
                match self.agg {
                    Agg::Avg => Some(Quick::Num(total as f64 / count as f64)),
                    _ => i64::try_from(total).ok().map(Quick::Whole),
                }
            }
            Acc::Real(grid, sums) => {
                let (total, count) = sums.get(g);
                if count == 0 {
                    return Some(Quick::Blank);
                }
                let total = grid.value(total);
                let x = match self.agg {
                    Agg::Avg => total / count as f64,
                    _ => total,
                };
                (!x.is_nan()).then_some(Quick::Num(x))
            }
            _ => None,
        }
    }

    /// [`VecPlan::quick`] of a count of different values or of blanks, which reads the group's own list.
    pub(super) fn counted(&self, g: Option<usize>) -> Option<Quick> {
        let Some(g) = g else {
            return Some(Quick::Blank);
        };
        let at = |v: &[u64]| v.get(g).copied().unwrap_or(0);
        let different = |(n, blank): (u64, bool)| match self.agg {
            Agg::DistinctNoBlank => n.saturating_sub(u64::from(blank)),
            _ => n,
        };
        let n = match &self.entry.acc {
            Acc::Blanks(b) if self.agg == Agg::CountBlank => at(&b.blank),
            Acc::Blanks(b) => at(&b.nonblank),
            Acc::Sparse(s) => different(s.count(g)),
            Acc::Distinct(s) => different(s.count(g)),
            _ => return None,
        };
        Some(match n {
            0 => Quick::Blank,
            n => Quick::Num(n as f64),
        })
    }
}

/// Most values of a column whose blanks are counted through a table of two codes.
const MANY_CODES: usize = 1 << 20;

/// The aggregation whose state of each group gives `agg` too ([`Engine::value_of`]): a sum counts its
/// values, the first and the last one are found together, a median is found where every value is. Over no grouping (`grouped`) a `MIN` or a
/// `MAX` is a value, and so is any aggregation that no filter (`filtered`) narrows either.
pub(in crate::preview::general) fn state_of(agg: Agg, grouped: bool, filtered: bool) -> Agg {
    match agg {
        _ if !grouped && !filtered => agg,
        Agg::Max if grouped => Agg::Min,
        Agg::Avg => Agg::Sum,
        Agg::DistinctNoBlank => Agg::Distinct,
        Agg::CountBlank => Agg::Count,
        _ if grouped => agg.state(),
        _ => agg,
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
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

/// The grouped scans that evaluations beside one another make for all of them, by the model and data and their key.
#[derive(Default)]
pub(in crate::preview) struct Scans(Making<(u64, EntryKey), Entry, 3>);

/// One of them that this evaluation makes.
type MyScan<'t> = Mine<'t, (u64, EntryKey), Entry, 3>;

impl Scans {
    pub(in crate::preview) fn clear(&self) {
        self.0.clear();
    }

    /// Tests: how many wait for a scan now, and how many were taken from another evaluation.
    #[cfg(test)]
    pub(in crate::preview) fn waiting_and_taken(&self) -> (usize, u64) {
        (self.0.waiting(), self.0.taken())
    }

    /// Tests: the scans made from now on stay held, as by an evaluation beside.
    #[cfg(test)]
    pub(in crate::preview) fn hold(&self) {
        *self.0.kept.lock().unwrap() = Some(Vec::new());
    }

    /// Tests: how many are held since.
    #[cfg(test)]
    pub(in crate::preview) fn held(&self) -> usize {
        self.0.kept.lock().unwrap().as_ref().map_or(0, Vec::len)
    }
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
    /// It did so with tables of its own alone, none named like one of the model: what is kept of the model's tables is of use.
    pub(super) beside: bool,
    /// Fingerprint of this evaluation's measures, in the keys of results kept by text.
    pub(super) measures: u64,
    entries: entries::Entries,
    /// The column each table's rows are counted by ([`Engine::counted_col`]).
    pub(super) counted: HashMap<TabId, ColId>,
    /// The filters columns had in queries of one value ([`Engine::filters_alone`]).
    pub(super) alone: super::onecell::Alone,
    /// The rows filters keep, the last ones read first ([`Engine::shared_rows`]).
    shared: Vec<(SharedKey, Shared)>,
    /// The filters asked for lately, by their hash, the last ones at the end.
    asked: std::collections::VecDeque<u64>,
    /// The choice of a slicer on each column of the tables scanned: `None` once another one was met
    /// ([`Engine::first_choice`]).
    slicers: HashMap<(TabId, ColId), Option<u64>>,
    /// The filters of each column of the tables scanned in the last question ([`Engine::by_choices`]).
    choices: HashMap<(TabId, ColId), refold::Choices>,
    /// Sets of rows noted since one was asked for again.
    unread: usize,
    /// How many sets of rows were known so far ([`Shared::Known`]).
    known_rows: usize,
    /// The groupings asked under one value of another column ([`Engine::of_a_family`]).
    families: HashMap<EntryKey, families::Asked>,
    /// The combinations that the rows of a grouped scan hold ([`Engine::numbered`]), and their bytes.
    numbered: HashMap<numbered::NumberedKey, Arc<Numbered>>,
    /// Those of columns that one of them tells, with the key of the scan ([`Engine::told_alone`]).
    told: HashMap<numbered::NumberedKey, (numbered::Keys, Arc<Numbered>)>,
    /// The bytes of both.
    numbered_bytes: usize,
    /// Long lists of the combinations of a grouping ([`Engine::keep_listed`]), and their bytes.
    pub(super) listed: HashMap<super::held::ListKey, Arc<super::held::Listed>>,
    listed_bytes: usize,
    /// Sums of terms the grouped scans do not surely give ([`Engine::terms_entry`]).
    refused: std::collections::HashSet<EntryKey>,
    bytes: usize,
    luts: HashMap<(TabId, ColId, RelKey), Option<Arc<Lut>>>,
    reach: HashMap<(TabId, RelKey), Arc<Vec<bool>>>,
    /// Grouping columns numbered together ([`Engine::fusion`]), and their bytes.
    fusions: HashMap<fused::FusionKey, Arc<fused::Fusion>>,
    fusion_bytes: usize,
    /// What the keys of many-to-many relationships lead to ([`Engine::fanned_plan`]).
    fans: fan::Fans,
    /// The codes the conditions on columns of many values keep ([`Engine::kept_condition`]), and
    /// their bytes.
    conditions: HashMap<String, Filter>,
    /// The filters made to keep the rows of several others ([`Engine::is_wider`]), by their fingerprints.
    wider: HashMap<u64, Filter>,
    condition_bytes: usize,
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
    /// Iterators computed for the contexts that differ by a few codes ([`Engine::iterate_shared`]).
    iterated: itershared::Iterated,
    /// Members folded by cell ([`Engine::per_cell`]): a few, of few cells.
    folds: HashMap<cells::percell::FoldKey, Arc<cells::percell::Folded>>,
    /// Sorted values `RANKX` ranks among ([`Engine::rank_values`]), keyed as `iters`.
    ranks: HashMap<(String, Vec<u64>, RelKey), Arc<Ranked>>,
    /// The rows of a table that have equal rows ([`Engine::equal_rows`]).
    equal: HashMap<TabId, Option<Arc<super::rowmeasure::EqualRows>>>,
    /// Bytes of cached aggregations before the cache is emptied (0: [`MAX_CACHE_BYTES`]); a
    /// memory budget sets a quarter of it (`docs/dev/memory-and-files.md`, "What is dropped first, and how it comes
    /// back").
    pub(super) cap: usize,
    /// Content hashes of the bitmaps of filters, by address (the bitmap is kept alive).
    fps: HashMap<usize, (Arc<Vec<bool>>, u64)>,
    /// Its bytes ([`Store::approx_bytes`]), reserved against the process' memory limit (lot 5):
    /// counted as they are kept, within its cap.
    pub(in crate::preview) res: bicraft_mem::Reservation,
    /// Bytes lent by the main state, which counts them ([`lent`]), and what there was then.
    lent: usize,
    began: Option<lent::Shape>,
}

impl Store {
    fn cap(&self) -> usize {
        if self.cap == 0 {
            MAX_CACHE_BYTES
        } else {
            self.cap.min(MAX_CACHE_BYTES)
        }
    }

    /// Bytes it holds, roughly: the cached aggregations, the kept tables' cells and the codes of
    /// lookup tables, `ALL` tables and distinct values.
    pub(in crate::preview) fn approx_bytes(&self) -> usize {
        let codes: usize = self.all.values().flatten().map(|c| c.len()).sum();
        let equal: usize = self.equal.values().flatten().map(|e| e.rows.len()).sum();
        let values: usize = self.values.values().map(|c| c.len()).sum();
        self.bytes
            .saturating_add(self.kept_combinations())
            .saturating_add(self.table_cells.saturating_mul(std::mem::size_of::<V>()))
            .saturating_add(codes.saturating_add(values).saturating_mul(4))
            .saturating_add(equal.saturating_mul(8))
            .saturating_add(self.by_group_bytes)
            .saturating_add(self.lut_bytes())
            .saturating_add(self.fusion_bytes)
            .saturating_add(self.fans.bytes)
            .saturating_add(self.condition_bytes)
            .saturating_add(self.iterated.bytes)
            .saturating_add(
                self.folds
                    .values()
                    .map(|f| std::mem::size_of_val(f.as_slice()))
                    .sum(),
            )
            .saturating_add(self.shared.iter().map(|(_, s)| s.bytes()).sum())
    }

    /// Whether the filters `key` were asked for among the last [`MAX_ASKED`], which they now are.
    fn asked_before(&mut self, key: &SharedKey) -> bool {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut h);
        let h = h.finish();
        if self.asked.contains(&h) {
            return true;
        }
        if self.asked.len() >= MAX_ASKED.get() {
            self.asked.pop_front();
        }
        self.asked.push_back(h);
        false
    }

    /// Bytes of the lookup tables of many-to-one paths.
    fn lut_bytes(&self) -> usize {
        let of = |l: &Arc<Lut>| l.map.as_ref().map_or(0, CodeMap::len).saturating_mul(4);
        self.luts.values().flatten().map(of).sum()
    }

    /// Keeps the aggregation `e` (of `bytes` bytes) under `key`, the largest ones kept before it
    /// going first when they are more than the cache holds together: a total or a sum by month,
    /// which answers a visual without reading a column again, is not worth less than a sum by
    /// customer a thousand times its size.
    fn keep_entry(&mut self, key: impl Into<Arc<EntryKey>>, e: Arc<Entry>, bytes: usize) {
        let cap = self.room();
        if self.bytes.saturating_add(bytes) > cap {
            // (room for some more, so that each is not looked at again for the next one; one larger
            // than the cache alone leaves the small ones half of it, and goes after the query)
            self.shrink_entries((cap / 4).saturating_mul(3).saturating_sub(bytes).max(cap / 2));
        }
        self.bytes = self.bytes.saturating_add(bytes);
        self.entries.insert(key, e);
    }

    /// Keeps the numbers `by` (of `bytes` bytes) of the combinations a grouping's rows hold under `key`:
    /// all of them take at most half of the cache, where the aggregations by them are.
    fn keep_numbered(&mut self, key: numbered::NumberedKey, by: Arc<Numbered>, bytes: usize) {
        if self.kept_combinations().saturating_add(bytes) > self.cap() / 2 {
            self.drop_numbered();
        }
        self.numbered_bytes = self.numbered_bytes.saturating_add(bytes);
        self.numbered.insert(key, by);
        self.shrink_entries(self.room());
    }

    /// The same for a grouping whose columns one of them tells, with its key.
    fn keep_told(&mut self, key: numbered::NumberedKey, made: (numbered::Keys, Arc<Numbered>), bytes: usize) {
        if self.kept_combinations().saturating_add(bytes) > self.cap() / 2 {
            self.drop_numbered();
        }
        self.numbered_bytes = self.numbered_bytes.saturating_add(bytes);
        self.told.insert(key, made);
        self.shrink_entries(self.room());
    }

    /// Keeps the list `l` (of `bytes` bytes) of a grouping's combinations under `key`, in the same
    /// half of the cache as the numbers, which it may hold: the lists kept before it make room for
    /// it, the numbers do not.
    pub(super) fn keep_list(&mut self, key: super::held::ListKey, l: Arc<super::held::Listed>, bytes: usize) {
        let most = self.cap() / 2;
        // (one that would not fit alone drops none)
        if self.numbered_bytes.saturating_add(bytes) > most {
            return;
        }
        if self.kept_combinations().saturating_add(bytes) > most {
            self.drop_lists();
        }
        self.listed_bytes = self.listed_bytes.saturating_add(bytes);
        self.listed.insert(key, l);
        self.shrink_entries(self.room());
    }

    /// Bytes of the numbers and of the lists of combinations.
    fn kept_combinations(&self) -> usize {
        self.numbered_bytes.saturating_add(self.listed_bytes)
    }

    /// Bytes the cached aggregations may take.
    fn room(&self) -> usize {
        self.cap().saturating_sub(self.kept_combinations())
    }

    fn drop_lists(&mut self) {
        self.listed.clear();
        self.listed_bytes = 0;
    }

    /// Drops the numbered combinations, and the lists and aggregations by them, which hold them too.
    fn drop_numbered(&mut self) {
        self.drop_lists();
        self.numbered.clear();
        self.told.clear();
        self.numbered_bytes = 0;
        self.entries.retain(|e| e.by.is_none());
        self.bytes = self.entries.values().map(|e| entry_bytes(e)).sum();
    }

    /// Drops the largest cached aggregations until they take at most `most` bytes.
    fn shrink_entries(&mut self, most: usize) {
        if self.bytes <= most {
            return;
        }
        let mut sizes: Vec<usize> = self.entries.values().map(|e| entry_bytes(e)).collect();
        sizes.sort_unstable();
        // the smallest that fit together stay
        let (mut kept, mut limit) = (0usize, None);
        for b in sizes {
            if kept.saturating_add(b) > most {
                break;
            }
            kept = kept.saturating_add(b);
            limit = Some(b);
        }
        let mut left = most;
        self.entries.retain(|e| {
            let b = entry_bytes(e);
            let stays = limit.is_some_and(|l| b <= l) && b <= left;
            if stays {
                left = left.saturating_sub(b);
            }
            stays
        });
        self.bytes = most.saturating_sub(left);
    }

    /// Holds the caches to `most` bytes, for the memory budget. The kept tables, which hold again
    /// what aggregations hold, go before the small aggregations, the large ones before both; the
    /// lookup tables and the rest go last. Returns the bytes left.
    pub(in crate::preview) fn shrink_to(&mut self, most: usize) -> usize {
        if self.approx_bytes() > most {
            self.shrink_to_in_place(most);
            self.res.set(self.approx_bytes().saturating_sub(self.lent));
        }
        self.approx_bytes()
    }

    /// [`Store::shrink_to`], its reservation left as it is but where everything goes.
    fn shrink_to_in_place(&mut self, most: usize) {
        if self.approx_bytes() > most {
            let rest = |s: &Store| s.approx_bytes().saturating_sub(s.bytes);
            if rest(self) > most / 2 {
                self.tables.clear();
                self.table_cells = 0;
                self.by_group.clear();
                self.by_group_bytes = 0;
                self.all.clear();
                self.drop_numbered();
            }
            self.shrink_entries(most.saturating_sub(rest(self)));
            if self.approx_bytes() > most {
                self.drop_caches();
            }
        }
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
        self.fans.apart.clear();
    }

    /// The reservation follows the bytes kept; what does not fit under the memory limit is dropped
    /// (the caches are computed again when needed).
    pub(in crate::preview) fn sync_res(&mut self) {
        let b = self.approx_bytes().saturating_sub(self.lent);
        let have = self.res.bytes();
        if b > have && self.res.try_grow(b.saturating_sub(have)).is_err() {
            self.drop_caches();
            return;
        }
        self.res.set(b);
    }

    /// Drops the results of scans, those a query reserves as such ([`super::Engine::keep_result`]): what is kept of each column
    /// stays, for its room is reserved until the end of the query.
    pub(super) fn drop_results(&mut self) {
        self.entries.clear();
        self.families.clear();
        self.bytes = 0;
        self.drop_numbered();
        self.fans = fan::Fans::default();
        self.conditions.clear();
        self.condition_bytes = 0;
        let left = self.approx_bytes().saturating_sub(self.lent);
        self.res.set(left.min(self.res.bytes()));
    }

    /// Frees about `want` bytes of its reservation: the largest results first, those that took as long to compute as small
    /// ones for more room, and a quarter of what it holds at least, so that many small wants do not each go through them all.
    /// All goes where that is not enough, or where another state counts a part of it. Returns the bytes released.
    pub(in crate::preview) fn give_way(&mut self, want: usize) -> usize {
        let held = self.res.bytes();
        let less = want.max(held / 4);
        if self.lent > 0 || less > held / 2 {
            return self.drop_caches();
        }
        // (what the evaluation that runs added is held by reservations of its own: it is never counted twice here)
        self.shrink_to_in_place(held.saturating_sub(less));
        self.res.shrink_to(self.approx_bytes());
        held.saturating_sub(self.res.bytes())
    }

    /// Drops the cached results (what `dax.clear_cache` drops), for memory: they are computed
    /// again when needed. Returns the bytes released from its reservation.
    pub(in crate::preview) fn drop_caches(&mut self) -> usize {
        let before = self.res.bytes();
        self.entries.clear();
        self.counted.clear();
        self.alone.clear();
        self.shared.clear();
        self.asked.clear();
        self.families.clear();
        self.unread = 0;
        self.numbered.clear();
        self.told.clear();
        self.numbered_bytes = 0;
        self.listed.clear();
        self.listed_bytes = 0;
        self.refused.clear();
        self.bytes = 0;
        self.all.clear();
        self.all_tabs.clear();
        self.tables.clear();
        self.table_cells = 0;
        self.values.clear();
        self.by_group.clear();
        self.by_group_bytes = 0;
        self.fusions.clear();
        self.fusion_bytes = 0;
        self.fans = fan::Fans::default();
        self.conditions.clear();
        self.wider.clear();
        self.condition_bytes = 0;
        self.iters.clear();
        self.iterated = itershared::Iterated::default();
        self.folds.clear();
        self.ranks.clear();
        self.equal.clear();
        self.luts.clear();
        self.lent = 0;
        self.res.set(0);
        before
    }
}

#[cfg(test)]
thread_local! {
    /// How many times this thread listed the combinations of a table's rows (tests).
    pub(in crate::preview) static LISTINGS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

impl Engine<'_, '_> {
    pub(super) fn store_mut(&mut self) -> Result<&mut Store, Fail> {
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
                    p.hold(d, Arc::clone(a));
                }
                FKind::Limits(l) => {
                    p.blank &= l.blank();
                    p.hold_limits(l);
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
                    p.hold(d, Arc::new(a));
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
                FKind::Row(r) if (*r as usize) < n => {
                    p.blank &= self.row_keeps_blank(f, *r, n)?;
                    for (c, code) in self.row_codes_of(f, *r)? {
                        let d = self.col(c)?;
                        let mut a = vec![false; d.values.len()];
                        if let Some(s) = a.get_mut(code as usize) {
                            *s = true;
                        }
                        p.hold(d, Arc::new(a));
                    }
                }
                FKind::Row(r) => p.masks.push(Arc::new(self.row_mask(f, *r, n)?)),
                FKind::Together(k) => {
                    let m = self.together_mask(fc, t, k, n)?;
                    p.blank &= m.last().copied().unwrap_or(false);
                    p.masks.push(Arc::new(m));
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
            let from_keys = match t_is_from {
                true => self.keys_kept(fc, other, r, &mut visited)?,
                false => None,
            };
            let (tc, t_ok, t_blank) = match from_keys {
                Some(kept) => kept,
                None => {
                    let Some(sub) = self.mask_from(fc, other, Some(r), &mut visited, 1)? else {
                        continue;
                    };
                    self.propagate_codes(r, !t_is_from, &sub)?
                }
            };
            any = true;
            p.blank &= t_blank;
            let d = self.col(tc)?;
            p.codes.push((d, Arc::new(t_ok)));
        }
        if let Some(m) = self.across_mask(fc, t)? {
            any = true;
            p.blank &= m.last().copied().unwrap_or(false);
            p.masks.push(m);
        }
        if any && n >= SHARED_ROWS_MIN.get() {
            self.shared_rows(fc, t, &mut p)?;
        }
        Ok(any.then_some(p))
    }

    /// Whether the rows of `t` that the filters of `fc` keep are known, and so few that reading them
    /// costs less than a scan of the table that would serve other filters too.
    pub(super) fn few_rows_known(&mut self, fc: &FCtx, t: TabId) -> Result<bool, Fail> {
        if self.store.as_ref().is_none_or(|s| s.shared.is_empty()) {
            return Ok(false);
        }
        let reach = self.reach(fc, t)?;
        let mut fps = Vec::with_capacity(fc.filters.len());
        for f in &fc.filters {
            if reach.get(f.table).copied().unwrap_or(true) {
                fps.push(self.filter_fp(f)?);
            }
        }
        fps.sort_unstable();
        let key = (t, fps, rel_key(fc));
        let shared = &mut self.store_mut()?.shared;
        let Some((_, held)) = shared.iter_mut().find(|(k, _)| *k == key) else {
            return Ok(false);
        };
        // (put together once, whoever asks first: a cell after another asks)
        if let Shared::Noted(found) = held {
            match found.set() {
                Some(set) => *held = Shared::Known(Arc::new(KnownRows::new(set))),
                None => return Ok(false),
            }
        }
        let Shared::Known(k) = held else {
            return Ok(false);
        };
        let (kept, rows) = (k.set.len(), k.set.rows());
        Ok(kept.saturating_mul(FEW_KNOWN.get()) <= rows)
    }

    /// Whether the codes of `columns` more columns may be held for the rows `known`: these are few, and the
    /// query's memory has room.
    fn may_hold(&mut self, known: &KnownRows, columns: usize) -> bool {
        let bytes = known.set.len().saturating_mul(4).saturating_mul(columns);
        // (once more after the first: a column held for one scan costs more than it saves)
        let again = known.read.load(std::sync::atomic::Ordering::Relaxed) > HELD_FROM.get();
        again && known.few() && self.mem.room() / 4 >= bytes
    }

    /// The rows of `t` that the filters of `fc` keep, when a scan before has noted them; else the
    /// place where the next one notes them. The visuals of a page share their slicers, and the
    /// measures of a visual its filters: the columns of the filters are read once for all.
    fn shared_rows(&mut self, fc: &FCtx, t: TabId, p: &mut PredSet) -> Result<(), Fail> {
        let mut fps = Vec::with_capacity(fc.filters.len());
        for f in &fc.filters {
            fps.push(self.filter_fp(f)?);
        }
        fps.sort_unstable();
        let key = (t, fps, rel_key(fc));
        let bytes = p.rows / 8;
        if self.mem.on() && self.mem.room() / 16 < bytes {
            return Ok(());
        }
        let store = self.store_mut()?;
        let at = store.shared.iter().position(|(k, _)| *k == key);
        let again = store.asked_before(&key);
        let among = match at {
            None => p.among_known(&store.shared, &key),
            Some(_) => None,
        };
        let mut held = match at {
            Some(i) => {
                store.unread = 0;
                store.shared.remove(i)
            }
            // (few rows are read for it, and none is noted for nobody)
            None if among.is_some() => (
                key,
                Shared::Known(Arc::new(KnownRows::new(among.unwrap_or_default()))),
            ),
            // (noting costs a little: not for the filters of each cell, a day, which never come back)
            None if store.unread >= MAX_UNREAD && !again => return Ok(()),
            None => {
                store.unread = store.unread.saturating_add(1);
                (key, Shared::Noted(Arc::new(scan::Found::new(p.rows))))
            }
        };
        if let Shared::Noted(found) = &held.1
            && let Some(set) = found.set()
        {
            held.1 = Shared::Known(Arc::new(KnownRows::new(set)));
        }
        match &held.1 {
            Shared::Known(k) => {
                if k.read.load(std::sync::atomic::Ordering::Relaxed) == 0 {
                    store.known_rows = store.known_rows.saturating_add(1);
                }
                k.read.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                p.kept = Some(Arc::clone(k));
            }
            Shared::Noted(found) => p.found = Some(Arc::clone(found)),
        }
        // (the last ones read stay)
        store.shared.insert(0, held);
        store.shared.truncate(MAX_SHARED_ROWS);
        Ok(())
    }

    /// The mask of [`Engine::mask`] (one more slot: the virtual blank row) from predicates.
    pub(super) fn materialize(&mut self, p: &PredSet) -> Result<Vec<bool>, Fail> {
        self.tick_scan(p.rows)?;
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

    /// The rows of `t` that some of the filter contexts `all` shows, the last one its blank row: in one pass for 64 of them, a bit each in
    /// the values that a column allows.
    pub(super) fn shown_in_any(&mut self, all: &[FCtx], t: TabId) -> Result<Vec<bool>, Fail> {
        let n = self.rows(t)?;
        let mut any = vec![false; n.saturating_add(1)];
        for some in all.chunks(u64::BITS as usize) {
            let mut columns: Vec<(Arc<ColData>, Vec<u64>)> = Vec::new();
            let (mut told, mut blank) = (0u64, false);
            for (j, fc) in some.iter().enumerate() {
                let Some(p) = self.pred(fc, t)? else {
                    any.fill(true);
                    return Ok(any);
                };
                blank |= p.blank;
                if !p.masks.is_empty() || !p.limits.is_empty() {
                    // (told by more than the values of its columns)
                    for (a, b) in any.iter_mut().zip(self.materialize(&p)?) {
                        *a |= b;
                    }
                    continue;
                }
                let bit = 1u64
                    .checked_shl(u32::try_from(j).unwrap_or(u32::MAX))
                    .unwrap_or(0);
                told |= bit;
                for (d, allowed) in &p.codes {
                    let at = match columns.iter().position(|(x, _)| Arc::ptr_eq(x, d)) {
                        Some(at) => at,
                        None => {
                            self.tick(d.values.len())?;
                            columns.push((Arc::clone(d), vec![u64::MAX; d.values.len().max(1)]));
                            columns.len().saturating_sub(1)
                        }
                    };
                    let Some((_, bits)) = columns.get_mut(at) else {
                        continue;
                    };
                    for (code, b) in bits.iter_mut().enumerate() {
                        if allowed.get(code) != Some(&true) {
                            *b &= !bit;
                        }
                    }
                }
            }
            if let Some(last) = any.last_mut() {
                *last |= blank;
            }
            if told == 0 {
                continue;
            }
            self.tick_scan(n)?;
            let rows = any.get_mut(..n).unwrap_or_default();
            let done = bicraft_scan::pool::parts(rows, columns.len(), |from, part| {
                for (o, row) in part.iter_mut().zip(from..) {
                    let left = columns.iter().fold(told, |left, (d, bits)| {
                        let code = d.codes.get(row).unwrap_or(0) as usize;
                        left & bits.get(code).copied().unwrap_or(0)
                    });
                    *o |= left != 0;
                }
            });
            if done.is_none() {
                return super::internal();
            }
        }
        Ok(any)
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
        self.tick_scan(n)?;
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
        let mut out = self.values_by_group(fc, c, t, n)?;
        if out.is_none() {
            out = self.values_by_cell(fc, c, t, n)?;
        }
        if out.is_none() {
            out = self.values_codes_scan(fc, c, blank_row, t, n)?;
        }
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
            !d.values.is_blank(x as usize)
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
        let facts = d.derived.facts();
        if pred.is_none()
            && let Some(blank) = d.codes.known_blank().or_else(|| facts.listed.get().copied())
        {
            self.tick(card)?;
            let mut out: Vec<u32> = Vec::with_capacity(card);
            if blank {
                out.push(0);
            }
            if d.nonblank().saturating_add(1) == card {
                out.extend((1u32..).take(card.saturating_sub(1)));
            } else {
                for k in 1..card {
                    if !d.values.is_blank(k)
                        && let Ok(code) = u32::try_from(k)
                    {
                        out.push(code);
                    }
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
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let whole = pred.is_none();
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
        let mut out = codes_in(&seen.bits);
        // (a fact of the column, as how many values it has: the next question reads no row for it)
        let blank = out.first() == Some(&0);
        if whole && out.len().saturating_sub(usize::from(blank)) == d.nonblank() {
            let _ = facts.listed.set(blank);
        }
        if blank_row && p.blank && !blank && self.has_blank_row(t)? {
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
                let Some(empty) = scan::Distinct::new(gcard, card, bound(MAX_BY_GROUP_ENTRY, 0)) else {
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
                self.tick_scan(n)?;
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
        Ok(Some(codes_in(bits)))
    }

    /// [`Engine::values_codes_scan`] in one of the cells a table is listed for
    /// ([`Engine::cells_listed`]): one distinct count grouped by the columns of the cells holds the
    /// values of each, where each cell would scan the table once. `None`: no filter is one code (the
    /// blank one aside, under which the virtual blank row shows too), or the bitmaps are too large.
    fn values_by_cell(&mut self, fc: &FCtx, c: ColId, t: TabId, n: usize) -> Result<Option<Vec<u32>>, Fail> {
        if !self.cells_listed {
            return Ok(None);
        }
        let d = self.col(c)?;
        // (no filter on rows is worth a group for each)
        let (keys, mut base) = self.split_filters(fc, t, usize::MAX)?;
        let mut luts = Vec::with_capacity(keys.len());
        let mut codes = Vec::with_capacity(keys.len());
        let mut bytes = d.values.len().div_ceil(8);
        // (the codes an export asks for are numbered from 1 on, the blank one too: [`Wanted`])
        let asked = !self.wanted.is_empty();
        let blank = |filters: &[Filter]| {
            filters.iter().all(|f| match &f.kind {
                FKind::Code(x) => *x == 0,
                FKind::Codes(a) => a.first().copied().unwrap_or(false),
                FKind::Limits(l) => l.blank(),
                _ => true,
            })
        };
        for (g, set, l, filters) in keys {
            match set.as_slice() {
                [0] => return Ok(None),
                [_] if asked && blank(&filters) => return Ok(None),
                [x] => {
                    bytes = bytes.saturating_mul(l.card.max(1));
                    codes.push(*x);
                    luts.push((g, l));
                }
                _ => base.extend(filters),
            }
        }
        // (past a bitmap for each cell, the values each holds are listed from their sorted rows)
        let cells = numbered::product(&luts.iter().map(|(_, l)| l.card).collect::<Vec<_>>());
        let sorted = cells.is_some_and(|k| k <= n) && n.saturating_mul(PAIR_BYTES) <= MAX_ENTRY_BYTES;
        if luts.is_empty() || (bytes > bound(MAX_BY_GROUP_ENTRY, 0) && !sorted) {
            return Ok(None);
        }
        let Some(entry) = self.entry(Agg::Distinct, c, &d, t, n, fc, base, &luts)? else {
            return Ok(None);
        };
        let Some(g) = entry.group(&codes) else {
            return Ok(Some(Vec::new()));
        };
        let out = match &entry.acc {
            Acc::Sparse(s) => listed(&d, s, g),
            Acc::Distinct(s) => {
                let start = g.saturating_mul(s.words());
                let bits = s.bits.get(start..start.saturating_add(s.words())).unwrap_or(&[]);
                match (s.ids, d.codes.col_packed()) {
                    (false, _) => codes_in(bits),
                    // (data ids do not follow the codes: marked again by code rather than sorted)
                    (true, Some(p)) => {
                        let mut by_code = vec![0u64; d.values.len().div_ceil(64)];
                        for id in codes_in(bits) {
                            let code = p.lut().get(id as usize).copied().unwrap_or(0);
                            if let Some(w) = by_code.get_mut((code / 64) as usize) {
                                *w |= 1u64 << (code % 64);
                            }
                        }
                        codes_in(&by_code)
                    }
                    (true, None) => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        self.tick(out.len())?;
        #[cfg(test)]
        LISTED_BY_CELL.with(|n| n.set(n.get().saturating_add(1)));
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
        #[cfg(test)]
        LISTINGS.with(|n| n.set(n.get().saturating_add(1)));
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
            // (the workers write them: a dimension has millions)
            let values = card.saturating_sub(1) as usize;
            let mut tuples = Combos::filled(1, values, |at, codes| {
                if let (Some(slot), Ok(code)) = (codes.first_mut(), u32::try_from(at.saturating_add(1))) {
                    *slot = code;
                }
            })
            .charged(c);
            if self.has_blank_row(t)? {
                tuples.push_one(0);
            }
            return Ok(Some(tuples));
        }
        // one column, every row, some of them blank: the first row of each code, kept with the column
        if let (None, [d]) = (&p, datas.as_slice())
            && let Some(first) = d.first_rows()
        {
            let mut present: Vec<(u32, u32)> = first
                .iter()
                .copied()
                .zip(0u32..)
                .filter(|(f, _)| *f != u32::MAX)
                .collect();
            present.sort_unstable();
            let met = present.len();
            let c = self.charge_bytes(
                &move || format!("the {met} values of a grouping column"),
                Combos::bytes_for(1, met),
            )?;
            let mut tuples = Combos::with_capacity(1, met).charged(c);
            for (_, code) in &present {
                tuples.push_one(*code);
            }
            if first.first().is_none_or(|f| *f == u32::MAX) && self.has_blank_row(t)? {
                tuples.push_one(0);
            }
            return Ok(Some(tuples));
        }
        // more values than that has places for: the blank comes after the values met before it
        if let (None, [d]) = (&p, datas.as_slice())
            && d.codes.known_blank() == Some(true)
            && let Some(before) = met_before_blank(d)
        {
            let card = u32::try_from(d.values.len()).unwrap_or(u32::MAX);
            let c = self.charge_bytes(
                &move || format!("the {card} values of a grouping column"),
                Combos::bytes_for(1, card as usize),
            )?;
            let mut tuples = Combos::with_capacity(1, card as usize).charged(c);
            // (the dictionary of a file lists the blank too: no row has that code)
            let held = |c: &u32| *c == 0 || !d.values.is_blank(*c as usize);
            let codes = (1..=before).chain([0]).chain(before.saturating_add(1)..card);
            codes.filter(held).for_each(|c| tuples.push_one(c));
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
        let of = super::held::Of::Table(t, self.show_hidden_blank && self.hides_blank(t));
        // far more combinations than rows (a customer and the customer's city): those the rows hold
        let cards: Vec<usize> = parts.iter().map(|p| p.card).collect();
        if !numbered::every(numbered::product(&cards), 4, n) {
            if p.is_none()
                && let Some(told) = self.combos_told(fc, t, cols)?
            {
                return Ok(Some(told));
            }
            let key = self.list_key(of, fc, cols)?;
            if let Some(kept) = self.listed(&key)? {
                self.trace_cache(trace::Cache::Hit);
                return Ok(Some(kept));
            }
            let kept = self.selected(n, p.as_ref())?;
            // (past 64 bits they are numbered by steps, each read by the next one)
            let steps = !scan::Combined::fits(&cards);
            // (more than a visual lists: the first rows tell it, in a part of the time and of the memory)
            let most = self.max_candidates;
            let read = most.saturating_add(most / 4);
            if self.list_is_all && !steps && read < n {
                let _first = self.charge_bytes(
                    &move || format!("the combinations {read} rows hold"),
                    scan::Combined::bytes_for(read, read),
                )?;
                self.tick_scan(read)?;
                let all = PredSet::all(n);
                let mut first = p.as_ref().unwrap_or(&all).selection();
                first.rows = read;
                if scan::Combined::of(&first, &parts).is_some_and(|c| c.len() > most) {
                    return super::unsupported(format!("more than {most} {}", super::CANDIDATES_CAP));
                }
            }
            // (numbered as the scans of these groups will have them, which then find each group told)
            let by = match self.read_from(t, fc, cols)? {
                Some((base, keys)) => self.numbered((t, n), &base, p.as_ref(), &keys, (4, true))?,
                None => None,
            };
            let by = match by {
                Some((_, by)) => by,
                None => {
                    let more = if steps { n.saturating_mul(8) } else { 0 };
                    let _held = self.charge_bytes(
                        &move || format!("the combinations {kept} rows hold"),
                        scan::Combined::bytes_for(n, kept).saturating_add(more),
                    )?;
                    self.tick_scan(n)?;
                    self.trace_scanned(n);
                    let all = PredSet::all(n);
                    let sel = p.as_ref().unwrap_or(&all).selection();
                    let Some(held) = Numbered::of_rows(&sel, &parts, kept)? else {
                        return internal();
                    };
                    Arc::new(held)
                }
            };
            let blank = p.as_ref().is_none_or(|p| p.blank);
            let mut tuples = self.combos_numbered(&by, (n, p.as_ref()))?;
            // (looked for among the groups only where a row may be missing: their places are made for that)
            if blank && self.has_blank_row(t)? && by.group(|_| Some(0)).is_none() {
                tuples.push(&[]);
            }
            self.keep_listed(key, &mut tuples, n)?;
            return Ok(Some(tuples));
        }
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        let groups = key.groups();
        if groups.saturating_mul(4) > MAX_ENTRY_BYTES {
            return Ok(None);
        }
        let list = self.list_key(of, fc, cols)?;
        if let Some(kept) = self.listed(&list)? {
            self.trace_cache(trace::Cache::Hit);
            return Ok(Some(kept));
        }
        let (states, routed) = self.grouped_scan_charge("a grouping's combinations", n, groups, 4)?;
        self.tick_scan(n)?;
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
        scan::pool::sort(&mut present);
        let w = cols.len();
        let c = self.charge_bytes(
            &move || format!("the {np} combinations of {w} grouping columns"),
            Combos::bytes_for(w, np),
        )?;
        let mut tuples = Combos::filled(w, present.len(), |at, codes| {
            key.codes_into(present.get(at).map_or(0, |(_, g)| *g as usize), codes);
        })
        .charged(c);
        drop(present);
        drop(present_charge);
        if p.blank && !zero_seen && self.has_blank_row(t)? {
            tuples.push(&[]);
        }
        self.keep_listed(list, &mut tuples, n)?;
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

    /// The columns an iterator's body reads ([`Engine::row_deps`]) as the parts of its grouping
    /// key: each column's own codes, except a foreign key read only through `RELATED`, which is
    /// keyed by the codes of the related columns it reads (through the many-to-one lookup table
    /// of [`Engine::group_lut`]). `SUMX(Ventes, IF(RELATED(Client[Fidelite]) = "Oui", …))` then
    /// has as many combinations as loyalty values, not customers. The body evaluated in a row
    /// of each combination reads the same values, since `RELATED` reads them on the row its key
    /// finds and the lookup table maps every key to that row's codes. Only without relationship
    /// overrides (`RELATED` follows the model's active relationships). Each part names the column
    /// whose codes it groups by, the related one there: what is kept of a grouping is found again by its
    /// columns, and months read through a date are not the dates.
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
                        Some(l) if l.col == *c && l.map.is_some() => luts.push((g, l)),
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
                for (g, l) in luts {
                    out.push((g, Arc::clone(&d), Some(l)));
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

    /// How the rows of `t` map to the codes of column `g` in the relationship state of `fc`;
    /// `None` when a filter on `g` does not reach `t` through exactly one many-to-one path.
    pub(super) fn group_lut(&mut self, fc: &FCtx, t: TabId, g: ColId) -> Result<Option<Arc<Lut>>, Fail> {
        let l = self.lut_unmade(fc, t, g)?;
        l.iter().for_each(|l| l.make());
        Ok(l)
    }

    /// [`Engine::group_lut`], its codes made when they are first read whole ([`CodeMap`]): not by a worker,
    /// which would wait for the others.
    pub(super) fn lut_unmade(&mut self, fc: &FCtx, t: TabId, g: ColId) -> Result<Option<Arc<Lut>>, Fail> {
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
            return Ok(Some(Lut::own(g, card)));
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
        if let Some(steps) = self.steps_to(path, &gd)? {
            let _rows = self.charge_bytes(
                &|| "the rows of a relationship".into(),
                gd.codes.len().saturating_mul(4),
            )?;
            let col = path.first().and_then(|(r, _)| self.rels.get(*r)).map(|r| r.from);
            return Ok(col.map(|col| Lut {
                col,
                map: Some(CodeMap::through(steps)),
                card,
                ids: None,
                fp: 0,
                one_each: Default::default(),
            }));
        }
        // From the grouping column's table back to `t`: the group code of each row of the table
        // at the many end of each hop (0: no related row, the blank row).
        // (the group of each row of the table at hand, and of the next one's)
        let mut _rows = self.charge_bytes(
            &|| "the rows of a relationship".into(),
            gd.codes.len().saturating_mul(4),
        )?;
        let mut per_row: Vec<u32> = scan::mapped(gd.codes.col_kept(), |c| c);
        for (i, (r, _)) in path.iter().enumerate().rev() {
            let Some(rel) = self.rels.get(*r) else {
                return internal();
            };
            let (from, to) = (rel.from, rel.to);
            let key = self.col(to)?;
            let map = self.rel_map(*r, true)?;
            // the code of a key's row; `None`: no row has it
            let by_key = match key.one_each() {
                // (a key per row, numbered as the rows come: the rows are the keys')
                true => None,
                false => {
                    let mut by_key = vec![None; key.values.len()];
                    let (codes, mut buf) = (key.codes.col_kept(), Vec::new());
                    for from in (0..key.codes.len()).step_by(READ_ROWS) {
                        let len = READ_ROWS.min(key.codes.len() - from);
                        let keys = codes.block(from, len, &mut buf).iter();
                        for (k, code) in keys.zip(per_row.iter().skip(from)).filter(|(k, _)| **k != 0) {
                            match by_key.get_mut(*k as usize) {
                                // duplicate keys on the one side: not a function of the key
                                Some(Some(_)) => return Ok(None),
                                Some(slot) => *slot = Some(*code),
                                None => {}
                            }
                        }
                    }
                    Some(by_key)
                }
            };
            let of = |k: usize| match &by_key {
                Some(by_key) => by_key.get(k).copied().flatten(),
                None => per_row.get(k.wrapping_sub(1)).copied(),
            };
            let by_code: Vec<u32> = scan::pool::table(map.len(), |code| {
                map.get(code).and_then(|k| of(*k as usize)).unwrap_or(0)
            });
            if i == 0 {
                return Ok(Some(Lut {
                    col: from,
                    map: Some(by_code.into()),
                    card,
                    ids: None,
                    fp: 0,
                    one_each: Default::default(),
                }));
            }
            let fd = self.col(from)?;
            _rows = self.charge_bytes(
                &|| "the rows of a relationship".into(),
                fd.codes.len().saturating_mul(4),
            )?;
            per_row = scan::mapped(fd.codes.col(), |c| by_code.get(c as usize).copied().unwrap_or(0));
        }
        Ok(None)
    }

    /// The steps of `path` to the column `last`, when each key on the way has a row of its own, found from
    /// its code, and the columns read there are in memory.
    fn steps_to(
        &mut self,
        path: &[(usize, bool)],
        last: &Arc<ColData>,
    ) -> Result<Option<Vec<codemap::Step>>, Fail> {
        let mut out = Vec::with_capacity(path.len());
        for (i, (r, _)) in path.iter().enumerate() {
            let Some(to) = self.rels.get(*r).map(|r| r.to) else {
                return internal();
            };
            // (what is read in the key's row: the next relationship's key, or the grouping column)
            let next = path.get(i.saturating_add(1)).and_then(|(r, _)| self.rels.get(*r));
            let column = match next.map(|r| r.from) {
                Some(from) => self.col(from)?,
                None => Arc::clone(last),
            };
            let in_file = column.codes.as_packed().is_some_and(scan::Packed::is_lazy);
            if in_file || !self.col(to)?.one_each() {
                return Ok(None);
            }
            out.push((self.rel_map(*r, true)?, column));
        }
        Ok(Some(out))
    }

    /// Tells the rows `m` from others by `fp`, a hash of what they are made of, not by reading them.
    pub(super) fn know_rows(&mut self, m: &Arc<Vec<bool>>, fp: u64) -> Result<(), Fail> {
        let known = (Arc::clone(m), fp);
        self.store_mut()?.fps.insert(Arc::as_ptr(m) as usize, known);
        Ok(())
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
            FKind::Limits(l) => {
                8u8.hash(&mut h);
                l.told().hash(&mut h);
                None
            }
            FKind::Rows(m) => {
                2u8.hash(&mut h);
                self.led_as(m).hash(&mut h);
                Some(m)
            }
            FKind::Together(k) => {
                7u8.hash(&mut h);
                k.fp.hash(&mut h);
                None
            }
            FKind::Row(r) => {
                6u8.hash(&mut h);
                r.hash(&mut h);
                None
            }
            FKind::Link(l) => {
                3u8.hash(&mut h);
                let fp = l.fp.once(|| {
                    let mut lh = std::collections::hash_map::DefaultHasher::new();
                    (l.to, &l.hops, &l.cols).hash(&mut lh);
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
                    // (64 to a word: a filter on a dimension of millions of rows has as many)
                    let mut bh = std::collections::hash_map::DefaultHasher::new();
                    b.len().hash(&mut bh);
                    // (shares of one length, whoever reads them)
                    let shares: Vec<&[bool]> = b.chunks(1 << 18).collect();
                    let of = |i: usize| {
                        let mut h = std::collections::hash_map::DefaultHasher::new();
                        let own = shares.get(i).copied().unwrap_or(&[]);
                        own.chunks(64).for_each(|w| scan::word_of(w).hash(&mut h));
                        h.finish()
                    };
                    match scan::pool::map(shares.len(), of) {
                        Some(all) => all.hash(&mut bh),
                        None => return internal(),
                    }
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
            .once(|| {
                // (`None`: a value that does not convert; `Some(None)`: a blank)
                let of = |v: &CellValue| match v {
                    CellValue::Decimal(x) => Some(Some(*x)),
                    CellValue::Null => Some(None),
                    other => as_num(other).and_then(currency::from_f64).map(Some),
                };
                let all: Option<Vec<Option<i64>>> = d.values.each(of).into_iter().collect();
                all.map(Arc::new)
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
        self.tick_scan(n)?;
        self.trace_scanned(n);
        // a compressed column counts its RLE runs one step per run
        if let Some(p) = d.codes.as_packed()
            && card.saturating_mul(8) <= MAX_ENTRY_BYTES
        {
            let v = Some(Arc::new(p.counts_parallel(card, scan::configured_threads())));
            return Ok(dv.counts.once(|| v).clone());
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
        Ok(dv.counts.once(|| v).clone())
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
        // (the numbers of a column of whole ones are not made as doubles first)
        if d.kinds().2 {
            return match self.adds_up(c, d)? {
                true => self.whole_codes(d).map(Some),
                false => Ok(None),
            };
        }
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
            .once(|| {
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

    /// Whether the sums of `d` are of Currency, or of whole numbers that [`Engine::int_codes`] gives, told without
    /// reading a value where they are on a line over the data ids.
    pub(super) fn adds_up(&mut self, c: ColId, d: &ColData) -> Result<bool, Fail> {
        let (currency, _, whole) = d.kinds();
        if currency {
            return Ok(true);
        }
        if !whole {
            return Ok(self.int_codes(c, d)?.is_some());
        }
        // (as `int_codes` bounds each value)
        let limit = 9_007_199_254_740_992.0 / (d.codes.len() as f64 + 1.0);
        let Some((packed, base, step)) = d.codes.affine() else {
            let all = self.whole_codes(d)?;
            return Ok(*d.derived.get().adds_up.once(|| {
                const PART: usize = 1 << 16;
                let fits = |i: usize| {
                    let part = all.iter().skip(i.saturating_mul(PART)).take(PART);
                    part.flatten().all(|n| (*n as f64).abs() <= limit)
                };
                let parts = scan::pool::map(all.len().div_ceil(PART), fits);
                parts.is_some_and(|p| p.into_iter().all(|f| f))
            }));
        };
        // (the ends of a line bound those between)
        let within = |id: u32| {
            let x = step.checked_mul(id.into()).and_then(|x| x.checked_add(base));
            x.is_some_and(|x| (x as f64).abs() <= limit)
        };
        let ids = packed.segments().iter().map(|s| s.min_id);
        let least = ids.filter(|id| *id >= bicraft_vertipaq::FIRST_DATA_ID).min();
        let ends = within(packed.max_id()) && least.is_none_or(within);
        // (a segment with a blank does not say its least value)
        match packed
            .segments()
            .iter()
            .any(|s| s.min_id < bicraft_vertipaq::FIRST_DATA_ID)
        {
            true => Ok(ends && within(bicraft_vertipaq::FIRST_DATA_ID)),
            false => Ok(ends),
        }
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
        let make = || {
            // (read out of the file where it holds them, not value by value)
            d.values.ready();
            let read = std::sync::atomic::AtomicBool::new(d.kinds().2);
            let mut all = scan::pool::filled(d.values.len(), |from, out: &mut [Option<i64>]| {
                let mut some = vec![0i64; out.len()];
                if !read.load(std::sync::atomic::Ordering::Relaxed) || !d.values.numbers(from, &mut some) {
                    read.store(false, std::sync::atomic::Ordering::Relaxed);
                    return;
                }
                out.iter_mut().zip(some).for_each(|(o, x)| *o = Some(x));
            });
            if !read.into_inner() {
                return Arc::new(d.values.each(of));
            }
            for code in d.values.blank_codes() {
                if let Some(x) = all.get_mut(code) {
                    *x = None;
                }
            }
            Arc::new(all)
        };
        Ok(Arc::clone(dv.wholes.once(make)))
    }

    /// [`Engine::aggregate`] through the storage engine; `None`: the reference path runs.
    pub(super) fn aggregate_storage(&mut self, agg: Agg, c: ColId, fc: &FCtx) -> Result<Option<V>, Fail> {
        if let Some(v) = self.whole_known(agg, c, fc)? {
            return Ok(Some(v));
        }
        let v = self.aggregate_scanned(agg, c, fc)?;
        if let Some(v) = &v {
            self.whole_found(agg, c, fc, v)?;
        }
        Ok(v)
    }

    /// [`Engine::aggregate_storage`], by a scan or what is kept of one.
    fn aggregate_scanned(&mut self, agg: Agg, c: ColId, fc: &FCtx) -> Result<Option<V>, Fail> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        if let Some(v) = self.fanned_cell((agg, c), (t, n), fc)? {
            return Ok(Some(v));
        }
        let d = self.col(c)?;
        let card = Self::card_of(agg, &d);
        let (mut keys, mut base) = self.split_filters(fc, t, Self::fold_next_bytes(agg, card, n))?;
        // the first or last value of these rows alone: groups would need the column's ranks
        if matches!(agg, Agg::Min | Agg::Max) && self.ends_by_comparing(&d) {
            base.extend(keys.drain(..).flat_map(|(_, _, _, filters)| filters));
        }
        self.filters_alone(t, n, &mut keys, &mut base)?;
        if matches!(agg, Agg::Distinct | Agg::DistinctNoBlank) {
            self.conditions_apart(t, (n, card, 1), &mut keys, &mut base)?;
        }
        // a grouping too large for one scan, or too many groups to fold: its largest columns
        // go back to the base
        let per_group = Self::group_bytes(agg, card);
        let fits = |g: usize| g <= fused::most_groups() && g.saturating_mul(per_group) <= MAX_ENTRY_BYTES;
        loop {
            let groups = keys
                .iter()
                .try_fold(1usize, |a, (_, _, l, _)| a.checked_mul(l.card.max(1)));
            if groups.is_some_and(|g| fits(g) && folds(&keys, 1, n) && self.pairs_fit(agg, g, card, n)) {
                break;
            }
            if folds(&keys, 1, n) {
                let luts: Vec<(ColId, Arc<Lut>)> =
                    keys.iter().map(|(g, _, l, _)| (*g, Arc::clone(l))).collect();
                if let Some(f) = self.fusion(t, fc, &luts, fits)?
                    && f.groups().is_some_and(|g| self.pairs_fit(agg, g, card, n))
                {
                    let Some(entry) = self.entry(agg, c, &d, t, n, fc, base, &f.keys)? else {
                        return Ok(None);
                    };
                    let sets: Vec<Vec<u32>> = keys.into_iter().map(|(_, s, _, _)| s).collect();
                    // (the scan may number the combinations its rows hold, not every one)
                    let groups = groups_of(&sets, |combo| entry.group(&f.codes(|i| combo.get(i).copied())?));
                    self.tick(groups.len().max(1))?;
                    return self.fold(agg, c, &d, &entry, &groups).map(Some);
                }
            }
            if !self.drop_largest(&mut keys, &mut base) {
                return Ok(None);
            }
        }
        let sets: Vec<Vec<u32>> = keys.iter().map(|(_, s, _, _)| s.clone()).collect();
        let mut luts: Vec<(ColId, Arc<Lut>)> = keys.into_iter().map(|(g, _, l, _)| (g, l)).collect();
        let combos = self.split_combos((agg, card), t, fc, &sets, &mut luts, &mut base)?;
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
        let more = self.without_said(fc, t);
        let fc = more.as_ref().unwrap_or(fc);
        let coded = self.rows_as_codes(fc, t)?;
        let fc = coded.as_ref().unwrap_or(fc);
        let lean = self.without_implied(fc, t)?;
        let fc = lean.as_ref().unwrap_or(fc);
        let reach = self.reach(fc, t)?;
        // the filters that become grouping columns (one code, or a set of codes of a column with
        // few values: time intelligence, slicers), each with its filters; the rest is the base.
        // Several such filters on one column (a visual filter on a grouping column, then a
        // group's code) are one key of the codes they all allow: the filters are a conjunction,
        // so the key is exact, and the group's code stays out of the base, which keeps one
        // grouped scan for every group (G160)
        let n = self.rows(t)?;
        let mut sets: Vec<FilterSet> = Vec::new();
        let mut base: Vec<Filter> = Vec::new();
        // those on many codes, or on the rows of a small table: a grouping column when they are not
        // the same in every cell
        let mut many: Vec<&Filter> = Vec::new();
        for f in &fc.filters {
            if !reach.get(f.table).copied().unwrap_or(true) {
                // a filter that does not reach the table changes nothing
                continue;
            }
            match (&f.kind, f.cols.as_slice()) {
                (FKind::Code(x), [g]) => add_set(&mut sets, *g, vec![*x], f),
                (FKind::Codes(a), [g]) if a.len() <= bound(MAX_SET_CARD, 4) => {
                    match self.first_choice(fc, t, f, *g, a)? {
                        true => base.push(f.clone()),
                        false => add_set(&mut sets, *g, codes_of(a), f),
                    }
                }
                (FKind::Codes(a), [_]) if a.len() <= most_codes(n) => many.push(f),
                // (folding a value per row of the small table must cost less than a scan)
                (FKind::Rows(m), _) if f.table != t && fold.saturating_mul(m.len()) <= n => many.push(f),
                _ => base.push(f.clone()),
            }
        }
        // the groups of the others' columns
        let mut groups = 1usize;
        if !many.is_empty() {
            for (g, _, _) in &sets {
                groups = groups.saturating_mul(self.col(*g)?.values.len());
            }
        }
        for f in many {
            let set = match (&f.kind, f.cols.as_slice()) {
                (FKind::Codes(a), [g]) => self
                    .many_filters(f, Some(*g), groups.saturating_mul(a.len()), n)?
                    .then(|| (*g, codes_of(a))),
                (FKind::Rows(m), _) => self.row_codes(f, m, groups, n)?,
                _ => None,
            };
            match set {
                Some((g, set)) => add_set(&mut sets, g, set, f),
                None => base.push(f.clone()),
            }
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

    /// Whether `f`, on the codes `a` of column `g`, keeps few of its values and is the first choice met there: a
    /// scan of `t` under it reads few rows, where one grouped by the column has a group for each value nobody asked
    /// for. Another choice makes that one, which then serves them all. A visual without grouping columns, a card,
    /// has its own rule (`preview_eval_onecell.rs`).
    fn first_choice(
        &mut self,
        fc: &FCtx,
        t: TabId,
        f: &Filter,
        g: ColId,
        a: &Arc<Vec<bool>>,
    ) -> Result<bool, Fail> {
        let kept = a.iter().filter(|a| **a).count();
        let alone = fc.filters.iter().filter(|f| f.cols.contains(&g)).count() == 1;
        if self.group_cols.is_empty()
            || kept.saturating_mul(SLICED.get()) > a.len()
            || self.rows(t)? < SLICED_ROWS.get()
            || !alone
        {
            return Ok(false);
        }
        let fp = self.filter_fp(f)?;
        let met = self.store_mut()?.slicers.entry((t, g)).or_insert(Some(fp));
        if *met != Some(fp) {
            *met = None;
        }
        let first = met.is_some();
        #[cfg(test)]
        FIRST_CHOICES.with(|n| n.set(n.get().saturating_add(usize::from(first))));
        Ok(first)
    }

    /// `fc` for the rows of `t` without the row filters that another one implies; `None`: there is
    /// none. A row of `Lot` filters `Product` too (its expanded table), and each filter kept is a
    /// grouping column: lots × products groups where there is one product a lot. A filter on a table
    /// that reaches `t` only through `u` says nothing more when it keeps every row the rows kept
    /// of `u` lead to.
    fn without_implied(&mut self, fc: &FCtx, t: TabId) -> Result<Option<FCtx>, Fail> {
        let rows: Vec<(usize, TabId, Arc<Vec<bool>>)> = fc
            .filters
            .iter()
            .enumerate()
            .filter_map(|(i, f)| match &f.kind {
                FKind::Rows(m) if f.table != t => Some((i, f.table, Arc::clone(m))),
                _ => None,
            })
            .collect();
        if rows.len() < 2 {
            return Ok(None);
        }
        let mut implied: Vec<usize> = Vec::new();
        for (i, d, m) in &rows {
            let mut paths = Vec::new();
            let (mut visited, mut seen) = (vec![false; self.tabs.len()], vec![false; self.tabs.len()]);
            self.walk(
                fc,
                t,
                None,
                &mut visited,
                0,
                Some(*d),
                &mut Vec::new(),
                &mut paths,
                &mut seen,
            );
            let ([path], n) = (paths.as_slice(), self.rows(*d)?) else {
                continue;
            };
            let Some((r, true)) = path.last().copied() else {
                continue;
            };
            let Some(u) = self.rels.get(r).filter(|r| r.to_t == *d).map(|r| r.from_t) else {
                continue;
            };
            for (_, _, own) in rows.iter().filter(|(_, x, _)| *x == u) {
                let led = self.propagate(r, true, own, n)?;
                if led.iter().zip(m.iter()).all(|(led, kept)| *kept || !*led) {
                    implied.push(*i);
                    break;
                }
            }
        }
        if implied.is_empty() {
            return Ok(None);
        }
        let mut out = fc.child();
        let mut at = 0usize;
        out.filters.retain(|_| {
            at = at.saturating_add(1);
            !implied.contains(&at.saturating_sub(1))
        });
        Ok(Some(out))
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
        if folded > most_folded(self.rows(t)?) || groups > MAX_HISTOGRAM {
            return Ok(None);
        }
        base.remove(i);
        luts.extend(own);
        Ok(Some(k))
    }

    /// Whether `f`, a filter on many codes of column `on` or on the rows of its table (`None`), is one
    /// of many met there, so that they share a scan of `groups` groups of `n` rows: past
    /// [`FEW_FILTERS`] when the groups are few beside the rows, else [`ROW_FILTERS`]. A filter
    /// that is the same in every cell keeps a scan without those groups.
    fn many_filters(&mut self, f: &Filter, on: Option<ColId>, groups: usize, n: usize) -> Result<bool, Fail> {
        let enough = match groups.saturating_mul(ROWS_PER_CODE.get()) <= n {
            true => FEW_FILTERS.get(),
            false => ROW_FILTERS,
        };
        let fp = self.filter_fp(f)?;
        let met = self.row_filters.entry((f.table, on)).or_default();
        if met.contains(&fp) {
            return Ok(false);
        }
        if met.len() < enough {
            met.push(fp);
            return Ok(false);
        }
        Ok(true)
    }

    /// The filter `f` on the rows `m` of a small table (`FILTER(ALL('Date'), …)`, a running total)
    /// as a set of codes, ascending, of the table's key: a column a relationship finds its rows by
    /// that holds one value per row, none blank, so each row is one code and the virtual blank row,
    /// the last of `m`, code 0. `None`: no such key, or few different filters met on the table so
    /// far ([`Engine::many_filters`]; `groups`: of the other filters' columns, `rows`: scanned).
    fn row_codes(
        &mut self,
        f: &Filter,
        m: &Arc<Vec<bool>>,
        groups: usize,
        rows: usize,
    ) -> Result<Option<(ColId, Vec<u32>)>, Fail> {
        let n = m.len().saturating_sub(1);
        // (one row, a context transition's, is one code however large its table)
        let one = || m.iter().filter(|kept| **kept).take(2).count() == 1;
        if n == 0
            || n > most_codes(rows) && !one()
            || !self.many_filters(f, None, groups.saturating_mul(n), rows)?
        {
            return Ok(None);
        }
        self.key_of_rows(f, m)
    }

    /// The rows `m` of the table of `f` as the codes of a key of it, the blank row being code 0 ([`Engine::row_codes`]); `None`:
    /// it has none.
    fn key_of_rows(&mut self, f: &Filter, m: &Arc<Vec<bool>>) -> Result<Option<(ColId, Vec<u32>)>, Fail> {
        let n = m.len().saturating_sub(1);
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

    /// The filter a condition on a column's values made before, by its text.
    pub(super) fn kept_condition(&mut self, key: &str) -> Result<Option<Filter>, Fail> {
        match &self.store {
            // (a query with columns or tables of its own finds those it made)
            Some(s) => Ok(s.conditions.get(key).cloned()),
            None => Ok(None),
        }
    }

    /// Keeps the filter `f` over a column of `card` values for [`Engine::kept_condition`].
    pub(super) fn keep_condition(&mut self, key: String, f: &Filter, card: usize) -> Result<(), Fail> {
        if self.store.is_none() || !self.keep_soft_result(&|| "the codes a condition keeps".into(), card) {
            return Ok(());
        }
        let store = self.store_mut()?;
        let most = store.cap() / CONDITIONS_SHARE;
        if store.conditions.len() >= MAX_CONDITIONS || store.condition_bytes.saturating_add(card) > most {
            store.conditions.clear();
            store.condition_bytes = 0;
        }
        store.condition_bytes = store.condition_bytes.saturating_add(card);
        store.conditions.insert(key, f.clone());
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
                if l.fp != 0 {
                    return l.fp;
                }
                self.wanted
                    .iter()
                    .find(|w| w.col == *g && w.luts.values().any(|(_, own)| Arc::ptr_eq(own, l)))
                    .map_or(l.fp, |w| w.fp)
            })
            .collect()
    }

    /// The aggregation over several groups of a cached scan (their rows together).
    fn fold(&mut self, agg: Agg, c: ColId, d: &ColData, e: &Arc<Entry>, groups: &[usize]) -> Result<V, Fail> {
        match groups {
            [] => return Ok(V::Blank),
            [g] => return self.value_of(agg, c, d, e, *g),
            _ => {}
        }
        if let Some(v) = self.running(agg, c, d, e, groups)? {
            return Ok(v);
        }
        let blank_or = |n: u64| if n == 0 { V::Blank } else { V::Num(n as f64) };
        Ok(match &e.acc {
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
            Acc::Value(v) => v.clone(),
            Acc::Values(_) => return internal(),
            Acc::Counts(k, _) => return self.lists_folded(agg, c, d, k, groups),
            // (asked only where each value is of one group)
            Acc::Numbers(..) => return internal(),
            acc => {
                let total = match acc {
                    Acc::Cur(sums) | Acc::Int(sums) => {
                        let (sum, n) = sums.total(groups);
                        Total::Exact(matches!(acc, Acc::Cur(_)), sum, n)
                    }
                    _ => {
                        let mut total = Total::new(acc);
                        for g in groups {
                            total.add(agg, acc, *g);
                        }
                        total
                    }
                };
                return self.total_value(&total, agg, c, d, acc);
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
        // (one scan for the median and the percentiles, the rows of each value, and one for the deviations)
        let asked = agg;
        let alone = std::mem::take(&mut self.each_alone);
        let mut agg = if keys.is_empty() { agg } else { agg.state() };
        let mut key = EntryKey {
            agg: state_of(agg, !keys.is_empty(), !base.is_empty()),
            col: c,
            groups: keys.iter().map(|(g, _)| *g).collect(),
            base: sorted,
            rels: rel_key(fc),
            wanted: self.wanted_fps(keys),
            terms: Vec::new(),
        };
        // (few values are counted for all of them at once, and a deviation reads what a median counted)
        if asked.is_deviation() && key.agg == Agg::VarP && !self.store_mut()?.entries.contains_key(&key) {
            key.agg = Agg::Median;
            let counted = self.store_mut()?.entries.contains_key(&key) || {
                let cards = keys.iter().map(|(_, l)| l.card.max(1));
                !self.lists_values(cards.fold(1usize, usize::saturating_mul), d, n)
            };
            if !keys.is_empty() && counted {
                agg = Agg::Median;
            } else {
                key.agg = Agg::VarP;
            }
        }
        // (over all the rows they are kept apart: a sum and an average then read the same sums, unless their
        // value is what is kept)
        let other = match key.agg {
            Agg::Sum => Some(Agg::Avg),
            Agg::Avg => Some(Agg::Sum),
            _ => None,
        };
        if let Some(other) = other
            && keys.is_empty()
            && !self.store_mut()?.entries.contains_key(&key)
        {
            let own = std::mem::replace(&mut key.agg, other);
            let sums = self.store_mut()?.entries.get(&key).map(Arc::clone);
            if let Some(e) = sums.filter(|e| !matches!(e.acc, Acc::Value(_) | Acc::Values(_))) {
                self.trace_cache(trace::Cache::Hit);
                return Ok(Some(e));
            }
            key.agg = own;
        }
        let base_fc = FCtx {
            filters: base,
            rels: fc.rels.clone(),
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        };
        // (a median of each group alone needs no count of its values: another scan, unless that one is kept)
        if alone && self.numbers_serve(asked, d, n, keys) && !self.store_mut()?.entries.contains_key(&key) {
            key.agg = found::NUMBERS;
            let made = self.cached_entry(key, keys, |eng, _| {
                eng.compute(found::NUMBERS, c, d, t, n, &base_fc, keys)
            });
            return made;
        }
        self.cached_entry(key, keys, |eng, key| {
            if let Some(e) = eng.counted_by_sums(agg, t, &base_fc, &fps, keys)? {
                eng.trace_cache(trace::Cache::Derived);
                return Ok(Some(e));
            }
            if let Some(e) = eng.refold((state_of(agg, true, true), c), (t, n), &base_fc, &fps, keys)? {
                eng.trace_cache(trace::Cache::Derived);
                return Ok(Some(e));
            }
            if let Some(acc) = eng.of_a_family((agg, c, d), (t, n), &base_fc, keys, key)? {
                eng.trace_cache(trace::Cache::Derived);
                let cards = keys.iter().map(|(_, l)| l.card).collect();
                return Ok(Some(Entry { cards, by: None, acc }));
            }
            if let Some(e) = eng.by_choices((agg, c, d), (t, n), &base_fc, &fps, keys)? {
                eng.trace_cache(trace::Cache::Derived);
                return Ok(Some(e));
            }
            eng.compute(agg, c, d, t, n, &base_fc, keys)
        })
    }

    /// The rows of each group (`COUNTROWS`) from kept sums of a column with a value in every row, which
    /// counted them.
    fn counted_by_sums(
        &mut self,
        agg: Agg,
        t: TabId,
        base: &FCtx,
        fps: &[u64],
        keys: &[(ColId, Arc<Lut>)],
    ) -> Result<Option<Entry>, Fail> {
        if !matches!(agg, Agg::CountRows) || keys.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        let mut sorted = fps.to_vec();
        sorted.sort_unstable();
        let (rels, wanted) = (rel_key(base), self.wanted_fps(keys));
        let mut key = EntryKey {
            agg: Agg::Sum,
            col: 0,
            groups: keys.iter().map(|(g, _)| *g).collect(),
            base: sorted,
            rels,
            wanted,
            terms: Vec::new(),
        };
        for of in self.value_cols(t) {
            key.col = of;
            // (the blanks of a column and its other rows are all of them)
            key.agg = Agg::Count;
            if let Some(e) = self.store_mut()?.entries.get(&key)
                && let Acc::Blanks(b) = &e.acc
            {
                let rows = b.nonblank.iter().zip(&b.blank).map(|(x, y)| x.saturating_add(*y));
                return Ok(Some(Entry {
                    cards: e.cards.clone(),
                    by: e.by.clone(),
                    acc: Acc::Rows(rows.collect()),
                }));
            }
            key.agg = Agg::Sum;
            let Some(e) = self.store_mut()?.entries.get(&key).map(Arc::clone) else {
                continue;
            };
            // (told without reading the rows, or a scan is as good)
            if self.col(of)?.codes.known_blank() != Some(false) {
                continue;
            }
            if let Acc::Cur(sums) | Acc::Int(sums) | Acc::Real(_, sums) = &e.acc {
                return Ok(Some(Entry {
                    cards: e.cards.clone(),
                    by: e.by.clone(),
                    acc: Acc::Rows(sums.iter().map(|(_, n)| n).collect()),
                }));
            }
        }
        Ok(None)
    }

    /// The entry of `key`, grouped by `keys`: kept, folded from a finer one, or computed by `make`
    /// and kept.
    fn cached_entry(
        &mut self,
        key: EntryKey,
        keys: &[(ColId, Arc<Lut>)],
        make: impl FnOnce(&mut Self, &EntryKey) -> Result<Option<Entry>, Fail>,
    ) -> Result<Option<Arc<Entry>>, Fail> {
        if let Some(e) = self.store_mut()?.entries.get(&key) {
            let e = Arc::clone(e);
            self.trace_cache(trace::Cache::Hit);
            return Ok(Some(e));
        }
        // a cached scan of the same aggregation under the same filters grouped by more columns:
        // its groups folded together (subtotals, totals beside a grouping)
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        if let Some(e) = self.fold_from_finer(&key, &cards) {
            self.trace_cache(trace::Cache::Derived);
            let e = Arc::new(e);
            let bytes = entry_bytes(&e);
            self.keep_result(bytes)?;
            self.store_mut()?.keep_entry(key, Arc::clone(&e), bytes);
            return Ok(Some(e));
        }
        // another evaluation may be making it, or hold it (`preview_making.rs`)
        let together = Arc::clone(&self.ctx.st.together);
        let mine = match self.taken_together(&together, &key)? {
            Ok(e) => {
                self.trace_cache(trace::Cache::Hit);
                let bytes = entry_bytes(&e);
                self.keep_result(bytes)?;
                self.store_mut()?.keep_entry(key, Arc::clone(&e), bytes);
                return Ok(Some(e));
            }
            Err(mine) => mine,
        };
        self.trace_cache(trace::Cache::Miss);
        #[cfg(test)]
        super::super::test_gate::scanning();
        keys.iter().for_each(|(_, l)| l.make());
        let Some(e) = make(self, &key)? else {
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
        // (what is numbered by combinations of its own is of use beside those very numbers alone)
        if let Some(mine) = mine.filter(|_| e.by.is_none() && self.ctx.st.read_whole()) {
            mine.made(&e);
        }
        let bytes = entry_bytes(&e);
        // counted with the query until it ends (then with what the session keeps)
        self.keep_result(bytes)?;
        self.store_mut()?.keep_entry(key, Arc::clone(&e), bytes);
        Ok(Some(e))
    }

    /// The scan of `key` that another evaluation makes or holds, waited for; else the making of it (`None`: for this
    /// evaluation alone).
    fn taken_together<'t>(
        &mut self,
        together: &'t super::super::Together,
        key: &EntryKey,
    ) -> Result<Result<Arc<Entry>, Option<MyScan<'t>>>, Fail> {
        let store = self.store_mut()?;
        if store.private {
            return Ok(Err(None));
        }
        let of = (store.key, key.clone());
        let (s, start, most) = (self.ctx.s, self.start, self.max_time);
        let left = || s.is_cancelled() || start.elapsed() > most;
        let pool = self.ctx.st.memory.pool();
        Ok(match together.scans.0.take(&of, pool, &left) {
            Taken::Made(e) => Ok(e),
            Taken::Mine(mine) => Err(Some(mine)),
            Taken::Alone => Err(None),
            Taken::Left => {
                self.tick(0)?;
                Err(None)
            }
        })
    }

    /// The kept entry that [`Engine::fold_from_finer`] folds into that of `key`, and its grouping columns.
    fn finer_entry(&mut self, key: &EntryKey) -> Option<(Vec<ColId>, Arc<Entry>)> {
        let rows = self.col(key.col).ok()?.codes.len();
        let most = rows.saturating_mul(4).max(1 << 14);
        let places = |e: &Entry| e.cards.iter().fold(1usize, |n, c| n.saturating_mul((*c).max(1)));
        // (a kept grouping has the state its aggregations share)
        let agg = match key.terms.is_empty() {
            true => state_of(key.agg, true, true),
            false => key.agg,
        };
        let store = self.store.as_ref()?;
        let (k, e) = store
            .entries
            .beside(agg, key)
            .filter(|(k, e)| {
                places(e) <= most
                    && !long_lists(e, rows)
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
            .min_by_key(|(_, e)| places(e))?;
        Some((k.groups.clone(), Arc::clone(e)))
    }

    /// The entry of `key` from a cached entry of the same aggregation, column, base and overrides
    /// grouped by a superset of its columns, its groups folded. An entry holds a place
    /// for every combination of its columns' values, most of them empty over few rows: one of far
    /// more places than the table has rows is left alone, a scan of the rows costs less. `own`: the codes
    /// of each of its columns.
    fn fold_from_finer(&mut self, key: &EntryKey, own: &[usize]) -> Option<Entry> {
        let (fine_groups, fine) = self.finer_entry(key)?;
        let pos: Vec<usize> = key
            .groups
            .iter()
            .filter_map(|g| fine_groups.iter().position(|x| x == g))
            .collect();
        // (codes of the grouping columns, not of the numbers its groups may have)
        let all: Vec<usize> = match &fine.by {
            None => fine.cards.clone(),
            Some(_) => own
                .iter()
                .zip(&pos)
                .fold(vec![1; fine.columns()], |mut all, (card, p)| {
                    if let Some(slot) = all.get_mut(*p) {
                        *slot = *card;
                    }
                    all
                }),
        };
        let cards: Vec<usize> = pos.iter().filter_map(|p| all.get(*p).copied()).collect();
        let coarse_n: usize = numbered::product(&cards).filter(|n| numbered::holds(*n, 24))?;
        let place = |codes: &[usize]| {
            pos.iter().fold(0usize, |g, p| {
                let card = all.get(*p).copied().unwrap_or(1).max(1);
                g * card + codes.get(*p).copied().unwrap_or(0)
            })
        };
        // the coarse group of each fine group
        let mut codes = vec![0usize; all.len()];
        let mut map;
        if let Some(by) = &fine.by {
            let mut read = vec![0u32; all.len()];
            map = Vec::with_capacity(by.groups());
            let mut w = numbered::Work::default();
            for g in 0..by.groups() {
                by.codes(g, &mut w, &mut read);
                codes.iter_mut().zip(&read).for_each(|(c, o)| *c = *o as usize);
                map.push(place(&codes));
            }
        } else {
            let fine_n: usize = all.iter().map(|c| (*c).max(1)).product();
            map = Vec::with_capacity(fine_n);
            for _ in 0..fine_n {
                map.push(place(&codes));
                // next fine combination (the last column varies fastest)
                for i in (0..codes.len()).rev() {
                    let card = all.get(i).copied().unwrap_or(1).max(1);
                    if let Some(c) = codes.get_mut(i) {
                        *c += 1;
                        if *c < card {
                            break;
                        }
                        *c = 0;
                    }
                }
            }
        }
        coarsen(&fine.acc, &map, coarse_n).map(|acc| Entry { cards, by: None, acc })
    }

    /// Bytes per group of the state of `agg` over a column of `card` codes.
    fn group_bytes(agg: Agg, card: usize) -> usize {
        match agg {
            // a bitmap per group up to `MAX_DENSE_DISTINCT_BYTES`, else sorted lists whose size
            // follows the rows, not the groups
            Agg::Distinct | Agg::DistinctNoBlank => card.div_ceil(8).clamp(1, 16),
            _ if agg.is_deviation() => size_of::<scan::Moments>(),
            // (a histogram up to `MAX_HISTOGRAM`, else lists too)
            _ if agg.reads_every_value() => card.saturating_mul(8).clamp(1, 64),
            _ => 24,
        }
    }

    /// [`Engine::fold_bytes`] where cells are folded one after another: nothing for what the next one
    /// takes from the last ([`Engine::running`]).
    fn fold_next_bytes(agg: Agg, card: usize, rows: usize) -> usize {
        match agg {
            Agg::Distinct | Agg::DistinctNoBlank | Agg::Median | Agg::Percentile(_)
                if card <= running::MAX_VALUES =>
            {
                0
            }
            // (each cell adds up its values, once: less than a scan of the rows)
            _ if agg.reads_every_value() && card <= rows / ROWS_PER_CODE.get() => 0,
            _ => Self::fold_bytes(agg, card),
        }
    }

    /// Whether a scan of `rows` rows for the distinct values of `groups` groups, when they are too
    /// many for a bitmap each and it sorts a pair per row, takes at most half of what the query
    /// may still use: beyond, fewer filters are made grouping columns, so that the query is
    /// answered instead of refused.
    pub(super) fn pairs_fit(&mut self, agg: Agg, groups: usize, card: usize, rows: usize) -> bool {
        !self.mem.on()
            || !matches!(agg, Agg::Distinct | Agg::DistinctNoBlank)
            || groups.saturating_mul(card.div_ceil(64).max(1)).saturating_mul(8) <= dense_distinct_limit()
            || rows.saturating_mul(PAIR_BYTES) <= self.mem.room() / 2
    }

    /// The codes of `d`, as what is planned for `agg` asks: how many there are is nothing to a sum or a count of
    /// values, and numbering them is work.
    fn card_of(agg: Agg, d: &ColData) -> usize {
        match agg {
            Agg::Sum | Agg::Avg | Agg::Count | Agg::CountBlank | Agg::CountRows => d.values.len_at_most(),
            _ => d.values.len(),
        }
    }

    /// Bytes read to fold one group of `agg` over a column of `card` codes, beyond a few numbers:
    /// its bitmap of values, or its count of each.
    fn fold_bytes(agg: Agg, card: usize) -> usize {
        match agg {
            Agg::Distinct | Agg::DistinctNoBlank => card.div_ceil(8),
            _ if agg.reads_every_value() => card.saturating_mul(8),
            _ => 0,
        }
    }

    /// `e` as one aggregation that only its filter context decides: `AGG(T[c])`,
    /// `COUNTROWS(T)`, `COUNTROWS(VALUES(T[c]))`, or a measure whose expression is one of those (the
    /// model has no calculation group, which could change a measure's expression).
    pub(super) fn direct_agg(&mut self, e: &Expr, env: &Env, depth: usize) -> Option<(Agg, ColId)> {
        if self.store.is_none() || !self.groups.is_empty() || depth > 16 {
            return None;
        }
        match e {
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                if up == "COUNTROWS" {
                    // the values of a column, as many as it has distinct ones where its table has
                    // no blank row besides
                    if let [
                        Some(Expr::Call {
                            name, args: inner, ..
                        }),
                    ] = args.as_slice()
                        && ["VALUES", "DISTINCT"]
                            .iter()
                            .any(|f| name.eq_ignore_ascii_case(f))
                        && let [Some(Expr::Column { .. })] = inner.as_slice()
                    {
                        let (_, c) = self.direct_agg(
                            &Expr::Call {
                                name: "DISTINCTCOUNT".into(),
                                name_span: e.span(),
                                args: inner.clone(),
                                span: e.span(),
                            },
                            env,
                            depth.saturating_add(1),
                        )?;
                        let t = self.col_table(c).ok()?;
                        let blank = self.has_blank_row(t).ok()?;
                        return (!blank).then_some((Agg::Distinct, c));
                    }
                    let Some(Expr::Name { name, .. }) = args.first().and_then(Option::as_ref) else {
                        return None;
                    };
                    if args.len() != 1 || env.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)) {
                        return None;
                    }
                    let t = self.table_id(name)?;
                    let c = self.counted_col(t)?;
                    // (its rows are there while they wait for their codes: nobody numbers them to know it)
                    let there = self.has_rows_waiting(c) || self.col(c).is_ok();
                    return there.then_some((Agg::CountRows, c));
                }
                let percentile = up.starts_with("PERCENTILE.") && args.len() == 2;
                let agg = match percentile {
                    true => None,
                    false => Some(agg_function(&up, args.len())?),
                };
                let [
                    Some(Expr::Column {
                        table: Some(t),
                        name,
                        variation: None,
                        ..
                    }),
                    rest @ ..,
                ] = args.as_slice()
                else {
                    return None;
                };
                let c = self.col_id(t, name)?;
                match (agg, rest) {
                    (Some(agg), []) => Some((agg, c)),
                    (None, [Some(k)]) => Some((self.percentile_agg(&up, c, k)?, c)),
                    _ => None,
                }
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
        let Some(plan) = self.vector_plan(agg, c, fc, groups)? else {
            return Ok(None);
        };
        self.plan_values(&plan, combos).map(Some)
    }

    /// The values of `plan` for the combinations `combos` of its grouping.
    pub(super) fn plan_values(&mut self, plan: &VecPlan, combos: &Combos) -> Result<Vec<V>, Fail> {
        self.tick(combos.len())?;
        let mut out = Vec::with_capacity(combos.len());
        for i in 0..combos.len() {
            out.push(self.plan_value(plan, plan.group_at(combos, i))?);
        }
        Ok(out)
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
        // the rows are the blank ones of a column and the others: counted there first, not twice
        if let Some((agg, c)) = aggs
            .iter()
            .copied()
            .find(|(a, _)| matches!(a, Agg::Count | Agg::CountBlank))
        {
            let t = self.col_table(c)?;
            let rows = |(a, of): &(Agg, ColId)| *a == Agg::CountRows && self.col_table(*of).ok() == Some(t);
            if aggs.iter().any(rows) {
                self.vector_plan(agg, c, fc, groups)?;
            }
        }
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
        // (under a memory cap, many groups go column by column, which can fall back on ranges of them)
        let most = match self.mem.on() {
            true => 1 << 16,
            false => scan::MAX_GROUPS.min(MAX_ENTRY_BYTES / 24),
        };
        if groups_n.is_none_or(|g| g > most) {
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
            table: Option<Arc<DerivedSet>>,
        }
        let mut cols: Vec<Col> = Vec::new();
        for (agg, c) in wanted {
            // (a sum and an average are read from one state)
            let agg = state_of(agg, !keys.is_empty(), !base.is_empty());
            if cols.iter().any(|col| (col.agg, col.c) == (agg, c)) {
                continue;
            }
            let key = EntryKey {
                agg,
                col: c,
                groups: keys.iter().map(|(g, _)| *g).collect(),
                base: fps.clone(),
                rels: rel_key(fc),
                wanted: vec![0; keys.len()],
                terms: Vec::new(),
            };
            // (kept, or folded from a finer grouping when it is read: a matrix' subtotals)
            if self.store_mut()?.entries.contains_key(&key) || self.finer_entry(&key).is_some() {
                continue;
            }
            let d = self.col(c)?;
            let cur = d.kinds().0;
            let Some(packed) = d.codes.col_packed() else {
                continue;
            };
            let affine = d.codes.affine().map(|(_, a, b)| (a, b));
            // (on a line, no value is read)
            let per_code = match (affine, cur) {
                (Some(_), _) if self.adds_up(c, &d)? => Arc::default(),
                (None, true) if let Some(codes) = self.cur_codes(&d) => codes,
                (None, false) if let Some(codes) = self.int_codes(c, &d)? => codes,
                _ => continue,
            };
            let small = groups_n.is_some_and(|g| g <= bound(MAX_BY_VALUE_GROUPS_MADE, 2));
            let by_value = match affine.is_none() && small {
                true => Some(self.held_by_value(&d, &per_code, groups_n.unwrap_or(usize::MAX)))
                    .filter(|d| by_value_serves(d, groups_n.unwrap_or(usize::MAX)).is_some()),
                false => None,
            };
            let table = if affine.is_some() {
                None
            } else if by_value.is_some() {
                by_value
            } else if packed.places() <= (1 << 20) && !packed.is_far() {
                Some(self.sum_values(&d, packed, &per_code)?)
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
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
        };
        let p = self.pred(&base_fc, t)?.unwrap_or_else(|| PredSet::all(n));
        // (each is read from the few rows known: [`KnownRows`])
        let columns = cols.len().saturating_add(keys.len());
        if p.kept.as_ref().is_some_and(|k| self.may_hold(k, columns)) {
            return Ok(());
        }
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
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let results = {
            let parts: Vec<scan::KeyPart<'_>> =
                keys.iter().zip(&datas).map(|((_, l), dd)| l.part(dd)).collect();
            let Some(key) = scan::Key::new(parts) else {
                return Ok(());
            };
            let sel = p.selection();
            let mut spec: Vec<(&scan::Packed, scan::IdValues<'_>)> = Vec::new();
            for col in &cols {
                let Some(packed) = col.d.codes.col_packed() else {
                    return Ok(());
                };
                if let Some(v) = col.table.as_ref().and_then(|d| by_value_serves(d, key.groups())) {
                    spec.push(v.summed());
                    continue;
                }
                let table = col.table.as_ref().and_then(|d| d.sums.get());
                let vals = match (&col.affine, table) {
                    (Some((base, step)), _) => scan::IdValues::Affine {
                        first: bicraft_vertipaq::FIRST_DATA_ID,
                        base: *base,
                        step: *step,
                    },
                    (None, Some(table)) => scan::IdValues::Kept(table),
                    (None, None) => return Ok(()),
                };
                spec.push((packed, vals));
            }
            self.trace_returned(key.groups());
            self.grouped_sums(&sel, &key, &spec)?
        };
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        for (col, sums) in cols.iter().zip(results) {
            let acc = if col.cur { Acc::Cur(sums) } else { Acc::Int(sums) };
            let e = Arc::new(Entry {
                cards: cards.clone(),
                by: None,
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
            self.keep_result(bytes)?;
            self.store_mut()?.keep_entry(key, e, bytes);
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
        self.grouped_plan((agg, c), fc, groups, true)
    }

    /// [`Engine::vector_plan`]; `apart`: each of its groups is read alone, none added to another.
    pub(super) fn grouped_plan(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        groups: &[ColId],
        apart: bool,
    ) -> Result<Option<VecPlan>, Fail> {
        let t = self.col_table(c)?;
        let n = self.rows(t)?;
        let d = self.col(c)?;
        let fan::Through {
            keys,
            pos,
            fanned,
            base,
        } = self.read_unmade(fc, t, groups)?;
        // (columns a row leads to several codes of)
        if !fanned.is_empty() {
            keys.iter().for_each(|(_, l)| l.make());
            return self.fanned_plan((agg, c), t, base, &keys, &pos, &fanned, false);
        }
        let base = base.filters;
        self.each_alone = apart;
        let entry = self.entry(agg, c, &d, t, n, fc, base, &keys);
        self.each_alone = false;
        let Some(entry) = entry? else {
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

    /// Whether the store keeps the scan that [`Engine::grouped_plan`] would read.
    pub(super) fn is_grouped(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        groups: &[ColId],
    ) -> Result<bool, Fail> {
        let t = self.col_table(c)?;
        let through = self.read_unmade(fc, t, groups)?;
        if !through.fanned.is_empty() || through.keys.is_empty() {
            return Ok(false);
        }
        let mut base = Vec::with_capacity(through.base.filters.len());
        for f in &through.base.filters {
            base.push(self.filter_fp(f)?);
        }
        base.sort_unstable();
        let key = EntryKey {
            agg: state_of(agg.state(), true, !base.is_empty()),
            col: c,
            groups: through.keys.iter().map(|(g, _)| *g).collect(),
            base,
            rels: rel_key(fc),
            wanted: self.wanted_fps(&through.keys),
            terms: Vec::new(),
        };
        if self.store_mut()?.entries.contains_key(&key) {
            return Ok(true);
        }
        // (a deviation may be read from the rows of each value)
        let key = EntryKey {
            agg: Agg::Median,
            ..key
        };
        Ok(agg.is_deviation() && self.store_mut()?.entries.contains_key(&key))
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

    /// The code that the least or the greatest value of each of `combos` has among those of its column ([`NONE`]: no row, a blank), read on
    /// every thread. `None`: the plan is of something else.
    pub(super) fn codes_of_ends(&self, plan: &VecPlan, combos: &Combos) -> Option<(Arc<ColData>, Vec<u32>)> {
        let Acc::Ranks {
            min,
            max,
            seen,
            order,
        } = &plan.entry.acc
        else {
            return None;
        };
        let ends = match plan.agg {
            Agg::Min => min,
            Agg::Max => max,
            _ => return None,
        };
        // (NaN is the greatest number, as the scan has ranked it)
        let ranked = order.is_none().then(|| self.end_table(&plan.d));
        let of_rank: &[u32] = match (order, &ranked) {
            (Some(o), _) => o,
            (None, Some(r)) => &r.1,
            (None, None) => return None,
        };
        let (width, own): (usize, &[u32]) = (combos.width, &combos.codes);
        let listed = plan.listed(combos.numbers.as_ref());
        let group = |i: usize| match listed {
            Some(groups) => groups.get(i).map(|g| *g as usize),
            None => {
                let from = i.checked_mul(width)?;
                plan.group_of(own.get(from..from.checked_add(width)?)?)
            }
        };
        let code = |i: usize| {
            let g = group(i).filter(|g| seen.get(*g) == Some(&true))?;
            of_rank.get(*ends.get(g)? as usize).copied()
        };
        let codes = scan::pool::table(combos.len(), |i| code(i).unwrap_or(NONE));
        Some((Arc::clone(&plan.d), codes))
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
            applied: fc.applied.clone(),
            memo: Default::default(),
            untold: Vec::new(),
            back: None,
            visual: false,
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
        if let Some(v) = self.each_among(t, body, s)? {
            return Ok(Some(v));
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
        let memo = (rows.address(), cols.to_vec(), (agg, c), fps, rels);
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
        let tab = self.codes_tab(cols, codes)?;
        self.store_mut()?.all_tabs.insert(cols.to_vec(), tab.clone());
        Ok(tab)
    }

    /// The table of the columns `cols` whose rows are `codes`, a list per column.
    pub(super) fn codes_tab(&mut self, cols: &[ColId], codes: Vec<Arc<Vec<u32>>>) -> Result<Tab, Fail> {
        let mut held = Vec::with_capacity(cols.len());
        for (c, codes) in cols.iter().zip(codes) {
            held.push(Held::Codes {
                col: *c,
                data: self.col(*c)?,
                codes,
            });
        }
        Ok(Tab::Tuples {
            cols: Arc::new(cols.iter().map(|c| super::TCol::of(*c)).collect()),
            rows: Tuples::of_cols(held),
            levels: None,
        })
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
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                matches!(
                    env.iter().rev().find(|(n, _)| *n == lower),
                    Some((_, super::Bind::S(_) | super::Bind::C(_) | super::Bind::D(_)))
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
            // (a list written out: what its values read)
            Expr::Binary { op, lhs, rhs, .. } if op.eq_ignore_ascii_case("IN") => {
                let Expr::TableCtor { rows, .. } = rhs.as_ref() else {
                    return Ok(false);
                };
                for x in std::iter::once(lhs.as_ref()).chain(rows) {
                    if !self.row_deps(fc, x, t, env, out, d)? {
                        return Ok(false);
                    }
                }
                true
            }
            Expr::Binary { lhs, rhs, .. } => {
                self.row_deps(fc, lhs, t, env, out, d)? && self.row_deps(fc, rhs, t, env, out, d)?
            }
            Expr::Chain { operands, ops, .. } => {
                if ops.contains(&"IN") {
                    return Ok(false);
                }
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
                for a in super::outer::values(&up, args) {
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
        if self.store.is_none() || rows.len() < SHORT_LIST {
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
        self.weighted(f, vals, (src, body), s.env).map(Some)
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
            Expr::Number { .. }
            | Expr::Str { .. }
            | Expr::Date { .. }
            | Expr::Bool { .. }
            | Expr::Name { .. } => true,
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
                        // (an expression of the model, not looked into)
                        | "DETAILROWS"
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
        let read: Vec<&Expr> = args.iter().flatten().collect();
        let m = self.cache_tag(&read, s.fc)?;
        Ok(Some((format!("{m}\u{0}{f}\u{0}{args:?}"), fps, rel_key(s.fc))))
    }

    /// What the keys of results of `exprs` in `fc` kept by text say besides the text and the filters: the
    /// measures' fingerprint, whether View as's hidden blank rows are listed (filter arguments), and
    /// what the expressions read around them ([`Engine::around_text`]).
    pub(super) fn cache_tag(&mut self, exprs: &[&Expr], fc: &FCtx) -> Result<String, Fail> {
        let m = self.store_mut()?.measures;
        let around = self.around_text(exprs, fc)?;
        Ok(if self.show_hidden_blank {
            format!("{m}+hidden blank{around}")
        } else {
            format!("{m}{around}")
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
        let cells = cells_of(t);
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
        let m = self.cache_tag(&[e], s.fc)?;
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
        if name.eq_ignore_ascii_case("SUMMARIZE") {
            return self.count_summarized(args, s);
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
            if !d.values.kinds().numbers() {
                return Ok(None);
            }
            let codes = d.values.len();
            if self.has_blank_code(&d)? || (1..codes).any(|c| d.values.is_blank(c)) {
                let keep: Vec<bool> = (0..codes).map(|c| !d.values.is_blank(c)).collect();
                p.narrow(Arc::clone(&d), Arc::new(keep));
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
        let m = self.cache_tag(&[src, body], s.fc)?;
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
        let m = self.cache_tag(&[src, body], s.fc)?;
        let text = format!("{m}\u{0}{f}\u{0}{src:?}\u{0}{body:?}");
        let (key, text) = if !s.env.is_empty() {
            (None, text)
        } else {
            let mut fps = Vec::with_capacity(s.fc.filters.len());
            for flt in &s.fc.filters {
                fps.push(self.filter_fp(flt)?);
            }
            fps.sort_unstable();
            (Some((text, fps, rel_key(s.fc))), String::new())
        };
        if let Some(k) = &key
            && let Some(v) = self.store_mut()?.iters.get(k)
        {
            let v = v.clone();
            self.tick(1)?;
            return Ok(Some(v));
        }
        let told = key.as_ref().map_or(&text, |(t, _, _)| t);
        if let Some(v) = self.iterate_shared(f, (src, body), told, s)? {
            return Ok(Some(v));
        }
        let v = match self.iterate_table_scan(f, src, body, s)? {
            Some(v) => Some(v),
            None => self.iterate_blocks(f, src, body, s)?,
        };
        if v.is_none()
            && let Some(v) = self.iterate_kept(f, src, body, s)?
        {
            // (its condition may read an outer row, which the key does not tell)
            return Ok(Some(v));
        }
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

    /// `f(FILTER(T, …), body)` over a fact table whose body reads the row alone, the condition any that
    /// filters `T` without listing its rows ([`Engine::kept_context`]): over `T` in the context that
    /// keeps them.
    fn iterate_kept(&mut self, f: &str, src: &Expr, body: &Expr, s: &Scope) -> Result<Option<V>, Fail> {
        if !matches!(src, Expr::Call { name, .. } if name.eq_ignore_ascii_case("FILTER")) {
            return Ok(None);
        }
        let mut inner = src;
        while let Expr::Call { args, .. } = inner {
            match args.first() {
                Some(Some(x)) => inner = x,
                _ => return Ok(None),
            }
        }
        let Expr::Name { name, .. } = inner else {
            return Ok(None);
        };
        let Some(t) = self.table_id(name) else {
            return Ok(None);
        };
        let mut deps = Vec::new();
        if !self.row_deps(s.fc, body, t, s.env, &mut deps, 0)? {
            return Ok(None);
        }
        let Some((_, fc)) = self.kept_context(src, s)? else {
            return Ok(None);
        };
        // (one column: its aggregation, whose scan the cells share)
        if let (Some(agg), Some(c)) = (self.column_body(f, body, t)?, deps.first()) {
            return self.aggregate_storage(agg, *c, &fc);
        }
        // (few rows: read one by one, with no tally of the table's combinations)
        if self.rows_shown(t, &fc)? < SHORT_LIST {
            let rows = Tab::rows_of(t, self.visible_rows_storage(&fc, t)?);
            let vals = self.each_row(&rows, body, s)?;
            return self.iterate_agg(f, vals, (inner, body), s.env).map(Some);
        }
        let of = Scope { fc: &fc, ..*s };
        match self.iterate_table_scan(f, inner, body, &of)? {
            Some(v) => Ok(Some(v)),
            None => self.iterate_blocks(f, inner, body, &of),
        }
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
            // (several columns: [`Engine::iterate_kept`])
            return Ok(None);
        }
        // a sum of exact products: its terms' grouped scans, shared with the other cells
        if pred.is_none() || pred_deps.len() == 1 {
            let pred = pred.zip(pred_deps.first().copied());
            if let Some(v) = self.terms_total(f, body, pred, t, s)? {
                return Ok(Some(v));
            }
        }
        // a condition on many values: with the rows
        if self.many_judged(src, body, s)?
            && let Some(v) = self.iterate_blocks(f, src, body, s)?
        {
            return Ok(Some(v));
        }
        let n = self.rows(t)?;
        let mut p = self.pred(s.fc, t)?.unwrap_or_else(|| PredSet::all(n));
        self.tick_scan(n)?;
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
                if let Ok(vals) = self.each_scalar(&rep_tab, pe, s) {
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
                p.narrow(Arc::clone(d), Arc::new(keep));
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
                let vals = self.each_scalar(&rep_tab, pe, s)?;
                match &dcol {
                    Some(d) => {
                        let mut keep = vec![false; d.values.len()];
                        for ((_, code), v) in reps.iter().zip(&vals) {
                            if let Some(k) = keep.get_mut(*code as usize) {
                                *k = super::truth(v)?;
                            }
                        }
                        p.narrow(Arc::clone(d), Arc::new(keep));
                    }
                    None => {
                        let mut keep_all = true;
                        if let Some(v) = vals.first() {
                            keep_all = super::truth(v)?;
                        }
                        if !keep_all {
                            return self.weighted(f, Vec::new(), (src, body), s.env).map(Some);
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
            // about as many as rows: the values by blocks cost less
            if key.groups() > blocks::most_combos_of_a_cell(n)
                && let Some(v) = self.iterate_blocks(f, src, body, s)?
            {
                return Ok(Some(v));
            }
            if key.groups() > blocks::MAX_COMBOS {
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
        self.weighted(f, vals, (src, body), s.env).map(Some)
    }

    /// The aggregation an iterator over `t` computes when its body is one column of `t` holding
    /// Currency or whole numbers: the same result as adding the rows' values one by one.
    pub(super) fn column_body(&mut self, f: &str, body: &Expr, t: TabId) -> Result<Option<Agg>, Fail> {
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
        let (Acc::Cur(sums) | Acc::Int(sums)) = &e.acc else {
            return Ok(None);
        };
        let mut total = 0i128;
        let mut any = false;
        for (code, (sa, k)) in sums.iter().enumerate() {
            if k == 0 {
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
            return Ok(Some(V::amount_of(Some(total))?));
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
                    ids: None,
                    fp: 0,
                    one_each: Default::default(),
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
        let holds = self.each_scalar(&rep_tab, cond, s)?;
        let (Acc::Cur(sums) | Acc::Int(sums)) = &e.acc else {
            return Ok(None);
        };
        let mut total = 0i128;
        let mut any = false;
        for ((_, g), h) in reps.iter().zip(&holds) {
            if !super::truth(h)? {
                continue;
            }
            let (sum, rows) = sums.get(*g);
            if rows > 0 {
                any = true;
                total = total.saturating_add(sum);
            }
        }
        if !any {
            return Ok(Some(V::Blank));
        }
        if is_cur {
            return Ok(Some(V::amount_of(Some(total))?));
        }
        Ok(Some(V::whole_result(total)))
    }

    /// An iterator's aggregation (`SUMX`…, as `iterate_agg`) of values each counted for some rows.
    /// `src` and `body`: the iterator's arguments.
    fn weighted(
        &mut self,
        f: &str,
        vals: Vec<(V, u64)>,
        (src, body): (&Expr, &Expr),
        env: &Env,
    ) -> Result<V, Fail> {
        let vals = self.as_currency(f, vals, |(v, _)| v, (src, body), env);
        let present: Vec<(V, u64)> = vals.into_iter().filter(|(v, _)| !v.is_blank()).collect();
        super::refuse_logicals(f, present.iter().map(|(v, _)| v))?;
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
                            let o = super::end_order(self.lang, &v, b)?;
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
            _ if !present.is_empty() && present.iter().all(|(v, _)| v.is_amount()) => {
                let total = currency::total(present.iter().filter_map(|(v, n)| Some((v.units()?, *n))));
                return Ok(V::amount_of(if f == "AVERAGEX" {
                    total.and_then(|total| currency::div_wide(total, i128::from(count)))
                } else {
                    total
                })?);
            }
            _ => {
                let mut sum = scan::RealSum::NEW;
                let mut k = 0u64;
                let mut size = 0.0;
                for (v, n) in &present {
                    if let Some(x) = super::num(v)? {
                        sum.add_times(x, *n);
                        size += (x * *n as f64).abs();
                        k = k.saturating_add(*n);
                    }
                }
                if matches!(f, "SUMX" | "AVERAGEX")
                    && whole::is_past(size)
                    && let Some(v) =
                        self.whole_iterated(f, present.iter().map(|(v, n)| (v, *n)), (src, body), env)
                {
                    return Ok(v);
                }
                let fixed = super::units_among(present.iter().map(|(v, n)| (v, *n)));
                let sum = fixed.map_or_else(|| sum.value(), whole::units_sum);
                match (k, f) {
                    (0, _) => V::Blank,
                    (_, "AVERAGEX") => V::Num(super::mean(sum, k)),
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
        if self.store.is_none() || rows.len() < SHORT_LIST {
            return Ok(None);
        }
        let mut deps = Vec::new();
        if matches!(pred, Expr::Var { .. }) {
            // (its variables that read no row are the same in every one)
            if self
                .cond_deps(pred, *table, s, &mut Vec::new(), &mut deps, 0)?
                .is_none()
            {
                return Ok(None);
            }
        } else if !self.row_deps(s.fc, pred, *table, s.env, &mut deps, 0)? {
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
        let vals = self.values_there(*table, rep_rows, pred, s)?;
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
        if self.store.is_none() || rows.len() < SHORT_LIST {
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

    /// One grouped scan of `t` under `base` for the grouping columns of `keys`; `None`: too many
    /// groups, or the reference path runs.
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
        let bytes = Self::group_bytes(agg, Self::card_of(agg, d));
        let cards: Vec<usize> = keys.iter().map(|(_, l)| l.card).collect();
        let groups = numbered::product(&cards);
        let known = self.numbers_known(t, base, keys, groups)?
            || p.is_some() && numbered::roomy(groups, bytes, n) && {
                // (columns read through one key make no more groups than it has values)
                let groups = self.groups_as_one(keys)?.or(groups);
                numbered::roomy(groups, bytes, n) && {
                    // (few rows left by the filters: their combinations, not a group for each there could be)
                    let kept = self.selected(n, p.as_ref())?;
                    groups.is_some_and(|g| kept.saturating_mul(GROUPS_PER_ROW_LEFT.get()) < g)
                }
            };
        if known
            || !numbered::every(groups, bytes, n)
            || self.classes_share(keys)?
            || self.fewer_as_one(keys, n)?
        {
            let dense = groups.is_some_and(|g| numbered::holds(g, bytes));
            if dense && let Some(e) = self.agg_entry(agg, c, d, n, p.as_ref(), keys)? {
                self.trace_cache(trace::Cache::Aggregation);
                return Ok(Some(e));
            }
            if let Some((own, by)) = self.numbered((t, n), base, p.as_ref(), keys, (bytes, known))? {
                // (counted as they were told apart)
                if let (Agg::CountRows, Some(counts)) = (agg, by.counts()) {
                    let acc = Acc::Rows(scan::pool::table(counts.len(), |g| {
                        counts.get(g).copied().map_or(0, u64::from)
                    }));
                    let cards = vec![counts.len()];
                    let by = Some(by);
                    return Ok(Some(Entry { cards, by, acc }));
                }
                let p = p.unwrap_or_else(|| PredSet::all(n));
                let e = self.scan_entry(agg, c, d, n, p, &own)?;
                return Ok(e.map(|e| Entry { by: Some(by), ..e }));
            }
            if !dense {
                return Ok(None);
            }
        }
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
                    Some(match agg {
                        Agg::Min | Agg::Max => {
                            // the first (last) value in sort order that some row holds
                            self.end_code(d, agg == Agg::Max)
                                .map_or(V::Blank, |k| V::of_code(&d.values, k))
                        }
                        _ => {
                            let n = d.nonblank() + usize::from(blank && agg == Agg::Distinct);
                            blank_or(n)
                        }
                    })
                }
                _ => None,
            };
            if let Some(v) = v {
                return Ok(Some(Entry {
                    cards: Vec::new(),
                    by: None,
                    acc: Acc::Value(v),
                }));
            }
        }
        // no filter, no grouping: the rows per code of the whole column, kept with the column,
        // when they are already counted or the aggregation needs them (a scan is faster
        // otherwise)
        let needs_counts = match agg {
            // (a deviation of many different values: a scan of the rows, `Engine::moments`)
            _ if agg.is_deviation() => !self.lists_values(1, d, n) || self.squared(c, d, n)?.is_none(),
            _ => agg.reads_every_value(),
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
                by: None,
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
                    let s = by_code(d, s);
                    Some(end(usize::try_from(s.count(0).0).unwrap_or(usize::MAX), &|k| {
                        s.bits
                            .get((k / 64) as usize)
                            .is_some_and(|w| w & (1u64 << (k % 64)) != 0)
                    }))
                }
                Some(Acc::Sparse(s)) => {
                    let codes = listed(d, &s, 0);
                    Some(end(codes.len(), &|k| codes.binary_search(&k).is_ok()))
                }
                _ => None,
            };
            if let Some(code) = code {
                let v = code.map_or(V::Blank, |k| V::of_code(&d.values, k));
                return Ok(Some(Entry {
                    cards: Vec::new(),
                    by: None,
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
        if (p.codes.is_empty() && p.limits.is_empty() && p.masks.is_empty()) || !self.ends_by_comparing(d) {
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
            Some(Acc::Distinct(s)) => {
                let s = by_code(d, s);
                (0..u32::try_from(card).unwrap_or(u32::MAX))
                    .filter(|k| {
                        let word = s.bits.get((k / 64) as usize);
                        word.is_some_and(|w| w & (1u64 << (k % 64)) != 0)
                    })
                    .collect()
            }
            Some(Acc::Sparse(s)) => listed(d, &s, 0),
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
            None => self.end_table(d).1.get(rank as usize).copied(),
        };
        code.unwrap_or(0)
    }

    /// What is derived from column `d`, the table its sums add ([`scan::ValueTable`]) made: `per_code` by
    /// data id of `packed`, its codes.
    fn sum_values(
        &mut self,
        d: &ColData,
        packed: &scan::Packed,
        per_code: &[Option<i64>],
    ) -> Result<Arc<DerivedSet>, Fail> {
        let derived = d.derived.get();
        if derived.sums.get().is_none() {
            let lut = packed.lut();
            self.keep_charge(
                &|| "a column's numbers as its sums add them".into(),
                lut.len().saturating_mul(8),
            )?;
            derived.sums.once(|| {
                let of = |id: usize| per_code.get(*lut.get(id)? as usize).copied().flatten();
                scan::ValueTable::new(lut.len(), of)
            });
        }
        Ok(derived)
    }

    /// Whether the numbers of `d`, `per_code` by code, are held one a row for the sums of the `groups` groups of
    /// a scan ([`scan::ByValue`]), made and kept with the column if they are worth it and the memory has room.
    fn held_by_value(&mut self, d: &ColData, per_code: &[Option<i64>], groups: usize) -> Arc<DerivedSet> {
        let derived = d.derived.get();
        let n = d.codes.len();
        // (a word of a group takes fewer rows of such numbers before it is emptied, see [`by_value_serves`]; segments that
        // are read on demand are so to spare the memory)
        if groups <= bound(MAX_BY_VALUE_GROUPS_MADE, 2)
            && derived.by_value.get().is_none()
            && worth_a_row(d)
            && self.keep_soft(
                &|| "a column's numbers by row".into(),
                scan::ByValue::bytes_for(n),
            )
        {
            derived
                .by_value
                .once(|| scan::ByValue::new(d.codes.col(), per_code).map(Arc::new));
        }
        derived
    }

    /// Whether the whole numbers, or the amounts, of `d` are held one a row for sums ([`scan::ByValue`]), made now when
    /// they are worth it ([`Engine::held_by_value`]): read out of the file, not value by value.
    pub(super) fn numbers_in_rows(&mut self, d: &ColData, n: usize, groups: usize) -> bool {
        let derived = d.derived.get();
        if groups > MAX_BY_VALUE_GROUPS_MADE {
            return false;
        }
        if let Some(held) = derived.by_value.get() {
            return held.is_some();
        }
        let len = d.values.len();
        if !worth_a_row(d)
            || !self.keep_soft(
                &|| "a column's numbers by row".into(),
                scan::ByValue::bytes_for(n),
            )
        {
            return false;
        }
        let fine = std::sync::atomic::AtomicBool::new(true);
        let mut all = scan::pool::filled(len, |from, out: &mut [Option<i64>]| {
            let mut read = vec![0i64; out.len()];
            // (the least number there is has no opposite: it is left to the table of values)
            if !d.values.numbers(from, &mut read) || read.contains(&i64::MIN) {
                fine.store(false, std::sync::atomic::Ordering::Relaxed);
            }
            out.iter_mut().zip(read).for_each(|(o, x)| *o = Some(x));
        });
        if !fine.into_inner() {
            return false;
        }
        for code in d.values.blank_codes() {
            if let Some(x) = all.get_mut(code) {
                *x = None;
            }
        }
        let made = derived
            .by_value
            .once(|| scan::ByValue::new(d.codes.col(), &all).map(Arc::new));
        made.is_some()
    }

    /// The numbers of a column of doubles as its sums add them ([`scan::RealValues`]), `nums` by code: by row
    /// when there are nearly as many values as rows and the memory has room for them. Kept with the column.
    /// `None`: no sum of them holds in 128 bits.
    pub(super) fn real_values(
        &mut self,
        d: &ColData,
        nums: &[Option<f64>],
        n: usize,
    ) -> Result<Option<Arc<scan::RealValues>>, Fail> {
        let derived = d.derived.get();
        if let Some(v) = derived.reals.get() {
            return Ok(match v {
                Some(v) if !v.in_rows() && scan::RealValues::worth_rows(n, nums.len(), MANY_REALS) => {
                    Some(self.reals_by_row(d, v, nums, n)?)
                }
                v => v.clone(),
            });
        }
        let made = self.values_on_grid(d, nums, n)?;
        if made.is_some() {
            derived.asked_by(self.question);
        }
        Ok(derived.reals.once(|| made).clone())
    }

    /// The numbers `nums` of the codes of `d` as a scan reads them, by code or by row. `None`: no sum of them holds in
    /// 128 bits.
    fn values_on_grid(
        &mut self,
        d: &ColData,
        nums: &[Option<f64>],
        n: usize,
    ) -> Result<Option<Arc<scan::RealValues>>, Fail> {
        let Some(grid) = scan::RealValues::grid(nums, n) else {
            return Ok(None);
        };
        let by_row = scan::RealValues::by_row(n, nums.len())
            && self.keep_soft(&|| "a column's numbers by row".into(), n.saturating_mul(8));
        let made = match by_row {
            true => scan::RealValues::of_rows(grid, nums, d.codes.col())
                .ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?,
            false => {
                self.keep_charge(
                    &|| "a column's numbers as its sums add them".into(),
                    nums.len().saturating_mul(8),
                )?;
                scan::RealValues::of_codes(grid, nums)
            }
        };
        Ok(Some(Arc::new(made)))
    }

    /// The numbers `held` by code as one a row, once questions come back to them: the first is not to wait for them, and a column
    /// asked once does not hold them. In four bytes they take no longer to make than the rows to add up by code, and serve
    /// from the second question on; in eight they take what they spare some four questions. Those by code where the
    /// memory has no room for them.
    fn reals_by_row(
        &mut self,
        d: &ColData,
        held: &Arc<scan::RealValues>,
        nums: &[Option<f64>],
        n: usize,
    ) -> Result<Arc<scan::RealValues>, Fail> {
        let derived = d.derived.get();
        if let Some(rows) = derived.real_rows.get() {
            return Ok(Arc::clone(rows.as_ref().unwrap_or(held)));
        }
        let asked = derived.asked_by(self.question);
        if asked < 2 {
            return Ok(Arc::clone(held));
        }
        let each = scan::RealValues::row_bytes(nums);
        if each > 4 && asked < 4 {
            return Ok(Arc::clone(held));
        }
        // (without room now there may be some for a later question)
        if !self.keep_soft(&|| "a column's numbers by row".into(), n.saturating_mul(each)) {
            return Ok(Arc::clone(held));
        }
        self.tick_scan(n)?;
        let made = scan::RealValues::beside(held.grid_of(), nums, d.codes.col(), each)
            .ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?;
        let rows = derived.real_rows.once(|| Some(Arc::new(made))).clone();
        Ok(rows.unwrap_or_else(|| Arc::clone(held)))
    }

    /// The numbers of the column `c`, whose data are `d`, as its sums add them ([`Engine::real_values`]), where they can be cut in whole
    /// numbers of 64 bits. `None`: other values, or numbers too far apart.
    pub(super) fn reals_of(
        &mut self,
        c: ColId,
        d: &ColData,
        n: usize,
    ) -> Result<Option<Arc<scan::RealValues>>, Fail> {
        let held = d.derived.get().reals.get().cloned();
        let by_code = |v: &Arc<scan::RealValues>| !v.in_rows();
        let made = match held {
            Some(made) if !made.as_ref().is_some_and(by_code) => made,
            _ => {
                let nums = self.nums(c)?;
                self.real_values(d, &nums, n)?
            }
        };
        Ok(made.filter(|v| v.adds_in_words()))
    }

    /// Whether the rows of each value of `d` in `groups` groups would be lists and no histogram.
    fn lists_values(&self, groups: usize, d: &ColData, n: usize) -> bool {
        hist_card(groups, d.values.len()).is_none() || found::lists_cost_less(groups, d.values.len(), n)
    }

    /// The numbers of the column `c` as the sum of their squares is made, and what they are: amounts
    /// are in units. `None`: they are too far apart, or more than a double holds.
    #[allow(clippy::type_complexity)]
    fn squared(
        &mut self,
        c: ColId,
        d: &ColData,
        n: usize,
    ) -> Result<Option<(Arc<scan::RealValues>, Scale)>, Fail> {
        let amounts = d.kinds().0;
        let scaled = |v: Arc<scan::RealValues>| {
            let unit = v.grid_of().unit();
            (v, Scale { unit, amounts })
        };
        if !amounts {
            return Ok(self.reals_of(c, d, n)?.map(scaled));
        }
        let derived = d.derived.get();
        if let Some(v) = derived.units.get() {
            return Ok(v.clone().map(scaled));
        }
        let Some(per_code) = self.cur_codes(d) else {
            return Ok(None);
        };
        let held = |x: &i64| x.unsigned_abs() <= 1 << f64::MANTISSA_DIGITS;
        if !per_code.iter().flatten().all(held) {
            return Ok(derived.units.once(|| None).clone().map(scaled));
        }
        let nums = scan::pool::table(per_code.len(), |i| {
            per_code.get(i).copied().flatten().map(|x| x as f64)
        });
        let made = self.values_on_grid(d, &nums, n)?;
        Ok(derived.units.once(|| made).clone().map(scaled))
    }

    /// The moments of the column `c` in each group of `key` ([`Acc::Moments`]), in one scan. `None`: its values are too far apart,
    /// or no memory is left for so many groups.
    fn moments(
        &mut self,
        (sel, key): (&scan::Selection<'_>, &scan::Key<'_>),
        (c, d): (ColId, &ColData),
        (n, max_states): (usize, usize),
    ) -> Result<Option<Acc>, Fail> {
        let groups = key.groups();
        if groups.saturating_mul(scan::MOMENTS_BYTES) > MAX_ENTRY_BYTES {
            return Ok(None);
        }
        let Some((values, grid)) = self.squared(c, d, n)? else {
            return Ok(None);
        };
        let what = move || format!("the squares of {groups} groups");
        let Some(_states) = self.room_for(&what, scan::moments_bytes(sel, key)) else {
            return Ok(None);
        };
        let (_rows, routed) =
            self.grouped_scan_charge_in(&what(), n, groups, scan::MOMENTS_BYTES, max_states)?;
        let made = scan::real_moments(sel, key, d.codes.col(), &values, routed);
        let made = made.ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?;
        #[cfg(test)]
        SQUARED.with(|c| c.set(c.get().saturating_add(1)));
        Ok(Some(Acc::Moments(grid, made)))
    }

    /// The moments of the groups of `acc`, the rows of each value of the column `c` in every one. `None`: of something else, or
    /// values too far apart.
    fn moments_of(&mut self, acc: &Acc, (c, d): (ColId, &ColData), n: usize) -> Result<Option<Acc>, Fail> {
        let (groups, held) = match acc {
            Acc::Hist(h, _) => (h.counts.len() / h.card.max(1), h.counts.len()),
            Acc::Counts(k, _) => (k.groups(), k.len()),
            _ => return Ok(None),
        };
        let Some((values, scale)) = self.squared(c, d, n)? else {
            return Ok(None);
        };
        // (numbers made by row for the questions that come back are there by code too)
        let coded = match values.in_rows() && !scale.amounts {
            true => d.derived.get().reals.get().cloned().flatten(),
            false => None,
        };
        let values = coded.unwrap_or(values);
        let Some(of) = values.by_codes() else {
            return Ok(None);
        };
        self.tick(held)?;
        let grid = values.grid_of();
        let one = |g: usize| {
            scan::pool::read(held / groups.max(1));
            let mut all = scan::Moments::default();
            let mut add = |(code, rows): (u32, u64)| {
                let x = of.get(code as usize).copied().and_then(scan::RealValues::present);
                if let Some(x) = x {
                    all.add_times(grid.whole(x), rows);
                }
            };
            match acc {
                Acc::Hist(h, _) => held_codes(h.group(g)).for_each(&mut add),
                Acc::Counts(k, _) => k.group(g).for_each(&mut add),
                _ => {}
            }
            all
        };
        let made = scan::pool::map(groups, one);
        let made = made.ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))?;
        Ok(Some(Acc::Moments(scale, made)))
    }

    /// The rows of each value in every group, which a sum of doubles that [`Engine::real_values`] cannot add is
    /// read from. `None`: neither lists nor a histogram of them fit.
    fn sums_of_values(
        &mut self,
        (sel, key): (&scan::Selection<'_>, &scan::Key<'_>),
        d: &ColData,
        n: usize,
        cards: Vec<usize>,
        by_ranges: bool,
    ) -> Result<Option<Entry>, Fail> {
        if by_ranges {
            return Ok(None);
        }
        let lists = self.value_lists((sel, key), d, n)?;
        Ok(lists.map(|k| Entry {
            cards,
            by: None,
            acc: Acc::Counts(k, Found::default()),
        }))
    }

    /// The sums of compressed columns by group in one scan ([`scan::SumScan`]), what it holds reserved
    /// meanwhile.
    fn grouped_sums(
        &mut self,
        sel: &scan::Selection<'_>,
        key: &scan::Key<'_>,
        cols: &[(&scan::Packed, scan::IdValues<'_>)],
    ) -> Result<Vec<scan::Sums>, Fail> {
        let room = if self.mem.on() {
            self.mem.room()
        } else {
            usize::MAX
        };
        let sums = scan::SumScan::new(sel, key, cols, room);
        let (groups, n) = (key.groups(), cols.len());
        let what = move || format!("the grouped sums of {n} columns ({groups} groups)");
        let _states = self.charge_bytes(&what, sums.bytes())?;
        sums.run()
            .ok_or_else(|| Fail::Unsupported("a storage scan failed".into()))
    }

    /// The distinct values of `d` in the groups of `key` when some of these are its own attributes
    /// ([`scan::distinct_own`]). `None`: none is, or the query's memory cap leaves no room for it.
    fn distinct_own(
        &mut self,
        sel: &scan::Selection<'_>,
        key: &scan::Key<'_>,
        (values, card): (scan::Col<'_>, usize),
        label: &str,
    ) -> Option<scan::SparseDistinct> {
        let most = dense_distinct_limit();
        let bytes = scan::distinct_own_bytes(sel, key, values, card, most)?;
        let _states = self.room_for(&|| label.to_string(), bytes)?;
        scan::distinct_own(sel, key, values, card, most)
    }

    /// Reserves `bytes` for `what` if the query's memory cap leaves room for them; `None`: it does
    /// not, and the caller has another way.
    fn room_for(&mut self, what: &dyn Fn() -> String, bytes: usize) -> Option<super::mem::Charge> {
        let (refused, wanted) = (self.mem.refused, self.mem.wanted);
        let held = self.charge_bytes(what, bytes).ok();
        if held.is_none() {
            (self.mem.refused, self.mem.wanted) = (refused, wanted);
        }
        held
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
    /// `Some((lo, len))` (`docs/dev/memory-and-files.md`, "Groupings by ranges"): the entry then holds those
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
        self.scan_entry_of(agg, c, d, n, p, keys, range, None)
    }

    /// [`Engine::scan_entry_in`], of the rows whose codes are `given` alone, when they are.
    #[allow(clippy::too_many_arguments)]
    fn scan_entry_of(
        &mut self,
        agg: Agg,
        c: ColId,
        d: &ColData,
        n: usize,
        p: &PredSet,
        keys: &[(ColId, Arc<Lut>)],
        range: Option<(usize, usize)>,
        given: Option<FewCodes>,
    ) -> Result<Option<Entry>, Fail> {
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            datas.push(self.col(l.col)?);
        }
        // (sums of doubles and the values of each group are read from the table's own rows)
        let exact = !matches!(
            agg,
            Agg::Median | Agg::Percentile(_) | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP
        ) && (!matches!(agg, Agg::Sum | Agg::Avg) || self.adds_up(c, d)?);
        // (the least and the greatest by data id, where the ids follow the values: no code is read)
        let ordered = match (agg, d.codes.affine()) {
            (Agg::Min | Agg::Max, Some((packed, _, step))) if step > 0 && given.is_none() => Some(packed),
            // (nor of a loaded column of many values that rise as they are met)
            (Agg::Min | Agg::Max, None) if given.is_none() && d.values.len_at_most() > n / 4 => {
                d.rising_ids()
            }
            _ => None,
        };
        let few = match &p.kept {
            _ if given.is_some() => given,
            _ if ordered.is_some() => None,
            Some(known) if exact && range.is_none() && self.may_hold(known, keys.len().saturating_add(1)) => {
                let column = |(l, dd): (&Arc<Lut>, &Arc<ColData>)| match l.numbers_rows() {
                    true => None,
                    false => known.codes(l.col, dd),
                };
                let of = keys.iter().map(|(_, l)| l).zip(&datas).map(column);
                let of: Option<Vec<_>> = of.collect();
                of.zip(known.codes(c, d))
                    .map(|(keys, values)| FewCodes { keys, values })
            }
            _ => None,
        };
        let table_rows = n;
        let n = few.as_ref().map_or(n, |f| f.values.len());
        let column = match &few {
            Some(f) => scan::Col::Plain(&f.values),
            None => d.codes.col(),
        };
        let mut parts: Vec<scan::KeyPart<'_>> =
            keys.iter().zip(&datas).map(|((_, l), dd)| l.part(dd)).collect();
        for (part, codes) in parts.iter_mut().zip(few.iter().flat_map(|f| &f.keys)) {
            part.codes = scan::Col::Plain(codes);
        }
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
        let card = Self::card_of(agg, d);
        // (the texts of a few groups, compared where they are)
        let compares = matches!(agg, Agg::Min | Agg::Max)
            && ordered.is_none()
            && range.is_none()
            && self.ends_met(d, n, groups);
        // per-code value tables first (they borrow `self`)
        let (ranks, order) = match agg {
            Agg::Min | Agg::Max if ordered.is_none() && !compares => {
                let few = match range {
                    None => self.few_ranks(c, d, table_rows, p)?,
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
            // (read by data id: no value is, one by one)
            Agg::Sum | Agg::Avg
                if range.is_none()
                    && few.is_none()
                    && d.codes.affine().is_some()
                    && (d.kinds().1 || d.kinds().2) =>
            {
                Some((d.kinds().0, Arc::default()))
            }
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
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let sel = match &few {
            Some(_) => scan::Selection::all(n),
            None => p.selection(),
        };
        // (values far apart, every row read: where each row's value is among them is looked for once, not by
        // every least and every greatest, nor by each scan of the values themselves, a median's or a deviation's; a
        // sum reads the ids)
        if few.is_none()
            && (matches!(agg, Agg::Min | Agg::Max) || agg.reads_every_value())
            && p.codes.is_empty()
            && p.limits.is_empty()
            && p.masks.is_empty()
            && let scan::Col::Packed(packed) = column
        {
            packed.number();
        }
        let values = Some(column);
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
        // the rows of each group by code (`hc` codes), counted as so many groups of both, which the
        // threads share out; one thread alone counts them by group, a table less to read
        let shared = scan::configured_threads() > 1;
        let states = |hc: usize| match shared {
            true => (groups.saturating_mul(hc), 8),
            false => (groups, hc.saturating_mul(8)),
        };
        let histogram = |hc: usize, routed: usize| -> Result<Acc, Fail> {
            if !shared {
                let make = |len: usize| {
                    scan::Histogram::new(len, hc, usize::MAX).unwrap_or_else(|| scan::Histogram::empty(hc))
                };
                let h = grouped!(values, hc.saturating_mul(8), routed, make);
                return Ok(Acc::Hist(h.ok_or_else(failed)?, Found::default()));
            }
            let by_code = scan::KeyPart {
                codes: d.codes.col(),
                lut: None,
                card: hc,
            };
            let slots = key.and(by_code).ok_or_else(failed)?;
            let make = scan::Counts::new;
            let counts = match range {
                None => scan::scan_groups_within(&sel, &slots, None, 8, routed, make),
                Some(_) => {
                    let (lo, len) = (lo.saturating_mul(hc), groups.saturating_mul(hc));
                    scan::scan_groups_range(&sel, &slots, None, 8, routed, lo, len, max_states, make)
                }
            };
            let counts = counts.ok_or_else(failed)?.0;
            Ok(Acc::Hist(scan::Histogram { card: hc, counts }, Found::default()))
        };
        let acc = match agg {
            Agg::CountRows => {
                let (_states, routed) = self.grouped_scan_charge_in(&label, n, groups, 8, max_states)?;
                Acc::Rows(grouped!(None, 8, routed, scan::Counts::new).ok_or_else(failed)?.0)
            }
            // (the rows of each group where the column is blank, and where it is not: rows counted by one
            // column more, of two codes)
            Agg::Count | Agg::CountBlank
                if range.is_none()
                    && card <= bound(MANY_CODES, 0)
                    && let filled = (0..card).map(|code| u32::from(code > 0)).collect::<Vec<u32>>()
                    && let Some(slots) = key.and(scan::KeyPart {
                        codes: column,
                        lut: Some(&filled),
                        card: 2,
                    }) =>
            {
                let (_states, routed) =
                    self.grouped_scan_charge_in(&label, n, groups.saturating_mul(2), 8, max_states)?;
                let counts = scan::scan_groups_within(&sel, &slots, None, 8, routed, scan::Counts::new);
                let (of, _) = counts.as_ref().ok_or_else(failed)?.0.as_chunks::<2>();
                Acc::Blanks(scan::BlankCounts {
                    blank: of.iter().map(|[blank, _]| *blank).collect(),
                    nonblank: of.iter().map(|[_, filled]| *filled).collect(),
                })
            }
            Agg::Count | Agg::CountBlank => {
                let (_states, routed) = self.grouped_scan_charge_in(&label, n, groups, 16, max_states)?;
                Acc::Blanks(grouped!(values, 16, routed, scan::BlankCounts::new).ok_or_else(failed)?)
            }
            // grouped by attributes of the counted values (the customers of each city)
            Agg::Distinct | Agg::DistinctNoBlank
                if range.is_none()
                    && let Some(found) = self.distinct_own(&sel, &key, (column, card), &label) =>
            {
                Acc::Sparse(found)
            }
            Agg::Distinct | Agg::DistinctNoBlank
                if groups
                    .checked_mul(card.max(1).div_ceil(64))
                    .and_then(|w| w.checked_mul(8))
                    .is_none_or(|b| b > dense_distinct_limit()) =>
            {
                // too many groups for a bitmap each: the values each holds, sorted
                let _pairs = self.charge_bytes(
                    &move || format!("the distinct values of {groups} groups"),
                    n.saturating_mul(PAIR_BYTES),
                )?;
                Acc::Sparse(scan::distinct_lists(&sel, &key, column, card).ok_or_else(failed)?)
            }
            Agg::Distinct | Agg::DistinctNoBlank
                if range.is_none()
                    && let Some(_states) = self.room_for(
                        &|| format!("{label} ({groups} groups)"),
                        scan::distinct_bits_bytes(&sel, groups, card),
                    ) =>
            {
                Acc::Distinct(scan::distinct_bits(&sel, &key, column, card).ok_or_else(failed)?)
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
            Agg::Min | Agg::Max if let Some(packed) = ordered => {
                let bytes = scan::END_BYTES;
                let (_states, routed) = self.grouped_scan_charge_in(&label, n, groups, bytes, max_states)?;
                let range = range.map(|_| (lo, groups, max_states));
                let first = bicraft_vertipaq::FIRST_DATA_ID;
                let r = scan::id_ends(&sel, &key, packed, first, routed, range).ok_or_else(failed)?;
                Acc::Ranks {
                    min: r.min,
                    max: r.max,
                    seen: r.seen,
                    order: Some(Arc::new(r.codes)),
                }
            }
            Agg::Min | Agg::Max if compares => {
                let (_states, routed) = self.grouped_scan_charge_in(&label, n, groups, 8, max_states)?;
                let before = self.is_before(d);
                let r = grouped!(values, 8, routed, |len| scan::Compared::new(len, &before));
                let r = self.ends_in_order(d, &r.ok_or_else(failed)?);
                Acc::Ranks {
                    min: r.min,
                    max: r.max,
                    seen: r.seen,
                    order: Some(Arc::new(r.codes)),
                }
            }
            Agg::Min | Agg::Max => {
                let Some(ranks) = ranks else {
                    return internal();
                };
                // (few values beside the rows: their ranks written by data id)
                let packed = d
                    .codes
                    .col_packed()
                    .filter(|p| few.is_none() && p.places() <= n / 4);
                if let Some(packed) = packed {
                    let bytes = scan::END_BYTES;
                    let (_states, routed) =
                        self.grouped_scan_charge_in(&label, n, groups, bytes, max_states)?;
                    let range = range.map(|_| (lo, groups, max_states));
                    let r = scan::rank_ends(&sel, &key, packed, &ranks, routed, range).ok_or_else(failed)?;
                    return Ok(Some(Entry {
                        cards,
                        by: None,
                        acc: Acc::Ranks {
                            min: r.min,
                            max: r.max,
                            seen: r.seen,
                            order,
                        },
                    }));
                }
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
                // the values by data id: a compressed column whose rows are all read, its table of
                // values worth making for the rows
                let packed = d.codes.col_packed().filter(|p| {
                    range.is_none()
                        && few.is_none()
                        && (d.codes.affine().is_some()
                            || (!p.is_far() && p.lut().len() <= bound(MANY_CODES.max(n), 0)))
                });
                match (&sums, &floats, packed) {
                    (Some((is_cur, per_code)), _, _)
                        if range.is_none()
                            && few.is_none()
                            && d.codes.affine().is_none()
                            && let held = self.held_by_value(d, per_code, key.groups())
                            && let Some(by_value) = by_value_serves(&held, key.groups()) =>
                    {
                        let Some(sums) = self.grouped_sums(&sel, &key, &[by_value.summed()])?.pop() else {
                            return internal();
                        };
                        if *is_cur { Acc::Cur(sums) } else { Acc::Int(sums) }
                    }
                    (Some((is_cur, per_code)), _, Some(packed)) => {
                        let kept = match d.codes.affine() {
                            Some(_) => None,
                            None => Some(self.sum_values(d, packed, per_code)?),
                        };
                        let vals = match (d.codes.affine(), kept.as_ref().and_then(|k| k.sums.get())) {
                            (Some((_, base, step)), _) => scan::IdValues::Affine {
                                first: bicraft_vertipaq::FIRST_DATA_ID,
                                base,
                                step,
                            },
                            (None, Some(table)) => scan::IdValues::Kept(table),
                            (None, None) => return internal(),
                        };
                        let Some(sums) = self.grouped_sums(&sel, &key, &[(packed, vals)])?.pop() else {
                            return internal();
                        };
                        if *is_cur { Acc::Cur(sums) } else { Acc::Int(sums) }
                    }
                    (Some((is_cur, per_code)), _, None) => {
                        let (_states, routed) =
                            self.grouped_scan_charge_in(&label, n, groups, 24, max_states)?;
                        let r = grouped!(values, 24, routed, |len| scan::IntSums::new(len, per_code))
                            .ok_or_else(failed)?;
                        let sums = scan::Sums::new(r.sums, r.counts);
                        if *is_cur { Acc::Cur(sums) } else { Acc::Int(sums) }
                    }
                    (None, Some(nums), _) => {
                        let Some(values) = self.real_values(d, nums, n)? else {
                            // (values too far apart for 128 bits, or one that is no finite number: the
                            // rows of each value in every group)
                            return self.sums_of_values((&sel, &key), d, n, cards, range.is_some());
                        };
                        let bytes = scan::REAL_BYTES;
                        let (_states, routed) =
                            self.grouped_scan_charge_in(&label, n, groups, bytes, max_states)?;
                        let range = range.map(|_| (lo, groups, max_states));
                        let sums = scan::real_sums(&sel, &key, d.codes.col(), &values, routed, range)
                            .ok_or_else(failed)?;
                        Acc::Real(values.grid_of(), sums)
                    }
                    _ => return internal(),
                }
            }
            Agg::Median | Agg::Percentile(_) | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP => {
                if agg.is_deviation()
                    && range.is_none()
                    && let Some(acc) = self.moments((&sel, &key), (c, d), (n, max_states))?
                {
                    return Ok(Some(Entry { cards, by: None, acc }));
                }
                let table = hist_card(whole, card);
                let many = range.is_none() && (table.is_none() || found::lists_cost_less(whole, card, n));
                if many
                    && agg == found::NUMBERS
                    && let Some(x) = self.numbers_by_group((&sel, &key), c, d, n)?
                {
                    return Ok(Some(Entry {
                        cards,
                        by: None,
                        acc: Acc::Numbers(x, Found::default()),
                    }));
                }
                let lists = match many {
                    true => self.value_lists((&sel, &key), d, n)?,
                    false => None,
                };
                match (lists, table) {
                    (Some(k), _) => Acc::Counts(k, Found::default()),
                    (None, None) => return Ok(None),
                    (None, Some(hc)) => {
                        let (of, bytes) = states(hc);
                        let (_states, routed) =
                            self.grouped_scan_charge_in(&label, n, of, bytes, max_states)?;
                        histogram(hc, routed)?
                    }
                }
            }
        };
        Ok(Some(Entry { cards, by: None, acc }))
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
                V::of_code(&d.values, code)
            }
            Acc::Cur(sums) => {
                let (total, count) = sums.get(g);
                if count == 0 {
                    return Ok(V::Blank);
                }
                return Ok(V::amount_of(match agg {
                    Agg::Avg => currency::div_wide(total, i128::from(count)),
                    _ => Some(total),
                })?);
            }
            Acc::Int(sums) => {
                let (total, count) = sums.get(g);
                if count == 0 {
                    return Ok(V::Blank);
                }
                match agg {
                    Agg::Avg => V::Num(total as f64 / count as f64),
                    _ => V::whole_result(total),
                }
            }
            Acc::Real(grid, sums) => {
                let (total, count) = sums.get(g);
                if count == 0 {
                    return Ok(V::Blank);
                }
                let total = grid.value(total);
                match agg {
                    Agg::Avg => V::Num(total / count as f64),
                    _ => V::Num(total),
                }
            }
            Acc::Moments(grid, v) => {
                return v.get(g).map_or(Ok(V::Blank), |m| deviation(agg, m, *grid));
            }
            Acc::Hist(..) | Acc::Counts(..) | Acc::Numbers(..) => return self.found_value(agg, c, d, e, g),
            Acc::Value(v) => v.clone(),
            Acc::Values(v) => v.get(g).cloned().unwrap_or(V::Blank),
        })
    }
}

/// Whether `e` lists so many distinct values that merging them for fewer groups takes longer than a scan
/// of the `rows` rows by those groups.
fn long_lists(e: &Entry, rows: usize) -> bool {
    // (at 10 M rows, 4 threads: some 14 ns a value on the one thread that merges, 4 a row)
    matches!(&e.acc, Acc::Sparse(s) if s.codes.len().saturating_mul(4) > rows)
}

/// Rows [`met_before_blank`] reads at a time.
const FIRST_ROWS: usize = 2048;

/// How many values the rows of `d` hold before its first blank one, codes being numbered as the rows
/// meet them; `None`: no blank among its first rows (an eighth of them), where counting them on every
/// thread costs less.
fn met_before_blank(d: &ColData) -> Option<u32> {
    let col = d.codes.col();
    let n = d.codes.len();
    let mut buf = Vec::new();
    let mut last = 0u32;
    for start in (0..n.div_ceil(8).max(FIRST_ROWS.min(n))).step_by(FIRST_ROWS) {
        let len = FIRST_ROWS.min(n.saturating_sub(start));
        for c in col.block(start, len, &mut buf) {
            if *c == 0 {
                return Some(last);
            }
            last = last.max(*c);
        }
    }
    None
}

/// The distinct values of `d` as bitmaps of its codes, where they were told apart by data id.
pub(super) fn by_code(d: &ColData, s: scan::Distinct) -> scan::Distinct {
    match &d.codes {
        // (unpacked since or not)
        Codes::Packed { packed, .. } => s.by_code(packed.lut(), d.values.len()),
        Codes::Plain(_) => s,
    }
}

/// Rows from which the codes they hold are found by a scan: fewer are looked at one by one.
const MET_ROWS: Seam = seam("storage::MET_ROWS", 1 << 16, 20);

/// Whether each code of `d` is one of a row of `rows` that is true, by a scan. `None`: a table too small
/// for one, or it failed.
pub(super) fn codes_met(d: &ColData, rows: &[bool]) -> Option<Vec<bool>> {
    let (n, card) = (d.codes.len(), d.values.len());
    if n < MET_ROWS.get() {
        return None;
    }
    let sel = scan::Selection {
        rows: n,
        masks: vec![rows.get(..n)?],
        ..scan::Selection::default()
    };
    let met = scan::distinct_bits(&sel, &scan::Key::single(), d.codes.col(), card)?;
    let met = by_code(d, met);
    Some(scan::pool::table(card, |c| {
        met.bits.get(c / 64).is_some_and(|w| (w >> (c % 64)) & 1 != 0)
    }))
}

/// The codes of `d` that group `g` of `s` holds, ascending.
fn listed(d: &ColData, s: &scan::SparseDistinct, g: usize) -> Vec<u32> {
    // (unpacked since or not)
    s.codes_of(g, d.codes.as_packed().map(scan::Packed::lut))
}

/// [`MAX_HISTOGRAM`], or the limit a test sets.
fn histogram_limit() -> usize {
    #[cfg(test)]
    {
        HISTOGRAM.with(|h| bound(h.get(), 0))
    }
    #[cfg(not(test))]
    {
        MAX_HISTOGRAM
    }
}

#[cfg(test)]
thread_local! {
    /// The scans that gave lists of values ([`Acc::Counts`]), for the tests.
    pub(super) static COUNTS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The scans that gave the count, the sum and the sum of the squares of each group ([`Acc::Moments`]), for the tests.
    pub(super) static SQUARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The scans that gave the numbers of each group ([`Acc::Numbers`]), for the tests.
    pub(super) static NUMBERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The lists of values read from a scan of several cells ([`Engine::values_by_cell`]), for the
    /// tests.
    pub(super) static LISTED_BY_CELL: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Sets of rows looked for among those that fewer filters keep, for the tests.
    pub(super) static AMONG_KNOWN: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Slicers whose first choice was a filter of the scan, for the tests.
    pub(super) static FIRST_CHOICES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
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

/// Scans that gave the squares of each group so far on this thread.
#[cfg(test)]
pub(super) fn squares_hits() -> usize {
    SQUARED.with(std::cell::Cell::get)
}

/// Scans that gave the numbers of each group so far on this thread.
#[cfg(test)]
pub(super) fn numbers_hits() -> usize {
    NUMBERED.with(std::cell::Cell::get)
}

/// The cells of a kept table.
fn cells_of(t: &Tab) -> usize {
    match t {
        // (cells kept as one row, without columns)
        Tab::Tuples { cols, rows, .. } if cols.is_empty() => {
            rows.iter().fold(0, |n, r| n.saturating_add(r.len().max(1)))
        }
        Tab::Tuples { cols, rows, .. } => rows.len().saturating_mul(cols.len()),
        Tab::Rows { rows, .. } => rows.len(),
    }
}

/// (the numbers of its groups are counted once, with [`Store::numbered`])
fn entry_bytes(e: &Entry) -> usize {
    match &e.acc {
        Acc::Rows(v) => v.len() * 8,
        Acc::Blanks(b) => b.blank.len() * 16,
        Acc::Distinct(s) => s.bits.len() * 8,
        Acc::Sparse(s) => s.bytes(),
        Acc::Ranks { min, order, .. } => min.len() * 9 + order.as_ref().map_or(0, |o| o.len() * 4),
        Acc::Cur(sums) | Acc::Int(sums) | Acc::Real(_, sums) => sums.bytes(),
        Acc::Moments(_, v) => std::mem::size_of_val(v.as_slice()),
        Acc::Hist(h, _) => h.counts.len() * 8,
        Acc::Counts(k, _) => k.bytes(),
        Acc::Numbers(x, _) => x.bytes(),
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
            | "DATEDIFF"
            | "EDATE"
            | "EOMONTH"
            | "CURRENCY"
    ) || (up == "MIN" || up == "MAX") && n == 2
        || super::math::handles(up)
        || super::text::handles(up)
        || super::finance::handles(up)
        || super::stats::handles(up)
        || super::outer::handles_order(up)
}

/// Whether argument `i` of the function `up` is a word (`DATEDIFF(…, DAY)`, `CONVERT(…, INTEGER)`,
/// `ISAFTER(…, DESC)`), whatever is named so.
pub(super) fn word_argument(up: &str, i: usize) -> bool {
    matches!((up, i), ("DATEDIFF", 2) | ("CONVERT", 1)) || super::outer::handles_order(up) && i % 3 == 2
}
