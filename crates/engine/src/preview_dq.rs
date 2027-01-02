//! DirectQuery tables read from their sources (G10, first lot; BIcraft's own design, see
//! `crate::direct_query` and docs/formats/model-objects.md "Storage mode").
//!
//! [`table`] runs a DirectQuery table's M query through BIcraft's Power Query evaluator with the
//! connectors the session allows (`view.set_direct_query`), wrapped so that the source returns
//! the model's columns only and, for a visual, only the rows its sendable filters keep:
//!
//! ```text
//! let bicraft_dq_source = <the table's query>,
//!     bicraft_dq_columns = Table.SelectColumns(bicraft_dq_source, {<model columns>}),
//!     bicraft_dq_rows = Table.SelectRows(bicraft_dq_columns, each <conditions>)
//! in  bicraft_dq_rows
//! ```
//!
//! Query folding (docs/formats/data-sources.md "Query folding") turns both steps into the
//! source query where it can; what does not fold runs locally over the rows returned. More rows
//! than the session's cap are refused, never cut. The rows are kept for the session ([`Cache`],
//! by table and query text, within [`MAX_CACHED_CELLS`]); `view.set_direct_query`,
//! `model.refresh` and any change to the queries or to the settings of the sources
//! (`crate::direct_query::changes_sources`) read them again. Nothing is written to the file.
//!
//! [`compute`] evaluates a visual. Its filters are sent to the source only when that cannot
//! change the answer ([`pushable`]): conditions on whole-number or logical columns of the
//! DirectQuery table that drop blank rows as DAX does, in a visual whose measures never remove or
//! replace filters (no `CALCULATE`, `ALL*`, time intelligence, …), without calculation groups or
//! calculated columns over that table. Such a visual is evaluated on a state of its own whose
//! table holds just the rows sent back, so no cache of the session ever sees partial rows. Every
//! other visual reads the whole table. A visual that read a DirectQuery table says so in its
//! `direct_query` entry.
//!
//! Before that, a visual that needs only grouped sums, counts, minimums, maximums, distinct counts
//! and averages of one DirectQuery table, grouped by its own columns, gets them from the source
//! as a `GROUP BY` query (`preview_dq_agg.rs`); the entry's `path` says which ran (`aggregate`
//! or `rows`). The rows of a large table that are mostly alike in the columns a visual reads are asked for once each, with
//! their number (`counted`, `preview_dq_counted.rs`).

#[path = "preview_dq_agg.rs"]
mod agg;
pub(super) use agg::formats::DONE as FORMATS_DONE;
pub(in crate::preview) use agg::others::{distinct_keys, many_side, unmatched};
pub(in crate::preview) use agg::query::{
    Rewritten, answer as query_from_groups, columns as query_columns, with_parentheses,
};
pub(in crate::preview) use agg::valued_by_rows;
#[path = "preview_dq_codes.rs"]
pub(super) mod codes;
#[path = "preview_dq_counted.rs"]
mod counted;
#[path = "preview_dq_firsts.rs"]
mod firsts;
pub(in crate::preview) use firsts::{MOST_KEYS, answer as first_rows};
#[path = "preview_dq_runs.rs"]
mod runs;

use bicraft_model::NameCase;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_data::m::Chunked;
use bicraft_data::{CellValue, Chunk, Values};
use bicraft_locale::collation::TextOrder;
use bicraft_model::{DataType, SemanticModel, Table};
use bicraft_report::Visual;
use serde_json::{Value, json};

use super::filters::{Applied, CmpOp, Cond, Item, Operand, Val};
use super::fork::Inherited;
use super::store::{ColData, LiteralTable, Miss, keyed_table, literal_key, model_table};
use super::{PreviewLimits, State, compute_visual, general, memory, plan, source_inputs};
use crate::Session;

/// Most cells (rows × columns) of source rows the session keeps.
const MAX_CACHED_CELLS: usize = 50_000_000;
/// Longest time one source query may take, in milliseconds.
const MAX_MILLIS: u64 = 300_000;
/// Largest whole number sent in a condition (folding compares numbers up to 2^53 exactly).
const MAX_EXACT: f64 = 9_007_199_254_740_992.0;

/// What one source query brought back.
#[derive(Debug)]
pub(super) struct Fetched {
    pub data: Arc<LiteralTable>,
    pub meta: Arc<Meta>,
}

/// How rows were read: the connectors, the native queries sent, rows, BIcraft's own time and
/// the conditions sent.
#[derive(Debug)]
pub(super) struct Meta {
    pub connectors: Vec<&'static str>,
    pub queries: Vec<String>,
    pub rows: usize,
    pub millis: u64,
    pub filters: Vec<String>,
    /// `rows` (the table's rows), `counted` (its different rows and how many times it holds each,
    /// `preview_dq_counted.rs`) or `aggregate` (one row per group, `preview_dq_agg.rs`).
    pub path: &'static str,
    /// When the source answered, in milliseconds since 1970.
    pub read_at: u64,
}

/// Cache key: lower-cased table name and the hash of the query text with what it reads.
type Key = (String, u64);

/// Source rows kept for the session.
#[derive(Default)]
pub(super) struct Cache {
    entries: HashMap<Key, (u64, usize, Arc<Fetched>)>,
    /// Column types of each table's query, by the same key (no filters).
    schemas: HashMap<Key, Arc<HashMap<String, Src>>>,
    /// The last whole-table read of each table (lower-cased name, [`literal_key`]: the same under roles is
    /// another), for the visuals' notes.
    last: HashMap<(String, u64), Arc<Meta>>,
    /// Whether the source runs each grouped query whole (`preview_dq_agg.rs`), by the same key.
    folds: HashMap<Key, bool>,
    /// The distinct values of a text column as the source holds them (`None`: not asked of the
    /// source), by the same key.
    texts: HashMap<Key, Option<Arc<Vec<String>>>>,
    /// The distinct pairs of two text columns as the source holds them, by the same key.
    pairs: HashMap<Key, Option<Arc<Vec<TextPair>>>>,
    /// How many keys a dimension has when its key column holds each non-null value once at the
    /// source (`preview_dq_agg.rs`; `None`: it does not), by the key of its distinct-keys query.
    unique: HashMap<Key, Option<usize>>,
    /// The distinct values of a relationship's column (`preview_dq_others.rs`; `None`: the source
    /// did not say), by the key of the query that groups them.
    keys: HashMap<Key, Option<Arc<Vec<CellValue>>>>,
    /// How many rows a table has under the conditions sent (`preview_dq_agg.rs`, `spread`;
    /// `None`: the source did not say), by the key of the query that counts them.
    counts: HashMap<Key, Option<usize>>,
    /// Whether the source's upper-cased join of a text relationship meets the keys the model
    /// relates (`preview_dq_agg.rs`, `upper_agrees`), by the key of its query.
    upper: HashMap<Key, bool>,
    cells: usize,
    next: u64,
    /// What the queries read when all this was read (`source_inputs`).
    inputs: Option<u64>,
    /// Since when something is kept.
    since: Option<Instant>,
    /// Since when a source that failed is left alone, and for how long.
    retry: Option<(Instant, Duration)>,
}

impl Cache {
    pub(super) fn clear(&mut self) {
        *self = Cache::default();
    }

    /// The time left before what is kept is `most` old.
    pub(super) fn old_in(&self, most: Duration) -> Option<Duration> {
        self.since.map(|t| most.saturating_sub(t.elapsed()))
    }

    /// The time left before a source that failed is asked again.
    pub(super) fn retry_in(&self) -> Option<Duration> {
        self.retry
            .map(|(since, after)| after.saturating_sub(since.elapsed()))
    }

    /// A source failed, to be asked again `after` a while: the soonest of those that did.
    fn failed(&mut self, after: Duration) {
        if self.retry_in().is_none_or(|left| after < left) {
            self.retry = Some((Instant::now(), after));
        }
    }

    /// What a source did not tell may be asked again; what it told is kept.
    pub(super) fn forget_failures(&mut self) {
        self.retry = None;
        self.folds.retain(|_, told| *told);
        self.upper.retain(|_, told| *told);
        self.texts.retain(|_, told| told.is_some());
        self.unique.retain(|_, told| told.is_some());
        self.keys.retain(|_, told| told.is_some());
        self.counts.retain(|_, told| told.is_some());
    }

    /// Nothing read under other queries or settings than `inputs` is kept: a change of them is a refresh, one that is
    /// taken back too, and what was read before both is older still.
    fn under(&mut self, inputs: u64) {
        if self.inputs != Some(inputs) {
            self.clear();
            self.inputs = Some(inputs);
        }
    }

    fn get(&self, key: &Key) -> Option<Arc<Fetched>> {
        self.entries.get(key).map(|(_, _, f)| Arc::clone(f))
    }

    /// Keeps `f` unless it alone is over the cap; the oldest entries go first.
    fn put(&mut self, key: Key, f: Arc<Fetched>) {
        let cells = counted::cells(&f);
        if cells > MAX_CACHED_CELLS {
            return;
        }
        while self.cells.saturating_add(cells) > MAX_CACHED_CELLS {
            let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, (at, _, _))| *at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some((_, n, _)) = self.entries.remove(&oldest) {
                self.cells = self.cells.saturating_sub(n);
            }
        }
        self.since.get_or_insert_with(Instant::now);
        self.next = self.next.wrapping_add(1);
        if let Some((_, n, _)) = self.entries.insert(key, (self.next, cells, f)) {
            self.cells = self.cells.saturating_sub(n);
        }
        self.cells = self.cells.saturating_add(cells);
    }
}

