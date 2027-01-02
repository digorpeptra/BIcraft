//! `query.preview`: the first rows of a Power Query (M) query, evaluated by BIcraft's M evaluator
//! without loading them into the model, as Power BI Desktop's Power Query editor previews a
//! query (docs/dev/mcp.md "Data view reads").
//!
//! The query is a shared expression of the model (a query or a parameter), a table's M
//! partition, or M text. It is evaluated as `Table.FirstN(<query>, limit + 1)`, so a source that
//! folds a row limit (the Databricks connector) reads only those rows, with the model's other
//! queries and parameters, its culture, and the session's (or the call's) `data_root` as the only
//! folder file functions may read. External connectors run only when the call names them in
//! `allow_connectors` (as `model.refresh` does) and the server allows network access; a run that
//! names them changes nothing either, but counts as writing for the server's roles (a reader
//! cannot open connections) and runs exclusively.

use bicraft_model::NameCase;
use std::cell::RefCell;
use std::sync::Arc;
use std::time::Instant;

use bicraft_data::m::{Cancel, StepReport, StepReuse, StepStore};
use bicraft_data::replay::Replay;
use bicraft_data::stamp::Trace;
use bicraft_data::{Limits, Moment, SourceOptions, TableData};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};
use crate::query_diagnostics::For;

/// Rows previewed when `limit` is not given (Power Query's editor shows a thousand).
const DEFAULT_LIMIT: usize = 1_000;
/// Most rows previewed.
const MAX_LIMIT: usize = 10_000;
/// Longest M text, in bytes.
const MAX_EXPRESSION: usize = 1 << 20;
/// Default and largest evaluation time, in milliseconds.
const DEFAULT_TIMEOUT_MS: u64 = 60_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
/// Name of the wrapped query's step.
const STEP: &str = "__bicraft_preview_source";
/// The bytes the query steps' tables kept between previews may take (G221).
const KEPT_BYTES: usize = 128 << 20;

/// The query steps' tables kept by a session's previews for the next ones
/// (`bicraft_data::m::StepStore`, docs/formats/data-sources.md *Step tables kept between
/// previews*): a preview of a step below an edit starts from the table of the step above it.
#[derive(Debug, Clone)]
pub(crate) struct KeptSteps(pub(crate) Arc<StepStore>);

impl Default for KeptSteps {
    fn default() -> Self {
        Self(Arc::new(StepStore::new(KEPT_BYTES)))
    }
}

pub(crate) fn uint(p: &Value, key: &str, default: u64, min: u64, max: u64) -> Result<u64, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .filter(|n| (min..=max).contains(n))
            .ok_or_else(|| format!("`{key}` must be a whole number from {min} to {max}")),
    }
}

/// The M to preview: (what it is, its name, its text).
pub(crate) fn source(s: &Session, p: &Value) -> Result<(&'static str, String, String), String> {
    let name = opt_str(p, "name")?;
    let expression = opt_str(p, "expression")?;
    let partition = opt_str(p, "partition")?;
    match (name, expression) {
        (Some(_), Some(_)) => {
            Err("pass `name` (a query or a table) or `expression` (M text), not both".into())
        }
        (None, None) => {
            Err("`name` (a query or a table of the model) or `expression` (M text) is required".into())
        }
        (None, Some(e)) => {
            if partition.is_some() {
                return Err("`partition` goes with `name` (a table)".into());
            }
            Ok(("expression", "Query".to_string(), e.to_string()))
        }
        (Some(n), None) => {
            let model = crate::commands::model(s)?;
            if partition.is_none()
                && let Some(e) = model.expressions.iter().find(|e| e.name.eq_ignore_ascii_case(n))
            {
                if !(e.kind.is_empty() || e.kind.eq_ignore_ascii_case("m")) {
                    return Err(format!("query `{}` is not Power Query (M)", e.name));
                }
                return Ok(("query", e.name.clone(), e.expression.clone()));
            }
            let t = model
                .tables
                .iter()
                .find(|t| t.name.same_name(n))
                .ok_or_else(|| crate::not_found::query(model, n))?;
            let Some(pn) = partition else {
                let text = crate::refresh_policy::table_query(t)
                    .ok_or_else(|| format!("table `{}` has no Power Query (M) partition", t.name))?;
                return Ok(("table", t.name.clone(), text));
            };
            let part = t
                .partitions
                .iter()
                .find(|x| x.name.eq_ignore_ascii_case(pn))
                .ok_or_else(|| crate::not_found::partition(t, pn))?;
            if !part.source_type.eq_ignore_ascii_case("m") {
                return Err(format!(
                    "partition `{}` of table `{}` is `{}`, not Power Query (M)",
                    part.name, t.name, part.source_type
                ));
            }
            let text = part
                .expression
                .clone()
                .ok_or_else(|| format!("partition `{}` has no expression", part.name))?;
            Ok(("table", t.name.clone(), text))
        }
    }
}

