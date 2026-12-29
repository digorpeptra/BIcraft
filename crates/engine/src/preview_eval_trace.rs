//! Query detail (docs/gaps.md G149): where one evaluation spends its time, measured by BIcraft on
//! its own engine. The column store's requests (grouped scans, groupings, distinct values,
//! visible rows, `ALL` tables: [`super::storage`]) are listed in the order they start, each with
//! its table and columns, the filters pushed into it, the rows it scanned and returned, its time
//! and whether a cache answered it; the rest of the time is the evaluator's own work over the
//! values those requests return. A chart's whole range over a continuous axis also says whether
//! its points were chosen from the column store's codes or from the evaluated rows, and why
//! (`continuous_axis`, G212).
//!
//! Role: measure query vertipaq
//!
//! The trace lives on the preview state ([`super::super::State::trace`]) while the caller wants it
//! (`dax.evaluate {detail: true}`, the Performance analyzer's recordings) and is `None` otherwise:
//! every hook then costs one test of that option. Times come from a monotonic clock; a request's
//! time includes the requests it makes itself (`level` > 0), and only top-level requests count in
//! the column-store total, so the two parts add up to the total. Tests check the structure
//! (requests listed, rows counted, cache hits on a repeat), never a duration.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use super::{Agg, ColId, Engine, FKind, Filter, TabId, V, text_of};

/// Requests kept; beyond, they are counted (and their time still counts).
const MAX_REQUESTS: usize = 10_000;
/// Filters described per request.
const MAX_FILTERS: usize = 32;
/// Longest filter description, in characters.
const MAX_LABEL: usize = 200;
/// Values listed in a filter on a few values.
const MAX_LISTED: usize = 3;
/// Labels of bitmap filters kept for the next requests that reuse the same bitmap.
const MAX_KEPT_LABELS: usize = 4096;

/// What a request asks of the column store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::preview) enum Kind {
    /// One aggregation of a column, grouped by the filters' columns that map to its rows.
    Aggregate(Agg),
    /// Several sums of one table's columns in one pass.
    Sums,
    /// An iterator over a sum of products, as the sum of one aggregation per term
    /// (`preview_eval_linear.rs`).
    Terms,
    /// A row iterator's scan: the rows of a table by the values its expression reads, which is
    /// then evaluated once per combination of them.
    Iterate,
    /// The existing combinations of columns.
    Group,
    /// The distinct values of a column among the visible rows.
    Values,
    /// The visible rows of a table.
    Rows,
    /// Every combination of columns (`ALL`).
    All,
    /// A `SUMMARIZECOLUMNS` table whose items are all aggregations, kept whole by an earlier
    /// query with the same text and filters.
    Table,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Aggregate(_) => "aggregate",
            Kind::Sums => "sums",
            Kind::Terms => "terms",
            Kind::Iterate => "iterate",
            Kind::Group => "group",
            Kind::Values => "values",
            Kind::Rows => "rows",
            Kind::All => "all",
            Kind::Table => "table",
        }
    }
}

/// Where a request's answer came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::preview) enum Cache {
    /// Not a cached kind of request.
    None,
    /// Computed (and kept for the next request).
    Miss,
    /// Kept from an earlier request, this query's or a previous one's.
    Hit,
    /// Folded from a kept request grouped by more columns.
    Derived,
    /// A report-derived aggregation table answered it (`preview_eval_aggs.rs`).
    Aggregation,
}

impl Cache {
    fn name(self) -> &'static str {
        match self {
            Cache::None => "none",
            Cache::Miss => "miss",
            Cache::Hit => "hit",
            Cache::Derived => "derived",
            Cache::Aggregation => "aggregation",
        }
    }

    fn answered_without_scan(self) -> bool {
        matches!(self, Cache::Hit | Cache::Derived | Cache::Aggregation)
    }
}

/// One request to the column store.
#[derive(Debug, Clone)]
struct Request {
    level: usize,
    kind: Kind,
    table: Arc<str>,
    columns: Vec<Arc<str>>,
    group_by: Vec<Arc<str>>,
    filters: Vec<Arc<str>>,
    rows_scanned: u64,
    rows_returned: Option<u64>,
    elapsed: Duration,
    cache: Cache,
    /// `false`: the column store declined (the evaluator's general path ran instead).
    answered: bool,
}

