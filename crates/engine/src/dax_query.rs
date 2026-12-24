//! `dax.evaluate` (M9.4): runs a DAX query (`DEFINE … EVALUATE … ORDER BY … START AT`) over the
//! stored data of the open file with the viewer's DAX evaluator ([`super`]), and returns the rows
//! of each `EVALUATE` with their column names and types, as DAX Studio shows them.
//!
//! Role: evaluate dax-expression query
//!
//! Data: a PBIX's `DataModel`, a PBIP's `.pbi/cache.abf` (unless the caller passes
//! `allow_cache_abf: false`), then the tables' own partitions (M queries run by bicraft's Power
//! Query evaluator, DAX literal tables). The decoded columns are shared with the viewer's cache.
//!
//! The query is first validated against the model (`dax.validate_query`); an invalid query is
//! refused with its diagnostics. Query definitions:
//! - `MEASURE T[m]` is added to a copy of the model (replacing a model measure of that name);
//! - `COLUMN T[c]` is computed once per row of `T` before the first `EVALUATE`;
//! - `TABLE … WITH VISUAL SHAPE` gets its densified rows and its `COLUMN`s, which are visual
//!   calculations, when it is evaluated (`preview_viscalc_shape.rs`);
//! - `VAR` and `TABLE` are evaluated in order, in an empty filter context. A variable is visible to
//!   the `EVALUATE` statements (not to measures); a table is one more table of the query, with its
//!   columns `T[c]` (`preview_eval_query_tables.rs`);
//! - `FUNCTION` (user-defined functions) joins the model's functions for the query (replacing
//!   one of the same name); calls of user-defined functions are expanded in place before the
//!   query runs (`bicraft_dax::udf::inline_calls`: `val` parameters as variables, `expr`
//!   parameters as the argument's text).
//!
//! What the evaluator does not support is an error naming the function or construct; a result is
//! never approximated. Work is bounded by `timeout_ms`, a cap on row visits, on grouping
//! combinations, on table sizes and on the number of rows returned (`max_rows`).
//!
//! `detail: true` adds the query detail (`detail`, `preview_eval_trace.rs`): the time in the
//! column store's requests and in the rest of the evaluation, and each request with its table,
//! columns, filters, rows and whether a cache answered it.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_dax::ast::{Define, EvaluateStatement, Expr, VisualShape};
use bicraft_dax::{Context, Severity};
use bicraft_locale::collation::TextOrder;
use bicraft_model::{DataType, Measure, SemanticModel};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use super::super::store::{ColData, Miss};
use super::super::{Fail, PreviewLimits, State, cache_abf, whole};
use super::tables::sort_cmp;
use super::{Bind, ColInfo, Engine, Env, FCtx, RowB, Scope, TCol, Tab, V, currency, push_row, ymd};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::{Session, Source};

/// Rows returned per `EVALUATE` unless `max_rows` says otherwise.
const DEFAULT_MAX_ROWS: u64 = 10_000;
/// Largest `max_rows`.
const MAX_ROWS: u64 = 1_000_000;
/// Time budget unless `timeout_ms` says otherwise.
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
/// Largest `timeout_ms`.
const MAX_TIMEOUT_MS: u64 = 600_000;
/// Most row visits for one query (a storage scan counts its rows once).
const MAX_WORK: u64 = 200_000_000_000;
/// Most grouping combinations one `SUMMARIZECOLUMNS` evaluates.
const MAX_CANDIDATES: usize = 50_000_000;
/// Largest table read (rows): codes and row numbers are 32-bit.
const MAX_TABLE_ROWS: usize = 2_000_000_000;
/// Most cells kept across all the results of one query.
const MAX_CELLS: usize = 20_000_000;
/// Longest query text.
const MAX_QUERY_BYTES: usize = 1 << 20;
/// How every error caused by data that cannot be read starts (`project.test` skips on it).
pub(crate) const DATA_UNAVAILABLE: &str = "data not available";

#[cfg(test)]
thread_local! {
    /// Correctness tests on this thread evaluate without a wall-clock budget (only the
    /// deterministic row-visit cap), so a busy machine cannot fail them.
    static NO_TIME_BUDGET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
use std::cell::Cell;

/// Runs `f` with no time budget for the `dax.evaluate` calls it makes on this thread.
#[cfg(test)]
pub(crate) fn without_time_budget<R>(f: impl FnOnce() -> R) -> R {
    let before = NO_TIME_BUDGET.with(|c| c.replace(true));
    let r = f();
    NO_TIME_BUDGET.with(|c| c.set(before));
    r
}

fn uint_param(p: &Value, key: &str, default: u64, max: u64) -> Result<u64, String> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => match v.as_u64() {
            Some(n) if (1..=max).contains(&n) => Ok(n),
            _ => Err(format!("`{key}` must be an integer from 1 to {max}")),
        },
    }
}

/// Error text for a failed evaluation.
fn fail_text(f: Fail, timeout_ms: u64) -> String {
    match f {
        Fail::Unsupported(r) if r == crate::CANCELLED => r,
        Fail::Unsupported(r) if r.contains("more work than the preview allows") || super::timed_out(&r) => {
            format!(
                "the query needs more than its budget (timeout_ms {timeout_ms}, or the cap of {MAX_WORK} row visits)"
            )
        }
        Fail::Unsupported(r) => format!(
            "not supported by bicraft's DAX evaluator: {}",
            r.replace("is not evaluated by the preview", "is not supported")
                .replace(
                    "is not a value the preview evaluates",
                    "is not a value bicraft evaluates"
                )
        ),
        Fail::Miss(Miss::Unavailable(r)) => format!("{DATA_UNAVAILABLE}: {r}"),
        Fail::Miss(Miss::Error(r)) => r,
    }
}

/// A data error when `.pbi/cache.abf` was not read says so.
fn noted(mut t: String, blocked: bool) -> String {
    if blocked && t.starts_with(DATA_UNAVAILABLE) {
        t.push_str(" (.pbi/cache.abf was not read: allow_cache_abf is false)");
    }
    t
}