fn cache(s: &Session) -> std::sync::MutexGuard<'_, Cache> {
    s.preview
        .dq
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Keeps what a source told of a query (`put`), unless the call was stopped while it asked: its time was over
/// or its caller left, and that nothing came back says nothing of the source.
fn learn<T>(s: &Session, put: impl FnOnce(&mut Cache) -> T) {
    if !s.is_cancelled() {
        put(&mut cache(s));
    }
}

/// One condition sent to the source: the M comparison of a source column.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct Pushed {
    pub column: String,
    pub m: String,
    /// A condition of the roles held ([`under_roles`]), whose rows are filtered again whatever comes.
    pub roles: bool,
}

/// The step that keeps the rows the conditions of roles do: the source may then send more texts than they
/// name ([`bicraft_data::SourceOptions::wider_text`]).
const ROLES_STEP: &str = "bicraft_dq_roles";

/// The step of a table's own query that holds the rows roles keep and no other ([`only`]).
const ROLE_ROWS: &str = "bicraft_role_rows";

/// An M text literal (quotes doubled, `#(` and control characters escaped).
pub(super) fn m_text(s: &str) -> String {
    bicraft_data::m::transform::text(s)
}

/// The source column of each data column of `columns` (calculated columns are computed here).
fn source_columns(columns: &[bicraft_model::Column]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for c in columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
    {
        let name = c.source_column.clone().unwrap_or_else(|| c.name.clone());
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

/// The table's query with the column selection, the conditions and the grouping (the arguments
/// of `Table.Group` after the table) as steps of their own.
fn wrap(expr: &str, columns: Option<&[String]>, filters: &[Pushed], group: Option<&str>) -> String {
    let mut out = format!("let\n    bicraft_dq_source =\n{expr}\n,\n");
    let mut last = "bicraft_dq_source";
    if let Some(cols) = columns.filter(|c| !c.is_empty()) {
        let list: Vec<String> = cols.iter().map(|c| m_text(c)).collect();
        out.push_str(&format!(
            "    bicraft_dq_columns = Table.SelectColumns({last}, {{{}}}),\n",
            list.join(", ")
        ));
        last = "bicraft_dq_columns";
    }
    if !filters.is_empty() {
        let conds: Vec<&str> = filters.iter().map(|f| f.m.as_str()).collect();
        let step = if filters.iter().any(|f| f.roles) {
            ROLES_STEP
        } else {
            "bicraft_dq_rows"
        };
        out.push_str(&format!(
            "    {step} = Table.SelectRows({last}, each {}),\n",
            conds.join(" and ")
        ));
        last = step;
    }
    if let Some(g) = group {
        out.push_str(&format!("    bicraft_dq_group = Table.Group({last}, {g}),\n"));
        last = "bicraft_dq_group";
    }
    out.push_str(&format!(
        "    bicraft_dq_result = {last}\nin\n    bicraft_dq_result"
    ));
    out
}

fn key_of(s: &Session, t: &Table, text: &str) -> Key {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut h);
    let inputs = source_inputs(s);
    cache(s).under(inputs);
    inputs.hash(&mut h);
    literal_key(t).hash(&mut h);
    (t.name.to_lowercase(), h.finish())
}

/// The DirectQuery table `t` read from its source, with `filters` sent along (empty: every row)
/// and, with `wanted`, only those of its model columns (by name; `None`: every column): from the
/// session's cache, else by a source query.
pub(super) fn table(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    filters: &[Pushed],
    wanted: Option<&[String]>,
) -> Result<Arc<Fetched>, Miss> {
    crate::direct_query::runnable(s, t)
        .map_err(|why| Miss::Unavailable(crate::storage_mode::direct_query_reason(&t.name, &why)))?;
    let expr = crate::direct_query::source_query(t).unwrap_or_default();
    let expr = expr.as_str();
    // the model columns read: every data column, or those wanted
    let read: Vec<bicraft_model::Column> = match wanted {
        None => t.columns.clone(),
        Some(w) => t
            .columns
            .iter()
            .filter(|c| c.expression.is_some() || w.iter().any(|n| n.same_name(&c.name)))
            .cloned()
            .collect(),
    };
    let whole = wanted.is_none();
    let columns = source_columns(&read);
    let text = wrap(expr, Some(&columns), filters, None);
    let key = key_of(s, t, &text);
    {
        // one lock for the lookup and the note (a second lock here would wait on the first)
        let mut c = cache(s);
        if let Some(f) = c.get(&key) {
            if filters.is_empty() && whole {
                c.last
                    .insert((key.0.clone(), literal_key(t)), Arc::clone(&f.meta));
            }
            return Ok(f);
        }
    }
    // the different rows and their number, where they are far fewer
    let way = match whole {
        true => counted::Way::Rows(false),
        false => counted::way(s, model, t, filters, &read),
    };
    let counted = || counted::read(s, model, t, filters, &read);
    if let Some(f) = matches!(way, counted::Way::Counted).then(counted).flatten() {
        let f = Arc::new(f);
        cache(s).put(key, Arc::clone(&f));
        return Ok(f);
    }
    let shape = Shape::rows(&read);
    let r = match run(s, model, t, expr, &text, filters, &shape) {
        // a model column the query does not name exactly: the query's columns as they are
        Err(Run::Column(_)) => run(
            s,
            model,
            t,
            expr,
            &wrap(expr, None, filters, None),
            filters,
            &shape,
        ),
        Err(e) if matches!(way, counted::Way::Rows(true)) && counted::too_many(&e) => counted().ok_or(e),
        r => r,
    };
    let f = Arc::new(r.map_err(|e| match e {
        Run::Column(m) | Run::Miss(m) => m,
    })?);
    let mut c = cache(s);
    if filters.is_empty() && whole {
        c.last
            .insert((key.0.clone(), literal_key(t)), Arc::clone(&f.meta));
    }
    c.put(key, Arc::clone(&f));
    Ok(f)
}

/// Most statements that do not depend on each other sent at once for one visual.
const MOST_TOGETHER: usize = 4;

/// How many connections to a source the statements of a visual may take at once: [`MOST_TOGETHER`], or fewer where the model says so
/// (`dataSourceDefaultMaxConnections`, `maxParallelismPerQuery`: the options of the published models; docs/formats/model-objects.md).
fn connections(model: &SemanticModel) -> usize {
    let set = |name: &str| {
        let n = model.extra.get(name).and_then(Value::as_u64)?;
        usize::try_from(n).ok().filter(|n| *n > 0)
    };
    ["dataSourceDefaultMaxConnections", "maxParallelismPerQuery"]
        .into_iter()
        .filter_map(set)
        .fold(MOST_TOGETHER, usize::min)
}

/// `ask` of each of `items`, statements that do not depend on each other, a few at once ([`connections`]); in their order. One that
/// panics has asked nothing.
fn together<T: Sync, R: Send>(
    model: &SemanticModel,
    items: &[T],
    ask: impl Fn(&T) -> Option<R> + Sync,
) -> Vec<Option<R>> {
    let hands = connections(model).min(items.len());
    if hands < 2 {
        return items.iter().map(ask).collect();
    }
    let next = std::sync::atomic::AtomicUsize::new(0);
    let told: Vec<std::sync::Mutex<Option<R>>> = items.iter().map(|_| std::sync::Mutex::new(None)).collect();
    let work = || {
        while let Some((item, slot)) = {
            let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            items.get(i).zip(told.get(i))
        } {
            let r = ask(item);
            *slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = r;
        }
    };
    let call = crate::call_scope::here();
    let ends = bicraft_env::deadline::here();
    std::thread::scope(|scope| {
        let mut helpers = Vec::new();
        for _ in 1..hands {
            let help = || {
                let _call = crate::call_scope::within(&call);
                let _ends = bicraft_env::deadline::enter(ends.clone());
                work();
            };
            // (where no thread can be had, this one does it all)
            match std::thread::Builder::new().spawn_scoped(scope, help) {
                Ok(h) => helpers.push(h),
                Err(_) => break,
            }
        }
        work();
        for h in helpers {
            let _ = h.join();
        }
    });
    told.into_iter()
        .map(|slot| {
            slot.into_inner()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        })
        .collect()
}

/// `ask`, which asks a source; a failure of the network, or an answer that did not come in the time a source is given, is noted:
/// the source is asked again after a while (`crate::direct_query::retry_after`). Credentials that were refused are not: an account may
/// be locked for trying.
fn asking<T>(s: &Session, ask: impl FnOnce() -> T) -> T {
    use bicraft_data::connect::{ConnectErrorKind, take_failure};
    let _ = take_failure();
    // (a statement nobody waits for any more is stopped at the source)
    let _ends =
        (!bicraft_env::deadline::is_placed()).then(|| bicraft_env::deadline::stop_with(s.cancel_flags()));
    let started = Instant::now();
    let told = ask();
    let network = take_failure() == Some(ConnectErrorKind::Network);
    let most = Duration::from_millis(MAX_MILLIS);
    if let Some(after) = crate::direct_query::retry_after(network, started.elapsed(), most)
        && !s.is_cancelled()
    {
        cache(s).failed(after);
    }
    told
}

/// Why a source query failed: a column the selection names is not in the query, or anything
/// else.
enum Run {
    Column(Miss),
    Miss(Miss),
}

/// The options a source query runs with: the session's connectors for `expr`, its row cap.
fn options(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    expr: &str,
    text: &str,
) -> Result<bicraft_data::SourceOptions, Miss> {
    let families: Vec<String> = crate::query_folding::needed_connectors(s, expr)
        .into_iter()
        .map(str::to_string)
        .collect();
    let (connectors, _) = {
        let _live = crate::call_scope::live_table();
        crate::refresh::connectors(s, &families, s.direct_query.links)
            .map_err(|e| Miss::Error(format!("table '{}' (DirectQuery): {e}", t.name)))?
    };
    let limits = bicraft_data::Limits {
        max_rows: s.direct_query.max_rows(),
        max_millis: MAX_MILLIS,
        ..bicraft_data::Limits::default()
    };
    let mut opts = crate::datasrc::source_options(
        Some(model),
        &s.privacy,
        &t.name,
        text,
        s.data_root.as_deref(),
        limits,
    );
    opts.connectors = connectors;
    opts.cancel = Some(bicraft_data::m::Cancel::new(s.cancel_flags()));
    // the rows' text is stored as the model stores it (`run`) and the filters applied again
    opts.stored_text = true;
    opts.wider_text = text.contains(ROLES_STEP);
    let (clock, _) = crate::refresh::now();
    crate::clock::set_on(&mut opts, clock, None);
    Ok(opts)
}

fn miss_of(t: &Table, e: &bicraft_data::Error, cap: usize, root: Option<&std::path::Path>) -> Miss {
    let text = crate::datasrc::describe(e, root);
    match e {
        bicraft_data::Error::LimitExceeded(m) if m.contains("rows") => Miss::Error(format!(
            "{}: table '{}' gets more than {cap} rows from its source, which this question needs one by \
             one (view.set_direct_query max_rows raises the cap; a filter, or a measure the source can \
             group, needs fewer)",
            counted::TOO_MANY,
            t.name
        )),
        bicraft_data::Error::UnsupportedSource(_) | bicraft_data::Error::ExternalSource(_) => {
            Miss::Unavailable(format!("table '{}' (DirectQuery): {text}", t.name))
        }
        _ => Miss::Error(format!("table '{}' (DirectQuery): {text}", t.name)),
    }
}

/// The model columns a source query's rows are read as.
struct Shape<'a> {
    /// The columns the query returns (by their source names).
    fetched: &'a [bicraft_model::Column],
    /// Columns the query does not return: blank on every row.
    absent: &'a [bicraft_model::Column],
    /// Lower-cased model names of counts whose 0 is blank (DAX's `COUNT` of no value).
    zero_blank: &'a [String],
    path: &'static str,
}

