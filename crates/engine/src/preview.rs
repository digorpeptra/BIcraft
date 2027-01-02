//! Data preview for the live viewer (M8.2): a small evaluated result per visual
//! (`visual.data` in `docs/dev/viewer.md`, "The rows of a visual").
//!
//! For each visual: group by the bound columns, aggregate the bound aggregations, and evaluate
//! the bound measures when their expression is a simple aggregation of a column (`SUM`,
//! `AVERAGE`, `MIN`, `MAX`, `COUNT`, `COUNTROWS`, `DISTINCTCOUNT`, …), `DIVIDE`, `BLANK()`,
//! `VAR`/`RETURN`, references to other such measures, and arithmetic between them and constants.
//! Visuals this fast path cannot express go to the general evaluator ([`general`]: filter
//! context, `CALCULATE`, time intelligence, iterators); what neither evaluates is `unsupported`,
//! with the reason.
//!
//! Grouping by a column of another table follows active many-to-one (or one-to-one)
//! relationships from the aggregated table, up to [`MAX_HOPS`] hops; any other shape is
//! `unsupported`. Report, page and visual filters and the page's slicer selections are applied
//! ([`filters`]): column conditions and top N filters through the general evaluator's filter
//! context (the fast path reads the rows they leave), measure conditions on the visual's rows.
//! A condition that cannot be read is named in `filters_ignored_reason`; a filter that cannot be applied fails the visual. Categories sort by
//! their sort-by column; conditional formatting is evaluated against the rows ([`format`]).
//!
//! Table data comes from (in order) the PBIX `DataModel` or the PBIP `.pbi/cache.abf`
//! (VertiPaq columns decoded lazily, see [`store`]), then literal partitions
//! (`bicraft_data::load_partition`); otherwise `unavailable`.
//!
//! Everything is cached in the session ([`PreviewCache`]): the decompressed backup and decoded
//! columns until the source data changes, and results keyed by (data generation, model hash,
//! visual type + fields + query). A snapshot computes missing results within a time budget,
//! active page first, then pages that changed since the last snapshot, then the rest; visuals
//! left over get `data: null` and are computed by a later snapshot.

#[path = "preview_store.rs"]
pub(crate) mod store;

#[path = "preview_memory.rs"]
pub(crate) mod memory;
#[path = "preview_stored.rs"]
mod stored;

#[path = "preview_crc_file.rs"]
mod crc_file;
#[path = "preview_first_page.rs"]
mod first_page;
#[path = "preview_fuzz.rs"]
pub mod fuzz;
pub(crate) use first_page::read_ahead as read_first_page_ahead;
#[path = "preview_facts.rs"]
pub(crate) mod facts;
#[path = "preview_kept.rs"]
pub(crate) mod kept;

#[path = "preview_eval.rs"]
mod general;

#[path = "preview_no_values.rs"]
pub(crate) mod no_values;

#[path = "preview_currency.rs"]
mod currency;

#[path = "preview_whole.rs"]
pub(crate) mod whole;
#[path = "preview_window_rows.rs"]
mod window_rows;

#[path = "preview_filters.rs"]
pub(crate) mod filters;

#[path = "preview_records.rs"]
pub(crate) mod records;

#[path = "preview_format.rs"]
mod format;

#[path = "preview_field_params.rs"]
mod field_params;

#[path = "preview_matrix.rs"]
mod matrix;

#[path = "preview_wider.rs"]
pub(crate) mod wider;

#[path = "preview_rest.rs"]
pub(crate) mod rest;

#[path = "preview_own.rs"]
pub(crate) mod own;

#[path = "preview_show.rs"]
pub(crate) mod show;

#[path = "preview_viscalc.rs"]
mod viscalc;

#[path = "preview_decomp.rs"]
pub(crate) mod decomp;

#[path = "preview_sparklines.rs"]
mod sparks;
use bicraft_model::NameCase;
use bicraft_scan::pool::Once as _;
pub(crate) use decomp::{DECOMP_STATE, decomp_action, decomp_state};

#[path = "preview_answers.rs"]
mod answers;
#[path = "preview_fork.rs"]
mod fork;
#[cfg(test)]
pub(crate) use fork::FORK_AFTER;

#[path = "preview_rls.rs"]
mod rls;
pub(crate) use matrix::literal as literal_value;
pub(crate) use rls::{Seen, is_unread_said_in, number_bits, object_security};

#[path = "preview_key_influencers.rs"]
pub(crate) mod key_influencers;

#[path = "preview_perf.rs"]
pub(crate) mod perf;

#[path = "preview_rows.rs"]
pub(crate) mod rows;

#[path = "preview_columns.rs"]
pub(crate) mod columns;

#[path = "preview_own_rows.rs"]
pub(crate) mod own_rows;

#[path = "preview_every.rs"]
pub(crate) mod every;

#[path = "preview_dq.rs"]
mod dq;

#[path = "preview_user_aggs.rs"]
mod user_aggs;

#[path = "preview_analytics.rs"]
mod analytics;
#[path = "preview_axis_order.rs"]
mod axis_order;
#[path = "preview_of_all.rs"]
pub(crate) mod of_all;
#[path = "preview_places.rs"]
pub(crate) mod places;
#[path = "preview_said.rs"]
pub(crate) mod said;
#[path = "preview_scatter.rs"]
pub(crate) mod scatter;
#[path = "preview_sums.rs"]
mod sums;
#[path = "preview_untotalled.rs"]
pub(crate) mod untotalled;

#[path = "preview_lit.rs"]
mod lit;
#[path = "preview_moment.rs"]
pub(crate) mod moment;

#[path = "preview_bound_together.rs"]
mod bound_together;
#[path = "preview_last.rs"]
pub(crate) mod last;
pub(crate) use general::storage::aggs::disk::sources_of as aggs_sources;
#[cfg(test)]
pub(crate) use general::storage::aggs::set_test_aggregations;
#[path = "preview_making.rs"]
mod making;
#[path = "preview_plans.rs"]
mod plans;
#[path = "preview_slicer_items.rs"]
mod slicer_items;
#[path = "preview_ranks_of_some.rs"]
mod some_ranks;
#[path = "preview_sort.rs"]
mod sort;

pub(crate) use general::answer::{Answer, text_of, with_rows};
#[cfg(test)]
pub(crate) use general::asked_of;
pub(crate) use general::most_rows;
pub(crate) use general::pieces::cased;
pub(crate) use general::query::{DATA_UNAVAILABLE, NOT_VALID, OVER_BUDGET, dax_evaluate, dax_evaluate_text};
pub(crate) use general::stack::ample;
pub(crate) use general::structural::{ComputedCols, EvalTable, StructEval};
pub(crate) use stored::{Given, View, keeps_rows, loaded_not_held, not_held};

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};
use std::hash::{BuildHasherDefault, Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_model::{Relationship, SemanticModel};
use bicraft_report::{FieldRef, Report, Visual};
use bicraft_vertipaq::CellValue;
use bicraft_vertipaq::system::TextStorage;
use serde_json::{Map, Value, json};

use crate::kept_here::Home;
use crate::refs::same_field;
use crate::visual_rows::{Cut, Held};
use crate::{Session, Source};
use currency::Kind;
use filters::{Applied, CmpOp, Cond, Item, Operand, Val};
use making::Taken;
use said::Lacks;
pub(crate) use store::Key;
use store::{
    ColData, LiteralTable, Miss, Sources, VertipaqStore, literal_key, load_columns, load_literal,
    model_table, read_table,
};

/// Most relationship hops between an aggregated table and a grouping column's table.
pub(crate) const MAX_HOPS: usize = 4;
/// Deepest measure-reference / expression nesting evaluated.
const MAX_DEPTH: usize = 48;
/// Largest decompressed backup kept in memory for the preview and DAX queries (the storage
/// engine scans the decoded codes, not the backup; 8 GiB holds a fact of several hundred million
/// rows).
pub(crate) const MAX_BACKUP_BYTES: usize = if usize::BITS > 32 { 8 << 30 } else { usize::MAX };
/// The same for a backup read where it is, a block at a time: what a question reads of it is bounded, not its
/// size. A file that declares more is not one that a save ever wrote.
pub(crate) const RANGED_BACKUP_BYTES: usize = if usize::BITS > 32 { 1 << 40 } else { usize::MAX };
/// Largest table (rows) the storage engine reads for the viewer's visuals, as for `dax.evaluate`
/// (codes and row numbers are 32-bit); memory is bounded by the session's memory limit
/// (`docs/dev/memory-and-files.md`, "Memory limits"), not by a row count.
pub(crate) const STORAGE_TABLE_ROWS: usize = 2_000_000_000;
/// Most rows a calculated column the data does not hold is computed over ([`Ctx::computed`]),
/// and the longest time it may take.
const MAX_COMPUTED_ROWS: usize = 2_000_000;
const COMPUTED_BUDGET: std::time::Duration = std::time::Duration::from_secs(60);
/// Most calculated tables and columns computed one inside another when a table is
/// ([`Ctx::computed_table`]): each one nests the evaluator once more.
const MAX_COMPUTED_DEPTH: usize = 16;

/// Caps for the preview (from `SnapshotLimits`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct PreviewLimits {
    pub rows_per_visual: usize,
    /// Only the first `rows_per_visual` rows are wanted (an export, `export_rows`; a table of
    /// more rows than the evaluators hold, [`first_rows`]): a visual of grouping columns only
    /// keeps the first combinations in its order while it reads the rows, instead of grouping
    /// every row ([`Eval::top_rows`]).
    pub top_rows: bool,
    /// The visual's rows left out before the `rows_per_visual` rows given: a window of its rows
    /// past the first (`visual.rows`, [`visual_window`]); 0 elsewhere. The whole result is still
    /// read and sorted, so `total_rows` and the totals are the whole result's.
    pub offset: usize,
    /// A chart's whole result for its windows (`visual.rows`, [`visual_window`]) that is drawn
    /// whole, its points reduced, when its axis turns out continuous: the rows drawn are then
    /// chosen before the rows are written ([`finish_data`]), not from every row written.
    pub reduce: bool,
    /// Largest table (rows) read: the storage engine's limit for the viewer's visuals
    /// ([`STORAGE_TABLE_ROWS`]), the caller's own cap elsewhere.
    pub table_rows: usize,
    /// Largest table (rows) the row-by-row evaluator reads ([`grid`]): a visual the storage
    /// engine cannot evaluate falls back to it only under this cap
    /// (`SnapshotLimits::data_table_rows` in the viewer).
    pub fallback_rows: usize,
    pub budget: Duration,
    /// What `TODAY()`/`NOW()` return: days since 1899-12-30 ([`filters::clock`]), the local
    /// time of Desktop's machine.
    pub now: f64,
    /// Local time minus UTC, in days: `UTCNOW()` is `now - utc_offset` (the caller's
    /// `utc_offset_minutes`, else the process's local clock, `crate::clock`).
    pub utc_offset: f64,
}

/// Most members of its columns a matrix draws.
const MATRIX_COLUMNS: usize = bicraft_render::MAX_MATRIX_COLUMNS;

impl PreviewLimits {
    /// The limits of visual `v`: one of BIcraft's own reads as many rows as Power BI gives it
    /// (its counts and shares are of them all, and it says what it leaves out:
    /// docs/dev/render.md, "Limits of BIcraft's own visuals"), and so does a KPI, whose value is that of its last
    /// step; the others read
    /// theirs in windows past the first (`visual.rows`).
    fn for_visual(&self, v: &Visual) -> PreviewLimits {
        let kind = v.visual_type.as_deref();
        let own = match kind {
            Some(t) if t.eq_ignore_ascii_case("kpi") => bicraft_render::cuts::MAX_ROWS,
            // (a scatter chart's heat map, its sample and its averages are made from every row)
            // (and the sample of a map from every place)
            _ if scatter::asked(v).is_some() || of_all::asked(v).is_some() || places::kind(v).is_some() => {
                crate::visual_rows::whole_rows()
            }
            _ if scatter::is_classic(v) => scatter::volume(v),
            // (a matrix without rows has a row for each of its columns: as many as it draws)
            Some("pivotTable") if !v.fields.iter().any(|b| b.role.eq_ignore_ascii_case("Rows")) => {
                MATRIX_COLUMNS
            }
            t => t.and_then(crate::builtin_visuals::find).map_or(0, |b| b.rows),
        };
        PreviewLimits {
            rows_per_visual: own.max(self.rows_per_visual),
            ..*self
        }
    }
}

/// A session's state, which other sessions may ask to free memory (`bicraft_mem::Evictor`).
#[derive(Default)]
struct StateCell(Mutex<State>);

impl bicraft_mem::Evictor for StateCell {
    /// Frees what the session keeps (storage caches, then its least recently used columns not in
    /// use, then its segment cache) when its state is not busy; never waits.
    fn evict(&self, want: usize) -> usize {
        match self.0.try_lock() {
            Ok(mut st) => st.evict_kept(want),
            Err(_) => 0,
        }
    }
}

/// What each visual showed, by (page, visual): the key it was computed under, and its data.
type Shown = HashMap<(String, String), (u64, Arc<Value>)>;

/// What the evaluations that read the same rows make for one another (`preview_making.rs`).
#[derive(Default)]
struct Together {
    /// Under roles: the columns of the rows they keep, by lower-cased (table, column).
    kept: making::Making<(String, String), ColData, 1>,
    /// The grouped scans.
    scans: general::storage::Scans,
    /// The codes that relationships lead to.
    maps: general::rels::Maps,
}

impl Together {
    fn clear(&self) {
        self.kept.clear();
        self.scans.clear();
        self.maps.clear();
    }
}

/// Per-session preview cache. Interior mutability: `Session::snapshot` takes `&self`.
#[derive(Default)]
pub struct PreviewCache {
    /// Shared with the memory pool's evictors (a weak reference: lot 5).
    state: Arc<StateCell>,
    /// The state is registered as an evictor with its pool.
    registered: AtomicBool,
    /// [`background_work`] has something to do (a query wanted aggregations, `dax.aggregations`
    /// ran, or the session changed while it has aggregations): without it, background work
    /// neither locks nor synchronizes.
    pending: AtomicBool,
    /// The session has aggregations (planned, built, wanted or being built): a new revision
    /// makes background work pending (the report is derived again off the query path).
    has_aggs: AtomicBool,
    /// `model.refresh` ran: background work starts the aggregation jobs of every fact the report
    /// needs, without waiting for a query to want them.
    eager: AtomicBool,
    /// What the evaluations beside the main state start from and give back (`preview_fork.rs`).
    beside: fork::Beside,
    /// Stored columns being read now, by (data generation, table, column): a concurrent
    /// evaluation waits for the read instead of making a second copy.
    loading: fork::Reads,
    /// The states of View as evaluations (`preview_rls.rs`), one for the callers whose roles
    /// keep the same rows: their own caches, over those rows.
    secured: rls::SecuredStates,
    /// Refresh visuals (`report.refresh_visuals`, `optimize.rs`): the next snapshot evaluates the
    /// visuals of a paused report once.
    refresh: AtomicBool,
    /// Which visuals read the time of day, at the revision given ([`moment::Moments::of`]).
    moments: Mutex<Option<(u64, Arc<moment::Moments>)>>,
    /// Whether some value depends on the reader's language, at the revision given ([`moment::by_language`]).
    by_language: Mutex<Option<(u64, bool)>>,
    /// One more than the last revision at which something computed in the session read the time of day ([`moment::ReadClock`]).
    of_a_moment: std::sync::atomic::AtomicU64,
    /// A visual's own Refresh (`visual.refresh`, `optimize.rs`): the next snapshot evaluates
    /// these (page, visual) of a paused report once, the others staying paused.
    refresh_one: Mutex<std::collections::HashSet<(String, String)>>,
    /// The visuals' answers kept for every caller (`preview_answers.rs`).
    answers: Arc<answers::Answers>,
    /// What the storage engine of the main state keeps, for the evaluations beside it
    /// (`preview_eval_lent.rs`).
    lent: Arc<general::storage::lent::Lent>,
    /// What the evaluations of the main state and beside it make for one another (`preview_making.rs`).
    together: Arc<Together>,
    /// The DAX queries read, by their text (`preview_plans.rs`).
    plans: plans::Plans,
    /// Page name → hash of its visuals at the last snapshot.
    page_hashes: Mutex<HashMap<String, u64>>,
    /// The data each visual last showed: what a paused report keeps showing.
    shown: Mutex<Shown>,
    /// The measure-bound values (`report_bound`) each visual last showed, likewise.
    shown_bound: Mutex<HashMap<(String, String), Value>>,
    /// Rows read from DirectQuery tables' sources (`preview_dq.rs`), by table and query.
    dq: Mutex<dq::Cache>,
    /// Tests: times background work took the lock.
    #[cfg(test)]
    background_locks: std::sync::atomic::AtomicU64,
}

impl std::fmt::Debug for PreviewCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PreviewCache").finish_non_exhaustive()
    }
}

impl PreviewCache {
    /// The memory pool this session reserves against (the process' unless a test gave it one).
    pub(crate) fn memory_pool(&self) -> &'static bicraft_mem::Pool {
        self.lock().memory.process_pool()
    }

    /// Tests: reserve against `pool` instead of the process' pool.
    #[cfg(test)]
    pub(crate) fn set_memory_pool(&self, pool: &'static bicraft_mem::Pool) {
        self.lock().memory.pool = Some(pool);
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        match self.state.0.lock() {
            Ok(g) => self.adopt(g),
            Err(poisoned) => self.adopt_poisoned(poisoned.into_inner()),
        }
    }

    /// The main state after a panic while computing: start over from an empty cache.
    fn adopt_poisoned<'a>(&'a self, mut g: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        *g = State::default();
        // a new state counts its data generations from zero again: reads listed and answers kept
        // under the old numbers must not match, nor what the forks were lent
        self.answers.clear();
        self.lent.end();
        self.together.clear();
        self.beside.forget();
        self.loading.clear();
        self.state.0.clear_poison();
        self.adopt(g)
    }

    /// The main state just locked: registered with its memory pool when there is a limit.
    fn adopt<'a>(&'a self, mut g: MutexGuard<'a, State>) -> MutexGuard<'a, State> {
        if !Arc::ptr_eq(&g.results.answers, &self.answers) {
            g.results.answers = Arc::clone(&self.answers);
            g.lent = Arc::clone(&self.lent);
            g.together = Arc::clone(&self.together);
        }
        // under a memory limit, other sessions may ask this one to free what it keeps
        if g.memory.limit().is_some() && !self.registered.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let weak: std::sync::Weak<dyn bicraft_mem::Evictor> =
                Arc::downgrade(&(Arc::clone(&self.state) as Arc<dyn bicraft_mem::Evictor>));
            g.memory.pool().register(weak);
            let weak: std::sync::Weak<dyn bicraft_mem::Evictor> =
                Arc::downgrade(&(Arc::clone(&self.answers) as Arc<dyn bicraft_mem::Evictor>));
            g.memory.pool().register(weak);
        }
        g
    }

    /// Hands over the backup `file.open` just decompressed from the open package's `DataModel`
    /// part (to read its model), so the first query reads the stored data from it instead of
    /// decompressing the part again. Kept with the identity of the part it came from
    /// ([`part_identity`]): used once, only while the session's `DataModel` is still that part.
    pub(crate) fn seed_backup(&self, part: &bicraft_opc::Part, abf: Vec<u8>) {
        self.lock().seeded = Some((part_identity(part), Seed::Backup(abf)));
    }

    /// Hands over the store `file.open` opened under a memory budget: its backup already in a
    /// temporary file, decompressed there as a stream (`docs/dev/memory-and-files.md`, "The backup under a limit").
    pub(crate) fn seed_store(&self, part: &bicraft_opc::Part, store: VertipaqStore) {
        self.lock().seeded = Some((part_identity(part), Seed::Store(store)));
    }

    /// Forgets the backup or store handed over and not read yet: its file is not the open one.
    pub(crate) fn forget_seed(&self) {
        self.lock().seeded = None;
    }

    /// Whether `file.open` leaves the backup in a temporary file ([`memory::Memory::spills`]).
    pub(crate) fn spills(&self) -> bool {
        self.lock().memory.spills(None)
    }

    /// Refresh visuals: the next snapshot evaluates a paused report's visuals once.
    pub(crate) fn request_refresh(&self) {
        self.refresh.store(true, Ordering::Release);
    }

    /// Whether a Refresh visuals or a visual's Refresh waits for the next snapshot (without
    /// taking it).
    pub(crate) fn refresh_requested(&self) -> bool {
        self.refresh.load(Ordering::Acquire)
            || !self
                .refresh_one
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_empty()
    }

    /// Whether a refresh was asked for since the last call (and takes it).
    pub(crate) fn take_refresh(&self) -> bool {
        self.refresh.swap(false, Ordering::AcqRel)
    }

    /// A visual's Refresh: the next snapshot evaluates visual `visual` of page `page` once.
    pub(crate) fn request_refresh_one(&self, page: &str, visual: &str) {
        self.refresh_one
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert((page.to_string(), visual.to_string()));
    }

    /// The visuals whose Refresh was asked for since the last call (and takes them).
    pub(crate) fn take_refresh_one(&self) -> std::collections::HashSet<(String, String)> {
        std::mem::take(
            &mut *self
                .refresh_one
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        )
    }

    fn shown(&self) -> MutexGuard<'_, Shown> {
        self.shown
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn page_hashes(&self) -> MutexGuard<'_, HashMap<String, u64>> {
        self.page_hashes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn shown_bound(&self) -> MutexGuard<'_, HashMap<(String, String), Value>> {
        self.shown_bound
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Forgets the rows read from DirectQuery sources (`view.set_direct_query`, `model.refresh`).
    pub(crate) fn dq_clear(&self) {
        self.dq
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// The time left before the rows kept from DirectQuery sources are `most` old; `None`: none is kept.
    pub(crate) fn dq_old_in(&self, most: std::time::Duration) -> Option<std::time::Duration> {
        self.dq_cache().old_in(most)
    }

    /// The time left before a DirectQuery source that failed is asked again; `None`: none did.
    pub(crate) fn dq_retry_in(&self) -> Option<std::time::Duration> {
        self.dq_cache().retry_in()
    }

    /// Forgets what DirectQuery sources did not tell, not what they told.
    pub(crate) fn dq_forget_failures(&self) {
        self.dq_cache().forget_failures();
    }

    fn dq_cache(&self) -> MutexGuard<'_, dq::Cache> {
        self.dq.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Background work has something to do.
    pub(crate) fn set_pending(&self) {
        self.pending.store(true, Ordering::Release);
    }

    /// The session has aggregations: they follow its revisions (see [`PreviewCache::revised`]).
    fn set_has_aggs(&self) {
        self.has_aggs.store(true, Ordering::Release);
    }

    /// `model.refresh` succeeded: the report's aggregations are built eagerly over the new data
    /// (when the session is idle, as every aggregation job).
    pub(crate) fn refreshed(&self) {
        self.eager.store(true, Ordering::Release);
        self.set_has_aggs();
        self.set_pending();
    }

    /// A refresh asked for eager aggregations, not started yet.
    fn eager_pending(&self) -> bool {
        self.eager.load(Ordering::Acquire)
    }

    /// Takes the eager request of a refresh.
    fn take_eager(&self) -> bool {
        self.eager.swap(false, Ordering::AcqRel)
    }

    /// The session's revision is the one `dax.clear_cache` just made: the open file, the model and the
    /// report are those of the revision before, so the next query does not read them again. (A
    /// project's data may have changed in its folder meanwhile: it is looked at again.)
    pub(crate) fn same_as_before(&self, s: &Session) {
        self.plans.same_as_before(s.revision);
        if !matches!(s.source, Some(Source::Package { .. })) {
            return;
        }
        let mut st = self.lock();
        if st.revision.is_some() && st.revision == s.revision.checked_sub(1) {
            st.revision = Some(s.revision);
        }
    }

    /// The session changed (a new revision): background work is pending only when it has
    /// aggregations to follow.
    pub(crate) fn revised(&self) {
        if self.has_aggs.load(Ordering::Acquire) {
            self.set_pending();
        }
    }
}

/// A computed calculated column: what it was computed from, and its values.
type Computed = (Made, Result<Arc<ColData>, Miss>);

/// What a calculated column or table was computed from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Made {
    model: u64,
    /// The print of what it reads in the model ([`State::made`]); `None`: the whole model.
    print: Option<u64>,
    generation: u64,
}

impl Made {
    /// Whether what was computed from this is what would be from `now`: the same model, or an edit of what it does not read.
    fn stands(&self, now: &Made) -> bool {
        self.generation == now.generation
            && (self.model == now.model || self.print.is_some() && self.print == now.print)
    }
}

#[cfg(test)]
thread_local! {
    /// Calculated columns computed on this thread.
    static COLUMNS_COMPUTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Calculated tables and columns of a model whose prints are made: each is compared with the others.
const MOST_PRINTS: usize = 256;

/// The print of each calculated table (no column) and column of a model, by their lower-cased names.
type Prints = HashMap<(String, Option<String>), u64>;

#[derive(Default)]
struct State {
    /// Session revision the cache was last synchronized with.
    revision: Option<u64>,
    /// Fingerprint of the source's stored data (DataModel / cache.abf).
    source_fp: Option<u64>,
    /// [`source_marks`] when `source_fp` was taken.
    source_marks: Option<u64>,
    /// [`data_identity`] of the data of `source_fp`: (source fingerprint, identity).
    identity: Option<(u64, u64)>,
    /// Bumped whenever the stored data changes.
    generation: u64,
    /// The opened backup, read under the session's names (`view`): `None` until first needed.
    store: Option<Result<Arc<VertipaqStore>, String>>,
    /// The opened backup as the file names it.
    opened: Option<Arc<VertipaqStore>>,
    /// What unsaved edits changed of the names and rows the backup holds (`preview_stored.rs`).
    view: Option<Arc<stored::View>>,
    /// Which rows are the newest of each table of a project ([`crate::newest_rows`]).
    newest: Option<Arc<crate::newest_rows::Newest>>,
    /// The backup `file.open` decompressed, with the identity of the `DataModel` part it
    /// came from ([`PreviewCache::seed_backup`]): the store opens from it once.
    seeded: Option<((u64, usize, usize), Seed)>,
    /// bicraft's own data snapshot of a PBIP project (`crate::refresh`): `None` until first
    /// needed, then the snapshot when it is the data to read.
    own: Option<Option<Arc<own_rows::OwnRows>>>,
    /// Decoded backup columns, by lower-cased (table, column).
    columns: HashMap<(String, String), Result<Arc<ColData>, Miss>>,
    /// Row counts of stored tables given new data by a structural save or a PBIX refresh
    /// (`StructEval::provide`), by lower-cased name: they override the stored counts.
    provided_rows: HashMap<String, usize>,
    /// Columns a structural save or a refresh provides encoded (`StructEval::provide_coded`), by
    /// lower-cased (table, column).
    late: HashMap<(String, String), Arc<store::LateColumn>>,
    /// Literal tables by lower-cased name: (fingerprint, data).
    literal: HashMap<String, (u64, Result<Arc<LiteralTable>, Miss>)>,
    /// What the rows of those that their own queries gave depend on ([`crate::read_rows::reads`]), by the same name.
    literal_reads: HashMap<String, u64>,
    /// The bytes of the memory limit that were left when a table was refused for want of them.
    short: HashMap<String, usize>,
    /// Columns of literal tables read alone for a check ([`Ctx::checked`]), by lower-cased (table,
    /// column): (fingerprint, data).
    checked: HashMap<(String, String), (u64, Arc<ColData>)>,
    /// Calculated columns being computed now ([`Ctx::computed`]), by lower-cased (table,
    /// column): a column that reads itself again fails instead of recursing.
    computing: std::collections::HashSet<(String, String)>,
    /// Calculated columns computed by [`Ctx::computed`], by lower-cased (table, column): (the
    /// model hash and data generation they were computed at, their values).
    computed: HashMap<(String, String), Computed>,
    /// [`State::model_hash`] of the model the calculated tables of `literal` were computed from
    /// ([`Ctx::computed_table`]); `None`: not known (a table another evaluation computed).
    computed_model: HashMap<String, Made>,
    /// The prints of the model of a hash ([`State::made`]).
    prints: Option<(u64, Prints)>,
    /// The time the evaluation going on is asked at, and the one that what is computed here was computed at.
    at: moment::At,
    read_clock: Arc<moment::ReadClock>,
    /// Columns or tables being computed one inside another: what they read of the clock is noted ([`Ctx::note_clock`]).
    defining: usize,
    /// The calculated table being computed, or the last one, met [`MAX_COMPUTED_DEPTH`].
    too_deep: bool,
    /// Fingerprint of what every loaded partition depends on besides its own definition.
    literal_inputs: Option<u64>,
    /// Hash of the model, computed on first use after each synchronization ([`State::model_hash`]).
    model_hash: Option<u64>,
    /// The visuals' answers, shared by every state of the session (`preview_answers.rs`).
    results: answers::Results,
    /// The storage engine's caches kept between evaluations ([`general::storage::Store`]).
    storage: Option<general::storage::Store>,
    /// The emptying of the session's caches that these followed ([`State::follow_emptied`]).
    emptied: u64,
    /// What of it the forks start from (the main state's; another one lends nothing).
    lent: Arc<general::storage::lent::Lent>,
    /// What it makes for the evaluations that read the same rows at the same time, and they for it.
    together: Arc<Together>,
    /// The parts of columns that could not be read before the evaluation going on ([`State::read_whole`]).
    unread_before: (u64, u64),
    /// Relationship code maps and blank-key flags (`preview_eval_rels.rs`), kept by
    /// `dax.clear_cache`, dropped with the model or data they were built from.
    rel_indexes: general::rels::RelIndexes,
    /// What evaluations read from the text of the session's measures, for one model hash.
    measure_facts: Option<general::rels::MeasureFacts>,
    /// The shape of the session's model as evaluations read it, for one model hash
    /// ([`general::Registry`]).
    registry: Option<Arc<general::Registry>>,
    /// The report-derived aggregations (`preview_eval_aggs.rs`), kept by `dax.clear_cache`.
    aggs: Option<general::storage::aggs::AggState>,
    /// The session's aggregation settings (`dax.aggregations {enabled}`; tests set the others):
    /// each `None` falls back to the process' environment, read once.
    aggs_config: general::storage::aggs::AggConfig,
    /// Tests: synchronizations that did work, and model hashes computed.
    #[cfg(test)]
    syncs: u64,
    #[cfg(test)]
    model_hashes: u64,
    /// Evaluations in flight and the end of the last one: background aggregation jobs wait for
    /// the session to be idle.
    activity: Arc<general::storage::aggs::Activity>,
    /// The memory budget's accounting (`docs/dev/memory-and-files.md`, "What is dropped first, and how it comes back").
    memory: memory::Memory,
    /// Segments of the columns read segment by segment under the budget (lot 3), kept within a
    /// quarter of it.
    segs: Option<Arc<bicraft_scan::lazy::SegCache>>,
    /// Its decoded columns, reserved against the process' memory limit (lot 5; the segment cache,
    /// the storage caches and the aggregations reserve their own).
    kept_res: bicraft_mem::Reservation,
    /// The aggregations' tables, reserved against the limit.
    aggs_res: bicraft_mem::Reservation,
    /// An evaluation runs on this state (its reservations count what it adds to the columns).
    in_query: bool,
    /// Bytes of the relationships' code maps counted in `kept_res` before it.
    rels_kept: usize,
    /// Bytes of the blocks of the file kept for the next column ([`store::VertipaqStore::blocks_bytes`]), counted with them too.
    blocks_kept: usize,
    /// Bytes of the numbers by row of imported columns counted in `kept_res`.
    rows_imported: usize,
    /// A fork's columns inherited from the main state (`preview_fork.rs`); `None` on the main state.
    inherited: Option<fork::Inherited>,
    /// The Data view's row orders and computed columns (`table.rows`, `preview_rows.rs`).
    rows_kept: rows::Kept,
    /// The evaluation going on waits for its file's check when it ends ([`State::settle_later`]).
    settles_later: bool,
    /// What the evaluation going on found of whole columns ([`State::note_facts`]).
    facts_due: Vec<facts::Due>,
    /// The facts an earlier session kept ([`State::earlier_facts`]).
    earlier: facts::Looked,
    /// Those of the columns this one read, which a memory limit may have let go of.
    outlasting: facts::Outlasting,
    /// View as: the rows each secured table keeps (`preview_rls.rs`); `None` on the main state
    /// and forks.
    security: Option<Arc<rls::Security>>,
    /// View as: the secured tables' columns, by lower-cased (table, column).
    secured_columns: HashMap<(String, String), Result<Arc<ColData>, Miss>>,
    /// The values the caller of a server's model roles may be told, by lower-cased (table,
    /// column) ([`Session::seen_values`]).
    seen_values: HashMap<(String, String), Arc<rls::SeenValues>>,
    /// What `USERPRINCIPALNAME()` and `USERNAME()` return (`None`: they are not evaluated): set
    /// under View as.
    user: Option<String>,
    /// What `CUSTOMDATA()` returns (`None`: blank): the text a server gives its reader.
    custom_data: Option<String>,
    /// The rows roles keep are being worked out (`preview_rls.rs`), for every reader who holds them.
    row_filters: bool,
    /// Raised when an evaluation reads one of the two (shared with the states made from this one):
    /// what it computed is that caller's alone (`preview_rls.rs`).
    asked_who: Arc<AtomicBool>,
    /// The DirectQuery tables read from their sources since the last reset (`preview_dq.rs`), by
    /// lower-cased name.
    dq_used: std::collections::BTreeSet<String>,
    /// Whether each DirectQuery table can be read from its source (`direct_query::runnable`), by
    /// lower-cased name: dropped with the loaded tables.
    dq_ok: HashMap<String, Result<(), String>>,
    /// The model a visual is evaluated against instead of the session's: a DirectQuery table
    /// read as the groups its source sent back (`preview_dq_agg.rs`), on a state of its own.
    dq_model: Option<Arc<SemanticModel>>,
    /// The tables of `dq_model` are the session's, and its measures are those a query defines (`preview_user_aggs.rs`):
    /// calculated tables and columns are computed from the session's model all the same.
    dq_measures: bool,
    /// The session's model as the roles of the caller leave it (`preview_rls_groups.rs`), which `dq_model` is made from:
    /// what is asked of the session's own model is asked of it.
    dq_seen: Option<Arc<SemanticModel>>,
    /// The session's model with the measures of its report, made when a visual reads one (`preview_own.rs`).
    own_model: Option<Option<Arc<SemanticModel>>>,
    /// The visual being evaluated has these measures bound as the model's, and is evaluated over a model that has them.
    own_lent: bool,
    /// Whether the cells of a visual over `dq_model` may be computed all at once, though that may
    /// read a DirectQuery table it does not hold (`preview_dq_agg.rs`).
    dq_groups: bool,
    /// Whether the formats of the values asked for are shown with them: they are then read from a
    /// DirectQuery table's groups with them (`preview_dq_formats.rs`).
    dq_formats: bool,
    /// DirectQuery tables read with some of their columns only (`preview_dq.rs`), on a state of
    /// the visual's own: the model columns to read, by lower-cased table name.
    dq_columns: HashMap<String, Vec<String>>,
    /// What is evaluated is the part of a visual that a click in another lights up (`preview_lit.rs`): it is joined to the rows of
    /// the visual, which say which groups are there.
    lit: bool,
    /// The filters of the root of a decomposition tree so lit, the groups that its conditions on measures keep without the click
    /// among them.
    lit_root: Option<Vec<Item>>,
    /// Set when an evaluation asked for a column such a read left out: its result is void.
    dq_short: bool,
    /// Those reads, by lower-cased table name.
    dq_reads: HashMap<String, Arc<dq::Meta>>,
    /// The column store's requests of the evaluations running now, recorded while a caller asks
    /// for the query detail (`preview_eval_trace.rs`); `None` otherwise.
    trace: Option<general::trace::Trace>,
    /// Whether the evaluation of a whole result keeps its rows as columns (`preview_columns.rs`).
    as_columns: columns::AsColumns,
    /// The values of the visual being evaluated that are past what a Currency holds, by name (`data.past_currency`).
    past_currency: Vec<String>,
    /// The places of the values of the visual being evaluated that are NaN on some row, which its data writes as a blank.
    not_numbers: Vec<usize>,
    /// What the answer of the visual being evaluated lacks, and why (`data.cut_short`).
    lacks: Vec<(said::Lacks, String)>,
    /// The ends of the X axis of the visual being evaluated that a measure gives, which its analysis lines stop at
    /// ([`analytics::ends`]).
    axis_ends: Vec<(&'static str, f64)>,
    /// Rows of a scatter chart asked for in place of those it draws, and all of them once given.
    scatter_want: Option<scatter::Want>,
    /// The values of the visual evaluated are not all there yet: which of its points are drawn is chosen later
    /// ([`scatter::chosen_later`]).
    scatter_later: bool,
    scatter_rows: Option<columns::ColumnRows>,
    /// The groups that the measure filters of the visual being evaluated keep, as a condition on its columns.
    kept_groups: Option<filters::Cond>,
    /// What the rows of the visual whose window is asked for depend on, and where the parts of the last one's begin
    /// (`preview_window_rows.rs`).
    window_of: Option<u64>,
    marks: Option<window_rows::Marks>,
    /// The levels a matrix's cells are answered with, and their values (`preview_eval_level_values.rs`).
    level_values: general::level_values::LevelValues,
    /// Asks the next evaluation of a visual for every row, kept apart, instead of its first ones
    /// written ([`Keep::Only`]).
    whole: bool,
    /// Every row of the visual evaluated last, when its data stands for them ([`every::EVERY`]).
    every: Option<every::Every>,
    /// Whether a table is asked for its first rows alone, and refused where they cost what all of them do ([`near_rows`]).
    near: Near,
}

/// What [`State::near`] asks of an evaluation, and what came of it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Near {
    #[default]
    No,
    Asked,
    /// Its first rows are not made without the others.
    Refused,
}

fn hash_of(parts: &[&[u8]]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for p in parts {
        p.hash(&mut h);
    }
    h.finish()
}

/// What `file.open` hands over for the first query ([`PreviewCache::seed_backup`],
/// [`PreviewCache::seed_store`]).
enum Seed {
    Backup(Vec<u8>),
    Store(VertipaqStore),
}

/// Identity of a `DataModel` part for [`PreviewCache::seed_backup`]: its fingerprint
/// ([`part_fingerprint`]), its length and where its bytes are (the address of the part still in
/// the package, not a copy; the offset in the file of a part left there).
fn part_identity(part: &bicraft_opc::Part) -> (u64, usize, usize) {
    let at = match &part.deferred {
        Some(d) => usize::try_from(d.data_offset).unwrap_or(usize::MAX),
        None => part.data.as_ptr() as usize,
    };
    (
        part_fingerprint(part),
        usize::try_from(part.len()).unwrap_or(usize::MAX),
        at,
    )
}

/// Fingerprint of a part's bytes: sampled from memory, or the size and CRC-32 of a part left
/// in the file (its bytes are not read).
fn part_fingerprint(part: &bicraft_opc::Part) -> u64 {
    match &part.deferred {
        Some(d) => hash_of(&[b"deferred", &d.size.to_le_bytes(), &d.crc32.to_le_bytes()]),
        None => fingerprint_bytes(&part.data),
    }
}

/// Hash of a byte buffer: its length and CRC-32, as those of a part left in the file (read again after
/// each edit, several gigabytes a second); big buffers are sampled (length, both ends and 4 KiB every
/// MiB).
fn fingerprint_bytes(b: &[u8]) -> u64 {
    const FULL: usize = 8 << 20;
    if b.len() <= FULL {
        return hash_of(&[&b.len().to_le_bytes(), &crc32fast::hash(b).to_le_bytes()]);
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b.len().hash(&mut h);
    b.get(..65_536).hash(&mut h);
    b.get(b.len().saturating_sub(65_536)..).hash(&mut h);
    let mut at = 0usize;
    while at < b.len() {
        b.get(at..at.saturating_add(4096).min(b.len())).hash(&mut h);
        at = at.saturating_add(1 << 20);
    }
    h.finish()
}

/// The `cache.abf` of a PBIP project (the session's explicit `cache_abf` when set; `None` when it
/// cannot be read: [`crate::cache_abf::path`] has the error).
fn cache_abf(s: &Session) -> Option<PathBuf> {
    crate::cache_abf::path(s).ok().flatten()
}

/// A store whose backup is decompressed as a stream from what `open` reads to a temporary file
/// in the spill folder, and the backup's `metadata.sqlitedb` (`docs/dev/memory-and-files.md`, "The backup under a
/// limit").
pub(crate) fn open_streamed<'a>(
    open: &mut dyn FnMut() -> Result<Box<dyn std::io::Read + Send + 'a>, String>,
) -> Result<(VertipaqStore, Vec<u8>), String> {
    VertipaqStore::open_streamed(open, &memory::spill_dir(), MAX_BACKUP_BYTES)
}

/// A compressed `DataModel` smaller than this is decompressed whole when it is opened: it takes a
/// few milliseconds.
pub(crate) const RANGED_FROM: usize = 2 << 20;

#[cfg(test)]
thread_local! {
    /// Tests lower [`RANGED_FROM`], so small files take the path of the large ones.
    static RANGED_MIN: std::cell::Cell<usize> = const { std::cell::Cell::new(RANGED_FROM) };
    /// Tests lower what [`may_hold`] says, so small files are read as those over 4 GiB.
    pub(crate) static HELD_MOST: std::cell::Cell<u64> = const { std::cell::Cell::new(bicraft_opc::MAX_PART_BYTES) };
}

/// Tests: opens files of `min` bytes and more by ranges on this thread.
#[cfg(test)]
pub(crate) fn set_ranged_min(min: usize) {
    RANGED_MIN.with(|m| m.set(min));
}

pub(crate) fn ranged_from() -> usize {
    #[cfg(test)]
    {
        RANGED_MIN.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        RANGED_FROM
    }
}

/// The smallest `DataModel` that `file.open` leaves in the package file.
pub(crate) fn left_in_file_from() -> u64 {
    ranged_from() as u64
}

/// Whether `part` may be held in memory, or decompressed, whole: a larger one is read where it is, by blocks.
pub(crate) fn may_hold(part: &bicraft_opc::Part) -> bool {
    #[cfg(test)]
    let most = HELD_MOST.with(std::cell::Cell::get);
    #[cfg(not(test))]
    let most = bicraft_opc::MAX_PART_BYTES;
    part.len() <= most
}

/// A store that keeps the large `DataModel` `part` compressed, in the package file when it was left
/// there, and decompresses what is read from it, and the backup's `metadata.sqlitedb`; `None`: the
/// part is decompressed whole. `home`: where the session keeps which files were checked, for one that answers from it.
pub(crate) fn open_ranged(part: &bicraft_opc::Part, home: Option<&Home>) -> Option<(VertipaqStore, Vec<u8>)> {
    if part.len() < ranged_from() as u64 {
        return None;
    }
    VertipaqStore::open_ranged(part, RANGED_BACKUP_BYTES, home).ok()
}

/// The store of the `DataModel` `part`: compressed where it is when it is large, else decompressed
/// whole.
pub(crate) fn open_part(part: &bicraft_opc::Part) -> Result<VertipaqStore, String> {
    match open_ranged(part, None) {
        Some((store, _)) => Ok(store),
        None => VertipaqStore::open(&part.bytes().map_err(|e| e.to_string())?, MAX_BACKUP_BYTES),
    }
}

/// The stored data of the open file (a PBIX's `DataModel`, a PBIP's `cache.abf`) for the DAX
/// evaluator outside the viewer (`table.import {dax}`); `None` when there is none or it is too
/// large to read.
pub(crate) fn stored_backup(s: &Session) -> Option<std::borrow::Cow<'_, [u8]>> {
    match &s.source {
        Some(Source::Package { package, .. }) => package
            .get(bicraft_pbix::DATA_MODEL)
            .filter(|p| {
                p.len() <= bicraft_opc::MAX_PART_BYTES
                    && package.get(bicraft_pbix::DATA_MODEL_SCHEMA).is_none()
            })
            .and_then(|p| p.bytes().ok()),
        Some(Source::Project { .. }) => {
            let p = cache_abf(s)?;
            let len = std::fs::metadata(&p).ok()?.len();
            if len > MAX_BACKUP_BYTES as u64 {
                return None;
            }
            std::fs::read(&p).ok().map(std::borrow::Cow::Owned)
        }
        _ => None,
    }
}

/// The values of one column of the open model, one per row, for edit-time data checks
/// (`relationship.set` cardinalities, date tables): the stored data (PBIX `DataModel`, PBIP
/// `cache.abf`) or the table's literal partitions. `Ok(None)` when the session has no data for
/// it; tables over `max_rows` rows are an error.
pub(crate) fn column_values(
    s: &Session,
    table: &str,
    column: &str,
    max_rows: usize,
) -> Result<Option<Vec<CellValue>>, String> {
    with_column(s, table, column, max_rows, rows_of)
}

/// Whether the rows of `table` would be read from its source: a DirectQuery table, or a Dual one without
/// imported rows. The checks that run after each edit leave them there.
pub(crate) fn read_from_source(s: &Session, table: &str) -> bool {
    let Some(model) = s.model.as_ref() else {
        return false;
    };
    let Some(t) = model_table(model, table) else {
        return false;
    };
    if s.direct_query.allow.is_empty() {
        return false;
    }
    with_ctx(
        s,
        model,
        STORAGE_TABLE_ROWS,
        |ctx| match crate::storage_mode::is_direct_query(model, t) {
            true => ctx.runnable(t).is_ok(),
            false => ctx.dual_from_source(t),
        },
    )
}

/// `check` of a column's values, one per row, as [`column_values`] gives them. A compressed column
/// of as many values as rows gives its dictionary, its rows are not read.
pub(crate) fn check_column<R>(
    s: &Session,
    table: &str,
    column: &str,
    max_rows: usize,
    check: impl FnOnce(&[CellValue]) -> R,
) -> Result<Option<R>, String> {
    with_column(s, table, column, max_rows, |c| match c.all_distinct() {
        Some(values) => check(values),
        None => check(&rows_of(c)),
    })
}

/// [`check_column`] with `check`, which says whether a column can be the "one" side of a relationship that
/// matches its texts as `keys` does. It is not asked of a column whose values are known to be as many keys, whose
/// codes tell the first blank or repeated row; one column of the rows an import read may have more than `max_rows`.
pub(crate) fn check_one_side(
    s: &Session,
    table: &str,
    column: &str,
    max_rows: usize,
    keys: &bicraft_vertipaq::system::TextStorage,
    check: impl FnOnce(&[CellValue]) -> Result<(), String>,
) -> Result<Option<Result<(), String>>, String> {
    if let Some(model) = s.model.as_ref()
        && with_ctx(s, model, max_rows, |ctx| ctx.has_keys_as_read(table, column))
    {
        return Ok(Some(Ok(())));
    }
    let said = with_column(s, table, column, max_rows, |c| {
        if c.values.are_keys(keys) {
            return Some(match c.first_repeated() {
                Some((row, blank)) => Err(crate::relationship_set::not_unique(row, blank)),
                None => Ok(()),
            });
        }
        match c.all_distinct() {
            _ if c.rows() > max_rows => None,
            Some(values) => Some(check(values)),
            None => Some(check(&rows_of(c))),
        }
    })?;
    match said {
        Some(None) => Err(format!("table '{table}' has more than {max_rows} rows")),
        said => Ok(said.flatten()),
    }
}

/// The column `column` of the loaded table `table` as it is held (tests; both in lower case).
#[cfg(test)]
pub(crate) fn loaded_column(s: &Session, table: &str, column: &str) -> Option<Arc<ColData>> {
    let held = s.preview.lock();
    let (_, table) = held.literal.get(table)?;
    table.as_ref().ok()?.column(column)?.ok()
}

/// The columns of the imported table `table` that are ready, in order (tests; in lower case).
#[cfg(test)]
pub(crate) fn ready_columns(s: &Session, table: &str) -> Vec<String> {
    let held = s.preview.lock();
    let table = held.literal.get(table).and_then(|(_, t)| t.as_ref().ok());
    let waiting = table.iter().flat_map(|t| &t.waiting);
    let mut names: Vec<String> = waiting
        .filter(|(_, c)| c.ready().is_some())
        .map(|(n, _)| n.clone())
        .collect();
    names.sort();
    names
}

fn rows_of(c: &ColData) -> Vec<CellValue> {
    c.codes
        .iter()
        .map(|&k| {
            usize::try_from(k)
                .ok()
                .map_or(CellValue::Null, |k| c.values.cell(k).into_owned())
        })
        .collect()
}

/// Whether the open file holds rows of `table`: a PBIX's `DataModel`, a project's `cache.abf`. A file that cannot be
/// read is said to.
pub(crate) fn in_file(s: &Session, table: &str) -> bool {
    let Some(model) = s.model.as_ref() else {
        return false;
    };
    with_ctx(s, model, STORAGE_TABLE_ROWS, |ctx| match ctx.store() {
        Ok(store) => store.is_some_and(|store| store.has_table(table)),
        Err(_) => true,
    })
}

/// The distinct values of a column as stored and how many rows hold each, blanks left out; as [`column_values`]
/// for the rest.
pub(crate) fn value_counts(
    s: &Session,
    table: &str,
    column: &str,
    max_rows: usize,
) -> Result<Option<Vec<(CellValue, usize)>>, String> {
    with_column(s, table, column, max_rows, |c| {
        let mut rows = vec![0usize; c.values.len()];
        for &k in c.codes.iter() {
            if let Some(n) = usize::try_from(k).ok().and_then(|k| rows.get_mut(k)) {
                *n = n.saturating_add(1);
            }
        }
        rows.into_iter()
            .enumerate()
            .filter(|(k, n)| *n > 0 && !c.values.is_blank(*k))
            .map(|(k, n)| (c.values.cell(k).into_owned(), n))
            .collect()
    })
}

/// `f` of a column of the open model as stored; see [`column_values`].
fn with_column<R>(
    s: &Session,
    table: &str,
    column: &str,
    max_rows: usize,
    f: impl FnOnce(&ColData) -> R,
) -> Result<Option<R>, String> {
    let Some(model) = s.model.as_ref() else {
        return Ok(None);
    };
    let read = with_ctx(s, model, max_rows, |ctx| match ctx.checked(table, column) {
        Some(c) => Ok(c),
        None => ctx.column(table, column),
    });
    match read {
        Ok(c) => Ok(Some(f(&c))),
        Err(Miss::Unavailable(_)) => Ok(None),
        Err(Miss::Error(e)) => Err(e),
    }
}

/// `f` over the data of the open model as stored, tables of at most `max_rows` rows.
fn with_ctx<R>(s: &Session, model: &SemanticModel, max_rows: usize, f: impl FnOnce(&mut Ctx<'_>) -> R) -> R {
    // edit-time checks read the data as stored, never through View as
    let mut st = s.preview.acquire_raw(s);
    let limits = PreviewLimits {
        rows_per_visual: 0,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: max_rows,
        fallback_rows: max_rows,
        budget: Duration::from_secs(60),
        now: filters::clock(s),
        utc_offset: filters::utc_offset(s),
    };
    f(&mut Ctx {
        s,
        st: &mut st,
        model,
        limits: &limits,
    })
}

/// The distinct values of one column of the open model (only those some row uses), as JSON,
/// sorted: blank first, then numbers, dates and text ([`TextOrder::sort_key`]). `Ok(None)` when
/// the session has no data for it; tables over `max_rows` rows are an error.
pub(crate) fn distinct_values(
    s: &Session,
    table: &str,
    column: &str,
    max_rows: usize,
) -> Result<Option<Vec<Value>>, String> {
    let Some(model) = s.model.as_ref() else {
        return Ok(None);
    };
    let limits = PreviewLimits {
        rows_per_visual: 0,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: max_rows,
        fallback_rows: max_rows,
        budget: Duration::from_secs(60),
        now: filters::clock(s),
        utc_offset: filters::utc_offset(s),
    };
    let c = match column_now(s, model, table, column, &limits) {
        Ok(c) => c,
        Err(Miss::Unavailable(_)) => return Ok(None),
        Err(Miss::Error(e)) => return Err(e),
    };
    let mut used = vec![false; c.values.len()];
    let mut blank = false;
    for &k in c.codes.iter() {
        match usize::try_from(k).ok().and_then(|k| used.get_mut(k)) {
            Some(u) => *u = true,
            None => blank = true,
        }
    }
    let mut vals: Vec<usize> = used
        .iter()
        .enumerate()
        .filter(|(_, u)| **u)
        .map(|(k, _)| k)
        .collect();
    let of = |k: &usize| c.values.cell(*k);
    rows::sort_values(TextOrder::for_culture(model.culture.as_deref()), &mut vals, of);
    let mut out: Vec<Value> = Vec::with_capacity(vals.len().saturating_add(1));
    if blank && !vals.iter().any(|k| c.values.is_blank(*k)) {
        out.push(Value::Null);
    }
    for v in vals {
        let j = cell_json(&of(&v));
        if out.last() != Some(&j) {
            out.push(j);
        }
    }
    Ok(Some(out))
}

/// A column of the open model in the rows the current caller sees.
fn column_now(
    s: &Session,
    model: &SemanticModel,
    table: &str,
    column: &str,
    limits: &PreviewLimits,
) -> Result<Arc<ColData>, Miss> {
    if let Some((data, _)) = rls::groups::column(s, table, column, limits) {
        return Ok(data);
    }
    let mut st = s.preview.acquire(s);
    Ctx {
        s,
        st: &mut st,
        model,
        limits,
    }
    .column(table, column)
}

/// Most rows read for a range slicer's exact domain.
const MAX_DOMAIN_ROWS: usize = 50_000_000;

/// `{min, max}` of a numeric or date column over every row of the stored data (or the table's
/// literal partitions); `None` when there is no data, no numeric/date value, or on any error.
pub(crate) fn column_domain(s: &Session, table: &str, column: &str) -> Option<Value> {
    let (lo, hi, date) = column_bounds(s, table, column)?;
    let j = |x: f64| {
        if date {
            ole_to_iso(x).map_or(Value::Null, Value::String)
        } else {
            num_json(x)
        }
    };
    Some(json!({"min": j(lo), "max": j(hi)}))
}

/// The minimum and maximum of a numeric or date column over every row of the stored data (or the
/// table's literal partitions), date serial numbers for a date column, and whether it holds
/// dates; `None` as [`column_domain`].
pub(crate) fn column_bounds(s: &Session, table: &str, column: &str) -> Option<(f64, f64, bool)> {
    let model = s.model.as_ref()?;
    let limits = PreviewLimits {
        rows_per_visual: 0,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: MAX_DOMAIN_ROWS,
        fallback_rows: MAX_DOMAIN_ROWS,
        budget: Duration::from_secs(30),
        now: filters::clock(s),
        utc_offset: filters::utc_offset(s),
    };
    let c = column_now(s, model, table, column, &limits).ok()?;
    // only the dictionary values some row uses
    let mut used = vec![false; c.values.len()];
    for &k in c.codes.iter() {
        if let Some(u) = usize::try_from(k).ok().and_then(|k| used.get_mut(k)) {
            *u = true;
        }
    }
    let (mut lo, mut hi): (Option<f64>, Option<f64>) = (None, None);
    let mut date = false;
    for (v, _) in c.values.cells().zip(&used).filter(|(_, u)| **u) {
        let x = match v.as_ref() {
            CellValue::Int(n) => *n as f64,
            CellValue::Real(x) => *x,
            CellValue::Decimal(n) => *n as f64 / 10_000.0,
            CellValue::DateTime(x) => {
                date = true;
                *x
            }
            _ => continue,
        };
        if !x.is_finite() {
            continue;
        }
        lo = Some(lo.map_or(x, |l| l.min(x)));
        hi = Some(hi.map_or(x, |h| h.max(x)));
    }
    Some((lo?, hi?, date))
}

/// A limit of the evaluator, and the one its tests take to reach both sides of it on small data. A
/// micro-bench compiled with `BICRAFT_REAL_LIMITS` set measures with the first.
const fn limit(real: usize, tests: usize) -> usize {
    if cfg!(test) && option_env!("BICRAFT_REAL_LIMITS").is_none() {
        tests
    } else {
        real
    }
}

/// [`limit`], which the tests may also draw at random (`bicraft_env::seams`), `real` among what they draw.
const fn seam(name: &'static str, real: usize, tests: usize) -> bicraft_env::seams::Seam {
    bicraft_env::seams::Seam::new(name, limit(real, tests)).or(real)
}

#[cfg(test)]
thread_local! {
    /// Whether [`bound`] gives what the tests lower a bound to.
    static LOWERED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Has this thread's questions take the ways that sizes past a bound take, whatever their size, or no
/// longer: the random comparisons ask each question both ways.
#[cfg(test)]
fn set_lowered(low: bool) {
    LOWERED.with(|l| l.set(low));
}

/// A size past which a question is answered another way, `real`, and what the tests lower it to when they
/// ask for that way ([`set_lowered`]). Read on the thread of the question, not in its tasks.
#[cfg(test)]
fn bound(real: usize, lowered: usize) -> usize {
    match LOWERED.with(std::cell::Cell::get) {
        true => lowered,
        false => real,
    }
}

/// A size past which a question is answered another way: `real`, which tests may lower.
#[cfg(not(test))]
const fn bound(real: usize, _lowered: usize) -> usize {
    real
}

/// Puts decoded columns in the preview cache as the data of `table` (as if loaded from its
/// partitions), for tests and micro-benchmarks on synthetic data built in memory. The session
/// must not change afterwards (a model edit reloads the partitions).
#[cfg(test)]
pub(crate) fn inject_table(s: &Session, table: &str, rows: usize, columns: Vec<(String, ColData)>) {
    let columns = columns.into_iter().map(|(n, c)| (n.to_lowercase(), Arc::new(c)));
    inject_literal(s, table, LiteralTable::of(rows, columns.collect()));
}

/// `c` as a load gives it to a model of `culture`: texts that this one has as one are spelled as the first of them. No loaded
/// column holds two spellings, which [`inject_table`] would let in.
#[cfg(test)]
fn as_loaded(c: ColData, culture: &str) -> ColData {
    let storage = TextStorage::for_culture(culture, true);
    let mut met = HashSet::new();
    let once = |v: &CellValue| match v {
        CellValue::Text(t) => met.insert(storage.equivalence_key(t)),
        _ => true,
    };
    if c.values.iter().all(once) {
        return c;
    }
    let of = |i| c.codes.get(i).and_then(|k| c.values.get(k as usize));
    let rows: Vec<CellValue> = (0..c.codes.len())
        .map(|i| of(i).cloned().unwrap_or(CellValue::Null))
        .collect();
    ColData::from_stored(storage.canonicalize(&rows)).unwrap()
}

/// [`inject_table`] of rows held in any way.
#[cfg(test)]
fn inject_literal(s: &Session, table: &str, rows: LiteralTable) {
    let Some(t) = s.model.as_ref().and_then(|m| model_table(m, table)) else {
        return;
    };
    let mut st = s.preview.lock();
    st.sync(s);
    let rows = Ok(kept::as_asked(Arc::new(rows)));
    st.literal.insert(t.name.to_lowercase(), (literal_key(t), rows));
    // new data: what was computed from the old one is not reused
    st.generation = st.generation.wrapping_add(1);
    st.results.answers.clear();
}

/// Has the columns put in memory read from their compressed segments again: what unpacks one, as the general
/// evaluator does, leaves it unpacked for every question after it.
#[cfg(test)]
fn compress_again(s: &Session) {
    let mut st = s.preview.lock();
    for (_, t) in st.literal.values_mut() {
        let Ok(t) = t else { continue };
        let unpacked = |c: &ColData| c.codes.as_packed().is_some() && c.codes.col_packed().is_none();
        if t.ready().any(|c| unpacked(c)) {
            // (a copy of a column holds its segments alone)
            let Ok(whole) = t.whole() else { continue };
            let columns = whole.columns.iter();
            let columns = columns.map(|(n, c)| (n.clone(), Arc::new(ColData::clone(c))));
            *t = Arc::new(LiteralTable::of(t.rows, columns.collect()));
        }
    }
}

/// `dax.clear_cache`: drops what queries keep between them (the per-code tables derived from
/// the decoded columns, the viewer's results), keeping the opened data and the decoded columns:
/// the next query runs as on a cold Analysis Services engine whose data is in memory
/// (`ClearCache`).
pub(crate) fn clear_cache(s: &mut Session, p: &Value) -> Result<Value, String> {
    clear_cache_shared(s, p)
}

/// The same beside the questions of others: it waits for none of them.
pub(crate) fn clear_cache_shared(s: &Session, p: &Value) -> Result<Value, String> {
    crate::params::allow(p, &[])?;
    let (n, results) = emptied(s);
    Ok(json!({"columns": n, "results": results}))
}

/// Drops what queries keep ([`clear_cache`]): the columns and the results it was kept for.
/// A state that an evaluation holds empties its own before the next one ([`State::follow_emptied`]): nobody is
/// waited for. The states of roles are emptied too.
fn emptied(s: &Session) -> (usize, usize) {
    let cache = &s.preview;
    let results = cache.answers.len();
    cache.answers.empty();
    cache.answers.clear();
    let n = match cache.state.0.try_lock() {
        Ok(g) => cache.adopt(g).follow_emptied(),
        Err(std::sync::TryLockError::Poisoned(p)) => cache.adopt_poisoned(p.into_inner()).follow_emptied(),
        Err(std::sync::TryLockError::WouldBlock) => {
            cache.lent.end();
            cache.together.scans.clear();
            cache.beside.clear_derived()
        }
    };
    cache.secured.emptied();
    (n, results)
}

impl State {
    /// Drops what this state keeps between queries when the session's caches were emptied since it last did
    /// ([`emptied`]): the columns it was kept for.
    fn follow_emptied(&mut self) -> usize {
        let now = self.results.answers.emptied();
        if std::mem::replace(&mut self.emptied, now) == now {
            return 0;
        }
        let tables = self.literal.values().filter_map(|(_, t)| t.as_ref().ok());
        let own = self.columns.values().chain(self.secured_columns.values());
        let mut n = 0usize;
        for c in own.flatten().chain(tables.flat_map(|t| t.ready())) {
            c.derived.clear();
            n = n.saturating_add(1);
        }
        self.storage = None;
        self.lent.end();
        self.together.scans.clear();
        n
    }
}

/// The version of the data and of the model that the visuals' answers are kept under, when a save of the session
/// changes none of them: every row and every calculated value is read from the open file under the names the
/// model has, so that the save writes the same. `None` elsewhere, or when nothing is kept.
pub(crate) fn before_save(s: &Session, p: &Value) -> Option<answers::Version> {
    let elsewhere = ["data_root", "cache_abf"].iter().any(|k| p.get(k).is_some());
    if elsewhere || !matches!(s.source, Some(Source::Package { .. })) || s.preview.answers.len() == 0 {
        return None;
    }
    let model = s.model.as_ref()?;
    let mut st = s.preview.lock();
    st.sync(s);
    let read = st.view.is_none() && st.literal.is_empty() && st.provided_rows.is_empty();
    if !read || !all_stored(&st, model) {
        return None;
    }
    let now = (st.generation, st.model_hash(s));
    Some(s.preview.answers.version_of(now))
}

/// After the save that [`before_save`] was asked for: the answers kept under `kept` are those of what it wrote.
pub(crate) fn after_save(s: &Session, kept: answers::Version) {
    if !matches!(s.source, Some(Source::Package { .. })) {
        return;
    }
    let answers = &s.preview.answers;
    answers.expect(source_fingerprint(s));
    let mut st = s.preview.lock();
    // (the revision moves once the command ends)
    st.revision = None;
    st.sync(s);
    let now = (st.generation, st.model_hash(s));
    drop(st);
    answers.saved_as(now, kept);
}

/// Spill files of this process alive now (`crate::obs`).
pub(crate) fn spill_files_alive() -> usize {
    store::SPILLS_ALIVE.load(Ordering::Relaxed)
}

/// Work that waits for a command's answer to be sent (`Session::background_work`): background
/// aggregation jobs the last queries asked for.
/// Nothing is done (no lock, no synchronization, no model hash) unless something made it
/// pending ([`PreviewCache::set_pending`]).
pub(crate) fn background_work(s: &Session) {
    if !s.preview.pending.swap(false, Ordering::AcqRel) {
        return;
    }
    #[cfg(test)]
    s.preview
        .background_locks
        .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    // an evaluation holds the state (reads run side by side on a server): it does the work once
    // its own answer is sent; this call does not wait for it
    let mut st = match s.preview.state.0.try_lock() {
        Ok(g) => s.preview.adopt(g),
        Err(std::sync::TryLockError::Poisoned(p)) => s.preview.adopt_poisoned(p.into_inner()),
        Err(std::sync::TryLockError::WouldBlock) => {
            s.preview.set_pending();
            return;
        }
    };
    // the backup of a store opened under a memory budget goes to its file off the query path
    if st.memory.spill_pending {
        st.memory.spill_pending = false;
        if let Some(Ok(store)) = &st.store {
            let store = Arc::clone(store);
            let err = Arc::clone(&st.memory.spill_error);
            let spawned = bicraft_env::threads::let_go(
                std::thread::Builder::new().name("bicraft-spill".into()),
                move || {
                    let e = store.spill(&memory::spill_dir()).err();
                    if let Ok(mut g) = err.lock() {
                        *g = e;
                    }
                },
            );
            if spawned.is_err() {
                st.spill_now();
            }
        }
    }
    st.make_ready();
    st.work_on_facts(s);
    if !general::storage::aggs::jobs_due(s, &st) {
        return;
    }
    st.sync(s);
    general::storage::aggs::start_jobs(s, &mut st);
    st.sync_aggs_res();
}

/// Writes the facts found by the session's questions ([`Session::keep_what_was_found`]).
pub(crate) fn write_facts(s: &Session) {
    s.preview.lock().write_facts(s);
}

/// Tests: (background locks, synchronizations that did work, model hashes computed).
#[cfg(test)]
pub(crate) fn work_counters(s: &Session) -> (u64, u64, u64) {
    let locks = s
        .preview
        .background_locks
        .load(std::sync::atomic::Ordering::Relaxed);
    let st = s.preview.lock();
    (locks, st.syncs, st.model_hashes)
}

/// Tests: the session's aggregation settings (`None`: the process' environment).
#[cfg(test)]
pub(crate) fn set_aggregation_config(s: &Session, config: general::storage::aggs::AggConfig) {
    s.preview.lock().aggs_config = config;
}

/// `dax.aggregations`: the report-derived aggregations (`docs/dev/kept-results.md`, "When they are built and dropped"):
/// turns them on or off for the session, builds them now, and reports what was derived and built.
pub(crate) fn dax_aggregations(s: &Session, p: &Value) -> Result<Value, String> {
    crate::params::allow(p, &["enabled", "build"])?;
    let enabled = crate::params::opt_bool(p, "enabled")?;
    let build = crate::params::opt_bool(p, "build")?.unwrap_or(false);
    let s: &Session = s;
    let mut st = s.preview.lock();
    st.sync(s);
    if let Some(on) = enabled {
        st.aggs_config.enabled = Some(on);
    }
    let on = general::storage::aggs::enabled(&st.aggs_config);
    // the aggregations follow the session from now on; background work reads the report again
    s.preview.set_has_aggs();
    s.preview.set_pending();
    if build && on {
        let Some(model) = s.model.as_ref() else {
            return Err("no model is open (run file.open or model.new first)".into());
        };
        let limits = PreviewLimits {
            rows_per_visual: 0,
            top_rows: false,
            offset: 0,
            reduce: false,
            table_rows: usize::MAX,
            fallback_rows: usize::MAX,
            budget: Duration::from_secs(3600),
            now: filters::clock(s),
            utc_offset: filters::utc_offset(s),
        };
        let mut ctx = Ctx {
            s,
            st: &mut st,
            model,
            limits: &limits,
        };
        general::storage::aggs::build(&mut ctx)?;
    }
    let mut out = st
        .aggs
        .as_ref()
        .map_or_else(|| json!({"facts": [], "visuals": []}), |a| a.report());
    if let Some(o) = out.as_object_mut() {
        o.insert("enabled".into(), json!(on));
        // what the report needs now (the aggregations built follow it at the next query)
        if let (Some(m), Some(r)) = (s.model.as_ref(), s.report.as_ref()) {
            let d = crate::aggs_derive::derive(m, r);
            o.insert(
                "visuals".into(),
                json!(d.visuals.iter().map(|v| v.to_json()).collect::<Vec<_>>()),
            );
        }
    }
    Ok(out)
}

/// Fingerprint of the source's stored data (0: none).
fn source_fingerprint(s: &Session) -> u64 {
    match &s.source {
        Some(Source::Package { package, .. }) => {
            package.get(bicraft_pbix::DATA_MODEL).map_or(0, part_fingerprint)
        }
        Some(Source::Project { .. }) => project_files(s)
            .into_iter()
            .map(|p| {
                let m = std::fs::metadata(&p).ok()?;
                let modified = m
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_nanos());
                let mut h = std::collections::hash_map::DefaultHasher::new();
                p.hash(&mut h);
                m.len().hash(&mut h);
                modified.hash(&mut h);
                Some(h.finish())
            })
            .fold(0u64, |acc, h| acc.rotate_left(17) ^ h.unwrap_or(0)),
        _ => 0,
    }
}

/// The files a project's rows are read from.
fn project_files(s: &Session) -> Vec<PathBuf> {
    match &s.source {
        Some(Source::Project { project, .. }) => cache_abf(s)
            .into_iter()
            .chain(crate::refresh::readable_snapshot_path(project))
            .collect(),
        _ => Vec::new(),
    }
}

/// The system's own marks ([`last::mark`]) of the files a project's rows are read from; `None` when one is not there.
fn source_marks(s: &Session) -> Option<u64> {
    let marks: Vec<Vec<u8>> = project_files(s)
        .iter()
        .map(|f| last::mark(f))
        .collect::<Option<_>>()?;
    let parts: Vec<&[u8]> = marks.iter().map(Vec::as_slice).collect();
    Some(hash_of(&parts))
}

/// The identity of the session's stored data, for what is kept between sessions (report-derived
/// aggregations, `preview_eval_aggs_disk.rs`): the size and CRC-32 of the PBIX's `DataModel`
/// part (the ZIP's own for a part left in the file, computed once otherwise), or the paths,
/// sizes, modification times and marks of the system's own ([`source_marks`]) of a project's `cache.abf` and data snapshot. `None` when the
/// data has none: no source, or tables loaded from their partitions or given rows in memory.
fn data_identity(s: &Session, st: &mut State) -> Option<u64> {
    #[cfg(test)]
    if let Some(id) = general::storage::aggs::disk::test_identity() {
        return Some(id);
    }
    if !st.literal.is_empty() || !st.provided_rows.is_empty() || st.view.is_some() {
        return None;
    }
    let fp = st.source_fp.filter(|f| *f != 0)?;
    if let Some((k, id)) = st.identity
        && k == fp
    {
        return Some(id);
    }
    let id = match &s.source {
        Some(Source::Package { package, .. }) => {
            let part = package.get(bicraft_pbix::DATA_MODEL)?;
            let (size, crc) = match &part.deferred {
                Some(d) => (d.size, d.crc32),
                None => {
                    let mut h = crc32fast::Hasher::new();
                    h.update(&part.data);
                    (part.data.len() as u64, h.finalize())
                }
            };
            hash_of(&[b"datamodel", &size.to_le_bytes(), &crc.to_le_bytes()])
        }
        Some(Source::Project { .. }) => {
            let marks = source_marks(s)?;
            // a file written again since the rows were read, under the size and the time it had
            if st.source_marks.is_some_and(|m| m != marks) {
                return None;
            }
            hash_of(&[b"project", &fp.to_le_bytes(), &marks.to_le_bytes()])
        }
        _ => return None,
    };
    st.identity = Some((fp, id));
    Some(id)
}

/// Whether every imported row and calculated value of `model` is one of the stored data [`data_identity`] names. A
/// table or a column computed in the session is of more than the data and the model's structure: of the measures it
/// reads, of the day.
fn all_stored(st: &State, model: &SemanticModel) -> bool {
    #[cfg(test)]
    if general::storage::aggs::disk::test_identity().is_some() {
        return true;
    }
    // (nor are the rows of the last refresh, which stand before those of the store)
    if st.newest.as_ref().is_some_and(|n| !n.kept.is_empty()) {
        return false;
    }
    let Some(Ok(store)) = &st.store else {
        return false;
    };
    let columns = |t: &bicraft_model::Table| -> bool {
        let calculated = t.columns.iter().filter(|c| c.expression.is_some());
        store.has_table(&t.name) && calculated.into_iter().all(|c| store.has_column(&t.name, &c.name))
    };
    model.tables.iter().all(|t| {
        t.extra.contains_key("calculationGroup")
            || t.columns.iter().all(bicraft_model::Column::is_row_number)
            || crate::storage_mode::is_direct_query(model, t)
            || columns(t)
    })
}

/// Fingerprint of the data root, the model's culture and expressions and every table's
/// partitions (an M query may reference another table's query).
fn literal_inputs(s: &Session) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // (a source that failed is asked again: the errors kept go, not what the sources told)
    s.direct_query.retries.hash(&mut h);
    source_inputs(s).hash(&mut h);
    h.finish()
}

/// [`literal_inputs`] without the retries of sources that failed: what the rows read from a source depend on.
fn source_inputs(s: &Session) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.data_root.hash(&mut h);
    s.read_rows.fetched.version().hash(&mut h);
    // DirectQuery tables are read again when the session's settings change or a refresh ran
    crate::direct_query::Settings {
        retries: 0,
        ..s.direct_query.clone()
    }
    .hash(&mut h);
    if let Some(m) = &s.model {
        m.culture.hash(&mut h);
        m.extra
            .get("sourceQueryCulture")
            .map(|v| v.to_string())
            .hash(&mut h);
        for e in &m.expressions {
            e.name.hash(&mut h);
            e.expression.hash(&mut h);
        }
        for t in &m.tables {
            t.name.hash(&mut h);
            for p in &t.partitions {
                p.source_type.hash(&mut h);
                p.expression.hash(&mut h);
            }
        }
    }
    h.finish()
}

/// Whether every partition of `t` is a DAX expression (a calculated table).
pub(crate) fn is_calculated(t: &bicraft_model::Table) -> bool {
    !t.partitions.is_empty()
        && t.partitions
            .iter()
            .all(|p| p.source_type.eq_ignore_ascii_case("calculated"))
}

/// Whether the table `key` of [`State::literal`] is one computed in the session.
fn not_loaded(model: &SemanticModel, key: &str) -> bool {
    store::keyed_table(model, key).is_none_or(is_calculated)
}

/// The prints of what each calculated table and column of `m` is computed from but the rows; none for a model of too many.
fn prints_of(m: &SemanticModel) -> Prints {
    let columns = m.tables.iter().flat_map(|t| &t.columns);
    let calculated = columns.filter(|c| c.expression.is_some()).count();
    let tables = m.tables.iter().filter(|t| is_calculated(t)).count();
    if calculated.saturating_add(tables) > MOST_PRINTS {
        return Prints::new();
    }
    let query = |t: &bicraft_model::Table| crate::kept_rows::query_print(m, t, false);
    let mut all = crate::recalc::prints(m, &query);
    // (how texts compare)
    let culture = m.culture.as_deref().unwrap_or_default().as_bytes();
    let more = serde_json::to_vec(&m.extra).unwrap_or_default();
    for p in all.values_mut() {
        *p = hash_of(&[&p.to_le_bytes(), culture, &more]);
    }
    all
}

impl State {
    /// Whether the rows its roles keep are places in the tables as they were read whole for them; not where the tables read
    /// from a source hold these rows alone (`preview_rls_groups.rs`).
    fn held_to_roles(&self) -> bool {
        self.security.as_ref().is_some_and(|x| !x.is_beside())
    }

    fn sync(&mut self, s: &Session) {
        if self.revision == Some(s.revision) {
            return;
        }
        let fp = source_fingerprint(s);
        let before = self.generation;
        if self.source_fp != Some(fp) {
            self.source_fp = Some(fp);
            self.source_marks = source_marks(s);
            self.drop_facts();
            if self
                .seeded
                .as_ref()
                .is_some_and(|((seed_fp, _, _), _)| *seed_fp != fp)
            {
                self.seeded = None;
            }
            self.generation = self.generation.wrapping_add(1);
            self.rel_indexes.clear();
            self.store = None;
            self.opened = None;
            self.own = None;
            self.literal.clear();
            self.checked.clear();
            self.columns.clear();
            // (a file just saved with the rows there were: the visuals show the same)
            if !self.results.answers.expects(fp) {
                self.results.answers.clear();
            }
            self.rows_kept.clear();
        }
        #[cfg(test)]
        {
            self.syncs = self.syncs.saturating_add(1);
        }
        // the tables read from the rows of the last refresh; those are opened here once one is
        let newest = self.newest_of(s);
        let kept = |n: &Option<Arc<crate::newest_rows::Newest>>| n.as_ref().map(|n| n.kept.clone());
        if kept(&self.newest).unwrap_or_default() != kept(&newest).unwrap_or_default() {
            self.generation = self.generation.wrapping_add(1);
            self.rel_indexes.clear();
            self.literal.clear();
            self.checked.clear();
            self.results.answers.clear();
            self.rows_kept.clear();
        }
        self.newest = newest;
        // the decoded columns go by the session's names: read again when what a name reads changes
        let view = stored::view(s).map(Arc::new);
        let same = match (&self.view, &view) {
            (Some(a), Some(b)) => a.reads_as(b),
            (Some(v), None) | (None, Some(v)) => v.reads_as(&stored::View::default()),
            (None, None) => true,
        };
        let views = [std::mem::replace(&mut self.view, view.clone()), view];
        if !same {
            self.leave_facts_of(|table| views.iter().flatten().any(|v| v.touches(table)));
            self.generation = self.generation.wrapping_add(1);
            self.rel_indexes.clear();
            self.store = None;
            self.columns.clear();
            self.results.answers.clear();
            self.rows_kept.clear();
        }
        // computed when first read: a report edit does not hash the model until it is needed
        self.model_hash = None;
        self.own_model = None;
        // Loaded partitions also depend on the data root, the culture and the queries they
        // reference: reload them (and recompute results) when any of these change.
        let inputs = literal_inputs(s);
        if self.literal_inputs != Some(inputs) {
            self.literal_inputs = Some(inputs);
            self.keep_same_tables(s);
            // (the language is one of them)
            let culture = s.model.as_ref().and_then(|m| m.culture.as_deref());
            let keys = bicraft_vertipaq::system::TextStorage::for_culture(culture.unwrap_or("en-US"), false);
            for c in self.columns.values().flatten() {
                c.derived.leave_language(keys);
            }
            for t in self.literal.values().filter_map(|(_, t)| t.as_ref().ok()) {
                t.ready().for_each(|c| c.derived.leave_language(keys));
            }
            self.checked.clear();
            self.dq_ok.clear();
            self.rows_kept.clear();
            self.generation = self.generation.wrapping_add(1);
            self.rel_indexes.clear();
            self.results.answers.clear();
        }
        self.drop_computed_tables(s);
        // (the stored rows are those there were)
        self.carry_facts(before);
        self.follow_names(s);
        self.revision = Some(s.revision);
    }

    /// Forgets the loaded tables but those whose own query, with the queries it names and the options, is the one that gave
    /// their rows: another table came, went or changed.
    fn keep_same_tables(&mut self, s: &Session) {
        let read = std::mem::take(&mut self.literal_reads);
        let same = |name: &String| {
            let model = s.model.as_ref()?;
            let t = store::keyed_table(model, name)?;
            let of = read.get(name).copied()?;
            let own = !crate::storage_mode::is_direct_query(model, t) && s.read_rows.fetched.is_empty();
            (own && crate::read_rows::reads(model, t, &s.privacy, s.data_root.as_deref()) == Some(of))
                .then_some(of)
        };
        let kept: HashMap<String, u64> = self
            .literal
            .keys()
            .filter_map(|name| Some((name.clone(), same(name)?)))
            .collect();
        self.literal.retain(|name, _| kept.contains_key(name));
        self.literal_reads = kept;
    }

    /// [`crate::newest_rows::of`], the rows of the last refresh opened when some table reads them. A file of
    /// them that does not read is left aside: the data falls back to `cache.abf` and the queries.
    fn newest_of(&mut self, s: &Session) -> Option<Arc<crate::newest_rows::Newest>> {
        let newest = crate::newest_rows::of(s)?;
        if newest.kept.is_empty() {
            self.own.get_or_insert(None);
            return Some(newest);
        }
        if self.own.as_ref().is_none_or(Option::is_none) {
            self.own = Some(crate::refresh::kept_rows_of(s));
        }
        if self.own.as_ref().is_some_and(Option::is_some) {
            return Some(newest);
        }
        crate::newest_rows::unread(s);
        crate::newest_rows::of(s)
    }

    /// Reads the open store under the names the session's model has now, where no [`stored::View`] says
    /// them (a project, whose `cache.abf` keeps its names after a save too, or a PBIX whose saved model
    /// is not known); what was read under others is forgotten.
    fn follow_names(&mut self, s: &Session) {
        if self.view.is_some() {
            return;
        }
        let (Some(Ok(store)), Some(model)) = (&self.store, &s.model) else {
            return;
        };
        let strict = matches!(s.source, Some(Source::Package { .. }));
        let Some(renamed) = store.following(model, strict) else {
            return;
        };
        self.store = Some(Ok(Arc::new(renamed)));
        self.generation = self.generation.wrapping_add(1);
        self.rel_indexes.clear();
        self.columns.clear();
        self.checked.clear();
        self.literal.clear();
        self.results.answers.clear();
        self.rows_kept.clear();
    }

    /// The caller's user name and text, for an evaluation that reads one of them: its answers are
    /// then this caller's alone.
    fn who(&self) -> (Option<String>, Option<String>) {
        self.asked_who.store(true, Ordering::Relaxed);
        (self.user.clone(), self.custom_data.clone())
    }

    /// Keeps `answer` for whoever asks the same, unless its evaluation was stopped, or read who the
    /// caller is on a state others share.
    fn keep(&self, s: &Session, key: u64, answer: &Value) {
        let own = self
            .results
            .rows
            .as_ref()
            .is_none_or(|r| r.share == rls::Share::Own);
        if !s.is_cancelled() && (own || !self.asked_who()) {
            self.results.insert(key, answer);
        }
    }

    /// Drops the calculated tables of `literal` when the model is no longer the one they were
    /// computed from: they read its relationships, measures and other tables.
    fn drop_computed_tables(&mut self, s: &Session) {
        let Some(m) = s.model.as_ref() else { return };
        let computed: Vec<String> = self
            .literal
            .keys()
            .filter(|k| not_loaded(m, k))
            .cloned()
            .collect();
        if computed.is_empty() {
            self.computed_model.clear();
            return;
        }
        let mut dropped = false;
        for k in &computed {
            let now = self.made(s, k, None);
            // (the rows of the others are those there were, whatever the generation that dropping one makes)
            let mine = self.literal.get(k).is_some_and(|(_, t)| t.is_ok());
            match self.computed_model.get_mut(k) {
                Some(of) if of.model == now.model || mine && of.stands(&now) => *of = now,
                _ => {
                    self.computed_model.remove(k);
                    self.literal.remove(k);
                    dropped = true;
                }
            }
        }
        if !dropped {
            return;
        }
        let before = self.generation;
        self.generation = self.generation.wrapping_add(1);
        // (the stored rows are those there were: a print tells what reads a table that goes)
        let kept = self.computed.values_mut().map(|(of, _)| of);
        for of in kept.chain(self.computed_model.values_mut()) {
            if of.generation == before {
                of.generation = self.generation;
            }
        }
        self.rel_indexes.clear();
        self.results.answers.clear();
        self.rows_kept.clear();
    }

    /// The next evaluation is asked at `at`: the columns and tables computed in the session at another time go when one
    /// of them reads the clock, with what was made of them. `next`: the generation of the data that follows.
    fn follow_clock(&mut self, s: &Session, at: moment::At, next: u64) {
        self.at = at;
        if self.read_clock.holds(&at) {
            return;
        }
        if self.read_clock.of_a_moment() {
            s.preview
                .of_a_moment
                .store(s.revision.wrapping_add(1), Ordering::Relaxed);
        }
        let before = self.generation;
        if let Some(m) = &s.model {
            self.literal.retain(|k, _| !not_loaded(m, k));
        }
        self.computed.clear();
        self.secured_columns.clear();
        self.computed_model.clear();
        // (the answers kept go by the generation)
        self.generation = next;
        self.rel_indexes.clear();
        self.rows_kept.clear();
        self.read_clock = Arc::default();
        // (the stored rows are those there were)
        self.carry_facts(before);
    }

    fn asked_who(&self) -> bool {
        self.asked_who.load(Ordering::Relaxed)
    }

    /// Hash of the session's model (part of the keys of every result kept), computed on first
    /// use after a synchronization: the model streamed into the hasher, never copied.
    fn model_hash(&mut self, s: &Session) -> u64 {
        if let Some(h) = self.model_hash {
            return h;
        }
        #[cfg(test)]
        {
            self.model_hashes = self.model_hashes.saturating_add(1);
        }
        let h = s.model.as_ref().map_or(0, |m| {
            let mut w = HashWriter(std::collections::hash_map::DefaultHasher::new());
            match serde_json::to_writer(&mut w, m) {
                Ok(()) => w.0.finish(),
                Err(_) => 0,
            }
        });
        // (an edit of a measure of the report is one of what its visuals read)
        let own = s.report.as_ref().map(crate::report_measures::report_measures);
        let h = own.into_iter().flatten().fold(h, |h, m| {
            hash_of(&[
                &h.to_le_bytes(),
                m.entity.as_bytes(),
                m.raw.to_string().as_bytes(),
            ])
        });
        self.model_hash = Some(h);
        h
    }

    /// What the calculated table `table`, or its column `column`, is computed from now (lower-cased names): an edit of a
    /// measure or of a column that it does not read leaves its rows (`crate::recalc::prints`).
    fn made(&mut self, s: &Session, table: &str, column: Option<&str>) -> Made {
        let model = self.model_hash(s);
        if self.prints.as_ref().is_none_or(|(of, _)| *of != model) {
            let prints = s.model.as_ref().map(prints_of).unwrap_or_default();
            self.prints = Some((model, prints));
        }
        let key = (table.to_string(), column.map(str::to_string));
        Made {
            model,
            print: self.prints.as_ref().and_then(|(_, all)| all.get(&key)).copied(),
            generation: self.generation,
        }
    }

    /// The segment cache of the columns read segment by segment, bounded for `budget`.
    fn seg_cache(&mut self, budget: usize) -> Arc<bicraft_scan::lazy::SegCache> {
        let cap = memory::segment_room(budget);
        match &self.segs {
            Some(c) => {
                if c.cap() != cap {
                    c.set_cap(cap);
                }
                Arc::clone(c)
            }
            None => {
                let c = bicraft_scan::lazy::SegCache::new_in(cap, self.memory.pool());
                self.segs = Some(Arc::clone(&c));
                c
            }
        }
    }

    /// The parts of columns that could not be read so far: segments (of the process), and values of
    /// the open store.
    fn failures(&self) -> (u64, u64) {
        let values = match &self.store {
            Some(Ok(store)) => store.unread_values(),
            _ => 0,
        };
        (bicraft_scan::lazy::load_failures(), values)
    }

    /// The columns the evaluation that starts reads may be of a part of the file whose CRC-32 is still
    /// being taken: [`State::settled`] waits for it once they are scanned, before the answer is given.
    fn settle_later(&mut self) {
        self.settles_later = true;
        // (what an evaluation that failed found is no fact)
        self.facts_due.clear();
        self.unread_before = self.failures();
        self.memory.unpack_refused = None;
        if let Some(Ok(store)) = &self.store {
            store.asked();
        }
    }

    /// Ends [`State::settle_later`]. An error: the file is damaged, or changed since it was opened;
    /// everything read or computed from it goes.
    fn settled(&mut self) -> Result<(), String> {
        self.settles_later = false;
        let Some(Ok(store)) = &self.store else {
            return Ok(());
        };
        let settled = store.part_settled();
        if settled.is_err() {
            self.forget_made();
            self.outlasting = Default::default();
            self.facts_due.clear();
            self.columns.clear();
        }
        settled
    }

    /// Whether everything the evaluation going on read could be read: what it makes is then given to those beside it.
    fn read_whole(&self) -> bool {
        self.settles_later && self.memory.unpack_refused.is_none() && self.unread_before == self.failures()
    }

    /// The file the stored data is read from while it is not checked whole yet: with `BICRAFT_CHECK_LATER`, answers
    /// are given before it is. `Some(None)`: it was, or nothing of it is left in a file; `None`: nothing was read, or
    /// the file is damaged.
    fn store_unchecked(&self) -> Option<Option<store::part::FilePart>> {
        match &self.store {
            Some(Ok(store)) => store.part_unchecked(),
            _ => None,
        }
    }

    /// Drops what was computed from the columns.
    fn forget_made(&mut self) {
        self.storage = None;
        self.lent.end();
        self.together.clear();
        self.aggs = None;
        self.rel_indexes.clear();
        self.secured_columns.clear();
        self.computed.clear();
        self.rows_kept.clear();
    }

    /// After an evaluation that was refused memory while others ran: waits until it is served first, until `until` or as long
    /// as its caller is there. `None`: it ran alone, and would be refused again.
    fn served_first(&mut self, s: &Session, until: Option<Instant>) -> Option<bicraft_mem::Turn> {
        let pool = self.memory.pool();
        if !bicraft_mem::met_others() {
            return None;
        }
        // (what this state keeps is out of reach of the one served now, as long as this one waits)
        if pool.has_first() {
            self.evict_kept(usize::MAX);
        }
        bicraft_mem::give_back_everywhere();
        pool.first(&mut || s.is_cancelled() || until.is_some_and(|at| Instant::now() >= at))
    }

    /// Why the evaluation that just ended gives no answer, when a part of a column it needed could
    /// not be held under the memory limit or could not be read (`failures`: [`State::failures`]
    /// before it). What was made meanwhile may come from blanks in its place: it goes, with the
    /// columns whose values were not read, which the next evaluation reads again.
    fn unread(&mut self, failures: (u64, u64)) -> Option<String> {
        let refused = self.memory.unpack_refused.take();
        if refused.is_none() && self.failures() == failures {
            return None;
        }
        self.forget_made();
        let mut why = None;
        self.columns
            .retain(|_, c| match c.as_ref().ok().and_then(|c| c.values.failure()) {
                Some(e) => {
                    why.get_or_insert_with(|| e.to_string());
                    false
                }
                None => true,
            });
        // (a loaded table stays: what was made of its values goes)
        let tables = self.literal.values().filter_map(|(_, t)| t.as_ref().ok());
        let checked = self.checked.values().map(|(_, c)| c);
        for c in tables.flat_map(|t| t.ready()).chain(checked) {
            if c.values.failure().is_some() {
                c.derived.clear();
                c.values.forgive();
            }
        }
        refused.or(why).or_else(|| Some(SEGMENT_READ_FAILED.to_string()))
    }

    /// Moves the open store's backup to its temporary file now (under a memory budget).
    fn spill_now(&mut self) {
        self.memory.spill_pending = false;
        if let Some(Ok(store)) = &self.store {
            let e = store.spill(&memory::spill_dir()).err();
            if let Ok(mut g) = self.memory.spill_error.lock() {
                *g = e;
            }
        }
    }

    /// Holds what is kept under the memory budget, if there is one ([`memory::enforce`]).
    fn enforce_budget(&mut self) {
        let Some(budget) = self.memory.budget() else {
            return;
        };
        self.enforce_to(budget, None);
    }

    /// [`memory::enforce`] under `budget`, the columns held to `target` when given (eviction under
    /// the memory limit); then the reservation of the columns follows them.
    fn enforce_to(&mut self, budget: usize, target: Option<usize>) {
        self.enforce_core(budget, target);
        self.sync_kept();
    }

    /// [`State::enforce_to`] without the reservation's update.
    fn enforce_core(&mut self, budget: usize, target: Option<usize>) {
        let cache_bytes = self
            .storage
            .as_ref()
            .map_or(0, general::storage::Store::approx_bytes);
        // the segments read on demand keep up to half the budget, in what the columns leave: a
        // column evicted is read again whole, a segment alone; they always keep an eighth of it
        let reserved = self
            .segs
            .as_ref()
            .map_or(0, |c| c.bytes())
            .min(memory::segment_floor(budget));
        // the relationships' code maps keep an eighth of it too, whatever the columns take: one
        // made again reads the values of both its columns
        self.rel_indexes.trim(memory::rels_room(budget));
        let reserved = reserved.saturating_add(self.rel_indexes.bytes());
        let mut forgotten: Vec<usize> = Vec::new();
        let rels = &self.rel_indexes;
        let (storage, lent) = (&mut self.storage, &self.lent);
        let kept = memory::enforce(
            &mut self.memory,
            memory::Kept {
                columns: &mut self.columns,
                cache_bytes,
                shrink_cache: &mut |most| {
                    lent.end();
                    storage.as_mut().map_or(0, |s| s.shrink_to(most))
                },
                reserved,
                soft_refs: &|addr| rels.refs(addr),
                forget: &mut |addr| forgotten.push(addr),
            },
            target.map(|t| t.saturating_add(reserved)),
        );
        if let Some(c) = &self.segs {
            c.shrink_to(
                budget
                    .saturating_sub(kept)
                    .saturating_sub(self.rel_indexes.bytes()),
            );
        }
        for addr in forgotten {
            self.rel_indexes.forget(addr);
        }
    }

    /// [`memory::Memory::weigh`]; what is kept is then reserved again, where it now belongs.
    fn weigh(&mut self, backup: Option<usize>) {
        if self.memory.weigh(backup) {
            self.kept_res = bicraft_mem::Reservation::default();
            self.aggs_res = bicraft_mem::Reservation::default();
            self.segs = None;
        }
    }

    /// The reservation of the aggregations follows their tables (lot 5).
    fn sync_aggs_res(&mut self) {
        if self.memory.limit().is_none() && !self.aggs_res.is_bound() {
            return;
        }
        if !self.aggs_res.is_bound() {
            self.aggs_res = self.memory.pool().empty(self.memory.kept_class());
        }
        let bytes = self
            .aggs
            .as_ref()
            .map_or(0, general::storage::aggs::AggState::bytes);
        self.aggs_res.set(bytes);
    }

    /// The reservation of the decoded columns follows what is kept (lot 5).
    fn sync_kept(&mut self) {
        if self.memory.limit().is_none() && !self.kept_res.is_bound() {
            return;
        }
        if !self.kept_res.is_bound() {
            self.kept_res = self.memory.pool().empty(self.memory.kept_class());
        }
        let bytes = self.kept_columns();
        let have = self.kept_res.bytes();
        if bytes > have
            && self.memory.limit().is_some()
            && self.kept_res.try_grow(bytes.saturating_sub(have)).is_err()
        {
            // more than the limit leaves (what queries added to the columns, counted now): the least
            // recently used columns not in use go first
            let pool = self.memory.pool();
            let free = pool.limit().unwrap_or(0).saturating_sub(pool.stats().used);
            let budget = self.memory.budget().unwrap_or(usize::MAX);
            let maps = self.rel_indexes.bytes();
            self.enforce_core(budget, Some(have.saturating_add(free).saturating_sub(maps)));
            let bytes = self.kept_columns();
            // (those in use may still be more than it leaves: what other sessions keep goes before the limit
            // is passed)
            let more = bytes.saturating_sub(self.kept_res.bytes());
            if self.kept_res.grow(more, None, &mut |_| 0).is_err() {
                self.kept_res.set(bytes);
            }
            self.kept_res.shrink_to(bytes);
            return;
        }
        self.kept_res.set(bytes);
    }

    /// Bytes of the decoded columns and of the relationships' code maps. While a query runs, what it
    /// adds to them is counted by its own reservations.
    fn kept_columns(&mut self) -> usize {
        let columns = self
            .memory
            .column_bytes(&self.columns, !self.in_query)
            .saturating_add(self.facts_bytes());
        if !self.in_query {
            self.rels_kept = self.rel_indexes.bytes();
            // (those a fork has are counted by the state it comes from)
            self.rows_imported = match self.inherited {
                None => self.imported_rows_bytes(),
                Some(_) => 0,
            };
            self.blocks_kept = match (&self.store, &self.inherited) {
                (Some(Ok(store)), None) => store.blocks_bytes(),
                _ => 0,
            };
        }
        columns
            .saturating_add(self.rels_kept)
            .saturating_add(self.blocks_kept)
            .saturating_add(self.rows_imported)
    }

    /// The columns made ready of the tables read from their sources ([`Self::literal`]).
    fn ready_literals(&self) -> impl Iterator<Item = &Arc<ColData>> {
        let tables = self.literal.values().filter_map(|(_, t)| t.as_ref().ok());
        tables.flat_map(|t| t.ready())
    }

    /// Frees about `want` bytes of what the session keeps, for a reservation that did not fit
    /// under the memory limit: the storage caches, then the least recently used columns no query
    /// holds, then the segment cache. Returns the bytes released from its reservations.
    fn evict_kept(&mut self, want: usize) -> usize {
        let before = self.reserved_bytes();
        // the Data view's row orders and computed columns and the results kept for windows go first
        // (computed again on demand)
        let rows = self
            .rows_kept
            .bytes()
            .saturating_add(self.results.answers.release_wholes());
        self.rows_kept.clear();
        if rows >= want {
            return rows;
        }
        // (the blocks of the file that wait for the next column are decompressed again)
        let blocks = std::mem::take(&mut self.blocks_kept);
        if blocks > 0
            && let Some(Ok(store)) = &self.store
        {
            store.let_blocks_go();
            self.kept_res
                .shrink_to(self.kept_res.bytes().saturating_sub(blocks));
        }
        // (and the numbers by row of imported columns, which are made beside those by code)
        for c in self.ready_literals().filter(|c| c.derived.rows_bytes() > 0) {
            c.derived.clear_rows();
        }
        let freed = std::mem::take(&mut self.rows_imported);
        self.kept_res
            .shrink_to(self.kept_res.bytes().saturating_sub(freed));
        self.lent.end();
        if let Some(s) = &mut self.storage {
            s.give_way(want.saturating_sub(rows));
        }
        if self.reserved_bytes().saturating_add(want) > before {
            let maps = self.rel_indexes.bytes();
            let target = self.kept_res.bytes().saturating_sub(want).saturating_sub(maps);
            let budget = self.memory.budget().unwrap_or(usize::MAX);
            self.enforce_to(budget, Some(target));
        }
        let after = self.reserved_bytes();
        if before.saturating_sub(after) < want
            && let Some(c) = &self.segs
        {
            c.shrink_to(
                c.bytes()
                    .saturating_sub(want.saturating_sub(before.saturating_sub(after))),
            );
        }
        // (what is known of the columns let go of is worth more than they were, and goes last)
        if before.saturating_sub(self.reserved_bytes()) < want {
            let facts = self.facts_bytes();
            self.drop_facts();
            self.kept_res
                .shrink_to(self.kept_res.bytes().saturating_sub(facts));
        }
        // (a save or a refresh is worth more than the aggregations, made again when they are asked for)
        if before.saturating_sub(self.reserved_bytes()) < want && self.memory.pool().is_writing() {
            self.aggs = None;
            self.aggs_res.set(0);
        }
        before.saturating_sub(self.reserved_bytes()).saturating_add(rows)
    }

    /// Bytes this state holds in its pool: columns, storage caches, segments, aggregations.
    fn reserved_bytes(&self) -> usize {
        self.kept_res
            .bytes()
            .saturating_add(self.storage.as_ref().map_or(0, |s| s.res.bytes()))
            .saturating_add(self.segs.as_ref().map_or(0, |c| c.reserved()))
            .saturating_add(self.aggs_res.bytes())
            .saturating_add(self.literal_bytes())
    }

    /// Tells whether the session is idle ([`general::storage::aggs::Activity::is_idle`]).
    fn idle(&self) -> impl Fn() -> bool + Send + Sync + use<> {
        let (activity, pool) = (Arc::clone(&self.activity), self.memory.pool());
        move || activity.is_idle(pool)
    }

    /// Has the columns of the tables imports read made ready while the session is idle
    /// ([`store::make_ready`]).
    fn make_ready(&self) {
        let tables = self.literal.values().filter_map(|(_, t)| t.as_ref().ok());
        let new = |t: &&Arc<LiteralTable>| {
            !t.waiting.is_empty() && !t.readied.swap(true, std::sync::atomic::Ordering::Relaxed)
        };
        let tables: Vec<_> = tables.filter(new).map(Arc::downgrade).collect();
        if !tables.is_empty() {
            let idle = self.idle();
            let memory = self.memory.pool();
            let known = facts::on() && self.security.is_none() && self.dq_model.is_none();
            let work = move || {
                store::make_ready(tables.clone(), &idle);
                if known {
                    facts::fill_tables(&tables, &idle, memory);
                }
            };
            // (without a thread, each is made when a question reads it)
            let _ =
                bicraft_env::threads::let_go(std::thread::Builder::new().name("bicraft-ready".into()), work);
        }
    }

    /// Bytes of the numbers by row of imported columns, made beside those by code ([`store::Derived::clear_rows`]).
    fn imported_rows_bytes(&self) -> usize {
        let each = self.ready_literals().map(|c| c.derived.rows_bytes());
        each.fold(0, usize::saturating_add)
    }

    /// Bytes of the tables read from their sources that count against the memory limit.
    fn literal_bytes(&self) -> usize {
        let tables = self.literal.values().filter_map(|(_, t)| t.as_ref().ok());
        tables.map(|t| t.held_bytes()).fold(0, usize::saturating_add)
    }

    /// Reserves about `bytes` for a column about to be read (lot 5), freeing what the session (and
    /// then other sessions) keep when it does not fit. The reservation is held while the column is
    /// read; [`State::sync_kept`] then counts the column itself.
    fn admit_column(
        &mut self,
        table: &str,
        column: &str,
        bytes: usize,
    ) -> Result<bicraft_mem::Reservation, Miss> {
        let pool = self.memory.pool();
        let mut r = pool.empty(self.memory.kept_class());
        if pool.limit().is_none() {
            return Ok(r);
        }
        match r.grow(bytes, None, &mut |want| self.evict_kept(want)) {
            Ok(()) => Ok(r),
            Err(e) => {
                self.memory.refused = self.memory.refused.saturating_add(1);
                Err(Miss::Error(format!(
                    "column '{table}'[{column}] needs about {} in memory: {e}",
                    memory::size_text(bytes)
                )))
            }
        }
    }
}

/// `dax.memory`: sets the session's memory budget (`docs/dev/memory-and-files.md`, "The settings") and reports what the
/// session keeps.
pub(crate) fn dax_memory(s: &Session, p: &Value) -> Result<Value, String> {
    crate::params::allow(p, &["budget", "query_budget"])?;
    let bytes_param = |key: &str| -> Result<Option<Option<Option<u64>>>, String> {
        Ok(match p.get(key) {
            None => None,
            Some(Value::Null) => Some(None),
            Some(Value::Number(n)) => {
                let b = n.as_u64().ok_or_else(|| {
                    format!("{key}: expected a number of bytes (a whole number, 0 for none)")
                })?;
                Some(Some((b > 0).then_some(b)))
            }
            Some(Value::String(t)) => Some(Some(memory::parse_budget(t)?)),
            Some(_) => {
                return Err(format!(
                    "{key}: expected bytes (number or text such as \"300M\") or null"
                ));
            }
        })
    };
    let setting = bytes_param("budget")?;
    let query = bytes_param("query_budget")?;
    let s: &Session = s;
    // read before the main state is locked (the secured states never wait for it under their index)
    let (states, bytes, builds, evictions) = s.preview.secured_stats();
    let mut st = s.preview.lock();
    st.sync(s);
    if let Some(q) = query {
        // null: back to the process' default (BICRAFT_QUERY_BUDGET, else the memory budget)
        st.memory.query_setting = q;
    }
    if let Some(setting) = setting {
        // null: back to the process' default (BICRAFT_MEMORY_BUDGET)
        st.memory.setting = setting;
        if let Some(b) = st.memory.budget() {
            if st.memory.spills(None) {
                st.spill_now();
            }
            if let Some(c) = &st.segs {
                c.set_cap(memory::segment_room(b));
            }
        }
        st.enforce_budget();
    }
    let cache_bytes = st
        .storage
        .as_ref()
        .map_or(0, general::storage::Store::approx_bytes)
        .saturating_add(st.segs.as_ref().map_or(0, |c| c.bytes()));
    let backup = match &st.store {
        Some(Ok(store)) => Some(store.backing()),
        _ => None,
    };
    st.sync_kept();
    st.sync_aggs_res();
    let mut out = memory::report(&st.memory, &st.columns, cache_bytes, backup, st.segs.as_deref());
    // the process' memory limit (lot 5): what is reserved, by whom, and the session's part
    let p = st.memory.process_pool().stats();
    let limit = json!({
        "limit": p.limit,
        "reserved_bytes": p.used,
        "peak_reserved_bytes": p.peak,
        "by_class": {
            "kept": p.class(bicraft_mem::Class::Kept),
            "query": p.class(bicraft_mem::Class::Query),
            "background": p.class(bicraft_mem::Class::Background),
            "io": p.class(bicraft_mem::Class::Io),
        },
        "refused": p.refused,
        "evictions": p.evictions,
        "running_queries": p.active_queries,
        "session_reserved_bytes": st.reserved_bytes().saturating_add(s.history.counted()),
        "process_peak_bytes": bicraft_mem::process_peak_bytes(),
    });
    if let Some(o) = out.as_object_mut() {
        o.insert("limit".into(), limit);
        // View as and a server's model roles: one state per set of roles and user (`preview_rls.rs`)
        o.insert(
            "secured".into(),
            json!({"states": states, "bytes": bytes, "builds": builds, "evictions": evictions}),
        );
        // the visuals' answers every caller shares (`preview_answers.rs`)
        o.insert("answers".into(), s.preview.answers.report());
    }
    Ok(out)
}

/// A hasher as a byte sink (the model is hashed through its JSON without building it).
struct HashWriter(std::collections::hash_map::DefaultHasher);

impl std::io::Write for HashWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------------
// orchestration
// ---------------------------------------------------------------------------------------------

/// Hash of what a visual's data depends on in the visual itself.
fn visual_hash(v: &Visual) -> u64 {
    visual_hash_of(v, false)
}

/// [`visual_hash`] without the visual's pure formatting ([`data_objects`]): two visuals with the
/// same data hash get the same data, so a paused visual whose formatting alone changed shows
/// its last data at once (Desktop 2.160 applied a bold label to a paused visual at once,
/// docs/gaps.md G60).
fn visual_data_hash(v: &Visual) -> u64 {
    visual_hash_of(v, true)
}

/// What the report's theme says of the data of visuals: whether a table or a matrix has totals, whose error is the visual's
/// ([`totals_shown`]), and whether a donut has a number (`preview_wider.rs`).
struct Themed(Option<crate::theme::Theme>);

impl Themed {
    fn of(s: &Session) -> Themed {
        Themed(s.report.as_ref().and_then(crate::theme::resolve))
    }

    /// Its part of the key of the data of `v`.
    fn key(&self, v: &Visual) -> ThemeKey {
        let theme = self.0.as_ref();
        let (rows, columns) = crate::theme::totals_shown(v, theme);
        let [rows, columns, fluent2] = [rows, columns, theme.is_some_and(|t| t.fluent2)].map(u8::from);
        let [a, b, c, d] = scatter::theme_volume(v, theme).unwrap_or(0).to_le_bytes();
        [rows, columns, fluent2, a, b, c, d]
    }

    /// `v` as it is evaluated: at its drill level ([`at_drill_level`]), and a scatter chart with the number of points the
    /// theme sets; `None`: as it is.
    fn evaluated(&self, v: &Visual) -> Option<Visual> {
        let drilled = at_drill_level(v);
        scatter::with_theme(drilled.as_ref().unwrap_or(v), self.0.as_ref()).or(drilled)
    }
}

/// What [`Themed::key`] gives.
type ThemeKey = [u8; 7];

/// [`Themed::evaluated`] under the theme of the session's report.
fn as_evaluated(s: &Session, v: &Visual) -> Option<Visual> {
    match scatter::is_classic(v) {
        true => Themed::of(s).evaluated(v),
        false => at_drill_level(v),
    }
}

fn visual_hash_of(v: &Visual, data_only: bool) -> u64 {
    let fields = serde_json::to_vec(&v.fields).unwrap_or_default();
    let text = |k: &str| v.visual_extra.get(k).map(|q| q.to_string()).unwrap_or_default();
    // `objects`: conditional formatting rules are evaluated with the data; `expansionStates`:
    // a matrix's displayed levels and subtotals, a decomposition tree's levels; the reader's tree
    // state (never saved) too
    let objects = if data_only {
        v.visual_extra
            .get("objects")
            .map(|o| data_objects(v, o))
            // nothing left: as a visual without formatting
            .filter(|o| o.as_object().is_none_or(|m| !m.is_empty()))
            .map(|o| o.to_string())
            .unwrap_or_default()
    } else {
        text("objects")
    };
    let (query, expansion) = (text("query"), text("expansionStates"));
    let tree = text(DECOMP_STATE);
    let container = container_rules(v);
    let points = scatter::key(v) + &of_all::key(v);
    hash_of(&[
        v.visual_type.as_deref().unwrap_or("").as_bytes(),
        &fields,
        query.as_bytes(),
        objects.as_bytes(),
        expansion.as_bytes(),
        tree.as_bytes(),
        container.as_bytes(),
        points.as_bytes(),
    ])
}

/// The title, background and border values of `v` that a measure or a rule gives: they are
/// evaluated with its data (`data.visual_styles`). Empty without one: plain formatting leaves the
/// data as it is.
fn container_rules(v: &Visual) -> String {
    let groups = v
        .visual_extra
        .get("visualContainerObjects")
        .and_then(Value::as_object);
    let ruled = groups.into_iter().flatten().flat_map(|(name, entries)| {
        entries
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.get("properties").and_then(Value::as_object))
            .flatten()
            .filter(|(_, x)| !plain(x, 0))
            .map(move |(property, x)| format!("{name}.{property}={x}\n"))
    });
    ruled.collect()
}

/// The formatting groups whose plain values the data reads (a slicer's selection, totals and
/// subtotals, key influencers' and decomposition analysis options, data bars).
const DATA_GROUPS: &[&str] = &[
    "general",
    "analysis",
    "keyDrivers",
    "columnFormatting",
    // their values are the data's (`data.lines`)
    "referenceLine",
    "trend",
    "ratioLine",
];
/// Visuals whose data carries their formatting options (the renderer reads them from it).
const OPTIONS_IN_DATA: &[&str] = &["decompositionTreeVisual", "keyDriversVisual"];
/// Keys of a formatting value that is a plain literal or a theme colour.
const PLAIN_KEYS: &[&str] = &[
    "expr",
    "Literal",
    "Value",
    "solid",
    "color",
    "ThemeDataColor",
    "ColorId",
    "Percent",
];

/// Whether formatting value `v` is a plain literal or a theme colour (no measure, no rule).
fn plain(v: &Value, depth: usize) -> bool {
    match v {
        Value::Object(o) => {
            depth < 8
                && o.iter()
                    .all(|(k, x)| PLAIN_KEYS.contains(&k.as_str()) && plain(x, depth + 1))
        }
        Value::Array(_) => false,
        _ => true,
    }
}

/// `objects` without its pure formatting: the properties whose value is a plain literal or a
/// theme colour are left out, except in the groups the data reads ([`DATA_GROUPS`], any
/// `*total*` group) and in the visuals whose data carries their options.
fn data_objects(v: &Visual, objects: &Value) -> Value {
    let Some(groups) = objects.as_object() else {
        return objects.clone();
    };
    if v.visual_type
        .as_deref()
        .is_some_and(|t| OPTIONS_IN_DATA.contains(&t))
    {
        return objects.clone();
    }
    let mut out = serde_json::Map::new();
    for (name, entries) in groups {
        let keep = DATA_GROUPS.iter().any(|g| g.eq_ignore_ascii_case(name))
            || name.to_ascii_lowercase().contains("total");
        let Some(list) = entries.as_array().filter(|_| !keep) else {
            out.insert(name.clone(), entries.clone());
            continue;
        };
        let mut kept = Vec::new();
        for e in list {
            let mut e = e.clone();
            if let Some(props) = e.get_mut("properties").and_then(Value::as_object_mut) {
                props.retain(|_, x| !plain(x, 0));
                if props.is_empty() {
                    continue;
                }
            }
            kept.push(e);
        }
        if !kept.is_empty() {
            out.insert(name.clone(), Value::Array(kept));
        }
    }
    Value::Object(out)
}

/// The pages of a report whose visuals a call evaluates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PagesAsked<'a> {
    Every,
    /// The page the reader sees (`SnapshotLimits::shown_page_only`).
    Shown,
    /// Those at these places, for a drawing of them alone ([`Session::snapshot_of_pages`]).
    At(&'a [usize]),
}

impl PagesAsked<'_> {
    /// Whether page `i` is asked for, `shown` being the page the reader sees.
    pub(crate) fn has(self, i: usize, shown: usize) -> bool {
        match self {
            PagesAsked::Every => true,
            PagesAsked::Shown => i == shown,
            PagesAsked::At(of) => of.contains(&i),
        }
    }
}

/// Pause visuals (`optimize.rs`) as one `report_data` call sees it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pause<'a> {
    /// The report is paused: a visual not in the result cache is not evaluated.
    pub on: bool,
    /// The call computes the data the snapshot shows (not the highlight report's): it keeps
    /// each visual's last data, and a paused visual shows it again, marked `pending`.
    pub main: bool,
    /// The (page, visual) whose own Refresh was asked for (`visual.refresh`): evaluated once
    /// even while paused.
    pub only: &'a std::collections::HashSet<(String, String)>,
    /// The pages whose visuals are evaluated: the others wait for a later call, as past the time budget.
    pub pages: PagesAsked<'a>,
    /// What a recording of the Performance analyzer says each evaluation is for.
    pub cause: crate::perf::Cause,
    /// What the call does with the answers kept from one session to the next (`preview_last.rs`).
    pub last: Option<last::Use<'a>>,
}

/// The page the reader sees, among the first `pages`: the report's active page, else the first.
fn shown_page(report: &Report, pages: usize) -> usize {
    let mut names = report.pages.iter().take(pages).map(|p| Some(p.name.as_str()));
    let active = report.active_page.as_deref();
    names.position(|n| active.is_some() && n == active).unwrap_or(0)
}

impl Pause<'_> {
    /// Whether visual `visual` of page `page` waits (paused and not refreshed on its own).
    fn holds(&self, page: &str, visual: &str) -> bool {
        self.on && !self.only.contains(&(page.to_string(), visual.to_string()))
    }
}

/// `visual.data` for every visual that gets one in this snapshot, keyed by (page name, visual
/// name). Visuals without fields get none; visuals not reached within the budget get none. While
/// the report is paused (`pause.on`), a visual whose data is not in the result cache is not
/// evaluated: it keeps the data it last showed, with `pending: true`, or gets the `pending`
/// status.
pub(crate) fn report_data(
    s: &Session,
    report: &Report,
    pages: usize,
    visuals_per_page: usize,
    limits: &PreviewLimits,
    pause: Pause<'_>,
) -> HashMap<(String, String), Value> {
    let start = Instant::now();
    let until = start.checked_add(limits.budget).unwrap_or(start);
    // (its visuals are one question to the databases read live)
    let _question = crate::call_scope::part_of_question();
    let mut out = HashMap::new();
    let mut st = answers::Asker::new(s);

    let pages: Vec<_> = report.pages.iter().take(pages).collect();
    let hashes: Vec<Vec<u64>> = pages
        .iter()
        .map(|p| p.visuals.iter().take(visuals_per_page).map(visual_hash).collect())
        .collect();
    let page_hash = |i: usize| {
        hashes.get(i).map_or(0, |h| {
            hash_of(&[&h.iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>()])
        })
    };
    let active = shown_page(report, pages.len());
    let mut order: Vec<usize> = vec![active];
    {
        let before = s.preview.page_hashes();
        order.extend((0..pages.len()).filter(|i| {
            *i != active
                && before.get(&pages.get(*i).map_or(String::new(), |p| p.name.clone()))
                    != Some(&page_hash(*i))
        }));
    }
    for i in 0..pages.len() {
        if !order.contains(&i) {
            order.push(i);
        }
    }
    let rows = limits.rows_per_visual;
    let (generation, model_hash) = st.data();
    let now = limits.now;
    let clock = clock_key(s, limits);
    let moments = moment::Moments::of(s);
    let themed = Themed::of(s);
    // what each visual showed last time, and what it shows now (the main call only):
    // that memory is shared by every caller of the session
    let remember = pause.main && remembers(s);
    let mut last = if remember {
        std::mem::take(&mut *s.preview.shown())
    } else {
        HashMap::new()
    };
    // each visual's data, with the data key it was computed for (its cache key without its pure
    // formatting, `visual_data_hash`)
    let mut kept = Shown::new();
    if let (Some(last::Use::Give), Some(p)) = (pause.last, pages.get(active)) {
        s.seen_page(&p.name);
    }
    let lasting = last::Keys::of(s, &mut st, pause.last, limits);
    for i in order {
        let Some(page) = pages.get(i) else {
            continue;
        };
        let mut asked: VecDeque<usize> = (0..page.visuals.len().min(visuals_per_page)).collect();
        // the page's visuals another caller evaluates now: asked again after the others
        let mut elsewhere = 0usize;
        while let Some(j) = asked.pop_front() {
            let Some(v) = page.visuals.get(j).filter(|v| !v.fields.is_empty()) else {
                continue;
            };
            let applied = filters::collect(report, page, v, now);
            let clock = moments.clock(s, v, clock, limits);
            let vh = hashes.get(i).and_then(|h| h.get(j)).copied().unwrap_or(0);
            let theme = themed.key(v);
            let key = hash_of(&[
                &generation.to_le_bytes(),
                &model_hash.to_le_bytes(),
                &vh.to_le_bytes(),
                &theme,
                &rows.to_le_bytes(),
                &applied.hash.to_le_bytes(),
                &clock.to_le_bytes(),
                &[evaluator_key()],
            ]);
            let last_key = lasting
                .as_ref()
                .and_then(|k| k.key(report, page, v, &[vh, rows as u64, applied.hash], false));
            let data_key = || {
                hash_of(&[
                    &generation.to_le_bytes(),
                    &model_hash.to_le_bytes(),
                    &visual_data_hash(v).to_le_bytes(),
                    &theme,
                    &rows.to_le_bytes(),
                    &applied.hash.to_le_bytes(),
                    &clock.to_le_bytes(),
                    &[evaluator_key()],
                ])
            };
            let answer = st.results.answers.clone();
            let ask = answer.ask(&st.results.rows, key);
            let in_time = start.elapsed() < limits.budget && !s.is_cancelled();
            let data = match ask {
                answers::Ask::Kept(d) => d,
                // paused: the last state, never an evaluation
                _ if pause.holds(&page.name, &v.name) => {
                    if !pause.main {
                        continue;
                    }
                    let id = (page.name.clone(), v.name.clone());
                    let dk = data_key();
                    // only its formatting changed: the same data, shown at once (not pending)
                    if let Some((k, d)) = last.get(&id)
                        && *k == dk
                    {
                        let mut d = Value::clone(d);
                        if let Some(o) = d.as_object_mut() {
                            o.remove("pending");
                        }
                        st.results.insert(key, &d);
                        kept.insert(id.clone(), (dk, Arc::new(d.clone())));
                        out.insert(id, d);
                        continue;
                    }
                    let Some((k, d)) = last.remove(&id) else {
                        out.insert(
                            id,
                            status(
                                "pending",
                                "visual queries are paused: Refresh visuals evaluates the visuals once",
                            ),
                        );
                        continue;
                    };
                    let mut d = Value::clone(&d);
                    if let Some(o) = d.as_object_mut() {
                        o.insert("pending".into(), json!(true));
                    }
                    kept.insert(id.clone(), (k, Arc::new(d.clone())));
                    out.insert(id, d);
                    continue;
                }
                answers::Ask::Running if in_time && pause.pages.has(i, active) => {
                    elsewhere = elsewhere.saturating_add(1);
                    asked.push_back(j);
                    if elsewhere >= asked.len() {
                        // nothing else to do meanwhile
                        st.release();
                        answer.wait(&st.results.rows, key, until, &|| s.is_cancelled());
                        elsewhere = 0;
                    }
                    continue;
                }
                answers::Ask::Mine(turn) if in_time && pause.pages.has(i, active) => {
                    // a hierarchical axis is queried at its displayed level
                    let drilled = themed.evaluated(v);
                    let v = drilled.as_ref().unwrap_or(v);
                    // the Performance analyzer records the page the viewer shows, with its detail
                    let recorded = i == active && s.perf.recording();
                    let mut trace = None;
                    let t0 = Instant::now();
                    let run = |state: &mut State| {
                        if recorded {
                            state.trace = Some(general::trace::Trace::capped(perf::MAX_REQUESTS));
                        }
                        let d = compute(s, state, v, &applied, &limits.for_visual(v));
                        trace = state.trace.take();
                        d
                    };
                    let d = match catch_unwind(AssertUnwindSafe(|| st.evaluate(Some(key), v, &applied, run)))
                    {
                        Ok(d) => d,
                        Err(_) => status("error", crate::refusal::FAULT_IN_VIEW),
                    };
                    let elapsed = t0.elapsed();
                    if bicraft_env::timings::on() {
                        let ty = v.visual_type.as_deref().unwrap_or("visual");
                        bicraft_env::timings::mark(&format!("page {i}: {ty} evaluated in {elapsed:.1?}"));
                    }
                    // (a panic can leave it)
                    if let Some(state) = st.held() {
                        state.trace = None;
                    }
                    let detail = trace.map(|t| t.to_json(Some(elapsed)));
                    if recorded {
                        perf::viewed(s, (page, pause.cause), v, &applied, &d, elapsed, detail);
                    }
                    // the caller left: what a stopped evaluation says is nobody's answer
                    if s.is_cancelled() {
                        continue;
                    }
                    let d = Arc::new(d);
                    turn.keep(&st.rows(), Arc::clone(&d));
                    d
                }
                // (not evaluated now: what it last showed stays known)
                _ => {
                    let id = (page.name.clone(), v.name.clone());
                    if let Some(d) = last.remove(&id) {
                        kept.insert(id.clone(), d);
                    }
                    if let Some(d) = lasting.as_ref().and_then(|k| k.give(last_key)) {
                        out.insert(id, d);
                    }
                    continue;
                }
            };
            elsewhere = 0;
            // a matrix read in windows: its first body rows from its whole result, once kept
            let data = if v.visual_type.as_deref() == Some("pivotTable")
                && data.get("truncated").and_then(Value::as_bool) == Some(true)
            {
                let drilled = at_drill_level(v);
                let vd = drilled.as_ref().unwrap_or(v);
                kept_matrix_rows(&mut st, report, (vd, themed.key(vd)), &applied, clock, limits)
                    .unwrap_or(data)
            } else {
                data
            };
            if let Some(k) = &lasting {
                k.answered((page.name.clone(), v.name.clone(), false), last_key, &data);
            }
            if remember {
                let id = (page.name.clone(), v.name.clone());
                kept.insert(id, (data_key(), Arc::clone(&data)));
            }
            out.insert((page.name.clone(), v.name.clone()), Arc::unwrap_or_clone(data));
        }
    }
    if remember {
        *s.preview.shown() = kept;
    }
    *s.preview.page_hashes() = pages
        .iter()
        .enumerate()
        .map(|(i, p)| (p.name.clone(), page_hash(i)))
        .collect();
    out
}

/// The rows `visual.export_data` writes (`export_data.rs`): visual `v` of page `page` of
/// `report` as a flat table of its fields in their order, under its filters, at most `rows`
/// rows (`truncated` and `total_rows` say what was left out). `v` is at its drill level
/// ([`at_drill_level`]). Summarized: the visual's own aggregations. Underlying: each
/// aggregated column grouped instead of aggregated, then flattened as Microsoft Learn's "Export
/// data from visualizations" describes the underlying export (BIcraft's reading, [`flatten`]):
/// a row per distinct combination of those columns (rows of a table that are equal in every
/// visible column are one row), with the measures evaluated on it.
///
/// A visual whose values or order depend on its axes ([`exports_its_shape`]) is evaluated as itself;
/// one that is too large for that, and whose order alone depends on them, as a table: `order_reason`
/// says why.
pub(crate) fn export_rows(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
    underlying: bool,
    rows: usize,
) -> Value {
    let shape = exports_its_shape(v, underlying);
    let mut flat = v.clone();
    if !shape || flat.fields.iter().any(is_sparkline) {
        flat.fields = export_fields(s, v, underlying);
    }
    if !shape {
        flat.visual_type = Some("tableEx".into());
    }
    let now = filters::clock(s);
    let limits = PreviewLimits {
        rows_per_visual: rows,
        top_rows: true,
        offset: 0,
        reduce: false,
        table_rows: STORAGE_TABLE_ROWS,
        fallback_rows: crate::SnapshotLimits::default().data_table_rows,
        budget: Duration::from_secs(120),
        now,
        utc_offset: filters::utc_offset(s),
    };
    let applied = filters::collect(report, page, v, now);
    let run = |v: &Visual| evaluated(s, v, &applied, &limits);
    let d = run(&flat);
    if !shape || d.get("status").and_then(Value::as_str) == Some("ok") || reads_its_axes(v) {
        return d;
    }
    // too many rows for the order of its axis: its rows all the same, each by its own values
    flat.visual_type = Some("tableEx".into());
    for f in &mut flat.fields {
        f.role = "Values".into();
    }
    let mut table = run(&flat);
    if let (Some(o), Some(why)) = (table.as_object_mut(), d.get("reason")) {
        o.insert("order_reason".into(), why.clone());
    }
    table
}

/// Whether the values of visual `v` depend on its axes: visual calculations, "Show value as", a filter on a measure whose
/// groups are not its rows, the points of a combo that its line has and its columns have not.
fn reads_its_axes(v: &Visual) -> bool {
    viscalc::split(v).is_some_and(|sp| sp.has_calculations())
        || v.fields.iter().any(|b| b.show_as.is_some())
        || (untotalled::across(v) || untotalled::columned(v)) && filters::on_values(v)
        || wider::is_cut(v)
}

/// Whether visual `v` is exported evaluated as itself, not as a table of its fields: its values
/// depend on its axes, its axis is sorted by a value over its other fields, or it lists items with no
/// data.
pub(crate) fn exports_its_shape(v: &Visual, underlying: bool) -> bool {
    let query = v.visual_extra.get("query");
    let listed = |b: &bicraft_report::FieldBinding| bicraft_report::query::show_all(query, &b.role);
    !underlying
        && !UNSUPPORTED_TYPES.contains(&v.visual_type.as_deref().unwrap_or(""))
        && (reads_its_axes(v) || axis_order::applies(v) || v.fields.iter().any(listed))
}

fn is_sparkline(b: &bicraft_report::FieldBinding) -> bool {
    bicraft_report::query::sparkline(&b.field).is_some()
}

/// The fields [`export_rows`] exports, in the order of its columns: the visual's own (no
/// sparklines, each once unless it is evaluated as itself ([`exports_its_shape`]); an aggregated column
/// grouped instead when `underlying`), then, when
/// `underlying`, the flattened ones ([`flatten`]).
pub(crate) fn export_fields(s: &Session, v: &Visual, underlying: bool) -> Vec<bicraft_report::FieldBinding> {
    if exports_its_shape(v, underlying) {
        return v.fields.iter().filter(|b| !is_sparkline(b)).cloned().collect();
    }
    let mut fields: Vec<bicraft_report::FieldBinding> = Vec::new();
    for f in &v.fields {
        // a sparkline is a small chart, not a value to export
        if bicraft_report::query::sparkline(&f.field).is_some() {
            continue;
        }
        let mut f = f.clone();
        f.role = "Values".into();
        if underlying && let FieldRef::Aggregation { table, column, .. } = &f.field {
            f.field = FieldRef::Column {
                table: table.clone(),
                column: column.clone(),
            };
        }
        if !fields.iter().any(|x| x.field == f.field) {
            fields.push(f);
        }
    }
    if underlying && let Some(m) = s.model.as_ref() {
        flatten(m, v, &mut fields);
    }
    fields
}

/// Most fields an underlying export reads.
const MAX_EXPORT_FIELDS: usize = 1_000;

/// Whether an underlying export writes the column `c` of a table it flattens: a visible one, not the engine's row number.
fn is_exported(c: &bicraft_model::Column) -> bool {
    !c.is_hidden && c.extra.get("type").and_then(Value::as_str) != Some("rowNumber")
}

/// The underlying export's other fields ([`export_rows`]): after the visual's own, the visible
/// columns of every table holding one of its aggregated columns or measures (not the engine's
/// row-number columns), and the visible measures of every table holding one of its measures.
fn flatten(m: &SemanticModel, v: &Visual, fields: &mut Vec<bicraft_report::FieldBinding>) {
    let mut homes: Vec<(&str, bool)> = Vec::new();
    for f in &v.fields {
        let (table, measure) = match &f.field {
            FieldRef::Aggregation { table, .. } => (table.as_str(), false),
            FieldRef::Measure { table, .. } => (table.as_str(), true),
            _ => continue,
        };
        match homes.iter_mut().find(|h| h.0.eq_ignore_ascii_case(table)) {
            Some(h) => h.1 |= measure,
            None => homes.push((table, measure)),
        }
    }
    let push = |fields: &mut Vec<bicraft_report::FieldBinding>, field: FieldRef| {
        if fields.len() < MAX_EXPORT_FIELDS && !fields.iter().any(|x| same_field(&x.field, &field)) {
            fields.push(bicraft_report::FieldBinding {
                display_name: None,
                show_as: None,
                role: "Values".into(),
                field,
            });
        }
    };
    for (home, measures) in homes {
        let Some(t) = m.tables.iter().find(|t| t.name.same_name(home)) else {
            continue;
        };
        for c in &t.columns {
            if is_exported(c) {
                push(
                    fields,
                    FieldRef::Column {
                        table: t.name.clone(),
                        column: c.name.clone(),
                    },
                );
            }
        }
        if measures {
            for ms in t.measures.iter().filter(|ms| !ms.is_hidden) {
                push(
                    fields,
                    FieldRef::Measure {
                        table: t.name.clone(),
                        measure: ms.name.clone(),
                    },
                );
            }
        }
    }
}

/// The filters that apply to visual `v` of `page` of `report`, in words: the "Applied filters"
/// row of `visual.export_data`'s workbooks.
pub(crate) fn applied_filters(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
) -> Vec<String> {
    // under a server's model roles, no value of the author's that the caller does not see
    if let Some(told) = s.told_report(report)
        && let Some(page) = told.pages.iter().find(|p| p.name == page.name)
        && let Some(v) = page.visuals.iter().find(|x| x.name == v.name)
    {
        return filters::describe(&filters::collect(&told, page, v, filters::clock(s)).items);
    }
    let applied = filters::collect(report, page, v, filters::clock(s));
    filters::describe(&applied.items)
}

/// The data `v` would show on page `page` of the session's report, as the snapshot gives a
/// visual's `data`, for a visual not in the report (the visual calculation window's preview,
/// `visual_calcs.rs`): `v` is evaluated under the filters of the page and of the visual of the
/// same name, and nothing is cached.
pub(crate) fn visual_data(s: &Session, page: &str, v: &Visual) -> Value {
    let Some(report) = s.report.as_ref() else {
        return status("error", "no report");
    };
    let Some(pg) = report.pages.iter().find(|p| p.name == page) else {
        return status("error", format!("no page `{page}`"));
    };
    let now = filters::clock(s);
    let defaults = crate::SnapshotLimits::default();
    let limits = PreviewLimits {
        rows_per_visual: defaults.data_rows_per_visual,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: STORAGE_TABLE_ROWS,
        fallback_rows: defaults.data_table_rows,
        budget: Duration::from_secs(60),
        now,
        utc_offset: filters::utc_offset(s),
    };
    let applied = filters::collect(report, pg, v, now);
    let drilled = as_evaluated(s, v);
    let v = drilled.as_ref().unwrap_or(v);
    let limits = limits.for_visual(v);
    evaluated(s, v, &applied, &limits)
}

/// The data that a snapshot shows of visual `v` of page `page` of `report`, a reader's effective report:
/// the answer kept for it, else evaluated again under the same limits.
pub(crate) fn shown_data(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
) -> Arc<Value> {
    let now = filters::clock(s);
    let defaults = crate::SnapshotLimits::default();
    let limits = PreviewLimits {
        rows_per_visual: defaults.data_rows_per_visual,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: STORAGE_TABLE_ROWS,
        fallback_rows: defaults.data_table_rows,
        budget: Duration::from_millis(defaults.data_budget_ms),
        now,
        utc_offset: filters::utc_offset(s),
    };
    let applied = filters::collect(report, page, v, now);
    let mut st = answers::Asker::new(s);
    let (generation, model_hash) = st.data();
    let clock = moment::Moments::of(s).clock(s, v, clock_key(s, &limits), &limits);
    // (the key of [`report_data`])
    let key = hash_of(&[
        &generation.to_le_bytes(),
        &model_hash.to_le_bytes(),
        &visual_hash(v).to_le_bytes(),
        &Themed::of(s).key(v),
        &limits.rows_per_visual.to_le_bytes(),
        &applied.hash.to_le_bytes(),
        &clock.to_le_bytes(),
        &[evaluator_key()],
    ]);
    let drilled = as_evaluated(s, v);
    let v = drilled.as_ref().unwrap_or(v);
    let limits = limits.for_visual(v);
    st.answer(key, v, &applied, |st| {
        catch_unwind(AssertUnwindSafe(|| compute(s, st, v, &applied, &limits)))
            .unwrap_or_else(|_| status("error", crate::refusal::FAULT_IN_VIEW))
    })
}

/// Rows `offset` to `offset + rows` of visual `v` of page `page` of `report`, in the visual's
/// order, as the snapshot gives a visual's `data` (`visual.rows`, #35), so `total_rows`,
/// `truncated` and a table's `totals` are the whole result's. The window is cut from the
/// visual's whole result, evaluated once and kept between window reads
/// ([`crate::visual_rows::Wholes`], keyed by everything the result depends on; at most
/// [`crate::visual_rows::whole_rows`] rows): a table's, a multi-row card's or a one-field slicer's
/// is a range of its rows (`visual_rows::Held`; a window past those, or of a result that could
/// not be kept, is evaluated on its own, the rows before it left out once sorted), narrowed to
/// `search` when given; a matrix's a range of its body rows; a chart's a range of its categories
/// and a hierarchy slicer's of its items shown (the top level's, and those of an open one). Visual calculations and "Show value as" are
/// computed over the whole result, then cut. Evaluated under the snapshot's limits; a window
/// evaluated on its own is cached like a visual's data.
#[allow(clippy::too_many_arguments)]
pub(crate) fn visual_window(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
    (offset, rows): (usize, usize),
    search: Option<&str>,
    as_table: bool,
) -> Value {
    let now = filters::clock(s);
    let defaults = crate::SnapshotLimits::default();
    let applied = filters::collect(report, page, v, now);
    let drilled = at_drill_level(v);
    let v = drilled.as_ref().unwrap_or(v);
    // a matrix: its body rows, built from every row of its result (its subtotal switches and
    // position in its format, as the renderer reads them)
    let matrix = matrix_table(report, v).filter(|_| !as_table);
    // a hierarchy slicer (a slicer of several fields): a range of the items it shows, cut from
    // every row of its result as a chart's categories are
    let hierarchy = !as_table
        && matches!(
            v.visual_type.as_deref(),
            Some("slicer" | "listSlicer" | "advancedSlicerVisual")
        )
        && v.fields.len() > 1;
    // a column, bar, combo, line, area or waterfall chart: a range of its categories, or of its
    // small multiples, cut from every row of its result (its axis type, small multiples and
    // waterfall format as the renderer reads them)
    let categories =
        !as_table && bicraft_render::further::category_chart(v.visual_type.as_deref().unwrap_or(""));
    let chart = categories.then(|| {
        let theme = crate::theme::resolve(report);
        let format = crate::theme::visual_format(v, theme.as_ref());
        let axis = format
            .pointer("/x_axis/axis_type")
            .and_then(Value::as_str)
            .unwrap_or("");
        let waterfall = v
            .visual_type
            .as_deref()
            .is_some_and(|t| t.eq_ignore_ascii_case("waterfallChart"));
        crate::visual_rows::ChartCut {
            waterfall: waterfall.then(|| format.get("waterfall").cloned().unwrap_or(Value::Null)),
            categorical: axis.trim_matches('\'').eq_ignore_ascii_case("categorical"),
            // small multiples: a range of the multiples, each with every row of its panel
            multiples: crate::snapshot::small_multiples(
                v,
                &crate::visual_props::extract_props(v),
                s.model.as_ref(),
            )
            .and_then(|sm| sm.get("column").and_then(Value::as_u64))
            .and_then(|c| usize::try_from(c).ok()),
            items: false,
            open: None,
            identity: Default::default(),
            lang: TextOrder::for_culture(s.model.as_ref().and_then(|m| m.culture.as_deref())),
        }
    });
    let chart = chart.or_else(|| {
        hierarchy.then(|| crate::visual_rows::ChartCut {
            items: true,
            open: crate::interact::levels::open_json(v),
            identity: crate::interact::levels::identity(s.model.as_ref()),
            ..Default::default()
        })
    });
    // a table, a multi-row card or a slicer of one field, or any visual shown as a table: a range
    // of its rows
    let by_rows = matrix.is_none() && chart.is_none() && (as_table || crate::visual_rows::by_rows(v));
    // visual calculations and "Show value as" read every row: never from a part of the result
    let exact = viscalc::split(v).is_some_and(|sp| sp.has_calculations())
        || v.fields.iter().any(|b| b.show_as.is_some());
    let whole_limits = PreviewLimits {
        rows_per_visual: crate::visual_rows::whole_rows(),
        top_rows: false,
        offset: 0,
        // a chart cut whole over a continuous axis (`visual_rows::Range`); visual
        // calculations and "Show value as" read every row
        reduce: !exact
            && !reduce_once_written()
            && chart.as_ref().is_some_and(|c| {
                !c.categorical && !c.items && c.waterfall.is_none() && c.multiples.is_none()
            }),
        table_rows: STORAGE_TABLE_ROWS,
        fallback_rows: defaults.data_table_rows,
        budget: Duration::from_millis(defaults.data_budget_ms),
        now,
        utc_offset: filters::utc_offset(s),
    };
    // a window evaluated on its own: the rows before it left out once the result is sorted
    let window_limits = PreviewLimits {
        rows_per_visual: rows,
        offset,
        reduce: false,
        ..whole_limits
    };
    let mut st = answers::Asker::new(s);
    let table_key = matrix
        .as_ref()
        .map(Value::to_string)
        .or_else(|| chart.as_ref().map(|c| format!("{c:?}")))
        .unwrap_or_else(|| {
            if as_table {
                "as table".into()
            } else {
                String::new()
            }
        });
    // what the whole result depends on: the data, the model, the visual, the filters under the
    // reader's state (selections, cross-filters, the effective report), the clock; and whose rows
    // it holds (`st`)
    let clock = moment::Moments::of(s).clock(s, v, clock_key(s, &whole_limits), &whole_limits);
    let whole_key = whole_key(st.data(), v, Themed::of(s).key(v), &table_key, &applied, clock);
    // (a search finds the blank by its name in the caller's language)
    let search_key = search.map(|q| format!("{}\0{q}", s.ui_language_now().blank()));
    let key = window_key(whole_key, offset, rows, search_key.as_deref());
    if let Some(d) = st.results.get(key) {
        return Value::clone(&d);
    }
    // whether the window is cut from a result kept
    let mut cut = false;
    // a window near the top of a long table with values: cut from its first rows, made alone
    let first_key = hash_of(&[b"visual-first", &whole_key.to_le_bytes()]);
    let near = search.is_none()
        && !exact
        && by_rows
        && crate::visual_rows::by_rows(v)
        && offset.saturating_add(rows) <= near_rows()
        && !of_a_source(s)
        && v.fields
            .iter()
            .any(|b| !matches!(b.field, FieldRef::Column { .. }));
    // the whole result evaluated once for the readers who ask for a window of it together
    let answer = st.results.answers.clone();
    let owner = (st.results.rows.clone(), whole_key);
    let alone = by_rows && !exact && answer.wholes().too_large(owner);
    let _turn = loop {
        if alone || st.whole(whole_key).is_some() || near && st.whole(first_key).is_some() || s.is_cancelled()
        {
            break None;
        }
        match answer.ask(&st.results.rows, whole_key) {
            answers::Ask::Mine(turn) => break Some(turn),
            answers::Ask::Running => {
                st.release();
                let until = Instant::now() + WINDOW_WAIT;
                answer.wait(&st.results.rows, whole_key, until, &|| s.is_cancelled());
            }
            // (no answer is kept under a whole result's key)
            answers::Ask::Kept(_) => break None,
        }
    };
    // the result under some limits, its rows kept apart from its data; `near`: its first rows alone, else `Near::Refused`
    let every_row = |st: &mut answers::Asker<'_>, limits: &PreviewLimits, near: bool| {
        // the Performance analyzer records it, with its detail
        let recorded = s.perf.recording();
        let (mut trace, mut every, mut told) = (None, None, Near::No);
        let t0 = Instant::now();
        let mut d = st.evaluate(None, v, &applied, |state| {
            if recorded {
                state.trace = Some(general::trace::Trace::capped(perf::MAX_REQUESTS));
            }
            // its rows as columns (a sparkline's points are joined to rows written)
            state.whole = columns::on() && sparks::split(v).is_none();
            state.near = if near { Near::Asked } else { Near::No };
            let d = compute_values(s, state, v, &applied, limits);
            state.whole = false;
            told = std::mem::take(&mut state.near);
            every = state.every.take();
            trace = state.trace.take();
            d
        });
        // as a table: the rows alone, not what the visual draws with them
        if as_table {
            if let Some(o) = d.as_object_mut() {
                o.retain(|k, _| !crate::visual_rows::NOT_OF_A_TABLE.contains(&k.as_str()));
            }
            if let Some(e) = &mut every {
                e.as_table();
            }
        }
        if recorded && told != Near::Refused {
            let elapsed = t0.elapsed();
            let detail = trace.map(|t| t.to_json(Some(elapsed)));
            perf::viewed(
                s,
                (page, crate::perf::Cause::Window),
                v,
                &applied,
                &d,
                elapsed,
                detail,
            );
        }
        (d, every, told)
    };
    let d = catch_unwind(AssertUnwindSafe(|| {
        if !(by_rows || matrix.is_some() || chart.is_some()) {
            return st.evaluate(None, v, &applied, |st| {
                compute(s, st, v, &applied, &window_limits)
            });
        }
        if near && st.whole(whole_key).is_none() {
            let held = st.whole(first_key).or_else(|| {
                let limits = PreviewLimits {
                    rows_per_visual: near_rows(),
                    ..whole_limits
                };
                let (d, every, told) = every_row(&mut st, &limits, true);
                let number = d.get(every::EVERY).and_then(Value::as_u64);
                let every = every.filter(|e| number == Some(e.number));
                let made = told == Near::Asked
                    && d.get("status").and_then(Value::as_str) == Some("ok")
                    && d.get("stopped_after_s").is_none()
                    && (number.is_none() || every.is_some())
                    && !s.is_cancelled();
                if !made {
                    return None;
                }
                answer.wholes().count();
                let held = Arc::new(Held::of(d, Cut::Rows, every));
                let owner = (st.rows(), first_key);
                answer.wholes().insert(owner, Arc::clone(&held), st.pool());
                Some(held)
            });
            // (its formats are those of its own values)
            if let Some(mut d) = held.and_then(|held| held.window(offset, rows, exact, None)) {
                st.formats(v, &applied, &window_limits, &mut d);
                return d;
            }
        }
        // a plain table's result that could not be kept: each window on its own
        if alone {
            if search.is_some() {
                return status(
                    "unsupported",
                    "the visual's result is larger than the memory kept for its windows: a search reads the values shown first only",
                );
            }
            answer.wholes().count();
            return st.evaluate(None, v, &applied, |st| {
                st.window_of = Some(whole_key);
                own_window(s, st, v, &applied, &window_limits)
            });
        }
        let held = match st.whole(whole_key) {
            Some(kept) => {
                cut = true;
                kept
            }
            None => {
                let (d, every, _) = every_row(&mut st, &whole_limits, false);
                answer.wholes().count();
                if d.get("status").and_then(Value::as_str) != Some("ok") {
                    return d;
                }
                // its rows, when its data stands for them
                let number = d.get(every::EVERY).and_then(Value::as_u64);
                let every = every.filter(|e| number == Some(e.number));
                if number.is_some() && every.is_none() {
                    return status("error", "the rows of the visual were lost");
                }
                // only a result read to its end is cut again: an error, or a result stopped at
                // its time budget, is evaluated again at the next window
                let whole = d.get("stopped_after_s").is_none() && !s.is_cancelled();
                let how = match (&matrix, &chart) {
                    (Some(table), _) => Cut::Matrix(table),
                    (None, Some(c)) => Cut::Chart(c),
                    (None, None) => Cut::Rows,
                };
                let held = Arc::new(Held::of(d, how, every));
                let pool = st.pool();
                let owner = (st.rows(), whole_key);
                cut = whole && answer.wholes().insert(owner, Arc::clone(&held), pool);
                if cut {
                    // (its first rows are among them)
                    answer.wholes().forget(&(st.rows(), first_key));
                }
                held
            }
        };
        // a search matches each first value's label, as the reader sees it
        let labels = search.map(|_| crate::visual_rows::Labels::of(s, v, &held));
        match held.window(offset, rows, exact, search.zip(labels.as_ref())) {
            // the formats of the window's own values
            Some(mut d) => {
                st.formats(v, &applied, &window_limits, &mut d);
                d
            }
            None => {
                cut = false;
                answer.wholes().count();
                st.evaluate(None, v, &applied, |st| {
                    st.window_of = Some(whole_key);
                own_window(s, st, v, &applied, &window_limits)
                })
            }
        }
    }))
    .unwrap_or_else(|_| status("error", crate::refusal::FAULT_IN_VIEW));
    // (a panic can leave them)
    if let Some(state) = st.held() {
        (state.whole, state.every, state.window_of) = (false, None, None);
        state.near = Near::No;
    }
    // (cut again from the result kept, faster than it would be kept twice; its formats are not)
    if !cut || formatted(&d) {
        st.keep(key, &d);
    }
    d
}

/// Whether the values of `d` have formats that were evaluated ([`general::formats::add`]).
fn formatted(d: &Value) -> bool {
    d.get("formats").is_some() || d.get("formats_reason").is_some()
}

/// Rows from the top of a long table within which a window is cut from its first rows, made without the others: a reader
/// who scrolls a little waits for these alone ([`visual_window`]).
const NEAR_ROWS: usize = 8_000;

/// Whether a table of the model is read live: its source answers the groups of a whole result, and the rows of its tables are not
/// read for a scroll.
fn of_a_source(s: &Session) -> bool {
    let live = |m: &SemanticModel| {
        m.tables
            .iter()
            .any(|t| crate::storage_mode::is_direct_query(m, t))
    };
    s.model.as_ref().is_some_and(live)
}

/// [`NEAR_ROWS`], fewer in some tests.
fn near_rows() -> usize {
    #[cfg(test)]
    if let Some(n) = NEAR.with(std::cell::Cell::get) {
        return n;
    }
    NEAR_ROWS
}

#[cfg(test)]
thread_local! {
    static NEAR: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Lowers [`near_rows`] on this thread (tests); `None` restores it.
#[cfg(test)]
pub(crate) fn set_near_rows(n: Option<usize>) {
    NEAR.with(|k| k.set(n));
}

/// Window `limits` of a plain table that its whole result does not give, evaluated on its own. A
/// result of more rows than the evaluators hold is read up to row
/// [`crate::visual_rows::written_rows`]: a window past it gives the rows before it, none when it
/// starts after it, and says from where and why the rest is not read (`unread`), so its reader is
/// never shown a part as the whole.
fn own_window(s: &Session, st: &mut State, v: &Visual, applied: &Applied, limits: &PreviewLimits) -> Value {
    let most = crate::visual_rows::written_rows();
    let text = |d: &Value, k: &str| d.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mark = |d: &mut Value, why: String| {
        if let Some(o) = d.as_object_mut() {
            o.insert("unread".into(), json!({"from": most, "why": why}));
        }
    };
    let mut d = compute(s, st, v, applied, limits);
    if text(&d, "status") == "ok" {
        // counted no further than the last row read
        let over = d.get("total_rows_over").and_then(Value::as_u64);
        if over.is_some_and(|n| usize::try_from(n).is_ok_and(|n| n >= most)) {
            mark(&mut d, format!("the visual has more than {most} rows"));
        }
        return d;
    }
    if text(&d, "status") != "unsupported" || limits.offset.saturating_add(limits.rows_per_visual) <= most {
        return d;
    }
    let offset = limits.offset.min(most.saturating_sub(1));
    let last = PreviewLimits {
        offset,
        rows_per_visual: limits.rows_per_visual.min(most.saturating_sub(offset)),
        ..*limits
    };
    let mut read = compute(s, st, v, applied, &last);
    if text(&read, "status") != "ok" {
        return d;
    }
    if limits.offset > offset {
        read = crate::visual_rows::without_rows(read);
    }
    mark(&mut read, text(&d, "reason"));
    read
}

/// Longest wait between two looks at a whole result another reader evaluates.
const WINDOW_WAIT: Duration = Duration::from_secs(5);

/// A matrix's `format.table` (its subtotal switches and their place, as the renderer reads them);
/// `None` for another visual.
fn matrix_table(report: &Report, v: &Visual) -> Option<Value> {
    (v.visual_type.as_deref() == Some("pivotTable")).then(|| {
        let theme = crate::theme::resolve(report);
        crate::theme::visual_format(v, theme.as_ref())
            .get("table")
            .cloned()
            .unwrap_or(Value::Null)
    })
}

/// The key of visual `v`'s whole result read for its windows ([`visual_window`]): what it depends
/// on, the data, the model, the visual (`v` at its drill level), what the theme says of its data ([`Themed`]), how it is cut (`table_key`), the
/// filters under the reader's state (selections, cross-filters, the effective report), the clock
/// (`clock`, [`clock_key`]); whose rows it holds is not in it ([`answers::Rows`]).
fn whole_key(
    (generation, model_hash): (u64, u64),
    v: &Visual,
    theme: ThemeKey,
    table_key: &str,
    applied: &Applied,
    clock: u64,
) -> u64 {
    hash_of(&[
        b"visual-whole",
        &generation.to_le_bytes(),
        &model_hash.to_le_bytes(),
        &visual_hash(v).to_le_bytes(),
        &theme,
        table_key.as_bytes(),
        &applied.hash.to_le_bytes(),
        &clock.to_le_bytes(),
        &[evaluator_key()],
    ])
}

/// The key of a window cut from the whole result under `whole_key`: its first row, its size and
/// its search.
fn window_key(whole_key: u64, offset: usize, rows: usize, search: Option<&str>) -> u64 {
    hash_of(&[
        b"visual-window",
        &whole_key.to_le_bytes(),
        &offset.to_le_bytes(),
        &rows.to_le_bytes(),
        search.unwrap_or("").as_bytes(),
        &[u8::from(search.is_some())],
    ])
}

/// The snapshot's data of matrix `v` (`v` at its drill level, under `applied`) when its result has
/// more rows than the snapshot gives and its whole result is kept for its windows (#35): its body
/// rows from the first, cut from that result as `visual.rows` cuts them ([`visual_window`]), so
/// the first screen shows the matrix's own rows and subtotals before any scroll. Kept, when its
/// values have formats to evaluate, under the key of `visual.rows`'s first window of as many rows.
fn kept_matrix_rows(
    st: &mut answers::Asker<'_>,
    report: &Report,
    (v, theme): (&Visual, ThemeKey),
    applied: &Applied,
    clock: u64,
    limits: &PreviewLimits,
) -> Option<Arc<Value>> {
    let ok = |d: &Value| d.get("status").and_then(Value::as_str) == Some("ok");
    let rows = limits.rows_per_visual;
    let table = matrix_table(report, v)?;
    let whole = whole_key(st.data(), v, theme, &table.to_string(), applied, clock);
    let key = window_key(whole, 0, rows, None);
    if let Some(d) = st.results.get(key) {
        return Some(d).filter(|d| ok(d));
    }
    let mut d = st.whole(whole)?.window(0, rows, false, None)?;
    st.formats(v, applied, limits, &mut d);
    if formatted(&d) {
        st.keep(key, &d);
    }
    ok(&d).then(|| Arc::new(d))
}

/// Tests: (whole results evaluated for windows, results kept, bytes they hold together), in the
/// session's own evaluation state.
#[cfg(test)]
pub(crate) fn window_counters(s: &Session) -> (u64, usize, usize) {
    let w = s.preview.answers.wholes();
    (w.evaluated, w.len(), w.bytes())
}

/// How long the first item of a slicer, refused for want of time or memory, is not asked again.
const ASK_AGAIN: Duration = Duration::from_secs(30);

/// A number that changes every [`ASK_AGAIN`] (in the tests, each time).
fn again() -> u64 {
    if cfg!(test) {
        return crate::next_seq();
    }
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    let since = START.once(Instant::now).elapsed();
    since.as_secs() / ASK_AGAIN.as_secs().max(1)
}

/// The first item slicer `v` of page `page` of `report` shows, in its own order, under its
/// filters (every one but its own selection): single select's automatic item
/// (`interact::effective_shown`). `None` when it shows no item or its items cannot be evaluated; `Err` says
/// why when it is for want of time or memory, as there is one then. Cached like a visual's data. `last`: the item an
/// earlier session of a window kept is the answer when there is one, or this one is noted for the next.
pub(crate) fn slicer_first_item(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
    last: Option<last::Use<'_>>,
) -> Result<Option<Value>, String> {
    let now = filters::clock(s);
    let defaults = crate::SnapshotLimits::default();
    let limits = PreviewLimits {
        rows_per_visual: defaults.data_rows_per_visual,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: STORAGE_TABLE_ROWS,
        fallback_rows: defaults.data_table_rows,
        budget: Duration::from_millis(defaults.data_budget_ms),
        now,
        utc_offset: filters::utc_offset(s),
    };
    let applied = filters::collect(report, page, v, now);
    let drilled = at_drill_level(v);
    let v = drilled.as_ref().unwrap_or(v);
    let mut st = answers::Asker::new(s);
    let lasting = last::Keys::of(s, &mut st, last, &limits);
    let last_key = lasting.as_ref().and_then(|k| {
        let first = hash_of(&[b"slicer-first-item"]);
        k.key(report, page, v, &[visual_hash(v), applied.hash, first], false)
    });
    if let Some(d) = lasting.as_ref().and_then(|k| k.give(last_key)) {
        return Ok(d.pointer("/rows/0/0").cloned());
    }
    let (generation, model_hash) = st.data();
    let clock = moment::Moments::of(s).clock(s, v, clock_key(s, &limits), &limits);
    let key = hash_of(&[
        b"slicer-first-item",
        &generation.to_le_bytes(),
        &model_hash.to_le_bytes(),
        &visual_hash(v).to_le_bytes(),
        &applied.hash.to_le_bytes(),
        &clock.to_le_bytes(),
        &[evaluator_key()],
    ]);
    let mut ask = |key: u64| {
        st.answer(key, v, &applied, |st| {
            catch_unwind(AssertUnwindSafe(|| compute_values(s, st, v, &applied, &limits)))
                .unwrap_or_else(|_| status("error", crate::refusal::FAULT_IN_VIEW))
        })
    };
    let short = |d: &Value| d.get("reason").and_then(Value::as_str).is_some_and(short_of);
    let mut d = ask(key);
    // a refusal for want of time or memory is not kept as an answer is: asked again now and then
    if short(&d) {
        d = ask(hash_of(&[b"again", &key.to_le_bytes(), &again().to_le_bytes()]));
    }
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        let why = d.get("reason").and_then(Value::as_str).unwrap_or_default();
        return if short_of(why) {
            Err(why.to_string())
        } else {
            Ok(None)
        };
    }
    let item = d.pointer("/rows/0/0").cloned();
    if let (Some(k), Some(item)) = (&lasting, &item) {
        let id = (page.name.clone(), format!("{}#first", v.name), false);
        k.answered(id, last_key, &json!({"status": "ok", "rows": [[item]]}));
    }
    Ok(item)
}

/// Which filters of visual `v` could not be read, when some could not: its figures leave them out.
pub(crate) fn unread_filters(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
) -> Option<String> {
    let ignored = plan(&filters::collect(report, page, v, filters::clock(s))).ignored;
    (!ignored.is_empty()).then(|| ignored.join("; "))
}

/// One grouped query for `visual.analyze` (`visual_analyze.rs`): a flat table of `groups` then
/// `values`, under the filters of visual `v` of page `page` of `report`, at most `rows` rows (the
/// answer's `rows`, `truncated`, or its `status` and `reason`).
pub(crate) fn grouped_rows(
    s: &Session,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
    groups: &[FieldRef],
    values: &[FieldRef],
    rows: usize,
) -> Value {
    let mut flat = v.clone();
    flat.visual_type = Some("tableEx".into());
    flat.visual_extra = Default::default();
    flat.fields = groups
        .iter()
        .chain(values)
        .map(|f| bicraft_report::FieldBinding {
            display_name: None,
            show_as: None,
            role: "Values".into(),
            field: f.clone(),
        })
        .collect();
    let now = filters::clock(s);
    let limits = PreviewLimits {
        rows_per_visual: rows,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: STORAGE_TABLE_ROWS,
        fallback_rows: crate::SnapshotLimits::default().data_table_rows,
        budget: Duration::from_secs(60),
        now,
        utc_offset: filters::utc_offset(s),
    };
    let applied = filters::collect(report, page, v, now);
    evaluated(s, &flat, &applied, &limits)
}

/// Whether what the visuals show now may be shown to the session's other callers later: never what a
/// server's model roles keep, nor values that read the language of one of its readers.
fn remembers(s: &Session) -> bool {
    crate::call_scope::served_now().is_none()
        && !(crate::call_scope::has_reader_language() && moment::by_language(s))
}

/// What cached results depend on besides the data and the visual, unless it reads the time of day
/// ([`moment`]): the reader's language when a value may read it, and in the clock the day, here and at UTC (`UTCTODAY()` changes with its own midnight), or the exact `as_of`
/// when one is set (at midnight it is not the day either), and the time from UTC (`UTCNOW()`).
fn clock_key(s: &Session, limits: &PreviewLimits) -> u64 {
    // (`USERCULTURE()`)
    let language = moment::by_language(s).then(|| (s.display_culture_now(), s.ui_language_now()));
    let (culture, tag) = match &language {
        Some((c, l)) => (c.as_deref().unwrap_or_default(), l.tag()),
        None => ("", ""),
    };
    hash_of(&[
        &every_readers_clock(s, limits).to_le_bytes(),
        culture.as_bytes(),
        tag.as_bytes(),
    ])
}

/// [`clock_key`] of what is the same for the readers of every language.
fn every_readers_clock(s: &Session, limits: &PreviewLimits) -> u64 {
    let set = s.as_of_now().is_some();
    let now = if set { limits.now } else { limits.now.floor() };
    hash_of(&[
        &[u8::from(set)],
        &now.to_bits().to_le_bytes(),
        &(limits.now - limits.utc_offset).floor().to_bits().to_le_bytes(),
        &limits.utc_offset.to_bits().to_le_bytes(),
    ])
}

/// The measure-bound properties' values (`bound_values.rs`) of every visual that has some, as
/// the `visual.data` of a field-less copy binding just those measures, keyed by (page name,
/// visual name). Visuals not reached within the budget get none. While the report is paused
/// (`pause`), a value not in the result cache is not evaluated: the visual keeps the values it
/// last showed, marked `pending`, or gets the `pending` status (a formatting change that needs
/// a query waits, as Pause visuals has it).
pub(crate) fn report_bound(
    s: &Session,
    report: &Report,
    pages: usize,
    visuals_per_page: usize,
    limits: &PreviewLimits,
    pause: Pause<'_>,
) -> HashMap<(String, String), Value> {
    let start = Instant::now();
    let until = start.checked_add(limits.budget).unwrap_or(start);
    let mut out = HashMap::new();
    let mut st = answers::Asker::new(s);
    // the values last shown are shared by every caller of the session
    let remember = remembers(s);
    let mut last = if remember {
        std::mem::take(&mut *s.preview.shown_bound())
    } else {
        HashMap::new()
    };
    let mut kept = HashMap::new();
    let (generation, model_hash) = st.data();
    let now = limits.now;
    let clock = clock_key(s, limits);
    let moments = moment::Moments::of(s);
    let shown = shown_page(report, pages);
    let lasting = last::Keys::of(s, &mut st, pause.last, limits);
    for (i, page) in report.pages.iter().take(pages).enumerate() {
        if !pause.pages.has(i, shown) {
            // (not asked for: what it last showed stays known)
            let own = |id: &&(String, String)| id.0 == page.name;
            let ids: Vec<_> = last.keys().filter(own).cloned().collect();
            kept.extend(ids.into_iter().filter_map(|id| last.remove_entry(&id)));
            continue;
        }
        if !limits.budget.is_zero() && !pause.on {
            bound_together::ask(
                s,
                &mut st,
                report,
                page,
                visuals_per_page,
                limits,
                (clock, &moments),
                until,
            );
        }
        for v in page.visuals.iter().take(visuals_per_page) {
            let bound = crate::bound_values::fields_shown(report, &page.name, v);
            if bound.is_empty() {
                continue;
            }
            let sv = crate::bound_values::synthetic(v, &bound);
            // (the measures bound, or one that filters the visual)
            let clock = moments.clock(s, &sv, moments.clock(s, v, clock, limits), limits);
            let mut applied = filters::collect(report, page, &sv, now);
            let last_key = lasting.as_ref().and_then(|k| {
                let asked = [visual_hash(&sv), visual_hash(v), applied.hash];
                k.key(report, page, v, &asked, true)
            });
            // (without time to evaluate, the categories are nobody's question)
            if !limits.budget.is_zero() && applied.items.iter().any(is_value_filter) {
                // the measure filters keep some of the visual's categories: the bound measures
                // are evaluated over those (the visual's filter context), not on the grand total
                let kept = catch_unwind(AssertUnwindSafe(|| {
                    kept_groups(s, &mut st, report, page, v, now, limits, clock)
                }));
                if let Ok(Some(c)) = kept {
                    applied.items.retain(|it| !is_value_filter(it));
                    applied.items.push(Item::Cond(c));
                }
            }
            let key = bound_key((generation, model_hash), &sv, &applied, clock);
            let id = (page.name.clone(), v.name.clone());
            let paused = pause.holds(&page.name, &v.name);
            let ask = match st.turn(key, if paused { start } else { until }) {
                Ok(d) => Ok(Value::clone(&d)),
                Err(turn) => Err(turn),
            };
            let data = match ask {
                Ok(d) => d,
                // paused: the values last shown, never an evaluation
                Err(_) if paused => {
                    let mut d = last.remove(&id).unwrap_or_else(|| {
                        status(
                            "pending",
                            "visual queries are paused: Refresh visuals evaluates the visuals once",
                        )
                    });
                    if let Some(o) = d.as_object_mut()
                        && o.get("status").and_then(Value::as_str) != Some("pending")
                    {
                        o.insert("pending".into(), json!(true));
                    }
                    d
                }
                Err(turn) if start.elapsed() < limits.budget && !s.is_cancelled() => {
                    let t0 = Instant::now();
                    let d = match catch_unwind(AssertUnwindSafe(|| {
                        let run = |state: &mut State| compute(s, state, &sv, &applied, limits);
                        st.evaluate(Some(key), &sv, &applied, run)
                    })) {
                        Ok(d) => d,
                        Err(_) => status("error", crate::refusal::FAULT_IN_VIEW),
                    };
                    if bicraft_env::timings::on() {
                        let (ty, n) = (v.visual_type.as_deref().unwrap_or("visual"), bound.len());
                        let took = t0.elapsed();
                        bicraft_env::timings::mark(&format!(
                            "page {i}: {ty}, {n} bound values in {took:.1?}"
                        ));
                    }
                    if s.is_cancelled() {
                        continue;
                    }
                    if let Some(turn) = turn {
                        turn.keep(&st.rows(), Arc::new(d.clone()));
                    }
                    d
                }
                Err(_) => {
                    if let Some(d) = lasting.as_ref().and_then(|k| k.give(last_key)) {
                        out.insert(id, d);
                    }
                    continue;
                }
            };
            if let Some(k) = &lasting {
                k.answered((page.name.clone(), v.name.clone(), true), last_key, &data);
            }
            out.insert(id, data);
        }
    }
    if remember {
        kept.extend(out.iter().map(|(id, d)| (id.clone(), d.clone())));
        *s.preview.shown_bound() = kept;
    }
    out
}

/// The key of the answer of the measures `sv` binds for its visual ([`report_bound`]); `of`: the data's and the
/// model's own.
fn bound_key(of: (u64, u64), sv: &Visual, applied: &Applied, clock: u64) -> u64 {
    hash_of(&[
        b"bound",
        &of.0.to_le_bytes(),
        &of.1.to_le_bytes(),
        &visual_hash(sv).to_le_bytes(),
        &applied.hash.to_le_bytes(),
        &clock.to_le_bytes(),
        &[evaluator_key()],
    ])
}

/// A filter on measures (a visual-level measure filter): evaluated on each of the visual's
/// categories.
fn is_value_filter(it: &Item) -> bool {
    match it {
        Item::Cond(c) => {
            let ops = c.operands();
            !ops.is_empty() && !ops.iter().any(|o| matches!(o, Operand::Col { .. }))
        }
        Item::TopN(_) => false,
    }
}

/// The categories of visual `v` its measure filters keep, as a condition on its grouping
/// columns, a hierarchy's levels read as their columns and the levels drilled out left out
/// (`None` when it groups by something else, or the rows were cut).
#[allow(clippy::too_many_arguments)]
fn kept_groups(
    s: &Session,
    st: &mut answers::Asker<'_>,
    report: &Report,
    page: &bicraft_report::Page,
    v: &Visual,
    now: f64,
    limits: &PreviewLimits,
    clock: u64,
) -> Option<Cond> {
    let own = own::bound(v);
    let v = own.as_ref().unwrap_or(v);
    let levels = s.model.as_ref().and_then(|m| normalized(m, v));
    let v = levels.as_ref().unwrap_or(v);
    let out = drilled_out(v);
    let mut cols: Vec<FieldRef> = Vec::new();
    for (i, b) in v.fields.iter().enumerate() {
        if out.get(i).copied().unwrap_or(false) {
            continue;
        }
        match &b.field {
            FieldRef::Column { .. } => {
                if !cols.iter().any(|c| same_field(c, &b.field)) {
                    cols.push(b.field.clone());
                }
            }
            FieldRef::Measure { .. } | FieldRef::Aggregation { .. } => {}
            FieldRef::Other { .. } => return None,
        }
    }
    if cols.is_empty() {
        return None;
    }
    // the groups shown, as the visual's totals are of them: those with a value, and of a matrix and of a combo with a
    // legend by their own rule (`preview_untotalled.rs`)
    let own = untotalled::across(v) || untotalled::columned(v);
    let mut at = 0..;
    let shown = |_: &&bicraft_report::FieldBinding| {
        let i = at.next().unwrap_or(usize::MAX);
        !out.get(i).copied().unwrap_or(false)
    };
    let fields = v
        .fields
        .iter()
        .filter(shown)
        .map(|b| bicraft_report::FieldBinding {
            display_name: None,
            show_as: None,
            role: if own { b.role.clone() } else { "Values".into() },
            field: b.field.clone(),
        });
    let gv = Visual {
        name: v.name.clone(),
        position: v.position,
        visual_type: if own {
            v.visual_type.clone()
        } else {
            Some("tableEx".into())
        },
        fields: fields.collect(),
        parent_group: None,
        is_hidden: false,
        filter_config: v.filter_config.clone(),
        visual_extra: Default::default(),
        extra: Default::default(),
    };
    // (of a matrix the rows are kept, with all their cells)
    let kept: Vec<(usize, FieldRef)> = {
        let of = gv.fields.iter().enumerate();
        let mut kept: Vec<(usize, FieldRef)> = Vec::new();
        for (i, b) in of.filter(|(_, b)| !(untotalled::across(v) && b.role.eq_ignore_ascii_case("Columns"))) {
            if cols.iter().any(|c| same_field(c, &b.field))
                && !kept.iter().any(|(_, c)| same_field(c, &b.field))
            {
                kept.push((i, b.field.clone()));
            }
        }
        kept
    };
    let applied = filters::collect(report, page, &gv, now);
    let (generation, model_hash) = st.data();
    let key = hash_of(&[
        b"bound-groups",
        &generation.to_le_bytes(),
        &model_hash.to_le_bytes(),
        &visual_hash(&gv).to_le_bytes(),
        &applied.hash.to_le_bytes(),
        &clock.to_le_bytes(),
        &[evaluator_key()],
    ]);
    let d = st.answer(key, &gv, &applied, |st| {
        compute_values(s, st, &gv, &applied, limits)
    });
    members(&d, kept)
}

/// The rows of `d`, all there, as a condition on the grouping columns `cols`, each at its place among those of `d`.
fn members(d: &Value, cols: Vec<(usize, FieldRef)>) -> Option<Cond> {
    if d.get("status").and_then(Value::as_str) != Some("ok")
        || d.get("truncated").and_then(Value::as_bool) != Some(false)
    {
        return None;
    }
    members_given(d.as_object()?, cols)
}

/// [`members`] of the rows that `d` gives, whether they are all there or not.
fn members_given(d: &Map<String, Value>, cols: Vec<(usize, FieldRef)>) -> Option<Cond> {
    let dates: Vec<bool> = d
        .get("columns")?
        .as_array()?
        .iter()
        .map(|c| {
            c.get("data_type")
                .and_then(Value::as_str)
                .is_some_and(|t| t.eq_ignore_ascii_case("dateTime") || t.eq_ignore_ascii_case("date"))
        })
        .collect();
    let mut met = HashSet::new();
    let mut rows = Vec::new();
    for r in d.get("rows")?.as_array()? {
        let r = r.as_array()?;
        let mut out = Vec::with_capacity(cols.len());
        // (a row of a matrix, in several of its cells)
        let of = |k: &usize| Some(r.get(*k)?.to_string());
        if !met.insert(cols.iter().map(|(k, _)| of(k)).collect::<Option<Vec<_>>>()?) {
            continue;
        }
        for (k, _) in &cols {
            let date = dates.get(*k)?;
            out.push(match r.get(*k)? {
                Value::Null => filters::Val::Null,
                Value::Bool(b) => filters::Val::Bool(*b),
                Value::Number(n) => filters::number_val(n)?,
                Value::String(t) if *date => filters::Val::Date(filters::parse_date(t)?),
                Value::String(t) => filters::Val::Text(t.clone()),
                _ => return None,
            });
        }
        rows.push(out);
    }
    let exprs = cols
        .into_iter()
        .filter_map(|(_, f)| match f {
            FieldRef::Column { table, column } => Some(Operand::Col { table, column }),
            _ => None,
        })
        .collect();
    Some(Cond::In { exprs, rows })
}

fn status(kind: &str, reason: impl Into<String>) -> Value {
    json!({"status": kind, "reason": reason.into()})
}

fn miss_json(m: Miss) -> Value {
    match m {
        Miss::Unavailable(r) => status("unavailable", r),
        Miss::Error(r) => status("error", r),
    }
}

/// Why a visual cannot be evaluated.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Fail {
    Unsupported(String),
    /// The data: none, or a failure to read it.
    Miss(Miss),
    /// The expression: DAX gives an error for these values.
    Dax(Box<DaxError>),
}

impl Fail {
    /// The reason, saying whether the evaluator or the data is what misses.
    fn told(self) -> String {
        match self {
            Fail::Unsupported(r) => format!("not supported by bicraft's DAX evaluator: {r}"),
            Fail::Miss(Miss::Unavailable(r)) => format!("{}: {r}", general::query::DATA_UNAVAILABLE),
            Fail::Miss(Miss::Error(r)) => r,
            Fail::Dax(e) => e.why,
        }
    }
}

impl From<Miss> for Fail {
    fn from(m: Miss) -> Self {
        Fail::Miss(m)
    }
}

impl From<currency::Wrong> for Fail {
    #[cold]
    fn from(w: currency::Wrong) -> Self {
        Fail::Dax(Box::new(DaxError {
            why: w.why().into(),
            cause: Some(w),
            of: None,
        }))
    }
}

impl Fail {
    #[cold]
    fn dax(why: impl Into<String>) -> Fail {
        Fail::Dax(Box::new(DaxError {
            why: why.into(),
            cause: None,
            of: None,
        }))
    }

    /// Why, in one sentence.
    fn reason(self) -> String {
        match self {
            Fail::Unsupported(r) | Fail::Miss(Miss::Unavailable(r) | Miss::Error(r)) => r,
            Fail::Dax(e) => e.told(),
        }
    }

    /// An error of DAX's in the value of `field`, unless a measure it reads is known to give it.
    fn of_field(self, field: &FieldRef, shown: Option<&str>) -> Fail {
        match self {
            Fail::Dax(e) => Fail::Dax(match field {
                FieldRef::Measure { measure, .. } => e.within(Culprit::Measure, measure),
                FieldRef::Aggregation { column, function, .. } => {
                    let label = format!("{} of {column}", agg_label(function));
                    e.within(Culprit::Value, shown.unwrap_or(&label))
                }
                _ => e,
            }),
            other => other,
        }
    }
}

/// What gives an error of DAX's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Culprit {
    Measure,
    /// An aggregated column of a visual.
    Value,
}

/// An error DAX gives when it evaluates an expression.
#[derive(Debug, Clone, PartialEq, Eq)]
struct DaxError {
    why: String,
    /// The Currency rule that fails, which the UI words in its language.
    cause: Option<currency::Wrong>,
    /// The innermost measure, or the visual's value, that gives it.
    of: Option<(Culprit, String)>,
}

impl DaxError {
    fn within(mut self: Box<Self>, source: Culprit, name: &str) -> Box<Self> {
        self.of.get_or_insert_with(|| (source, name.to_string()));
        self
    }

    /// In the words of a visual calculation's error.
    fn told(&self) -> String {
        match &self.of {
            Some((Culprit::Measure, name)) => format!("the measure [{name}] fails: {}", self.why),
            Some((Culprit::Value, name)) => format!("the value {name} fails: {}", self.why),
            None => self.why.clone(),
        }
    }

    /// The data of a visual whose query fails with this error: no value, and the error state
    /// (`data.error`) a visual calculation's error gives.
    fn json(&self) -> Value {
        let mut d = status("error", self.told());
        let mut e = json!({"kind": "value", "reason": self.told(), "why": self.why});
        if let (Some((source, name)), Some(e)) = (&self.of, e.as_object_mut()) {
            e.insert("name".into(), json!(name));
            if *source == Culprit::Measure {
                e.insert("kind".into(), json!("measure"));
            }
        }
        if let (Some(w), Some(e)) = (self.cause, e.as_object_mut()) {
            let cause = match w {
                currency::Wrong::TooLarge => "too_large",
                currency::Wrong::ByZero => "by_zero",
            };
            e.insert("cause".into(), json!(cause));
        }
        if let Some(o) = d.as_object_mut() {
            o.insert("error".into(), e);
        }
        d
    }
}

fn unsupported<T>(reason: impl Into<String>) -> Result<T, Fail> {
    Err(Fail::Unsupported(reason.into()))
}

/// Visual types whose fields are not a plain grouped query.
const UNSUPPORTED_TYPES: &[&str] = &[
    "keyDriversVisual",
    "qnaVisual",
    "scriptVisual",
    "pythonVisual",
    "aiNarratives",
];

/// What one evaluation reads besides the visual's fields.
struct Query<'q> {
    /// Column conditions and top N filters (measure conditions are applied to the rows after).
    filters: &'q [Item],
    /// Hidden fields evaluated after the visual's own (read by measure conditions and
    /// conditional formatting rules).
    extra: &'q [FieldRef],
    /// Whether measure conditions read some of them. A visual of columns alone lists what it lists without them, and shows the
    /// rows they hold for: a blank counts as 0, and the values have no say in what is listed (Desktop 2.161.851.0, G355, G778).
    conditions: bool,
}

/// An evaluated visual before ordering: one cell per field, the visual's fields then the hidden
/// ones.
struct Grid {
    /// `data.columns` (visible fields only).
    columns: Vec<Value>,
    is_group: Vec<bool>,
    /// The model (table, column) of each grouping field.
    groups: Vec<Option<(String, String)>>,
    rows: Vec<Vec<Out>>,
    /// How many rows the visual has: `rows` all of them, or its first rows only
    /// ([`Eval::top_rows`]).
    total: Total,
}

/// How many rows a visual has against the rows its [`Grid`] holds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Total {
    /// The grid holds every row.
    #[default]
    All,
    /// The grid holds the first rows of this many.
    Counted(usize),
    /// The grid holds the rows after the first `before`, of `all`.
    Window { before: usize, all: usize },
    /// The grid holds the first rows of more than this many (counting stopped there).
    Over(usize),
    /// The grid holds the first rows only: computing them stopped after this long (an export's
    /// time budget, `general::first::first_rows`).
    Stopped(Duration),
}

/// The first rows of a visual of grouping columns, each its values by grouping column, and how
/// many rows the visual has ([`Eval::top_rows`]).
type TopRows = (Vec<Vec<Out>>, Total);

/// The visual's filters, split by how they apply.
struct Plan {
    /// Column conditions and top N filters.
    items: Vec<Item>,
    /// Conditions on measures and aggregations (applied to the visual's rows).
    values: Vec<Cond>,
    /// The groups of the rows that these leave, by their key, where they are on them and not on each cell (a matrix with
    /// columns); `None`: on the visual's rows as they are.
    lines: Option<HashSet<String>>,
    ignored: Vec<String>,
}

fn operand_field(o: &Operand) -> FieldRef {
    match o {
        Operand::Col { table, column } => FieldRef::Column {
            table: table.clone(),
            column: column.clone(),
        },
        Operand::Measure { table, name } => FieldRef::Measure {
            table: table.clone(),
            measure: name.clone(),
        },
        Operand::Agg {
            table,
            column,
            function,
        } => FieldRef::Aggregation {
            table: table.clone(),
            column: column.clone(),
            function: function.clone(),
        },
    }
}

fn plan(applied: &Applied) -> Plan {
    let mut p = Plan {
        items: Vec::new(),
        values: Vec::new(),
        lines: None,
        ignored: applied.ignored.clone(),
    };
    for it in &applied.items {
        match it {
            Item::TopN(_) => p.items.push(it.clone()),
            Item::Cond(c) => {
                let ops = c.operands();
                let cols = ops.iter().filter(|o| matches!(o, Operand::Col { .. })).count();
                if cols == ops.len() {
                    p.items.push(it.clone());
                } else if cols == 0 {
                    p.values.push(c.clone());
                } else {
                    p.ignored.push("a condition mixing columns and measures".into());
                }
            }
        }
    }
    p
}

/// Adds `f` to `extra` unless the visual binds it or it is there already.
fn add_extra(v: &Visual, extra: &mut Vec<FieldRef>, f: FieldRef) {
    if !v.fields.iter().any(|b| same_field(&b.field, &f)) && !extra.iter().any(|x| same_field(x, &f)) {
        extra.push(f);
    }
}

/// The data of visual `v` under `applied`: [`compute_visual`], with what DirectQuery tables
/// it read from their sources (`preview_dq.rs`), from the aggregation tables that answer it
/// (`preview_user_aggs.rs`).
///
/// With the format of each value whose measure has a dynamic format string
/// (`preview_eval_formats.rs`).
fn compute(s: &Session, st: &mut State, v: &Visual, applied: &Applied, limits: &PreviewLimits) -> Value {
    if let Some(d) = own::over(s, st, v, applied, &mut |st, v| compute(s, st, v, applied, limits)) {
        return d;
    }
    if let Some(d) = lit::compute(s, st, v, applied, limits) {
        return d;
    }
    let told = match first_told(s, st, v, applied, limits) {
        Ok(told) => told,
        Err(d) => return d,
    };
    let applied = told.as_ref().unwrap_or(applied);
    let before = std::mem::replace(&mut st.dq_formats, true);
    let mut d = compute_values(s, st, v, applied, limits);
    // a scatter chart of more rows than an evaluation holds: its first ones, and it says so
    let refused = d.get("reason").and_then(Value::as_str).is_some_and(short_of);
    let first = match refused {
        true if scatter::asked(v).is_some() => Some(bicraft_render::crowd::USUAL),
        true if of_all::asked(v).is_some() => Some(bicraft_render::cuts::MAX_ROWS),
        true if places::kind(v).is_some() => Some(bicraft_render::crowd::USUAL),
        _ => None,
    };
    if let Some(rows_per_visual) = first {
        let first = PreviewLimits {
            rows_per_visual,
            ..*limits
        };
        let again = compute_values(s, st, v, applied, &first);
        if again.get("status").and_then(Value::as_str) == Some("ok") {
            d = again;
        }
    }
    st.dq_formats = before;
    general::formats::add(s, st, v, applied, limits, &mut d);
    d
}

/// `applied`, of a part that a click in another visual lights up, with each filter on the first N as the list of these, found
/// without what is lit; of a decomposition tree, found without the members chosen above a level, whose parts are those of the
/// first N of the whole tree; `None`: it has none. The data of a visual that says why, when they could not be found.
fn first_told(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Result<Option<Applied>, Value> {
    let tree = v.visual_type.as_deref() == Some("decompositionTreeVisual");
    let first = applied.items.iter().any(|it| matches!(it, Item::TopN(_)));
    if !first || applied.lit.is_empty() && !tree {
        return Ok(None);
    }
    let under = applied.under_first();
    let limits = PreviewLimits {
        rows_per_visual: crate::visual_rows::written_rows(),
        offset: 0,
        reduce: false,
        top_rows: false,
        ..*limits
    };
    let mut out = applied.clone();
    let whole = std::mem::take(&mut st.whole);
    for it in &mut out.items {
        let Item::TopN(t) = it else { continue };
        let column = operand_field(&Operand::Col {
            table: t.table.clone(),
            column: t.column.clone(),
        });
        let fields = [column.clone(), operand_field(&t.by)];
        let of = fields.map(|field| bicraft_report::FieldBinding {
            role: "Values".into(),
            field,
            ..Default::default()
        });
        let by_value = Visual {
            name: "bicraft_first".into(),
            visual_type: Some("tableEx".into()),
            fields: of.into(),
            ..Visual::default()
        };
        let asked = Applied {
            items: under.iter().cloned().chain([Item::TopN(t.clone())]).collect(),
            unknown: applied.unknown.clone(),
            ..Applied::default()
        };
        let d = compute_values(s, st, &by_value, &asked, &limits);
        if d.get("status").and_then(Value::as_str) != Some("ok") {
            return Err(d);
        }
        match members(&d, vec![(0, column)]) {
            Some(c) => *it = Item::Cond(c),
            None => {
                return Err(status(
                    "unsupported",
                    "a filter on the first items keeps too many",
                ));
            }
        }
    }
    st.whole = whole;
    Ok(Some(out))
}

/// [`compute`] for the current caller: over the groups a source sends of the rows their roles keep where it can
/// (`preview_rls_groups.rs`), else on the state [`PreviewCache::acquire`] gives.
fn evaluated(s: &Session, v: &Visual, applied: &Applied, limits: &PreviewLimits) -> Value {
    catch_unwind(AssertUnwindSafe(|| {
        let mut run = |st: &mut State| compute(s, st, v, applied, limits);
        rls::groups::answer(s, v, applied, &mut run).unwrap_or_else(|| run(&mut s.preview.acquire(s)))
    }))
    .unwrap_or_else(|_| status("error", crate::refusal::FAULT_IN_VIEW))
}

/// The own format of the value of row `row`, column `col` of the data `d` (`d.formats`): what its
/// measure's dynamic format string gives there, when that is not the static format.
pub(crate) fn own_format(d: &Value, row: usize, col: usize) -> Option<&str> {
    let f = d.get("formats")?;
    let of_col = f
        .get("columns")?
        .as_array()?
        .iter()
        .find(|e| e.get("c").and_then(Value::as_u64) == u64::try_from(col).ok())?;
    let i = of_col.get("rows")?.get(row)?.as_u64()?;
    f.get("texts")?.get(usize::try_from(i).ok()?)?.as_str()
}

/// [`compute`] without the values' own formats: what is read for its values only, or cut before
/// it is shown.
fn compute_values(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Value {
    if let Some(d) = own::over(s, st, v, applied, &mut |st, v| {
        compute_values(s, st, v, applied, limits)
    }) {
        return d;
    }
    ample(|| {
        if let Some(d) = user_aggs::compute(s, st, v, applied, limits) {
            return d;
        }
        dq::compute(s, st, v, applied, limits)
    })
}

/// Whether one of the filters `items` is on a column of a calculation group (a table with a
/// `calculationGroup` object).
fn filters_calc_group(s: &Session, items: &[Item]) -> bool {
    let Some(m) = s.model.as_ref() else {
        return false;
    };
    let group = |name: &str| {
        m.tables
            .iter()
            .any(|t| t.name.same_name(name) && t.extra.get("calculationGroup").is_some())
    };
    items.iter().any(|it| match it {
        Item::Cond(c) => c
            .operands()
            .into_iter()
            .any(|o| matches!(o, Operand::Col { table, .. } if group(table))),
        Item::TopN(t) => group(&t.table),
    })
}

/// [`compute_inner`], failed when a column segment could not be read meanwhile (lot 3: an answer
/// is never computed from a failed read).
fn compute_visual(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Value {
    // sparklines: the visual without them, then each one's points per row
    if let Some(sp) = sparks::split(v) {
        let mut d = compute_visual(s, st, &sp.base, applied, limits);
        let sort_by = |f: &FieldRef| sparks::sort_by_column(s.model.as_ref()?, f);
        sparks::apply(
            &sp,
            &mut d,
            &mut |sv| {
                // the points of every row of the visual, else those of its first rows
                let more = PreviewLimits {
                    rows_per_visual: limits.rows_per_visual.max(sparks::most_points()),
                    ..*limits
                };
                let d = compute_visual(s, st, sv, applied, &more);
                let refused = d.get("reason").and_then(Value::as_str).is_some_and(short_of);
                match refused && more.rows_per_visual > limits.rows_per_visual {
                    true => compute_visual(s, st, sv, applied, limits),
                    false => d,
                }
            },
            &sort_by,
            TextOrder::for_culture(s.model.as_ref().and_then(|m| m.culture.as_deref())),
        );
        sparks::apply_formats(v, &mut d);
        // Desktop 2.160.1233.0 shows the whole visual in error when a selected calculation
        // item applies to sparklines as a whole (docs/formats/sparklines.md)
        if let Some(name) = sparks::whole_sparkline(&sp)
            && filters_calc_group(s, &applied.items)
            && let Some(o) = d.as_object_mut()
        {
            o.insert(
                "error".into(),
                json!({"kind": "sparkline_calculation_group", "name": name,
                    "reason": format!("a calculation group is filtered and applies to the sparkline {name} as a whole; set it to apply to each point")}),
            );
        }
        return d;
    }
    let mut d = compute_checked(s, st, v, applied, limits);
    // Format pane › General › Data format: the visual's own format strings
    sparks::apply_formats(v, &mut d);
    d
}

/// [`compute`] of a visual without sparklines.
///
/// Refused because others held the memory, it is asked again in its turn ([`State::served_first`]).
fn compute_checked(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Value {
    let until = Instant::now().checked_add(limits.budget);
    bicraft_mem::met_others();
    let d = compute_once(s, st, v, applied, limits);
    let why = d.get("reason").and_then(Value::as_str);
    if !why.is_some_and(wants_room) {
        return d;
    }
    match st.served_first(s, until) {
        Some(_turn) => compute_once(s, st, v, applied, limits),
        None => d,
    }
}

/// Whether an evaluation refused for the reason `why` wanted time, memory or work: asked with more of it, it has an
/// answer.
fn short_of(why: &str) -> bool {
    general::timed_out(why)
        || wants_room(why)
        || why.contains("memory")
        || why.ends_with(general::WORK_CAP)
        || why.ends_with(general::CANDIDATES_CAP)
}

/// What an evaluation was short of that another may have.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Short {
    Memory,
    Time,
}

/// What a visual's answer `d`, or a part it lacks, was refused for want of, where asking again may give it.
pub(crate) fn short_for_now(d: &Value) -> Option<Short> {
    let parts = d.get(said::CUT_SHORT).and_then(Value::as_array);
    let parts = parts.into_iter().flatten().map(|l| l.get("why"));
    let whys = std::iter::once(d.get("reason")).chain(parts);
    let mut short = None;
    for why in whys.flatten().filter_map(Value::as_str) {
        if why.contains(general::TIME_CAP) {
            return Some(Short::Time);
        }
        if wants_room(why) {
            short = Some(Short::Memory);
        }
    }
    short
}

/// Whether `why`, the error of an evaluation, may be that others held the memory it wanted.
fn wants_room(why: &str) -> bool {
    bicraft_mem::Refused::is_said_in(why) || why.contains(general::NO_ROOM)
}

/// Whether what `m` refuses was short of memory or time, which the same may not be another time: it is not kept.
fn may_pass(m: &Miss) -> bool {
    let (Miss::Unavailable(why) | Miss::Error(why)) = m;
    wants_room(why) || no_values::is_of_memory(why) || why.contains(general::TIME_CAP)
}

fn compute_once(s: &Session, st: &mut State, v: &Visual, applied: &Applied, limits: &PreviewLimits) -> Value {
    let failures = st.failures();
    st.settle_later();
    let settling = store::Settling::begin();
    // visual calculations and hidden fields: the visual without its calculations, then them
    let split = viscalc::split(v);
    let mut d = match &split {
        Some(sp) => compute_inner(s, st, &sp.base, applied, limits, Some(sp)),
        None => compute_inner(s, st, v, applied, limits, None),
    };
    st.level_values = general::level_values::LevelValues::default();
    // the analysis lines of values made after the evaluation
    let every = st.every.take();
    if split.as_ref().is_some_and(viscalc::Split::has_calculations)
        || v.fields.iter().any(|b| b.show_as.is_some())
    {
        let rows = every.as_ref().map(|e| &e.main.rows);
        analytics::add_changed(&mut d, v, (s.model.as_ref(), &st.axis_ends), rows);
    }
    st.every = every.filter(|_| d.get(every::EVERY).is_some());
    drop(settling);
    let settled = st.settled();
    if let Some(e) = settled.err().or(st.unread(failures)) {
        st.every = None;
        return status("error", &e);
    }
    st.note_facts(s);
    d
}

/// The error of an answer during which a column segment could not be read.
pub(crate) const SEGMENT_READ_FAILED: &str =
    "a column segment could not be read from the backup's temporary file: no answer is given from it";

/// [`compute_data`], with the names of the values past what a Currency holds, when some are: `past_currency`, and
/// what to say of them in `warnings`, and with what the answer lacks ([`said`]).
fn compute_inner(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
    calcs: Option<&viscalc::Split>,
) -> Value {
    st.past_currency.clear();
    st.not_numbers.clear();
    st.lacks.clear();
    let mut d = compute_data(s, st, v, applied, limits, calcs);
    let past = std::mem::take(&mut st.past_currency);
    let lacks = std::mem::take(&mut st.lacks);
    if let Some(o) = d.as_object_mut()
        && o.get("status").and_then(Value::as_str) == Some("ok")
    {
        for (what, why) in &lacks {
            said::put(o, *what, why);
        }
    }
    if !past.is_empty()
        && let Some(o) = d.as_object_mut()
        && o.get("status").and_then(Value::as_str) == Some("ok")
    {
        let said = currency::past_warnings(past.iter().map(String::as_str));
        o.insert("warnings".into(), json!(said));
        o.insert(PAST_CURRENCY.into(), json!(past));
    }
    d
}

/// The key of a visual's data, and of a query's result, that names the values past what a Currency holds.
pub(crate) const PAST_CURRENCY: &str = "past_currency";

impl State {
    /// Says that the value `name` of the visual being evaluated is past what a Currency holds.
    fn note_past(&mut self, name: &str) {
        if !self.past_currency.iter().any(|n| n == name) {
            self.past_currency.push(name.to_string());
        }
    }

    /// Says that the value at place `i` of the visual being evaluated is NaN on some row.
    fn note_nan(&mut self, i: usize) {
        if !self.not_numbers.contains(&i) {
            self.not_numbers.push(i);
        }
    }

    /// [`State::note_past`] of the values of `row` that are, whose `columns` name them.
    fn note_past_row(&mut self, row: &[Out], columns: &[Value]) {
        for (o, c) in row.iter().zip(columns) {
            if matches!(o, Out::Large(_)) {
                self.note_past(c.get("name").and_then(Value::as_str).unwrap_or_default());
            }
        }
    }
}

fn compute_data(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
    calcs: Option<&viscalc::Split>,
) -> Value {
    let over = st.dq_model.clone();
    let whole = std::mem::take(&mut st.whole);
    let Some(model) = over.as_deref().or(s.model.as_ref()) else {
        return status("unavailable", "the session has no model");
    };
    // (the rows the roles keep are not known: what reads no table, such as a list of calculation items, neither)
    if let Some(why) = st.security.as_ref().and_then(|roles| roles.failed()) {
        let failed = status("error", why);
        return match rls::short_of_memory(why) {
            true => failed,
            false => no_values::of_roles(failed),
        };
    }
    if let Some(why) = &applied.unknown {
        return status("unsupported", why);
    }
    if let Some(t) = v.visual_type.as_deref()
        && UNSUPPORTED_TYPES.contains(&t)
    {
        return status("unsupported", format!("visual type `{t}` is not previewed"));
    }
    // a window past the first rows (`visual.rows`): visual calculations and "Show value as" read
    // the rows before it, which a window leaves out
    if limits.offset > 0
        && (calcs.is_some_and(viscalc::Split::has_calculations)
            || v.fields.iter().any(|b| b.show_as.is_some()))
    {
        return status(
            "unsupported",
            "the rows of a visual with visual calculations or \"Show value as\" are read from the first row only",
        );
    }
    // a field parameter's binding becomes the fields its slicer chooses
    let expanded = field_params::expand(model, v, applied);
    let (v, applied) = match &expanded {
        Some((v, a)) => (v, a),
        None => (v, applied),
    };
    let normal = normalized(model, v);
    let v = normal.as_ref().unwrap_or(v);
    let plan = plan(applied);
    // the first rows only when nothing after the grid needs the others: measure filters,
    // items with no data, "Show value as" and visual calculations read every row
    let query = v.visual_extra.get("query");
    let every_row = PreviewLimits {
        top_rows: false,
        ..*limits
    };
    let limits = if limits.top_rows
        && (!plan.values.is_empty()
            || calcs.is_some()
            || axis_order::applies(v)
            || v.fields
                .iter()
                .any(|b| b.show_as.is_some() || bicraft_report::query::show_all(query, &b.role)))
    {
        &every_row
    } else {
        limits
    };
    let mut ctx = Ctx { s, st, model, limits };
    if v.visual_type.as_deref() == Some("decompositionTreeVisual") {
        let notes = plan.ignored.clone();
        return decomp::compute(&mut ctx, v, &plan, notes);
    }
    // the measure filters as the groups they keep, where these are not told by the rows of the visual
    // (under what a click lights up, as they are without it)
    let unlit = (!applied.lit.is_empty() && !plan.values.is_empty()).then(|| self::plan(&applied.unlit()));
    let by_groups = match &unlit {
        Some(unlit) => untotalled::by_groups_unlit(&mut ctx, v, unlit, &plan),
        None => untotalled::by_groups(&mut ctx, v, &plan),
    };
    let plan = match by_groups {
        Ok(Some(by_groups)) => by_groups,
        Ok(None) => plan,
        Err(f) => return failed(f),
    };
    ctx.st.axis_ends = analytics::ends(&mut ctx, v, &plan.items);
    let rules = format::Rules::of(v, Some(model));
    if let Some(why) = rules.left_out() {
        ctx.st.note_lack(said::Lacks::Formatting, why);
    }
    // those that read or format a visual calculation dress the rows once it is evaluated
    let calculated_rules = calcs
        .filter(|sp| sp.has_calculations())
        .map(|sp| format::Rules::of(&sp.full, Some(model)).of_calculations())
        .filter(|r| !r.is_empty());
    let mut extra: Vec<FieldRef> = Vec::new();
    for c in &plan.values {
        for o in c.operands() {
            add_extra(v, &mut extra, operand_field(o));
        }
    }
    let filtering = extra.len();
    for f in rules
        .fields()
        .chain(calculated_rules.iter().flat_map(format::Rules::fields))
    {
        if !matches!(f, FieldRef::Column { .. }) && !viscalc::is_stand_in(f) {
            add_extra(v, &mut extra, f.clone());
        }
    }
    // error bars: their bounds, evaluated per data point beside the series
    let bars = crate::visual_extras::error_bars(v);
    for b in &bars {
        for f in b.upper.iter().chain(&b.lower) {
            add_extra(v, &mut extra, f.clone());
        }
    }
    // every row kept: for its windows, or read by visual calculations
    let estimated = crate::visual_extras::anomaly_detection(v).is_some()
        || crate::visual_extras::forecast_spec(v).is_some();
    let calculated = calcs.is_some_and(viscalc::Split::has_calculations);
    // (a scatter chart is made from every row)
    let named = places::kind(v).filter(|_| ctx.limits.rows_per_visual > places::MOST);
    let points = scatter::asked(v).is_some_and(|a| ctx.limits.rows_per_visual > a.shown)
        || named.is_some()
        || (ctx.limits.rows_per_visual > bicraft_render::cuts::MAX_ROWS && of_all::asked(v).is_some());
    let full_v = calcs.map_or(v, |sp| &sp.full);
    let later =
        scatter::asked(full_v).is_some() && (calculated || v.fields.iter().any(|b| b.show_as.is_some()));
    ctx.st.scatter_later = later;
    let keep = match (whole && !estimated && !is_gantt(v), calculated || points) {
        (true, _) => Keep::Only,
        (false, true) => Keep::Also,
        (false, false) => Keep::First,
    };
    // by the evaluators themselves, when nothing changes the rows after them
    let show_all = v
        .fields
        .iter()
        .any(|b| bicraft_report::query::show_all(query, &b.role));
    let direct = keep != Keep::First
        && !estimated
        && !show_all
        && plan.values.is_empty()
        && !axis_order::applies(v)
        && !slicer_items::may_add(&ctx, v);
    // or only the first rows of a table when it has many
    let first_shown = keep == Keep::First && ctx.limits.offset == 0 && !ctx.limits.top_rows;
    // the storage engine (general evaluator), else the row-by-row fast path ([`grid`]); a table's
    // first rows when it has more than both hold ([`first_rows`])
    let table = crate::visual_rows::by_rows(v);
    let run = |ctx: &mut Ctx<'_>, q: &Query<'_>, reader: Option<&str>| {
        let table = table && reader.is_none();
        ctx.st.as_columns = match table && first_shown && q.extra.is_empty() {
            true => columns::AsColumns::wanted_if_many(),
            false => columns::AsColumns::wanted(direct),
        };
        match table {
            _ if ctx.st.near != Near::No => near_alone(ctx, v, q, table),
            true => first_rows(ctx, v, q),
            false => grid(ctx, v, q),
        }
    };
    // the conditions that could not be read: the badge
    let notes = plan.ignored.clone();
    let full = Query {
        filters: &plan.items,
        extra: &extra,
        conditions: !plan.values.is_empty(),
    };
    let mut used_extra: &[FieldRef] = &extra;
    // why the conditional formatting rules that read measures were left out
    let mut unformatted: Option<String> = None;
    // a chart's whole range over a continuous axis: its points are chosen from the rows evaluated below, held as
    // columns; what reads every row after the evaluation keeps them all
    let row_reader = if !plan.values.is_empty() {
        Some("a measure filter reads every row")
    } else if rules.reads_rows() {
        Some("conditional formatting reads every row")
    } else if !bars.is_empty() {
        Some("error bars read every row")
    } else if crate::visual_extras::anomaly_detection(v).is_some() {
        Some("anomaly detection reads every row")
    } else if crate::visual_extras::forecast_spec(v).is_some() {
        Some("a forecast reads every row")
    } else if calcs.is_some() || v.fields.iter().any(|b| b.show_as.is_some()) {
        Some("visual calculations and \"Show value as\" read every row")
    } else if show_all {
        Some("the items with no data are listed")
    } else if axis_order::applies(v) {
        Some("the members of the axis are sorted by their whole value")
    } else if wider::is_cut(v) {
        Some("the rows without a column are left out")
    } else {
        None
    };
    if plan.values.is_empty() && is_matrix(v) {
        ctx.st.level_values = general::level_values::LevelValues::of(matrix::kept_by_level(v));
    }
    let mut result = run(&mut ctx, &full, row_reader);
    // a stop at the time cap is reported, and what a filter makes too large or cannot apply: the visual says
    // why, never the figures of another question (G1109). Without what only dresses the rows (conditional
    // formatting, error bars) they are the visual's
    if let Err(Fail::Unsupported(r)) = &result
        && extra.len() > filtering
        && !general::timed_out(r)
        && r != crate::CANCELLED
    {
        let r = r.clone();
        let filters_alone = extra.get(..filtering).unwrap_or_default();
        let q = Query {
            extra: filters_alone,
            ..full
        };
        result = run(&mut ctx, &q, row_reader);
        if result.is_ok() {
            used_extra = filters_alone;
            if rules.fields().any(|f| !matches!(f, FieldRef::Column { .. })) {
                unformatted = Some(r);
            }
        }
    }
    match result {
        Ok(mut grid) => {
            let grouped = grid.is_group.iter().any(|g| *g);
            let is_group = grid.is_group.clone();
            let calculated_roles = calcs.map(viscalc::Split::calculated_roles).unwrap_or_default();
            let left = match ctx.st.lit || !applied.lit.is_empty() {
                true => HashSet::new(),
                false => wider::without_columns(&mut ctx, v, &mut grid, &calculated_roles),
            };
            // "Show items with no data": the show-all roles' categories without values
            if let Err(r) = show::add_items_with_no_data(&mut ctx, v, &mut grid, &plan.items) {
                ctx.st.note_lack(Lacks::Items, r);
            }
            let mut no_blank_item = None;
            if used_extra.is_empty()
                && let Err(r) = slicer_items::add_blank_member(&mut ctx, v, &mut grid, &plan.items)
            {
                ctx.st.note_lack(Lacks::Items, r.as_str());
                no_blank_item = Some(r);
            }
            let skip = ctx.limits.offset;
            let made = finish_data(
                &mut ctx, v, grid, used_extra, &plan, &rules, notes, &bars, keep, skip,
            );
            let (mut d, main) = match made {
                Ok(made) => made,
                Err(f) => return failed(f),
            };
            // the totals that are not computed, and whether the rows given may be some of them only
            let mut untotalled: Vec<untotalled::Level> = Vec::new();
            let in_part = whole || skip > 0;
            // the totals are those of the groups that the measure filters keep
            let of_kept = match ctx.st.kept_groups.take() {
                _ if plan.values.is_empty() || !grouped => Ok(plan.items.clone()),
                Some(kept) => untotalled::filtered(&mut ctx, &plan.items, kept),
                None => unsupported(untotalled::MANY_KEPT),
            };
            let (total_filters, refused) = match of_kept {
                Ok(f) => (f, None),
                Err(Fail::Dax(e)) => return e.json(),
                Err(f) => (Vec::new(), Some(f)),
            };
            // (of a table whose first rows are shown, only those are held)
            let mut every = main.filter(|_| keep != Keep::First).map(|main| every::Every {
                number: crate::next_seq(),
                main,
                levels: Vec::new(),
            });
            let mut parts = None;
            // (every row, where they are kept apart from the data)
            let total = d.get("total_rows").and_then(Value::as_u64);
            let held = every.as_ref().map(|e| &e.main.rows).filter(|rows| {
                skip == 0 && total.is_some_and(|n| usize::try_from(n).is_ok_and(|n| n == rows.len()))
            });
            if let Some(o) = d.as_object_mut() {
                if let Some(r) = unformatted {
                    o.insert("formatting_ignored_reason".into(), json!(r));
                }
                if let Some(r) = no_blank_item {
                    o.insert("blank_item_reason".into(), json!(r));
                }
                // the whole-visual conditional formats (title, background, border): their
                // fields in the visual's filter context, without its grouping: that of its total
                let vf = rules.visual_fields();
                if !vf.is_empty() {
                    let made = match &refused {
                        None => general::values_in(&mut ctx, &vf, &total_filters),
                        Some(f) => Err(f.clone()),
                    };
                    match made {
                        Ok(vals) => {
                            let at = |f: &FieldRef| {
                                vf.iter().position(|x| x == f).and_then(|i| vals.get(i).cloned())
                            };
                            let styles = rules.visual_styles(&at);
                            if !styles.is_empty() {
                                o.insert("visual_styles".into(), Value::Object(styles));
                            }
                        }
                        Err(f) => {
                            let why = f.reason();
                            ctx.st.note_lack(Lacks::Formatting, why.as_str());
                            o.insert("visual_styles_reason".into(), json!(why));
                        }
                    }
                }
                // a table's total row: its values in the grand-total filter context (Desktop
                // evaluates them, it does not add the rows up)
                if grouped && v.visual_type.as_deref() == Some("tableEx") {
                    let made = match &refused {
                        None => general::totals(&mut ctx, v, &total_filters),
                        Some(f) => Err(f.clone()),
                    };
                    match made {
                        Ok(t) => {
                            let columns = o.get("columns").and_then(Value::as_array);
                            ctx.st.note_past_row(&t, columns.map_or(&[], Vec::as_slice));
                            o.insert("totals".into(), Value::Array(t.iter().map(out_json).collect()));
                        }
                        // (the total is a row of the visual's query: its error is the visual's)
                        Err(Fail::Dax(e)) if totals_shown(&ctx, v).0 => return e.json(),
                        Err(f) => {
                            let why = f.reason();
                            untotalled = vec![(0, 0)];
                            let missing =
                                untotalled::mark(&mut ctx, v, &is_group, o, &untotalled, (in_part, held));
                            if missing && totals_shown(&ctx, v).0 {
                                ctx.st.note_lack(Lacks::Totals, why.as_str());
                            }
                            o.insert("totals_reason".into(), json!(why));
                        }
                    }
                }
                // a matrix's subtotals and grand totals, evaluated per level like Desktop's
                if grouped && is_matrix(v) {
                    let columns = o.get("columns").and_then(Value::as_array).cloned();
                    let columns = columns.unwrap_or_default();
                    o.extend(matrix::hierarchy_keys(v, &is_group));
                    let made = match &refused {
                        None => matrix::levels(&mut ctx, v, (&is_group, &columns), &total_filters, keep),
                        Some(f) => Ok(matrix::Levels::none(&ctx, v, &is_group, &f.clone().reason())),
                    };
                    match made {
                        Ok(l) => {
                            // (where nothing was computed there is no list)
                            if !l.data.is_empty() || l.why.is_none() {
                                o.insert("subtotals".into(), Value::Array(l.data));
                            }
                            parts = Some(l.parts);
                            if let Some((why, shown)) = l.why {
                                untotalled = l.missing;
                                let missing =
                                    untotalled::mark(&mut ctx, v, &is_group, o, &untotalled, (in_part, held));
                                if missing && shown {
                                    ctx.st.note_lack(Lacks::Totals, why.as_str());
                                }
                                o.insert("subtotals_reason".into(), json!(why));
                            }
                        }
                        Err(Fail::Dax(e)) => return e.json(),
                        Err(f) => return status("unsupported", f.reason()),
                    }
                    let rows = every.as_ref().map(|e| &e.main.rows);
                    matrix::respell_expansion(o, rows, &crate::datasrc::relationship_keys(ctx.model));
                }
                // a Gantt's category rows: its Columns in each category's filter context
                if grouped && v.visual_type.as_deref() == Some("ganttChart") {
                    let made = match &refused {
                        None => matrix::gantt_levels(&mut ctx, v, &is_group, &total_filters),
                        Some(f) => Err(f.clone()),
                    };
                    match made {
                        Ok(l) => {
                            o.insert("subtotals".into(), l);
                        }
                        Err(Fail::Dax(e)) => return e.json(),
                        Err(f) => {
                            let why = f.reason();
                            let n = matrix::group_fields(v, &is_group, "Category").len();
                            let levels: Vec<_> = (1..=n).map(|k| (k, 0)).collect();
                            // (its categories never add their tasks up)
                            if untotalled::mark(&mut ctx, v, &is_group, o, &levels, (true, None)) {
                                ctx.st.note_lack(Lacks::Totals, why.as_str());
                            }
                            o.insert("subtotals_reason".into(), json!(why));
                        }
                    }
                }
                // what a chart draws without its legend, its slices or its breakdown, where its rows do
                // not add up to it
                let part = skip > 0 || !left.is_empty();
                if grouped
                    && let Some(w) = wider::of(&ctx, v, &is_group, &calculated_roles)
                    && !(calculated_roles.is_empty() && w.adds_up(&mut ctx, v, &bars, o, part))
                {
                    let made = match &refused {
                        None => {
                            let filters = (is_group.as_slice(), total_filters.as_slice());
                            w.level(&mut ctx, v, filters, &bars, o, (whole, &left))
                        }
                        Some(f) => Err(f.clone()),
                    };
                    match made {
                        Ok(l) => {
                            o.insert("subtotals".into(), json!([l]));
                        }
                        Err(Fail::Dax(e)) => return e.json(),
                        // (every step of a waterfall starts from a column)
                        Err(f) if w.is_all_drawn(v) => return failed(f),
                        Err(f) => {
                            let why = f.reason();
                            untotalled = vec![(w.rows(v), 0)];
                            if untotalled::mark(&mut ctx, v, &is_group, o, &untotalled, (true, None)) {
                                ctx.st.note_lack(Lacks::Totals, why.as_str());
                            }
                            o.insert("subtotals_reason".into(), json!(why));
                        }
                    }
                }
            }
            // the groups past those given, as one part of the whole
            if grouped
                && refused.is_none()
                && !in_part
                && calcs.is_none()
                && let Some(o) = d.as_object_mut()
            {
                match rest::put(&mut ctx, v, &is_group, &total_filters, o) {
                    Ok(()) => {}
                    Err(Fail::Dax(e)) => return e.json(),
                    // (it says that it has the first rows only)
                    Err(f) => {
                        o.insert("rest_reason".into(), json!(f.reason()));
                    }
                }
            }
            if let (Some(e), Some(parts)) = (&mut every, parts) {
                e.levels = parts;
            }
            // whether the rows of a visual of BIcraft's add up, as some of them add their rows
            if grouped
                && refused.is_none()
                && !in_part
                && let Some(o) = d.as_object_mut()
            {
                sums::mark(&mut ctx, v, &is_group, &total_filters, o);
            }
            // "Show value as": percentages of the totals, in the rows, total and subtotals
            if v.fields.iter().any(|b| b.show_as.is_some()) {
                let made = match &refused {
                    None => {
                        let (d, every) = (&mut d, every.as_mut());
                        show::apply_show_value_as(&mut ctx, v, &is_group, &total_filters, d, every)
                    }
                    Some(f) => Err(f.clone()),
                };
                match made {
                    Ok(()) => {}
                    Err(Fail::Dax(e)) => return e.json(),
                    Err(f) => {
                        let why = f.reason();
                        ctx.st.note_lack(Lacks::Shares, why.as_str());
                        if let Some(o) = d.as_object_mut() {
                            o.insert("show_as_reason".into(), json!(why));
                        }
                    }
                }
            }
            // visual calculations over the visual matrix; hidden fields flagged
            let held = every.as_ref().map(|e| e.main.rows.len());
            let all = d.get("total_rows").and_then(Value::as_u64);
            if calculated
                && let (Some(held), Some(all)) = (held, all)
                && usize::try_from(all).is_ok_and(|all| all > held)
            {
                return status(
                    "unsupported",
                    format!("the visual has more than {held} rows: its visual calculations read every one"),
                );
            }
            if let Some(sp) = calcs {
                let filters = match &refused {
                    None => Ok(total_filters.as_slice()),
                    Some(f) => Err(f.clone().reason()),
                };
                let moved = viscalc::apply(&mut ctx, v, sp, &is_group, filters, &mut d, every.as_mut());
                untotalled::mark_calculations(&mut d, &untotalled);
                if let Some(e) = &mut every
                    && (moved || calculated_rules.is_some())
                {
                    dress_calculated(&mut e.main, calculated_rules.as_ref(), sp, used_extra, &mut d);
                }
            }
            if keep == Keep::Also
                && later
                && let Some(e) = &mut every
                && let Err(why) = scatter::chosen_later(ctx.st, full_v, &mut e.main, &mut d)
            {
                return status("unsupported", why);
            }
            if keep == Keep::Only
                && let (Some(e), Some(o)) = (&every, d.as_object_mut())
            {
                o.insert(every::EVERY.into(), json!(e.number));
            }
            ctx.st.every = every;
            d
        }
        Err(f) => failed(said::everywhere(&mut ctx, v, &plan.items, f)),
    }
}

/// The data of a visual one of whose questions fails: why, and no figure.
fn failed(f: Fail) -> Value {
    match f {
        Fail::Unsupported(r) => status("unsupported", r),
        Fail::Miss(m) => miss_json(m),
        Fail::Dax(e) => e.json(),
    }
}

/// Whether visual `v` shows its row totals and its column totals.
fn totals_shown(ctx: &Ctx<'_>, v: &Visual) -> (bool, bool) {
    let theme = ctx.s.report.as_ref().and_then(crate::theme::resolve);
    crate::theme::totals_shown(v, theme.as_ref())
}

/// Writes the first rows of `d` again, those of `part` in their order, dressed with the `rules` that
/// read or format the visual calculations of `sp` too; `extra`: the hidden fields evaluated.
fn dress_calculated(
    part: &mut every::Part,
    rules: Option<&format::Rules>,
    sp: &viscalc::Split,
    extra: &[FieldRef],
    d: &mut Value,
) {
    let fields = &sp.full.fields;
    let hidden_from = sp.base.fields.len();
    let at = |rows: &columns::ColumnRows, f: &FieldRef, k: usize| {
        let shown = fields.iter().enumerate().filter(|(_, b)| same_field(&b.field, f));
        match shown.map(|(i, _)| i).nth(k) {
            Some(i) => rows.field(i),
            None => extra
                .iter()
                .position(|x| same_field(x, f))
                .map(|i| hidden_from.saturating_add(i)),
        }
    };
    if let Some(rules) = rules {
        part.dress_too(rules, &at);
    }
    let Some(o) = d.as_object_mut() else { return };
    // what dressed the rows in their order before
    for key in every::DRESSED {
        o.remove(key);
    }
    let written = o.get("rows").and_then(Value::as_array).map_or(0, Vec::len);
    let (rows, dressed) = part.window(&(0..written.min(part.rows.len())).collect::<Vec<_>>());
    o.insert("rows".into(), rows);
    dressed.put(o);
    if !o.contains_key("gradient_legend")
        && let Some(g) = rules.and_then(|r| r.gradient_legend(&part.rows, &|f, k| at(&part.rows, f, k)))
    {
        o.insert("gradient_legend".into(), g);
    }
}

// ---------------------------------------------------------------------------------------------
// table access
// ---------------------------------------------------------------------------------------------

struct Ctx<'a> {
    s: &'a Session,
    st: &'a mut State,
    model: &'a SemanticModel,
    limits: &'a PreviewLimits,
}

impl<'a> Ctx<'a> {
    /// The data column `column` of a table never saved nor held yet, and what tells its rows from others; `None` when the
    /// table is held, or read from elsewhere.
    fn unsaved_column(
        &mut self,
        table: &str,
        column: &str,
    ) -> Option<(&'a bicraft_model::Table, &'a bicraft_model::Column, u64)> {
        let model = self.model;
        let t = model_table(model, table)?;
        let c = t.columns.iter().find(|c| c.name.same_name(column))?;
        if c.expression.is_some() || self.stored(table).ok()?.is_some() || self.kept(table).is_some() {
            return None;
        }
        if crate::storage_mode::is_direct_query(model, t)
            || self.dual_from_source(t)
            || self.s.read_rows.fetched.has(model, t)
        {
            return None;
        }
        let fingerprint = literal_key(t);
        let lower = t.name.to_lowercase();
        if self
            .st
            .literal
            .get(&lower)
            .is_some_and(|(k, _)| *k == fingerprint)
        {
            return None;
        }
        Some((t, c, fingerprint))
    }

    /// The model calculated tables and columns are computed from: the session's, not the copy of it
    /// where a query's `DEFINE MEASURE` gives a measure another expression, as they are kept for
    /// every query. An evaluation over tables of its own (`State::dq_model`) keeps nothing.
    fn calculated_model(&self) -> &'a SemanticModel {
        let s: &'a Session = self.s;
        match &s.model {
            Some(m) if self.st.dq_model.is_none() || self.st.dq_measures => m,
            _ => self.model,
        }
    }
}

impl Ctx<'_> {
    /// What is evaluated reads the day, or the time of day (`moment`): so does what is computed of it in the session.
    fn note_clock(&self, moment: bool) {
        if self.st.defining > 0 {
            let at = moment::At {
                now: self.limits.now,
                utc_offset: self.limits.utc_offset,
                set: self.st.at.set,
            };
            self.st.read_clock.note(at, moment);
        }
    }

    /// The order of texts in the model's language.
    fn text_order(&self) -> TextOrder {
        TextOrder::for_culture(self.model.culture.as_deref())
    }

    /// The opened backup, if the source has one (opened on first use).
    fn store(&mut self) -> Result<Option<Arc<VertipaqStore>>, Miss> {
        if self.st.store.is_none()
            && let Some(opened) = self.st.opened.clone()
        {
            self.st.store = Some(Ok(self.viewed(opened)));
            self.st.follow_names(self.s);
        }
        if self.st.store.is_none() {
            self.st.weigh(None);
            let memory = &self.st.memory;
            let pool = memory.pool();
            let mut spills = memory.spills(None);
            let opened = match &self.s.source {
                Some(Source::Package { package, .. }) => package.get(bicraft_pbix::DATA_MODEL).map(|p| {
                    let held = may_hold(p);
                    spills &= held;
                    match self.st.seeded.take() {
                        Some((id, Seed::Backup(abf))) if id == part_identity(p) => {
                            VertipaqStore::from_backup(abf, MAX_BACKUP_BYTES)
                        }
                        Some((id, Seed::Store(store))) if id == part_identity(p) => Ok(store),
                        // a large part written since: kept compressed, as `file.open` keeps it
                        _ if !spills && let Some((store, _)) = open_ranged(p, Some(&self.s.kept_home())) => {
                            Ok(store)
                        }
                        // under a memory budget: decompressed as a stream to a temporary file,
                        // the part read from the package file when it was left there
                        _ if !held => Err(format!(
                            "the {}-byte DataModel is too large to be decompressed whole, and is not written in \
                             blocks that can be read one by one",
                            p.len()
                        )),
                        _ if self.st.memory.spills(Some(p.len())) => {
                            spills = true;
                            let mut open = || {
                                p.reader()
                                    .map(|r| Box::new(r) as Box<dyn std::io::Read + Send + '_>)
                                    .map_err(|e| e.to_string())
                            };
                            VertipaqStore::open_streamed_in(
                                &mut open,
                                &memory::spill_dir(),
                                MAX_BACKUP_BYTES,
                                pool,
                            )
                            .map(|(store, _)| store)
                        }
                        _ => p
                            .bytes()
                            .map_err(|e| e.to_string())
                            .and_then(|b| VertipaqStore::open(&b, MAX_BACKUP_BYTES)),
                    }
                }),
                Some(Source::Project { .. }) => crate::cache_abf::path(self.s).transpose().map(|p| {
                    let p = p?;
                    let len = std::fs::metadata(&p).map(|m| m.len()).unwrap_or(u64::MAX);
                    if len > MAX_BACKUP_BYTES as u64 {
                        return Err("cache.abf is too large for the preview".to_string());
                    }
                    if memory.spills(Some(len)) {
                        spills = true;
                        let mut open = || {
                            std::fs::File::open(&p)
                                .map(|f| {
                                    Box::new(std::io::BufReader::with_capacity(1 << 20, f))
                                        as Box<dyn std::io::Read + Send + '_>
                                })
                                .map_err(|e| format!("cache.abf: {e}"))
                        };
                        return VertipaqStore::open_streamed_in(
                            &mut open,
                            &memory::spill_dir(),
                            MAX_BACKUP_BYTES,
                            pool,
                        )
                        .map(|(store, _)| store);
                    }
                    let bytes = std::fs::read(&p).map_err(|e| format!("cache.abf: {e}"))?;
                    VertipaqStore::open(&bytes, MAX_BACKUP_BYTES)
                }),
                _ => None,
            };
            let Some(opened) = opened else {
                return Ok(None);
            };
            // under a memory budget a backup still in memory goes to a temporary file once this
            // query is answered (background work, else the next evaluation)
            if spills && opened.as_ref().is_ok_and(|s| s.backing().0 != "file") {
                self.st.memory.spill_pending = true;
                self.s.preview.set_pending();
            }
            let backup = opened.as_ref().ok().map(VertipaqStore::backup_len);
            self.st.weigh(backup);
            self.st.store = Some(opened.map(|o| {
                let opened = Arc::new(o);
                self.st.opened = Some(Arc::clone(&opened));
                self.viewed(opened)
            }));
            self.st.follow_names(self.s);
        }
        match &self.st.store {
            Some(Ok(store)) => {
                if let Some(Source::Package { package, .. }) = &self.s.source
                    && let Some(part) = package.get(bicraft_pbix::DATA_MODEL)
                {
                    store.rebind(part);
                }
                Ok(Some(Arc::clone(store)))
            }
            Some(Err(e)) => Err(Miss::Error(format!("cannot read the stored data: {e}"))),
            None => Ok(None),
        }
    }

    /// The backup under the session's names.
    fn viewed(&self, opened: Arc<VertipaqStore>) -> Arc<VertipaqStore> {
        match &self.st.view {
            Some(v) => Arc::new(opened.viewed(v)),
            None => opened,
        }
    }

    /// The rows of the project's last refresh, when a table is read from them.
    fn own(&mut self) -> Option<Arc<own_rows::OwnRows>> {
        self.st.own.clone().flatten()
    }

    /// Where the rows of `table` are in [`Ctx::own`], when they are the newest it has.
    fn kept(&self, table: &str) -> Option<&crate::newest_rows::KeptTable> {
        self.st.newest.as_ref()?.kept.get(&table.to_lowercase())
    }

    /// Whether the session may query the source of `t` ([`crate::direct_query::runnable`]), kept.
    fn runnable(&mut self, t: &bicraft_model::Table) -> Result<(), String> {
        let lower = t.name.to_lowercase();
        if let Some(r) = self.st.dq_ok.get(&lower) {
            return r.clone();
        }
        let r = crate::direct_query::runnable(self.s, t);
        self.st.dq_ok.insert(lower, r.clone());
        r
    }

    /// Whether Dual table `t` is read from its source as a DirectQuery table: the session queries
    /// its source (`view.set_direct_query`) and no imported rows of it are stored, neither in
    /// the backup nor in bicraft's own snapshot. Desktop answers a Dual table from its imported
    /// rows when it can and from the source otherwise (Microsoft Learn, "Manage storage mode in
    /// Power BI Desktop", queries that hit or miss the cache); a table with imported rows keeps
    /// them.
    fn dual_from_source(&mut self, t: &bicraft_model::Table) -> bool {
        if self.s.direct_query.allow.is_empty() || crate::storage_mode::table_mode(self.model, t) != "dual" {
            return false;
        }
        if self.runnable(t).is_err() {
            return false;
        }
        if self.kept(&t.name).is_some() {
            return false;
        }
        !matches!(self.store(), Ok(Some(store)) if store.has_table(&t.name))
    }

    /// The table's data from the backup (`None`: the backup does not hold it, or bicraft's own
    /// snapshot is the data to read).
    fn stored(&mut self, table: &str) -> Result<Option<Arc<VertipaqStore>>, Miss> {
        // a DirectQuery table holds no imported rows: read from its source when the session
        // allows its connector (`preview_dq.rs`, through `literal`), else not evaluated
        if let Some(t) = model_table(self.model, table)
            && crate::storage_mode::is_direct_query(self.model, t)
        {
            return match self.runnable(t) {
                Ok(()) => {
                    self.st.dq_used.insert(t.name.to_lowercase());
                    Ok(None)
                }
                Err(why) => Err(Miss::Unavailable(crate::storage_mode::direct_query_reason(
                    &t.name, &why,
                ))),
            };
        }
        // a Dual table without imported rows: from its source (`literal`)
        if let Some(t) = model_table(self.model, table)
            && self.dual_from_source(t)
        {
            self.st.dq_used.insert(t.name.to_lowercase());
            return Ok(None);
        }
        // (its rows are those of the last refresh: `literal` gives them)
        if self.kept(table).is_some() {
            return Ok(None);
        }
        let store = match self.store() {
            Ok(s) => s,
            // a broken backup: fall back to literal partitions, else report the error
            Err(e) => {
                return if self.literal_possible(table) {
                    Ok(None)
                } else {
                    Err(e)
                };
            }
        };
        // a data column added since the rows were stored, or a project's table whose query is another: the
        // table as its source gives it, when the source can run here
        let incomplete = self
            .st
            .view
            .as_ref()
            .is_some_and(|v| v.incomplete.contains(&table.to_lowercase()));
        if incomplete {
            if self.literal(table).is_ok() {
                return Ok(None);
            }
            if let Some(n) = self.st.newest.as_ref().filter(|_| !self.s.is_cancelled()) {
                n.shows_older(table);
            }
        }
        Ok(store.filter(|s| s.has_table(table)))
    }

    /// Whether some table was imported and may have columns that are not ready.
    fn may_have_waiting(&self) -> bool {
        let tables = self.st.literal.values().filter_map(|(_, t)| t.as_ref().ok());
        let waits = |t: &Arc<LiteralTable>| t.waiting.values().any(|c| c.ready().is_none());
        !self.s.read_rows.is_empty() || !self.s.read_rows.fetched.is_empty() || tables.into_iter().any(waits)
    }

    fn literal_possible(&self, table: &str) -> bool {
        model_table(self.model, table).is_some_and(|t| !t.partitions.is_empty())
    }

    /// Whether `data` is a table refused for want of memory, and there is clearly more of it now: it is read again.
    fn has_room_since(&self, lower: &str, data: &Result<Arc<LiteralTable>, Miss>) -> bool {
        let Err(Miss::Error(why)) = data else {
            return false;
        };
        let then = self.st.short.get(lower).copied().unwrap_or(0);
        bicraft_mem::Refused::is_said_in(why) && self.st.memory.pool().left() > then.saturating_add(then / 8)
    }

    /// A table's rows from its definition: its partitions' sources, or its DAX expression.
    fn literal(&mut self, table: &str) -> Result<Arc<LiteralTable>, Miss> {
        let Some(t) = model_table(self.model, table) else {
            return Err(Miss::Unavailable(format!("table '{table}' is not in the model")));
        };
        let key = literal_key(t);
        let lower = t.name.to_lowercase();
        if let Some((k, data)) = self.st.literal.get(&lower)
            && *k == key
            && !self.has_room_since(&lower, data)
        {
            return data.clone();
        }
        self.st.literal_reads.remove(&lower);
        // the rows the roles keep are places in this read of it
        if let Some(read) = self.st.security.as_ref().and_then(|x| x.read_of(&lower)) {
            self.st.literal.insert(lower, (key, Ok(Arc::clone(&read))));
            return Ok(read);
        }
        // an error under a cap below the storage engine's is not kept: it may be that cap's, and
        // the storage engine reads the table whole
        let keep_errors = self.limits.table_rows >= STORAGE_TABLE_ROWS;
        // a DirectQuery table the session may query, or a Dual one without imported rows: its
        // rows from the source (`preview_dq.rs`)
        if crate::storage_mode::is_direct_query(self.model, t) || self.dual_from_source(t) {
            self.st.dq_used.insert(lower.clone());
            let columns = self.st.dq_columns.get(&lower).cloned();
            let data = dq::table(self.s, self.model, t, &[], columns.as_deref()).map(|f| {
                if columns.is_some() {
                    self.st.dq_reads.insert(lower.clone(), Arc::clone(&f.meta));
                }
                kept::as_asked(Arc::clone(&f.data))
            });
            // (stopped because its caller left, it says nothing of the table)
            if data.is_ok() || !self.s.is_cancelled() {
                self.st.literal.insert(lower, (key, data.clone()));
            }
            return data;
        }
        if let Some(rows) = (self.s.read_rows.fetched).table(self.model, t, self.st.memory.pool()) {
            let data = if rows.rows > self.limits.table_rows {
                Err(Miss::Error(format!(
                    "table '{}' has more than {} rows (preview limit)",
                    t.name, self.limits.table_rows
                )))
            } else {
                self.s.preview.set_pending();
                Ok(kept::as_asked(Arc::new(rows)))
            };
            if data.is_ok() || keep_errors {
                self.st.literal.insert(lower, (key, data.clone()));
            }
            return data;
        }
        if let Some(kept) = self.kept(&t.name).cloned()
            && let Some(own) = self.own()
            && let Some(stored) = own.table(&kept.stored)
        {
            let rows = stored.rows();
            let data = if rows > self.limits.table_rows {
                Err(Miss::Error(format!(
                    "table '{}' has more than {} rows (preview limit)",
                    t.name, self.limits.table_rows
                )))
            } else {
                let mut columns = HashMap::new();
                let mut failed = None;
                let own = |c: &own_rows::OwnColumn| (c.name.clone(), c.name.clone());
                let all: Vec<(String, String)> = match kept.columns.is_empty() {
                    true => stored.columns().iter().map(own).collect(),
                    false => kept.columns.clone(),
                };
                for (name, held) in &all {
                    // (one it does not have is said missing when it is asked for)
                    let Some(c) = stored.columns().iter().find(|c| c.name == *held) else {
                        continue;
                    };
                    match c.data() {
                        Ok(d) => {
                            columns.insert(name.to_lowercase(), d);
                        }
                        Err(m) => {
                            failed = Some(m);
                            break;
                        }
                    }
                }
                match failed {
                    Some(m) => Err(m),
                    None => Ok(kept::as_asked(Arc::new(LiteralTable::of(rows, columns)))),
                }
            };
            if data.is_ok() || keep_errors {
                self.st.literal.insert(lower, (key, data.clone()));
            }
            return data;
        }
        let root = self.s.data_root.as_deref();
        // the rows an earlier session loaded, while nothing they came from changed (G270)
        let slot = kept::slot(self.s, self.model, t, root);
        let mut given = None;
        let data = match slot.as_ref().and_then(|k| k.load(self.limits.table_rows)) {
            Some(rows) => Ok(Arc::new(rows)),
            None if let Some(read) =
                self.s
                    .read_rows
                    .take((self.model, t), &self.s.privacy, root, self.limits.table_rows) =>
            {
                let (trace, started, took) = (read.trace.clone(), read.started, read.took);
                given = Some(read.depends_on());
                let clock = Instant::now();
                let data = read_table(self.model, read).map(Arc::new);
                if let (Some(slot), Ok(rows)) = (slot, &data) {
                    let took = took.saturating_add(clock.elapsed());
                    slot.keep(
                        &self.s.kept_tables,
                        rows,
                        trace,
                        (started, took),
                        self.st.idle(),
                        self.st.memory.pool(),
                    );
                }
                data
            }
            None if let Some(why) =
                self.s
                    .read_rows
                    .refused((self.model, t), &self.s.privacy, root, self.st.memory.pool()) =>
            {
                Err(Miss::Error(why))
            }
            None => {
                self.s.tell_loading(&t.name);
                let trace = slot.as_ref().map(|_| bicraft_data::stamp::Trace::new());
                let (started, clock) = (std::time::SystemTime::now(), Instant::now());
                let from = Sources {
                    privacy: &self.s.privacy,
                    root,
                    max_rows: self.limits.table_rows,
                    trace: trace.as_ref(),
                    pool: self.st.memory.pool(),
                };
                let data = load_literal(t, self.model, &from).map(Arc::new);
                let data = match data {
                    Err(Miss::Unavailable(_)) if self.computes_table(t) => {
                        self.computed_table(t).map(Arc::new)
                    }
                    // rows an earlier refresh read are there, for another query
                    Err(Miss::Unavailable(why)) => Err(Miss::Unavailable(
                        match crate::kept_data::changed_since(self.s, t) {
                            Some(changed) => format!("{why}; {changed}"),
                            None => why,
                        },
                    )),
                    d => d,
                };
                if let (Some(slot), Some(trace), Ok(rows)) = (slot, trace, &data) {
                    slot.keep(
                        &self.s.kept_tables,
                        rows,
                        trace,
                        (started, clock.elapsed()),
                        self.st.idle(),
                        self.st.memory.pool(),
                    );
                }
                data
            }
        }
        .map(kept::as_asked);
        if let (Some(of), Ok(rows)) = (given, &data) {
            self.s.read_rows.gave(&t.name, of, rows);
        }
        if let Ok(rows) = &data {
            rows.keep_in(self.st.memory.pool(), self.st.memory.kept_class());
            if !rows.waiting.is_empty() {
                self.s.preview.set_pending();
            }
        }
        // nor one of the depth cap: the same table read by itself may be under it; nor of a caller
        // who left
        if let Err(Miss::Error(why)) = &data
            && bicraft_mem::Refused::is_said_in(why)
        {
            let left = self.st.memory.pool().left();
            self.st.short.insert(lower.clone(), left);
        }
        if data.is_ok()
            && !is_calculated(t)
            && let Some(of) = crate::read_rows::reads(self.model, t, &self.s.privacy, root)
        {
            self.st.literal_reads.insert(lower.clone(), of);
        }
        // (a calculated table wanted memory or time for a question, which the next may have)
        let passes = is_calculated(t) && data.as_ref().is_err_and(may_pass);
        if data.is_ok() || (keep_errors && !passes && !self.st.too_deep && !self.s.is_cancelled()) {
            self.st.literal.insert(lower, (key, data.clone()));
        }
        data
    }

    /// A data column of a table never saved, for a check that reads no other: the table's rows are read
    /// and the column alone kept. `None` when the table is held already, by this session or from an
    /// earlier one, or read from elsewhere, and on an error, which [`Self::column`] gives.
    fn checked(&mut self, table: &str, column: &str) -> Option<Arc<ColData>> {
        let model = self.model;
        let (t, c, fingerprint) = self.unsaved_column(table, column)?;
        // (read whole then, but for more rows than that would take of those an import read)
        if t.columns.len() == 1 && !self.s.read_rows.hold_more_than(self.limits.table_rows, &t.name) {
            return None;
        }
        let key = (t.name.to_lowercase(), c.name.to_lowercase());
        if let Some((k, data)) = self.st.checked.get(&key)
            && *k == fingerprint
        {
            return Some(Arc::clone(data));
        }
        let root = self.s.data_root.as_deref();
        if kept::slot(self.s, model, t, root).is_some_and(|k| k.is_kept()) {
            return None;
        }
        let kept = &self.s.read_rows;
        let data = match kept.column((model, t), &self.s.privacy, root, &c.name) {
            Some(read) => Arc::new(store::imported_column(model, read).ok()?),
            None => {
                self.s.tell_loading(&t.name);
                let from = Sources {
                    privacy: &self.s.privacy,
                    root,
                    max_rows: self.limits.table_rows,
                    trace: None,
                    pool: self.st.memory.pool(),
                };
                let read = load_columns(t, model, Some(&c.name), &from).ok()?;
                Arc::clone(read.columns.get(&key.1)?)
            }
        };
        self.st.checked.insert(key, (fingerprint, Arc::clone(&data)));
        Some(data)
    }

    /// Whether the rows an import read say by themselves that the column can be a "one" side; `false` when they do not,
    /// or are not there: [`Self::checked`] and [`Self::column`] tell.
    fn has_keys_as_read(&mut self, table: &str, column: &str) -> bool {
        let model = self.model;
        let Some((t, c, _)) = self.unsaved_column(table, column) else {
            return false;
        };
        let root = self.s.data_root.as_deref();
        !kept::slot(self.s, model, t, root).is_some_and(|k| k.is_kept())
            && (self.s.read_rows).has_keys((model, t), &self.s.privacy, root, &c.name)
    }

    /// Whether calculated table `t`, which the data does not hold, is computed here
    /// ([`Self::computed_table`]). A structural save and a refresh (no session model) compute
    /// theirs in their own passes; under View as the table is the one computed without roles
    /// (`preview_rls.rs` has it computed first), never one over the rows a role keeps.
    fn computes_table(&self, t: &bicraft_model::Table) -> bool {
        is_calculated(t) && self.s.model.is_some() && self.st.security.is_none()
    }

    /// Calculated table `t`: its expression evaluated with no filter over the session's data, as
    /// a refresh computes it (a project holds no calculated table before its first refresh), or as a
    /// save does over a PBIX whose stored rows are no longer those it defines ([`stored::View::defined`]).
    /// Dropped when the model changes ([`State::sync`]); a table that needs itself fails.
    fn computed_table(&mut self, t: &bicraft_model::Table) -> Result<LiteralTable, Miss> {
        let expression = t
            .partitions
            .first()
            .and_then(|p| p.expression.as_deref())
            .unwrap_or_default();
        // no column has an empty name: the key is the table itself
        let key = (t.name.to_lowercase(), String::new());
        if self.st.computing.contains(&key) {
            return Err(Miss::Error(format!(
                "calculated table '{}' depends on itself",
                t.name
            )));
        }
        if self.st.computing.is_empty() {
            self.st.too_deep = false;
        }
        if self.st.computing.len() >= MAX_COMPUTED_DEPTH {
            self.st.too_deep = true;
            return Err(Miss::Error(format!(
                "calculated table '{}' is behind more than {MAX_COMPUTED_DEPTH} calculated tables \
                 and columns",
                t.name
            )));
        }
        self.s.tell_loading(&t.name);
        self.st.computing.insert(key.clone());
        let model = self.calculated_model();
        let limits = PreviewLimits {
            rows_per_visual: MAX_COMPUTED_ROWS,
            top_rows: false,
            offset: 0,
            reduce: false,
            budget: COMPUTED_BUDGET,
            ..*self.limits
        };
        self.st.defining = self.st.defining.saturating_add(1);
        let result = general::structural::calculated_table(
            &mut Ctx {
                s: self.s,
                st: &mut *self.st,
                model,
                limits: &limits,
            },
            expression,
            None,
        )
        .and_then(|r| match self.s.source {
            Some(Source::Package { .. }) => crate::pbix_struct::evaluated_rows(model, t, r),
            _ => {
                let columns = crate::refresh::calculated_data(model, t, r)?;
                let rows = columns.first().map_or(0, |(_, _, rows)| rows.len());
                Ok((
                    rows,
                    columns.into_iter().map(|(name, _, rows)| (name, rows)).collect(),
                ))
            }
        });
        self.st.computing.remove(&key);
        self.st.defining = self.st.defining.saturating_sub(1);
        // the model this table was computed from: `State::sync` drops it with the next one
        let made = self.st.made(self.s, &key.0, None);
        self.st.computed_model.insert(key.0.clone(), made);
        let (rows, data) =
            result.map_err(|e| Miss::Unavailable(format!("calculated table '{}': {e}", t.name)))?;
        if rows > MAX_COMPUTED_ROWS {
            return Err(Miss::Unavailable(format!(
                "calculated table '{}' has {rows} rows; at most {MAX_COMPUTED_ROWS} are computed \
                 before a refresh",
                t.name
            )));
        }
        let mut columns = HashMap::new();
        for (name, values) in data {
            columns.insert(name.to_lowercase(), Arc::new(ColData::of_loaded(values)?));
        }
        Ok(LiteralTable::of(rows, columns))
    }

    /// A column's data as evaluations see it: under View as, only the rows the roles keep
    /// (`preview_rls.rs`).
    fn column(&mut self, table: &str, column: &str) -> Result<Arc<ColData>, Miss> {
        let Some(sec) = self.st.security.clone() else {
            return self.column_raw(table, column);
        };
        sec.check_column(table, column)?;
        self.key_column(table, column)
    }

    /// [`Ctx::column`] of a key as its relationships read it: whether object-level security hides it or not, as long
    /// as it shows the table. Nothing else may ask for it.
    fn key_column(&mut self, table: &str, column: &str) -> Result<Arc<ColData>, Miss> {
        let Some(sec) = self.st.security.clone() else {
            return self.column_raw(table, column);
        };
        let Some(keep) = sec.rows_of(table)?.filter(|k| !k.is_all()) else {
            return self.column_raw(table, column);
        };
        // this caller's cap is on the rows it sees, never on those it does not
        self.capped(table, keep.len())?;
        let key = (table.to_lowercase(), column.to_lowercase());
        if let Some(c) = self.st.secured_columns.get(&key) {
            return c.clone();
        }
        // (those who hold the same roles need the same columns at once: `preview_making.rs`)
        let together = Arc::clone(&self.st.together);
        let s = self.s;
        let mine = match together
            .kept
            .take(&key, self.st.memory.pool(), &|| s.is_cancelled())
        {
            Taken::Made(c) => {
                self.st.secured_columns.insert(key, Ok(Arc::clone(&c)));
                return Ok(c);
            }
            Taken::Mine(mine) => Some(mine),
            Taken::Alone => None,
            Taken::Left => return Err(Miss::Error(crate::CANCELLED.to_string())),
        };
        let limits = PreviewLimits {
            table_rows: STORAGE_TABLE_ROWS,
            ..*self.limits
        };
        let raw = Ctx {
            s: self.s,
            st: &mut *self.st,
            model: self.model,
            limits: &limits,
        }
        .column_raw(table, column);
        let c = raw
            .and_then(|raw| rls::keep_rows(&raw, &keep).map(Arc::new))
            .map_err(|m| sec.unread(m));
        // (a refusal may pass: the memory another session held)
        if let Ok(made) = &c
            && !self.s.is_cancelled()
        {
            if let Some(mine) = mine.filter(|_| self.st.read_whole()) {
                mine.made(made);
            }
            self.st.secured_columns.insert(key, c.clone());
        }
        c
    }

    /// What tells the data [`Ctx::column`] gives when it is a column of the backup, every row of it,
    /// without reading it.
    fn stored_origin(&mut self, table: &str, column: &str) -> Option<u64> {
        if self.st.security.is_some() {
            return None;
        }
        self.stored(table).ok()??.column_origin(table, column)
    }

    /// A column's data as stored (every row); its file checked, unless that is done when the evaluation
    /// ends ([`State::settle_later`]).
    fn column_raw(&mut self, table: &str, column: &str) -> Result<Arc<ColData>, Miss> {
        let c = self.column_read(table, column);
        if !self.st.settles_later
            && let Some(Ok(store)) = &self.st.store
        {
            store.part_settled().map_err(Miss::Error)?;
        }
        c
    }

    /// Whether others run beside the question served first, which waits for what they hold.
    fn waits_for_others(&self) -> bool {
        bicraft_mem::is_first() && self.st.memory.pool().others_run()
    }

    /// Whether to ask again for the room that was refused, a moment later: what the others hold is on its way back to the
    /// question served first (as `Engine::charge_bytes` has it), until its time is over. `since`: when it was first refused;
    /// `waits`: [`Ctx::waits_for_others`] before it was.
    fn room_comes_back(&self, waits: bool, since: &mut Option<Instant>) -> bool {
        if !waits || self.s.is_cancelled() {
            return false;
        }
        if since.get_or_insert_with(Instant::now).elapsed() > self.limits.budget {
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
        true
    }

    /// [`Ctx::column_raw`], its file maybe not checked yet.
    fn column_read(&mut self, table: &str, column: &str) -> Result<Arc<ColData>, Miss> {
        // a calculation group's rows are its items (never the stored ones)
        if let Some(c) = model_table(self.model, table).and_then(|t| general::item_column(t, column)) {
            return c.map(Arc::new);
        }
        if !self.st.late.is_empty()
            && let Some(c) = self.st.late.get(&(table.to_lowercase(), column.to_lowercase()))
        {
            return c.data();
        }
        if let Some(store) = self.stored(table)? {
            let key = (table.to_lowercase(), column.to_lowercase());
            // (one whose values an evaluation could not read is read again)
            let usable = |c: &Arc<ColData>| c.values.failure().is_none();
            if let Some(c) = self.st.columns.get(&key)
                && c.as_ref().map_or(true, usable)
            {
                let c = c.clone();
                self.st.memory.touch(&key);
                return c;
            }
            if let Some(c) = self.st.inherited_column(&key).filter(usable) {
                return Ok(c);
            }
            // a table over this caller's cap is refused before its column is read, and the
            // refusal is not kept: the storage engine reads the table whole
            if let Some(n) = store.row_count(table).and_then(|n| usize::try_from(n).ok())
                && n > self.limits.table_rows
            {
                return Err(Miss::Error(format!(
                    "table '{table}' has more than {} rows (preview limit)",
                    self.limits.table_rows
                )));
            }
            // a calculated column added since the data was stored (a group, `column.group`): its
            // expression over every row, kept with the stored columns
            if !store.has_column(table, column)
                && model_table(self.model, table)
                    .and_then(|t| t.columns.iter().find(|c| c.name.same_name(column)))
                    .is_some_and(|c| c.expression.is_some())
            {
                return self.computed(table, column);
            }
            // another evaluation of this session may be reading it right now (`preview_fork.rs`):
            // its result is taken instead of a second copy
            let read = (self.st.generation, key.0.clone(), key.1.clone());
            let s = self.s;
            let mine = match s
                .preview
                .loading
                .take(&read, self.st.memory.pool(), &|| s.is_cancelled())
            {
                Taken::Made(c) => {
                    self.st.adopt_column(key, Arc::clone(&c));
                    return Ok(c);
                }
                Taken::Mine(mine) => Some(mine),
                Taken::Alone => None,
                Taken::Left => return Err(Miss::Error(crate::CANCELLED.to_string())),
            };
            let budget = self.st.memory.budget();
            let file = store.column_file_bytes(table, column);
            // a column over half the budget is read segment by segment (lot 3)
            let mut lazy = matches!((budget, file), (Some(b), Some(n)) if n > b / 2);
            // under a memory limit, reserved before it is read (lot 5): what the session keeps is
            // freed first; refused whole, the column is read segment by segment, which keeps only
            // its values and id table (its dictionary file is the least of them): it is refused
            // only when that does not fit either
            let reading = store.column_reading_bytes(table, column).unwrap_or(0);
            let whole = reading.min(budget.unwrap_or(usize::MAX));
            let mut waited = None;
            let whole = loop {
                let waits = self.waits_for_others();
                match self.st.admit_column(table, column, whole) {
                    Err(_) if self.room_comes_back(waits, &mut waited) => {
                        // (it was not refused in the end)
                        self.st.memory.refused = self.st.memory.refused.saturating_sub(1);
                    }
                    made => break made,
                }
            };
            let mut admitted = match whole {
                Ok(r) => r,
                Err(e) => {
                    let Some(b) = budget else {
                        return Err(e);
                    };
                    let dict = store.dictionary_reading_bytes(table, column).unwrap_or(0).min(b);
                    let r = self.st.admit_column(table, column, dict)?;
                    // the whole read was not refused in the end
                    self.st.memory.refused = self.st.memory.refused.saturating_sub(1);
                    lazy = true;
                    r
                }
            };
            let codes_later = memory::small_beside(store.codes_bytes(table, column), budget);
            let c = match budget {
                Some(b) if lazy => Ok(Arc::new(self.column_lazy(&store, table, column, b)?)),
                _ => store
                    .column_with(table, column, self.limits.table_rows, codes_later)
                    .map(Arc::new),
            };
            let mut c = match (budget, c) {
                // decoded whole it is over the budget (its values): segment by segment, it keeps
                // only its values and id table
                (Some(b), Ok(d))
                    if memory::base_bytes(&d) > b
                        && !d.codes.as_packed().is_some_and(bicraft_scan::Packed::is_lazy) =>
                {
                    drop(d);
                    Ok(Arc::new(self.column_lazy(&store, table, column, b)?))
                }
                (_, c) => c,
            };
            if let Some(b) = budget {
                while let Ok(d) = &c {
                    let n = memory::base_bytes(d);
                    if n > b {
                        self.st.memory.refused = self.st.memory.refused.saturating_add(1);
                        return Err(memory::too_large(table, column, n, b));
                    }
                    // decoded, it may take more than its files: the rest reserved too, or it goes
                    if n <= admitted.bytes() || self.st.memory.limit().is_none() {
                        break;
                    }
                    let is_lazy = d.codes.as_packed().is_some_and(bicraft_scan::Packed::is_lazy);
                    let more = n.saturating_sub(admitted.bytes());
                    let waits = self.waits_for_others();
                    let st = &mut *self.st;
                    match admitted.grow(more, None, &mut |w| st.evict_kept(w)) {
                        Ok(()) => break,
                        Err(_) if self.room_comes_back(waits, &mut waited) => {}
                        // decoded whole it does not fit beside what is reserved: segment by
                        // segment instead
                        Err(_) if !is_lazy => {
                            // the whole column goes first
                            drop(std::mem::replace(&mut c, Err(Miss::Unavailable(String::new()))));
                            c = Ok(Arc::new(self.column_lazy(&store, table, column, b)?));
                        }
                        Err(e) => {
                            self.st.memory.refused = self.st.memory.refused.saturating_add(1);
                            return Err(Miss::Error(format!(
                                "column '{table}'[{column}] needs {} in memory: {e}",
                                memory::size_text(n)
                            )));
                        }
                    }
                }
            }
            if budget.is_some() {
                self.st.memory.column_reads = self.st.memory.column_reads.saturating_add(1);
            }
            if let (Some(mine), Ok(col)) = (mine, &c) {
                mine.made(col);
            }
            self.st.columns.insert(key.clone(), c.clone());
            // from here the column is counted with the kept ones
            drop(admitted);
            if budget.is_some() {
                self.st.memory.touch(&key);
                // `c` is held here: the new column is not evicted by its own read
                self.st.enforce_budget();
            }
            return c;
        }
        let calculated = model_table(self.model, table)
            .and_then(|t| t.columns.iter().find(|c| c.name.same_name(column)))
            .is_some_and(|c| c.expression.is_some());
        let t = self.literal(table).map_err(|m| self.stored_error(m))?;
        match t.column(&column.to_lowercase()) {
            Some(c) => c.map_err(|m| self.stored_error(m)),
            // a calculated column its partitions do not give (a group, `column.group`, or any
            // other): its expression over every row
            None if calculated => self.computed(table, column),
            None => {
                // a DirectQuery table read without this column: the evaluation is void
                if self.st.dq_columns.contains_key(&table.to_lowercase()) {
                    self.st.dq_short = true;
                }
                Err(Miss::Unavailable(format!(
                    "no data for column '{table}'[{column}]: refresh the table to load it"
                )))
            }
        }
    }

    /// Calculated column `table[column]` that the data does not hold, computed: its expression
    /// once per row, with that row as the row context and no filter (`preview_eval_rows.rs`).
    /// Kept until the model or the data changes; a column that needs itself fails.
    fn computed(&mut self, table: &str, column: &str) -> Result<Arc<ColData>, Miss> {
        let key = (table.to_lowercase(), column.to_lowercase());
        let stamp = self.st.made(self.s, &key.0, Some(&key.1));
        if let Some((at, c)) = self.st.computed.get(&key)
            // (what could not be computed is tried again after any edit)
            && (at.model == stamp.model && at.generation == stamp.generation || c.is_ok() && at.stands(&stamp))
        {
            return c.clone();
        }
        let Some((expression, ty)) = model_table(self.model, table)
            .and_then(|t| t.columns.iter().find(|c| c.name.same_name(column)))
            .and_then(|c| c.expression.clone().map(|e| (e, c.data_type)))
        else {
            return Err(Miss::Unavailable(format!(
                "no data for column '{table}'[{column}]: refresh the table to load it"
            )));
        };
        if !self.st.computing.insert(key.clone()) {
            return Err(Miss::Error(format!(
                "calculated column '{table}'[{column}] depends on itself"
            )));
        }
        // (the rows that roles keep may be told by this column: they are those of the session's clock, whatever time
        // the caller names)
        let at = moment::At::of(self.s);
        let own_clock = PreviewLimits {
            now: at.now,
            utc_offset: at.utc_offset,
            ..*self.limits
        };
        let r = if self.st.security.is_some() {
            // over every row, as a refresh computes it: the roles then keep rows of the result
            let mut all = State {
                security: None,
                user: None,
                custom_data: None,
                at,
                computing: self.st.computing.clone(),
                ..dq::isolated(self.st)
            };
            Ctx {
                s: self.s,
                st: &mut all,
                model: self.model,
                limits: &own_clock,
            }
            .compute_rows(table, column, &expression, ty)
        } else {
            self.compute_rows(table, column, &expression, ty)
        };
        self.st.computing.remove(&key);
        let r = r.map(Arc::new);
        // (stopped because its caller left, or for want of memory or time that another may have, it says nothing of
        // the column)
        if !self.s.is_cancelled() && !r.as_ref().is_err_and(may_pass) {
            self.st.computed.insert(key, (stamp, r.clone()));
        }
        r
    }

    fn compute_rows(
        &mut self,
        table: &str,
        column: &str,
        expression: &str,
        ty: bicraft_model::DataType,
    ) -> Result<ColData, Miss> {
        #[cfg(test)]
        COLUMNS_COMPUTED.with(|n| n.set(n.get().saturating_add(1)));
        let n = self.rows(table)?;
        if n > MAX_COMPUTED_ROWS {
            return Err(Miss::Unavailable(format!(
                "calculated column '{table}'[{column}] is computed over at most {MAX_COMPUTED_ROWS} rows; \
                 its table has {n}"
            )));
        }
        let model = self.calculated_model();
        let mut over = Ctx {
            s: self.s,
            st: &mut *self.st,
            model,
            limits: self.limits,
        };
        let told = |e: String| Miss::Unavailable(format!("calculated column '{table}'[{column}]: {e}"));
        if let Some(made) = general::rows_calc::calc_column(&mut over, table, expression, ty) {
            return made.map_err(told);
        }
        let rows: Vec<u32> = (0..n).filter_map(|r| u32::try_from(r).ok()).collect();
        let values = general::rows_calc::calc_rows(&mut over, table, expression, &rows, COMPUTED_BUDGET)
            .map_err(told)?;
        // stored as the engine stores a column: equal texts take the first spelling
        let values = general::rows_calc::as_declared(values, ty);
        ColData::from_kept(crate::datasrc::stored_values(self.model, false, &values))
    }

    /// A stored column read segment by segment under the budget `b` (lot 3): it keeps its values,
    /// id table and segment statistics. A dictionary that cannot fit is refused before any of it
    /// is read, so is a segment over what the budget leaves for one; the error is not kept (another
    /// budget may read the column).
    fn column_lazy(
        &mut self,
        store: &VertipaqStore,
        table: &str,
        column: &str,
        b: usize,
    ) -> Result<ColData, Miss> {
        let dict = store.dictionary_file_bytes(table, column).unwrap_or(0);
        if dict > b {
            self.st.memory.refused = self.st.memory.refused.saturating_add(1);
            return Err(memory::too_large(table, column, dict, b));
        }
        let cache = self.st.seg_cache(b);
        // the first pass reads its batches in what the memory limit leaves (one segment at least)
        let mut batch = memory::segment_room(b);
        let pool = self.st.memory.pool();
        if let Some(l) = pool.limit() {
            batch = batch.min(l.saturating_sub(pool.stats().used)).max(1);
        }
        let limits = store::LazyLimits {
            max_rows: self.limits.table_rows,
            max_segment: memory::segment_room(b),
            batch,
        };
        match store.column_lazy(table, column, &cache, limits) {
            Ok(c) => {
                self.st.memory.lazy_reads = self.st.memory.lazy_reads.saturating_add(1);
                Ok(c)
            }
            Err(e) => {
                self.st.memory.refused = self.st.memory.refused.saturating_add(1);
                Err(e)
            }
        }
    }

    /// A table's row count as evaluations see it (under View as, the rows the roles keep).
    fn rows(&mut self, table: &str) -> Result<usize, Miss> {
        if let Some(sec) = self.st.security.clone()
            && let Some(keep) = sec.rows_of(table)?
        {
            return self.capped(table, keep.len());
        }
        self.rows_raw(table)
    }

    /// `n`, the rows of `table`, refused over this caller's cap.
    fn capped(&self, table: &str, n: usize) -> Result<usize, Miss> {
        if n > self.limits.table_rows {
            return Err(Miss::Error(format!(
                "table '{table}' has more than {} rows (preview limit)",
                self.limits.table_rows
            )));
        }
        Ok(n)
    }

    fn rows_raw(&mut self, table: &str) -> Result<usize, Miss> {
        if let Some(n) = model_table(self.model, table).and_then(general::item_rows) {
            return Ok(n);
        }
        if let Some(n) = self.st.provided_rows.get(&table.to_lowercase()) {
            return Ok(*n);
        }
        if let Some(store) = self.stored(table)? {
            // (the file has the rows of a table whose columns are all removed until it is saved)
            let of = model_table(self.model, table);
            let empty = of.is_some_and(|t| t.columns.iter().all(bicraft_model::Column::is_row_number));
            let n = if empty {
                0
            } else {
                store.row_count(table).unwrap_or(0)
            };
            return usize::try_from(n)
                .ok()
                .filter(|n| *n <= self.limits.table_rows)
                .ok_or_else(|| {
                    Miss::Error(format!(
                        "table '{table}' has more than {} rows (preview limit)",
                        self.limits.table_rows
                    ))
                });
        }
        let n = self.literal(table).map_err(|m| self.stored_error(m))?.rows;
        // loaded whole by the storage engine, the table is still refused over a lower cap
        self.capped(table, n)
    }

    /// A table's partitions could not give its data because the stored data could not be read:
    /// the stored data's error is the one to report.
    fn stored_error(&self, m: Miss) -> Miss {
        match (&m, &self.st.store) {
            (Miss::Unavailable(_), Some(Err(e))) => Miss::Error(format!("cannot read the stored data: {e}")),
            _ => m,
        }
    }
}

// ---------------------------------------------------------------------------------------------
// measures
// ---------------------------------------------------------------------------------------------

/// Which percentile `PERCENTILE.INC(T[c], k)` and its likes ask for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Nth {
    /// The bits of `k`, a double.
    k: u64,
    /// `PERCENTILE.EXC`.
    exclusive: bool,
    /// `PERCENTILEX`: the same number, another name in an error.
    iterated: bool,
    /// `MEDIANX`: a blank is 0, where another value is a number (Power BI Desktop 2.161.851.0, 2027-01-01).
    zeros: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Agg {
    Sum,
    Avg,
    Min,
    Max,
    Median,
    /// `PERCENTILE.INC`, `PERCENTILE.EXC` (`preview_eval_percentiles.rs`).
    Percentile(Nth),
    /// Sample standard deviation (`STDEV.S`).
    StdDev,
    /// Sample variance (`VAR.S`).
    Var,
    /// Population standard deviation (`STDEV.P`, PBIR `StandardDeviation`: Desktop 2.158 divides
    /// by n for a visual's implicit "Standard deviation of").
    StdDevP,
    /// Population variance (`VAR.P`, PBIR `Variance`).
    VarP,
    /// Non-blank values (`COUNT`, `COUNTA`, PBIR `CountNonNull`).
    Count,
    /// Blank values (`COUNTBLANK`).
    CountBlank,
    /// Distinct values, blank included (`DISTINCTCOUNT`, PBIR `Count`).
    Distinct,
    DistinctNoBlank,
    CountRows,
}

impl Agg {
    /// Whether it needs the rows of every value (a median, a percentile, a deviation), not a total.
    fn reads_every_value(self) -> bool {
        matches!(
            self,
            Agg::Median | Agg::Percentile(_) | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP
        )
    }

    /// Whether it is the deviation or the variance of a sample.
    fn of_a_sample(self) -> bool {
        matches!(self, Agg::StdDev | Agg::Var)
    }

    /// Whether it is a standard deviation, the root of a variance.
    fn is_root(self) -> bool {
        matches!(self, Agg::StdDev | Agg::StdDevP)
    }

    /// Whether it is a standard deviation or a variance.
    fn is_deviation(self) -> bool {
        matches!(self, Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP)
    }

    /// The aggregation whose grouped scan gives this one: the same for the deviations, whose count, sum and sum of squares
    /// are one state, and for all that read the rows of each value.
    fn state(self) -> Agg {
        if self.is_deviation() {
            Agg::VarP
        } else if self.reads_every_value() {
            Agg::Median
        } else {
            self
        }
    }
}

/// One aggregation over a table (the unit the evaluator groups).
#[derive(Debug, Clone, PartialEq)]
struct Leaf {
    agg: Agg,
    /// Model table name as written in the model.
    table: String,
    column: Option<String>,
    /// The value aggregated instead of `column`'s: an iterator's expression over the same table
    /// (`SUMX(table, …)`, its `Ir::Leaf(i)` numbering `Row::columns`).
    row: Option<Row>,
    /// The rows of `table` it aggregates (`CALCULATE`'s filter arguments, an iterator's
    /// `FILTER(table, …)`), each one a condition on one of its columns.
    keep: Vec<Cond>,
}

/// An iterator's expression over the columns of one table (`SUMX(table, …)`): arithmetic over
/// them, evaluated with the same [`Ir`] the measures' arithmetic uses.
#[derive(Debug, Clone, PartialEq)]
struct Row {
    expr: Ir,
    /// The columns it reads, by canonical name: `Ir::Leaf(i)` is `columns[i]`'s value. A column
    /// of the iterated table has no table; `RELATED`'s names the table a many-to-one
    /// relationship path leads to.
    columns: Vec<(Option<String>, String)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Op {
    Add,
    Sub,
    Mul,
    Div,
}

/// A measure expression bicraft can evaluate.
#[derive(Debug, Clone, PartialEq)]
enum Ir {
    /// A number literal written without a point, that a double stands for.
    Const(f64),
    /// A decimal number literal.
    Decimal(f64),
    /// A larger whole number literal ([`whole::FROM`]).
    Whole(i64),
    Blank,
    Leaf(usize),
    Neg(Box<Ir>),
    Bin(Op, Box<Ir>, Box<Ir>),
    Divide(Box<Ir>, Box<Ir>, Option<Box<Ir>>),
    Min2(Box<Ir>, Box<Ir>),
    Max2(Box<Ir>, Box<Ir>),
    /// `IF(condition, then, else)` (`SWITCH` too) over a group's values, not per row.
    If(Box<Pred>, Box<Ir>, Box<Ir>),
    /// `COALESCE(a, b, …)`: the first value that is not blank.
    Coalesce(Vec<Ir>),
}

/// Whether a value of `ir` may be a date, `leaf` telling it of the leaves; `None`: a product or a
/// quotient reads one, whose type the general evaluator knows (a Currency divided by a date is a
/// decimal number, which this one's kinds do not say).
fn dated(ir: &Ir, leaf: &dyn Fn(usize) -> bool) -> Option<bool> {
    let of = |x: &Ir| dated(x, leaf);
    Some(match ir {
        Ir::Const(_) | Ir::Decimal(_) | Ir::Whole(_) | Ir::Blank => false,
        Ir::Leaf(i) => leaf(*i),
        Ir::Neg(x) => of(x)?,
        Ir::Bin(Op::Mul | Op::Div, a, b) => match of(a)? | of(b)? {
            true => return None,
            false => false,
        },
        Ir::Divide(a, b, other) => match of(a)? | of(b)? {
            true => return None,
            false => other.as_deref().map_or(Some(false), of)?,
        },
        Ir::Bin(_, a, b) | Ir::Min2(a, b) | Ir::Max2(a, b) | Ir::If(_, a, b) => of(a)? | of(b)?,
        Ir::Coalesce(xs) => {
            let mut any = false;
            for x in xs {
                any |= of(x)?;
            }
            any
        }
    })
}

/// Whether some product or quotient of a visual's values reads a date, where a Currency is read
/// too ([`dated`]).
fn dates_multiplied(model: &SemanticModel, fields: &[Field], leaves: &[Leaf]) -> bool {
    let is = |t: &str, c: &str, ty: &str| data_type_name(model, t, c).eq_ignore_ascii_case(ty);
    let row_is = |l: &Leaf, ty: &str| -> Vec<bool> {
        let columns = l.row.iter().flat_map(|r| &r.columns);
        columns
            .map(|(t, c)| is(t.as_deref().unwrap_or(&l.table), c, ty))
            .collect()
    };
    let column_is = |l: &Leaf, ty: &str| l.column.as_deref().is_some_and(|c| is(&l.table, c, ty));
    if !leaves
        .iter()
        .any(|l| column_is(l, "decimal") || row_is(l, "decimal").contains(&true))
    {
        return false;
    }
    let mut of_leaf = Vec::with_capacity(leaves.len());
    for l in leaves {
        let date = match &l.row {
            Some(r) => {
                let dates = row_is(l, "dateTime");
                dated(&r.expr, &|i| dates.get(i).copied().unwrap_or(false))
            }
            None => Some(column_is(l, "dateTime")),
        };
        match date {
            Some(d) => of_leaf.push(d && !counts(l.agg)),
            None => return true,
        }
    }
    fields.iter().any(|f| match f {
        Field::Value(ir) => dated(ir, &|i| of_leaf.get(i).copied().unwrap_or(false)).is_none(),
        Field::Group(_) => false,
    })
}

/// A condition of `IF`/`SWITCH` over a group's values; comparisons are of numbers only (the
/// compiler checks it), as DAX compares them: a blank is 0.
#[derive(Debug, Clone, PartialEq)]
enum Pred {
    Const(bool),
    /// `a op b` (`=`, `<`, `<=`, `>`, `>=`).
    Cmp(CmpOp, Box<Ir>, Box<Ir>),
    /// `a == b` and `SWITCH`'s match of a value: a blank equals only a blank.
    Same(Box<Ir>, Box<Ir>),
    IsBlank(Box<Ir>),
    /// A number as a condition: neither blank nor 0.
    Truth(Box<Ir>),
    Not(Box<Pred>),
    And(Box<Pred>, Box<Pred>),
    Or(Box<Pred>, Box<Pred>),
}

struct Compiler<'m> {
    model: &'m SemanticModel,
    leaves: Vec<Leaf>,
    /// The rows every leaf made now aggregates (the `CALCULATE` filters being compiled), and the
    /// table they are on.
    keep: Vec<Cond>,
    keep_table: Option<String>,
    /// The table of the iterator's expression being compiled (`SUMX(table, …)`) and the columns it
    /// reads: with one, `Ir::Leaf(i)` numbers a row column of that table, not a leaf.
    row: Option<(String, Row)>,
    /// Lower-cased (table, column) a `CALCULATE` filter may not name: the visual's grouping
    /// columns, the outer filters' columns and the relationships' key columns, where a filter
    /// argument replaces a filter of the context instead of narrowing the aggregated rows.
    blocked: Vec<(String, String)>,
}

type Env = HashMap<String, Ir>;

impl Compiler<'_> {
    fn leaf(&mut self, leaf: Leaf) -> Result<Ir, Fail> {
        if let Some(t) = &self.keep_table
            && !leaf.table.eq_ignore_ascii_case(t)
        {
            return unsupported(format!(
                "a CALCULATE filter on '{t}' over an aggregation of '{}'",
                leaf.table
            ));
        }
        let mut leaf = leaf;
        leaf.keep.extend(self.keep.iter().cloned());
        let i = match self.leaves.iter().position(|l| *l == leaf) {
            Some(i) => i,
            None => {
                self.leaves.push(leaf);
                self.leaves.len().saturating_sub(1)
            }
        };
        Ok(Ir::Leaf(i))
    }

    /// The index of a column of the iterator's expression being compiled, added when first read.
    fn row_column(&mut self, related: Option<String>, column: String) -> Option<usize> {
        let (_, row) = self.row.as_mut()?;
        let column = (related, column);
        Some(match row.columns.iter().position(|x| *x == column) {
            Some(i) => i,
            None => {
                row.columns.push(column);
                row.columns.len().saturating_sub(1)
            }
        })
    }

    /// Canonical (table, column) names of a model column.
    fn column(&self, table: &str, column: &str) -> Result<(String, String), Fail> {
        let t = model_table(self.model, table)
            .ok_or_else(|| Fail::Unsupported(format!("unknown table '{table}'")))?;
        let c = t
            .columns
            .iter()
            .find(|c| c.name.same_name(column))
            .ok_or_else(|| Fail::Unsupported(format!("unknown column '{table}'[{column}]")))?;
        Ok((t.name.clone(), c.name.clone()))
    }

    /// A measure by (optional) table and name.
    fn find_measure(&self, table: Option<&str>, name: &str) -> Option<(String, String)> {
        let in_table = |t: &bicraft_model::Table| {
            t.measures
                .iter()
                .find(|m| m.name.same_name(name))
                .map(|m| (t.name.clone(), m.expression.clone()))
        };
        if let Some(found) = table.and_then(|t| model_table(self.model, t)).and_then(in_table) {
            return Some(found);
        }
        self.model.tables.iter().find_map(in_table)
    }

    fn measure(&mut self, table: Option<&str>, name: &str, depth: usize) -> Result<Ir, Fail> {
        if depth > MAX_DEPTH {
            return unsupported("measure references nest too deeply");
        }
        let Some((home, text)) = self.find_measure(table, name) else {
            return unsupported(format!("unknown measure [{name}]"));
        };
        let text = crate::udf::expand_calls(self.model, &text);
        let (expr, diags) = bicraft_dax::parse_expression(&text);
        let errors = diags.iter().any(|d| d.severity == bicraft_dax::Severity::Error);
        let Some(mut expr) = expr.filter(|_| !errors) else {
            return unsupported(format!("measure [{name}] does not parse"));
        };
        bicraft_dax::name_home_table(&mut expr, &home);
        self.expr(&expr, &home, &Env::new(), depth.saturating_add(1))
            .map_err(|e| match e {
                Fail::Unsupported(r) => Fail::Unsupported(format!("measure [{name}]: {r}")),
                other => other,
            })
    }

    fn arg(args: &[Option<Expr>], i: usize) -> Option<&Expr> {
        args.get(i).and_then(Option::as_ref)
    }

    fn expr(&mut self, e: &Expr, home: &str, env: &Env, depth: usize) -> Result<Ir, Fail> {
        if depth > MAX_DEPTH {
            return unsupported("expression nests too deeply");
        }
        let d = depth.saturating_add(1);
        match e {
            Expr::Number { text, .. } => match (text.parse::<i64>(), text.parse::<f64>()) {
                (Ok(n), _) if !whole::is_small(n) => Ok(Ir::Whole(n)),
                (Ok(_), Ok(x)) => Ok(Ir::Const(x)),
                (_, Ok(x)) => Ok(Ir::Decimal(x)),
                _ => unsupported(format!("number `{text}`")),
            },
            Expr::Name { name, .. } => match env.get(&name.to_lowercase()) {
                Some(ir) => Ok(ir.clone()),
                None => unsupported(format!("`{name}` is not a scalar bicraft evaluates")),
            },
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                // inside an iterator's expression, a column of its table is a row value
                let in_row = self
                    .row
                    .as_ref()
                    .map(|(t, _)| t.clone())
                    .filter(|t| table.as_deref().is_some_and(|x| x.eq_ignore_ascii_case(t)));
                if let Some(t) = in_row {
                    let (_, c) = self.column(&t, name)?;
                    let Some(i) = self.row_column(None, c) else {
                        return unsupported("a row column outside an iterator");
                    };
                    return Ok(Ir::Leaf(i));
                }
                if self.row.is_some() {
                    return unsupported(format!("a column of another table inside an iterator ([{name}])"));
                }
                if let Some((t, _)) = self.find_measure(table.as_deref(), name)
                    && table.as_deref().is_none_or(|x| x.eq_ignore_ascii_case(&t))
                {
                    return self.measure(Some(&t), name, d);
                }
                unsupported(format!("a bare column reference [{name}] needs row context"))
            }
            Expr::Column { .. } => unsupported("column variations"),
            Expr::Unary { op, operand, .. } => {
                let inner = self.expr(operand, home, env, d)?;
                match op.as_str() {
                    "-" => Ok(Ir::Neg(Box::new(inner))),
                    "+" => Ok(inner),
                    other => unsupported(format!("operator `{other}`")),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                let op = match op.as_str() {
                    "+" => Op::Add,
                    "-" => Op::Sub,
                    "*" => Op::Mul,
                    "/" => Op::Div,
                    other => return unsupported(format!("operator `{other}`")),
                };
                let l = self.expr(lhs, home, env, d)?;
                let r = self.expr(rhs, home, env, d)?;
                Ok(Ir::Bin(op, Box::new(l), Box::new(r)))
            }
            // (its tree would be as high as the chain is long)
            Expr::Chain { .. } => unsupported("a long chain of operators"),
            Expr::Var { bindings, body, .. } => {
                let mut env = env.clone();
                for b in bindings {
                    let ir = self.expr(&b.value, home, &env, d)?;
                    env.insert(b.name.to_lowercase(), ir);
                }
                self.expr(body, home, &env, d)
            }
            Expr::Call { name, args, .. } => self.call(name, args, home, env, d),
            Expr::Str { .. } => unsupported("text values"),
            Expr::Date { .. } => unsupported("dates"),
            Expr::Bool { .. } => unsupported("logical values"),
            Expr::TableCtor { .. } | Expr::Tuple { .. } => unsupported("table expressions"),
        }
    }

    fn call(
        &mut self,
        name: &str,
        args: &[Option<Expr>],
        home: &str,
        env: &Env,
        d: usize,
    ) -> Result<Ir, Fail> {
        let upper = name.to_ascii_uppercase();
        let n = args.len();
        // inside an iterator's expression, only its per-row arithmetic is evaluated
        if self.row.is_some() {
            return match upper.as_str() {
                "BLANK" if n == 0 => Ok(Ir::Blank),
                "MIN" | "MAX" if n == 2 => self.extreme(&upper, args, home, env, d),
                "DIVIDE" if n == 2 || n == 3 => self.divide(args, home, env, d),
                "RELATED" if n == 1 => self.related(args),
                _ => unsupported(format!("{}() inside an iterator's expression", upper)),
            };
        }
        let agg = match upper.as_str() {
            "SUM" => Some(Agg::Sum),
            "AVERAGE" => Some(Agg::Avg),
            "MIN" if n == 1 => Some(Agg::Min),
            "MAX" if n == 1 => Some(Agg::Max),
            "MEDIAN" => Some(Agg::Median),
            "STDEV.S" => Some(Agg::StdDev),
            "VAR.S" => Some(Agg::Var),
            "STDEV.P" => Some(Agg::StdDevP),
            "VAR.P" => Some(Agg::VarP),
            "COUNT" | "COUNTA" => Some(Agg::Count),
            "COUNTBLANK" => Some(Agg::CountBlank),
            "DISTINCTCOUNT" => Some(Agg::Distinct),
            "DISTINCTCOUNTNOBLANK" => Some(Agg::DistinctNoBlank),
            _ => None,
        };
        if let Some(agg) = agg {
            // A column variation (`T[Date].[Year]`) is left to the general evaluator.
            let Some(Expr::Column {
                table,
                name: col,
                variation: None,
                ..
            }) = Self::arg(args, 0).filter(|_| n == 1)
            else {
                return unsupported(format!("{upper} of something other than a column"));
            };
            let (t, c) = self.column(table.as_deref().unwrap_or(home), col)?;
            return self.leaf(Leaf {
                agg,
                table: t,
                column: Some(c),
                row: None,
                keep: Vec::new(),
            });
        }
        match upper.as_str() {
            "COUNTROWS" => {
                let Some(first) = Self::arg(args, 0).filter(|_| n == 1) else {
                    return unsupported("COUNTROWS without a table");
                };
                // the table's rows, or those a `FILTER(table, …)` keeps
                let (table, keep) = self.table_arg(first)?;
                self.leaf(Leaf {
                    agg: Agg::CountRows,
                    table,
                    column: None,
                    row: None,
                    keep,
                })
            }
            "MIN" | "MAX" if n == 2 => self.extreme(&upper, args, home, env, d),
            "DIVIDE" if n == 2 || n == 3 => self.divide(args, home, env, d),
            "BLANK" if n == 0 => Ok(Ir::Blank),
            "CALCULATE" => self.calculate(args, home, env, d),
            "SUMX" | "AVERAGEX" | "COUNTX" | "COUNTAX" | "MINX" | "MAXX" if n == 2 => {
                self.iterator(&upper, args, home)
            }
            "IF" | "IF.EAGER" if n == 2 || n == 3 => {
                let (Some(c), Some(then)) = (Self::arg(args, 0), Self::arg(args, 1)) else {
                    return unsupported("IF with a missing argument");
                };
                let c = self.cond(c, home, env, d)?;
                let then = self.expr(then, home, env, d)?;
                let other = match Self::arg(args, 2) {
                    Some(x) => self.expr(x, home, env, d)?,
                    None => Ir::Blank,
                };
                Ok(Ir::If(Box::new(c), Box::new(then), Box::new(other)))
            }
            "SWITCH" if n >= 3 => self.switch(args, home, env, d),
            "COALESCE" if n >= 1 => {
                let mut xs = Vec::with_capacity(n);
                for a in args {
                    let Some(a) = a else {
                        return unsupported("COALESCE with a missing argument");
                    };
                    xs.push(self.expr(a, home, env, d)?);
                }
                Ok(Ir::Coalesce(xs))
            }
            _ => unsupported(format!("{upper}() is not evaluated by the preview")),
        }
    }

    /// `SWITCH(value, match, result, …[, else])`, and `SWITCH(TRUE(), condition, result, …)`,
    /// as nested [`Ir::If`]s.
    fn switch(&mut self, args: &[Option<Expr>], home: &str, env: &Env, d: usize) -> Result<Ir, Fail> {
        let Some(first) = Self::arg(args, 0) else {
            return unsupported("SWITCH without a value");
        };
        let on_true = match first {
            Expr::Bool { value, .. } => *value,
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("TRUE") && args.is_empty() => true,
            _ => false,
        };
        let value = if on_true {
            None
        } else {
            let v = self.expr(first, home, env, d)?;
            if !self.numeric(&v) {
                return unsupported("SWITCH on a value that is not a number");
            }
            Some(v)
        };
        let n = args.len();
        let mut arms: Vec<(Pred, Ir)> = Vec::new();
        let mut i = 1usize;
        while i.saturating_add(1) < n {
            let (Some(w), Some(r)) = (Self::arg(args, i), Self::arg(args, i.saturating_add(1))) else {
                return unsupported("SWITCH with a missing argument");
            };
            let p = match &value {
                // a condition's value is TRUE or FALSE: TRUE matches when it holds
                None => self.cond_only(w, home, env, d)?,
                Some(v) => {
                    let w = self.expr(w, home, env, d)?;
                    if !self.numeric(&w) {
                        return unsupported("SWITCH on a value that is not a number");
                    }
                    Pred::Same(Box::new(v.clone()), Box::new(w))
                }
            };
            arms.push((p, self.expr(r, home, env, d)?));
            i = i.saturating_add(2);
        }
        let mut out = match Self::arg(args, i).filter(|_| i < n) {
            Some(x) => self.expr(x, home, env, d)?,
            None => Ir::Blank,
        };
        for (p, r) in arms.into_iter().rev() {
            out = Ir::If(Box::new(p), Box::new(r), Box::new(out));
        }
        Ok(out)
    }

    /// A condition of `IF`: a logical expression, or a number (true unless blank or 0).
    fn cond(&mut self, e: &Expr, home: &str, env: &Env, d: usize) -> Result<Pred, Fail> {
        let made = self.leaves.len();
        match self.cond_only(e, home, env, d) {
            // the aggregations a refused condition made are not read
            Err(Fail::Unsupported(_)) => self.leaves.truncate(made),
            other => return other,
        }
        let ir = self.expr(e, home, env, d)?;
        if !self.numeric(&ir) {
            return unsupported("a condition that is not a number or a comparison of numbers");
        }
        Ok(Pred::Truth(Box::new(ir)))
    }

    /// A logical expression over a group's values: `TRUE()`, `FALSE()`, `NOT`, `AND`/`&&`,
    /// `OR`/`||`, `ISBLANK`, and comparisons of numbers.
    fn cond_only(&mut self, e: &Expr, home: &str, env: &Env, d: usize) -> Result<Pred, Fail> {
        if d > MAX_DEPTH {
            return unsupported("a condition nests too deeply");
        }
        let d1 = d.saturating_add(1);
        match e {
            Expr::Bool { value, .. } => Ok(Pred::Const(*value)),
            Expr::Call { name, args, .. } => {
                let upper = name.to_ascii_uppercase();
                let one = || Self::arg(args, 0).filter(|_| args.len() == 1);
                let two = || match (Self::arg(args, 0), Self::arg(args, 1)) {
                    (Some(a), Some(b)) if args.len() == 2 => Some((a, b)),
                    _ => None,
                };
                match upper.as_str() {
                    "TRUE" | "FALSE" if args.is_empty() => Ok(Pred::Const(upper == "TRUE")),
                    "NOT" => match one() {
                        Some(x) => Ok(Pred::Not(Box::new(self.cond(x, home, env, d1)?))),
                        None => unsupported("NOT without one condition"),
                    },
                    "AND" | "OR" => match two() {
                        Some((a, b)) => {
                            let (a, b) = (self.cond(a, home, env, d1)?, self.cond(b, home, env, d1)?);
                            Ok(if upper == "AND" {
                                Pred::And(Box::new(a), Box::new(b))
                            } else {
                                Pred::Or(Box::new(a), Box::new(b))
                            })
                        }
                        None => unsupported(format!("{upper} without two conditions")),
                    },
                    "ISBLANK" => match one() {
                        Some(x) => Ok(Pred::IsBlank(Box::new(self.expr(x, home, env, d1)?))),
                        None => unsupported("ISBLANK without one value"),
                    },
                    _ => unsupported(format!("{upper}() is not a condition bicraft evaluates")),
                }
            }
            Expr::Binary { op, lhs, rhs, .. } => {
                if op == "&&" || op == "||" {
                    let (a, b) = (self.cond(lhs, home, env, d1)?, self.cond(rhs, home, env, d1)?);
                    return Ok(if op == "&&" {
                        Pred::And(Box::new(a), Box::new(b))
                    } else {
                        Pred::Or(Box::new(a), Box::new(b))
                    });
                }
                let cmp = match op.as_str() {
                    "=" | "<>" => Some(CmpOp::Eq),
                    "<" => Some(CmpOp::Lt),
                    "<=" => Some(CmpOp::Le),
                    ">" => Some(CmpOp::Gt),
                    ">=" => Some(CmpOp::Ge),
                    "==" => None,
                    other => return unsupported(format!("a condition with `{other}`")),
                };
                let a = self.expr(lhs, home, env, d1)?;
                let b = self.expr(rhs, home, env, d1)?;
                if !self.numeric(&a) || !self.numeric(&b) {
                    return unsupported("a comparison of values that are not numbers");
                }
                let (a, b) = (Box::new(a), Box::new(b));
                Ok(match cmp {
                    None => Pred::Same(a, b),
                    Some(c) if op == "<>" => Pred::Not(Box::new(Pred::Cmp(c, a, b))),
                    Some(c) => Pred::Cmp(c, a, b),
                })
            }
            _ => unsupported("an expression that is not a condition"),
        }
    }

    /// Whether a value is always a number or a blank (not a text, a logical value or a date):
    /// the minimum or maximum of a column of another type is not.
    fn numeric(&self, ir: &Ir) -> bool {
        match ir {
            Ir::Const(_) | Ir::Decimal(_) | Ir::Whole(_) | Ir::Blank => true,
            Ir::Leaf(i) => self.leaves.get(*i).is_some_and(|l| match (&l.column, l.agg) {
                (Some(c), Agg::Min | Agg::Max | Agg::Median) if l.row.is_none() => matches!(
                    data_type_name(self.model, &l.table, c).as_str(),
                    "int64" | "double" | "decimal"
                ),
                _ => true,
            }),
            Ir::Neg(x) => self.numeric(x),
            Ir::Bin(_, a, b) | Ir::Min2(a, b) | Ir::Max2(a, b) => self.numeric(a) && self.numeric(b),
            Ir::Divide(a, b, alt) => {
                self.numeric(a) && self.numeric(b) && alt.as_ref().is_none_or(|x| self.numeric(x))
            }
            Ir::If(_, a, b) => self.numeric(a) && self.numeric(b),
            Ir::Coalesce(xs) => xs.iter().all(|x| self.numeric(x)),
        }
    }

    /// `RELATED(Table[Column])` in an iterator's expression: the column of the row a
    /// many-to-one relationship path leads to from the iterated table's row.
    fn related(&mut self, args: &[Option<Expr>]) -> Result<Ir, Fail> {
        let Some(Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        }) = Self::arg(args, 0)
        else {
            return unsupported("RELATED of something other than a column");
        };
        let (t, c) = self.column(t, name)?;
        let Some(from) = self.row.as_ref().map(|(x, _)| x.clone()) else {
            return unsupported("RELATED outside an iterator");
        };
        if t.eq_ignore_ascii_case(&from) {
            return unsupported("RELATED of a column of the iterated table");
        }
        if path(&edges(self.model), &from, &t).is_none() {
            return unsupported(format!(
                "RELATED of '{t}' without a many-to-one relationship from '{from}'"
            ));
        }
        match self.row_column(Some(t), c) {
            Some(i) => Ok(Ir::Leaf(i)),
            None => unsupported("RELATED outside an iterator"),
        }
    }

    /// `MIN(a, b)`/`MAX(a, b)` of two numbers.
    fn extreme(
        &mut self,
        upper: &str,
        args: &[Option<Expr>],
        home: &str,
        env: &Env,
        d: usize,
    ) -> Result<Ir, Fail> {
        let (Some(a), Some(b)) = (Self::arg(args, 0), Self::arg(args, 1)) else {
            return unsupported(format!("{upper} with a missing argument"));
        };
        let a = Box::new(self.expr(a, home, env, d)?);
        let b = Box::new(self.expr(b, home, env, d)?);
        Ok(if upper == "MIN" {
            Ir::Min2(a, b)
        } else {
            Ir::Max2(a, b)
        })
    }

    /// `DIVIDE(a, b[, alternative])`.
    fn divide(&mut self, args: &[Option<Expr>], home: &str, env: &Env, d: usize) -> Result<Ir, Fail> {
        let (Some(a), Some(b)) = (Self::arg(args, 0), Self::arg(args, 1)) else {
            return unsupported("DIVIDE with a missing argument");
        };
        let a = Box::new(self.expr(a, home, env, d)?);
        let b = Box::new(self.expr(b, home, env, d)?);
        let alt = match Self::arg(args, 2) {
            Some(x) => Some(Box::new(self.expr(x, home, env, d)?)),
            None => None,
        };
        Ok(Ir::Divide(a, b, alt))
    }

    /// `CALCULATE(<expression>, <filter>…)`: the aggregations of the expression over the rows of
    /// their table its filters keep.
    fn calculate(&mut self, args: &[Option<Expr>], home: &str, env: &Env, d: usize) -> Result<Ir, Fail> {
        let Some(inner) = Self::arg(args, 0) else {
            return unsupported("CALCULATE without an expression");
        };
        let mut filters: Vec<Cond> = Vec::new();
        let mut table: Option<String> = None;
        let mut named: Vec<(String, String)> = Vec::new();
        for a in args.iter().skip(1).flatten() {
            let (t, conds) = self.row_filters(a, 0)?;
            match &table {
                Some(x) if !x.eq_ignore_ascii_case(&t) => {
                    return unsupported("CALCULATE filters on columns of several tables");
                }
                Some(_) => {}
                None => table = Some(t),
            }
            for cond in conds {
                // A filter argument replaces the context's filters on its column: keeping the
                // rows that hold it is the same only where the context filters nothing of that
                // column (see `blocked`) and no other filter argument names it.
                for o in cond.operands() {
                    let Operand::Col { table: t, column } = o else {
                        return unsupported("a CALCULATE filter without a column");
                    };
                    let key = (t.to_lowercase(), column.to_lowercase());
                    if self.blocked.contains(&key) {
                        return unsupported(format!(
                            "a CALCULATE filter on '{t}'[{column}], a column the visual groups or filters by"
                        ));
                    }
                    if named.contains(&key) || self.keep.iter().any(|c| names(c, &key)) {
                        return unsupported(format!("two filters on '{t}'[{column}]"));
                    }
                    named.push(key);
                }
                filters.push(cond);
            }
        }
        let outer = (self.keep.clone(), self.keep_table.clone());
        self.keep.extend(filters);
        self.keep_table = table.or_else(|| outer.1.clone());
        let result = self.expr(inner, home, env, d);
        self.keep = outer.0;
        self.keep_table = outer.1;
        result
    }

    /// `SUMX(<table>, <expression>)` and its siblings: the aggregation of the expression's value
    /// over the table's rows, or of one of its columns.
    fn iterator(&mut self, upper: &str, args: &[Option<Expr>], home: &str) -> Result<Ir, Fail> {
        let agg = match upper {
            "SUMX" => Agg::Sum,
            "AVERAGEX" => Agg::Avg,
            "COUNTX" | "COUNTAX" => Agg::Count,
            "MINX" => Agg::Min,
            "MAXX" => Agg::Max,
            _ => return unsupported(format!("{upper}() is not evaluated by the preview")),
        };
        let (Some(first), Some(value)) = (Self::arg(args, 0), Self::arg(args, 1)) else {
            return unsupported(format!("{upper} with a missing argument"));
        };
        let (table, keep) = self.table_arg(first)?;
        // a column of the table is the aggregation of that column
        if let Some((t, c)) = self.filter_column(value)
            && t.eq_ignore_ascii_case(&table)
        {
            return self.leaf(Leaf {
                agg,
                table,
                column: Some(c),
                row: None,
                keep,
            });
        }
        let row = self.row_expr(value, &table, home)?;
        self.leaf(Leaf {
            agg,
            table,
            column: None,
            row: Some(row),
            keep,
        })
    }

    /// An iterator's table argument: its name, and the conditions the rows keep for
    /// `FILTER(table, …)`.
    fn table_arg(&mut self, e: &Expr) -> Result<(String, Vec<Cond>), Fail> {
        match e {
            Expr::Name { name, .. } => match model_table(self.model, name) {
                Some(t) => Ok((t.name.clone(), Vec::new())),
                None => unsupported(format!("unknown table '{name}'")),
            },
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") && args.len() == 2 => {
                let Some(Expr::Name { name: t, .. }) = Self::arg(args, 0) else {
                    return unsupported("FILTER of something other than a table");
                };
                let Some(table) = model_table(self.model, t) else {
                    return unsupported(format!("unknown table '{t}'"));
                };
                let Some(pred) = Self::arg(args, 1) else {
                    return unsupported("FILTER without a predicate");
                };
                let (ft, keep) = self.row_filters(pred, 0)?;
                if !ft.eq_ignore_ascii_case(&table.name) {
                    return unsupported(format!("FILTER of '{t}' with a condition on '{ft}'"));
                }
                Ok((table.name.clone(), keep))
            }
            _ => unsupported("a table expression bicraft does not iterate"),
        }
    }

    /// An iterator's expression, compiled over the columns of `table`.
    fn row_expr(&mut self, e: &Expr, table: &str, home: &str) -> Result<Row, Fail> {
        let saved = self.row.replace((
            table.to_string(),
            Row {
                expr: Ir::Blank,
                columns: Vec::new(),
            },
        ));
        let result = self.expr(e, home, &Env::new(), 0);
        let mut row = self.row.take().map(|(_, r)| r).unwrap_or(Row {
            expr: Ir::Blank,
            columns: Vec::new(),
        });
        self.row = saved;
        row.expr = result?;
        if row.columns.is_empty() {
            return unsupported("an iterator over an expression without a column");
        }
        Ok(row)
    }

    /// A filter argument (`CALCULATE`'s and `FILTER`'s): the table its conditions are on, and the
    /// conditions on one column each -- a column compared with a constant (`=`, `<>`, `<`, `<=`,
    /// `>`, `>=`), an `IN` list of constants, `AND`/`&&` of those, or `KEEPFILTERS(…)` around one.
    fn row_filters(&mut self, e: &Expr, depth: usize) -> Result<(String, Vec<Cond>), Fail> {
        if depth > MAX_DEPTH {
            return unsupported("a filter nests too deeply");
        }
        match e {
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("KEEPFILTERS") && args.len() == 1 => {
                match Self::arg(args, 0) {
                    Some(x) => self.row_filters(x, depth.saturating_add(1)),
                    None => unsupported("KEEPFILTERS without a condition"),
                }
            }
            Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("AND") && args.len() == 2 => {
                let (Some(a), Some(b)) = (Self::arg(args, 0), Self::arg(args, 1)) else {
                    return unsupported("AND with a missing condition");
                };
                self.and_filters(a, b, depth)
            }
            Expr::Binary { op, lhs, rhs, .. } if op == "&&" => self.and_filters(lhs, rhs, depth),
            Expr::Binary { op, lhs, rhs, .. } => {
                let cmp = match op.as_str() {
                    "=" => Some(CmpOp::Eq),
                    "<" => Some(CmpOp::Lt),
                    "<=" => Some(CmpOp::Le),
                    ">" => Some(CmpOp::Gt),
                    ">=" => Some(CmpOp::Ge),
                    _ => None,
                };
                if let Some(op) = cmp {
                    let (t, cond) = self.filter_cmp(op, lhs, rhs)?;
                    return Ok((t, vec![cond]));
                }
                match op.as_str() {
                    "<>" => {
                        let (t, cond) = self.filter_cmp(CmpOp::Eq, lhs, rhs)?;
                        Ok((t, vec![Cond::Not(Box::new(cond))]))
                    }
                    "IN" => {
                        let Some((table, column)) = self.filter_column(lhs) else {
                            return unsupported("IN of something other than a column");
                        };
                        let Expr::TableCtor { rows, .. } = rhs.as_ref() else {
                            return unsupported("IN of a list of tuples");
                        };
                        let mut values: Vec<Vec<Val>> = Vec::with_capacity(rows.len());
                        for r in rows {
                            let Some(v) = filter_value(r) else {
                                return unsupported("an IN list with a value that is not a constant");
                            };
                            values.push(vec![v]);
                        }
                        Ok((
                            table.clone(),
                            vec![Cond::In {
                                exprs: vec![Operand::Col { table, column }],
                                rows: values,
                            }],
                        ))
                    }
                    other => unsupported(format!("a filter with `{other}`")),
                }
            }
            _ => unsupported("a filter that is not a column compared with a constant"),
        }
    }

    /// Two filter conditions on the same table, both kept.
    fn and_filters(&mut self, a: &Expr, b: &Expr, depth: usize) -> Result<(String, Vec<Cond>), Fail> {
        let d = depth.saturating_add(1);
        let (ta, mut conds) = self.row_filters(a, d)?;
        let (tb, more) = self.row_filters(b, d)?;
        if !ta.eq_ignore_ascii_case(&tb) {
            return unsupported("a filter on columns of several tables");
        }
        conds.extend(more);
        Ok((ta, conds))
    }

    /// `column <op> constant`.
    fn filter_cmp(&mut self, op: CmpOp, lhs: &Expr, rhs: &Expr) -> Result<(String, Cond), Fail> {
        let Some((table, column)) = self.filter_column(lhs) else {
            return unsupported("a filter that does not compare a column with a constant");
        };
        let Some(right) = filter_value(rhs) else {
            return unsupported("a filter compared with something other than a constant");
        };
        Ok((
            table.clone(),
            Cond::Cmp {
                op,
                left: Operand::Col { table, column },
                right,
            },
        ))
    }

    /// The table and column a filter reads (`Table[Column]`), by canonical name.
    fn filter_column(&self, e: &Expr) -> Option<(String, String)> {
        let Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } = e
        else {
            return None;
        };
        self.column(t, name).ok()
    }
}

/// A filter's constant: a number, a text or `TRUE`/`FALSE`.
fn filter_value(e: &Expr) -> Option<Val> {
    match e {
        Expr::Number { text, .. } => match text.parse() {
            Ok(n) if !whole::is_small(n) => Some(Val::Whole(n)),
            _ => text.parse().ok().map(Val::Num),
        },
        Expr::Str { value, .. } => Some(Val::Text(value.clone())),
        Expr::Bool { value, .. } => Some(Val::Bool(*value)),
        _ => None,
    }
}

/// Whether a condition names (table, column) (`key`, lower-cased).
fn names(c: &Cond, key: &(String, String)) -> bool {
    c.operands().into_iter().any(|o| match o {
        Operand::Col { table, column } => {
            table.eq_ignore_ascii_case(&key.0) && column.eq_ignore_ascii_case(&key.1)
        }
        _ => false,
    })
}

// ---------------------------------------------------------------------------------------------
// values
// ---------------------------------------------------------------------------------------------

/// An evaluated cell.
#[derive(Debug, Clone, PartialEq)]
enum Out {
    Blank,
    Num(f64),
    /// A column value (text, date… from MIN/MAX).
    Cell(CellValue),
    /// The units of an amount past what a Currency holds: Power BI Desktop shows another value (G820).
    Large(Box<i128>),
    /// An aggregation DAX gives an error for: the measure that reads it fails ([`eval`]), one whose
    /// branch taken does not read it has its value.
    Wrong(currency::Wrong),
}

fn as_num(v: &CellValue) -> Option<f64> {
    match v {
        CellValue::Int(n) => Some(*n as f64),
        CellValue::Real(x) | CellValue::DateTime(x) => Some(*x),
        CellValue::Decimal(n) => Some(*n as f64 / 10_000.0),
        CellValue::Bool(_) | CellValue::Text(_) | CellValue::Null => None,
    }
}

fn out_num(o: &Out) -> Option<f64> {
    match o {
        Out::Blank | Out::Wrong(_) => None,
        Out::Num(x) => Some(*x),
        Out::Cell(v) => as_num(v),
        Out::Large(n) => Some(currency::wide_to_f64(**n)),
    }
}

fn num_or_blank(x: Option<f64>) -> Out {
    x.map_or(Out::Blank, Out::Num)
}

/// Evaluates a measure tree for one row: `leaves` are the row's aggregation values and `kinds`
/// their types (Currency results are rounded to 4 decimals as the engine does). An error where
/// DAX gives one.
fn eval(ir: &Ir, leaves: &[Out], kinds: &[Kind]) -> Result<Out, currency::Wrong> {
    Ok(eval_k(ir, leaves, kinds)?.0)
}

/// A Currency value: its units where a double would lose some.
fn currency_out(n: i64) -> Out {
    if currency::is_small(n) {
        Out::Num(currency::to_f64(n))
    } else {
        Out::Cell(CellValue::Decimal(n))
    }
}

/// The amount of `units`, of any size; an error past 128 bits, where what adds them up stops.
fn amount_out(units: Option<i128>) -> Result<Out, currency::Wrong> {
    let units = currency::held(units.ok_or(currency::Wrong::TooLarge)?)?;
    Ok(i64::try_from(units).map_or_else(|_| Out::Large(Box::new(units)), currency_out))
}

/// [`amount_out`] of an aggregation.
fn amount_or_wrong(units: Option<i128>) -> Out {
    amount_out(units).unwrap_or_else(Out::Wrong)
}

/// The units of a Currency value ([`currency_out`]).
fn units_of(o: &Out) -> Option<i64> {
    match o {
        Out::Cell(CellValue::Decimal(n)) => Some(*n),
        o => currency::from_f64(out_num(o)?),
    }
}

/// [`units_of`], of an amount of any size.
fn wide_units_of(o: &Out) -> Option<i128> {
    match o {
        Out::Large(n) => Some(**n),
        o => units_of(o).map(i128::from),
    }
}

/// A side of a Currency operation (blank: the 0 of its type).
fn side_of(o: &Out, kind: Kind) -> Option<currency::Side> {
    use currency::Side;
    Some(match (o, kind) {
        (Out::Blank, Kind::Currency) => Side::Currency(0),
        (Out::Blank, Kind::Int) => Side::Int(0.0),
        (Out::Blank, Kind::Real | Kind::Date) => Side::Real(0.0),
        (Out::Large(n), Kind::Currency) => Side::Wide(**n),
        (o, Kind::Currency) => Side::Currency(units_of(o)?),
        (Out::Cell(CellValue::Int(n)), Kind::Int) => Side::Whole(*n),
        (o, Kind::Int) => Side::Int(out_num(o)?),
        (o, Kind::Real | Kind::Date) => Side::Real(out_num(o)?),
    })
}

/// The result of `a op b` when the operation gives a Currency (`None`: use the double result).
fn currency_op(op: char, a: &Out, ka: Kind, b: &Out, kb: Kind) -> Result<Option<Out>, currency::Wrong> {
    if ka != Kind::Currency && kb != Kind::Currency {
        return Ok(None);
    }
    let blank = |o: &Out| *o == Out::Blank;
    // BLANK * x, BLANK / x and BLANK + BLANK are blank; BLANK + x = x (BLANK counts as the whole
    // number 0)
    let none = match op {
        '+' | '-' => blank(a) && blank(b),
        '*' => blank(a) || blank(b),
        _ => blank(a),
    };
    if none {
        return Ok(None);
    }
    let Some((x, y)) = side_of(a, ka).zip(side_of(b, kb)) else {
        return Ok(None);
    };
    match currency::binary(op, x, y) {
        Some(units) => amount_out(Some(units?)).map(Some),
        None => Ok(None),
    }
}

fn eval_k(ir: &Ir, leaves: &[Out], kinds: &[Kind]) -> Result<(Out, Kind), currency::Wrong> {
    let ev = |x: &Ir| eval_k(x, leaves, kinds);
    Ok(match ir {
        Ir::Const(x) => (Out::Num(*x), Kind::of_value(*x)),
        Ir::Decimal(x) => (Out::Num(*x), Kind::Real),
        Ir::Whole(n) => (whole_out(i128::from(*n)), Kind::Int),
        Ir::Blank => (Out::Blank, Kind::Int),
        Ir::Leaf(i) => match leaves.get(*i) {
            Some(Out::Wrong(w)) => return Err(*w),
            o => (
                o.cloned().unwrap_or(Out::Blank),
                kinds.get(*i).copied().unwrap_or(Kind::Real),
            ),
        },
        Ir::Neg(x) => {
            let (o, k) = ev(x)?;
            let o = match o {
                Out::Cell(CellValue::Int(n)) => whole_out(-i128::from(n)),
                Out::Cell(CellValue::Decimal(n)) => amount_out(i128::from(n).checked_neg())?,
                Out::Large(n) => amount_out(n.checked_neg())?,
                o => num_or_blank(out_num(&o).map(|v| -v)),
            };
            (o, k)
        }
        Ir::Bin(op, a, b) => {
            let ((oa, ka), (ob, kb)) = (ev(a)?, ev(b)?);
            let sides = (&**a, &**b);
            let (a, b) = (out_num(&oa), out_num(&ob));
            let c = match op {
                Op::Add => '+',
                Op::Sub => '-',
                Op::Mul => '*',
                Op::Div => '/',
            };
            let kind = currency::binary_kind(c, ka, kb);
            if let Some(o) = currency_op(c, &oa, ka, &ob, kb)? {
                return Ok((o, kind));
            }
            let out = num_or_blank(match op {
                // BLANK + x = x; BLANK + BLANK = BLANK
                Op::Add | Op::Sub if a.is_none() && b.is_none() => None,
                Op::Add => Some(a.unwrap_or(0.0) + b.unwrap_or(0.0)),
                Op::Sub => Some(a.unwrap_or(0.0) - b.unwrap_or(0.0)),
                // BLANK * x = BLANK
                Op::Mul => a.zip(b).map(|(a, b)| a * b),
                // BLANK / x = BLANK; x / BLANK = x / 0
                Op::Div => a.map(|a| a / b.unwrap_or(0.0)),
            });
            // whole numbers past what a double holds
            if kind == Kind::Int
                && (is_big(&oa) || is_big(&ob) || matches!(out, Out::Num(x) if whole::is_past(x)))
                && !decimal(sides.0)
                && !decimal(sides.1)
                && let Some(o) = whole_op(*op, &oa, &ob)
            {
                return Ok((o, kind));
            }
            (out, kind)
        }
        Ir::Divide(a, b, alt) => {
            let ((oa, ka), (ob, kb)) = (ev(a)?, ev(b)?);
            let (a, b) = (out_num(&oa), out_num(&ob));
            let kind = currency::binary_kind('/', ka, kb);
            match (a, b) {
                (_, None) | (_, Some(0.0)) => match alt {
                    // (of the type of the quotient)
                    Some(x) => of_kind(ev(x)?, Some(kind))?,
                    None => (Out::Blank, kind),
                },
                (None, Some(_)) => (Out::Blank, kind),
                (Some(x), Some(y)) => (
                    currency_op('/', &oa, ka, &ob, kb)?.unwrap_or(Out::Num(x / y)),
                    kind,
                ),
            }
        }
        Ir::Min2(a, b) | Ir::Max2(a, b) => {
            let ((oa, ka), (ob, kb)) = (ev(a)?, ev(b)?);
            let kind = currency::wider(ka, kb);
            if kind == Kind::Int
                && (is_big(&oa) || is_big(&ob))
                && !decimal(a)
                && !decimal(b)
                && let (Some(x), Some(y)) = (whole_of(&oa), whole_of(&ob))
            {
                let least = matches!(ir, Ir::Min2(..));
                return Ok((whole_out(if least { x.min(y) } else { x.max(y) }), kind));
            }
            // (a blank beside an amount is 0)
            let units = |o: &Out| {
                if *o == Out::Blank {
                    Some(0)
                } else {
                    wide_units_of(o)
                }
            };
            if kind == Kind::Currency
                && (oa != Out::Blank || ob != Out::Blank)
                && let (Some(x), Some(y)) = (units(&oa), units(&ob))
            {
                let least = matches!(ir, Ir::Min2(..));
                return Ok((amount_out(Some(if least { x.min(y) } else { x.max(y) }))?, kind));
            }
            let (a, b) = (out_num(&oa), out_num(&ob));
            // MIN/MAX treat BLANK as 0 when the other side is not blank
            let out = num_or_blank(match (a, b) {
                (None, None) => None,
                (a, b) => {
                    let (a, b) = (a.unwrap_or(0.0), b.unwrap_or(0.0));
                    Some(if matches!(ir, Ir::Min2(..)) {
                        a.min(b)
                    } else {
                        a.max(b)
                    })
                }
            });
            (out, kind)
        }
        Ir::If(p, then, other) => {
            let taken = if holds(p, leaves, kinds)? {
                ev(then)?
            } else {
                ev(other)?
            };
            beside_decimal(taken, static_kind(ir, kinds))
        }
        Ir::Coalesce(xs) => {
            let mut taken = (Out::Blank, Kind::Int);
            for x in xs {
                let found = ev(x)?;
                if found.0 != Out::Blank {
                    taken = found;
                    break;
                }
            }
            of_kind(taken, static_kind(ir, kinds))?
        }
    })
}

/// A result that would pass for a whole number, of an expression of type `of`: a decimal number when
/// the expression is one (as `Engine::kind_in` tells the general evaluator).
fn beside_decimal((o, k): (Out, Kind), of: Option<Kind>) -> (Out, Kind) {
    let k = if k == Kind::Int && of == Some(Kind::Real) {
        Kind::Real
    } else {
        k
    };
    (o, k)
}

/// A result of the one type `of` that an expression gives ([`general`]'s `as_type`); `None`: it keeps its own.
fn of_kind((o, k): (Out, Kind), of: Option<Kind>) -> Result<(Out, Kind), currency::Wrong> {
    Ok(match (k, of) {
        (Kind::Currency, Some(Kind::Real)) => (out_num(&o).map_or(Out::Blank, Out::Num), Kind::Real),
        (Kind::Int | Kind::Real, Some(Kind::Currency)) => {
            let units = match whole_of(&o) {
                Some(n) => n.checked_mul(10_000),
                None => out_num(&o).and_then(currency::from_f64).map(i128::from),
            };
            match o {
                Out::Blank => (o, Kind::Currency),
                _ => (amount_out(units)?, Kind::Currency),
            }
        }
        _ => beside_decimal((o, k), of),
    })
}

/// The type of `ir` whatever the row's values; `None`: they decide.
fn static_kind(ir: &Ir, kinds: &[Kind]) -> Option<Kind> {
    let of = |x: &Ir| static_kind(x, kinds);
    match ir {
        Ir::Const(x) => Some(Kind::of_value(*x)),
        Ir::Decimal(_) => Some(Kind::Real),
        Ir::Whole(_) => Some(Kind::Int),
        Ir::Blank => None,
        Ir::Leaf(i) => Some(kinds.get(*i).copied().unwrap_or(Kind::Real)),
        Ir::Neg(x) => of(x),
        Ir::Bin(op, a, b) => {
            let c = match op {
                Op::Add => '+',
                Op::Sub => '-',
                Op::Mul => '*',
                Op::Div => '/',
            };
            Some(currency::binary_kind(c, of(a)?, of(b)?))
        }
        Ir::Divide(a, b, _) => Some(currency::binary_kind('/', of(a)?, of(b)?)),
        Ir::Min2(a, b) | Ir::Max2(a, b) => Some(currency::wider(of(a)?, of(b)?)),
        Ir::If(_, a, b) => match (of(a), of(b)) {
            (Some(Kind::Real), _) | (_, Some(Kind::Real)) => Some(Kind::Real),
            (k, None) if matches!(**b, Ir::Blank) => k,
            (None, k) if matches!(**a, Ir::Blank) => k,
            (a, b) => a.filter(|_| a == b),
        },
        Ir::Coalesce(xs) => {
            let all = xs.iter().filter(|x| !matches!(x, Ir::Blank)).map(of);
            let all: Vec<Option<Kind>> = all.collect();
            if all.contains(&Some(Kind::Real)) {
                return Some(Kind::Real);
            }
            let all = all.into_iter().collect::<Option<Vec<Kind>>>()?;
            let first = *all.first()?;
            if all.iter().all(|k| *k == first) {
                return Some(first);
            }
            let amounts = all.iter().all(|k| matches!(k, Kind::Int | Kind::Currency));
            amounts.then_some(Kind::Currency)
        }
    }
}

/// A result of whole numbers: past 64 bits, the nearest double.
fn whole_out(n: i128) -> Out {
    match i64::try_from(n) {
        Ok(n) if !whole::is_small(n) => Out::Cell(CellValue::Int(n)),
        _ => Out::Num(n as f64),
    }
}

/// Whether `o` is a whole number a double may not hold.
fn is_big(o: &Out) -> bool {
    matches!(o, Out::Cell(CellValue::Int(n)) if !whole::is_small(*n))
}

/// The whole number `o` is, or may be (blank: 0).
fn whole_of(o: &Out) -> Option<i128> {
    match o {
        Out::Blank => Some(0),
        Out::Num(x) => whole::of_f64(*x).map(i128::from),
        Out::Cell(CellValue::Int(n)) => Some(i128::from(*n)),
        Out::Cell(_) | Out::Large(_) | Out::Wrong(_) => None,
    }
}

/// `a op b` of whole numbers (neither blank for a product); `None`: a double's result.
fn whole_op(op: Op, a: &Out, b: &Out) -> Option<Out> {
    let (x, y) = (whole_of(a)?, whole_of(b)?);
    let blank = *a == Out::Blank || *b == Out::Blank;
    Some(whole_out(match op {
        Op::Add => x.checked_add(y)?,
        Op::Sub => x.checked_sub(y)?,
        Op::Mul if !blank => x.checked_mul(y)?,
        Op::Mul | Op::Div => return None,
    }))
}

/// Whether a decimal literal makes a value decimal although it has no fraction (`2.0`): its kind
/// ([`Kind::of_value`]) counts it as whole.
fn decimal(ir: &Ir) -> bool {
    match ir {
        Ir::Decimal(_) => true,
        Ir::Const(_) | Ir::Whole(_) | Ir::Blank | Ir::Leaf(_) => false,
        Ir::Neg(x) => decimal(x),
        Ir::Bin(_, a, b) | Ir::Min2(a, b) | Ir::Max2(a, b) | Ir::If(_, a, b) => decimal(a) || decimal(b),
        Ir::Divide(..) => true,
        Ir::Coalesce(xs) => xs.iter().any(decimal),
    }
}

/// Whether a condition holds for one row's values (`eval`'s `leaves` and `kinds`).
fn holds(p: &Pred, leaves: &[Out], kinds: &[Kind]) -> Result<bool, currency::Wrong> {
    let value = |x: &Ir| eval(x, leaves, kinds);
    // DAX's comparison of two numbers: a blank is 0
    let order = |a: Out, b: Out| {
        if let (Out::Cell(CellValue::Int(x)), Out::Cell(CellValue::Int(y))) = (&a, &b) {
            return x.cmp(y);
        }
        let x = out_num(&a).unwrap_or(0.0);
        let y = out_num(&b).unwrap_or(0.0);
        x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
    };
    Ok(match p {
        Pred::Const(b) => *b,
        Pred::Cmp(op, a, b) => {
            let o = order(value(a)?, value(b)?);
            match op {
                CmpOp::Eq => o.is_eq(),
                CmpOp::Lt => o.is_lt(),
                CmpOp::Le => o.is_le(),
                CmpOp::Gt => o.is_gt(),
                CmpOp::Ge => o.is_ge(),
            }
        }
        Pred::Same(a, b) => match (value(a)?, value(b)?) {
            (Out::Blank, Out::Blank) => true,
            (Out::Blank, _) | (_, Out::Blank) => false,
            (a, b) => order(a, b).is_eq(),
        },
        Pred::IsBlank(a) => value(a)? == Out::Blank,
        Pred::Truth(a) => out_num(&value(a)?).is_some_and(|x| x != 0.0),
        Pred::Not(x) => !holds(x, leaves, kinds)?,
        Pred::And(a, b) => holds(a, leaves, kinds)? && holds(b, leaves, kinds)?,
        Pred::Or(a, b) => holds(a, leaves, kinds)? || holds(b, leaves, kinds)?,
    })
}

/// Days since 1899-12-30 → ISO 8601 (date only at midnight, a fraction of a second kept).
fn ole_to_iso(x: f64) -> Option<String> {
    bicraft_locale::calendar::iso_of_serial(x)
}

fn num_json(x: f64) -> Value {
    if !x.is_finite() {
        Value::Null
    } else if x.fract() == 0.0 && x.abs() < 9.0e15 {
        json!(x as i64)
    } else {
        json!(x)
    }
}

/// The value of a cell: an infinite one is named as [`crate::dax_answer`] names it, as JSON has no
/// number for it and it is no blank.
fn value_json(x: f64) -> Value {
    bicraft_render::infinite_name(x).map_or_else(|| num_json(x), |t| Value::String(t.into()))
}

pub(crate) fn cell_json(v: &CellValue) -> Value {
    match v {
        CellValue::Null => Value::Null,
        CellValue::Int(n) => json!(n),
        CellValue::Real(x) => value_json(*x),
        CellValue::Decimal(n) => num_json(*n as f64 / 10_000.0),
        CellValue::Bool(b) => json!(b),
        CellValue::Text(s) => json!(s),
        CellValue::DateTime(x) => ole_to_iso(*x).map_or(Value::Null, Value::String),
    }
}

/// The cells of which this thread made a row since this was last asked (tests).
#[cfg(test)]
pub(crate) fn rows_made() -> usize {
    general::ROWS_MADE.with(std::cell::Cell::take)
}

/// What an evaluation says of a column of a [`Grid`] of which it made the first rows alone: another row has a value that
/// is no text.
const MIXED: &str = "mixed";

/// The name under which a measure's column has those of its texts that write a date, where it holds other values too: a date's
/// cell is written the same (G611).
pub(crate) const DATED_TEXTS: &str = "texts_like_dates";

/// The texts of `values` that write a date.
fn dated_texts<'a>(values: impl Iterator<Item = &'a Out>) -> std::collections::BTreeSet<&'a str> {
    let like = |s: &&str| {
        let day = s.as_bytes().get(..10).unwrap_or_default();
        let digit = |(i, b): (usize, &u8)| match i {
            4 | 7 => *b == b'-',
            _ => b.is_ascii_digit(),
        };
        day.len() == 10 && day.iter().enumerate().all(digit)
    };
    let texts = values.filter_map(|v| match v {
        Out::Cell(CellValue::Text(s)) => Some(&**s),
        _ => None,
    });
    texts.filter(like).collect()
}

/// Whether some of `values` are not blank, and those are all texts.
fn texts_only<'a>(values: impl Iterator<Item = &'a Out>) -> bool {
    let mut any = false;
    for v in values {
        match v {
            Out::Blank | Out::Cell(CellValue::Null) => {}
            Out::Cell(CellValue::Text(_)) => any = true,
            _ => return false,
        }
    }
    any
}

fn out_json(o: &Out) -> Value {
    match o {
        Out::Blank | Out::Wrong(_) => Value::Null,
        Out::Num(x) => value_json(*x),
        Out::Cell(v) => cell_json(v),
        Out::Large(n) => match currency::wide_whole(**n) {
            Some(n) => json!(n),
            None => num_json(currency::wide_to_f64(**n)),
        },
    }
}

/// Total order for sorting: blank first, then numbers, then text (in a stored column's own order,
/// [`TextOrder::sort_key`]: DAX's order, texts equal under `=` by code points), then bools.
fn compare(lang: TextOrder, a: &Out, b: &Out) -> std::cmp::Ordering {
    compare_keys(&sort_key(lang, a), &sort_key(lang, b))
}

/// What [`compare`] compares a cell by.
fn sort_key(lang: TextOrder, o: &Out) -> SortKey {
    match o {
        Out::Blank | Out::Wrong(_) => (0, (0.0, 0), Vec::new()),
        Out::Num(x) => (1, whole::place_f64(*x), Vec::new()),
        Out::Cell(v) => cell_sort_key(lang, v),
        Out::Large(n) => (1, currency::wide_place(**n), Vec::new()),
    }
}

fn cell_sort_key(lang: TextOrder, v: &CellValue) -> SortKey {
    cell_sort_key_in(lang, v, None)
}

/// [`cell_sort_key`] in the memory of a key no longer needed.
fn cell_sort_key_in(lang: TextOrder, v: &CellValue, spare: sort::Spare<SortKey>) -> SortKey {
    let mut text = spare.map(|k| k.2).unwrap_or_default();
    text.clear();
    let (kind, number) = match v {
        CellValue::Null => (0, (0.0, 0)),
        CellValue::Text(s) => {
            lang.sort_key_into(s, &mut text);
            (2, (0.0, 0))
        }
        CellValue::Bool(b) => (3, (f64::from(u8::from(*b)), 0)),
        CellValue::Int(n) => (1, whole::place(*n)),
        CellValue::Decimal(n) => (1, currency::place(*n)),
        v => (1, whole::place_f64(as_num(v).unwrap_or(0.0))),
    };
    (kind, number, text)
}

/// A cell's [`sort_key`]: its type's rank, its number's place, its text's collation key.
type SortKey = (u8, whole::Place, Vec<u8>);

/// [`sort_key`], but `None` for a NaN, which is in no order with a number ([`number_order`]).
fn total_key(lang: TextOrder, o: &Out) -> Option<SortKey> {
    Some(sort_key(lang, o)).filter(|k| !k.1.0.is_nan())
}

fn compare_keys(ra: &SortKey, rb: &SortKey) -> std::cmp::Ordering {
    ra.0.cmp(&rb.0)
        .then_with(|| number_order(ra.1.0, rb.1.0))
        .then_with(|| ra.1.1.cmp(&rb.1.1))
        .then_with(|| ra.2.cmp(&rb.2))
}

/// The order a sort gives numbers: NaN before them all. Taken as equal to each of them, since it is
/// neither less nor greater, it leaves no order: a sort may then panic, or give one that depends on
/// where the rows were.
fn number_order(a: f64, b: f64) -> std::cmp::Ordering {
    a.partial_cmp(&b).unwrap_or_else(|| b.is_nan().cmp(&a.is_nan()))
}

// ---------------------------------------------------------------------------------------------
// aggregation
// ---------------------------------------------------------------------------------------------

enum Acc {
    /// `exact`: the sum in 1/10 000 units for Currency columns, of whole numbers for theirs
    /// ([`ColView::wholes`]) and for expressions of them.
    Sum {
        sum: bicraft_scan::RealSum,
        n: u64,
        exact: i128,
    },
    Count(u64),
    Distinct(HashSet<u32>),
    Extreme(Option<u32>),
    /// The best value of a computed row value (`MINX`/`MAXX` over an expression, not a code).
    /// A Currency's is its units, beside 0.
    Best(Option<whole::Place>),
    List(Vec<f64>),
    /// A row's value was an error of DAX's (the first one's): so is the aggregation.
    Wrong(currency::Wrong),
}

impl Acc {
    fn new(agg: Agg) -> Acc {
        match agg {
            Agg::Sum | Agg::Avg => Acc::Sum {
                sum: bicraft_scan::RealSum::NEW,
                n: 0,
                exact: 0,
            },
            Agg::Count | Agg::CountBlank | Agg::CountRows => Acc::Count(0),
            Agg::Distinct | Agg::DistinctNoBlank => Acc::Distinct(HashSet::new()),
            Agg::Min | Agg::Max => Acc::Extreme(None),
            Agg::Median | Agg::Percentile(_) | Agg::StdDev | Agg::Var | Agg::StdDevP | Agg::VarP => {
                Acc::List(Vec::new())
            }
        }
    }

    /// [`Acc::new`] for a leaf that aggregates a computed value ([`LeafValue::Expr`]): a
    /// minimum or maximum keeps the value itself, not a code.
    fn new_value(agg: Agg) -> Acc {
        match agg {
            Agg::Min | Agg::Max => Acc::Best(None),
            other => Acc::new(other),
        }
    }
}

/// Per-code facts of the aggregated column.
struct ColView {
    col: Arc<ColData>,
    /// The value of each of `col`'s codes when it is not `col`'s own (`RELATED`: the related
    /// row's value of each key code).
    cells: Option<Vec<CellValue>>,
    nums: Vec<Option<f64>>,
    /// Currency column: each code's value in 1/10 000 units.
    scaled: Option<Vec<i64>>,
    /// Whole-number column whose values, or their sum, a double may not hold: each code's value.
    wholes: Option<Vec<i64>>,
    /// Sort rank of each code (for MIN/MAX).
    rank: Vec<u32>,
}

/// What a view reads of its column's values besides the codes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Read {
    /// Nothing until a value is asked for (a count, a filter).
    Codes,
    /// The number of each code (a sum, an expression).
    Numbers,
    /// And the sort rank of each (a minimum, a maximum).
    Ranks,
}

impl ColView {
    /// The view of `col`'s codes, each one's value taken from `cells` when given.
    fn new(lang: TextOrder, col: Arc<ColData>, cells: Option<Vec<CellValue>>, read: Read) -> Self {
        let mut view = ColView {
            col,
            cells,
            nums: Vec::new(),
            scaled: None,
            wholes: None,
            rank: Vec::new(),
        };
        if read == Read::Codes {
            return view;
        }
        view.nums = view.values().map(|v| as_num(&v)).collect();
        if view.values().any(|v| matches!(*v, CellValue::Decimal(_))) {
            let units = |v: Cow<'_, CellValue>| match v.as_ref() {
                CellValue::Decimal(n) => *n,
                other => as_num(other).and_then(currency::from_f64).unwrap_or(0),
            };
            view.scaled = Some(view.values().map(units).collect());
        }
        view.wholes = whole_values(&view);
        if read == Read::Ranks {
            let cells: Vec<Out> = view.values().map(|v| Out::Cell(v.into_owned())).collect();
            let mut order: Vec<u32> = (0..u32::try_from(cells.len()).unwrap_or(u32::MAX)).collect();
            order.sort_by(|a, b| {
                let cell = |code: &u32| cells.get(*code as usize).unwrap_or(&Out::Blank);
                // (NaN is the greatest: `Engine::end_table`)
                let nan = |code: &u32| {
                    matches!(cell(code), Out::Cell(CellValue::Real(x) | CellValue::DateTime(x)) if x.is_nan())
                };
                nan(a)
                    .cmp(&nan(b))
                    .then_with(|| compare(lang, cell(a), cell(b)))
            });
            let mut rank = vec![0u32; cells.len()];
            for (r, code) in order.iter().enumerate() {
                if let Some(slot) = rank.get_mut(*code as usize) {
                    *slot = u32::try_from(r).unwrap_or(u32::MAX);
                }
            }
            view.rank = rank;
        }
        view
    }

    /// How many codes there are, the blank one included.
    fn len(&self) -> usize {
        self.cells
            .as_ref()
            .map_or_else(|| self.col.values.len(), Vec::len)
    }

    /// The value of `code` (blank past the last).
    fn value(&self, code: u32) -> Cow<'_, CellValue> {
        match &self.cells {
            Some(cells) => cells
                .get(code as usize)
                .map_or(Cow::Owned(CellValue::Null), Cow::Borrowed),
            None => self.col.values.cell(code as usize),
        }
    }

    /// The value of each code.
    fn values(&self) -> impl Iterator<Item = Cow<'_, CellValue>> {
        (0..u32::try_from(self.len()).unwrap_or(u32::MAX)).map(|code| self.value(code))
    }
}

/// [`ColView::wholes`] of a view.
fn whole_values(view: &ColView) -> Option<Vec<i64>> {
    let mut most = 0u64;
    for v in view.values() {
        match *v {
            CellValue::Int(n) => most = most.max(n.unsigned_abs()),
            CellValue::Null => {}
            _ => return None,
        }
    }
    if !whole::is_past(most as f64 * view.col.rows() as f64) {
        return None;
    }
    let of = |v: Cow<'_, CellValue>| match *v {
        CellValue::Int(n) => n,
        _ => 0,
    };
    Some(view.values().map(of).collect())
}

fn add(acc: &mut Acc, agg: Agg, view: Option<&ColView>, code: u32) {
    let num = || view.and_then(|v| v.nums.get(code as usize).copied().flatten());
    match acc {
        Acc::Sum { sum, n, exact } => {
            if let Some(x) = num() {
                sum.add(x);
                *n = n.saturating_add(1);
                if let Some(units) = view
                    .and_then(|v| v.scaled.as_ref().or(v.wholes.as_ref()))
                    .and_then(|s| s.get(code as usize))
                {
                    *exact = exact.saturating_add(i128::from(*units));
                }
            }
        }
        Acc::Count(n) => {
            let counted = match agg {
                Agg::CountRows => true,
                Agg::CountBlank => code == 0,
                _ => code != 0,
            };
            if counted {
                *n = n.saturating_add(1);
            }
        }
        Acc::Distinct(set) => {
            if code != 0 || agg == Agg::Distinct {
                set.insert(code);
            }
        }
        Acc::Extreme(best) => {
            if code == 0 {
                return;
            }
            let Some(v) = view else {
                return;
            };
            let r = v.rank.get(code as usize).copied().unwrap_or(0);
            let better = match best {
                None => true,
                Some(b) => {
                    let rb = v.rank.get(*b as usize).copied().unwrap_or(0);
                    if agg == Agg::Min { r < rb } else { r > rb }
                }
            };
            if better {
                *best = Some(code);
            }
        }
        Acc::List(xs) => {
            if let Some(x) = num() {
                xs.push(x);
            }
        }
        Acc::Best(_) | Acc::Wrong(_) => {}
    }
}

/// The units of an amount in two parts, that compare as it does: what is past their low 62 bits, then those.
fn split_units(n: i128) -> whole::Place {
    let low = i64::try_from(n & ((1 << 62) - 1)).unwrap_or(0);
    ((n >> 62) as f64, low)
}

/// The units [`split_units`] parted.
fn joined_units((high, low): whole::Place) -> Option<i128> {
    (high as i128).checked_mul(1 << 62)?.checked_add(i128::from(low))
}

/// Adds one row's computed value to an aggregation (`SUMX`, `AVERAGEX`, `COUNTX`, `MINX`,
/// `MAXX` over an expression): `value` is blank for a row without one, `kind` the expression's
/// type (a Currency sum is kept exactly, as [`add`] keeps a Currency column's).
fn add_value(acc: &mut Acc, agg: Agg, value: &Out, kind: Kind) {
    let whole = match value {
        Out::Cell(CellValue::Int(n)) => Some(*n),
        _ => None,
    };
    let units = || wide_units_of(value).unwrap_or(0);
    let number = out_num(value);
    match acc {
        Acc::Sum { sum, n, exact } => {
            let Some(x) = number else {
                return;
            };
            sum.add(x);
            *n = n.saturating_add(1);
            if kind == Kind::Currency {
                *exact = exact.saturating_add(units());
            } else if kind == Kind::Int {
                *exact = exact.saturating_add(match whole {
                    Some(n) => i128::from(n),
                    // a result past 64 bits
                    None if whole::is_past(x) => x as i128,
                    None => i128::from(x as i64),
                });
            }
        }
        Acc::Count(n) => {
            if number.is_some() {
                *n = n.saturating_add(1);
            }
        }
        Acc::Best(best) => {
            let Some(x) = number else {
                return;
            };
            let x = match kind {
                Kind::Currency => split_units(units()),
                _ => whole.map_or_else(|| whole::place_f64(x), whole::place),
            };
            let better = match best {
                None => true,
                Some(b) => {
                    // (NaN is the greatest: `Engine::end_table`)
                    let o = match x.0.partial_cmp(&b.0) {
                        Some(o) => o.then_with(|| x.1.cmp(&b.1)),
                        None => x.0.is_nan().cmp(&b.0.is_nan()),
                    };
                    if agg == Agg::Min { o.is_lt() } else { o.is_gt() }
                }
            };
            if better {
                *best = Some(x);
            }
        }
        Acc::Distinct(_) | Acc::Extreme(_) | Acc::List(_) | Acc::Wrong(_) => {}
    }
}

/// Whether an aggregation reads codes only.
fn counts(agg: Agg) -> bool {
    matches!(
        agg,
        Agg::Count | Agg::CountBlank | Agg::Distinct | Agg::DistinctNoBlank | Agg::CountRows
    )
}

/// The type of an aggregation's result (Currency rules, see [`currency`]).
fn leaf_kind(agg: Agg, view: Option<&ColView>) -> Kind {
    if counts(agg) {
        return Kind::Int;
    }
    let currency = view.is_some_and(|v| v.scaled.is_some());
    let whole = view.is_some_and(|v| {
        v.values()
            .all(|x| matches!(*x, CellValue::Int(_) | CellValue::Null))
    });
    match agg {
        Agg::Sum | Agg::Min | Agg::Max if currency => Kind::Currency,
        Agg::Sum | Agg::Min | Agg::Max if whole => Kind::Int,
        Agg::Avg | Agg::Median | Agg::StdDev | Agg::StdDevP if currency => Kind::Currency,
        _ => Kind::Real,
    }
}

/// (`whole`: a sum adds whole numbers, kept exactly.)
fn finish(acc: Acc, agg: Agg, view: Option<&ColView>, kind: Kind, whole: bool) -> Out {
    let currency = kind == Kind::Currency;
    match acc {
        Acc::Sum { n: 0, .. } => Out::Blank,
        // Currency: exact sum; the average rounded half away from zero to 4 decimals.
        Acc::Sum { exact, n, .. } if currency => {
            let units = match agg {
                // (a sum that stopped at the ends of 128 bits has no average)
                Agg::Avg => currency::held(exact)
                    .ok()
                    .and_then(|sum| currency::div_wide(sum, i128::from(n))),
                _ => Some(exact),
            };
            amount_or_wrong(units)
        }
        Acc::Sum { exact, n, .. } if whole => match agg {
            Agg::Avg => Out::Num(exact as f64 / n as f64),
            _ => whole_out(exact),
        },
        Acc::Sum { sum, n, .. } => match agg {
            Agg::Avg => Out::Num(sum.value() / n as f64),
            _ => Out::Num(sum.value()),
        },
        Acc::Count(0) => Out::Blank,
        Acc::Count(n) => Out::Num(n as f64),
        Acc::Distinct(set) if set.is_empty() => Out::Blank,
        Acc::Distinct(set) => Out::Num(set.len() as f64),
        Acc::Extreme(None) => Out::Blank,
        Acc::Extreme(Some(code)) => match view.map(|v| v.value(code)).as_deref() {
            Some(CellValue::Int(n)) => whole_out(i128::from(*n)),
            Some(CellValue::Decimal(n)) => currency_out(*n),
            Some(v) if as_num(v).is_some() && !matches!(v, CellValue::DateTime(_)) => num_or_blank(as_num(v)),
            Some(v) => Out::Cell(v.clone()),
            None => Out::Blank,
        },
        Acc::Wrong(w) => Out::Wrong(w),
        Acc::Best(None) => Out::Blank,
        Acc::Best(Some(units)) if currency => amount_or_wrong(joined_units(units)),
        Acc::Best(Some((_, n))) if whole && n != 0 => whole_out(i128::from(n)),
        Acc::Best(Some((x, _))) => Out::Num(x),
        Acc::List(mut xs) => {
            if xs.is_empty() {
                return Out::Blank;
            }

            match agg {
                Agg::Percentile(nth) => {
                    xs.sort_by(|a, b| number_order(*a, *b));
                    nth.of_sorted(&xs).map_or(Out::Blank, Out::Num)
                }
                Agg::Median => {
                    xs.sort_by(|a, b| number_order(*a, *b));
                    let mid = xs.len() / 2;
                    let hi = xs.get(mid).copied().unwrap_or(0.0);
                    if xs.len() % 2 == 1 {
                        Out::Num(hi)
                    } else {
                        let lo = xs.get(mid.saturating_sub(1)).copied().unwrap_or(hi);
                        let units = |x: f64| currency::from_f64(x).map(i128::from);
                        match units(lo).zip(units(hi)) {
                            // (small enough for a double to hold their units: `leaf_read`)
                            Some((lo, hi)) if currency => {
                                amount_or_wrong(currency::div_wide(lo.saturating_add(hi), 2))
                            }
                            _ => Out::Num((lo + hi) / 2.0),
                        }
                    }
                }
                _ => {
                    // the sample forms divide by n - 1 (blank under two values), the population
                    // forms by n
                    let population = matches!(agg, Agg::StdDevP | Agg::VarP);
                    if xs.is_empty() {
                        return Out::Blank;
                    }
                    // (a sample of one: zero divided by zero, which no Currency holds)
                    if xs.len() == 1 && currency && agg == Agg::StdDev {
                        return Out::Wrong(currency::Wrong::ByZero);
                    }
                    // (amounts in units, small enough for a double to hold them: `leaf_read`)
                    let units = |x: f64| currency::from_f64(x).map_or(x, |n| n as f64);
                    let var = match currency {
                        true => {
                            let units = xs.iter().map(|x| (units(*x), 1));
                            bicraft_scan::variance_of(units, !population).map(currency::of_squares)
                        }
                        false => bicraft_scan::variance_of(xs.iter().map(|x| (*x, 1)), !population),
                    };
                    let var = var.unwrap_or(0.0);
                    Out::Num(match agg {
                        // STDEV.S of Currency is Currency; VAR.S is a double
                        Agg::StdDev | Agg::StdDevP if currency => {
                            return amount_or_wrong(currency::wide_from_f64(var.sqrt()));
                        }
                        Agg::StdDev | Agg::StdDevP => var.sqrt(),
                        _ => var,
                    })
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------------------------
// grouping
// ---------------------------------------------------------------------------------------------

/// How a leaf is read a row at a time (an export's streaming passes, [`Eval::first_groups`] and
/// [`Eval::leaf_accs`]): its columns with their views, the codes its filters keep, and what each
/// row gives its accumulator.
struct LeafRead {
    /// Its columns' views: an iterator's expression columns first.
    views: Vec<ColView>,
    /// Per column: the codes its filters keep (`None`: no filter names it).
    keep: Vec<Option<Vec<bool>>>,
    /// The kinds of the columns its expression reads.
    kinds: Vec<Kind>,
    /// What a row gives the accumulator.
    value: LeafValue,
    /// The leaf's result kind.
    kind: Kind,
    /// Its expression's values are whole numbers, or decimal ones without a fraction ([`decimal`]).
    whole: bool,
}

/// What a leaf's accumulator takes from one row.
#[derive(Debug, Clone, PartialEq)]
enum LeafValue {
    /// The first column's code.
    Code,
    /// One per row (`COUNTROWS`).
    Rows,
    /// An iterator's expression over the row's first columns ([`LeafRead::kinds`] of them).
    Expr(Ir),
}

impl LeafRead {
    /// A fresh accumulator for this leaf.
    fn acc(&self, agg: Agg) -> Acc {
        match self.value {
            LeafValue::Expr(_) => Acc::new_value(agg),
            _ => Acc::new(agg),
        }
    }

    /// The type of the leaf's value.
    fn result(&self, agg: Agg) -> Kind {
        match (agg, self.kind) {
            // (an average of whole numbers is decimal)
            (Agg::Avg, Kind::Int) => Kind::Real,
            (_, kind) => kind,
        }
    }

    /// The leaf's value from its accumulator.
    fn finish(&self, agg: Agg, acc: Acc) -> Out {
        // (a value's own kind: an average's is decimal)
        let whole = match &self.value {
            LeafValue::Expr(ir) => self.whole && !decimal(ir),
            LeafValue::Code => self.views.first().is_some_and(|v| v.wholes.is_some()),
            LeafValue::Rows => false,
        };
        finish(acc, agg, self.views.first(), self.kind, whole)
    }
}

/// A code's value as a row expression reads it: its number, else its cell, else blank.
fn value_of_code(view: &ColView, code: u32) -> Out {
    match view.value(code).as_ref() {
        CellValue::Null => Out::Blank,
        CellValue::Int(n) => whole_out(i128::from(*n)),
        CellValue::Decimal(n) => currency_out(*n),
        v => as_num(v).map_or_else(|| Out::Cell(v.clone()), Out::Num),
    }
}

/// The codes of `read`'s columns for rows `start..start + len`, one vector per column.
fn fill_codes(read: &LeafRead, out: &mut [Vec<u32>], start: usize, len: usize, buf: &mut Vec<u32>) {
    for (view, codes) in read.views.iter().zip(out.iter_mut()) {
        let Some(codes) = codes.get_mut(..len) else {
            continue;
        };
        let src = view.col.codes.col();
        for (o, c) in codes.iter_mut().zip(src.block(start, len, buf)) {
            *o = *c;
        }
    }
}

/// Adds one row's value to a leaf's accumulator, unless one of the leaf's filters removes the
/// row. `codes` are [`fill_codes`]'s for the block, `vals` a scratch of the row's values.
fn add_row(acc: &mut Acc, agg: Agg, read: &LeafRead, codes: &[Vec<u32>], row: usize, vals: &mut Vec<Out>) {
    for (at, keep) in read.keep.iter().enumerate() {
        let Some(keep) = keep else {
            continue;
        };
        let code = codes.get(at).and_then(|c| c.get(row)).copied().unwrap_or(0);
        if !keep.get(code as usize).copied().unwrap_or(false) {
            return;
        }
    }
    match &read.value {
        LeafValue::Rows => add(acc, Agg::CountRows, None, 1),
        LeafValue::Code => {
            let code = codes.first().and_then(|c| c.get(row)).copied().unwrap_or(0);
            add(acc, agg, read.views.first(), code);
        }
        LeafValue::Expr(ir) => {
            vals.clear();
            for (at, view) in read.views.iter().enumerate().take(read.kinds.len()) {
                let code = codes.get(at).and_then(|c| c.get(row)).copied().unwrap_or(0);
                vals.push(value_of_code(view, code));
            }
            match eval_k(ir, vals, &read.kinds) {
                Ok((value, _)) => add_value(acc, agg, &value, read.kind),
                Err(w) if !matches!(acc, Acc::Wrong(_)) => *acc = Acc::Wrong(w),
                Err(_) => {}
            }
        }
    }
}

/// A grouping column.
struct Group {
    table: String,
    column: String,
    data: Arc<ColData>,
}

/// Rows of one table mapped to groups.
struct TableGroups {
    /// Group index of each row.
    row_group: Vec<u32>,
    /// Mixed-radix key of each group.
    keys: Vec<u128>,
}

/// Directed relationship edges usable for grouping: (from table, from column) → (to table, to
/// column), many-to-one (or one-to-one, both ways), active.
fn edges(model: &SemanticModel) -> Vec<(String, String, String, String)> {
    let one = |c: Option<&str>| c.is_none_or(|c| c.eq_ignore_ascii_case("one"));
    let mut out = Vec::new();
    for r in &model.relationships {
        let Relationship {
            from_table,
            from_column,
            to_table,
            to_column,
            ..
        } = r;
        if !r.is_active {
            continue;
        }
        let from_one = r
            .from_cardinality
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("one"));
        if one(r.to_cardinality.as_deref()) && !crate::storage_mode::is_limited(model, r) {
            out.push((
                from_table.clone(),
                from_column.clone(),
                to_table.clone(),
                to_column.clone(),
            ));
            if from_one {
                out.push((
                    to_table.clone(),
                    to_column.clone(),
                    from_table.clone(),
                    from_column.clone(),
                ));
            }
        }
    }
    out
}

/// The table whose rows hold the combinations a visual of columns of `tables` lists: one of them that
/// reaches the others, else the first of the model that reaches them all (a fact table).
fn base_of(
    model: &SemanticModel,
    edges: &[(String, String, String, String)],
    tables: &[&str],
) -> Option<String> {
    let reaches = |t: &str| {
        tables
            .iter()
            .all(|x| x.eq_ignore_ascii_case(t) || path(edges, t, x).is_some())
    };
    let within = tables.iter().copied().find(|t| reaches(t));
    let around = || model.tables.iter().map(|t| t.name.as_str()).find(|t| reaches(t));
    within.or_else(around).map(str::to_string)
}

/// The table whose rows visual `v` lists under `applied`, when it has columns of several tables and nothing
/// else: which combinations exist is that table's to tell, whatever a filter on a value reads ([`listed_with_values`]).
fn listed_table(model: &SemanticModel, v: &Visual) -> Option<String> {
    let mut tables: Vec<&str> = Vec::new();
    for b in &v.fields {
        let FieldRef::Column { table, .. } = &b.field else {
            return None;
        };
        if !tables.iter().any(|t| t.eq_ignore_ascii_case(table)) {
            tables.push(table);
        }
    }
    // (a filter on a value says which of them stay, and lists none itself: `listed_with_values`)
    if tables.len() < 2 {
        return None;
    }
    base_of(model, &edges(model), &tables)
}

/// The shortest chain of edges from `from` to `to` (table names, case-insensitive).
fn path(edges: &[(String, String, String, String)], from: &str, to: &str) -> Option<Vec<usize>> {
    let mut frontier: Vec<(String, Vec<usize>)> = vec![(from.to_lowercase(), Vec::new())];
    let mut seen: HashSet<String> = HashSet::from([from.to_lowercase()]);
    let goal = to.to_lowercase();
    for _ in 0..MAX_HOPS {
        let mut next = Vec::new();
        for (table, hops) in &frontier {
            for (i, e) in edges.iter().enumerate() {
                if e.0.to_lowercase() != *table {
                    continue;
                }
                let target = e.2.to_lowercase();
                let mut h = hops.clone();
                h.push(i);
                if target == goal {
                    return Some(h);
                }
                if seen.insert(target.clone()) {
                    next.push((target, h));
                }
            }
        }
        frontier = next;
    }
    None
}

struct Eval<'c, 'a> {
    ctx: &'c mut Ctx<'a>,
    groups: Vec<Group>,
    edges: Vec<(String, String, String, String)>,
    /// Per table (lower-cased): its groups.
    table_groups: HashMap<String, Arc<TableGroups>>,
    /// Rows the visual's outer filters leave, per table (lower-cased); a table absent or
    /// `None` is not filtered.
    masks: general::Masks,
    /// Under a memory limit, the bytes its groups are estimated to hold, reserved in the
    /// session's pool ([`GROUP_BYTES`] a group); dropped with the evaluation.
    group_charge: Option<bicraft_mem::Reservation>,
    /// What the groups of each table's rows take, under a memory limit ([`Eval::reserve`]).
    held: Vec<bicraft_mem::Reservation>,
    /// Its groups keep their key and accumulators only, not a row of values each (an export's
    /// best rows, [`Eval::best_rows`]): counted at [`TOP_GROUP_BYTES`] each, up to
    /// [`MAX_TOP_GROUPS`].
    compact: bool,
}

/// `row_group` of a row the outer filters hide.
const HIDDEN: u32 = u32::MAX;
/// Most possible group keys [`Eval::table_groups`] numbers through a table of slots (4 bytes
/// each) instead of a hash map: one map entry per row was most of a cold visual's time over a
/// million rows.
const MAX_DENSE_KEYS: usize = 1 << 20;
/// A slot of no group yet (a group number is at most `u32::MAX - 1`).
const NO_GROUP: u32 = u32::MAX;
/// Rows [`Eval::table_groups`] and [`Eval::leaf_values`] read at a time (small in tests, so the
/// tests' tables cross many blocks).
const GROUP_BLOCK: usize = limit(1 << 16, 1000);
/// Most groups the row-by-row evaluator makes for one visual without a memory limit: what it
/// keeps per group (the key, the values of each cell, the row shown) is what grows with the
/// data, not the rows read, which are streamed a block at a time (fewer in tests, over the
/// general evaluator's 20,000). Under a memory limit (`BICRAFT_MEMORY_LIMIT`, docs/dev/memory-and-files.md, "One
/// query's memory")
/// the groups are counted against it instead ([`GROUP_BYTES`] each), as many as it admits.
const MAX_FALLBACK_GROUPS: usize = limit(2_000_000, 50_000);
/// How the error of a visual over [`MAX_FALLBACK_GROUPS`] ends.
const GROUP_CAP: &str = "groups (preview limit)";
/// Bytes one group of the row-by-row evaluator is estimated to hold, counted under a memory
/// limit: its key and index entries, its row of leaf values and of output cells, its
/// accumulators (an estimate for a few fields, not a measure).
const GROUP_BYTES: usize = 512;
/// Groups reserved at a time under a memory limit.
const GROUP_CHARGE_STEP: usize = 1 << 14;
/// Bytes one group of an export's best rows ([`Eval::best_rows`]) is estimated to hold: its key,
/// its index entry and one accumulator, without the rows of values the full grouping keeps.
const TOP_GROUP_BYTES: usize = 128;
/// Most groups an export's best rows make without a memory limit: as many as fit in the memory
/// [`MAX_FALLBACK_GROUPS`] groups of the full grouping are estimated to take.
const MAX_TOP_GROUPS: usize = MAX_FALLBACK_GROUPS / TOP_GROUP_BYTES * GROUP_BYTES;

/// How a row of a grouped table reaches a grouping column's code ([`Eval::reach`]).
struct Reach {
    /// Each relationship hop: its key column on the many side, and the row of the next table
    /// each of that column's codes leads to (`u32::MAX`: none).
    hops: Vec<(Arc<ColData>, Vec<u32>)>,
    /// The grouping column.
    data: Arc<ColData>,
}

impl Reach {
    /// The grouping column's code reached from code `code` of the first hop's key column (blank
    /// when a hop finds no row).
    fn code_of(&self, code: u32) -> u32 {
        self.data.codes.get(self.row_of(code) as usize).unwrap_or(0)
    }

    /// The row of the grouping column reached from code `code` of the first hop's key column
    /// (`u32::MAX`: none).
    fn row_of(&self, code: u32) -> u32 {
        let Some(((_, first), rest)) = self.hops.split_first() else {
            return u32::MAX;
        };
        let mut row = first.get(code as usize).copied().unwrap_or(u32::MAX);
        for (from, target) in rest {
            row = from
                .codes
                .get(row as usize)
                .and_then(|c| target.get(c as usize))
                .copied()
                .unwrap_or(u32::MAX);
        }
        row
    }

    /// Whether some row reaches no row of the grouping column's table.
    fn misses(&self) -> bool {
        self.hops
            .first()
            .is_some_and(|(from, _)| from.codes.iter().any(|c| self.row_of(*c) == u32::MAX))
    }

    /// The grouping column's codes of rows `start..start + out.len()`.
    fn fill(&self, start: usize, out: &mut [u32], buf: &mut Vec<u32>) {
        let len = out.len();
        let Some((first, rest)) = self.hops.split_first() else {
            let codes = self.data.codes.col();
            for (o, c) in out.iter_mut().zip(codes.block(start, len, buf)) {
                *o = *c;
            }
            return;
        };
        let (from, target) = first;
        if from.codes.len() >= start.saturating_add(len) {
            let codes = from.codes.col();
            for (o, c) in out.iter_mut().zip(codes.block(start, len, buf)) {
                *o = target.get(*c as usize).copied().unwrap_or(u32::MAX);
            }
        } else {
            for (i, o) in out.iter_mut().enumerate() {
                *o = from
                    .codes
                    .get(start.saturating_add(i))
                    .and_then(|c| target.get(c as usize))
                    .copied()
                    .unwrap_or(u32::MAX);
            }
        }
        for (from, target) in rest {
            for o in out.iter_mut() {
                *o = from
                    .codes
                    .get(*o as usize)
                    .and_then(|c| target.get(c as usize))
                    .copied()
                    .unwrap_or(u32::MAX);
            }
        }
        for o in out.iter_mut() {
            *o = self.data.codes.get(*o as usize).unwrap_or(0);
        }
    }
}

impl Eval<'_, '_> {
    /// How a row of `table` reaches grouping column `g`'s code: the column itself, or through the
    /// relationships' hops, each as (the hop's key column, the row its codes lead to).
    fn reach(&mut self, table: &str, g: usize, rows: usize) -> Result<Reach, Fail> {
        let Some(group) = self.groups.get(g) else {
            return Err(Fail::Miss(Miss::Error(format!(
                "columns of '{table}' have different lengths"
            ))));
        };
        let (gtable, gcol, gdata) = (group.table.clone(), group.column.clone(), Arc::clone(&group.data));
        self.reach_column(table, &gtable, &gcol, gdata, rows)
    }

    /// How a row of `table` reaches the code of column `gcol` of `gtable` (its data `gdata`):
    /// the column itself, or through the relationships' hops ([`Eval::reach`]).
    fn reach_column(
        &mut self,
        table: &str,
        gtable: &str,
        gcol: &str,
        gdata: Arc<ColData>,
        rows: usize,
    ) -> Result<Reach, Fail> {
        if gtable.eq_ignore_ascii_case(table) {
            if gdata.codes.len() != rows {
                return Err(Fail::Miss(Miss::Error(format!(
                    "columns of '{table}' have different lengths"
                ))));
            }
            return Ok(Reach {
                hops: Vec::new(),
                data: gdata,
            });
        }
        let Some(hops) = path(&self.edges, table, gtable) else {
            return unsupported(format!(
                "no many-to-one relationship path from '{table}' to '{gtable}' (grouping by '{gtable}'[{gcol}])"
            ));
        };
        let mut reach = Reach {
            hops: Vec::with_capacity(hops.len()),
            data: gdata,
        };
        for h in hops {
            let Some((ft, fc, tt, tc)) = self.edges.get(h).cloned() else {
                continue;
            };
            let from = self.ctx.column(&ft, &fc)?;
            let to = self.ctx.column(&tt, &tc)?;
            let keys = store::CodeIndex::making_bytes(to.values.len());
            let bytes = keys.saturating_add(from.values.len().saturating_mul(8));
            let _index = self.reserve(&tt, "match its keys", bytes)?;
            // the first row of each key, then where each code of the many side leads
            let mut row_of_code = vec![u32::MAX; to.values.len()];
            for (r, code) in to.codes.iter().enumerate() {
                if let Some(row) = row_of_code.get_mut(*code as usize)
                    && *code != 0
                    && *row == u32::MAX
                {
                    *row = u32::try_from(r).unwrap_or(u32::MAX);
                }
            }
            let map = general::rels::code_map(self.ctx, &from, &to);
            let target_of_code: Vec<u32> = map
                .iter()
                .map(|code| row_of_code.get(*code as usize).copied().unwrap_or(u32::MAX))
                .collect();
            reach.hops.push((from, target_of_code));
        }
        // a blank row the roles take away groups no row (`preview_eval_rls.rs`): the general
        // evaluator leaves out the rows that would be under it
        let lower = gtable.to_lowercase();
        let hidden = self
            .ctx
            .st
            .security
            .as_ref()
            .is_some_and(|s| s.blank_row_of(&lower) == Some(false) && !s.hidden_blank_of(&lower));
        if hidden && reach.misses() {
            return unsupported(format!(
                "the roles hide the blank row of '{gtable}' that rows of '{table}' group under"
            ));
        }
        Ok(reach)
    }

    fn table_groups(&mut self, table: &str) -> Result<Arc<TableGroups>, Fail> {
        let lower = table.to_lowercase();
        if let Some(t) = self.table_groups.get(&lower) {
            return Ok(Arc::clone(t));
        }
        let rows = self.ctx.rows(table)?;
        // each grouping column's place in the mixed-radix key
        let mut reaches = Vec::with_capacity(self.groups.len());
        let mut radix: u128 = 1;
        for g in 0..self.groups.len() {
            reaches.push((self.reach(table, g, rows)?, radix));
            let card = self.groups.get(g).map_or(1, |gr| gr.data.values.len().max(1)) as u128;
            radix = radix
                .checked_mul(card)
                .ok_or_else(|| Fail::Unsupported("too many grouping columns".into()))?;
        }
        let mask = self.masks.get(&lower).cloned().flatten();
        // a group number per row, and whether the filters keep it
        let held = self.reserve(table, "group its rows", rows.saturating_mul(5))?;
        self.held.push(held);
        // the group of each key: a slot per possible key when they are few (the product of the
        // grouping columns' cardinalities), else a hash map; groups are numbered in first-row
        // order either way
        let mut dense: Option<Vec<u32>> = usize::try_from(radix)
            .ok()
            .filter(|n| *n <= MAX_DENSE_KEYS)
            .map(|n| vec![NO_GROUP; n]);
        let mut index: HashMap<u128, u32, BuildHasherDefault<dq::codes::Mix>> = HashMap::default();
        let mut keys = Vec::new();
        let mut row_group = Vec::with_capacity(rows);
        // the rows a block at a time: the keys of one block are kept, not one per row
        let mut block_keys = vec![0u128; GROUP_BLOCK.min(rows)];
        let mut codes = vec![0u32; GROUP_BLOCK.min(rows)];
        let mut buf = Vec::new();
        let mut start = 0usize;
        while start < rows {
            let len = GROUP_BLOCK.min(rows - start);
            let (Some(bk), Some(cs)) = (block_keys.get_mut(..len), codes.get_mut(..len)) else {
                break;
            };
            bk.fill(0);
            for (reach, radix) in &reaches {
                reach.fill(start, cs, &mut buf);
                for (k, c) in bk.iter_mut().zip(cs.iter()) {
                    *k = k.saturating_add(u128::from(*c).saturating_mul(*radix));
                }
            }
            for (i, &k) in bk.iter().enumerate() {
                let row = start + i;
                if mask
                    .as_ref()
                    .is_some_and(|m| !m.get(row).copied().unwrap_or(false))
                {
                    row_group.push(HIDDEN);
                    continue;
                }
                let next = u32::try_from(keys.len()).unwrap_or(u32::MAX - 1);
                let slot = dense
                    .as_mut()
                    .and_then(|d| usize::try_from(k).ok().and_then(|i| d.get_mut(i)));
                let gi = match slot {
                    Some(s) => {
                        if *s == NO_GROUP {
                            *s = next;
                        }
                        *s
                    }
                    None => *index.entry(k).or_insert(next),
                };
                if gi == next {
                    keys.push(k);
                    self.count_group(table, keys.len())?;
                }
                row_group.push(gi);
            }
            start += len;
        }
        let t = Arc::new(TableGroups { row_group, keys });
        self.table_groups.insert(lower, Arc::clone(&t));
        Ok(t)
    }

    /// Whether a visual may make its `n`-th group of `table`: without a memory limit someone set, at
    /// most [`MAX_FALLBACK_GROUPS`]; under one (the machine's too), as many as the limit admits ([`GROUP_BYTES`] each,
    /// reserved [`GROUP_CHARGE_STEP`] groups at a time), up to the group numbers' range.
    fn count_group(&mut self, table: &str, n: usize) -> Result<(), Fail> {
        let (cap, bytes) = if self.compact {
            (MAX_TOP_GROUPS, TOP_GROUP_BYTES)
        } else {
            (MAX_FALLBACK_GROUPS, GROUP_BYTES)
        };
        let pool = self.ctx.st.memory.pool();
        if pool.chosen().is_none() && n > cap {
            return Err(Fail::Miss(Miss::Error(format!(
                "'{table}' has more than {cap} {GROUP_CAP}"
            ))));
        }
        if pool.limit().is_none() {
            return Ok(());
        }
        if n >= (u32::MAX - 1) as usize {
            return Err(Fail::Miss(Miss::Error(format!(
                "'{table}' has more than {} {GROUP_CAP}",
                u32::MAX - 2
            ))));
        }
        if n % GROUP_CHARGE_STEP != 1 {
            return Ok(());
        }
        let charge = self
            .group_charge
            .get_or_insert_with(|| pool.empty(bicraft_mem::Class::Query));
        charge
            .try_grow(GROUP_CHARGE_STEP.saturating_mul(bytes))
            .map_err(|r| {
                Fail::Miss(Miss::Error(format!(
                    "'{table}' needs more memory than the limit admits ({r}) after {} {GROUP_CAP}",
                    n.saturating_sub(1)
                )))
            })
    }

    /// Reserves `bytes` for this evaluator to `what`, under a memory limit (what the session keeps
    /// gives way first): beyond it the visual is refused as one past a cap on rows is, instead of
    /// the process taking memory it may not have.
    fn reserve(&mut self, table: &str, what: &str, bytes: usize) -> Result<bicraft_mem::Reservation, Fail> {
        let st = &mut *self.ctx.st;
        let mut held = st.memory.pool().empty(bicraft_mem::Class::Query);
        held.grow(bytes, None, &mut |want| st.evict_kept(want))
            .map_err(|r| {
                Fail::Miss(Miss::Error(format!(
                    "'{table}' needs about {} to {what}, {r}: too many {ROW_CAP}",
                    bicraft_mem::size_text(bytes)
                )))
            })?;
        Ok(held)
    }

    /// The value of `leaf` per group key, in first-row order (a `Vec`, not a hash map: the
    /// order rows are first seen in must not depend on hash iteration, or tied sorts and
    /// rendered PNGs would vary from run to run).
    fn leaf_values(&mut self, leaf: &Leaf) -> Result<(Vec<(u128, Out)>, Kind), Fail> {
        let tg = self.table_groups(&leaf.table)?;
        let (accs, read) = self.leaf_accs(leaf, &tg.row_group, tg.keys.len())?;
        let kind = read.result(leaf.agg);
        let values = accs
            .into_iter()
            .zip(&tg.keys)
            .map(|(acc, k)| (*k, read.finish(leaf.agg, acc)))
            .collect();
        Ok((values, kind))
    }

    /// The accumulator of `leaf` per group of its table, `count` of them, `row_group` each row's
    /// group ([`TableGroups`]), and how it is read.
    fn leaf_accs(
        &mut self,
        leaf: &Leaf,
        row_group: &[u32],
        count: usize,
    ) -> Result<(Vec<Acc>, LeafRead), Fail> {
        let read = self.leaf_read(leaf)?;
        for view in &read.views {
            if view.col.rows() != row_group.len() {
                return Err(Fail::Miss(Miss::Error(format!(
                    "columns of '{}' have different lengths",
                    leaf.table
                ))));
            }
        }
        // the accumulators that grow with the rows: sets of codes, half full at worst, and lists
        // of numbers, whose room doubles
        let rows = row_group.len();
        let grown = match leaf.agg {
            Agg::Distinct | Agg::DistinctNoBlank => {
                let card = read.views.first().map_or(1, |v| v.len().max(1));
                rows.min(count.saturating_mul(card)).saturating_mul(10)
            }
            agg if agg.reads_every_value() => rows.saturating_mul(16),
            _ => 0,
        };
        let _grown = self.reserve(&leaf.table, "aggregate its rows", grown)?;
        let mut accs: Vec<Acc> = (0..count).map(|_| read.acc(leaf.agg)).collect();
        // a block of codes at a time: a compressed column is not unpacked whole
        let block = GROUP_BLOCK.min(row_group.len());
        let mut buf = Vec::new();
        let mut codes: Vec<Vec<u32>> = read.views.iter().map(|_| vec![0u32; block]).collect();
        let mut vals = Vec::new();
        for (b, groups) in row_group.chunks(GROUP_BLOCK).enumerate() {
            fill_codes(
                &read,
                &mut codes,
                b.saturating_mul(GROUP_BLOCK),
                groups.len(),
                &mut buf,
            );
            for (i, gi) in groups.iter().enumerate() {
                if let Some(acc) = accs.get_mut(*gi as usize) {
                    add_row(acc, leaf.agg, &read, &codes, i, &mut vals);
                }
            }
        }
        Ok((accs, read))
    }

    /// The view of `RELATED(target[column])` over the rows of `table`: the codes of `table`'s
    /// key column, each one's value looked up once through the relationships' hops.
    fn related_view(&mut self, table: &str, target: &str, column: &str, read: Read) -> Result<ColView, Fail> {
        let data = self.ctx.column(target, column)?;
        let rows = self.ctx.rows(table)?;
        let reach = self.reach_column(table, target, column, Arc::clone(&data), rows)?;
        let Some(((from, _), _)) = reach.hops.split_first() else {
            return unsupported("RELATED of a column of the iterated table");
        };
        let cells: Vec<CellValue> = (0..from.values.len())
            .map(|code| {
                let code = u32::try_from(code).unwrap_or(u32::MAX);
                data.values.cell(reach.code_of(code) as usize).into_owned()
            })
            .collect();
        Ok(ColView::new(
            self.ctx.text_order(),
            Arc::clone(from),
            Some(cells),
            read,
        ))
    }

    /// How a leaf is read a row at a time: its columns with their views, the codes its filters
    /// keep, and what each row gives its accumulator.
    fn leaf_read(&mut self, leaf: &Leaf) -> Result<LeafRead, Fail> {
        // the columns the aggregation reads come first, then those its filters name and nothing
        // else reads (a related table's column: `RELATED` in an iterator's expression)
        let mut names: Vec<(Option<String>, String)> = Vec::new();
        let value = match (&leaf.row, &leaf.column) {
            (Some(row), _) => {
                names.extend(row.columns.iter().cloned());
                LeafValue::Expr(row.expr.clone())
            }
            (None, Some(c)) => {
                names.push((None, c.clone()));
                LeafValue::Code
            }
            (None, None) => LeafValue::Rows,
        };
        // the columns of an iterator's expression, before its filters' columns join them
        let expr = match value {
            LeafValue::Expr(_) => names.len(),
            _ => 0,
        };
        let mut filters: Vec<(Cond, usize)> = Vec::new();
        for cond in &leaf.keep {
            let at = match cond.operands().first() {
                None => return unsupported("a filter without a column"),
                Some(Operand::Col { column, .. }) => {
                    match names.iter().position(|(t, n)| t.is_none() && n.same_name(column)) {
                        Some(i) => i,
                        None => {
                            names.push((None, column.clone()));
                            names.len().saturating_sub(1)
                        }
                    }
                }
                Some(_) => return unsupported("a filter on a measure"),
            };
            filters.push((cond.clone(), at));
        }
        let mut views = Vec::with_capacity(names.len());
        let lang = self.ctx.text_order();
        for (i, (related, name)) in names.iter().enumerate() {
            // the numbers of what is aggregated, not of what a filter alone reads
            let read = match (&value, leaf.agg) {
                (LeafValue::Expr(_), _) if i < expr => Read::Numbers,
                (LeafValue::Code, agg) if i == 0 && !counts(agg) => match agg {
                    Agg::Min | Agg::Max => Read::Ranks,
                    _ => Read::Numbers,
                },
                _ => Read::Codes,
            };
            let source = related.as_deref().unwrap_or(&leaf.table);
            let values = self.ctx.column(source, name)?.values.len();
            let held = self.reserve(
                source,
                "read the values it aggregates",
                values.saturating_mul(match read {
                    Read::Codes => 0,
                    Read::Numbers => 16,
                    // (the values themselves while they are sorted)
                    Read::Ranks => 96,
                }),
            )?;
            self.held.push(held);
            views.push(match related {
                None => ColView::new(lang, self.ctx.column(&leaf.table, name)?, None, read),
                Some(t) => self.related_view(&leaf.table, t, name, read)?,
            });
        }
        // an iterator's arithmetic is numeric: on a text or logical column DAX reports an error,
        // where the doubles here would hold a blank
        if matches!(value, LeafValue::Expr(_))
            && views.iter().take(expr).any(|v| {
                v.values()
                    .any(|x| matches!(*x, CellValue::Text(_) | CellValue::Bool(_)))
            })
        {
            return unsupported("an iterator over a text or logical column");
        }
        // the median of numbers a double may not hold is the general evaluator's
        if leaf.agg == Agg::Median
            && views.first().is_some_and(|v| {
                v.nums
                    .iter()
                    .flatten()
                    .any(|x| v.wholes.is_some() && whole::is_past(*x))
            })
        {
            return unsupported("a median of whole numbers past what a double holds");
        }
        if leaf.agg == Agg::Median
            && views.first().is_some_and(|v| {
                let mut units = v.scaled.iter().flatten();
                units.any(|n| !currency::is_small(*n))
            })
        {
            return unsupported("a median of Currency values past what a double holds");
        }
        // a filter's codes: the ones whose value it keeps
        let mut keep: Vec<Option<Vec<bool>>> = vec![None; names.len()];
        for (cond, at) in filters {
            let Some(view) = views.get(at) else {
                continue;
            };
            let texts = |o: &Operand| match o {
                // (a list of DAX: constants, not members)
                Operand::Col { table, .. } => {
                    let of = general::column_texts(self.ctx.model, table);
                    general::Matched {
                        listed: of,
                        compared: of,
                    }
                }
                _ => general::Matched::default(),
            };
            let Some(cc) = general::CCond::compile(&cond, &|_o: &Operand| Some(0), &texts, lang) else {
                return unsupported("a filter bicraft does not compile");
            };
            let card = view.len().max(1);
            let mut allowed = Vec::with_capacity(card);
            for code in 0..card {
                let code = u32::try_from(code).unwrap_or(u32::MAX);
                allowed.push(cc.holds(&[general::out_v(&value_of_code(view, code))]));
            }
            if let Some(slot) = keep.get_mut(at) {
                match slot {
                    None => *slot = Some(allowed),
                    Some(prev) => {
                        for (p, a) in prev.iter_mut().zip(allowed) {
                            *p &= a;
                        }
                    }
                }
            }
        }
        // the expression's columns' types, then what the aggregation's result is
        let kinds: Vec<Kind> = views
            .iter()
            .take(expr)
            .zip(&names)
            .map(|(v, (t, c))| self.kind_of(Agg::Sum, v, t.as_deref().unwrap_or(&leaf.table), c))
            .collect();
        let kind = match &value {
            // (its type where every value is blank; an error there leaves the types of its parts)
            LeafValue::Expr(_) if counts(leaf.agg) => Kind::Int,
            LeafValue::Expr(ir) => match eval_k(ir, &[], &kinds) {
                Ok((_, kind)) => kind,
                Err(_) => static_kind(ir, &kinds).unwrap_or(Kind::Real),
            },
            LeafValue::Code => match (views.first(), names.first()) {
                (Some(v), Some((_, c))) => self.kind_of(leaf.agg, v, &leaf.table, c),
                _ => leaf_kind(leaf.agg, None),
            },
            LeafValue::Rows => leaf_kind(leaf.agg, None),
        };
        Ok(LeafRead {
            views,
            keep,
            whole: kind == Kind::Int && matches!(value, LeafValue::Expr(_)),
            kinds,
            value,
            kind,
        })
    }

    /// [`leaf_kind`] over the column `t[c]`: a column of blanks has the type the model gives it.
    fn kind_of(&self, agg: Agg, view: &ColView, t: &str, c: &str) -> Kind {
        if counts(agg) || view.values().any(|x| !matches!(*x, CellValue::Null)) {
            return leaf_kind(agg, Some(view));
        }
        match data_type_name(self.ctx.model, t, c).to_ascii_lowercase().as_str() {
            "decimal" => Kind::Currency,
            "int64" => leaf_kind(agg, Some(view)),
            _ => Kind::Real,
        }
    }

    /// A table every grouping column is reachable from (for column-only visuals).
    fn base_table(&self) -> Option<String> {
        let tables: Vec<&str> = self.groups.iter().map(|g| g.table.as_str()).collect();
        base_of(self.ctx.model, &self.edges, &tables)
    }

    /// Group-column values of a key.
    fn decode(&self, key: u128) -> Vec<Out> {
        let mut out = Vec::new();
        self.decode_into(key, &mut out);
        out
    }

    /// [`Eval::decode`] into `out`, emptied first.
    fn decode_into(&self, key: u128, out: &mut Vec<Out>) {
        out.clear();
        let mut rest = key;
        out.extend(self.groups.iter().map(|g| {
            let card = g.data.values.len().max(1) as u128;
            let code = (rest % card) as usize;
            rest /= card;
            value_of(&g.data, code)
        }));
    }

    /// An export's bounded read of a visual of grouping columns only (`rows_per_visual` with
    /// [`PreviewLimits::top_rows`]): the first `n` distinct combinations of the grouping columns
    /// among `table`'s visible rows, in the visual's order (`spec`: grouping column, descending),
    /// each as its values per grouping column, and how many combinations there are in all
    /// (counted up to [`MAX_FALLBACK_GROUPS`]). Each column's values are ranked once in the
    /// order [`finish_data`] sorts them by, so a row's place is a number and at most `n` of them
    /// are kept while the rows stream by. `None` when that order is not a strict order of the
    /// values (two values of a column sort as equal, so the rows' first-seen order would break
    /// the tie) or the ranks do not fit a key: the caller then groups every row, as before.
    fn top_rows(&mut self, table: &str, spec: &[(usize, bool)], n: usize) -> Result<Option<TopRows>, Fail> {
        let order = each_once(spec);
        if n == 0 || order.len() != self.groups.len() {
            return Ok(None);
        }
        let Some(ranked) = self.ranked(&order)? else {
            return Ok(None);
        };
        let rows = self.ctx.rows(table)?;
        let mut reaches = Vec::with_capacity(order.len());
        for (g, _) in &order {
            reaches.push(self.reach(table, *g, rows)?);
        }
        let mask = self.masks.get(&table.to_lowercase()).cloned().flatten();
        // the first `n` keys (a key: the ranks in mixed radix, most significant first), and
        // every key seen while there are at most MAX_FALLBACK_GROUPS
        let mut top: std::collections::BTreeSet<u128> = Default::default();
        let mut seen: Option<HashSet<u128>> = Some(HashSet::new());
        let mut block_keys = vec![0u128; GROUP_BLOCK.min(rows)];
        let mut codes = vec![0u32; GROUP_BLOCK.min(rows)];
        let mut buf = Vec::new();
        let mut start = 0usize;
        while start < rows {
            let len = GROUP_BLOCK.min(rows - start);
            let (Some(bk), Some(cs)) = (block_keys.get_mut(..len), codes.get_mut(..len)) else {
                break;
            };
            if self.ctx.s.is_cancelled() {
                return unsupported(crate::CANCELLED);
            }
            rank_keys(&reaches, &ranked, start, bk, cs, &mut buf);
            for (i, &k) in bk.iter().enumerate() {
                if mask
                    .as_ref()
                    .is_some_and(|m| !m.get(start + i).copied().unwrap_or(false))
                {
                    continue;
                }
                if let Some(s) = seen.as_mut()
                    && s.insert(k)
                    && s.len() > MAX_FALLBACK_GROUPS
                {
                    seen = None;
                }
                if top.len() < n {
                    top.insert(k);
                } else if top.last().is_some_and(|last| k < *last) && top.insert(k) {
                    top.pop_last();
                }
            }
            start += len;
        }
        // fewer than `n`: nothing was left out
        let total = match &seen {
            _ if top.len() < n => Total::All,
            Some(s) => Total::Counted(s.len()),
            None => Total::Over(MAX_FALLBACK_GROUPS),
        };
        let width = self.groups.len();
        let out = top
            .into_iter()
            .map(|key| ranked_values(key, &order, &ranked, width))
            .collect();
        Ok(Some((out, total)))
    }

    /// Per grouping column of `order` (grouping column, descending): its codes ranked in the
    /// order [`finish_data`] sorts its values by ([`rank_columns`]).
    fn ranked(&mut self, order: &[(usize, bool)]) -> Result<Option<Vec<Ranked>>, Fail> {
        let mut cols = Vec::with_capacity(order.len());
        for (g, desc) in order {
            let Some(group) = self.groups.get(*g) else {
                return Ok(None);
            };
            cols.push((
                group.table.clone(),
                group.column.clone(),
                Arc::clone(&group.data),
                *desc,
            ));
        }
        for (table, _, data, _) in &cols {
            if data.derived.get().ranks.get().is_some() {
                continue;
            }
            // its values, read here and not by the threads that sort them, and two numbers each
            let places = data.values.len().saturating_mul(8);
            let bytes = data.values.unread().saturating_add(places);
            let held = self.reserve(table, "order its values", bytes)?;
            self.held.push(held);
            data.values.read().map_err(Fail::Miss)?;
        }
        Ok(rank_columns(self.ctx, &cols))
    }

    /// An export's bounded read of a visual of grouping columns and values (`leaves`, each over
    /// its own table), in an order of its grouping columns only (`spec`, as [`Eval::top_rows`]
    /// takes it): its groups in that order, each as its values per grouping column and its
    /// leaves' values, handed to `row` until it returns `false`. The groups are found `m` at a
    /// time while each table's rows stream by, each with its accumulators, so neither every group
    /// nor every group's values are kept: a group among the first `m` keys of a table is among the
    /// first `m` of the rows read so far, so it is kept from its first row on, and a group among
    /// the first `m` of every table's groups is among the first `m` of each table that has it.
    /// Another pass reads the next ones (twice as many) when `row` wants more. `Some(true)` when
    /// every group was handed over, `Some(false)` when `row` stopped first, `None` when the order
    /// is not strict ([`Eval::ranked`]): the caller then groups every row.
    fn first_groups(
        &mut self,
        spec: &[(usize, bool)],
        leaves: &[Leaf],
        n: usize,
        row: &mut TakeGroup<'_>,
    ) -> Result<Option<bool>, Fail> {
        let order = each_once(spec);
        if n == 0 || order.len() != self.groups.len() {
            return Ok(None);
        }
        let Some(ranked) = self.ranked(&order)? else {
            return Ok(None);
        };
        // the leaves by table, in the order of their first leaf
        let mut passes: Vec<GroupPass> = Vec::new();
        for (li, leaf) in leaves.iter().enumerate() {
            match passes
                .iter_mut()
                .find(|p| p.table.eq_ignore_ascii_case(&leaf.table))
            {
                Some(p) => p.leaves.push(li),
                None => {
                    let rows = self.ctx.rows(&leaf.table)?;
                    let mut reaches = Vec::with_capacity(order.len());
                    for (g, _) in &order {
                        reaches.push(self.reach(&leaf.table, *g, rows)?);
                    }
                    let mask = self.masks.get(&leaf.table.to_lowercase()).cloned().flatten();
                    passes.push(GroupPass {
                        table: leaf.table.clone(),
                        rows,
                        reaches,
                        mask,
                        leaves: vec![li],
                        reads: Vec::new(),
                    });
                }
            }
        }
        for p in &mut passes {
            for li in &p.leaves {
                let Some(leaf) = leaves.get(*li) else {
                    continue;
                };
                let read = self.leaf_read(leaf)?;
                if read.views.iter().any(|v| v.col.rows() != p.rows) {
                    return Err(Fail::Miss(Miss::Error(format!(
                        "columns of '{}' have different lengths",
                        p.table
                    ))));
                }
                p.reads.push(read);
            }
        }
        // each leaf's read and its place in its table's pass
        let mut at: Vec<(usize, usize)> = vec![(0, 0); leaves.len()];
        for (pi, p) in passes.iter().enumerate() {
            for (k, li) in p.leaves.iter().enumerate() {
                if let Some(slot) = at.get_mut(*li) {
                    *slot = (pi, k);
                }
            }
        }
        let read_of = |li: usize| at.get(li).and_then(|(pi, k)| passes.get(*pi)?.reads.get(*k));
        let kinds: Vec<Kind> = (0..leaves.len())
            .zip(leaves)
            .map(|(li, l)| read_of(li).map_or(Kind::Real, |r| r.result(l.agg)))
            .collect();
        let width = self.groups.len();
        let mut after: Option<u128> = None;
        let mut m = first_batch(n);
        loop {
            // each table's first `m` keys after `after`, then the first `m` of them all
            let mut more = false;
            let mut tops = Vec::with_capacity(passes.len());
            for p in &passes {
                let stop = || self.ctx.s.is_cancelled();
                let Some((top, rest)) = p.first_keys(leaves, &ranked, after, m, &stop) else {
                    return unsupported(crate::CANCELLED);
                };
                more |= rest;
                tops.push(top);
            }
            let mut keys: std::collections::BTreeSet<u128> =
                tops.iter().flat_map(|t| t.keys().copied()).collect();
            while keys.len() > m {
                keys.pop_last();
                more = true;
            }
            let last = keys.last().copied();
            for key in keys {
                let outs: Vec<Out> = (0..leaves.len())
                    .map(|li| {
                        let (Some((pi, k)), Some(leaf)) = (at.get(li), leaves.get(li)) else {
                            return Out::Blank;
                        };
                        let acc = tops
                            .get_mut(*pi)
                            .and_then(|t| t.get_mut(&key))
                            .and_then(|accs| accs.get_mut(*k))
                            .map(|a| std::mem::replace(a, Acc::Count(0)));
                        match (acc, read_of(li)) {
                            (Some(acc), Some(read)) => read.finish(leaf.agg, acc),
                            _ => Out::Blank,
                        }
                    })
                    .collect();
                if !row(&ranked_values(key, &order, &ranked, width), &outs, &kinds)? {
                    return Ok(Some(false));
                }
            }
            if !more || last.is_none() {
                return Ok(Some(true));
            }
            after = last;
            m = m.saturating_mul(2);
        }
    }

    /// An export's best rows of a visual of grouping columns and values whose values all
    /// aggregate rows of `table` (`leaves`), in any order: every group is aggregated, keeping
    /// only its key and accumulators ([`TOP_GROUP_BYTES`], up to [`MAX_TOP_GROUPS`] groups),
    /// then each group's row is made (`row`: from its values per grouping column and its leaves'
    /// values; `None` for a row not shown) and only the first `n` rows in the visual's order are
    /// kept (`sorter`): the rows are sorted and cut each time `2n` of them are held, which keeps
    /// the first `n` a stable sort of every row would. The rows kept, sorted, and how many rows
    /// there are in all.
    fn best_rows(
        &mut self,
        table: &str,
        leaves: &[Leaf],
        n: usize,
        sorter: &Sorter,
        row: &MakeRow<'_>,
    ) -> Result<(Vec<Vec<Out>>, usize), Fail> {
        self.compact = true;
        let tg = self.table_groups(table);
        self.compact = false;
        let tg = tg?;
        let mut accs = Vec::with_capacity(leaves.len());
        let mut reads = Vec::with_capacity(leaves.len());
        for leaf in leaves {
            let (a, r) = self.leaf_accs(leaf, &tg.row_group, tg.keys.len())?;
            accs.push(a.into_iter());
            reads.push(r);
        }
        let kinds: Vec<Kind> = reads.iter().zip(leaves).map(|(r, l)| r.result(l.agg)).collect();
        let flush = best_flush(n);
        let mut kept: Vec<Vec<Out>> = Vec::new();
        let mut total = 0usize;
        for key in &tg.keys {
            let outs: Vec<Out> = accs
                .iter_mut()
                .zip(leaves)
                .zip(&reads)
                .map(|((a, l), r)| a.next().map_or(Out::Blank, |acc| r.finish(l.agg, acc)))
                .collect();
            let Some(r) = row(&self.decode(*key), &outs, &kinds)? else {
                continue;
            };
            total = total.saturating_add(1);
            kept.push(r);
            if kept.len() >= flush {
                sorter.sort(&mut kept);
                kept.truncate(n);
            }
        }
        sorter.sort(&mut kept);
        kept.truncate(n);
        Ok((kept, total))
    }
}

/// One table's streaming pass of [`Eval::first_groups`]: how its rows reach the grouping
/// columns, the rows the outer filters leave, and its leaves (indexes) with their reads.
struct GroupPass {
    table: String,
    rows: usize,
    reaches: Vec<Reach>,
    mask: Option<Arc<Vec<bool>>>,
    leaves: Vec<usize>,
    reads: Vec<LeafRead>,
}

impl GroupPass {
    /// The first `m` keys of this table's visible rows after `after` (keys: ranks in the visual's
    /// order, [`rank_keys`]), each with its leaves' accumulators, and whether keys were left out;
    /// `None` once `stop` says so.
    fn first_keys(
        &self,
        leaves: &[Leaf],
        ranked: &[Ranked],
        after: Option<u128>,
        m: usize,
        stop: &dyn Fn() -> bool,
    ) -> Option<(std::collections::BTreeMap<u128, Vec<Acc>>, bool)> {
        let block = GROUP_BLOCK.min(self.rows);
        let mut block_keys = vec![0u128; block];
        let mut codes = vec![0u32; block];
        let mut leaf_codes: Vec<Vec<Vec<u32>>> = self
            .reads
            .iter()
            .map(|r| r.views.iter().map(|_| vec![0u32; block]).collect())
            .collect();
        let mut buf = Vec::new();
        let mut vals = Vec::new();
        let mut top: std::collections::BTreeMap<u128, Vec<Acc>> = Default::default();
        let mut more = false;
        let mut start = 0usize;
        while start < self.rows {
            let len = block.min(self.rows - start);
            let (Some(bk), Some(cs)) = (block_keys.get_mut(..len), codes.get_mut(..len)) else {
                break;
            };
            if stop() {
                return None;
            }
            rank_keys(&self.reaches, ranked, start, bk, cs, &mut buf);
            for (read, lc) in self.reads.iter().zip(leaf_codes.iter_mut()) {
                fill_codes(read, lc, start, len, &mut buf);
            }
            for (i, &k) in bk.iter().enumerate() {
                if self
                    .mask
                    .as_ref()
                    .is_some_and(|m| !m.get(start + i).copied().unwrap_or(false))
                    || after.is_some_and(|a| k <= a)
                {
                    continue;
                }
                if top.len() >= m && top.last_key_value().is_some_and(|(last, _)| k > *last) {
                    more = true;
                    continue;
                }
                if let std::collections::btree_map::Entry::Vacant(e) = top.entry(k) {
                    e.insert(
                        self.reads
                            .iter()
                            .zip(&self.leaves)
                            .map(|(r, li)| r.acc(leaves.get(*li).map_or(Agg::CountRows, |l| l.agg)))
                            .collect(),
                    );
                    if top.len() > m {
                        top.pop_last();
                        more = true;
                    }
                }
                let Some(accs) = top.get_mut(&k) else {
                    continue;
                };
                for (((acc, read), li), codes) in accs
                    .iter_mut()
                    .zip(&self.reads)
                    .zip(&self.leaves)
                    .zip(&leaf_codes)
                {
                    let Some(leaf) = leaves.get(*li) else {
                        continue;
                    };
                    add_row(acc, leaf.agg, read, codes, i, &mut vals);
                }
            }
            start += len;
        }
        Some((top, more))
    }
}

/// How many groups [`Eval::first_groups`] reads in its first pass for `n` rows: a quarter more,
/// for groups whose values are blank (fewer in tests, so the tests cross several passes).
#[cfg(not(test))]
fn first_batch(n: usize) -> usize {
    n.saturating_add(1).saturating_add(n / 4).max(64)
}
#[cfg(test)]
fn first_batch(n: usize) -> usize {
    (n / 3).max(64)
}

/// How many rows [`Eval::best_rows`] holds before it sorts them and keeps the first `n` (fewer
/// over `n` in tests, so the tests cut many times).
#[cfg(not(test))]
fn best_flush(n: usize) -> usize {
    n.saturating_mul(2).max(1024)
}
#[cfg(test)]
fn best_flush(n: usize) -> usize {
    n.saturating_add(1000)
}

/// What [`Eval::first_groups`] hands each group to (its values per grouping column, its leaves'
/// values and their kinds); `false` stops it.
type TakeGroup<'f> = dyn FnMut(&[Out], &[Out], &[Kind]) -> Result<bool, Fail> + 'f;

/// A group's row from its values per grouping column, its leaves' values and their kinds; `None`
/// for a row the visual does not show ([`Eval::best_rows`]).
type MakeRow<'f> = dyn Fn(&[Out], &[Out], &[Kind]) -> Result<Option<Vec<Out>>, Fail> + 'f;

/// A grouping column's codes ranked in a visual's order ([`Eval::ranked`]): the rank of each code and
/// the code of each rank, and the column.
type Ranked = (store::Places, Arc<ColData>);

/// Each grouping column of `spec` (grouping column, descending) once, most significant first.
fn each_once(spec: &[(usize, bool)]) -> Vec<(usize, bool)> {
    let mut order: Vec<(usize, bool)> = Vec::new();
    for (g, desc) in spec {
        if !order.iter().any(|o| o.0 == *g) {
            order.push((*g, *desc));
        }
    }
    order
}

/// Per column of `cols` (table, column, its data, descending): its codes ranked in the order
/// [`finish_data`] sorts its values by ([`Ranked`]). `None` when that order is not strict (two
/// values sort as equal) or the ranks of every column do not fit a key.
fn rank_columns(ctx: &mut Ctx<'_>, cols: &[(String, String, Arc<ColData>, bool)]) -> Option<Vec<Ranked>> {
    let (ranked, strict) = ranks_of(ctx, cols, true)?;
    strict.then_some(ranked)
}

/// [`rank_columns`] when values may tie: the codes of values that sort as equal share a rank
/// (the code of a rank is then one of them), and whether no two values of a column tie. `None`
/// when the ranks of every column do not fit a key.
fn rank_classes(
    ctx: &mut Ctx<'_>,
    cols: &[(String, String, Arc<ColData>, bool)],
) -> Option<(Vec<Ranked>, bool)> {
    ranks_of(ctx, cols, false)
}

/// [`rank_classes`], and whether the ranks of every column fit a key; `None` when a column has more values than codes.
fn rank_each(
    ctx: &mut Ctx<'_>,
    cols: &[(String, String, Arc<ColData>, bool)],
) -> Option<(Vec<Ranked>, bool, bool)> {
    ranks_each(ctx, cols, false)
}

/// [`rank_classes`]; `one_blank`: the codes of a column's blank are one value, which is no tie.
fn ranks_of(
    ctx: &mut Ctx<'_>,
    cols: &[(String, String, Arc<ColData>, bool)],
    one_blank: bool,
) -> Option<(Vec<Ranked>, bool)> {
    let card = |c: &(String, String, Arc<ColData>, bool)| c.2.values.len().max(1) as u128;
    // (looked at first: nothing is ranked for columns that fit no key)
    cols.iter().try_fold(1u128, |span, c| span.checked_mul(card(c)))?;
    let (ranked, strict, _) = ranks_each(ctx, cols, one_blank)?;
    Some((ranked, strict))
}

/// [`rank_each`]; `one_blank`: as [`ranks_of`] takes it.
fn ranks_each(
    ctx: &mut Ctx<'_>,
    cols: &[(String, String, Arc<ColData>, bool)],
    one_blank: bool,
) -> Option<(Vec<Ranked>, bool, bool)> {
    let (lang, texts) = (ctx.text_order(), crate::datasrc::relationship_keys(ctx.model));
    let mut ranked: Vec<Ranked> = Vec::with_capacity(cols.len());
    let mut strict = true;
    let mut span = Some(1u128);
    for (t, c, data, desc) in cols {
        let card = data.values.len();
        u32::try_from(card).ok()?;
        let (places, shared) = match sort_by_map(ctx, t, c) {
            Some(by) => {
                let (rank, codes, shared) = place_codes(card, |code, _| {
                    let o = value_of(data, code);
                    sort_key(lang, out_key(&o, &texts).and_then(|k| by.get(&k)).unwrap_or(&o))
                });
                (Arc::new((rank, codes)), shared.map(Arc::new))
            }
            None => column_places(lang, data),
        };
        let (places, shared) = match shared {
            Some(rank) if one_blank && only_blanks_tie(&rank, data) => (blanks_as_one(&places, data), None),
            shared => (places, shared),
        };
        strict &= shared.is_none();
        let rank = shared.as_deref().unwrap_or(&places.0);
        let ranks = match (*desc, &shared) {
            (false, None) => places,
            (false, Some(_)) => Arc::new((rank.clone(), places.1.clone())),
            (true, _) => {
                let last = rank.iter().max().copied().unwrap_or(0);
                let mirrored = rank.iter().map(|r| last.saturating_sub(*r)).collect();
                Arc::new((mirrored, places.1.iter().rev().copied().collect()))
            }
        };
        span = span.and_then(|s| s.checked_mul(card.max(1) as u128));
        ranked.push((ranks, Arc::clone(data)));
    }
    Some((ranked, strict, span.is_some()))
}

/// Whether the codes of `data` that share a rank in `rank` are its blanks' alone: a column read from a file with a
/// blank in some row has a second code for it.
fn only_blanks_tie(rank: &[u32], data: &ColData) -> bool {
    let different = rank
        .iter()
        .max()
        .map_or(0, |last| (*last as usize).saturating_add(1));
    let blanks = data.blank_codes();
    let blank = blanks.first().and_then(|c| rank.get(*c));
    // (the blanks tie, and as many codes share a rank as there are blanks past the first)
    blanks.iter().all(|c| rank.get(*c) == blank)
        && rank.len().saturating_sub(different) == blanks.len().saturating_sub(1)
}

/// Whether two values of `data` share a rank in `rank`, the codes of its blank being one.
fn values_tie(rank: &[u32], data: &ColData) -> bool {
    let last = rank.iter().max().map_or(0, |last| *last as usize);
    last.saturating_add(1) < rank.len() && !only_blanks_tie(rank, data)
}

/// `places` with every blank of `data` at the place of the first one: rows blank by either code are one.
fn blanks_as_one(places: &store::Places, data: &ColData) -> store::Places {
    let (mut rank, codes) = (places.0.clone(), places.1.clone());
    let blanks = data.blank_codes();
    let first = blanks.iter().filter_map(|c| rank.get(*c)).min().copied();
    for c in blanks {
        if let (Some(r), Some(first)) = (rank.get_mut(c), first) {
            *r = first;
        }
    }
    Arc::new((rank, codes))
}

/// The value of a column's code.
fn value_of(data: &ColData, code: usize) -> Out {
    match data.values.cell(code).into_owned() {
        CellValue::Null => Out::Blank,
        v => Out::Cell(v),
    }
}

/// The codes of a column in the order of its values ([`sort_key`], ties by code), computed once
/// per decoded column and kept with it (made again when the model's language changed since): the
/// place of each code and the code at each place; and, when two values sort as equal, the rank of
/// each code among the different ones.
fn column_places(lang: TextOrder, d: &ColData) -> (store::Places, Option<Arc<Vec<u32>>>) {
    let make = || {
        let card = if d.values.ready() { d.values.len() } else { 0 };
        #[cfg(test)]
        some_ranks::ORDERED.with(|n| n.set(n.get().saturating_add(card)));
        let (rank, codes, shared) = match sort::numbers(card, |code| d.values.with(code, a_number)) {
            Some((codes, tied)) => places_of(codes, tied),
            None => place_codes(card, |code, spare| {
                d.values.with(code, |v| cell_sort_key_in(lang, v, spare))
            }),
        };
        (lang, Arc::new((rank, codes)), shared.map(Arc::new))
    };
    let mut kept = d.derived.get().ranks.once(make).clone();
    if kept.0 != lang {
        kept = make();
        d.derived.set_ranks(kept.clone());
    }
    (kept.1, kept.2)
}

/// Codes `0..card` in the order of their keys, ties by code: the place of each, the code at each
/// place and, when two keys are equal, the rank of each among the different keys. The keys are
/// made by blocks on the scan pool, never all held at once.
fn place_codes(
    card: usize,
    key: impl Fn(usize, sort::Spare<SortKey>) -> SortKey + Sync,
) -> (Vec<u32>, Vec<u32>, Option<Vec<u32>>) {
    let codes = sort::ordered_reusing(card, &key, compare_keys);
    let tied = sort::ties(&codes, &key, compare_keys);
    places_of(codes, tied)
}

/// A value of a column as one of its numbers ([`sort::numbers`]), as [`cell_sort_key`] orders them.
fn a_number(v: &CellValue) -> Option<sort::Number> {
    match v {
        CellValue::Null => Some(sort::Number::Blank),
        CellValue::Int(n) => Some(sort::Number::Whole(*n)),
        // (its double may be its neighbour's)
        CellValue::Decimal(n) => Some(sort::Number::Amount(*n)),
        v => as_num(v).map(sort::Number::Real),
    }
}

/// What [`place_codes`] gives of the codes in order, `tied` saying which have the key of the one before.
fn places_of(codes: Vec<u32>, tied: Vec<bool>) -> (Vec<u32>, Vec<u32>, Option<Vec<u32>>) {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    let card = codes.len();
    if !tied.contains(&true) {
        // (each code once: the threads write to places of their own)
        let place: Vec<AtomicU32> = (0..card).map(|_| AtomicU32::new(0)).collect();
        let each = card.div_ceil(PLACED_AT_ONCE);
        let done = bicraft_scan::pool::run(each, |part| {
            let from = part.saturating_mul(PLACED_AT_ONCE);
            let some = codes.iter().skip(from).take(PLACED_AT_ONCE);
            for (at, code) in (from as u32..).zip(some) {
                if let Some(place) = place.get(*code as usize) {
                    place.store(at, Relaxed);
                }
            }
        });
        if done {
            return (
                place.into_iter().map(AtomicU32::into_inner).collect(),
                codes,
                None,
            );
        }
    }
    let (mut place, mut rank) = (vec![0u32; card], vec![0u32; card]);
    let (mut next, mut ties) = (0u32, false);
    for ((at, code), tied) in (0u32..).zip(&codes).zip(tied) {
        if tied {
            ties = true;
        } else if at > 0 {
            next = next.saturating_add(1);
        }
        if let (Some(p), Some(r)) = (place.get_mut(*code as usize), rank.get_mut(*code as usize)) {
            (*p, *r) = (at, next);
        }
    }
    (place, codes, ties.then_some(rank))
}

/// The codes whose places a task writes.
const PLACED_AT_ONCE: usize = 1 << 16;

/// The keys of rows `start..start + keys.len()` (`codes` as long, a scratch): each row's ranks
/// ([`Ranked`]) of the grouping columns it reaches (`reaches`) in mixed radix, most significant
/// first, so keys sort as the rows do.
fn rank_keys(
    reaches: &[Reach],
    ranked: &[Ranked],
    start: usize,
    keys: &mut [u128],
    codes: &mut [u32],
    buf: &mut Vec<u32>,
) {
    keys.fill(0);
    for (reach, (ranks, _)) in reaches.iter().zip(ranked) {
        let rank = &ranks.0;
        reach.fill(start, codes, buf);
        let card = rank.len().max(1) as u128;
        for (k, c) in keys.iter_mut().zip(codes.iter()) {
            let r = rank.get(*c as usize).copied().unwrap_or(0);
            *k = k.saturating_mul(card).saturating_add(u128::from(r));
        }
    }
}

/// A key of [`rank_keys`] back to its values, by grouping column (`width` of them).
fn ranked_values(key: u128, order: &[(usize, bool)], ranked: &[Ranked], width: usize) -> Vec<Out> {
    let mut rest = key;
    let mut vals = vec![Out::Blank; width];
    for ((g, _), (ranks, data)) in order.iter().zip(ranked).rev() {
        let (rank, codes) = &**ranks;
        let card = rank.len().max(1) as u128;
        let r = usize::try_from(rest % card).unwrap_or(0);
        rest /= card;
        let value = codes
            .get(r)
            .map_or(Out::Blank, |code| value_of(data, *code as usize));
        if let Some(slot) = vals.get_mut(*g) {
            *slot = value;
        }
    }
    vals
}

/// One output column of a visual.
enum Field {
    Group(usize),
    Value(Ir),
}

fn agg_of_pbir(function: &str) -> Option<Agg> {
    Some(match function {
        "Sum" => Agg::Sum,
        "Avg" => Agg::Avg,
        "Count" => Agg::Distinct,
        "Min" => Agg::Min,
        "Max" => Agg::Max,
        "CountNonNull" => Agg::Count,
        "Median" => Agg::Median,
        // Desktop 2.158's implicit "Standard deviation" / "Variance" are the population forms
        // (checked against a visual's values, docs/dev/viewer.md)
        "StandardDeviation" => Agg::StdDevP,
        "Variance" => Agg::VarP,
        _ => return None,
    })
}

fn agg_label(function: &str) -> &str {
    match function {
        "Avg" => "Average",
        "Count" => "Count (Distinct)",
        "CountNonNull" => "Count",
        "StandardDeviation" => "Standard deviation",
        other => other,
    }
}

/// Most tasks a Gantt shows (Microsoft Learn: at most 1,000 rows).
const GANTT_MAX_ROWS: usize = 1000;

fn is_gantt(v: &Visual) -> bool {
    v.visual_type
        .as_deref()
        .is_some_and(|t| t.eq_ignore_ascii_case("ganttChart"))
}

/// Visual types whose default order is by the first value, descending: none. Without a
/// `sortDefinition`, Desktop 2.158 queries bar, column, pie, funnel, waterfall charts and treemaps
/// in category order (a treemap lays its tiles out by size but colours them in that order;
/// render oracle, docs/dev/render.md, "Category order").
fn sorts_by_value(_visual_type: &str) -> bool {
    false
}

/// Raw projections of the query, in the order of `Visual::fields`.
fn projections(v: &Visual) -> Vec<&Value> {
    let mut out = Vec::new();
    if let Some(state) = v
        .visual_extra
        .get("query")
        .and_then(|q| q.get("queryState"))
        .and_then(Value::as_object)
    {
        for role in state.values() {
            if let Some(ps) = role.get("projections").and_then(Value::as_array) {
                out.extend(ps.iter());
            }
        }
    }
    out
}

/// `v` as the evaluator reads it: its raw query rebuilt from its fields when an edit left it
/// behind (drill flags, sorts and names then line up with the fields), and its hierarchy levels
/// (`HierarchyLevel` fields) bound as their columns, named by their level, and its groups
/// (`GroupRef` fields, Desktop's Group data) bound as their group columns; `None` when `v` needs
/// none of these.
pub(crate) fn normalized(model: &SemanticModel, v: &Visual) -> Option<Visual> {
    let level = |f: &FieldRef| match f {
        FieldRef::Other { raw } => bicraft_report::query::hierarchy_level(raw),
        _ => None,
    };
    let group = |f: &FieldRef| match f {
        FieldRef::Other { raw } => bicraft_report::query::group_ref(raw),
        _ => None,
    };
    let raw = v.visual_extra.get("query");
    let stale = bicraft_report::query::derive(raw) != v.fields;
    let levels = v
        .fields
        .iter()
        .any(|b| level(&b.field).is_some() || group(&b.field).is_some());
    if !stale && !levels {
        return None;
    }
    let mut d = v.clone();
    if stale {
        match bicraft_report::query::regenerate(raw, &v.fields) {
            Some(q) => {
                d.visual_extra.insert("query".into(), q);
            }
            None => {
                d.visual_extra.shift_remove("query");
            }
        }
    }
    for b in &mut d.fields {
        if let Some((table, column)) = group(&b.field) {
            let table = model.table(&table).map_or(table, |t| t.name.clone());
            b.field = FieldRef::Column { table, column };
            continue;
        }
        let Some((table, hierarchy, name)) = level(&b.field) else {
            continue;
        };
        let Some(column) = crate::hierarchy::level_column(model, &table, &hierarchy, &name) else {
            continue;
        };
        if b.display_name.is_none() && !name.eq_ignore_ascii_case(&column) {
            b.display_name = Some(name);
        }
        let table = model.table(&table).map_or(table, |t| t.name.clone());
        b.field = FieldRef::Column { table, column };
    }
    Some(d)
}

/// Visual types that show every level of a multi-field role at once (tables, slicers): their
/// projections' `active` flags are no drill level. A matrix's are (Desktop 2.158): it shows
/// the active levels of a hierarchy (`[false, true]`: drilled down to the second), all of them
/// expanded unless its `expansionStates` collapse some; without flags, the top level.
const ALL_LEVELS: &[&str] = &[
    "tableEx",
    "decompositionTreeVisual",
    "table",
    "slicer",
    "advancedSlicerVisual",
    "listSlicer",
    "textSlicer",
];

/// Per `Visual::fields` entry: whether it is a level of a hierarchical axis other than the one
/// displayed. A chart role with several projections carrying `active` flags is a drill
/// hierarchy; Desktop shows the levels marked `active: true` (the top one when no drill state
/// is saved, all of them when expanded), the first when none is marked. So does a drill role of a
/// chart without a flag at all (docs/formats/pbir.md, "A chart without `active` flags").
pub(crate) fn drilled_out(v: &Visual) -> Vec<bool> {
    let mut out = Vec::with_capacity(v.fields.len());
    if v.visual_type.as_deref().is_some_and(|t| ALL_LEVELS.contains(&t)) {
        return vec![false; v.fields.len()];
    }
    // (a matrix without a flag is read whole: its own expansion collapses it to its top level)
    let kind = v.visual_type.as_deref().filter(|_| !is_matrix(v));
    let known = kind.and_then(bicraft_visuals::visual);
    let drills = |name: &str| {
        let mut roles = known.iter().flat_map(|t| &t.data_roles);
        roles.any(|r| r.drill && r.name.same_name(name))
    };
    let Some(state) = v
        .visual_extra
        .get("query")
        .and_then(|q| q.get("queryState"))
        .and_then(Value::as_object)
    else {
        // a visual just made, whose query is written with its file: without a flag
        let first = |i: usize, role: &str| {
            let before = v.fields.iter().take(i);
            !before.into_iter().any(|b| b.role.eq_ignore_ascii_case(role))
        };
        let fields = v.fields.iter().enumerate();
        return fields
            .map(|(i, b)| drills(&b.role) && !first(i, &b.role))
            .collect();
    };
    for (name, role) in state {
        let Some(ps) = role.get("projections").and_then(Value::as_array) else {
            continue;
        };
        let flagged = ps.len() > 1 && (ps.iter().any(|p| p.get("active").is_some()) || drills(name));
        let active = |p: &Value| p.get("active").and_then(Value::as_bool) == Some(true);
        let any_active = ps.iter().any(active);
        for (i, p) in ps.iter().enumerate() {
            out.push(flagged && if any_active { !active(p) } else { i > 0 });
        }
    }
    if out.len() != v.fields.len() {
        return vec![false; v.fields.len()];
    }
    out
}

/// `v` at its displayed drill level (the hidden levels of a hierarchical axis removed from its
/// fields and its query), `None` when it shows every field.
/// A matrix's expansion of `role` (`n` displayed levels) as `v` shows it at its drill level:
/// (per level open, toggled member paths); `None` without expanded levels.
pub(crate) fn matrix_expansion(v: &Visual, role: &str, n: usize) -> Option<(Vec<bool>, Vec<Vec<Value>>)> {
    let d = at_drill_level(v);
    let v = d.as_ref().unwrap_or(v);
    matrix::Expansion::of(v, role, n).map(|e| (e.open, e.toggled))
}

pub(crate) fn at_drill_level(v: &Visual) -> Option<Visual> {
    // a query an edit left behind (a field bound after it was written) is read rebuilt, so the
    // drill flags line up with the fields
    let raw = v.visual_extra.get("query");
    if raw.is_some()
        && bicraft_report::query::derive(raw) != v.fields
        && let Some(q) = bicraft_report::query::regenerate(raw, &v.fields)
    {
        let mut c = v.clone();
        c.visual_extra.insert("query".into(), q);
        if bicraft_report::query::derive(c.visual_extra.get("query")) == c.fields {
            return Some(at_drill_level(&c).unwrap_or(c));
        }
    }
    let hidden = drilled_out(v);
    if !hidden.iter().any(|h| *h) {
        return None;
    }
    let mut d = v.clone();
    let mut k = 0usize;
    d.fields.retain(|_| {
        let keep = !hidden.get(k).copied().unwrap_or(false);
        k = k.saturating_add(1);
        keep
    });
    if let Some(state) = d
        .visual_extra
        .get_mut("query")
        .and_then(|q| q.get_mut("queryState"))
        .and_then(Value::as_object_mut)
    {
        let mut k = 0usize;
        for role in state.values_mut() {
            if let Some(ps) = role.get_mut("projections").and_then(Value::as_array_mut) {
                ps.retain(|_| {
                    let keep = !hidden.get(k).copied().unwrap_or(false);
                    k = k.saturating_add(1);
                    keep
                });
            }
        }
    }
    Some(d)
}

/// `(field index, descending)` from `query.sortDefinition` (a sort field is found among the
/// projections, else among the bound fields).
fn sort_spec(v: &Visual, projections: &[&Value]) -> Vec<(usize, bool)> {
    let Some(sorts) = v
        .visual_extra
        .get("query")
        .and_then(|q| q.get("sortDefinition"))
        .and_then(|s| s.get("sort"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    sorts
        .iter()
        .filter_map(|s| {
            let field = s.get("field")?;
            let i = projections
                .iter()
                .position(|p| p.get("field") == Some(field))
                .or_else(|| {
                    let f = bicraft_report::query::field_ref(Some(field));
                    v.fields.iter().position(|b| same_field(&b.field, &f))
                })?;
            let desc = s.get("direction").and_then(Value::as_str) == Some("Descending");
            Some((i, desc))
        })
        .collect()
}

fn data_type_name(model: &SemanticModel, table: &str, column: &str) -> String {
    model_table(model, table)
        .and_then(|t| t.columns.iter().find(|c| c.name.same_name(column)))
        .and_then(|c| c.data_type.as_tmsl())
        .unwrap_or("unknown")
        .to_string()
}

#[cfg(test)]
thread_local! {
    /// The equivalence tests compute visuals the old way too: the row-by-row evaluator first,
    /// the general evaluator when it cannot, under the caller's row cap.
    static ROW_BY_ROW_FIRST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// Visuals the row-by-row evaluator answered first: rows, or an error of DAX's.
    static ROWS_ANSWERED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The visuals the row-by-row evaluator answered on this thread, asked first.
#[cfg(test)]
pub(crate) fn rows_answered() -> usize {
    ROWS_ANSWERED.with(std::cell::Cell::get)
}

/// Computes visuals on this thread the old way (row-by-row evaluator first) or the new one.
#[cfg(test)]
pub(crate) fn set_row_by_row_first(on: bool) {
    ROW_BY_ROW_FIRST.with(|c| c.set(on));
}

#[cfg(test)]
thread_local! {
    /// The equivalence test of G212 computes a chart's whole range over a continuous axis the
    /// old way too: every row written, the points drawn chosen from them.
    static ONCE_WRITTEN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Chooses a continuous axis' points drawn on this thread the old way (once every row is
/// written) or the new one (while the result is evaluated, G212).
#[cfg(test)]
pub(crate) fn set_reduce_once_written(on: bool) {
    ONCE_WRITTEN.with(|c| c.set(on));
}

/// Whether this thread chooses the points the old way ([`set_reduce_once_written`]).
#[cfg(test)]
fn reduce_once_written() -> bool {
    ONCE_WRITTEN.with(std::cell::Cell::get)
}

/// Outside tests the new way.
#[cfg(not(test))]
fn reduce_once_written() -> bool {
    false
}

/// Lowers the general evaluator's combinations cap to `cap` and an export's time budget for
/// evaluating its groups to `deadline` on this thread (tests of the paths past them); `None`
/// restores each.
#[cfg(test)]
pub(crate) fn set_export_caps(cap: Option<usize>, deadline: Option<Duration>) {
    general::set_candidates_cap(cap);
    general::first::set_deadline(deadline);
}

/// Lowers the general evaluator's time cap for one visual to `d` on this thread, as a loaded
/// machine reaches it (tests); `None` restores it.
#[cfg(test)]
pub(crate) fn set_time_cap(d: Option<Duration>) {
    general::set_time_cap(d);
}

/// Who answers, and in what order, in the viewer's result keys: a result computed one way is not read back
/// for the other, so a test comparing the two in one session compares them, not the cache.
#[cfg(test)]
fn evaluator_key() -> u8 {
    u8::from(ROW_BY_ROW_FIRST.with(std::cell::Cell::get))
        | (u8::from(reduce_once_written()) << 1)
        | (FIRST_ROWS.with(|f| f.get().map_or(0, |always| 1 + u8::from(always))) << 3)
        | (u8::from(columns::columns_off()) << 5)
        | (crate::visual_rows::caps_set() << 6)
        | (u8::from(!general::storage_engine()) << 7)
}

/// Outside tests nothing picks the order: it follows from the visual, the model and the limits.
#[cfg(not(test))]
fn evaluator_key() -> u8 {
    0
}

/// A visual's values grouped by its columns: through the storage engine first (the general
/// evaluator, `SUMMARIZECOLUMNS` over the visual's fields and filters, whose aggregations are
/// grouped scans over the columns' codes, as `dax.evaluate` answers), else the row-by-row
/// evaluator ([`evaluate`]) under [`PreviewLimits::fallback_rows`] when the storage engine cannot
/// express the visual (too many groups, the work it allows). A visual neither evaluates gets the
/// reason, the row cap named when that is what stopped the fallback.
///
/// A visual of columns only (a slicer, a list of categories) keeps the row-by-row evaluator
/// first: it lists the combinations its rows hold, without a dimension's blank row the general
/// evaluator adds (a slicer gets it afterwards, [`slicer_items`]) and without crossing tables; over the cap the general evaluator lists the
/// columns of one table, and a list over several tables is refused with the cap's reason. Under a filter on a measure, or with
/// a measure that formats it, it lists the same ones, each with what the measure is there ([`listed_with_values`]).
fn grid(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Grid, Fail> {
    let column = |f: &FieldRef| matches!(f, FieldRef::Column { .. });
    let valued = q.conditions || !q.extra.iter().all(column);
    if valued && !v.fields.is_empty() && v.fields.iter().all(|b| column(&b.field)) {
        return listed_with_values(ctx, v, q);
    }
    grid_of(ctx, v, q)
}

/// The rows of the visual `v` of columns alone without the measures that filter or format it, with what these are in each: a
/// blank where they have no value. The values have no say in what is listed (Desktop 2.161.851.0): a member without one is there
/// when the condition holds for a blank (G355), the member that stands for rows without a match is not, whatever its value (G778).
fn listed_with_values(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Grid, Fail> {
    // (rows made as columns would be those of the values, every combination of them, and stand for the ones listed: G986)
    ctx.st.as_columns = columns::AsColumns::wanted(false);
    let Grid {
        is_group,
        groups,
        rows,
        ..
    } = grid_of(ctx, v, q)?;
    let alone = Query {
        filters: q.filters,
        extra: &[],
        conditions: false,
    };
    let mut listed = match grid_of(ctx, v, &alone) {
        // (more of them than are listed one by one)
        Err(Fail::Unsupported(r)) if r != crate::CANCELLED && !general::timed_out(&r) => {
            general::evaluate(ctx, v, &alone, true)?
        }
        made => made?,
    };
    let shown = v.fields.len();
    let mut values: HashMap<String, Vec<Out>> = HashMap::with_capacity(rows.len());
    for mut r in rows {
        let own = r.split_off(shown.min(r.len()));
        values.insert(show::key_of(r.iter()), own);
    }
    for r in &mut listed.rows {
        match values.remove(&show::key_of(r.iter())) {
            Some(own) => r.extend(own),
            None => r.resize(r.len().saturating_add(q.extra.len()), Out::Blank),
        }
    }
    Ok(Grid {
        is_group,
        groups,
        ..listed
    })
}

/// `make`, one way among others to a part of an answer. What a way that fails was refused is in its error, and is not held against the
/// next one; what one that gives something was refused is: it may come from rows that were not there.
fn attempted<R>(ctx: &mut Ctx<'_>, make: impl FnOnce(&mut Ctx<'_>) -> Result<R, Fail>) -> Result<R, Fail> {
    let before = ctx.st.memory.unpack_refused.take();
    let made = make(ctx);
    let own = ctx.st.memory.unpack_refused.take().filter(|_| made.is_ok());
    ctx.st.memory.unpack_refused = before.or(own);
    made
}

/// [`general::first::first_counted`], or [`general::first::first_by_value`]; `None` too where there is no room for it: it is a way to do less, and the whole goes by parts,
/// or has its first rows made without a count.
fn counted_first(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Option<Grid>, Fail> {
    let made = attempted(ctx, |ctx| match general::first::first_counted(ctx, v, q)? {
        Some(made) => Ok(Some(made)),
        // (in the order of a value that the rows bound)
        None => general::first::first_by_value(ctx, v, q),
    });
    match made {
        Err(Fail::Miss(Miss::Error(why))) if rls::short_of_memory(&why) => Ok(None),
        made => made,
    }
}

/// [`grid`], the measures that filter a visual among its values.
fn grid_of(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Grid, Fail> {
    #[cfg(test)]
    if ROW_BY_ROW_FIRST.with(std::cell::Cell::get) {
        return match row_by_row(ctx, v, q) {
            Err(Fail::Unsupported(_)) => {
                let narrow = PreviewLimits {
                    table_rows: ctx.limits.fallback_rows,
                    ..*ctx.limits
                };
                let mut c = Ctx {
                    s: ctx.s,
                    st: &mut *ctx.st,
                    model: ctx.model,
                    limits: &narrow,
                };
                general::evaluate(&mut c, v, q, false)
            }
            other => {
                if matches!(other, Ok(_) | Err(Fail::Dax(_))) {
                    ROWS_ANSWERED.with(|n| n.set(n.get().saturating_add(1)));
                }
                other
            }
        };
    }
    let fields = || v.fields.iter().map(|b| &b.field).chain(q.extra.iter());
    if fields().all(|f| matches!(f, FieldRef::Column { .. })) {
        return match row_by_row(ctx, v, q) {
            Err(Fail::Unsupported(_)) => general::evaluate(ctx, v, q, false),
            Err(Fail::Miss(Miss::Error(m))) => {
                let mut tables: Vec<String> = fields()
                    .filter_map(|f| match f {
                        FieldRef::Column { table, .. } => Some(table.to_lowercase()),
                        _ => None,
                    })
                    .collect();
                tables.sort();
                tables.dedup();
                if tables.len() > 1 {
                    return Err(Fail::Miss(Miss::Error(format!(
                        "{m}; the combinations of columns of several tables are listed by the \
                         row-by-row evaluator only"
                    ))));
                }
                general::evaluate(ctx, v, q, false)
            }
            other => other,
        };
    }
    // (the first rows alone, where how many there are is known without the values of the others)
    if ctx.limits.top_rows
        && let Some(g) = counted_first(ctx, v, q)?
    {
        return Ok(g);
    }
    // (any value is computed over all the combinations at once: they are listed once, whatever their number)
    match general::evaluate(ctx, v, q, true) {
        // an export past the combinations or the memory of an evaluation: the values of its first rows only
        Err(why) if ctx.limits.top_rows && past_its_cap(&why) => {
            attempted(ctx, |ctx| general::first::first_rows(ctx, v, q, &why))?.ok_or(why)
        }
        made => made,
    }
}

/// Whether an evaluation was refused for a number of rows, groups or combinations, and not by its reader or its time.
fn past_its_cap(f: &Fail) -> bool {
    match f {
        Fail::Unsupported(r) => too_many(f) && r != crate::CANCELLED && !general::timed_out(r),
        Fail::Miss(Miss::Error(m)) => m.ends_with(ROW_CAP) || m.ends_with(GROUP_CAP),
        Fail::Miss(_) | Fail::Dax(_) => false,
    }
}

/// The first rows of the table `v` made without the others, and how many it has or is known to have more than
/// ([`State::near`]); refused where they are not made so, or where something reads every row (not `alone`).
fn near_alone(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>, alone: bool) -> Result<Grid, Fail> {
    let limits = PreviewLimits {
        top_rows: true,
        budget: ctx.limits.budget.max(general::visual_time()),
        ..*ctx.limits
    };
    ctx.st.as_columns = columns::AsColumns::No;
    let mut c = Ctx {
        s: ctx.s,
        st: &mut *ctx.st,
        model: ctx.model,
        limits: &limits,
    };
    let mut made = match alone && q.extra.is_empty() && c.st.near == Near::Asked {
        true => counted_first(&mut c, v, q),
        false => Err(Fail::Unsupported(String::new())),
    };
    // (too many combinations for the whole to be made: it has no other rows than its first ones)
    if matches!(made, Ok(None))
        && let Some(why) = general::first::refused_at_once(&mut c, v, q)?
    {
        made = general::first::first_rows(&mut c, v, q, &why);
        if let Ok(Some(g)) = made {
            return Ok(g);
        }
    }
    match made {
        Ok(Some(mut g)) => {
            // (its rows were counted: they are more than are evaluated at once)
            if let Total::Over(n) = &mut g.total {
                *n = (*n).max(general::max_column_candidates());
            }
            Ok(g)
        }
        made => {
            ctx.st.near = Near::Refused;
            made.and_then(|_| unsupported("its first rows are not made without the others"))
        }
    }
}

/// [`grid`] of a table (a multi-row card, a one-field slicer) nothing reads whole. One of more rows
/// than the evaluators hold gives its first rows, up to the last one wanted, as its export makes
/// them ([`Eval::top_rows`], [`Eval::first_groups`], [`Eval::best_rows`]): in the visual's order,
/// under the same filters, with how many rows there are or are more than ([`Total`]). A table of
/// columns alone is read that way from the start: the same rows and count, without a row per
/// group. Wanted past [`crate::visual_rows::written_rows`], or past what a memory limit
/// admits ([`GROUP_BYTES`] a row), the refusal stands. The whole result a window is cut from
/// ([`visual_window`]) is, for such a table, its first [`FIRST_ROWS_HELD`] rows.
fn first_rows(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Grid, Fail> {
    let most = crate::visual_rows::whole_rows();
    let whole = ctx.limits.offset == 0 && ctx.limits.rows_per_visual >= most;
    let wanted = match whole {
        true => most,
        false => ctx.limits.offset.saturating_add(ctx.limits.rows_per_visual),
    };
    let columns = v
        .fields
        .iter()
        .all(|b| matches!(b.field, FieldRef::Column { .. }));
    // (a window of a table of columns is found wherever it is)
    let past = !whole && !columns && wanted > crate::visual_rows::written_rows();
    if ctx.limits.top_rows || !q.extra.is_empty() {
        return grid(ctx, v, q);
    }
    #[cfg(test)]
    let (off, always) = FIRST_ROWS.with(|f| (f.get() == Some(false), f.get() == Some(true)));
    #[cfg(not(test))]
    let (off, always) = (false, false);
    if off {
        return grid(ctx, v, q);
    }
    let held = match whole {
        true => FIRST_ROWS_HELD,
        false => wanted,
    };
    // `refused`: the whole was, for its size: its first rows are asked for by themselves, and listed only where that has no way
    let first = |ctx: &mut Ctx<'_>, wanted: usize, refused: Option<&Fail>| -> Result<Option<Grid>, Fail> {
        let mut charge = ctx.st.memory.pool().empty(bicraft_mem::Class::Query);
        // (the rows before a window of columns are not held)
        let held = match columns {
            true => wanted.min(ctx.limits.rows_per_visual),
            false => wanted,
        };
        if charge.try_grow(held.saturating_mul(GROUP_BYTES)).is_err() {
            return Ok(None);
        }
        let limits = PreviewLimits {
            rows_per_visual: wanted,
            top_rows: true,
            // (they are the visual's rows: as long as it may take, not the time an export goes on for)
            budget: ctx.limits.budget.max(general::visual_time()),
            ..*ctx.limits
        };
        let mut c = Ctx {
            s: ctx.s,
            st: &mut *ctx.st,
            model: ctx.model,
            limits: &limits,
        };
        // (refused for its number of groups already: the first ones are asked for at once)
        let mut made = match refused {
            // (with how many there are, where that is known without the others: it was the time of these that was short)
            Some(why) => match counted_first(&mut c, v, q) {
                Ok(Some(g)) => Some(Ok(g)),
                _ => general::first::first_rows(&mut c, v, q, why).transpose(),
            },
            None => None,
        };
        let made = made.take().unwrap_or_else(|| match columns {
            true => row_by_row(&mut c, v, q),
            false => grid(&mut c, v, q),
        });
        match made {
            Ok(g) => Ok(Some(g)),
            Err(Fail::Unsupported(r)) if r == crate::CANCELLED => unsupported(r),
            Err(_) => Ok(None),
        }
    };
    if (columns || always)
        && let Some(g) = first(ctx, held, None)?
    {
        // rows that can be counted are all read, for a search
        // (all of them already, as columns)
        let all = matches!(ctx.st.as_columns, columns::AsColumns::Made(_));
        let counted = held < wanted && matches!(g.total, Total::Counted(_)) && !all;
        return match counted {
            true => first(ctx, wanted, None)?.map_or_else(|| grid(ctx, v, q), Ok),
            false => Ok(g),
        };
    }
    if !columns && !whole {
        let limits = PreviewLimits {
            rows_per_visual: wanted,
            top_rows: true,
            budget: ctx.limits.budget.max(general::visual_time()),
            ..*ctx.limits
        };
        let mut c = Ctx {
            s: ctx.s,
            st: &mut *ctx.st,
            model: ctx.model,
            limits: &limits,
        };
        if let Some(g) = counted_first(&mut c, v, q)? {
            return Ok(g);
        }
    }
    if past {
        return grid(ctx, v, q);
    }
    match grid(ctx, v, q) {
        Err(f) if !columns && too_many(&f) => first(ctx, held, Some(&f))?.ok_or(f),
        r => r,
    }
}

/// Rows of a table of more than the evaluators hold that are kept to cut its windows from: a
/// window past them is evaluated on its own, from the ranks kept with its columns
/// ([`column_places`]).
const FIRST_ROWS_HELD: usize = limit(100_000, 2_000);

#[cfg(test)]
thread_local! {
    /// [`first_rows`] never gives a table's first rows alone (`false`), or always when it can
    /// (`true`), whatever its size (tests).
    static FIRST_ROWS: std::cell::Cell<Option<bool>> = const { std::cell::Cell::new(None) };
}

/// Whether tables give their first rows alone, on this thread; `None`: past the caps (tests).
#[cfg(test)]
pub(crate) fn set_first_rows(always: Option<bool>) {
    FIRST_ROWS.with(|f| f.set(always));
}

/// Whether an evaluation was refused for its number of rows, groups or combinations, or for the memory they take.
fn too_many(f: &Fail) -> bool {
    match f {
        Fail::Unsupported(m) | Fail::Miss(Miss::Error(m)) => [
            general::CANDIDATES_CAP,
            general::WORK_CAP,
            ROW_CAP,
            GROUP_CAP,
            general::MORE_MEMORY,
        ]
        .iter()
        .any(|cap| m.contains(cap)),
        Fail::Miss(_) | Fail::Dax(_) => false,
    }
}

/// The row-by-row evaluator's groups and their leaves' values ([`evaluate`]): each group's key,
/// and its `width` values one group after the other, so that a million groups are not a
/// million vectors.
struct LeafRows {
    keys: Vec<u128>,
    values: Vec<Out>,
    width: usize,
}

impl LeafRows {
    /// Adds group `k`, its values blank; its place.
    fn push(&mut self, k: u128) -> usize {
        self.keys.push(k);
        self.values.extend(std::iter::repeat_n(Out::Blank, self.width));
        self.keys.len().saturating_sub(1)
    }

    /// Value `li` of group `r`.
    fn cell(&mut self, r: usize, li: usize) -> Option<&mut Out> {
        let at = r.checked_mul(self.width)?.checked_add(li)?;
        if li >= self.width {
            return None;
        }
        self.values.get_mut(at)
    }

    /// The values of group `r`.
    fn of(&self, r: usize) -> &[Out] {
        let start = r.saturating_mul(self.width);
        self.values
            .get(start..start.saturating_add(self.width))
            .unwrap_or_default()
    }
}

/// [`evaluate`] under the row-by-row evaluator's cap ([`PreviewLimits::fallback_rows`]).
fn row_by_row(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Grid, Fail> {
    let narrow = PreviewLimits {
        table_rows: ctx.limits.fallback_rows.min(ctx.limits.table_rows),
        ..*ctx.limits
    };
    let mut c = Ctx {
        s: ctx.s,
        st: &mut *ctx.st,
        model: ctx.model,
        limits: &narrow,
    };
    evaluate(&mut c, v, q)
}

/// An error of the currency rules in field `i` of visual `v` ([`in_field`]).
#[cold]
fn wrong_in(v: &Visual, q: &Query<'_>, i: usize, w: currency::Wrong) -> Fail {
    in_field(v, q, i, w.into())
}

/// The failure of field `i` of visual `v` (its own, then the hidden ones), which an error of DAX's
/// names.
#[cold]
fn in_field(v: &Visual, q: &Query<'_>, i: usize, fail: Fail) -> Fail {
    let own = v.fields.get(i);
    let hidden = || q.extra.get(i.checked_sub(v.fields.len())?);
    match own.map(|b| &b.field).or_else(hidden) {
        Some(f) => fail.of_field(f, own.and_then(|b| b.display_name.as_deref())),
        None => fail,
    }
}

/// How the error of a table over a row cap ends ([`Ctx::rows`], [`store`]).
const ROW_CAP: &str = "rows (preview limit)";

/// The row-by-row evaluator.
fn evaluate(ctx: &mut Ctx<'_>, v: &Visual, q: &Query<'_>) -> Result<Grid, Fail> {
    let model = ctx.model;
    // calculation items transform measure references: only the general evaluator applies them
    if model
        .tables
        .iter()
        .any(|t| t.extra.contains_key("calculationGroup"))
    {
        return unsupported("calculation groups (general evaluator)");
    }
    // The columns a `CALCULATE` filter argument may not name: a filter argument there replaces
    // the context's filters on its column instead of narrowing the rows kept, so the row-by-row
    // evaluator would not give the visual's values. They are the visual's grouping columns, the
    // columns the outer filters name, and the relationships' key columns (a group's filter
    // reaches those through its relationship).
    let mut blocked_names: Vec<(&str, &str)> = Vec::new();
    for b in &v.fields {
        if let FieldRef::Column { table, column } = &b.field {
            blocked_names.push((table, column));
        }
    }
    for item in q.filters {
        match item {
            Item::Cond(c) => {
                for o in c.operands() {
                    if let Operand::Col { table, column } = o {
                        blocked_names.push((table, column));
                    }
                }
            }
            Item::TopN(t) => blocked_names.push((&t.table, &t.column)),
        }
    }
    for r in &model.relationships {
        if r.is_active {
            blocked_names.push((&r.from_table, &r.from_column));
            blocked_names.push((&r.to_table, &r.to_column));
        }
    }
    let mut compiler = Compiler {
        model,
        leaves: Vec::new(),
        keep: Vec::new(),
        keep_table: None,
        row: None,
        blocked: Vec::new(),
    };
    for (t, c) in blocked_names {
        if let Ok((t, c)) = compiler.column(t, c) {
            let key = (t.to_lowercase(), c.to_lowercase());
            if !compiler.blocked.contains(&key) {
                compiler.blocked.push(key);
            }
        }
    }
    let mut fields: Vec<Field> = Vec::new();
    let mut columns_json: Vec<Value> = Vec::new();
    let mut group_refs: Vec<(String, String)> = Vec::new();
    let mut group_names: Vec<Option<(String, String)>> = Vec::new();
    let shown = v.fields.len();
    let all = v
        .fields
        .iter()
        .map(|b| (b.role.as_str(), &b.field))
        .chain(q.extra.iter().map(|f| ("", f)));
    for (i, (role, field)) in all.enumerate() {
        let display = v.fields.get(i).and_then(|b| b.display_name.clone());
        let mut group_name = None;
        let (field, kind, name, data_type) = match field {
            FieldRef::Column { .. } if i >= shown => {
                return unsupported("a hidden grouping column");
            }
            FieldRef::Column { table, column } => {
                let (t, c) = compiler.column(table, column)?;
                let dt = data_type_name(model, &t, &c);
                group_name = Some((t.clone(), c.clone()));
                let gi = match group_refs.iter().position(|(gt, gc)| *gt == t && *gc == c) {
                    Some(gi) => gi,
                    None => {
                        group_refs.push((t, c.clone()));
                        group_refs.len().saturating_sub(1)
                    }
                };
                (Field::Group(gi), "column", c, dt)
            }
            FieldRef::Measure { table, measure } => {
                let ir = compiler.measure(Some(table.as_str()), measure, 0)?;
                (Field::Value(ir), "measure", measure.clone(), "double".to_string())
            }
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => {
                let Some(agg) = agg_of_pbir(function) else {
                    return unsupported(format!("aggregation `{function}`"));
                };
                let (t, c) = compiler.column(table, column)?;
                let dt = match agg {
                    Agg::Min | Agg::Max => data_type_name(model, &t, &c),
                    Agg::Count | Agg::Distinct => "int64".to_string(),
                    _ => "double".to_string(),
                };
                let ir = compiler.leaf(Leaf {
                    agg,
                    table: t,
                    column: Some(c.clone()),
                    row: None,
                    keep: Vec::new(),
                })?;
                let label = format!("{} of {c}", agg_label(function));
                (Field::Value(ir), "aggregation", label, dt)
            }
            FieldRef::Other { .. } => {
                return unsupported(format!(
                    "field {} of role {} (hierarchy or expression)",
                    i.saturating_add(1),
                    role
                ));
            }
        };
        if i < shown {
            columns_json.push(json!({
                "name": display.unwrap_or(name),
                "role": role,
                "kind": kind,
                "data_type": data_type,
            }));
        }
        group_names.push(group_name);
        fields.push(field);
    }

    let mut groups = Vec::new();
    for (t, c) in &group_refs {
        groups.push(Group {
            table: t.clone(),
            column: c.clone(),
            data: ctx.column(t, c)?,
        });
    }
    let leaves = compiler.leaves;
    if dates_multiplied(model, &fields, &leaves) {
        return unsupported("a product or a quotient of a date, beside a Currency");
    }
    // A value that is not blank where every aggregation is (`COALESCE(SUM(…), 0)`,
    // `IF(ISBLANK(…), 0, …)`, `SUM(…) + 1`) shows a row for every group, whether its rows give
    // the aggregations a value or not. The groups are then the combinations of the grouping
    // columns among the aggregated table's rows, as the general evaluator lists them, when that
    // table holds every grouping column and has no blank row (no relationship ends on it, active or not);
    // otherwise the general evaluator answers.
    // (of a visual of columns alone, the hidden values count: a filter reads them)
    let no_rows = vec![Out::Blank; leaves.len()];
    let shows_values = fields.iter().take(shown).any(|f| matches!(f, Field::Value(_)));
    let every_group = match leaves.first() {
        Some(first)
            if !group_refs.is_empty()
                && fields
                    .iter()
                    .take(if shows_values { shown } else { fields.len() })
                    .any(|f| matches!(f, Field::Value(ir) if eval(ir, &no_rows, &[]).is_ok_and(|o| o != Out::Blank))) =>
        {
            let t = &first.table;
            let one_table = leaves.iter().all(|l| l.table.eq_ignore_ascii_case(t))
                && group_refs.iter().all(|(gt, _)| gt.eq_ignore_ascii_case(t));
            let one = |c: Option<&str>| c.is_some_and(|c| c.eq_ignore_ascii_case("one"));
            let blank_row = model.relationships.iter().any(|r| {
                r.to_table.same_name(t)
                    || (r.from_table.same_name(t) && one(r.from_cardinality.as_deref()))
            });
            if !one_table || blank_row {
                return unsupported(
                    "a value that is not blank where its aggregations are, over a table other than the grouping columns' own",
                );
            }
            Some(t.clone())
        }
        _ => None,
    };
    let edges = edges(model);
    let mut ev = Eval {
        ctx,
        groups,
        edges,
        table_groups: HashMap::new(),
        masks: general::Masks::new(),
        group_charge: None,
        held: Vec::new(),
        compact: false,
    };
    let base = if !ev.groups.is_empty() && leaves.is_empty() {
        match ev.base_table() {
            Some(b) => Some(b),
            None => return unsupported("the grouping columns are not related by many-to-one relationships"),
        }
    } else {
        None
    };
    if !q.filters.is_empty() {
        let mut tables: Vec<String> = leaves.iter().map(|l| l.table.clone()).collect();
        tables.extend(base.iter().cloned());
        ev.masks = general::masks(&mut *ev.ctx, q.filters, &tables)?;
    }
    // an export of grouping columns only: the first rows in the visual's order, not every group
    let wanted = matches!(ev.ctx.st.as_columns, columns::AsColumns::Wanted);
    if let Some(base) = &base
        && (ev.ctx.limits.top_rows || wanted)
        && fields.len() == shown
        && fields.iter().all(|f| matches!(f, Field::Group(_)))
    {
        let is_group = vec![true; shown];
        let spec: Vec<(usize, bool)> = order_spec(v, &is_group)
            .into_iter()
            .filter_map(|(i, desc)| match fields.get(i) {
                Some(Field::Group(g)) => Some((*g, desc)),
                _ => None,
            })
            .collect();
        // a whole result kept as columns
        if matches!(ev.ctx.st.as_columns, columns::AsColumns::Wanted) {
            let of = fields.iter().filter_map(|f| match f {
                Field::Group(g) => Some(*g),
                Field::Value(_) => None,
            });
            let cap = crate::visual_rows::whole_rows();
            if let Some((made, n)) = ev.all_rows(base, &spec, &of.collect::<Vec<_>>(), cap)? {
                ev.ctx.st.as_columns = columns::AsColumns::Made(made);
                return Ok(Grid {
                    columns: columns_json,
                    is_group,
                    groups: group_names,
                    rows: Vec::new(),
                    total: Total::Counted(n),
                });
            }
        }
        let n = ev.ctx.limits.rows_per_visual;
        let skip = ev.ctx.limits.offset;
        let mut found = None;
        if ev.ctx.limits.top_rows && skip > 0 {
            let window = ev.window_rows(base, &spec, (skip, n.saturating_sub(skip)))?;
            found = window.map(|(kept, before, all)| (kept, Total::Window { before, all }));
            if found.is_none() && n > crate::visual_rows::written_rows() {
                return unsupported(format!("more than {n} {ROW_CAP}"));
            }
        }
        if ev.ctx.limits.top_rows && found.is_none() {
            found = ev.top_rows(base, &spec, n)?;
        }
        if let Some((kept, total)) = found {
            let rows = kept
                .into_iter()
                .map(|vals| {
                    fields
                        .iter()
                        .map(|f| match f {
                            Field::Group(g) => vals.get(*g).cloned().unwrap_or(Out::Blank),
                            Field::Value(_) => Out::Blank,
                        })
                        .collect()
                })
                .collect();
            return Ok(Grid {
                columns: columns_json,
                is_group,
                groups: group_names,
                rows,
                total,
            });
        }
    }
    let has_values = fields.iter().take(shown).any(|f| matches!(f, Field::Value(_)));
    // an export of values: its first rows, not every group's row (in any order when the values
    // aggregate one table, in an order of grouping columns when they aggregate several)
    if ev.ctx.limits.top_rows
        && fields.len() == shown
        && !ev.groups.is_empty()
        && let Some(first) = leaves.first()
    {
        let one_table = leaves
            .iter()
            .all(|l| l.table.eq_ignore_ascii_case(&first.table))
            .then(|| first.table.clone());
        let n = ev.ctx.limits.rows_per_visual;
        let is_group: Vec<bool> = fields.iter().map(|f| matches!(f, Field::Group(_))).collect();
        // a group's row as the full evaluation below makes it: none for a group no leaf has a
        // value for (unless a value is not blank there, `every_group`), nor for a row whose
        // values are all blank
        let make_row = |vals: &[Out], outs: &[Out], kinds: &[Kind]| -> Result<Option<Vec<Out>>, Fail> {
            if every_group.is_none() && outs.iter().all(|o| *o == Out::Blank) {
                return Ok(None);
            }
            let mut any_value = false;
            let mut row: Vec<Out> = Vec::with_capacity(fields.len());
            for (i, f) in fields.iter().enumerate() {
                row.push(match f {
                    Field::Group(g) => vals.get(*g).cloned().unwrap_or(Out::Blank),
                    Field::Value(ir) => {
                        let o = eval(ir, outs, kinds).map_err(|w| wrong_in(v, q, i, w))?;
                        any_value |= o != Out::Blank;
                        o
                    }
                });
            }
            Ok((any_value || !has_values).then_some(row))
        };
        // in an order of grouping columns only: the groups in that order until `n` rows show
        let spec: Option<Vec<(usize, bool)>> = order_spec(v, &is_group)
            .into_iter()
            .map(|(i, desc)| match fields.get(i) {
                Some(Field::Group(g)) => Some((*g, desc)),
                _ => None,
            })
            .collect();
        if let Some(spec) = spec {
            let mut kept: Vec<Vec<Out>> = Vec::new();
            let mut take = |vals: &[Out], outs: &[Out], kinds: &[Kind]| {
                kept.extend(make_row(vals, outs, kinds)?);
                Ok(kept.len() <= n)
            };
            if let Some(every) = ev.first_groups(&spec, &leaves, n, &mut take)? {
                return Ok(Grid {
                    columns: columns_json,
                    is_group,
                    groups: group_names,
                    rows: kept,
                    total: if every { Total::All } else { Total::Over(n) },
                });
            }
        }
        // in any other order: every group's values, only the first `n` rows kept
        if let Some(table) = one_table {
            let sorter = Sorter::new(ev.ctx, v, &is_group, &group_names);
            let (rows, total) = ev.best_rows(&table, &leaves, n, &sorter, &make_row)?;
            return Ok(Grid {
                columns: columns_json,
                is_group,
                groups: group_names,
                rows,
                total: Total::Counted(total),
            });
        }
    }

    // group key → leaf values (each row's, `leaves.len()` of them, one after the other)
    let mut rows = LeafRows {
        keys: Vec::new(),
        values: Vec::new(),
        width: leaves.len(),
    };
    let mut row_of: HashMap<u128, usize> = HashMap::new();
    let mut push_key =
        |rows: &mut LeafRows, k: u128| -> usize { *row_of.entry(k).or_insert_with(|| rows.push(k)) };
    if ev.groups.is_empty() {
        push_key(&mut rows, 0);
    } else if let Some(t) = base.as_ref().or(every_group.as_ref()) {
        let tg = ev.table_groups(t)?;
        for k in &tg.keys {
            push_key(&mut rows, *k);
        }
    }
    // leaves of one table, without groups listed first: a group's row found by its place among
    // that table's groups (each leaf lists them in the same order), not by its key's hash
    let one_table = !ev.groups.is_empty()
        && base.is_none()
        && every_group.is_none()
        && leaves
            .first()
            .is_some_and(|f| leaves.iter().all(|l| l.table.eq_ignore_ascii_case(&f.table)));
    let mut row_at: Vec<usize> = Vec::new();
    let mut kinds = vec![Kind::Real; leaves.len()];
    for (li, leaf) in leaves.iter().enumerate() {
        let (values, kind) = ev.leaf_values(leaf)?;
        if let Some(slot) = kinds.get_mut(li) {
            *slot = kind;
        }
        if one_table && row_at.len() < values.len() {
            row_at.resize(values.len(), usize::MAX);
        }
        for (i, (k, out)) in values.into_iter().enumerate() {
            if out == Out::Blank {
                continue;
            }
            let r = match row_at.get_mut(i).filter(|_| one_table) {
                Some(at) if *at != usize::MAX => *at,
                Some(at) => {
                    *at = rows.push(k);
                    *at
                }
                None => push_key(&mut rows, k),
            };
            if let Some(slot) = rows.cell(r, li) {
                *slot = out;
            }
        }
    }

    let is_group: Vec<bool> = fields.iter().map(|f| matches!(f, Field::Group(_))).collect();
    // a whole result kept as columns, or a large table whose first rows are shown
    if ev.ctx.st.as_columns.wants(rows.keys.len())
        && has_values
        && !ev.groups.is_empty()
        && let Some((made, n)) = {
            let order = (v, is_group.as_slice(), group_names.as_slice());
            let cap = ev.ctx.st.as_columns.most(ev.ctx.limits);
            ev.groups_as_columns(order, (&fields, shown), (&rows, &kinds), cap)
                .map_err(|(i, w)| wrong_in(v, q, i, w))?
        }
    {
        ev.ctx.st.as_columns = columns::AsColumns::Made(made);
        return Ok(Grid {
            columns: columns_json,
            is_group,
            groups: group_names,
            rows: Vec::new(),
            total: Total::Counted(n),
        });
    }

    // evaluate rows
    let mut table: Vec<Vec<Out>> = Vec::with_capacity(rows.keys.len());
    let mut group_values = Vec::new();
    for (r, k) in rows.keys.iter().enumerate() {
        let leaf_values = rows.of(r);
        ev.decode_into(*k, &mut group_values);
        let mut row = Vec::with_capacity(fields.len());
        let mut any_value = false;
        for (i, f) in fields.iter().enumerate() {
            let cell = match f {
                Field::Group(g) => group_values.get(*g).cloned().unwrap_or(Out::Blank),
                Field::Value(ir) => {
                    let o = eval(ir, leaf_values, &kinds).map_err(|w| wrong_in(v, q, i, w))?;
                    any_value |= i < shown && o != Out::Blank;
                    o
                }
            };
            row.push(cell);
        }
        // rows where every value is blank are hidden (unless nothing groups)
        if has_values && !any_value && !ev.groups.is_empty() {
            continue;
        }
        table.push(row);
    }

    Ok(Grid {
        columns: columns_json,
        is_group,
        groups: group_names,
        rows: table,
        total: Total::All,
    })
}

/// The key [`sort_by_map`] finds a cell by (blank: `None`): a text as its column stores it, so that
/// two values of a column never share a sort-by value (en-US: `Ωmega` beside `ωmega`; tr-TR: `ILIK`
/// beside `ilik`).
fn out_key(o: &Out, texts: &TextStorage) -> Option<Key> {
    match o {
        // (a column holds no amount past a Currency)
        Out::Blank | Out::Large(_) | Out::Wrong(_) => None,
        Out::Num(x) => Key::of(&CellValue::Real(*x)),
        Out::Cell(c) => Key::related(c, texts),
    }
}

/// Per field: the value of its model sort-by column for each of its values (`sortByColumn`),
/// when it is a grouping column (`groups`: its table and column) that has one.
fn sort_by_keys(ctx: &mut Ctx<'_>, groups: &[Option<(String, String)>]) -> Vec<Option<HashMap<Key, Out>>> {
    groups
        .iter()
        .map(|g| g.as_ref().and_then(|(t, c)| sort_by_map(ctx, t, c)))
        .collect()
}

/// A visual's order of its rows ([`order_spec`]), each grouping column ordered by its model
/// sort-by column when it has one.
struct Sorter {
    lang: TextOrder,
    texts: TextStorage,
    spec: Vec<(usize, bool)>,
    keys: Vec<Option<HashMap<Key, Out>>>,
}

impl Sorter {
    /// The order of `v`'s rows, whose fields group (`is_group`) by a column (`groups`) or not.
    fn new(ctx: &mut Ctx<'_>, v: &Visual, is_group: &[bool], groups: &[Option<(String, String)>]) -> Sorter {
        let spec = order_spec(v, is_group);
        let keys = if spec
            .iter()
            .any(|(i, _)| groups.get(*i).is_some_and(Option::is_some))
        {
            sort_by_keys(ctx, groups)
        } else {
            Vec::new()
        };
        Sorter {
            lang: ctx.text_order(),
            texts: crate::datasrc::relationship_keys(ctx.model),
            spec,
            keys,
        }
    }

    /// Sorts `rows` in the visual's order; rows it does not tell apart keep their order.
    fn sort(&self, rows: &mut [Vec<Out>]) {
        if self.spec.is_empty() {
            return;
        }
        sort::sort_by_keys(
            rows,
            |r| {
                self.spec
                    .iter()
                    .map(|(i, _)| total_key(self.lang, self.value(r, *i)))
                    .collect::<Option<Vec<SortKey>>>()
            },
            |a, b| self.first_difference(|k| Some(compare_keys(a.get(k)?, b.get(k)?))),
            |a, b| self.compare_rows(a, b),
        );
    }

    /// The value row `r` is sorted by in its column `i`: its sort-by column's, else its own.
    fn value<'a>(&'a self, r: &'a [Out], i: usize) -> &'a Out {
        let o = r.get(i).unwrap_or(&Out::Blank);
        self.keys
            .get(i)
            .and_then(Option::as_ref)
            .and_then(|map| map.get(&out_key(o, &self.texts)?))
            .unwrap_or(o)
    }

    /// The order of two rows, their keys made for this comparison alone.
    fn compare_rows(&self, a: &[Out], b: &[Out]) -> std::cmp::Ordering {
        self.first_difference(|k| {
            let (i, _) = self.spec.get(k)?;
            Some(compare(self.lang, self.value(a, *i), self.value(b, *i)))
        })
    }

    /// The first sort column that tells two rows apart, `column(k)` comparing the `k`-th.
    fn first_difference(&self, column: impl Fn(usize) -> Option<std::cmp::Ordering>) -> std::cmp::Ordering {
        self.spec
            .iter()
            .enumerate()
            .filter_map(|(k, (_, desc))| column(k).map(|o| if *desc { o.reverse() } else { o }))
            .find(|o| o.is_ne())
            .unwrap_or(std::cmp::Ordering::Equal)
    }
}

/// The value of `t[c]`'s model sort-by column for each of its values; `None` when it has none.
fn sort_by_map(ctx: &mut Ctx<'_>, t: &str, c: &str) -> Option<HashMap<Key, Out>> {
    let by = model_table(ctx.model, t)
        .and_then(|tb| tb.columns.iter().find(|x| x.name.same_name(c)))
        .and_then(|x| x.sort_by_column.clone())
        .filter(|s| !s.eq_ignore_ascii_case(c))?;
    let (cd, sd) = sorted_pair(ctx, t, c, &by)?;
    let texts = crate::datasrc::relationship_keys(ctx.model);
    let mut map: HashMap<Key, Out> = HashMap::new();
    // a value's key is made at its first row only
    let mut seen = vec![false; cd.values.len()];
    for (code, scode) in cd.codes.iter().zip(sd.codes.iter()) {
        match seen.get_mut(*code as usize) {
            Some(met) if !*met => *met = true,
            _ => continue,
        }
        let Some(k) = Key::related(&cd.values.cell(*code as usize), &texts) else {
            continue;
        };
        map.entry(k).or_insert_with(|| value_of(&sd, *scode as usize));
    }
    Some(map)
}

/// Columns `c` and `by` of table `t`, which `c` is sorted by; `None` when one cannot be read, which the
/// visual says, unless the roles hide it.
fn sorted_pair(ctx: &mut Ctx<'_>, t: &str, c: &str, by: &str) -> Option<(Arc<ColData>, Arc<ColData>)> {
    // (one that the roles hide is named to nobody)
    let roles = ctx.st.security.as_ref();
    if roles.is_some_and(|r| r.check_column(t, by).is_err()) {
        return None;
    }
    match ctx.column(t, c).and_then(|cd| Ok((cd, ctx.column(t, by)?))) {
        Ok(pair) => Some(pair),
        Err(miss) => {
            ctx.note_unordered(t, miss);
            None
        }
    }
}

/// Most values of a grouping column whose sort keys go to the snapshot (`sort_keys`).
const MAX_SORT_KEYS: usize = 2000;

/// [`sort_by_pairs`] as the data's JSON cells.
fn sort_by_cells(ctx: &mut Ctx<'_>, table: &str, column: &str) -> Option<Vec<(Value, Value)>> {
    let pairs = sort_by_pairs(ctx, table, column)?;
    Some(
        pairs
            .iter()
            .map(|(v, by)| (cell_json(v), cell_json(by)))
            .collect(),
    )
}

/// The values of `table[column]`, each with the value of the column's model sort-by column (one
/// pair per value); `None` when it has no sort-by column or a column cannot be read. Visual
/// calculations order their axes with it.
fn sort_by_pairs(ctx: &mut Ctx<'_>, table: &str, column: &str) -> Option<Vec<(CellValue, CellValue)>> {
    let by = model_table(ctx.model, table)
        .and_then(|tb| tb.columns.iter().find(|x| x.name.same_name(column)))
        .and_then(|x| x.sort_by_column.clone())
        .filter(|s| !s.eq_ignore_ascii_case(column))?;
    let (cd, sd) = sorted_pair(ctx, table, column, &by)?;
    let mut seen: HashSet<u32> = HashSet::new();
    let mut out = Vec::new();
    for (code, scode) in cd.codes.iter().zip(sd.codes.iter()) {
        // every value met: the rest of the column adds nothing
        if seen.len() >= cd.values.len() {
            break;
        }
        if !seen.insert(*code) {
            continue;
        }
        if *code as usize >= cd.values.len() {
            continue;
        }
        let s = sd.values.cell(*scode as usize).into_owned();
        out.push((cd.values.cell(*code as usize).into_owned(), s));
    }
    Some(out)
}

/// What [`finish_data`] keeps of a visual's rows besides the first ones, written in its data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Keep {
    /// Nothing.
    First,
    /// Every row too: visual calculations read them.
    Also,
    /// Every row, and none written: each window writes its own (`visual.rows`).
    Only,
}

/// Says in `o`, the data of a visual, which of its filters could not be read (`notes`): the badge.
fn put_ignored(o: &mut Map<String, Value>, mut notes: Vec<String>) {
    notes.dedup();
    if notes.is_empty() {
        return;
    }
    let text: String = notes.join("; ").chars().take(1000).collect();
    o.insert("filters_ignored".into(), Value::Bool(true));
    o.insert("filters_ignored_reason".into(), json!(text));
}

/// Leaves in `grid`, the rows of `v` and of the hidden fields `extra`, those where each of `conditions`, on measures and
/// aggregations, holds.
fn keep_rows(
    ctx: &Ctx<'_>,
    v: &Visual,
    extra: &[FieldRef],
    conditions: &[Cond],
    grid: &mut Grid,
) -> Result<(), Fail> {
    let all: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).chain(extra).collect();
    for c in conditions {
        let at = |o: &Operand| all.iter().position(|x| same_field(x, &operand_field(o)));
        match general::CCond::compile(c, &at, &|_| general::Matched::default(), ctx.text_order()) {
            Some(cc) => grid
                .rows
                .retain(|r| cc.holds(&r.iter().map(general::out_v).collect::<Vec<_>>())),
            // (its values are not among the grid's: without it the rows are others)
            None => return unsupported("a measure filter could not be evaluated"),
        }
    }
    Ok(())
}

/// Orders the rows, applies the measure filters and conditional formatting, and builds
/// `visual.data`. `extra`: the hidden fields the grid holds after the visual's own; `bars`: the
/// error bars whose bounds are among them (`data.error_bars`); `keep`: whether every row is
/// given too, or instead; `skip`: the rows left out before those given, once sorted (a window,
/// [`PreviewLimits::offset`]).
#[allow(clippy::too_many_arguments)]
fn finish_data(
    ctx: &mut Ctx<'_>,
    v: &Visual,
    mut grid: Grid,
    extra: &[FieldRef],
    plan: &Plan,
    rules: &format::Rules,
    notes: Vec<String>,
    bars: &[crate::visual_extras::ErrorBars],
    keep: Keep,
    skip: usize,
) -> Result<(Value, Option<every::Part>), Fail> {
    let shown = v.fields.len();
    let all: Vec<&FieldRef> = v.fields.iter().map(|b| &b.field).chain(extra).collect();
    let pos = |f: &FieldRef| all.iter().position(|x| same_field(x, f));
    // the rows, when the evaluator kept them as columns (sorted; no measure filters them)
    let mut made = ctx.st.as_columns.take();
    // measure and aggregation filters, on the visual's rows
    match &plan.lines {
        Some(lines) => untotalled::keep_lines(v, lines, &mut grid),
        None => keep_rows(ctx, v, extra, &plan.values, &mut grid)?,
    }
    untotalled::keep_columned(v, &plan.values, &mut grid);
    let applied = plan.items.len().saturating_add(plan.values.len());
    ctx.st.kept_groups = match plan.values.is_empty() || made.is_some() {
        true => None,
        false => untotalled::kept(v, &grid),
    };

    // order; categories that cannot be evaluated whole go by their pieces
    if made.is_none() {
        let whole = axis_order::sort(ctx, v, &mut grid, &plan.items);
        if !matches!(whole, Ok(true)) {
            let stop = ctx.s.stop_at(None);
            let sorter = Sorter::new(ctx, v, &grid.is_group, &grid.groups);
            if bicraft_scan::pool::stoppable(stop, || sorter.sort(&mut grid.rows)).is_err() {
                // (its reader left: nobody is shown them, nor are they kept)
                grid.rows.clear();
                ctx.st.note_lack(Lacks::Order, crate::CANCELLED);
            }
        }
        if let Err(f) = whole {
            ctx.st.note_lack(Lacks::Order, f.reason());
        }
    }

    // the rows the data stands for, written or kept
    let cap = match keep {
        _ if is_gantt(v) => ctx.limits.rows_per_visual.min(GANTT_MAX_ROWS),
        Keep::Only => ctx.limits.rows_per_visual,
        Keep::First | Keep::Also => ctx.limits.rows_per_visual.min(crate::visual_rows::written_rows()),
    };
    // (those whose places are worked out later are chosen then)
    let later = ctx.st.scatter_later;
    let points = scatter::asked(v).filter(|_| keep == Keep::Also && !later);
    let every = of_all::asked(v).filter(|_| keep == Keep::Also);
    let map = places::kind(v).filter(|_| points.is_none());
    let cap = match (&points, &every) {
        _ if later => cap.min(bicraft_render::crowd::MANY),
        (Some(_), _) => cap.min(bicraft_render::crowd::MOST),
        (None, None) if map.is_some() => cap.min(places::MOST),
        (None, Some(_)) => cap.min(bicraft_render::cuts::MAX_ROWS),
        (None, None) => cap,
    };
    let held = made.as_ref().map_or(grid.rows.len(), columns::ColumnRows::len);
    let total = match grid.total {
        Total::All => Some(held),
        Total::Counted(n) => Some(n.max(held)),
        Total::Window { all, .. } => Some(all),
        Total::Over(_) | Total::Stopped(_) => None,
    };
    // a window (`visual.rows`): the rows before it left out, once the whole result is sorted
    let before = match grid.total {
        Total::Window { before, .. } => before,
        _ => 0,
    };
    let left = skip.saturating_sub(before).min(grid.rows.len());
    grid.rows.drain(..left);
    let held = held.saturating_sub(left);
    let skip = before.saturating_add(left);
    let truncated = total.is_none_or(|t| t > skip.saturating_add(cap));
    // the analytics' estimates read every row, before those drawn are chosen
    let evaluated = bars
        .iter()
        .filter(|b| b.upper.iter().chain(&b.lower).all(|f| pos(f).is_some()))
        .count();
    let mut estimates = Map::new();
    if !v.visual_extra.is_empty() {
        let whole = skip == 0 && total.is_some_and(|t| t <= held);
        let rows = match &made {
            Some(c) => analytics::Sorted::Columns(c),
            None => analytics::Sorted::Rows(&grid.rows),
        };
        analytics::add(
            &mut estimates,
            v,
            (ctx.model, &ctx.st.axis_ends),
            (&grid.columns, rows),
            whole,
            cap,
            (bars.len(), evaluated),
        );
    }
    // every row, kept as columns
    if keep != Keep::First && made.is_none() {
        let rows = std::mem::take(&mut grid.rows);
        made = columns::ColumnRows::of_rows(rows, all.len(), shown);
    }
    // a measure's type is known by its values: `2024-01-31` written by `FORMAT` is a text, not a date
    for (i, col) in grid.columns.iter_mut().enumerate().take(shown) {
        let measure = col.get("kind").and_then(Value::as_str) == Some("measure");
        let mixed = col.as_object_mut().is_some_and(|c| c.remove(MIXED).is_some());
        let texts = measure
            && !mixed
            && match &made {
                Some(c) => c.texts_only(i),
                None => texts_only(grid.rows.iter().filter_map(|r| r.get(i))),
            };
        if texts {
            col["data_type"] = json!("string");
        } else if measure {
            let dated = match &made {
                Some(c) => c.dated_texts(i),
                None => dated_texts(grid.rows.iter().filter_map(|r| r.get(i))),
            };
            if !dated.is_empty() {
                col[DATED_TEXTS] = json!(dated);
            }
        }
    }
    let nth = |f: &FieldRef, k: usize| {
        all.iter()
            .enumerate()
            .filter(|(_, x)| same_field(x, f))
            .nth(k)
            .map(|(i, _)| i)
    };
    // what dresses the rows is read over every one of them (a colour scale's ends). Power BI hands
    // a custom visual its measure colours row by row in the category's objects: without a category
    // bound, Desktop 2.160.1151.0 drew the static colour, so the renderer does too
    // (docs/formats/bicraft-visuals.md "Bullet chart")
    let (dress, gradient_legend) = {
        let rows: &dyn every::Numbers = match &made {
            Some(c) => c,
            None => &grid.rows,
        };
        let fields = (all.as_slice(), shown);
        (
            every::Dress::of(rules, bars, fields, rows, has_category(v)),
            rules.gradient_legend(rows, &nth),
        )
    };
    // a chart's whole range over a continuous axis (`visual.rows`): the rows drawn chosen now,
    // from every row, so only those are kept
    let chosen = match &mut made {
        Some(c) if ctx.limits.reduce && !truncated && total == Some(held) => {
            crate::visual_rows::continuous_kept(&grid.columns, c).map(|(on, m)| {
                c.keep(&on);
                m
            })
        }
        _ => None,
    };
    let want = match later {
        true => None,
        false => ctx.st.scatter_want.take(),
    };
    // the rows of a map were chosen from every one of them
    let mut of_places = false;
    if let (Some(a), Some(c), true) = (&points, &mut made, skip == 0 && total == Some(held)) {
        let kept = match &want {
            Some(scatter::Want::Part(p)) => Some(p.rows(a, c).map_err(Fail::Unsupported)?),
            Some(scatter::Want::Every | scatter::Want::Between(_)) => None,
            None => scatter::drawn(v, a, c).map(|f| {
                if f.told.is_object() {
                    estimates.insert(bicraft_render::crowd::KEY.into(), f.told);
                }
                f.rows
            }),
        };
        if let Some(rows) = kept {
            let at: Vec<u32> = rows.iter().filter_map(|r| u32::try_from(*r).ok()).collect();
            c.reorder(&at);
        }
    }
    if let (Some(a), Some(c), true) = (&every, &mut made, skip == 0 && total == Some(held)) {
        let kept = match &want {
            Some(scatter::Want::Between(ends)) => Some(bicraft_render::whole::between(a, c, *ends)),
            Some(_) => None,
            None => bicraft_render::whole::of_rows(a, c).map(|f| {
                estimates.insert(bicraft_render::whole::KEY.into(), f.told);
                f.rows
            }),
        };
        if let Some(rows) = kept {
            let at: Vec<u32> = rows.iter().filter_map(|r| u32::try_from(*r).ok()).collect();
            c.reorder(&at);
        }
    }
    if let (Some(_), None, Some(c), true) = (&map, &want, &mut made, skip == 0 && total == Some(held))
        && let Some((f, missed)) = places::drawn(ctx.model, v, c)
    {
        if missed > 0 {
            estimates.insert("missed_places".into(), json!(missed));
        }
        if f.told.is_object() {
            estimates.insert(bicraft_render::crowd::KEY.into(), f.told);
        }
        let at: Vec<u32> = f.rows.iter().filter_map(|r| u32::try_from(*r).ok()).collect();
        c.reorder(&at);
        of_places = true;
    }
    if matches!(want, Some(scatter::Want::Every)) {
        ctx.st.scatter_rows = made.take();
    }
    for r in &grid.rows {
        ctx.st.note_past_row(r, &grid.columns);
        for (i, _) in (r.iter().enumerate()).filter(|(_, o)| out_num(o).is_some_and(f64::is_nan)) {
            ctx.st.note_nan(i);
        }
    }
    for (i, col) in grid.columns.iter().enumerate().take(shown) {
        if made.as_ref().is_some_and(|m| m.has_nan(i)) {
            ctx.st.note_nan(i);
        }
        if made.as_ref().is_some_and(|m| m.past_currency(i)) {
            let name = col.get("name").and_then(Value::as_str).unwrap_or_default();
            ctx.st.note_past(name);
        }
    }
    // the first rows written, or every row kept
    let (first, dressed, part) = match made {
        Some(rows) => {
            let part = every::Part { rows, dress };
            let written = match keep {
                Keep::Only => 0,
                Keep::First | Keep::Also => cap.min(part.rows.len()),
            };
            let (first, dressed) = part.window(&(0..written).collect::<Vec<_>>());
            (first, dressed, Some(part))
        }
        None => {
            let rows = grid.rows.get(..cap.min(grid.rows.len())).unwrap_or_default();
            let row = |r: &Vec<Out>| Value::Array(r.iter().take(shown).map(out_json).collect());
            (rows.iter().map(row).collect(), dress.write(rows), None)
        }
    };
    // a grouping column with a model sort-by column: its values' sort keys, so the renderer
    // orders legend series and matrix column groups as the model says (Desktop's way)
    for (i, col) in grid.columns.iter_mut().enumerate().take(shown) {
        let Some(Some((t, c))) = grid.groups.get(i) else {
            continue;
        };
        if let Some(pairs) = sort_by_cells(ctx, t, c)
            && pairs.len() <= MAX_SORT_KEYS
            && let Some(o) = col.as_object_mut()
        {
            let keys: Vec<Value> = pairs.into_iter().map(|(v, k)| json!([v, k])).collect();
            o.insert("sort_keys".into(), Value::Array(keys));
        }
    }
    let mut o = Map::new();
    o.insert("status".into(), json!("ok"));
    o.insert("columns".into(), Value::Array(grid.columns));
    o.insert("rows".into(), first);
    // (a heat map, or a sample, is made from every row and says so)
    let told = [bicraft_render::crowd::KEY, bicraft_render::whole::KEY];
    let truncated = truncated && !of_places && !told.iter().any(|k| estimates.contains_key(*k));
    o.insert("truncated".into(), json!(truncated));
    o.insert("total_rows".into(), json!(total));
    if let Total::Over(n) = grid.total {
        o.insert("total_rows_over".into(), json!(n));
    }
    // an export stopped at its time budget: the rows made until then
    if let Total::Stopped(d) = grid.total {
        o.insert("stopped_after_s".into(), json!(d.as_secs()));
    }
    dressed.put(&mut o);
    if let Some(g) = gradient_legend {
        o.insert("gradient_legend".into(), g);
    }
    o.extend(estimates);
    if applied > 0 {
        o.insert("filters_applied".into(), json!(applied));
    }
    if let Some(m) = chosen {
        o.insert(crate::visual_rows::REDUCED.into(), m);
    }
    put_ignored(&mut o, notes);
    Ok((Value::Object(o), part))
}

/// The order of a visual's rows, as (field index, descending): its saved sort, else (a Gantt) its
/// categories and task, else its grouping columns in field order; ties broken by the other grouping columns,
/// ascending in field order (Desktop 2.158's query orders a table sorted by Date by its next
/// columns too: rows of one date by Libellé, A to Z). `is_group`: whether each field groups.
fn order_spec(v: &Visual, is_group: &[bool]) -> Vec<(usize, bool)> {
    let shown = v.fields.len();
    let projections = projections(v);
    let grouped = is_group.iter().take(shown).any(|g| *g);
    let mut spec = sort_spec(v, &projections);
    let gantt = is_gantt(v);
    if spec.is_empty() && gantt {
        // a Gantt without a saved sort: by its categories, then by task name, A to Z (Desktop
        // 2.160 drew a file without `sortDefinition` so, docs/formats/gantt.md)
        for role in ["Category", "Task"] {
            spec.extend(
                v.fields
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| b.role.eq_ignore_ascii_case(role))
                    .map(|(i, _)| (i, false)),
            );
        }
    }
    if spec.is_empty() {
        let first_value = is_group.iter().take(shown).position(|g| !*g);
        let by_value = v.visual_type.as_deref().is_some_and(sorts_by_value);
        match first_value {
            Some(i) if by_value && grouped => spec.push((i, true)),
            _ => spec.extend(
                is_group
                    .iter()
                    .take(shown)
                    .enumerate()
                    .filter(|(_, g)| **g)
                    .map(|(i, _)| (i, false)),
            ),
        }
    }
    // ties: the other grouping columns, ascending in field order (Desktop 2.158's query orders
    // a table sorted by Date by its next columns too: rows of one date by Libellé, A to Z)
    let tie: Vec<(usize, bool)> = is_group
        .iter()
        .take(shown)
        .enumerate()
        .filter(|(i, g)| **g && !spec.iter().any(|(j, _)| j == i))
        .map(|(i, _)| (i, false))
        .collect();
    spec.extend(tie);
    spec
}

#[cfg(test)]
#[path = "preview_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "preview_filters_tests.rs"]
mod filters_tests;

#[cfg(test)]
#[path = "preview_grid_tests.rs"]
mod grid_tests;
#[cfg(test)]
#[path = "preview_large_tests.rs"]
mod large_tests;

#[cfg(test)]
#[path = "preview_sort_tests.rs"]
mod sort_tests;

#[cfg(test)]
#[path = "preview_said_tests.rs"]
mod said_tests;

#[cfg(test)]
#[path = "preview_refused_filters_tests.rs"]
mod refused_filters_tests;

#[cfg(test)]
#[path = "preview_rest_tests.rs"]
mod rest_tests;

#[cfg(test)]
#[path = "preview_own_tests.rs"]
mod own_tests;

#[cfg(test)]
#[path = "preview_untotalled_tests.rs"]
mod untotalled_tests;

#[cfg(test)]
#[path = "preview_visual_query_tests.rs"]
mod visual_query_tests;

#[cfg(test)]
#[path = "preview_language_tests.rs"]
mod language_tests;

#[cfg(test)]
#[path = "preview_show_tests.rs"]
mod show_tests;

/// Tests: whether the session holds a backup handed over by `file.open`, and whether its store
/// is open.
#[cfg(test)]
pub(crate) fn seed_state(s: &Session) -> (bool, bool) {
    let st = s.preview.lock();
    (st.seeded.is_some(), matches!(st.store, Some(Ok(_))))
}

#[cfg(test)]
#[path = "preview_calc_table_tests.rs"]
mod calc_table_tests;
#[cfg(test)]
#[path = "preview_held_tests.rs"]
pub(crate) mod held_tests;
#[cfg(test)]
#[path = "memory_budget_tests.rs"]
mod memory_budget_tests;
#[cfg(test)]
#[path = "memory_limit_tests.rs"]
mod memory_limit_tests;
#[cfg(test)]
#[path = "memory_reals_tests.rs"]
mod memory_reals_tests;
#[cfg(test)]
#[path = "memory_values_tests.rs"]
mod memory_values_tests;
#[cfg(test)]
#[path = "open_cold_tests.rs"]
mod open_cold_tests;
#[cfg(test)]
#[path = "open_seed_tests.rs"]
mod open_seed_tests;
#[cfg(test)]
#[path = "preview_plans_tests.rs"]
mod plans_tests;
#[cfg(test)]
#[path = "secured_states_tests.rs"]
mod secured_states_tests;

/// Tests: gates a DAX query stops at once it holds its preview state (the main one or a fork),
/// selected by a token in its text (a `// gate:<name>` comment). A gate opens when `need` queries
/// stand at it, or when the test opens it; a query never waits more than 20 s (a gate that
/// times out records it, the test fails instead of hanging).
#[cfg(test)]
pub(crate) mod test_gate {
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};

    pub(crate) struct Gate {
        token: String,
        need: usize,
        state: Mutex<(usize, bool, bool)>,
        cv: Condvar,
    }

    static GATES: Mutex<Vec<Arc<Gate>>> = Mutex::new(Vec::new());

    impl Gate {
        /// A gate for queries whose text holds `// gate:<name>`.
        pub(crate) fn new(name: &str, need: usize) -> Arc<Gate> {
            let g = Arc::new(Gate {
                token: format!("// gate:{name}"),
                need,
                state: Mutex::new((0, false, false)),
                cv: Condvar::new(),
            });
            GATES.lock().unwrap().push(Arc::clone(&g));
            g
        }

        pub(crate) fn open(&self) {
            self.state.lock().unwrap().1 = true;
            self.cv.notify_all();
        }

        /// Queries that reached it.
        pub(crate) fn arrived(&self) -> usize {
            self.state.lock().unwrap().0
        }

        /// Some query gave up waiting at it.
        pub(crate) fn timed_out(&self) -> bool {
            self.state.lock().unwrap().2
        }

        fn pass(&self) {
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut st = self.state.lock().unwrap();
            st.0 += 1;
            self.cv.notify_all();
            while st.0 < self.need && !st.1 {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    st.2 = true;
                    return;
                }
                st = self.cv.wait_timeout(st, left).unwrap().0;
            }
        }
    }

    /// Removes the gate (its test is over).
    pub(crate) fn remove(g: &Arc<Gate>) {
        GATES.lock().unwrap().retain(|x| !Arc::ptr_eq(x, g));
    }

    /// Called by `dax.evaluate` once it holds its state.
    pub(crate) fn pass(text: &str) {
        pass_gates(text);
        PANICS.with(|p| p.set(text.contains("panic:scan")));
        SCANS.with(|s| s.replace(text.replace("// scans:", "// gate:")));
    }

    fn pass_gates(text: &str) {
        let gates: Vec<Arc<Gate>> = GATES
            .lock()
            .unwrap()
            .iter()
            .filter(|g| text.contains(&g.token))
            .cloned()
            .collect();
        for g in gates {
            g.pass();
        }
    }

    thread_local! {
        static PANICS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
        static SCANS: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    }

    /// Panics once in a question that says `// panic:scan`, while it makes a grouped scan others may wait for; one that says
    /// `// scans:<name>` stops there at the gate `<name>`, once.
    pub(crate) fn scanning() {
        assert!(!PANICS.with(|p| p.replace(false)), "a test's panic");
        pass_gates(&SCANS.with(|s| s.take()));
    }
}
#[cfg(test)]
#[path = "concurrency_tests.rs"]
mod concurrency_tests;
#[cfg(test)]
#[path = "many_readers_tests.rs"]
mod many_readers_tests;

/// Whether `v` is a matrix: the built-in one, or BIcraft's (`crate::table_pack::matrix`), whose
/// roles have the same names.
pub(crate) fn is_matrix(v: &Visual) -> bool {
    let ty = v.visual_type.as_deref().unwrap_or("");
    ty == "pivotTable" || ty.eq_ignore_ascii_case(crate::table_pack::matrix::GUID)
}

/// Whether a BIcraft visual (bvis or chart pack) binds a field to one of its grouping (category)
/// roles.
fn has_category(v: &Visual) -> bool {
    let guid = v.visual_type.as_deref().unwrap_or("");
    let mut roles = crate::bvis::registry_roles(guid);
    roles.extend(crate::chart_pack::registry_roles(guid));
    roles.iter().any(|(name, kind, _)| {
        matches!(kind, bicraft_visuals::RoleKind::Grouping) && v.fields.iter().any(|f| f.role == *name)
    })
}