/// A query evaluated for `query.preview` or `query.profile`.
pub(crate) struct Evaluated {
    pub kind: &'static str,
    pub name: String,
    pub step: Option<String>,
    pub data: TableData,
    /// Each column's error values (loaded as blanks), when counted.
    pub errors: Vec<usize>,
    pub connectors: Vec<String>,
    pub started: Instant,
    /// The query's value is not a table: `data` holds it as one cell (`scalar: true` asked it).
    pub scalar: bool,
    /// The query's steps read from kept tables, and those evaluated.
    pub report: StepReport,
    /// What its sources answered ([`explain_errors`]).
    pub replay: Replay,
    /// What its sources left out of their answers ([`bicraft_data::connect::Source::cut`]).
    pub cuts: Vec<String>,
}

/// The value at `row` of column `column` as the query gives it: a time of the day without a
/// date, a date-time with its offset when it has one, any other as a table's value is written.
pub(crate) fn shown_cell(data: &TableData, column: usize, row: usize) -> Value {
    let v = data.columns().get(column).and_then(|c| c.values.get(row));
    let plain = v.map_or(Value::Null, crate::preview::cell_json);
    let (Some(moment), Value::String(text)) = (data.moment(column, row), &plain) else {
        return plain;
    };
    let (date, time) = text.split_once('T').unwrap_or((text, "00:00:00"));
    match moment {
        Moment::Time => json!(time),
        Moment::Offset(minutes) => {
            let sign = if minutes < 0 { '-' } else { '+' };
            let m = minutes.unsigned_abs();
            json!(format!("{date}T{time}{sign}{:02}:{:02}", m / 60, m % 60))
        }
    }
}