/// What to do when a query finds no data in a file whose tables were never loaded.
const REFRESH_FIRST: &str = "the file holds no loaded data yet: refresh it first (model.refresh, or \
                             `bicraft-cli refresh PATH`), then run the query again";

/// A data error of a file that keeps its data beside its model and has none yet advises a
/// refresh.
fn advised(s: &Session, t: String) -> String {
    let empty = match &s.source {
        Some(Source::Package { package, .. }) => package.get(bicraft_pbix::DATA_MODEL).is_none(),
        Some(Source::Project { .. }) => data_source(s, true) == "partitions",
        _ => false,
    };
    // (a DirectQuery table is read from its source: a refresh loads nothing into it)
    let direct = s.model.as_ref().is_some_and(|m| {
        m.tables
            .iter()
            .filter(|x| crate::storage_mode::is_direct_query(m, x))
            .any(|x| t.contains(&format!("'{}'", x.name)))
    });
    if empty && !direct && t.contains(DATA_UNAVAILABLE) {
        format!("{t}; {REFRESH_FIRST}")
    } else {
        t
    }
}

/// Whether `results` hold nothing (no row, or blanks only) and every import table of the file's
/// stored data is empty.
fn never_loaded(model: &SemanticModel, st: &State, results: &[Value]) -> bool {
    let blank = |r: &Value| match r {
        Value::Object(o) => o.values().all(Value::is_null),
        Value::Array(a) => a.iter().all(Value::is_null),
        _ => false,
    };
    let nothing = results.iter().all(|r| {
        r.get("rows")
            .and_then(Value::as_array)
            .is_some_and(|rows| rows.iter().all(blank))
    });
    let Some(Ok(store)) = st.store.as_ref().filter(|_| nothing) else {
        return false;
    };
    let mut rows = model
        .tables
        .iter()
        .filter(|t| {
            t.partitions
                .iter()
                .any(|p| p.source_type.eq_ignore_ascii_case("m"))
        })
        .filter_map(|t| store.row_count(&t.name))
        .peekable();
    rows.peek().is_some() && rows.all(|n| n == 0)
}

/// Where the query's data comes from (for the result).
fn data_source(s: &Session, allow_abf: bool) -> &'static str {
    match &s.source {
        Some(Source::Package { package, .. }) if package.get(bicraft_pbix::DATA_MODEL).is_some() => {
            "DataModel"
        }
        Some(Source::Project { .. }) if crate::refresh::active_snapshot(s).is_some() => "bicraft-data",
        Some(Source::Project { .. }) if allow_abf && cache_abf(s).is_some() => "cache.abf",
        _ => "partitions",
    }
}

/// [`sort_cmp`] for an `ORDER BY` key that is a model column (`stored`): texts in the column's own
/// sort ([`TextOrder::compare`]), as Desktop 2.161.732.0 ordered `VALUES(Words[Word])`.
fn order_cmp(lang: TextOrder, stored: bool, a: &V, b: &V) -> Ordering {
    match (a, b) {
        (V::Text(x), V::Text(y)) if stored => lang.compare(x, y),
        _ => sort_cmp(lang, a, b),
    }
}

/// `YYYY-MM-DDTHH:MM:SS[.fff]` of a serial date.
fn iso_date(x: f64) -> Value {
    if !x.is_finite() || x.abs() > 3_000_000.0 {
        return json!(x);
    }
    let day = x.floor();
    let ms = ((x - day) * 86_400_000.0).round() as i64;
    let (day, ms) = if ms >= 86_400_000 {
        (day as i64 + 1, 0)
    } else {
        (day as i64, ms)
    };
    let (y, m, d) = ymd(day);
    let (h, mi, s, f) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    let mut out = format!("{y:04}-{m:02}-{d:02}T{h:02}:{mi:02}:{s:02}");
    if f != 0 {
        out.push_str(&format!(".{f:03}"));
    }
    Value::String(out)
}

fn num_json(x: f64, int: bool) -> Value {
    if !x.is_finite() {
        return Value::String(
            if x.is_nan() {
                "NaN"
            } else if x > 0.0 {
                "Infinity"
            } else {
                "-Infinity"
            }
            .into(),
        );
    }
    if int && x.fract() == 0.0 && x.abs() < 9.0e15 {
        return json!(x as i64);
    }
    json!(x)
}

fn cell_json(v: &V, ty: &str) -> Value {
    match v {
        V::Blank => Value::Null,
        V::Num(x) => num_json(*x, ty == "int64"),
        V::Whole(n) => json!(n),
        V::Cur(n) => num_json(currency::to_f64(*n), false),
        V::Date(x) => iso_date(*x),
        V::Text(t) => Value::String(t.clone()),
        V::Bool(b) => Value::Bool(*b),
    }
}

fn type_of_values(rows: &[Vec<V>], i: usize) -> &'static str {
    let mut ty: Option<&'static str> = None;
    for r in rows {
        let t = match r.get(i) {
            None | Some(V::Blank) => continue,
            Some(V::Num(_)) => "double",
            Some(V::Whole(_)) => "int64",
            Some(V::Cur(_)) => "decimal",
            Some(V::Date(_)) => "dateTime",
            Some(V::Text(_)) => "string",
            Some(V::Bool(_)) => "boolean",
        };
        ty = Some(match ty {
            None => t,
            Some(prev) if prev == t => t,
            Some("int64" | "decimal" | "double") if matches!(t, "int64" | "decimal" | "double") => "double",
            _ => "variant",
        });
    }
    ty.unwrap_or("unknown")
}