/// A request that has started and not ended.
#[derive(Debug)]
struct Open {
    /// Its slot in `requests` (`None`: beyond [`MAX_REQUESTS`]).
    at: Option<usize>,
    started: Instant,
    scanned: u64,
    returned: Option<u64>,
    cache: Cache,
}

/// A bitmap filter's label, with the bitmap it describes.
type KeptLabel = (Arc<Vec<bool>>, Arc<str>);

/// The requests of one evaluation; see the module docs.
#[derive(Debug)]
pub(in crate::preview) struct Trace {
    started: Instant,
    requests: Vec<Request>,
    /// Most requests kept.
    cap: usize,
    open: Vec<Open>,
    dropped: u64,
    /// Time of the top-level requests.
    storage: Duration,
    /// Steps the evaluator counted against its cap on work ([`Engine::tick`]).
    work: u64,
    /// Rows the general evaluator read or evaluated an expression for one by one, where no scan nor any
    /// other shorter way answered.
    one_by_one: u64,
    /// Labels of bitmap filters (counting their bits reads the whole bitmap), by the bitmap's
    /// address and column; the bitmap is kept alive here so that its address stays its own. The
    /// cells of a grouping reuse the same bitmaps request after request.
    labels: HashMap<(usize, Option<ColId>), KeptLabel>,
    /// Labels of one-value filters, by column and code, and column names: the cells of a
    /// grouping make one request each with the same few. Kept shared, so that a request copies
    /// none of its text.
    code_labels: HashMap<(ColId, u32), Arc<str>>,
    names: HashMap<ColId, Arc<str>>,
    tables: HashMap<TabId, Arc<str>>,
    /// How a chart's whole range over a continuous axis chose its points (G212): `None` from
    /// the column store's codes, else from the evaluated rows, for this reason.
    continuous_axis: Option<Option<String>>,
}

impl Default for Trace {
    fn default() -> Self {
        Trace::new()
    }
}

impl Trace {
    pub(in crate::preview) fn new() -> Trace {
        Trace::capped(MAX_REQUESTS)
    }

    /// A trace that keeps at most `cap` requests (the others are counted).
    pub(in crate::preview) fn capped(cap: usize) -> Trace {
        Trace {
            started: Instant::now(),
            requests: Vec::new(),
            cap: cap.min(MAX_REQUESTS),
            open: Vec::new(),
            dropped: 0,
            storage: Duration::ZERO,
            work: 0,
            one_by_one: 0,
            labels: HashMap::new(),
            code_labels: HashMap::new(),
            names: HashMap::new(),
            tables: HashMap::new(),
            continuous_axis: None,
        }
    }

    /// Records how a chart's whole range over a continuous axis chose its points: from the
    /// column store's codes (`why` `None`), or from the evaluated rows, `why` not the codes.
    pub(in crate::preview) fn continuous_axis(&mut self, why: Option<&str>) {
        self.continuous_axis = Some(why.map(|w| clip(w.to_string()).to_string()));
    }

    /// An evaluation ends, after `work` steps.
    pub(super) fn evaluated(&mut self, work: u64) {
        self.work = self.work.saturating_add(work);
    }

    fn begin(&mut self, r: Request) {
        let at = if self.requests.len() < self.cap {
            self.requests.push(r);
            Some(self.requests.len().saturating_sub(1))
        } else {
            self.dropped = self.dropped.saturating_add(1);
            None
        };
        self.open.push(Open {
            at,
            started: Instant::now(),
            scanned: 0,
            returned: None,
            cache: Cache::None,
        });
    }

    fn end(&mut self, answered: bool, returned: Option<u64>) {
        let Some(o) = self.open.pop() else {
            return;
        };
        let elapsed = o.started.elapsed();
        if self.open.is_empty() {
            self.storage = self.storage.saturating_add(elapsed);
        }
        if let Some(r) = o.at.and_then(|i| self.requests.get_mut(i)) {
            r.elapsed = elapsed;
            r.rows_scanned = o.scanned;
            r.rows_returned = if answered { o.returned.or(returned) } else { None };
            r.cache = o.cache;
            r.answered = answered;
        }
    }