/// `query.preview`; see the module docs.
pub(crate) fn query_preview(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "limit",
            "data_root",
            "allow_connectors",
            "external_links",
            "timeout_ms",
            "step",
            "queries",
            "scalar",
            "sort",
            "explain",
            "refresh",
            "of",
        ],
    )?;
    // Home › Refresh preview: every step is read again from its sources
    if opt_bool(p, "refresh")?.unwrap_or(false) {
        s.kept_steps.0.clear();
    }
    let limit = usize::try_from(uint(p, "limit", DEFAULT_LIMIT as u64, 1, MAX_LIMIT as u64)?)
        .unwrap_or(DEFAULT_LIMIT);
    let explain = opt_bool(p, "explain")?.unwrap_or(false);
    let ev = match evaluate_explained(s, p, Some(limit), explain) {
        Ok(ev) => ev,
        Err(f) if explain && f.m_error => return failed_answer(s, p, f),
        Err(f) => return Err(f.text()),
    };
    let cols = ev.data.columns();
    let total = cols.first().map_or(0, |c| c.values.len());
    let shown = total.min(limit);
    let columns: Vec<Value> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut v = json!({"name": c.name, "data_type": c.data_type.as_tmsl().unwrap_or("unknown")});
            // the M type of a date/time column (#date or #datetime literals in filters)
            if let Some(k) = ev.data.date_kind(i) {
                v["date_kind"] = json!(k.name());
            }
            v
        })
        .collect();
    let rows: Vec<Value> = (0..shown)
        .map(|i| Value::Array((0..cols.len()).map(|c| shown_cell(&ev.data, c, i)).collect()))
        .collect();
    let mut answer = json!({
        "name": ev.name,
        "step": ev.step,
        "source": ev.kind,
        "columns": columns,
        "rows": rows,
        "row_count": shown,
        "truncated": total > limit,
        "scalar": ev.scalar,
        "sort": sort_param(p)?.map(|(column, desc)| json!({"column": column, "descending": desc})),
        "connectors": ev.connectors,
        "kept_steps": ev.report.kept,
        "evaluated_steps": ev.report.evaluated,
        "elapsed_ms": u64::try_from(ev.started.elapsed().as_millis()).unwrap_or(u64::MAX),
    });
    if !ev.cuts.is_empty() {
        answer["cut"] = json!(ev.cuts);
    }
    if explain {
        // the error values the rows hold (shown as null): each column's count, and where the
        // first one starts for the first columns
        let with: Vec<(&str, usize)> = cols
            .iter()
            .zip(&ev.errors)
            .filter(|(_, n)| **n > 0)
            .map(|(c, n)| (c.name.as_str(), *n))
            .collect();
        let names: Vec<&str> = with.iter().map(|(c, _)| *c).collect();
        let contexts = explain_errors(s, p, limit.saturating_add(1), &names, &ev.replay);
        let errors: Vec<Value> = with
            .iter()
            .zip(contexts)
            .map(|((c, n), context)| json!({"column": c, "count": n, "context": context}))
            .collect();
        answer["errors"] = json!(errors);
    }
    Ok(answer)
}

/// `query.preview {explain: true}` of a query that fails with an M error: no rows, and `error`
/// {message (the error as the call would fail with it), context (`m_error_context`, or null)}.
fn failed_answer(s: &Session, p: &Value, f: Failed) -> Result<Value, String> {
    let (kind, name, _) = source(s, p)?;
    Ok(json!({
        "name": name,
        "step": opt_str(p, "step")?,
        "source": kind,
        "columns": [],
        "rows": [],
        "row_count": 0,
        "truncated": false,
        "scalar": false,
        "sort": sort_param(p)?.map(|(column, desc)| json!({"column": column, "descending": desc})),
        "connectors": crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default(),
        "error": {"message": f.message, "context": f.context},
    }))
}

/// Longest column name a sort names.
const MAX_SORT_COLUMN: usize = 1_024;

/// The `sort` param of a preview or See records: `{column, descending?}` (the column's name as
/// the answer's `columns` give it; ascending by default).
pub(crate) fn sort_param(p: &Value) -> Result<Option<(String, bool)>, String> {
    let s = match p.get("sort") {
        None | Some(Value::Null) => return Ok(None),
        Some(s) => s,
    };
    let bad = || "`sort` must be {column: a column's name, descending?: true|false}".to_string();
    if !s.is_object() {
        return Err(bad());
    }
    allow(s, &["column", "descending"]).map_err(|e| format!("sort: {e}"))?;
    let column = s
        .get("column")
        .and_then(Value::as_str)
        .filter(|c| !c.is_empty() && c.len() <= MAX_SORT_COLUMN)
        .ok_or_else(bad)?;
    let desc = match s.get("descending") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad()),
    };
    Ok(Some((column.to_string(), desc)))
}