/// The model with the query's measures added (replacing model measures of the same name): the
/// session's model itself, not a copy, when the query defines none.
fn query_model<'m>(
    model: &'m SemanticModel,
    text: &str,
    defines: &[Define],
) -> Result<Cow<'m, SemanticModel>, String> {
    if !defines
        .iter()
        .any(|d| matches!(d, Define::Measure { .. } | Define::Function { .. }))
    {
        return Ok(Cow::Borrowed(model));
    }
    let mut m = model.clone();
    for d in defines {
        match d {
            Define::Measure {
                table,
                name,
                expr_span,
                ..
            } => {
                let body = text
                    .get(expr_span.start..expr_span.end)
                    .ok_or_else(|| format!("MEASURE {table}[{name}]: bad expression span"))?;
                // The model's own definition, as a Define quick query writes it: nothing to
                // replace (model measures that use it see the same expression either way).
                let same = model
                    .tables
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case(table))
                    .is_some_and(|t| {
                        t.measures
                            .iter()
                            .any(|x| x.name.eq_ignore_ascii_case(name) && x.expression.trim() == body.trim())
                    });
                if same {
                    continue;
                }
                // A query measure replaces a model measure for the query's own references only:
                // model measures keep using the model's (Desktop 2.158). Refused when one does.
                let needle = format!("[{}]", name.replace(']', "]]")).to_lowercase();
                let user = model.tables.iter().flat_map(|t| &t.measures).find(|x| {
                    !x.name.eq_ignore_ascii_case(name) && x.expression.to_lowercase().contains(&needle)
                });
                if let Some(user) = user {
                    return Err(format!(
                        "not supported by bicraft's DAX evaluator: MEASURE {table}[{name}] redefines a \
                         model measure that model measure [{}] uses (it would keep the model's \
                         definition); give the query measure another name",
                        user.name
                    ));
                }
                for t in &mut m.tables {
                    t.measures.retain(|x| !x.name.eq_ignore_ascii_case(name));
                }
                let Some(t) = m.tables.iter_mut().find(|t| t.name.eq_ignore_ascii_case(table)) else {
                    return Err(format!(
                        "MEASURE {table}[{name}]: no table '{table}' in the model"
                    ));
                };
                t.measures.push(Measure {
                    name: name.clone(),
                    expression: body.to_string(),
                    ..Default::default()
                });
            }
            Define::Function {
                name,
                name_span,
                span,
                ..
            } => {
                // `FUNCTION Name = ( params ) => body`: the text after `=` is the definition, as
                // a model function stores it; the query's replaces the model's of that name
                let after = text.get(name_span.end..span.end).unwrap_or_default();
                let def = after.trim_start().strip_prefix('=').unwrap_or(after).trim();
                let f = json!({"name": name, "expression": def});
                match m.extra.get_mut("functions") {
                    Some(Value::Array(a)) => {
                        a.retain(|x| {
                            !x.get("name")
                                .and_then(Value::as_str)
                                .is_some_and(|n| n.eq_ignore_ascii_case(name))
                        });
                        a.push(f);
                    }
                    _ => {
                        m.extra.insert("functions".into(), Value::Array(vec![f]));
                    }
                }
            }
            _ => {}
        }
    }
    Ok(Cow::Owned(m))
}