    /// [`Trace::end`], or forgets the request when it neither scanned nor was answered from a
    /// cache and made no request of its own (its time then counts as the evaluator's).
    fn end_if_worked(&mut self, answered: bool) {
        let idle = self.open.last().is_some_and(|o| {
            o.scanned == 0
                && o.cache == Cache::None
                && o.at.is_none_or(|i| i.saturating_add(1) == self.requests.len())
        });
        if !idle {
            self.end(answered, None);
            return;
        }
        if let Some(o) = self.open.pop() {
            match o.at {
                Some(_) => {
                    self.requests.pop();
                }
                None => self.dropped = self.dropped.saturating_sub(1),
            }
        }
    }

    /// The detail as `dax.evaluate {detail: true}` returns it, for a total time of `total`
    /// (the trace's own lifetime when `None`).
    pub(in crate::preview) fn to_json(&self, total: Option<Duration>) -> Value {
        let total = total.unwrap_or_else(|| self.started.elapsed());
        let storage = self.storage.min(total);
        let ms = |d: Duration| (d.as_secs_f64() * 1_000_000.0).round() / 1000.0;
        let mut hits = 0u64;
        let mut scanned = 0u64;
        let mut materialized = 0u64;
        let mut list = Vec::with_capacity(self.requests.len());
        for r in &self.requests {
            if r.level == 0 {
                if r.cache.answered_without_scan() {
                    hits = hits.saturating_add(1);
                }
                scanned = scanned.saturating_add(r.rows_scanned);
                materialized = materialized.saturating_add(r.rows_returned.unwrap_or(0));
            }
            let mut o = Map::new();
            o.insert("kind".into(), json!(r.kind.name()));
            if let Kind::Aggregate(a) = r.kind {
                o.insert("function".into(), json!(agg_word(a)));
            }
            let texts = |v: &[Arc<str>]| Value::Array(v.iter().map(|s| json!(&**s)).collect());
            o.insert("table".into(), json!(&*r.table));
            o.insert("columns".into(), texts(&r.columns));
            o.insert("group_by".into(), texts(&r.group_by));
            o.insert("filters".into(), texts(&r.filters));
            o.insert("rows_scanned".into(), json!(r.rows_scanned));
            o.insert("rows_returned".into(), json!(r.rows_returned));
            o.insert("ms".into(), json!(ms(r.elapsed)));
            o.insert("cache".into(), json!(r.cache.name()));
            o.insert("level".into(), json!(r.level));
            o.insert("answered".into(), json!(r.answered));
            list.push(Value::Object(o));
        }
        let mut detail = json!({
            "total_ms": ms(total),
            "storage_ms": ms(storage),
            "evaluation_ms": ms(total.saturating_sub(storage)),
            "storage_requests": self.requests.iter().filter(|r| r.level == 0).count() as u64
                + self.dropped,
            "cache_hits": hits,
            "rows_scanned": scanned,
            "rows_materialized": materialized,
            "work_units": self.work,
            "rows_one_by_one": self.one_by_one,
            "requests": list,
            "requests_dropped": self.dropped,
        });
        if let (Some(why), Some(o)) = (&self.continuous_axis, detail.as_object_mut()) {
            let mut a = Map::new();
            a.insert(
                "points_from".into(),
                json!(if why.is_some() { "rows" } else { "codes" }),
            );
            if let Some(w) = why {
                a.insert("reason".into(), json!(w));
            }
            o.insert("continuous_axis".into(), Value::Object(a));
        }
        detail
    }
}

/// Takes the times and the evaluator's own counts, which tell as much, out of a query's detail ([`Trace::to_json`]).
pub(super) fn untimed(detail: &mut Value) {
    if let Some(o) = detail.as_object_mut() {
        o.retain(|k, _| !k.ends_with("_ms") && k != "work_units" && k != "rows_one_by_one");
    }
    for r in detail
        .get_mut("requests")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        if let Some(o) = r.as_object_mut() {
            o.remove("ms");
        }
    }
}