/// An M text literal of `t` (`"` doubled, `#(` written as an escape, control characters as
/// their code). `bicraft_data::m::sources::text_literal` names the line breaks and tabs instead.
pub(crate) fn m_text(t: &str) -> String {
    let mut out = String::with_capacity(t.len() + 2);
    out.push('"');
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' => out.push_str("\"\""),
            '#' if chars.peek() == Some(&'(') => out.push_str("#(#)"),
            c if c.is_control() => out.push_str(&format!("#({:04X})", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Most drafts one call passes (`queries`).
const MAX_DRAFTS: usize = 2_000;
/// Most bytes of all the drafts of one call.
const MAX_DRAFT_BYTES: usize = 64 << 20;

/// The editor's drafts of the other queries (`queries: [{name, expression}]`), read in place of
/// the model's queries of the same names.
pub(crate) fn drafts(p: &Value) -> Result<Vec<(String, String)>, String> {
    let list = match p.get("queries") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= MAX_DRAFTS => a,
        Some(_) => {
            return Err(format!(
                "`queries` must be a list of at most {MAX_DRAFTS} {{name, expression}}"
            ));
        }
    };
    let mut out = Vec::with_capacity(list.len());
    let mut bytes = 0usize;
    for (i, q) in list.iter().enumerate() {
        let at = |e: String| format!("queries[{i}]: {e}");
        allow(q, &["name", "expression"]).map_err(at)?;
        let name = crate::params::str_param(q, "name").map_err(at)?;
        let m = crate::params::str_param(q, "expression").map_err(at)?;
        bytes = bytes.saturating_add(m.len());
        if m.len() > MAX_EXPRESSION || bytes > MAX_DRAFT_BYTES {
            return Err(at("the queries are too long".into()));
        }
        out.push((name.to_string(), m.to_string()));
    }
    Ok(out)
}

/// The query of `p` at its step, and what its evaluation reads.
struct Prepared<'a> {
    s: &'a Session,
    kind: &'static str,
    name: String,
    step: Option<String>,
    text: String,
    root: Option<std::path::PathBuf>,
    allow_list: Vec<String>,
    connectors: bicraft_data::connect::Connectors,
    limits: Limits,
    drafts: Vec<(String, String)>,
    started: Instant,
    /// The session's kept step tables, and what this call read and evaluated.
    reuse: StepReuse,
    /// What the sources answered, for the evaluations after the first.
    replay: Replay,
    /// What the last evaluation read, when connectors may be.
    trace: RefCell<Trace>,
    /// The flags that stop this call (a newer preview, the client gone).
    cancel: Cancel,
    /// Query diagnostics over the session, when they run (`query_diagnostics.rs`).
    recording: Option<crate::query_diagnostics::Running>,
}

impl Prepared<'_> {
    /// The evaluator's options for M text of this query.
    fn opts(&self, text: &str) -> SourceOptions {
        // (one evaluation for each call)
        self.replay.again();
        let mut o = crate::datasrc::source_options(
            self.s.model.as_ref(),
            &self.s.privacy,
            &self.name,
            text,
            self.root.as_deref(),
            self.limits,
        );
        let clock = crate::call_scope::began();
        o.clock_utc_ms = Some(clock);
        o.clock_local_offset_minutes = Some(crate::clock::offset_at_serial_ms(clock));
        o.connectors = self.connectors.clone();
        o.reuse = Some(self.reuse.clone());
        o.cancel = Some(self.cancel.clone());
        o.moments = true;
        if !o.connectors.is_empty() {
            let trace = Trace::new();
            o.trace = Some(trace.clone());
            self.trace.replace(trace);
        }
        o.requests = self.recording.as_ref().map(|r| r.log.clone());
        if !self.drafts.is_empty()
            && let Some(m) = self.s.model.as_ref()
        {
            o.shared = crate::datasrc::shared_with_drafts(m, &self.name, text, &self.drafts);
        }
        o
    }

    /// The evaluation ended with this many rows or an error: recorded when query diagnostics run
    /// over the session (`p`'s `of` names the query of a draft).
    fn recorded(&self, p: &Value, result: Result<usize, String>) {
        if let Some(run) = &self.recording {
            let name = p.get("of").and_then(Value::as_str).unwrap_or(&self.name);
            let report = self.reuse.report();
            self.s.query_diagnostics.end(
                run,
                For::Preview,
                (name, None),
                self.step.as_deref(),
                result,
                &report,
            );
        }
    }

    /// An evaluation error, said for the caller.
    fn describe(&self, e: &bicraft_data::Error) -> String {
        let msg = crate::datasrc::describe(e, self.root.as_deref());
        if msg.contains("external source, not evaluated") && self.allow_list.is_empty() {
            format!("{msg} (pass allow_connectors, e.g. [\"databricks\"], to let bicraft run it)")
        } else {
            msg
        }
    }
}