/// The query text with the calls of user-defined functions expanded in every definition, `EVALUATE`
/// and `ORDER BY` expression ([`bicraft_dax::udf::inline_calls`]); `None` when it calls none.
fn expand_query(
    text: &str,
    q: &bicraft_dax::ast::Query,
    qm: &SemanticModel,
) -> Result<Option<String>, String> {
    if bicraft_dax::udf::model_function_names(qm).is_empty() {
        return Ok(None);
    }
    let mut spans: Vec<bicraft_dax::Span> = Vec::new();
    for d in &q.defines {
        match d {
            Define::Measure { expr_span, .. }
            | Define::Column { expr_span, .. }
            | Define::Var { expr_span, .. }
            | Define::Table { expr_span, .. } => spans.push(*expr_span),
            Define::Function { .. } => {}
        }
    }
    for st in &q.statements {
        spans.push(st.expr_span);
        spans.extend(st.order_by.iter().map(|k| k.expr.span()));
    }
    spans.sort_by_key(|s| s.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    let mut changed = false;
    for s in spans {
        if s.start < at {
            continue;
        }
        let Some(slice) = text.get(s.start..s.end) else {
            continue;
        };
        if let Some(x) = bicraft_dax::udf::inline_calls(slice, qm)
            .map_err(|e| format!("not supported by bicraft's DAX evaluator: {e}"))?
        {
            out.push_str(text.get(at..s.start).unwrap_or_default());
            out.push_str(&x);
            at = s.end;
            changed = true;
        }
    }
    if !changed {
        return Ok(None);
    }
    out.push_str(text.get(at..).unwrap_or_default());
    Ok(Some(out))
}

/// Runs a query; see the module docs.
pub(crate) fn dax_evaluate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "query",
            "max_rows",
            "timeout_ms",
            "allow_cache_abf",
            "as_of",
            "utc_offset_minutes",
            "detail",
        ],
    )?;
    let text = str_param(p, "query")?;
    // stopped by a `dax.cancel` made after this point
    let _running = crate::dax_queries::Running::start(s);
    if text.len() > MAX_QUERY_BYTES {
        return Err(format!("the query is longer than {MAX_QUERY_BYTES} bytes"));
    }
    let max_rows = uint_param(p, "max_rows", DEFAULT_MAX_ROWS, MAX_ROWS)?;
    let max_rows = usize::try_from(max_rows).unwrap_or(usize::MAX);
    let timeout_ms = match s.server_config().and_then(crate::ServerConfig::dax_timeout_cap) {
        // a server's cap: over it is refused, never shortened in silence
        Some(cap) => {
            let asked = uint_param(p, "timeout_ms", DEFAULT_TIMEOUT_MS.min(cap), MAX_TIMEOUT_MS)?;
            if asked > cap {
                return Err(format!(
                    "`timeout_ms` {asked} is over this server's cap of {cap} ms (bicraft-cli serve \
                     --max-dax-timeout); ask for {cap} or less"
                ));
            }
            asked
        }
        None => uint_param(p, "timeout_ms", DEFAULT_TIMEOUT_MS, MAX_TIMEOUT_MS)?,
    };
    let allow_abf = opt_bool(p, "allow_cache_abf")?.unwrap_or(true);
    let detail = opt_bool(p, "detail")?.unwrap_or(false);
    let as_of = opt_str(p, "as_of")?
        .map(super::super::filters::parse_as_of)
        .transpose()?;
    let s: &Session = s;
    // `utc_offset_minutes`: local time minus UTC, what separates NOW() from UTCNOW()
    let given = match p.get("utc_offset_minutes") {
        None | Some(Value::Null) => None,
        Some(v) => match v.as_i64() {
            Some(m) if (-1080..=1080).contains(&m) => Some(m as f64 / 1440.0),
            _ => return Err("`utc_offset_minutes` must be an integer from -1080 to 1080".into()),
        },
    };
    use super::super::filters;
    let (now, utc_offset) = match given {
        // the system clock is UTC: local time is UTC plus the offset
        Some(off) => (
            as_of
                .or_else(|| s.as_of_now())
                .unwrap_or_else(|| filters::now_utc() + off),
            off,
        ),
        // without an offset, the process's local clock (the machine's time zone in the desktop
        // app and the CLI, UTC or `--local-offset` in `bicraft-cli serve`)
        None => match as_of {
            Some(t) => (t, filters::offset_days_at(t)),
            None => (filters::clock(s), filters::utc_offset(s)),
        },
    };
    let Some(model) = s.model.as_ref() else {
        return Err(match &s.model_error {
            Some(e) => format!("the open file's model cannot be read: {e}"),
            None => "no model is open (file.open first)".into(),
        });
    };
    // validated and parsed in one pass (the tree is the one `parse_query` returns)
    let (v, parsed) = bicraft_dax::validate_query_parsed(
        text,
        &Context {
            model: Some(model),
            table: None,
        },
    );
    let errors: Vec<String> = v
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| format!("{}:{}: {} [{}]", d.line, d.column, d.message, d.code))
        .collect();
    if !v.valid || !errors.is_empty() {
        return Err(format!("the query is not valid: {}", errors.join("; ")));
    }
    let q = parsed.ok_or_else(|| "the query does not parse".to_string())?;
    let qm = query_model(model, text, &q.defines)?;
    // calls of user-defined functions (the model's and the query's) expanded in place
    let owned;
    let (text, q, qm) = match expand_query(text, &q, &qm)? {
        None => (text, q, qm),
        Some(t) => {
            owned = t;
            let (q2, diags) = bicraft_dax::parse_query(&owned);
            let q2 = q2
                .filter(|_| diags.iter().all(|d| d.severity != Severity::Error))
                .ok_or("internal: the query with its user-defined functions expanded does not parse")?;
            let qm2 = query_model(model, &owned, &q2.defines)?;
            (owned.as_str(), q2, qm2)
        }
    };
    super::query_tables::check_hidden(&q, &qm, text)?;

    let started = Instant::now();
    let timeout = Duration::from_millis(timeout_ms);
    #[cfg(test)]
    let timeout = if NO_TIME_BUDGET.with(Cell::get) {
        Duration::from_secs(365 * 86_400)
    } else {
        timeout
    };
    let limits = PreviewLimits {
        rows_per_visual: max_rows,
        top_rows: false,
        offset: 0,
        reduce: false,
        table_rows: MAX_TABLE_ROWS,
        fallback_rows: MAX_TABLE_ROWS,
        budget: timeout,
        now,
        utc_offset,
    };
    let blocked = !allow_abf && matches!(s.source, Some(Source::Project { .. }));
    // the private state below has no row filters: never under View as or a server's model roles
    if blocked && s.security_now().is_some() {
        return Err(
            "allow_cache_abf: false cannot be combined with View as or the server's model roles".into(),
        );
    }
    let mut private;
    let mut guard;
    let st: &mut State = if blocked {
        private = State {
            store: Some(Err(
                "reading .pbi/cache.abf is disabled (allow_cache_abf: false)".to_string()
            )),
            ..State::default()
        };
        &mut private
    } else {
        // the main state, or a fork when another evaluation holds it (`preview_fork.rs`)
        guard = s.preview.acquire(s);
        &mut guard
    };
    #[cfg(test)]
    super::super::test_gate::pass(text);
    // the DirectQuery tables this query reads from their sources (its `direct_query` entry)
    st.dq_used.clear();
    // the query detail (`preview_eval_trace.rs`): the column store's requests, recorded
    st.trace = detail.then(super::trace::Trace::new);
    let mut ctx = super::super::Ctx {
        s,
        st,
        model: &qm,
        limits: &limits,
    };
    let failures = bicraft_scan::lazy::load_failures();
    let mut eng = Engine::new(&mut ctx);
    eng.max_time = timeout;
    eng.max_work = MAX_WORK;
    eng.max_candidates = MAX_CANDIDATES;
    // ALLSELECTED restores the shadow filter context of the innermost iterator or
    // SUMMARIZECOLUMNS; tracking it costs a filter per iteration, so only when it is used.
    // (what the measures say is kept by the session for its own model)
    eng.shadow = text.to_ascii_uppercase().contains("ALLSELECTED") || eng.measure_facts().allselected;

    let run = run_query(&mut eng, &q, text, timeout_ms, blocked, max_rows);
    drop(eng);
    // the detail is taken whatever happened: it never outlives the query
    let trace = ctx.st.trace.take();
    let elapsed = started.elapsed();
    let results = run.map_err(|e| advised(s, e))?;
    let unloaded = never_loaded(model, ctx.st, &results);
    // codes that could not be unpacked under the memory limit: no answer from them (lot 5)
    if let Some(e) = ctx.st.memory.unpack_refused.take() {
        return Err(e);
    }
    // a column segment read on demand failed meanwhile: no answer from it (lot 3)
    if bicraft_scan::lazy::load_failures() != failures {
        ctx.st.storage = None;
        return Err(super::super::SEGMENT_READ_FAILED.into());
    }
    // built by hand: `json!` would copy the results (it serializes its values)
    let mut o = Map::with_capacity(3);
    o.insert("results".into(), Value::Array(results));
    o.insert("data_source".into(), json!(data_source(s, allow_abf)));
    o.insert(
        "elapsed_ms".into(),
        json!(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)),
    );
    if unloaded {
        o.insert("warnings".into(), json!([REFRESH_FIRST]));
    }
    if let Some(tr) = &trace {
        o.insert("detail".into(), tr.to_json(Some(elapsed)));
    }
    let used = std::mem::take(&mut ctx.st.dq_used);
    let mut out = Value::Object(o);
    super::super::dq::note(s, model, &mut out, &used, &std::collections::HashMap::new());
    Ok(out)
}