impl<'a> Shape<'a> {
    fn rows(columns: &'a [bicraft_model::Column]) -> Shape<'a> {
        Shape {
            fetched: columns,
            absent: &[],
            zero_blank: &[],
            path: "rows",
        }
    }
}

/// Runs `text` (the wrapped query of `t`, whose own query is `expr`) against the source, its
/// rows read as `shape` says.
fn run(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    expr: &str,
    text: &str,
    filters: &[Pushed],
    shape: &Shape<'_>,
) -> Result<Fetched, Run> {
    let mut opts = options(s, model, t, expr, text).map_err(Run::Miss)?;
    opts.currencies = crate::datasrc::currencies(shape.fetched);
    let cap = s.direct_query.max_rows();
    let root = s.data_root.as_deref();
    let started = Instant::now();
    // each column's rows coded as they stream
    let mut coded: Vec<codes::Coder> = Vec::new();
    let mut received = 0usize;
    let d = {
        let mut sink = |chunk: Chunk| -> Result<(), bicraft_data::Error> {
            received = received.saturating_add(chunk.row_count());
            let columns = chunk.into_columns();
            if coded.is_empty() {
                coded = columns.iter().map(codes::Coder::new).collect();
            }
            if columns.len() != coded.len() {
                return Err(bicraft_data::Error::InvalidTable(
                    "a chunk's columns are not the answer's".into(),
                ));
            }
            for (c, coder) in columns.into_iter().zip(coded.iter_mut()) {
                coder.push(c.values)?;
            }
            Ok(())
        };
        asking(s, || {
            bicraft_data::m::folding::diagnose_chunks(text, &opts, &mut sink)
        })
        .map_err(|e| Run::Miss(miss_of(t, &e, cap, root)))?
    };
    let queries: Vec<String> = d
        .requests
        .iter()
        .filter(|r| r.kind == "query")
        .map(|r| r.text.clone())
        .collect();
    let data = match d.result {
        Ok(Chunked::Streamed { columns, rows }) if coded.is_empty() && rows == 0 => Chunk::from(columns),
        Ok(Chunked::Streamed { rows, .. }) if rows == received => coded
            .into_iter()
            .map(codes::Coder::finish)
            .collect::<Result<Vec<_>, _>>()
            .and_then(Chunk::new)
            .map_err(|e| Run::Miss(miss_of(t, &e, cap, root)))?,
        Ok(Chunked::Streamed { .. }) => {
            return Err(Run::Miss(Miss::Error(format!(
                "table '{}' (DirectQuery): the rows read do not match the rows streamed",
                t.name
            ))));
        }
        Ok(Chunked::Whole(data)) => data,
        Err(e) => {
            let m = miss_of(t, &e, cap, root);
            return Err(match &e {
                bicraft_data::Error::Evaluation { message, .. }
                    if message.contains("column") && message.contains("wasn't found") =>
                {
                    Run::Column(m)
                }
                _ => Run::Miss(m),
            });
        }
    };
    let data =
        bicraft_data::conform_chunk(data, shape.fetched).map_err(|e| Run::Miss(miss_of(t, &e, cap, root)))?;
    // (under roles, nothing of an answer is to depend on what else the source holds)
    let kept_by_roles = text.contains(ROLE_ROWS);
    let sorted = text.contains(agg::having::SORTED);
    let data = match kept_by_roles && !sorted && shape.path != "rows" {
        true => codes::in_order(data).map_err(|e| Run::Miss(miss_of(t, &e, cap, root)))?,
        false => data,
    };
    let rows = data.row_count();
    let mut columns = HashMap::new();
    for c in data.into_columns() {
        let lower = c.name.to_lowercase();
        let zero_blank = shape.zero_blank.contains(&lower);
        // the values as the model stores them (a count's 0 blank where DAX's `COUNT` is)
        let stored = |mut values: Vec<CellValue>| {
            if zero_blank {
                for v in &mut values {
                    if matches!(v, CellValue::Int(0)) || matches!(v, CellValue::Real(x) if *x == 0.0) {
                        *v = CellValue::Null;
                    }
                }
            }
            crate::datasrc::stored_values(model, true, &values)
        };
        let whoever_sent = kept_by_roles || text.contains(ROLES_STEP);
        let col = match c.values {
            Values::Coded(coded) if whoever_sent => {
                ColData::from_coded(&coded, |values| codes::whatever_came_first(values, stored))
            }
            Values::Coded(coded) => ColData::from_coded(&coded, stored),
            other => ColData::from_stored(stored(other.into_cells())),
        }
        .map_err(Run::Miss)?;
        columns.insert(lower, Arc::new(col.into_loaded()));
    }
    for c in shape.absent {
        let col = ColData::from_kept(vec![CellValue::Null; rows]).map_err(Run::Miss)?;
        columns.insert(c.name.to_lowercase(), Arc::new(col));
    }
    Ok(Fetched {
        data: Arc::new(LiteralTable::of(rows, columns)),
        meta: Arc::new(Meta {
            connectors: crate::query_folding::needed_connectors(s, expr),
            queries,
            rows,
            millis: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            filters: filters.iter().map(|f| f.m.clone()).collect(),
            path: shape.path,
            read_at: crate::now_ms(),
        }),
    })
}

/// A column `t`'s query returns: its type, and whether it holds dates (no time of day).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Src {
    pub ty: DataType,
    pub date: bool,
}

/// The columns `t`'s query returns (a query for no rows, `Table.FirstN(…, 0)`).
pub(super) fn schema(s: &Session, model: &SemanticModel, t: &Table) -> Option<Arc<HashMap<String, Src>>> {
    let expr = crate::direct_query::source_query(t)?;
    let expr = expr.as_str();
    let text = format!("Table.FirstN(\n{expr}\n, 0)");
    let key = key_of(s, t, &text);
    let known = cache(s).schemas.get(&key).cloned();
    if known.is_some() {
        return known;
    }
    let opts = options(s, model, t, expr, &text).ok()?;
    let data = asking(s, || bicraft_data::m::folding::diagnose(&text, &opts))
        .ok()?
        .result
        .ok()?;
    let types: HashMap<String, Src> = data
        .columns()
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let date = data.date_kind(i) == Some(bicraft_data::DateKind::Date);
            (
                c.name.clone(),
                Src {
                    ty: c.data_type,
                    date,
                },
            )
        })
        .collect();
    let types = Arc::new(types);
    cache(s).schemas.insert(key, Arc::clone(&types));
    Some(types)
}

/// Functions whose filters may reach rows outside the visual's filter context: a visual whose
/// measures call one is evaluated over the whole table.
const WIDENING: &[&str] = &[
    "CALCULATE",
    "CALCULATETABLE",
    "ALL",
    "ALLEXCEPT",
    "ALLSELECTED",
    "ALLNOBLANKROW",
    "ALLCROSSFILTERED",
    "REMOVEFILTERS",
    "KEEPFILTERS",
    "USERELATIONSHIP",
    "CROSSFILTER",
    "TREATAS",
    "LOOKUPVALUE",
    "RELATEDTABLE",
    "WINDOW",
    "OFFSET",
    "INDEX",
    "RANK",
    "ROWNUMBER",
    "RANKX",
    "DATEADD",
    "SAMEPERIODLASTYEAR",
    "PARALLELPERIOD",
];