/// Reads `p` (`name` | `expression`, `partition`, `step`, `data_root`, `allow_connectors`,
/// `timeout_ms`, `queries`).
fn prepare<'a>(s: &'a Session, p: &Value) -> Result<Prepared<'a>, String> {
    prepare_with(s, p, Replay::default())
}

/// [`prepare`], with what the sources already answered this command.
fn prepare_with<'a>(s: &'a Session, p: &Value, replay: Replay) -> Result<Prepared<'a>, String> {
    let timeout = uint(p, "timeout_ms", DEFAULT_TIMEOUT_MS, 1, MAX_TIMEOUT_MS)?;
    let (kind, name, text) = source(s, p)?;
    // the query at one of its applied steps (the Power Query editor's preview of a step)
    let step = opt_str(p, "step")?;
    let text = match step {
        Some(st) => crate::query_steps::at_step(&text, st)?,
        None => text,
    };
    if text.len() > MAX_EXPRESSION {
        return Err(format!("the query is longer than {MAX_EXPRESSION} bytes"));
    }
    let given_root = crate::datasrc::data_root_param(p)?;
    let root = crate::datasrc::effective_root(&given_root, s.data_root.as_deref());
    let allow_list = crate::refresh::string_list(p, "allow_connectors")?.unwrap_or_default();
    let (connectors, _logs) = crate::refresh::connectors(s, &allow_list, opt_bool(p, "external_links")?)?;
    let connectors = replay.over(&connectors);
    let started = Instant::now();
    // intermediate tables may be larger than the preview: the default row cap applies to them
    let limits = Limits {
        max_millis: timeout,
        ..Limits::default()
    };
    let drafts = drafts(p)?;
    Ok(Prepared {
        s,
        kind,
        name,
        step: step.map(str::to_string),
        text,
        root,
        allow_list,
        connectors,
        replay,
        limits,
        drafts,
        started,
        reuse: StepReuse::new(Arc::clone(&s.kept_steps.0)),
        cancel: Cancel::new(s.cancel_flags()),
        trace: RefCell::default(),
        recording: None,
    })
}

/// The items of the file `file` that the query of `p` gives as a binary (Combine files' example), as
/// the Navigator lists a file of its kind.
pub(crate) fn binary_items(
    s: &Session,
    p: &Value,
    file: &str,
    nav: &bicraft_data::m::navigate::NavOptions,
) -> Result<bicraft_data::m::navigate::Listed, String> {
    let pr = prepare(s, p)?;
    bicraft_data::m::navigate::binary_items(&pr.text, file, &pr.opts(&pr.text), nav)
        .map_err(|e| pr.describe(&e))
}

/// The items of the database file `path`, which the query of `p` gives the path of (Combine files' example), as the
/// Navigator lists them.
pub(crate) fn database_items(
    s: &Session,
    p: &Value,
    path: &str,
    nav: &bicraft_data::m::navigate::NavOptions,
) -> Result<bicraft_data::m::navigate::Listed, String> {
    let pr = prepare(s, p)?;
    bicraft_data::m::navigate::database_file_items(&pr.text, path, &pr.opts(&pr.text), nav)
        .map_err(|e| pr.describe(&e))
}

/// What [`stream`] read: the query's columns (without rows) and its rows.
pub(crate) struct Streamed {
    pub kind: &'static str,
    pub name: String,
    pub step: Option<String>,
    pub columns: TableData,
    pub rows: usize,
    pub connectors: Vec<String>,
    pub started: Instant,
}