/// The query's definitions (`text`: its text), then each `EVALUATE`: their results.
fn run_query(
    eng: &mut Engine<'_, '_>,
    q: &bicraft_dax::ast::Query,
    text: &str,
    timeout_ms: u64,
    blocked: bool,
    max_rows: usize,
) -> Result<Vec<Value>, String> {
    let fc = FCtx::default();
    let mut env = Env::new();
    for d in &q.defines {
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        let bound = match d {
            Define::Var { name, expr, .. } => {
                // a `FILTER` too: used as a filter, it can be read from codes without its table
                let lazy = eng.store.is_some()
                    && matches!(expr, Expr::Call { name, .. }
                        if name.eq_ignore_ascii_case("SUMMARIZECOLUMNS") || name.eq_ignore_ascii_case("FILTER"));
                let b = if lazy {
                    // evaluated on first use: a `TOPN` over it builds only the rows it keeps
                    Ok(Bind::L(std::rc::Rc::new(super::topn::Lazy {
                        expr: expr.clone(),
                        env: env.clone(),
                        cell: std::cell::OnceCell::new(),
                        fact: None,
                    })))
                } else if eng.is_table_expr(expr, &env) {
                    eng.table(expr, &scope).map(Bind::T)
                } else {
                    eng.scalar_bind(expr, &scope)
                };
                Some((name, b))
            }
            Define::Table {
                name, expr, shape, ..
            } => {
                let t = match shape {
                    None => eng.table(expr, &scope),
                    Some(shape) => shaped_table(eng, name, expr, shape, &q.defines, text, &scope),
                };
                t.and_then(|t| eng.add_query_table(name, &t))
                    .map_err(|f| format!("TABLE {name}: {}", noted(fail_text(f, timeout_ms), blocked)))?;
                eng.heed_measure_names(name, q, text);
                None
            }
            // evaluated with its table
            Define::Column { table, .. } if shaped(&q.defines, table) => None,
            Define::Column {
                table, name, expr, ..
            } => {
                define_column(eng, table, name, expr, &env).map_err(|f| {
                    format!(
                        "COLUMN {table}[{name}]: {}",
                        noted(fail_text(f, timeout_ms), blocked)
                    )
                })?;
                eng.heed_measure_names(table, q, text);
                None
            }
            Define::Measure { .. } | Define::Function { .. } => None,
        };
        if let Some((name, b)) = bound {
            let b = b.map_err(|f| {
                let t = noted(fail_text(f, timeout_ms), blocked);
                format!("{} {name}: {t}", d.kind().to_uppercase())
            })?;
            // its columns, for the type of an iterator over it (`SUMX(t, [i])`), or its
            // expression's type, for an expression reading it (`[x] + 1`)
            let (cols, ty) = match (&b, d) {
                (Bind::T(t), _) => (Some(eng.tab_cols(t)), None),
                (Bind::L(l), _) => (eng.static_cols(&l.expr, 0), None),
                (Bind::S(_) | Bind::C(_), Define::Var { expr, .. }) => (None, eng.static_type(expr, 0)),
                (Bind::S(_) | Bind::C(_), _) => (None, None),
            };
            eng.type_tables.push((name.to_string(), cols, ty));
            env.push((name.to_lowercase(), b));
        }
    }

    let mut results = Vec::with_capacity(q.statements.len());
    let mut cells = 0usize;
    let many = q.statements.len() > 1;
    for (k, stmt) in q.statements.iter().enumerate() {
        let r = evaluate_statement(eng, stmt, &env, max_rows, &mut cells).map_err(|f| {
            let t = noted(fail_text(f, timeout_ms), blocked);
            if many {
                format!("EVALUATE {}: {t}", k.saturating_add(1))
            } else {
                t
            }
        })?;
        results.push(r);
    }
    Ok(results)
}

/// Whether `table` is a query table with a visual shape.
fn shaped(defines: &[Define], table: &str) -> bool {
    defines
        .iter()
        .any(|d| matches!(d, Define::Table { name, shape: Some(_), .. } if name.eq_ignore_ascii_case(table)))
}