/// The DAX function of an aggregation, as the detail names it.
fn agg_word(a: Agg) -> &'static str {
    match a {
        Agg::Sum => "SUM",
        Agg::Avg => "AVERAGE",
        Agg::Min => "MIN",
        Agg::Max => "MAX",
        Agg::Median => "MEDIAN",
        Agg::Percentile(nth) => nth.function(),
        Agg::StdDev => "STDEV.S",
        Agg::Var => "VAR.S",
        Agg::StdDevP => "STDEV.P",
        Agg::VarP => "VAR.P",
        Agg::Count => "COUNT",
        Agg::CountBlank => "COUNTBLANK",
        Agg::Distinct => "DISTINCTCOUNT",
        Agg::DistinctNoBlank => "DISTINCTCOUNTNOBLANK",
        Agg::CountRows => "COUNTROWS",
    }
}

fn clip(mut s: String) -> Arc<str> {
    if s.chars().count() > MAX_LABEL {
        s = s.chars().take(MAX_LABEL).collect();
        s.push('…');
    }
    Arc::from(s)
}

impl Engine<'_, '_> {
    /// A trace is on: the requests are recorded. One test of an option when it is off.
    #[inline]
    pub(super) fn tracing(&self) -> bool {
        self.ctx.st.trace.is_some()
    }