/// Reads every row of the query of `p` (as [`evaluate`] reads it) once, handing them to `sink`
/// in chunks with each column's error count (`bicraft_data::m::load_m_streamed_counting`): a
/// query the CSV or Parquet fast path reads is streamed and never held, whatever its rows;
/// another is evaluated whole under the evaluator's caps. `Ok(None)`: the rows hold values that
/// do not load as they are (nested tables, records, lists): the caller evaluates the query as
/// the preview does, with those shown as `[Table]`…
pub(crate) fn stream(
    s: &Session,
    p: &Value,
    sink: bicraft_data::m::CountingSink<'_>,
) -> Result<Option<Streamed>, String> {
    let mut pr = prepare(s, p)?;
    pr.recording = s.query_diagnostics.begin();
    let opts = pr.opts(&pr.text);
    let read = bicraft_data::m::load_m_streamed_counting(&pr.text, &opts, sink);
    pr.recorded(
        p,
        read.as_ref().map(|(_, rows)| *rows).map_err(|e| pr.describe(e)),
    );
    match read {
        // the columns a load leaves out (binary, a connector's structured ones) show as
        // `[Binary]`, `[Record]`…
        Ok((columns, _)) if !columns.left_out().is_empty() => Ok(None),
        Ok((columns, rows)) => Ok(Some(Streamed {
            kind: pr.kind,
            name: pr.name,
            step: pr.step,
            columns,
            rows,
            connectors: pr.allow_list,
            started: pr.started,
        })),
        Err(bicraft_data::Error::Value { .. }) => Ok(None),
        Err(e) => Err(pr.describe(&e)),
    }
}

/// Evaluates the query of `p` (`name` | `expression`, `partition`, `step`, `data_root`,
/// `allow_connectors`, `timeout_ms`): its first `limit` rows and one more (so a caller can tell
/// there are more), or all of them (`None`, within the evaluator's row cap); with each column's
/// errors counted when `count_errors`.
pub(crate) fn evaluate(
    s: &Session,
    p: &Value,
    limit: Option<usize>,
    count_errors: bool,
) -> Result<Evaluated, String> {
    evaluate_explained(s, p, limit, count_errors).map_err(|f| f.text())
}

/// Most time the evaluations that find an M error's context may take, in milliseconds.
const MAX_EXPLAIN_MS: u64 = 15_000;
/// Rows each step is read for an error's context when the caller reads them all.
const EXPLAIN_ROWS: usize = 10_000;
/// Most columns whose error values get a context (each walks the query's steps).
const MAX_EXPLAINED_COLUMNS: usize = 10;

/// Why [`evaluate_explained`] failed: the error as [`evaluate`] says it, and, for an M error,
/// its context (`m_error_context`).
pub(crate) struct Failed {
    pub message: String,
    /// The query raised an M error (or held an error value): `context` may say where.
    pub m_error: bool,
    pub context: Option<Value>,
}

impl Failed {
    /// The message, then the context as lines of text.
    pub fn text(&self) -> String {
        match &self.context {
            Some(c) => format!("{}{}", self.message, crate::m_error_context::as_text(c)),
            None => self.message.clone(),
        }
    }
}

impl From<String> for Failed {
    fn from(message: String) -> Self {
        Failed {
            message,
            m_error: false,
            context: None,
        }
    }
}

impl Prepared<'_> {
    /// The context of the M error of this query, its steps read `rows` rows (or a column's error
    /// values, `focus`).
    fn explain(&self, rows: usize, focus: Option<&str>) -> Option<Value> {
        self.explain_within(rows, focus, self.budget())
    }

    /// The time finding a context may take: [`MAX_EXPLAIN_MS`], or the call's timeout when lower.
    fn budget(&self) -> u64 {
        self.limits.max_millis.min(MAX_EXPLAIN_MS)
    }

    fn explain_within(&self, rows: usize, focus: Option<&str>, budget: u64) -> Option<Value> {
        let load =
            |m: &str, millis: u64| bicraft_data::m::load_m_with(m, &probe_options(&self.opts(m), millis));
        let found = crate::m_error_context::explain(&self.text, rows, focus, &load, budget)?;
        Some(crate::file_advice::near_file(
            found,
            &self.opts(&self.text).file_roots,
        ))
    }
}

/// The evaluator's options for one step's probe of an M error's context: the load's own
/// (`opts`) within `millis`, with an error value in a cell failing the load, which says where
/// it is.
fn probe_options(opts: &bicraft_data::SourceOptions, millis: u64) -> bicraft_data::SourceOptions {
    let mut o = opts.clone();
    o.limits.max_millis = millis;
    o.strict_errors = true;
    o
}