/// A query `TABLE … WITH VISUAL SHAPE`: its calculations (the `COLUMN`s `defines` gives it), then
/// its expression's columns, then the one `DENSIFY` names, as the engine returns them (Desktop
/// 2.160.1233.0, `tests/visual_calculations`).
fn shaped_table(
    eng: &mut Engine<'_, '_>,
    table: &str,
    expr: &Expr,
    shape: &VisualShape,
    defines: &[Define],
    text: &str,
    scope: &Scope<'_>,
) -> Result<Tab, Fail> {
    use super::super::viscalc::shape;
    let t = eng.table(expr, scope)?;
    let rows = eng.tab_values(&t)?;
    // new columns, without the lineage of those they come from
    let base: Vec<TCol> = eng
        .tab_cols(&t)
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let ty = c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)));
            TCol::named(eng.tcol_name(c), ty.or_else(|| type_held(&rows, i)))
        })
        .collect();
    let names: Vec<String> = base.iter().map(|c| eng.tcol_name(c)).collect();
    let mut calcs = Vec::new();
    let mut exprs = Vec::new();
    for d in defines {
        let Define::Column {
            table: of,
            name,
            expr,
            expr_span,
            ..
        } = d
        else {
            continue;
        };
        if of.eq_ignore_ascii_case(table) {
            calcs.push(shape::Column {
                name: name.clone(),
                expression: text
                    .get(expr_span.start..expr_span.end)
                    .unwrap_or_default()
                    .to_string(),
            });
            exprs.push(expr);
        }
    }
    // the calculations' types, each after those it reads
    let mut known: Vec<TCol> = base.clone();
    known.extend(
        shape
            .densify
            .iter()
            .map(|c| TCol::named(c.name.clone(), Some(DataType::Boolean))),
    );
    let mut types: Vec<Option<DataType>> = vec![None; calcs.len()];
    let refs: Vec<(String, Vec<String>)> = calcs
        .iter()
        .map(|c| {
            let all: Vec<&str> = calcs.iter().map(|x| x.name.as_str()).collect();
            let found = bicraft_dax::visual_calc::check(&c.expression, &all, &c.name);
            (c.name.clone(), found.refs)
        })
        .collect();
    let order = match bicraft_dax::visual_calc::order(&refs) {
        Ok(o) => o,
        Err(why) => return super::dax_error(why),
    };
    for k in order {
        let (Some(c), Some(e)) = (calcs.get(k), exprs.get(k)) else {
            continue;
        };
        let ty = eng.calculation_type(e, &known).map_err(|f| match f {
            Fail::Unsupported(why) => Fail::Unsupported(format!("COLUMN [{}]: {why}", c.name)),
            other => other,
        })?;
        if let Some(slot) = types.get_mut(k) {
            *slot = ty;
        }
        known.push(TCol::named(c.name.clone(), ty));
    }

    let width = names.len().saturating_add(calcs.len()).saturating_add(1);
    let n = rows.len();
    let _charge = eng.charge_bytes(
        &move || format!("the visual matrix of {n} rows"),
        n.saturating_mul(super::mem::row_bytes(width)),
    )?;
    let whole = |c: &TCol| c.ty.map(|t| matches!(t, DataType::Int64 | DataType::Boolean));
    let out = shape::evaluate_shape(
        &names,
        base.iter().map(whole).collect(),
        rows.to_vec(),
        shape,
        &calcs,
        eng.lang,
        eng.text_keys(),
    )?;
    eng.tick(out.rows.len().saturating_mul(width))?;

    let mut cols: Vec<TCol> = calcs
        .iter()
        .zip(&types)
        .map(|(c, ty)| TCol::named(c.name.clone(), *ty))
        .collect();
    cols.extend(base);
    if let Some(c) = &shape.densify {
        cols.push(TCol::named(c.name.clone(), Some(DataType::Boolean)));
    }
    let mut values: Vec<_> = out.values.into_iter().map(Vec::into_iter).collect();
    let mut all = Vec::with_capacity(out.rows.len());
    for (i, r) in out.rows.into_iter().enumerate() {
        let mut row = Vec::with_capacity(cols.len());
        for (v, ty) in values.iter_mut().zip(&types) {
            row.push(typed(v.next().unwrap_or(V::Blank), *ty)?);
        }
        row.extend(r);
        if shape.densify.is_some() {
            row.push(V::Bool(i >= out.own));
        }
        all.push(row);
    }
    Ok(Tab::Tuples {
        cols: Arc::new(cols),
        rows: all.into(),
        levels: None,
    })
}

/// The type the values of column `i` share, when they share one.
fn type_held(rows: &[Vec<V>], i: usize) -> Option<DataType> {
    match type_of_values(rows, i) {
        "dateTime" => Some(DataType::DateTime),
        "decimal" => Some(DataType::Decimal),
        "double" => Some(DataType::Double),
        "string" => Some(DataType::String),
        "boolean" => Some(DataType::Boolean),
        _ => None,
    }
}

/// A number the visual calculations give, as the calculation's type stores it.
fn typed(v: V, ty: Option<DataType>) -> Result<V, Fail> {
    Ok(match (v, ty) {
        (V::Num(x), Some(DataType::DateTime)) => V::Date(x),
        (V::Num(x), Some(DataType::Decimal)) => match currency::from_f64(x) {
            Some(n) => V::Cur(n),
            None => return super::dax_error("a Currency value out of its range"),
        },
        (v, _) => v,
    })
}

/// Adds the query column `table[name]` to the engine and computes it row by row.
fn define_column(
    eng: &mut Engine<'_, '_>,
    table: &str,
    name: &str,
    expr: &Expr,
    env: &Env,
) -> Result<(), Fail> {
    let Some(t) = eng.table_id(table) else {
        return super::unsupported(format!("unknown table '{table}'"));
    };
    if eng.col_id(table, name).is_some() {
        return super::dax_error(format!("the table already has a column named [{name}]"));
    }
    let n = eng.rows(t)?;
    if let Some(s) = &mut eng.store {
        s.private = true;
    }
    let ci = eng.cols.len();
    eng.cols.push(ColInfo {
        table: t,
        name: name.to_string(),
        date: false,
        row_number: false,
        data: None,
        index: None,
        nums: None,
        ranks: None,
        dates: None,
    });
    if let Some(info) = eng.tabs.get_mut(t) {
        info.cols.push(ci);
    }
    Arc::make_mut(&mut eng.col_ix).insert((table.to_lowercase(), name.to_lowercase()), ci);
    let fc = FCtx::default();
    let mut values = Vec::with_capacity(n);
    for row in 0..n {
        let Ok(row) = u32::try_from(row) else {
            return super::unsupported("a table with too many rows");
        };
        eng.tick(1)?;
        let rc = [RowB::Row { table: t, row }];
        let scope = Scope {
            fc: &fc,
            rc: &rc,
            env,
            depth: 0,
            mdepth: 0,
        };
        values.push(eng.scalar(expr, &scope)?.to_cell());
    }
    whole::one_kind(&mut values);
    let date = values.iter().any(|v| matches!(v, CellValue::DateTime(_)))
        && values
            .iter()
            .all(|v| matches!(v, CellValue::DateTime(_) | CellValue::Null));
    // The type the expression has (as the engine infers it), else the values'.
    let ty = eng.static_type(expr, 0).or_else(|| {
        let mut ty = None;
        for v in &values {
            let t = match v {
                CellValue::Null => continue,
                CellValue::Int(_) => DataType::Int64,
                CellValue::Real(_) => DataType::Double,
                CellValue::Decimal(_) => DataType::Decimal,
                CellValue::DateTime(_) => DataType::DateTime,
                CellValue::Text(_) => DataType::String,
                CellValue::Bool(_) => DataType::Boolean,
            };
            match ty {
                None => ty = Some(t),
                Some(p) if p == t => {}
                Some(_) => return None,
            }
        }
        ty
    });
    if let Some(t) = ty {
        eng.col_types.insert(ci, t);
    }
    let data = ColData::from_stored(values).map_err(Fail::Miss)?;
    if let Some(info) = eng.cols.get_mut(ci) {
        info.data = Some(Arc::new(data));
        info.date = date;
    }
    Ok(())
}