    /// Starts a request of `kind` on table `t`, reading `cols`, grouped by `groups`, under
    /// `filters`; ended by [`Engine::trace_end`]. Call it only when [`Engine::tracing`].
    pub(super) fn trace_begin(
        &mut self,
        kind: Kind,
        t: TabId,
        cols: &[ColId],
        groups: &[ColId],
        filters: &[Filter],
    ) {
        let level = self.ctx.st.trace.as_ref().map_or(0, |tr| tr.open.len());
        let table = self.traced_table(t);
        let columns = cols.iter().map(|c| self.traced_name(*c)).collect();
        let group_by = groups.iter().map(|c| self.traced_name(*c)).collect();
        let mut labels: Vec<Arc<str>> = Vec::with_capacity(filters.len().min(MAX_FILTERS));
        for f in filters.iter().take(MAX_FILTERS) {
            let bits = match &f.kind {
                FKind::Codes(b) | FKind::Rows(b) => Some(b),
                FKind::Limits(_)
                | FKind::Link(_)
                | FKind::Fact(..)
                | FKind::Cond(_)
                | FKind::Row(_)
                | FKind::Together(_) => None,
                FKind::Code(x) => {
                    let Some(c) = f.cols.first().copied() else {
                        labels.push(clip(self.filter_label(f)));
                        continue;
                    };
                    let kept = self
                        .ctx
                        .st
                        .trace
                        .as_ref()
                        .and_then(|tr| tr.code_labels.get(&(c, *x)).cloned());
                    let l = match kept {
                        Some(l) => l,
                        None => {
                            let l = clip(self.filter_label(f));
                            if let Some(tr) = self.ctx.st.trace.as_mut() {
                                if tr.code_labels.len() >= MAX_KEPT_LABELS {
                                    tr.code_labels.clear();
                                }
                                tr.code_labels.insert((c, *x), Arc::clone(&l));
                            }
                            l
                        }
                    };
                    labels.push(l);
                    continue;
                }
            };
            let key = bits.map(|b| (Arc::as_ptr(b) as usize, f.cols.first().copied()));
            let kept = key.and_then(|k| {
                let tr = self.ctx.st.trace.as_ref()?;
                tr.labels.get(&k).map(|(_, l)| l.clone())
            });
            let label = match kept {
                Some(l) => l,
                None => {
                    let l = clip(self.filter_label(f));
                    if let (Some(k), Some(b), Some(tr)) = (key, bits, self.ctx.st.trace.as_mut()) {
                        if tr.labels.len() >= MAX_KEPT_LABELS {
                            tr.labels.clear();
                        }
                        tr.labels.insert(k, (Arc::clone(b), Arc::clone(&l)));
                    }
                    l
                }
            };
            labels.push(label);
        }
        if filters.len() > MAX_FILTERS {
            labels.push(Arc::from(format!(
                "… {} more",
                filters.len().saturating_sub(MAX_FILTERS)
            )));
        }
        let r = Request {
            level,
            kind,
            table,
            columns,
            group_by,
            filters: labels,
            rows_scanned: 0,
            rows_returned: None,
            elapsed: Duration::ZERO,
            cache: Cache::None,
            answered: false,
        };
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            tr.begin(r);
        }
    }

    /// [`Engine::col_name`], kept by the trace.
    fn traced_name(&mut self, c: ColId) -> Arc<str> {
        if let Some(n) = self.ctx.st.trace.as_ref().and_then(|tr| tr.names.get(&c)) {
            return Arc::clone(n);
        }
        let n: Arc<str> = Arc::from(self.col_name(c));
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            tr.names.insert(c, Arc::clone(&n));
        }
        n
    }

    /// A table's name, kept by the trace.
    fn traced_table(&mut self, t: TabId) -> Arc<str> {
        if let Some(n) = self.ctx.st.trace.as_ref().and_then(|tr| tr.tables.get(&t)) {
            return Arc::clone(n);
        }
        let n: Arc<str> = Arc::from(self.tabs.get(t).map(|i| i.name.as_str()).unwrap_or_default());
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            tr.tables.insert(t, Arc::clone(&n));
        }
        n
    }

    /// Ends the innermost request: `answered` false when the column store declined it (then it
    /// is forgotten when it did nothing: most declines are a size check).
    pub(super) fn trace_end(&mut self, answered: bool, returned: Option<usize>) {
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            if answered {
                tr.end(true, returned.map(|n| n as u64));
            } else {
                tr.end_if_worked(false);
            }
        }
    }

    /// Ends a row iterator's request with the combinations its scan met (`None`: no scan).
    pub(super) fn trace_tally(&mut self, tally: Option<&bicraft_scan::Tally>) {
        if self.tracing() {
            let met = tally.map(|t| t.counts.iter().filter(|c| **c > 0).count());
            self.trace_end(met.is_some(), met);
        }
    }

    /// [`Engine::trace_end`] for a request that may have had nothing to do: it is then forgotten.
    pub(super) fn trace_end_if_worked(&mut self, answered: bool) {
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            tr.end_if_worked(answered);
        }
    }

    /// A `SUMMARIZECOLUMNS` table of `rows` rows answered whole from the kept tables: one
    /// request, a cache hit.
    pub(super) fn trace_kept_table(&mut self, rows: usize) {
        let level = self.ctx.st.trace.as_ref().map_or(0, |tr| tr.open.len());
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            tr.begin(Request {
                level,
                kind: Kind::Table,
                table: Arc::from(""),
                columns: Vec::new(),
                group_by: Vec::new(),
                filters: Vec::new(),
                rows_scanned: 0,
                rows_returned: None,
                elapsed: Duration::ZERO,
                cache: Cache::None,
                answered: false,
            });
            if let Some(o) = tr.open.last_mut() {
                o.cache = Cache::Hit;
            }
            tr.end(true, Some(rows as u64));
        }
    }

    /// The general evaluator takes `rows` rows one by one.
    #[inline]
    pub(super) fn trace_one_by_one(&mut self, rows: usize) {
        if let Some(tr) = self.ctx.st.trace.as_mut() {
            tr.one_by_one = tr.one_by_one.saturating_add(rows as u64);
        }
    }

    /// The innermost request scanned `rows` rows.
    #[inline]
    pub(super) fn trace_scanned(&mut self, rows: usize) {
        if let Some(o) = self.ctx.st.trace.as_mut().and_then(|tr| tr.open.last_mut()) {
            o.scanned = o.scanned.saturating_add(rows as u64);
        }
    }

    /// Where the innermost request's answer came from.
    #[inline]
    pub(super) fn trace_cache(&mut self, c: Cache) {
        if let Some(o) = self.ctx.st.trace.as_mut().and_then(|tr| tr.open.last_mut()) {
            o.cache = c;
        }
    }

    /// The innermost request returned `rows` rows (groups, combinations, values).
    #[inline]
    pub(super) fn trace_returned(&mut self, rows: usize) {
        if let Some(o) = self.ctx.st.trace.as_mut().and_then(|tr| tr.open.last_mut()) {
            o.returned = Some(rows as u64);
        }
    }

    /// A filter in words: `'T'[c] = value`, `'T'[c] in 12 values`, `'T': 40 of 1000 rows`.
    fn filter_label(&self, f: &Filter) -> String {
        let first = f.cols.first().copied();
        let col = first.map(|c| self.col_name(c)).unwrap_or_default();
        // the column's dictionary when it is already decoded (a label never decodes one)
        let value = |code: u32| -> Option<String> {
            let d = first
                .and_then(|c| self.cols.get(c))
                .and_then(|i| i.data.clone())?;
            // (nor reads one)
            if d.values.unread() > 0 || code as usize >= d.values.len() {
                return None;
            }
            Some(match d.values.cell(code as usize).as_ref() {
                CellValue::Null => "BLANK()".to_string(),
                CellValue::Text(s) => format!("\"{}\"", s.replace('"', "\"\"")),
                other => text_of(&V::of_cell(other)),
            })
        };
        match &f.kind {
            FKind::Code(0) => format!("{col} is blank"),
            FKind::Code(x) => match value(*x) {
                Some(v) => format!("{col} = {v}"),
                None => format!("{col} = one value"),
            },
            FKind::Limits(l) => {
                let text = |x: i64| {
                    text_of(&V::of_cell(&match l.amounts() {
                        true => CellValue::Decimal(x),
                        false => CellValue::Int(x),
                    }))
                };
                match l.told() {
                    (a, b, _) if a > b => format!("{col} in no value"),
                    (a, b, _) => format!("{col} from {} to {}", text(a), text(b)),
                }
            }
            FKind::Codes(allowed) => {
                let codes: Vec<u32> = allowed
                    .iter()
                    .enumerate()
                    .filter(|(_, ok)| **ok)
                    .filter_map(|(i, _)| u32::try_from(i).ok())
                    .collect();
                let listed: Option<Vec<String>> = (codes.len() <= MAX_LISTED)
                    .then(|| codes.iter().map(|c| value(*c)).collect())
                    .flatten();
                match listed {
                    Some(vs) => format!("{col} in {{{}}}", vs.join(", ")),
                    None => format!("{col} in {} values", codes.len()),
                }
            }
            FKind::Rows(rows) => {
                let table = self
                    .tabs
                    .get(f.table)
                    .map(|i| i.name.as_str())
                    .unwrap_or_default();
                // the last slot is the virtual blank row
                let all = rows.len().saturating_sub(1);
                let kept = rows.iter().take(all).filter(|b| **b).count();
                format!("'{table}': {kept} of {all} rows")
            }
            FKind::Row(r) => {
                let name = self.tabs.get(f.table).map_or("", |i| i.name.as_str());
                format!("'{name}': row {}", u64::from(*r).saturating_add(1))
            }
            FKind::Link(l) => {
                let name = |t: usize| self.tabs.get(t).map(|i| i.name.as_str()).unwrap_or_default();
                format!("'{}' rows reaching the same '{}' rows", name(f.table), name(l.to))
            }
            FKind::Cond(_) | FKind::Together(_) => {
                let cols: Vec<String> = f.cols.iter().map(|c| self.col_name(*c)).collect();
                format!("a condition on {}", cols.join(", "))
            }
            FKind::Fact(k, i) => {
                let name = |t: usize| self.tabs.get(t).map(|i| i.name.as_str()).unwrap_or_default();
                let (table, filters) = k.parts();
                if *i > 0 {
                    return format!(
                        "'{}' rows reached by those kept of '{}'",
                        name(f.table),
                        name(table)
                    );
                }
                let by: Vec<String> = filters.iter().map(|x| self.filter_label(x)).collect();
                format!("'{}' rows where {}", name(table), by.join(" and "))
            }
        }
    }
}