/// The context of the M error a partition's load raised (`model.refresh`, G124), as the editor's
/// preview finds it: each step read [`EXPLAIN_ROWS`] rows within [`MAX_EXPLAIN_MS`], loaded with
/// the options the refresh used.
pub(crate) fn explain_load(text: &str, opts: &bicraft_data::SourceOptions) -> Option<Value> {
    // the steps ask one same thing of the sources once between them
    let replay = Replay::default();
    let mut opts = opts.clone();
    opts.connectors = replay.over(&opts.connectors);
    let load = |m: &str, millis: u64| {
        replay.again();
        bicraft_data::m::load_m_with(m, &probe_options(&opts, millis))
    };
    let found = crate::m_error_context::explain(text, EXPLAIN_ROWS, None, &load, MAX_EXPLAIN_MS)?;
    Some(crate::file_advice::near_file(found, &opts.file_roots))
}

/// The context of the error values of each of `columns` of the query of `p` (as [`evaluate`]
/// reads it, `rows` rows): where the first one starts; the first [`MAX_EXPLAINED_COLUMNS`] only,
/// all within one time budget. `replay`: what the sources answered that evaluation.
pub(crate) fn explain_errors(
    s: &Session,
    p: &Value,
    rows: usize,
    columns: &[&str],
    replay: &Replay,
) -> Vec<Option<Value>> {
    let Ok(pr) = prepare_with(s, p, replay.clone()) else {
        return vec![None; columns.len()];
    };
    let started = Instant::now();
    columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let spent = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            let left = pr.budget().saturating_sub(spent);
            (i < MAX_EXPLAINED_COLUMNS && left > 0)
                .then(|| pr.explain_within(rows, Some(c), left))
                .flatten()
        })
        .collect()
}

/// [`evaluate`], failing with the M error's context.
pub(crate) fn evaluate_explained(
    s: &Session,
    p: &Value,
    limit: Option<usize>,
    count_errors: bool,
) -> Result<Evaluated, Failed> {
    let mut pr = prepare(s, p)?;
    pr.recording = s.query_diagnostics.begin();
    let r = evaluate_prepared(&pr, p, limit, count_errors);
    // the rows shown: one more is read to tell there are more
    let shown = limit.unwrap_or(usize::MAX);
    let rows = |ev: &Evaluated| {
        let read = ev.data.columns().first().map_or(0, |c| c.values.len());
        read.min(shown)
    };
    pr.recorded(p, r.as_ref().map(rows).map_err(|f| f.message.clone()));
    r
}