/// The result name of a column: `Table[Column]` for a column of a model table or of a query's own,
/// `[Name]` otherwise.
fn result_name(eng: &Engine<'_, '_>, c: &TCol) -> String {
    match (&c.name, c.lin.and_then(|l| eng.cols.get(l))) {
        (None, Some(info)) => {
            let t = eng.tabs.get(info.table).map_or("", |t| t.name.as_str());
            format!("{t}[{}]", info.name)
        }
        _ => format!("[{}]", eng.tcol_name(c)),
    }
}

fn type_name(t: DataType) -> &'static str {
    t.as_tmsl().unwrap_or("unknown")
}

/// The result column an `ORDER BY` key reads, when evaluating the key in the row context of a
/// result row would just return that row's value: the same lookups as [`Engine::scalar`] for a
/// column reference over a row of tuples, in its order (an added column `[name]`; a model column
/// `T[c]` that no measure shadows, at its first place in the row). `None` evaluates the key.
fn result_column_key(eng: &mut Engine<'_, '_>, tab: &Tab, key: &Expr) -> Option<usize> {
    let Tab::Tuples { cols, .. } = tab else {
        return None;
    };
    let Expr::Column {
        table,
        name,
        variation: None,
        ..
    } = key
    else {
        return None;
    };
    match table {
        None => {
            // `ext_value`: the first column of that name, when it is not a model column
            let i = cols
                .iter()
                .position(|c| eng.tcol_name(c).eq_ignore_ascii_case(name))?;
            cols.get(i).filter(|c| c.lin.is_none()).map(|_| i)
        }
        Some(t) => {
            if eng.measure_def(Some(t), name).is_some() {
                return None;
            }
            let c = eng.col_id(t, name)?;
            cols.iter().position(|x| x.lin == Some(c))
        }
    }
}

/// Under a memory cap, an `EVALUATE SUMMARIZECOLUMNS(...) ORDER BY ...` whose keys are its group-by
/// columns or items, cut by `max_rows`: the selection of `TOPN(max_rows, ..., keys)` (only the kept
/// groups' rows are built; ties with the last kept row come too, and the caller takes `max_rows`
/// of them in order), with the number of rows of the whole grouping. `None`: another shape, or a
/// column whose type would be read from the rows left out.
fn streamed(
    eng: &mut Engine<'_, '_>,
    stmt: &EvaluateStatement,
    scope: &Scope<'_>,
    max_rows: usize,
) -> Result<Option<(Tab, usize)>, Fail> {
    if !eng.mem.on() || stmt.order_by.is_empty() || !stmt.start_at.is_empty() {
        return Ok(None);
    }
    let keys: Vec<(&Expr, bool)> = stmt.order_by.iter().map(|k| (&k.expr, k.descending)).collect();
    let Some((t, n)) = eng.top_n_grouping(max_rows as f64, &stmt.expr, &keys, scope, true)? else {
        return Ok(None);
    };
    let declared = eng.tab_cols(&t).iter().all(|c| {
        c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)))
            .is_some_and(|t| t != DataType::Unknown)
    });
    Ok(declared.then_some((t, n)))
}