/// Prefixes of widening function names (time intelligence).
const WIDENING_PREFIXES: &[&str] = &[
    "DATES",
    "TOTAL",
    "PREVIOUS",
    "NEXT",
    "OPENINGBALANCE",
    "CLOSINGBALANCE",
    "STARTOF",
    "ENDOF",
];

/// Whether the function `up` is one of time intelligence, which moves the filters of the dates.
pub(super) fn moves_time(up: &str) -> bool {
    WIDENING_PREFIXES.iter().any(|p| up.starts_with(p))
        || matches!(up, "DATEADD" | "SAMEPERIODLASTYEAR" | "PARALLELPERIOD")
}

/// Whether DAX text `e` calls a widening function (any identifier followed by `(`).
fn widens(e: &str) -> bool {
    let b = e.as_bytes();
    let mut i = 0usize;
    while i < b.len() {
        let c = b.get(i).copied().unwrap_or(0);
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while b
                .get(i)
                .is_some_and(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'.')
            {
                i += 1;
            }
            let word = e.get(start..i).unwrap_or_default().to_ascii_uppercase();
            let mut j = i;
            while b.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            if b.get(j) == Some(&b'(')
                && (WIDENING.contains(&word.as_str())
                    || WIDENING_PREFIXES.iter().any(|p| word.starts_with(p)))
            {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

/// Whether every measure `v` may evaluate (those its JSON names, and the measures they reference,
/// read generously) leaves the filter context as narrow as the visual's.
fn measures_narrow(model: &SemanticModel, v: &Visual, applied: &Applied) -> bool {
    let text = serde_json::to_string(v).unwrap_or_default();
    let all: Vec<(&str, &str)> = model
        .tables
        .iter()
        .flat_map(|t| {
            t.measures
                .iter()
                .map(|m| (m.name.as_str(), m.expression.as_str()))
        })
        .collect();
    let mut reached: BTreeSet<usize> = BTreeSet::new();
    let mut todo: Vec<usize> = Vec::new();
    let mut named: Vec<String> = Vec::new();
    for it in &applied.items {
        let operands = match it {
            Item::Cond(c) => c.operands(),
            Item::TopN(t) => vec![&t.by],
        };
        for o in operands {
            if let Operand::Measure { name, .. } = o {
                named.push(name.to_lowercase());
            }
        }
    }
    for (i, (name, _)) in all.iter().enumerate() {
        let quoted = serde_json::to_string(name).unwrap_or_default();
        if text.contains(&quoted) || named.contains(&name.to_lowercase()) {
            reached.insert(i);
            todo.push(i);
        }
    }
    while let Some(i) = todo.pop() {
        let Some((_, expr)) = all.get(i) else { continue };
        if widens(expr) {
            return false;
        }
        let lower = expr.to_lowercase();
        for (j, (name, _)) in all.iter().enumerate() {
            if !reached.contains(&j) && lower.contains(&format!("[{}]", name.to_lowercase())) {
                reached.insert(j);
                todo.push(j);
            }
        }
    }
    true
}

/// Most values one condition sends as a list (`List.Contains`).
const MAX_LISTED: usize = 1000;
/// Most values a text filter sends as the values it drops (`[c] <> "v" and …`).
const MAX_EXCLUDED: usize = 100;
/// Most runs of values a text filter sends as ranges ([`runs::runs`]).
const MAX_RANGES: usize = 64;
/// Most distinct values of a text column read to send a text condition.
const MAX_DISTINCT_TEXTS: usize = 100_000;

/// The M literal of a DAX value for a source column `src` that DAX reads as type `ty`, when the
/// source compares it as DAX does with non-blank values (whole numbers for numbers, whole days
/// for dates, TRUE for logicals), with the number DAX compares blank against.
fn m_literal(ty: DataType, src: Src, value: &Val) -> Option<(String, f64)> {
    let numeric = |t: DataType| matches!(t, DataType::Int64 | DataType::Double | DataType::Decimal);
    let whole = |x: f64| x.is_finite() && x.fract() == 0.0 && x.abs() <= MAX_EXACT;
    match value {
        Val::Num(x) if numeric(ty) && numeric(src.ty) && whole(*x) => {
            // a whole number within 2^53: exact as an integer
            #[allow(clippy::cast_possible_truncation)]
            let n = *x as i64;
            Some((n.to_string(), *x))
        }
        // a date (DAX's serial day) against a source column of dates
        Val::Date(x) if ty == DataType::DateTime && src.ty == DataType::DateTime && src.date && whole(*x) => {
            #[allow(clippy::cast_possible_truncation)]
            let (y, m, d) = bicraft_locale::calendar::civil_from_serial(*x as i64);
            (1..=9999)
                .contains(&y)
                .then(|| (format!("#date({y}, {m}, {d})"), *x))
        }
        Val::Bool(true) if ty == DataType::Boolean && src.ty == DataType::Boolean => {
            Some(("true".into(), 1.0))
        }
        _ => None,
    }
}

/// The M comparison of `column` (source name, model type `ty`, source column `src`) for DAX
/// condition `op value`, when it keeps every row DAX keeps: blank compares as 0 (or FALSE, or
/// 1899-12-30) in DAX and as null in M, so the condition must exclude 0 itself.
fn condition(column: &str, ty: DataType, src: Option<Src>, op: CmpOp, value: &Val) -> Option<Pushed> {
    let (sent, keeps_blank) = compared(column, ty, src, op, value)?;
    (!keeps_blank).then_some(sent)
}

/// [`condition`], with whether DAX keeps a blank, which the source never does: to be sent beside another condition on the same column
/// that drops it.
fn compared(column: &str, ty: DataType, src: Option<Src>, op: CmpOp, value: &Val) -> Option<(Pushed, bool)> {
    let field = format!("[#{}]", m_text(column));
    let (lit, x) = m_literal(ty, src?, value)?;
    let keeps_blank = match op {
        CmpOp::Eq => x == 0.0,
        CmpOp::Gt => x < 0.0,
        CmpOp::Ge => x <= 0.0,
        CmpOp::Lt => x > 0.0,
        CmpOp::Le => x >= 0.0,
    };
    if matches!(value, Val::Bool(_)) && op != CmpOp::Eq {
        return None;
    }
    let sym = match op {
        CmpOp::Eq => "=",
        CmpOp::Gt => ">",
        CmpOp::Ge => ">=",
        CmpOp::Lt => "<",
        CmpOp::Le => "<=",
    };
    let sent = Pushed {
        column: column.to_string(),
        m: format!("{field} {sym} {lit}"),
        roles: false,
    };
    Some((sent, keeps_blank))
}

/// `List.Contains({values}, [column])` for a DAX `IN` list of one column, when every value is
/// sent as DAX compares it and none is blank or what blank compares equal to (0, FALSE).
fn listed(column: &str, ty: DataType, src: Option<Src>, values: &[&Val]) -> Option<Pushed> {
    let src = src?;
    if values.is_empty() || values.len() > MAX_LISTED {
        return None;
    }
    let mut lits: Vec<String> = Vec::with_capacity(values.len());
    for v in values {
        let (lit, x) = m_literal(ty, src, v)?;
        if x == 0.0 {
            return None;
        }
        if !lits.contains(&lit) {
            lits.push(lit);
        }
    }
    Some(Pushed {
        column: column.to_string(),
        m: format!("List.Contains({{{}}}, [#{}])", lits.join(", "), m_text(column)),
        roles: false,
    })
}

/// The conjuncts of `c` (its `And`s taken apart).
fn conjuncts<'c>(c: &'c Cond, out: &mut Vec<&'c Cond>) {
    match c {
        Cond::And(a, b) => {
            conjuncts(a, out);
            conjuncts(b, out);
        }
        other => out.push(other),
    }
}

/// The one column `c` reads, when it reads one: (table, column).
fn single_column(c: &Cond) -> Option<(&str, &str)> {
    let mut out: Option<(&str, &str)> = None;
    for o in c.operands() {
        let Operand::Col { table, column } = o else {
            return None;
        };
        match out {
            Some((t, col)) if !(t.eq_ignore_ascii_case(table) && col.eq_ignore_ascii_case(column)) => {
                return None;
            }
            _ => out = Some((table, column)),
        }
    }
    out
}

/// The distinct values of the text column `column` (source name) of `t` as its source holds
/// them, from a grouping the source runs whole (`SELECT column … GROUP BY column`); `None` when
/// it would not, or holds more than [`MAX_DISTINCT_TEXTS`].
pub(super) fn texts(s: &Session, model: &SemanticModel, t: &Table, column: &str) -> Option<Arc<Vec<String>>> {
    let expr = crate::direct_query::source_query(t)?;
    let expr = expr.as_str();
    let cols = [column.to_string()];
    let group = format!("{{{}}}, {{}}", m_text(column));
    let text = wrap(expr, Some(&cols), &[], Some(&group));
    let key = key_of(s, t, &text);
    let known = cache(s).texts.get(&key).cloned();
    if let Some(known) = known {
        return known;
    }
    let read = || -> Option<Arc<Vec<String>>> {
        let mut opts = options(s, model, t, expr, &text).ok()?;
        let folded = asking(s, || bicraft_data::m::folding::probe(&text, &opts))
            .is_ok_and(|p| p.folding == bicraft_data::m::folding::Folding::Folded);
        if !folded {
            return None;
        }
        opts.limits.max_rows = opts.limits.max_rows.min(MAX_DISTINCT_TEXTS);
        let data = asking(s, || bicraft_data::m::folding::diagnose(&text, &opts))
            .ok()?
            .result
            .ok()?;
        let col = data.columns().first()?;
        let values: Vec<String> = col
            .values
            .iter()
            .filter_map(|v| match v {
                CellValue::Text(x) => Some(x.clone()),
                _ => None,
            })
            .collect();
        Some(Arc::new(values))
    };
    let got = read();
    learn(s, |c| c.texts.insert(key, got.clone()));
    got
}

/// Two texts of a row, `None` where the source holds a null.
pub(super) type TextPair = [Option<String>; 2];

/// [`texts`] of two columns of `t` together, nulls among them.
pub(super) fn text_pairs(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    columns: [&str; 2],
) -> Option<Arc<Vec<TextPair>>> {
    let expr = crate::direct_query::source_query(t)?;
    let expr = expr.as_str();
    let cols = columns.map(str::to_string);
    let group = format!("{{{}, {}}}, {{}}", m_text(columns[0]), m_text(columns[1]));
    let text = wrap(expr, Some(&cols), &[], Some(&group));
    let key = key_of(s, t, &text);
    let known = cache(s).pairs.get(&key).cloned();
    if let Some(known) = known {
        return known;
    }
    let read = || -> Option<Arc<Vec<TextPair>>> {
        let mut opts = options(s, model, t, expr, &text).ok()?;
        let folded = asking(s, || bicraft_data::m::folding::probe(&text, &opts))
            .is_ok_and(|p| p.folding == bicraft_data::m::folding::Folding::Folded);
        if !folded {
            return None;
        }
        opts.limits.max_rows = opts.limits.max_rows.min(MAX_DISTINCT_TEXTS);
        let data = asking(s, || bicraft_data::m::folding::diagnose(&text, &opts))
            .ok()?
            .result
            .ok()?;
        let of = |name: &str| data.columns().iter().find(|c| c.name == name);
        let (a, b) = (of(columns[0])?, of(columns[1])?);
        let text = |v: &CellValue| match v {
            CellValue::Text(x) => Some(Some(x.clone())),
            CellValue::Null => Some(None),
            _ => None,
        };
        let pairs = a.values.iter().zip(b.values.iter());
        pairs
            .map(|(a, b)| Some([text(a)?, text(b)?]))
            .collect::<Option<Vec<_>>>()
            .map(Arc::new)
    };
    let got = read();
    learn(s, |c| c.pairs.insert(key, got.clone()));
    got
}

/// The values of the measure `of` by the column `key`, without the roles: see [`agg::having::by_key`].
pub(super) fn measure_by(
    s: &Session,
    st: &State,
    model: &SemanticModel,
    key: (&str, &str),
    of: (&str, &str),
    most: usize,
) -> Option<Vec<(CellValue, CellValue)>> {
    agg::having::by_key(s, &mut isolated(st), model, key, of, most)
}

/// The values of a text column of `t` (source name `source`) that DAX condition `cond` may keep:
/// every value the source holds whose stored text, or any text the model stores as the same
/// value, satisfies `cond`. The source then compares exactly (or up to trailing spaces, which the
/// model drops too), so the rows sent back hold every row DAX keeps, and DAX applies `cond`
/// again. Sent as `List.Contains({…}, [source])` of them (at most [`MAX_LISTED`]); else, or when
/// `cond` keeps blanks, as the values it drops (`[source] <> "v" and …`, at most
/// [`MAX_EXCLUDED`], with `[source] <> null` unless it keeps blanks); else as the runs of the
/// values it keeps in the source's order (`(… >= … and … <= …) or …`, [`runs::runs`], at most
/// [`MAX_RANGES`]; `or [source] = null` when it keeps blanks). `None` otherwise, or when it keeps
/// every value and blanks, or when it keeps blanks and `t` is the one side of a relationship
/// ([`one_side`]).
fn text_condition(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    source: &str,
    cond: &Cond,
) -> Option<Pushed> {
    use super::general::{CCond, Matched, V};
    let lang = TextOrder::for_culture(model.culture.as_deref());
    let culture = model.culture.as_deref().unwrap_or("en-US");
    let storage = bicraft_vertipaq::system::TextStorage::for_culture(culture, true);
    let matched = Matched {
        listed: Some(crate::datasrc::relationship_keys(model)),
        compared: None,
    };
    let cc = CCond::compile(cond, &|_| Some(0), &|_| matched, lang)?;
    let blank = cc.holds(&[V::Blank]);
    if blank && one_side(model, t) {
        return None;
    }
    let values = texts(s, model, t, source)?;
    let keeps = |v: &str| {
        let stored = storage.stored(v);
        cc.holds(&[V::Text(stored.to_string())]) || (stored.is_empty() && blank)
    };
    let classes: std::collections::HashSet<_> = values
        .iter()
        .filter(|v| keeps(v))
        .map(|v| storage.equivalence_key(v))
        .collect();
    let picked: Vec<bool> = values
        .iter()
        .map(|v| classes.contains(&storage.equivalence_key(v)))
        .collect();
    let kept = picked.iter().filter(|k| **k).count();
    let dropped = picked.len().saturating_sub(kept);
    let field = format!("[#{}]", m_text(source));
    let list = |want: bool| -> Vec<String> {
        values
            .iter()
            .zip(&picked)
            .filter(|(_, k)| **k == want)
            .map(|(v, _)| m_text(v))
            .collect()
    };
    let m = if !blank && kept > 0 && kept <= MAX_LISTED {
        format!("List.Contains({{{}}}, {field})", list(true).join(", "))
    } else if dropped <= MAX_EXCLUDED {
        let mut parts: Vec<String> = list(false)
            .into_iter()
            .map(|v| format!("{field} <> {v}"))
            .collect();
        if !blank {
            parts.insert(0, format!("{field} <> null"));
        }
        if parts.is_empty() {
            return None;
        }
        parts.join(" and ")
    } else {
        let (m, _) = runs::m_of(&field, &runs::runs(&values, &picked, MAX_RANGES)?);
        if blank {
            format!("{m} or {field} = null")
        } else {
            m
        }
    };
    Some(Pushed {
        column: source.to_string(),
        m,
        roles: false,
    })
}

/// Whether `t` is the one side of a relationship: rows of another table belong to its blank row
/// when their key has no row in it. A condition on `t` that keeps blanks keeps that row too, so
/// sending it would move there the rows of the values it drops.
fn one_side(model: &SemanticModel, t: &Table) -> bool {
    let one = |c: Option<&str>, default: bool| c.map_or(default, |c| c.eq_ignore_ascii_case("one"));
    model.relationships.iter().any(|r| {
        let one = (r.to_table.same_name(&t.name) && one(r.to_cardinality.as_deref(), true))
            || (r.from_table.same_name(&t.name) && one(r.from_cardinality.as_deref(), false));
        one && !crate::storage_mode::is_limited(model, r)
    })
}

/// Whether `t` stands between two tables: on the one side of one, on the many side of another. Rows of the first whose
/// row of `t` a condition leaves at the source are read as rows without one, which gives `t` a blank row, and that one
/// gives the other table its own: a category nobody lacks.
fn between(model: &SemanticModel, t: &Table) -> bool {
    one_side(model, t)
        && model
            .relationships
            .iter()
            .any(|r| r.from_table.same_name(&t.name) && !many_side(model, r))
}

/// What one condition on one column sends: a comparison, a list, or the source's text values
/// it may keep.
fn pushed_of(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    col: &bicraft_model::Column,
    src: Option<Src>,
    cond: &Cond,
) -> Option<Pushed> {
    let source = col.source_column.clone().unwrap_or_else(|| col.name.clone());
    if col.data_type == DataType::String {
        if src?.ty != DataType::String {
            return None;
        }
        return text_condition(s, model, t, &source, cond);
    }
    match cond {
        Cond::Cmp { op, right, .. } => condition(&source, col.data_type, src, *op, right),
        Cond::In { exprs, rows } if exprs.len() == 1 => {
            let values: Option<Vec<&Val>> = rows.iter().map(|r| r.first()).collect();
            listed(&source, col.data_type, src, &values?)
        }
        _ => None,
    }
}

/// Whether calculated columns or tables compute over `t`'s rows (they need all of them).
fn computed_over(model: &SemanticModel, t: &Table) -> bool {
    let name = t.name.to_lowercase();
    t.columns.iter().any(|c| c.expression.is_some())
        || model.tables.iter().any(|o| {
            o.columns
                .iter()
                .filter_map(|c| c.expression.as_deref())
                .chain(
                    o.partitions
                        .iter()
                        .filter(|p| p.source_type.eq_ignore_ascii_case("calculated"))
                        .filter_map(|p| p.expression.as_deref()),
                )
                .any(|e| e.to_lowercase().contains(&name))
        })
}

/// Whether the source of `t` runs the query `text` whole.
fn runs_whole(s: &Session, model: &SemanticModel, t: &Table, text: &str) -> bool {
    let key = key_of(s, t, text);
    let known = cache(s).folds.get(&key).copied();
    known.unwrap_or_else(|| {
        let expr = crate::direct_query::source_query(t).unwrap_or_default();
        let whole = options(s, model, t, expr.as_str(), text)
            .ok()
            .is_some_and(|opts| {
                asking(s, || bicraft_data::m::folding::probe(text, &opts))
                    .is_ok_and(|p| p.folding == bicraft_data::m::folding::Folding::Folded)
            });
        learn(s, |c| c.folds.insert(key, whole));
        whole
    })
}

/// `conds`, text conditions among them ([`text_condition`]), without those the source of `t` does
/// not take: a text condition names one of the texts its source finds equal (`East` for `East `
/// too), and evaluated here, beside a condition that does not fold, it would drop the others.
fn taken(s: &Session, model: &SemanticModel, t: &Table, mut conds: Vec<Pushed>) -> Vec<Pushed> {
    let expr = crate::direct_query::source_query(t).unwrap_or_default();
    let whole = |c: &[Pushed]| runs_whole(s, model, t, &wrap(expr.as_str(), None, c, None));
    if !whole(&conds) {
        conds.retain(|c| whole(std::slice::from_ref(c)));
        if !whole(&conds) {
            conds.clear();
        }
    }
    conds
}

/// Those of `conds`, conditions of roles in M, that the source of `t` takes together; `refused`: each of
/// the others.
pub(super) fn those_taken(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    mut conds: Vec<String>,
    refused: &mut dyn FnMut(&str),
) -> Vec<String> {
    let expr = crate::direct_query::source_query(t).unwrap_or_default();
    let whole = |c: &[String]| runs_whole(s, model, t, &wrap(expr.as_str(), None, &of_roles(c), None));
    if conds.is_empty() || whole(&conds) {
        return conds;
    }
    conds.retain(|c| {
        let taken = whole(std::slice::from_ref(c));
        if !taken {
            refused(c);
        }
        taken
    });
    if !whole(&conds) {
        conds.clear();
    }
    conds
}

/// Whether the source of `t` takes the condition `cond` as it is, keeping the rows it holds for and no other.
pub(super) fn takes_exactly(s: &Session, model: &SemanticModel, t: &Table, cond: &str) -> bool {
    let expr = crate::direct_query::source_query(t).unwrap_or_default();
    let mut conds = of_roles(&[cond.to_string()]);
    for c in &mut conds {
        c.roles = false;
    }
    runs_whole(s, model, t, &wrap(expr.as_str(), None, &conds, None))
}

/// The distinct values of the column `column` of `t`, a blank among them, grouped by its source.
pub(super) fn keys_of(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    column: &str,
) -> Option<Arc<Vec<CellValue>>> {
    let c = t.columns.iter().find(|c| c.name.same_name(column))?;
    agg::others::keys(s, model, t, c)
}

/// [`keys_of`] the data column `c` of `t`, at most `most` of them (`None`: more), a blank among them.
pub(super) fn values_of(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    c: &bicraft_model::Column,
    most: usize,
) -> Option<Arc<Vec<CellValue>>> {
    agg::others::few_keys(s, model, t, c, most)
}

/// Whether the source of `t` holds no row that meets `cond`; `None`: it does not say.
pub(super) fn holds_no_row(s: &Session, model: &SemanticModel, t: &Table, cond: &str) -> Option<bool> {
    agg::others::holds_no_row(s, model, &only(t, cond)?)
}

/// Whether relationship `r` gives its one side a blank row; `None` when the sources do not tell.
pub(super) fn gives_blank(
    s: &Session,
    model: &SemanticModel,
    r: &bicraft_model::Relationship,
) -> Option<bool> {
    agg::others::gives_blank(s, model, r, 0, true)
}

/// Whether the network failed a source that was asked, and nothing was asked again since.
pub(super) fn failed(s: &Session) -> bool {
    cache(s).retry.is_some()
}

/// How many values the column `key` of `t` has when its source holds each once ([`agg::held_once`]).
pub(super) fn held_once(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    key: &bicraft_model::Column,
) -> Option<usize> {
    agg::held_once(s, model, t, key)
}

/// `t` as if its source held only the rows that meet `cond`.
pub(super) fn only(t: &Table, cond: &str) -> Option<Table> {
    let expr = crate::direct_query::source_query(t)?;
    let mut p = t.partitions.first()?.clone();
    p.expression = Some(format!(
        "let\n    bicraft_role_source =\n{expr}\n,\n    {ROLE_ROWS} = \
         Table.SelectRows(bicraft_role_source, each {cond})\nin\n    {ROLE_ROWS}"
    ));
    let mut out = t.clone();
    out.partitions = vec![p];
    Some(out)
}

fn of_roles(conds: &[String]) -> Vec<Pushed> {
    conds
        .iter()
        .map(|m| Pushed {
            column: String::new(),
            m: m.clone(),
            roles: true,
        })
        .collect()
}

/// The rows of `t` that meet `conds`, what the roles held ask of a row, then rows that hold the values of
/// its columns `keys` in the rows that do not, by themselves (`general::rls::source`); with how many are its
/// own. `wanted`: its columns read (`None`: all). `None`: the source does not give those values alone.
#[allow(clippy::type_complexity)]
pub(super) fn under_roles(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    conds: &[String],
    keys: &[bicraft_model::Column],
    wanted: Option<&[String]>,
) -> Result<Option<(Arc<LiteralTable>, usize, Arc<Meta>)>, Miss> {
    let expr = crate::direct_query::source_query(t).unwrap_or_default();
    let others = of_roles(&[format!("({}) <> true", conds.join(" and "))]);
    let mut asked = Vec::with_capacity(keys.len());
    for c in keys {
        let source = c.source_column.clone().unwrap_or_else(|| c.name.clone());
        let group = format!("{{{}}}, {{}}", m_text(&source));
        // (the condition reads other columns than the one grouped)
        let text = wrap(&expr, None, &others, Some(&group));
        if !runs_whole(s, model, t, &text) {
            return Ok(None);
        }
        asked.push((c, text));
    }
    let filters = of_roles(conds);
    let f = table(s, model, t, &filters, wanted)?;
    if asked.is_empty() {
        return Ok(Some((Arc::clone(&f.data), f.data.rows, Arc::clone(&f.meta))));
    }
    let texts: Vec<&str> = f.meta.filters.iter().map(String::as_str).collect();
    let names: Vec<&str> = keys.iter().map(|c| c.name.as_str()).collect();
    let both = key_of(
        s,
        t,
        &format!("{ROLES_STEP}: {texts:?} keys {names:?} of {wanted:?}"),
    );
    let known = cache(s).get(&both);
    if let Some(k) = known {
        return Ok(Some((Arc::clone(&k.data), f.data.rows, Arc::clone(&k.meta))));
    }
    let mut meta = Meta {
        connectors: f.meta.connectors.clone(),
        queries: f.meta.queries.clone(),
        rows: f.meta.rows,
        millis: f.meta.millis,
        filters: f.meta.filters.clone(),
        path: f.meta.path,
        read_at: f.meta.read_at,
    };
    let mut held: HashMap<String, Vec<CellValue>> = HashMap::new();
    for (c, text) in asked {
        let one = std::slice::from_ref(c);
        let got = match run(s, model, t, &expr, &text, &others, &Shape::rows(one)) {
            Ok(got) => got,
            Err(_) => return Ok(None),
        };
        let name = c.name.to_lowercase();
        let Some(column) = got.data.columns.get(&name) else {
            return Ok(None);
        };
        let cell = |i: usize| {
            let code = column.codes.get(i).unwrap_or(0);
            column.values.cell(code as usize).into_owned()
        };
        held.insert(name, (0..got.data.rows).map(cell).collect());
        meta.queries.extend(got.meta.queries.iter().cloned());
        meta.rows = meta.rows.saturating_add(got.meta.rows);
        meta.millis = meta.millis.saturating_add(got.meta.millis);
    }
    let data = if held.values().all(Vec::is_empty) {
        Arc::clone(&f.data)
    } else {
        match general::rls::source::with_keys(model, &f.data, &held) {
            Some(d) => Arc::new(d),
            None => return Ok(None),
        }
    };
    let meta = Arc::new(meta);
    let kept = Fetched {
        data: Arc::clone(&data),
        meta: Arc::clone(&meta),
    };
    cache(s).put(both, Arc::new(kept));
    Ok(Some((data, f.data.rows, meta)))
}

/// The DirectQuery tables of `v`'s evaluation whose filters can go to the source, each with
/// them; empty when none can (see the module docs).
fn pushable<'m>(
    s: &Session,
    st: &State,
    model: &'m SemanticModel,
    v: &Visual,
    applied: &Applied,
) -> Vec<(&'m Table, Vec<Pushed>)> {
    if st.held_to_roles() || s.direct_query.allow.is_empty() {
        return Vec::new();
    }
    let p = plan(applied);
    let mut found: Vec<&Cond> = Vec::new();
    for it in &p.items {
        if let Item::Cond(c) = it {
            conjuncts(c, &mut found);
        }
    }
    // by DirectQuery table the session queries: (data column, a condition on it alone)
    type Leaf<'a, 'm> = (&'m bicraft_model::Column, &'a Cond);
    let mut by: Vec<(&'m Table, Vec<Leaf<'_, 'm>>)> = Vec::new();
    for c in found {
        let Some((table, column)) = single_column(c) else {
            continue;
        };
        let Some(t) = model_table(model, table) else {
            continue;
        };
        if !crate::storage_mode::is_direct_query(model, t) || crate::direct_query::runnable(s, t).is_err() {
            continue;
        }
        let Some(col) = t
            .columns
            .iter()
            .find(|c| c.name.same_name(column) && c.expression.is_none())
        else {
            continue;
        };
        match by.iter_mut().find(|(x, _)| std::ptr::eq(*x, t)) {
            Some((_, l)) => l.push((col, c)),
            None => by.push((t, vec![(col, c)])),
        }
    }
    // what could reach rows outside the filters, the items with no data among them
    if by.is_empty()
        || agg::shows_all(v)
        || agg::items::apply(model, v, applied)
        || !measures_narrow(model, v, applied)
    {
        return Vec::new();
    }
    let strict = agg::valued_by_rows(model, v, applied);
    // (pairs of values over several tables, the marks clicked: one whose value is not among the rows read is none, and the
    // value beside it, which a constant shows all the same, would go with it: G1328)
    let paired = |t: &Table| {
        p.items.iter().any(|it| match it {
            Item::Cond(c @ Cond::In { .. }) => {
                let of = |o: &&Operand| matches!(o, Operand::Col { table, .. } if t.name.same_name(table));
                let all = c.operands();
                all.iter().any(of) && !all.iter().all(of)
            }
            _ => false,
        })
    };
    let mut kept = Vec::new();
    for (t, leaves) in by {
        if !strict && paired(t) {
            continue;
        }
        // the rows a filter drops may be those that give a table related to theirs its blank row,
        // which a value that has one everywhere shows, and a column alone
        if computed_over(model, t)
            || !(strict || !between(model, t) && agg::others::no_blank_row(s, model, t))
        {
            continue;
        }
        let Some(types) = schema(s, model, t) else {
            continue;
        };
        let mut conds: Vec<Pushed> = Vec::new();
        let mut texts = false;
        for (col, cond) in leaves {
            let source = col.source_column.clone().unwrap_or_else(|| col.name.clone());
            let src = types.get(&source).copied();
            if let Some(c) = pushed_of(s, model, t, col, src, cond)
                && !conds.contains(&c)
            {
                texts |= col.data_type == DataType::String;
                conds.push(c);
            }
        }
        if texts {
            conds = taken(s, model, t, conds);
        }
        if !conds.is_empty() {
            kept.push((t, conds));
        }
    }
    kept
}

/// A state of its own for one evaluation over filtered source rows: the session's opened data
/// shared, nothing it computes kept; the model it evaluates against kept (`State::dq_model`).
pub(super) fn isolated(st: &State) -> State {
    let mut mem = memory::Memory::background(st.memory.setting, st.memory.pool());
    mem.background = false;
    mem.query_setting = st.memory.query_setting;
    State {
        revision: st.revision,
        source_fp: st.source_fp,
        source_marks: st.source_marks,
        generation: st.generation,
        store: st.store.clone(),
        opened: st.opened.clone(),
        view: st.view.clone(),
        newest: st.newest.clone(),
        own: st.own.clone(),
        literal: st.literal.clone(),
        literal_inputs: st.literal_inputs,
        model_hash: st.model_hash,
        registry: st.registry.clone(),
        measure_facts: st.measure_facts,
        inherited: Some(Inherited::of(&st.columns)),
        // aggregations are built from every row
        aggs_config: general::storage::aggs::AggConfig {
            enabled: Some(false),
            ..st.aggs_config
        },
        activity: Arc::clone(&st.activity),
        security: st.security.clone(),
        user: st.user.clone(),
        custom_data: st.custom_data.clone(),
        asked_who: Arc::clone(&st.asked_who),
        at: st.at,
        read_clock: Arc::clone(&st.read_clock),
        defining: st.defining,
        memory: mem,
        dq_model: st.dq_model.clone(),
        dq_measures: st.dq_measures,
        dq_seen: st.dq_seen.clone(),
        lit: st.lit,
        own_lent: st.own_lent,
        ..State::default()
    }
}

/// The data of visual `v` under `applied` (`super::compute`): [`compute_under`], its top N filters
/// answered by the source first where it can tell which values they keep (`agg::having::tops`),
/// the statements sent for that in its note as `top_n`.
///
/// The answer names the tables it may read whose rows are older than the model ([`crate::newest_rows`]).
pub(super) fn compute(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Value {
    let _question = crate::call_scope::part_of_question();
    let mut d = answered(s, st, v, applied, limits);
    if d.get("status").and_then(Value::as_str) == Some("ok") {
        let named = || format!("{} {:?}", serde_json::to_string(v).unwrap_or_default(), applied);
        crate::newest_rows::name(s, &mut d, &named);
    }
    d
}

fn answered(s: &Session, st: &mut State, v: &Visual, applied: &Applied, limits: &PreviewLimits) -> Value {
    // under roles the source is asked nothing about this visual: the rows they keep are places in
    // the table as it was read whole for them (`preview_rls.rs`), which another read of the source
    // may give in another order, and a top N of every row is not the caller's
    if st.held_to_roles() {
        return over_rows(s, st, v, applied, limits);
    }
    let over = st.dq_model.clone();
    let tops = over
        .as_deref()
        .or(s.model.as_ref())
        .and_then(|model| agg::having::tops(s, st, model, v, applied, limits));
    let Some((applied, queries)) = tops else {
        return compute_under(s, st, v, applied, limits);
    };
    let mut d = compute_under(s, st, v, &applied, limits);
    if let Some(o) = d.get_mut("direct_query").and_then(Value::as_object_mut) {
        o.insert("top_n".into(), json!(queries));
    }
    d
}

/// The data of visual `v` under `applied`: with its sendable filters sent to
/// the DirectQuery sources and only the columns it may need read, on a state of its own, else on
/// `st`; then the `direct_query` note. The model is `st`'s own when it has one.
fn compute_under(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Value {
    // the model of `st` when it has one (an aggregation hit, `preview_user_aggs.rs`)
    let over = st.dq_model.clone();
    let Some(model) = over.as_deref().or(s.model.as_ref()) else {
        return compute_visual(s, st, v, applied, limits);
    };
    let mut why = None;
    if let Some(d) = agg::compute(s, st, model, v, applied, limits, &mut why) {
        return d;
    }
    // under roles, the state holds which rows of each table they keep, by their place in the rows it
    // read: another read of fewer columns may send them in another order
    let wanted = if s.direct_query.every_column || st.held_to_roles() {
        HashMap::new()
    } else {
        wanted_columns(model, v, applied)
    };
    let pushed = pushable(s, st, model, v, applied);
    if !wanted.is_empty() {
        let mut iso = isolated(st);
        iso.dq_columns = wanted;
        let mut metas = send(s, model, &mut iso, &pushed);
        let mut d = compute_visual(s, &mut iso, v, applied, limits);
        // else a column left out was needed: every column is read
        if !iso.dq_short {
            for (t, m) in std::mem::take(&mut iso.dq_reads) {
                metas.entry(t).or_insert(m);
            }
            let used = bound(s, model, v, iso.dq_used.clone());
            note(s, model, &mut d, &used, &metas, None);
            rows_because(&mut d, why);
            return d;
        }
    }
    if !pushed.is_empty() {
        let mut iso = isolated(st);
        let metas = send(s, model, &mut iso, &pushed);
        let mut d = compute_visual(s, &mut iso, v, applied, limits);
        note(s, model, &mut d, &iso.dq_used, &metas, None);
        rows_because(&mut d, why);
        return d;
    }
    let mut d = over_rows(s, st, v, applied, limits);
    rows_because(&mut d, why);
    d
}

/// The data of visual `v` under `applied` over the rows `st` has of each table, those of a
/// DirectQuery table read whole, with their note.
fn over_rows(s: &Session, st: &mut State, v: &Visual, applied: &Applied, limits: &PreviewLimits) -> Value {
    let over = st.dq_model.clone();
    let Some(model) = over.as_deref().or(s.model.as_ref()) else {
        return compute_visual(s, st, v, applied, limits);
    };
    let before = std::mem::take(&mut st.dq_used);
    let mut d = compute_visual(s, st, v, applied, limits);
    let used = std::mem::replace(&mut st.dq_used, before);
    let used = bound(s, model, v, used);
    note(s, model, &mut d, &used, &HashMap::new(), st.security.as_deref());
    if st.held_to_roles() && crate::call_scope::served_now().is_none() {
        rows_because(&mut d, super::rls::groups::why_rows(s));
    }
    d
}

/// The reason `why` a visual that could have been answered from groups reads the rows
/// (`agg::compute`), in its `direct_query` note as `rows_because`.
fn rows_because(d: &mut Value, why: Option<&str>) {
    if let (Some(why), Some(o)) = (why, d.get_mut("direct_query").and_then(Value::as_object_mut)) {
        o.insert("rows_because".into(), json!(why));
    }
}

/// Reads the `pushed` tables with their conditions (and the columns `iso` reads them with) into
/// `iso`: the reads, by lower-cased table name.
fn send(
    s: &Session,
    model: &SemanticModel,
    iso: &mut State,
    pushed: &[(&Table, Vec<Pushed>)],
) -> HashMap<String, Arc<Meta>> {
    let mut metas: HashMap<String, Arc<Meta>> = HashMap::new();
    for (t, conds) in pushed {
        let lower = t.name.to_lowercase();
        let wanted = iso.dq_columns.get(&lower).cloned();
        let data = table(s, model, t, conds, wanted.as_deref()).map(|f| {
            metas.insert(lower.clone(), Arc::clone(&f.meta));
            Arc::clone(&f.data)
        });
        iso.literal.insert(lower, (literal_key(t), data));
    }
    metas
}

/// `used` with the DirectQuery tables the visual binds: such a table is read even when the
/// storage engine kept what it needed.
fn bound(s: &Session, model: &SemanticModel, v: &Visual, mut used: BTreeSet<String>) -> BTreeSet<String> {
    for f in &v.fields {
        let table = match &f.field {
            bicraft_report::FieldRef::Column { table, .. }
            | bicraft_report::FieldRef::Aggregation { table, .. } => table,
            _ => continue,
        };
        if let Some(t) = model_table(model, table)
            && crate::storage_mode::is_direct_query(model, t)
            && crate::direct_query::runnable(s, t).is_ok()
        {
            used.insert(t.name.to_lowercase());
        }
    }
    used
}

/// The model columns visual `v` may read of each DirectQuery table, by lower-cased table name,
/// for the tables where that leaves columns out (G141): the columns its JSON or its filters
/// name, those named `[Column]` by the measures it reaches, by any calculated column, calculation
/// item or role filter, the hierarchies it names, the table's relationship keys and the sort-by
/// columns of all these (one column at least, for the row count). A generous guess, never
/// trusted alone: an evaluation that asks for a column left out is void (`State::dq_short`) and
/// runs again over every column.
fn wanted_columns(model: &SemanticModel, v: &Visual, applied: &Applied) -> HashMap<String, Vec<String>> {
    let named = format!("{} {:?}", serde_json::to_string(v).unwrap_or_default(), applied).to_lowercase();
    let items: Vec<String> = match agg::items::apply(model, v, applied) {
        true => items_of(model),
        false => Vec::new(),
    };
    wanted(model, &named, &items)
}

/// The calculation groups of `model`, as their lower-cased text.
fn items_of(model: &SemanticModel) -> Vec<String> {
    (model
        .tables
        .iter()
        .filter_map(|t| t.extra.get("calculationGroup")))
    .map(|g| g.to_string().to_lowercase())
    .collect()
}

/// [`wanted_columns`] of what the lower-cased `named` names, and of the lower-cased DAX `items`.
fn wanted(model: &SemanticModel, named: &str, items: &[String]) -> HashMap<String, Vec<String>> {
    let mut out = HashMap::new();
    let dq: Vec<&Table> = model
        .tables
        .iter()
        .filter(|t| crate::storage_mode::is_direct_query(model, t))
        .collect();
    if dq.is_empty() {
        return out;
    }
    // DAX that may run: the measures reached, calculated columns, calculation items, roles
    let mut dax: Vec<String> = reached_measures(model, named, items)
        .into_iter()
        .map(str::to_lowercase)
        .collect();
    for t in &model.tables {
        dax.extend(
            t.columns
                .iter()
                .filter_map(|c| c.expression.as_deref())
                .map(str::to_lowercase),
        );
    }
    dax.extend(items.iter().cloned());
    for r in &model.roles {
        dax.extend(
            r.table_permissions
                .iter()
                .filter_map(|p| p.filter_expression.as_deref())
                .map(str::to_lowercase),
        );
    }
    let quote = |n: &str| serde_json::to_string(n).unwrap_or_default();
    for t in dq {
        // the hierarchies the visual names
        let hierarchies: Vec<String> = t
            .extra
            .get("hierarchies")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|h| {
                h.get("name")
                    .and_then(Value::as_str)
                    .is_some_and(|n| named.contains(&quote(&n.to_lowercase())))
            })
            .map(|h| h.to_string().to_lowercase())
            .collect();
        let data: Vec<&bicraft_model::Column> = t
            .columns
            .iter()
            .filter(|c| c.expression.is_none() && !c.is_row_number())
            .collect();
        let mut keep: BTreeSet<String> = BTreeSet::new();
        for c in &data {
            let lower = c.name.to_lowercase();
            let quoted = quote(&lower);
            let bracketed = format!("[{lower}]");
            if named.contains(&quoted)
                || named.contains(&bracketed)
                || named.contains(&format!(".{lower}"))
                || dax.iter().any(|d| d.contains(&bracketed))
                || hierarchies.iter().any(|h| h.contains(&quoted))
            {
                keep.insert(lower);
            }
        }
        for r in &model.relationships {
            if r.from_table.same_name(&t.name) {
                keep.insert(r.from_column.to_lowercase());
            }
            if r.to_table.same_name(&t.name) {
                keep.insert(r.to_column.to_lowercase());
            }
        }
        let sorted: Vec<String> = data
            .iter()
            .filter(|c| keep.contains(&c.name.to_lowercase()))
            .filter_map(|c| c.sort_by_column.as_deref())
            .map(str::to_lowercase)
            .collect();
        keep.extend(sorted);
        let mut columns: Vec<String> = data
            .iter()
            .filter(|c| keep.contains(&c.name.to_lowercase()))
            .map(|c| c.name.clone())
            .collect();
        if columns.len() == data.len() {
            continue;
        }
        if columns.is_empty()
            && let Some(c) = data.first()
        {
            columns.push(c.name.clone());
        }
        out.insert(t.name.to_lowercase(), columns);
    }
    out
}

/// The expressions of the measures whose lower-cased name `named` holds as a JSON string, and of
/// the measures they, or the lower-cased expressions `beside`, reference (`[Name]`), read generously.
pub(super) fn reached_measures<'m>(model: &'m SemanticModel, named: &str, beside: &[String]) -> Vec<&'m str> {
    let all: Vec<(String, &str)> = model
        .tables
        .iter()
        .flat_map(|t| {
            t.measures
                .iter()
                .map(|m| (m.name.to_lowercase(), m.expression.as_str()))
        })
        .collect();
    let mut reached: BTreeSet<usize> = BTreeSet::new();
    let mut todo: Vec<usize> = Vec::new();
    for (i, (name, _)) in all.iter().enumerate() {
        let of_others = || beside.iter().any(|e| e.contains(&format!("[{name}]")));
        if named.contains(&serde_json::to_string(name).unwrap_or_default()) || of_others() {
            reached.insert(i);
            todo.push(i);
        }
    }
    while let Some(i) = todo.pop() {
        let Some((_, expr)) = all.get(i) else { continue };
        let lower = expr.to_lowercase();
        for (j, (name, _)) in all.iter().enumerate() {
            if !reached.contains(&j) && lower.contains(&format!("[{name}]")) {
                reached.insert(j);
                todo.push(j);
            }
        }
    }
    reached
        .into_iter()
        .filter_map(|i| all.get(i).map(|(_, e)| *e))
        .collect()
}

/// The `direct_query` entry of a result that read DirectQuery tables (lower-cased `used`):
/// which tables came from their source live, with the queries sent (`metas`: the filtered
/// reads of this evaluation; else the table's last whole read); under `roles`, with the conditions they sent
/// and what of their filters stayed here.
pub(super) fn note(
    s: &Session,
    model: &SemanticModel,
    d: &mut Value,
    used: &BTreeSet<String>,
    metas: &HashMap<String, Arc<Meta>>,
    roles: Option<&super::rls::Security>,
) {
    if used.is_empty() {
        return;
    }
    let Some(o) = d.as_object_mut() else { return };
    // an error or a missing answer did not come from the source
    if o.get("status").and_then(Value::as_str).is_some_and(|x| x != "ok") {
        return;
    }
    let last = cache(s).last.clone();
    // a server's model roles: the read counts the rows they hide, its statements name what they may
    let told = crate::call_scope::served_now().is_none();
    let (mut aggregated, mut counted) = (false, false);
    let mut oldest = None;
    let tables: Vec<Value> = used
        .iter()
        .map(|lower| {
            let table = keyed_table(model, lower);
            let name = table.map_or(lower.as_str(), |t| t.name.as_str());
            let parts = table.map_or(0, |t| t.partitions.len());
            let under = roles.and_then(|r| r.told_of(lower));
            let read = metas.get(lower).or_else(|| under.and_then(|u| u.read.as_ref()));
            let whole = || last.get(&(lower.clone(), literal_key(table?)));
            match read.or_else(whole).filter(|_| told) {
                Some(m) => {
                    aggregated |= m.path == "aggregate";
                    counted |= counted::is_counted(m);
                    let mut entry = json!({
                        "table": name,
                        "connectors": m.connectors,
                        "path": m.path,
                        "rows": m.rows,
                        "queries": m.queries,
                        "filters_sent": m.filters,
                        "ms": m.millis,
                        "read_at": crate::vpax::iso_utc(m.read_at / 1_000),
                    });
                    oldest = Some(oldest.map_or(m.read_at, |o: u64| o.min(m.read_at)));
                    if let Some(u) = under.filter(|u| !u.kept_here.is_empty()) {
                        entry["role_filters_kept_here"] = json!(u.kept_here);
                    }
                    // several partitions: combined by the source (one statement), or here
                    if parts > 1 {
                        entry["partitions"] = json!(parts);
                        // groups come from statements the source runs whole (one per pass)
                        entry["partitions_combined"] =
                            json!(if m.path == "aggregate" || m.queries.len() == 1 {
                                "at the source (UNION ALL)"
                            } else {
                                "here, after reading each partition's source: they are not queries of \
                                 one connection that fold into one UNION ALL"
                            });
                    }
                    entry
                }
                None => json!({"table": name}),
            }
        })
        .collect();
    let note = if aggregated {
        "values queried from the source live (DirectQuery), not from stored data; the source \
         grouped and aggregated the rows (GROUP BY)"
    } else if counted {
        "values queried from the source live (DirectQuery), not from stored data; the source \
         grouped the rows that are alike and counted them (GROUP BY)"
    } else {
        "values queried from the source live (DirectQuery), not from stored data"
    };
    let read = |t: &str| used.contains(&t.to_lowercase());
    let limited = (model.relationships.iter())
        .any(|r| (read(&r.from_table) || read(&r.to_table)) && crate::storage_mode::is_limited(model, r));
    let note = match limited {
        true => format!("{note}; {}", crate::storage_mode::LIMITED),
        false => note.to_string(),
    };
    o.insert(
        "direct_query".into(),
        json!({
            "live": true,
            "note": note,
            "read_at": oldest.map(|o| crate::vpax::iso_utc(o / 1_000)),
            "tables": tables,
        }),
    );
}