fn evaluate_prepared(
    pr: &Prepared<'_>,
    p: &Value,
    limit: Option<usize>,
    count_errors: bool,
) -> Result<Evaluated, Failed> {
    // a preview a newer one replaced, or whose client is gone: no rows, never a partial table
    let stopped = || -> Failed { crate::CANCELLED.to_string().into() };
    if pr.cancel.is_raised() {
        return Err(stopped());
    }
    let text = pr.text.as_str();
    let opts = |m: &str| pr.opts(m);
    // sorted over the whole query (a source that folds a sort sorts it) before the row limit
    let sort = sort_param(p)?;
    let sorted = |of: &str| match &sort {
        Some((c, desc)) => format!(
            "Table.Sort({of}, {{{{{}, Order.{}}}}})",
            m_text(c),
            if *desc { "Descending" } else { "Ascending" }
        ),
        None => of.to_string(),
    };
    // the first rows only: a source that folds a row limit reads no more
    let rows = |of: &str| match limit {
        Some(n) => format!("Table.FirstN({}, {})", sorted(of), n.saturating_add(1)),
        None => sorted(of),
    };
    let wrapped = format!("let\n    {STEP} =\n{text}\nin\n    {}", rows(STEP));
    // nested values (a merge's table column, records, lists) show as `[Table]`… as the editor
    // shows them; tried only when the rows do not load as they are
    let structured = format!(
        "let\n    {STEP} =\n{text}\nin\n    Table.TransformColumns({}, {{}}, (v) => \
         if v is table then \"[Table]\" else if v is record then \"[Record]\" else if v is list \
         then \"[List]\" else if v is function then \"[Function]\" else if v is binary then \
         \"[Binary]\" else v)",
        rows(STEP)
    );
    let load = |m: &str| -> Result<(TableData, Vec<usize>), bicraft_data::Error> {
        if count_errors {
            bicraft_data::m::load_m_counting_errors(m, &opts(m))
        } else {
            bicraft_data::m::load_m_with(m, &opts(m)).map(|d| (d, Vec::new()))
        }
    };
    // a value that is not a table (Transform › Statistics, a parameter) as one cell `Value`, when
    // the caller asks for it (`scalar`)
    let one = format!(
        "let\n    {STEP} =\n{text}\nin\n    if {STEP} is table then error \"a table\" else \
         #table({{\"Value\"}}, {{{{if {STEP} is record then \"[Record]\" else if {STEP} is list \
         then \"[List]\" else if {STEP} is function then \"[Function]\" else if {STEP} is binary then \
         \"[Binary]\" else {STEP}}}}})"
    );
    // a list (Transform › Convert to list) as a column `List`, its first values only
    let listed = format!(
        "let\n    {STEP} =\n{text},\n    __values = if {STEP} is list then {STEP} else error \"not a list\"\nin\n    \
         Table.FromColumns({{List.Transform({}, (v) => if v is table then \"[Table]\" else if v is \
         record then \"[Record]\" else if v is list then \"[List]\" else if v is function then \
         \"[Function]\" else if v is binary then \"[Binary]\" else v)}}, {{\"List\"}})",
        limit.map_or_else(
            || "__values".to_string(),
            |n| format!("List.FirstN(__values, {})", n.saturating_add(1))
        )
    );
    let as_value = opt_bool(p, "scalar")?.unwrap_or(false);
    let mut scalar = false;
    // the columns a load leaves out (binary, a connector's structured ones) show as `[Binary]`,
    // `[Record]`… too, unless their values cannot be read (a large object): the others show then
    let tables = match load(&wrapped) {
        Ok(d) if d.0.left_out().is_empty() => Ok(d),
        Ok(d) => load(&structured).or(Ok(d)),
        Err(_) => load(&structured),
    };
    // a sort the query's rows cannot take (no such column, values that do not compare): said,
    // not answered with the rows unsorted
    if let (Err(_), Some((c, _))) = (&tables, &sort) {
        let plain = format!("let\n    {STEP} =\n{text}\nin\n    Table.FirstN({STEP}, 1)");
        if load(&plain).is_ok() {
            return Err(format!(
                "the preview cannot be sorted on `{c}`: the query has no such column, or its values do not compare"
            )
            .into());
        }
    }
    let tables = match tables {
        Err(e) if as_value => load(&listed)
            .or_else(|_| load(&one))
            .inspect(|_| scalar = true)
            .map_err(|_| e),
        other => other,
    };
    let (data, errors) = match tables {
        Ok(d) => d,
        Err(_) if pr.cancel.is_raised() => return Err(stopped()),
        // not a table, or an error of the query: the query's own answer says which
        Err(_) => match load(text) {
            Ok(d) => d,
            Err(e) => {
                let m_error = crate::m_error_context::is_m_error(&e);
                let rows = limit.map_or(EXPLAIN_ROWS, |n| n.saturating_add(1));
                return Err(Failed {
                    message: pr.describe(&e),
                    m_error,
                    context: if m_error { pr.explain(rows, None) } else { None },
                });
            }
        },
    };
    if pr.cancel.is_raised() {
        return Err(stopped());
    }
    Ok(Evaluated {
        kind: pr.kind,
        name: pr.name.clone(),
        step: pr.step.clone(),
        data,
        errors,
        connectors: pr.allow_list.clone(),
        started: pr.started,
        scalar,
        report: pr.reuse.report(),
        replay: pr.replay.clone(),
        cuts: pr.trace.borrow().cuts(),
    })
}

#[cfg(test)]
#[path = "query_preview_moments_tests.rs"]
mod moments_tests;