fn evaluate_statement(
    eng: &mut Engine<'_, '_>,
    stmt: &EvaluateStatement,
    env: &Env,
    max_rows: usize,
    cells: &mut usize,
) -> Result<Value, Fail> {
    let fc = FCtx::default();
    let scope = Scope {
        fc: &fc,
        rc: &[],
        env,
        depth: 0,
        mdepth: 0,
    };
    // under a memory cap, a grouping cut by `max_rows` is selected without building every row
    let (tab, total) = match streamed(eng, stmt, &scope, max_rows)? {
        Some((t, n)) => (t, Some(n)),
        None => (eng.table(&stmt.expr, &scope)?, None),
    };
    let cols = eng.tab_cols(&tab);
    let rows = eng.tab_values(&tab)?;
    let nr = rows.len();
    let _order_charge = eng.charge_bytes(
        &move || format!("the order of the answer's {nr} rows"),
        nr.saturating_mul(std::mem::size_of::<usize>()),
    )?;
    let mut order: Vec<usize> = (0..rows.len()).collect();

    // ORDER BY: each key evaluated in the row context of the result row. A key that names a
    // column of the result (a grouped column `T[c]`, or an added column `[name]`) is read in
    // place, as the evaluator would read it from the row, instead of copying every row.
    // (rows a streamed selection returns are in order already)
    if total.is_none() && (!stmt.order_by.is_empty() || !stmt.start_at.is_empty()) {
        let src: Vec<Option<usize>> = stmt
            .order_by
            .iter()
            .map(|k| result_column_key(eng, &tab, &k.expr))
            .collect();
        let evaluated = src.iter().filter(|s| s.is_none()).count();
        let mut keys: Vec<Vec<V>> = Vec::new();
        let mut _keys_charge = super::mem::Charge::default();
        if evaluated > 0 || stmt.order_by.is_empty() {
            _keys_charge = eng.charge_bytes(
                &move || format!("the ORDER BY keys of {nr} rows"),
                nr.saturating_mul(super::mem::row_bytes(evaluated)),
            )?;
            keys.reserve(rows.len());
            for i in 0..tab.len() {
                let mut rc = Vec::new();
                push_row(&tab, i, &mut rc);
                let inner = Scope { rc: &rc, ..scope };
                let mut k = Vec::with_capacity(evaluated);
                for (key, s) in stmt.order_by.iter().zip(&src) {
                    if s.is_none() {
                        k.push(eng.scalar(&key.expr, &inner)?);
                    }
                }
                keys.push(k);
            }
        }
        // a key that is a model column sorts its texts in the column's own order
        let lins: Vec<bool> = eng.tab_cols(&tab).iter().map(|c| c.lin.is_some()).collect();
        let mut stored: Vec<bool> = Vec::with_capacity(src.len());
        for (key, s) in stmt.order_by.iter().zip(&src) {
            stored.push(match s {
                Some(j) => lins.get(*j).copied().unwrap_or(false),
                None => eng.col_ref(&key.expr).is_some(),
            });
        }
        let stored_at = |k: usize| stored.get(k).copied().unwrap_or(false);
        // slot of each key: a result column, or its place among the evaluated keys
        let mut slots: Vec<(bool, usize, Option<usize>)> = Vec::with_capacity(src.len());
        let mut e = 0usize;
        for (key, s) in stmt.order_by.iter().zip(&src) {
            slots.push((key.descending, e, *s));
            if s.is_none() {
                e = e.saturating_add(1);
            }
        }
        let blank = V::Blank;
        let key_of = |i: usize, k: usize| -> &V {
            match slots.get(k) {
                Some((_, _, Some(j))) => rows.get(i).and_then(|r| r.get(*j)).unwrap_or(&blank),
                Some((_, e, None)) => keys.get(i).and_then(|r| r.get(*e)).unwrap_or(&blank),
                None => &blank,
            }
        };
        let desc_cmp = |k: usize, o: Ordering| -> Ordering {
            if slots.get(k).is_some_and(|s| s.0) {
                o.reverse()
            } else {
                o
            }
        };
        let rows_known = |i: usize| i < rows.len() && (keys.is_empty() || i < keys.len());
        let directions: Vec<(bool, bool)> = slots
            .iter()
            .enumerate()
            .map(|(k, s)| (s.0, stored_at(k)))
            .collect();
        super::tables::sort_rows(eng.lang, &mut order, &directions, &key_of);
        // START AT: the first row whose keys are not before the given values.
        if !stmt.start_at.is_empty() {
            if stmt.start_at.len() > stmt.order_by.len() {
                return super::dax_error("START AT has more values than ORDER BY has keys");
            }
            let mut start = Vec::with_capacity(stmt.start_at.len());
            for e in &stmt.start_at {
                if let Expr::Name { name, .. } = e
                    && name.starts_with('@')
                {
                    return super::unsupported(format!("query parameter {name} in START AT"));
                }
                start.push(eng.scalar(e, &scope)?);
            }
            let first = order
                .iter()
                .position(|i| {
                    if !rows_known(*i) {
                        return true;
                    }
                    for (k, s) in start.iter().enumerate() {
                        let o = desc_cmp(k, order_cmp(eng.lang, stored_at(k), key_of(*i, k), s));
                        if o != Ordering::Equal {
                            return o != Ordering::Less;
                        }
                    }
                    true
                })
                .unwrap_or(order.len());
            order.drain(..first);
        }
    }

    // column names and types
    let mut names: Vec<String> = Vec::with_capacity(cols.len());
    let mut types: Vec<&'static str> = Vec::with_capacity(cols.len());
    for (i, c) in cols.iter().enumerate() {
        let mut name = result_name(eng, c);
        let base = name.clone();
        let mut n = 2usize;
        while names.contains(&name) {
            name = format!("{base} ({n})");
            n = n.saturating_add(1);
        }
        names.push(name);
        let declared = c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)));
        types.push(match declared {
            Some(t) if t != DataType::Unknown => type_name(t),
            _ => type_of_values(&rows, i),
        });
    }

    let row_count = total.unwrap_or(order.len());
    let take = order.len().min(max_rows);
    *cells = cells.saturating_add(take.saturating_mul(cols.len().max(1)));
    if *cells > MAX_CELLS {
        return super::unsupported(format!(
            "the results hold more than {MAX_CELLS} cells (lower max_rows)"
        ));
    }
    // the answer's rows, reserved before they are built (kept until the end of the query)
    if eng.mem.on() {
        let per_row = 64usize.saturating_add(names.iter().map(|n| n.len().saturating_add(80)).sum::<usize>());
        let text: usize = order
            .iter()
            .take(take)
            .filter_map(|i| rows.get(*i))
            .flatten()
            .map(super::mem::text_bytes)
            .sum();
        let c = eng.charge_bytes(
            &move || format!("the answer's {take} rows (lower max_rows)"),
            take.saturating_mul(per_row).saturating_add(text),
        )?;
        eng.mem.keep(c);
    }
    let mut out = Vec::with_capacity(take);
    for i in order.iter().take(take) {
        let Some(r) = rows.get(*i) else { continue };
        let mut o = Map::with_capacity(names.len());
        for (j, name) in names.iter().enumerate() {
            let ty = types.get(j).copied().unwrap_or("unknown");
            o.insert(name.clone(), r.get(j).map_or(Value::Null, |v| cell_json(v, ty)));
        }
        out.push(Value::Object(o));
    }
    let columns: Vec<Value> = names
        .iter()
        .zip(&types)
        .map(|(n, t)| json!({"name": n, "type": t}))
        .collect();
    // built by hand: `json!` would copy the rows (it serializes its values)
    let mut o = Map::with_capacity(4);
    o.insert("columns".into(), Value::Array(columns));
    o.insert("rows".into(), Value::Array(out));
    o.insert("row_count".into(), json!(row_count));
    o.insert("truncated".into(), Value::Bool(take < row_count));
    Ok(Value::Object(o))
}
