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
//! A query that aggregates the detail table of user-defined aggregations is read from the
//! aggregation tables when they answer all of it (`preview_user_aggs.rs`); the result says so in
//! `aggregations`.
//!
//! `detail: true` adds the query detail (`detail`, `preview_eval_trace.rs`): the time in the
//! column store's requests and in the rest of the evaluation, and each request with its table,
//! columns, filters, rows and whether a cache answered it.

use std::borrow::Cow;
use std::cmp::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_dax::ast::{Define, EvaluateStatement, Expr, OrderKey, Query, VisualShape};
use bicraft_dax::{Context, Severity};
use bicraft_locale::collation::TextOrder;
use bicraft_model::{DataType, Measure, SemanticModel};
use bicraft_vertipaq::CellValue;
use serde_json::{Map, Value, json};

use super::super::store::{ColData, Miss};
use super::super::user_aggs::Asked;
use super::super::{Fail, PreviewLimits, State, cache_abf, whole};
use super::answer::{Answer, Rows};
use super::batch::Answered;
use super::tables::sort_cmp;
use super::{
    Bind, ColInfo, Engine, Env, FCtx, RowB, Scope, TCol, Tab, TabId, V, currency, lineage_at, push_row,
};
use crate::params::{allow, opt_bool, opt_str, str_param};
use crate::{Session, Source};

/// How the refusal of a query that is not valid for the model starts.
pub(crate) const NOT_VALID: &str = "the query is not valid";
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

#[cfg(test)]
thread_local! {
    /// Tests: the most combinations of a query that are listed at once on this thread (instead of [`MAX_CANDIDATES`]).
    pub(super) static LISTED_AT_ONCE: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}
/// Largest table read (rows): codes and row numbers are 32-bit.
const MAX_TABLE_ROWS: usize = 2_000_000_000;
/// Most cells kept across all the results of one query.
const MAX_CELLS: usize = 20_000_000;
/// Longest query text.
const MAX_QUERY_BYTES: usize = 1 << 20;
/// How every error caused by data that cannot be read starts (`project.test` skips on it).
pub(crate) const DATA_UNAVAILABLE: &str = "data not available";

/// How the error of a query past its budget starts.
pub(super) const OVER_BUDGET: &str = "the query needs more than its budget";

#[cfg(test)]
thread_local! {
    /// Correctness tests on this thread evaluate without a wall-clock budget (only the
    /// deterministic row-visit cap), so a busy machine cannot fail them.
    static NO_TIME_BUDGET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
use std::cell::Cell;

/// The time an evaluation on this thread may take: `budget`, or no limit ([`without_time_budget`]).
#[cfg(test)]
pub(super) fn time_budget(budget: Duration) -> Duration {
    if NO_TIME_BUDGET.with(Cell::get) {
        Duration::from_secs(365 * 86_400)
    } else {
        budget
    }
}

/// Runs `f` with no time budget for what it evaluates on this thread, queries and visuals: the count
/// of rows visited is their only limit.
#[cfg(test)]
pub(crate) fn without_time_budget<R>(f: impl FnOnce() -> R) -> R {
    let before = NO_TIME_BUDGET.with(|c| c.replace(true));
    let r = f();
    NO_TIME_BUDGET.with(|c| c.set(before));
    r
}

#[cfg(test)]
thread_local! {
    /// The rows a query of this thread may visit, when fewer than [`MAX_WORK`].
    static WORK_BUDGET: std::cell::Cell<u64> = const { std::cell::Cell::new(MAX_WORK) };
}

/// Runs `f`, whose queries on this thread visit `most` rows at most.
#[cfg(test)]
pub(crate) fn with_work_budget<R>(most: u64, f: impl FnOnce() -> R) -> R {
    let before = WORK_BUDGET.with(|c| c.replace(most.min(MAX_WORK)));
    let r = f();
    WORK_BUDGET.with(|c| c.set(before));
    r
}

/// The rows a query may visit ([`MAX_WORK`], fewer in some tests).
fn work_budget() -> u64 {
    #[cfg(test)]
    {
        WORK_BUDGET.with(std::cell::Cell::get)
    }
    #[cfg(not(test))]
    {
        MAX_WORK
    }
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
            let at = r
                .strip_prefix("measure [")
                .and_then(|x| x.split_once("]: "))
                .map(|(m, _)| format!("; it ran out in measure [{m}]"))
                .unwrap_or_default();
            format!("{OVER_BUDGET} (timeout_ms {timeout_ms}, or the cap of {MAX_WORK} row visits){at}")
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
        Fail::Dax(e) => e.why,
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

/// Whether every import table of the file's stored data is empty.
fn never_loaded(model: &SemanticModel, st: &State) -> bool {
    let Some(Ok(store)) = st.store.as_ref() else {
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

fn type_of_values(rows: &[Vec<V>], i: usize) -> &'static str {
    let mut ty: Option<&'static str> = None;
    for r in rows {
        let t = match r.get(i) {
            None | Some(V::Blank) => continue,
            Some(V::Num(_)) => "double",
            Some(V::Whole(_)) => "int64",
            Some(V::Cur(_) | V::Large(_)) => "decimal",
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

/// The model with the query's measures added (replacing those of the model for the query's own references): the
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
    // A measure the query defines replaces the model's of that name for what the query says only: the model's own
    // expressions keep reading the model's (recorded with Desktop 2.158, `tests/dax_queries`).
    let models = |table: &str, name: &str| {
        let t = model.tables.iter().find(|t| t.name.eq_ignore_ascii_case(table));
        t.and_then(|t| t.measures.iter().find(|x| x.name.eq_ignore_ascii_case(name)))
    };
    let measures: Vec<(&str, &str, &str)> = defines
        .iter()
        .filter_map(|d| match d {
            Define::Measure {
                table,
                name,
                expr_span,
                ..
            } => Some((table, name, expr_span)),
            _ => None,
        })
        .map(|(table, name, at)| {
            let body = text
                .get(at.start..at.end)
                .ok_or_else(|| format!("MEASURE {table}[{name}]: bad expression span"))?;
            Ok((table.as_str(), name.as_str(), body))
        })
        .collect::<Result<_, String>>()?;
    // (a table of the query alone is the home of its measures: empty here, the query's hides it once it is defined)
    for d in defines {
        if let Define::Table { name, .. } = d
            && m.table(name).is_none()
            && measures.iter().any(|(t, ..)| t.eq_ignore_ascii_case(name))
        {
            m.tables.push(bicraft_model::Table {
                name: name.clone(),
                ..Default::default()
            });
        }
    }
    // Where each is the model's own definition, as a Define quick query writes it, there is nothing to replace. Beside one
    // that is not, the query's reads the query's.
    let same = |(table, name, body): &(&str, &str, &str)| {
        models(table, name).is_some_and(|x| x.expression.trim() == body.trim())
    };
    if !measures.iter().all(same) {
        let names: Vec<&str> = measures.iter().map(|(_, name, _)| *name).collect();
        crate::dax_rename::keep_models_own(&mut m, &names);
        for given in &measures {
            let (table, name, body) = *given;
            let Some(t) = m.tables.iter_mut().find(|t| t.name.eq_ignore_ascii_case(table)) else {
                return Err(format!(
                    "MEASURE {table}[{name}]: no table '{table}' in the model"
                ));
            };
            let kept = models(table, name).filter(|_| same(given));
            t.measures.push(Measure {
                name: name.to_string(),
                expression: body.to_string(),
                ..kept.cloned().unwrap_or_default()
            });
        }
    }
    for d in defines {
        if let Define::Function {
            name,
            name_span,
            span,
            ..
        } = d
        {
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
    }
    Ok(Cow::Owned(m))
}

/// What follows the name of a query's variable that a function's body would read for a table.
const RENAMED: &str = "__own";

/// The expressions that a query holds.
fn written(q: &bicraft_dax::ast::Query) -> Vec<Expr> {
    let defined = q.defines.iter().map(|d| match d {
        Define::Measure { expr, .. }
        | Define::Column { expr, .. }
        | Define::Var { expr, .. }
        | Define::Table { expr, .. }
        | Define::Function { body: expr, .. } => expr.clone(),
    });
    let asked = q.statements.iter().flat_map(|s| {
        let keys = s.order_by.iter().map(|k| k.expr.clone());
        std::iter::once(s.expr.clone()).chain(keys)
    });
    defined.chain(asked).collect()
}

fn var_name(d: &Define) -> Option<&str> {
    match d {
        Define::Var { name, .. } => Some(name),
        _ => None,
    }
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
    let vars: Vec<&str> = q.defines.iter().filter_map(var_name).collect();
    // a variable that a function would take for the table its body names has another name
    let hidden = bicraft_dax::udf::hidden_from_functions(&vars, qm);
    // each expression and the variable it defines: in its own definition that name is the table still
    let mut spans: Vec<(bicraft_dax::Span, Option<&str>)> = Vec::new();
    let mut names: Vec<bicraft_dax::Span> = Vec::new();
    for d in &q.defines {
        match d {
            Define::Measure { expr_span, .. }
            | Define::Column { expr_span, .. }
            | Define::Table { expr_span, .. } => spans.push((*expr_span, None)),
            Define::Var {
                name,
                name_span,
                expr_span,
                ..
            } => {
                if hidden.contains(&name.as_str()) {
                    names.push(*name_span);
                }
                spans.push((*expr_span, Some(name)));
            }
            Define::Function { .. } => {}
        }
    }
    for st in &q.statements {
        spans.push((st.expr_span, None));
        spans.extend(st.order_by.iter().map(|k| (k.expr.span(), None)));
    }
    spans.extend(names.iter().map(|s| (*s, None)));
    spans.sort_by_key(|(s, _)| s.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0usize;
    let mut changed = false;
    for (s, own) in spans {
        if s.start < at {
            continue;
        }
        let Some(slice) = text.get(s.start..s.end) else {
            continue;
        };
        let others: Vec<&str> = hidden.iter().copied().filter(|n| Some(*n) != own).collect();
        let renamed = match names.contains(&s) {
            true => Some(format!("{slice}{RENAMED}")),
            false if others.is_empty() => None,
            false => bicraft_dax::udf::rename_free(slice, &others, RENAMED),
        };
        let inlined = bicraft_dax::udf::inline_calls(renamed.as_deref().unwrap_or(slice), qm)
            .map_err(|e| format!("not supported by bicraft's DAX evaluator: {e}"))?;
        if let Some(x) = inlined.or(renamed) {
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

/// The query `text` says, valid for `model`; or its diagnostics.
fn checked(text: &str, model: &SemanticModel) -> Result<bicraft_dax::ast::Query, String> {
    let ctx = Context {
        model: Some(model),
        table: None,
    };
    let (v, parsed) = bicraft_dax::validate_query_parsed(text, &ctx);
    let errors: Vec<String> = v
        .diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .map(|d| format!("{}:{}: {} [{}]", d.line, d.column, d.message, d.code))
        .collect();
    if !v.valid || !errors.is_empty() {
        return Err(format!("{NOT_VALID}: {}", errors.join("; ")));
    }
    parsed.ok_or_else(|| "the query does not parse".to_string())
}

/// Runs a query; see the module docs. What fails when read from aggregation tables is read from
/// the detail table, unless its time is spent.
pub(crate) fn dax_evaluate(s: &Session, p: &Value) -> Result<Value, String> {
    answer(s, p, false).map(|a| a.into_parts().0)
}

/// [`dax_evaluate`], the rows of its results given as JSON text apart.
pub(crate) fn dax_evaluate_text(s: &Session, p: &Value) -> Result<Answer, String> {
    answer(s, p, true)
}

fn answer(s: &Session, p: &Value, as_text: bool) -> Result<Answer, String> {
    #[cfg(test)]
    if std::env::var_os("BICRAFT_SLOWER").is_some() && !super::batch::on() {
        super::batch::slower(s, p);
    }
    #[cfg(test)]
    if std::env::var_os("BICRAFT_BESIDE").is_some() && !super::batch::on() {
        let r = evaluated(s, p, false).map(|a| a.into_parts().0);
        super::batch::beside(s, p, &r);
    }
    evaluated(s, p, as_text)
}

fn evaluated(s: &Session, p: &Value, as_text: bool) -> Result<Answer, String> {
    let mut hit = false;
    // (whoever left is told that, not what their leaving stopped)
    let stopped = |e| match s.is_cancelled() {
        true => crate::CANCELLED.to_string(),
        false => e,
    };
    match evaluate(s, p, as_text, None, &mut hit).map_err(stopped) {
        Err(e) if hit && e != crate::CANCELLED && !e.contains(OVER_BUDGET) => {
            evaluate(s, p, as_text, Some(&e), &mut hit)
                .map_err(|d| if d.contains(DATA_UNAVAILABLE) { e } else { d })
        }
        r => r,
    }
}

/// [`answer`], from the detail tables when aggregation tables `failed`; `hit` tells whether
/// aggregation tables answer the query.
fn evaluate(
    s: &Session,
    p: &Value,
    as_text: bool,
    failed: Option<&str>,
    hit: &mut bool,
) -> Result<Answer, String> {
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
            Some(t) => (t, filters::offset_days_of_local(t)),
            None => (filters::clock(s), filters::utc_offset(s)),
        },
    };
    let Some(model) = s.model.as_ref() else {
        return Err(match &s.model_error {
            Some(e) => format!("the open file's model cannot be read: {e}"),
            None => "no model is open (run file.open or model.new first)".into(),
        });
    };
    let began = Instant::now();
    let timeout = Duration::from_millis(timeout_ms);
    #[cfg(test)]
    let timeout = time_budget(timeout);
    // validated and parsed in one pass (the tree is the one `parse_query` returns), once for a text while
    // the model stays as it is; under a server's model roles, each time against the names they let the
    // caller know
    let named = s.named_model();
    let known = match &named {
        None => s.preview.plans.get(s, text),
        Some(_) => None,
    };
    let q = match known {
        Some(q) => q,
        None => {
            let until = began.checked_add(timeout);
            let until = [until, bicraft_env::deadline::until()]
                .into_iter()
                .flatten()
                .min();
            let within = bicraft_env::deadline::set(until);
            let q = checked(text, named.as_ref().unwrap_or(model));
            let late = bicraft_env::deadline::passed();
            drop(within);
            if late {
                return Err(match s.is_cancelled() {
                    true => crate::CANCELLED.to_string(),
                    false => fail_text(Fail::Unsupported(super::TIME_CAP.into()), timeout_ms),
                });
            }
            let mut q = q?;
            bicraft_dax::put_definitions_in_order(&mut q, model);
            let q = Arc::new(q);
            if named.is_none() {
                s.preview.plans.keep(s, text, &q);
            }
            q
        }
    };
    let qm = query_model(model, text, &q.defines)?;
    // calls of user-defined functions (the model's and the query's) expanded in place
    let owned;
    let (text, q, qm) = match expand_query(text, &q, &qm)? {
        None => (text, q, qm),
        Some(t) => {
            owned = t;
            let (q2, diags) = bicraft_dax::parse_query(&owned);
            let mut q2 = q2
                .filter(|_| diags.iter().all(|d| d.severity != Severity::Error))
                .ok_or("internal: the query with its user-defined functions expanded does not parse")?;
            bicraft_dax::put_definitions_in_order(&mut q2, model);
            let qm2 = query_model(model, &owned, &q2.defines)?;
            (owned.as_str(), Arc::new(q2), qm2)
        }
    };
    let told = |table: &str| named.as_ref().is_none_or(|m| m.table(table).is_some());
    super::query_tables::check_hidden(&q, &qm, text, told)?;

    let started = Instant::now();
    let timeout = timeout.saturating_sub(began.elapsed());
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
        // (those of the last refresh are read all the same)
        private.newest = private.newest_of(s);
        &mut private
    } else {
        // the main state, or a fork when another evaluation holds it (`preview_fork.rs`)
        let at = super::super::moment::At {
            now,
            utc_offset,
            set: as_of.is_some() || s.as_of_now().is_some(),
        };
        guard = s.preview.acquire_at(s, at);
        &mut guard
    };
    #[cfg(test)]
    super::super::test_gate::pass(text);
    // read from the aggregation tables when they answer all of it, on a state of its own
    // (`preview_user_aggs.rs`)
    let asked = match failed {
        None => super::super::user_aggs::for_query(st, &qm, text, &q),
        Some(e) => {
            let why = format!("{}: {e}", super::super::user_aggs::FAILED);
            let note = json!({"hit": false, "tables": [], "values": [], "reasons": [why]});
            Some(Asked::Miss(note))
        }
    };
    *hit = matches!(asked, Some(Asked::Hit(_)));
    // (what is computed of the model's own tables does not follow the measures the query defines)
    let defines = matches!(qm, Cow::Owned(_));
    let (text, q, qm, aggregated, names) = match asked {
        None => (Cow::Borrowed(text), q, qm, None, Vec::new()),
        Some(Asked::Miss(note)) => (Cow::Borrowed(text), q, qm, Some(note), Vec::new()),
        Some(Asked::Hit(h)) => {
            let (text, q) = match h.text {
                None => (Cow::Borrowed(text), q),
                Some(t) => {
                    let (q2, diags) = bicraft_dax::parse_query(&t);
                    let mut q2 = q2
                        .filter(|_| diags.iter().all(|d| d.severity != Severity::Error))
                        .ok_or("internal: the query over its aggregation table does not parse")?;
                    bicraft_dax::put_definitions_in_order(&mut q2, model);
                    (Cow::Owned(t), Arc::new(q2))
                }
            };
            (text, q, Cow::Owned(h.model), Some(h.note), h.names)
        }
    };
    let text = text.as_ref();
    let mut apart;
    let st: &mut State = if *hit {
        apart = super::super::dq::isolated(st);
        apart.dq_model = Some(Arc::new(qm.clone().into_owned()));
        apart.dq_measures = defines;
        &mut apart
    } else {
        st
    };
    let how = Evaluated {
        limits: &limits,
        timeout,
        timeout_ms,
        started,
        detail,
        blocked,
        allow_abf,
        max_rows,
        as_text,
        types: &[],
    };
    // over a live fact, the groups a visual of the same fields would ask (`preview_dq_query.rs`)
    if aggregated.is_none() && !blocked && !detail {
        let mut rows = Vec::new();
        let mut ask = |st: &mut State, asked: &super::super::dq::Rewritten<'_>| {
            let over = st.dq_model.clone()?;
            let types = types_of(s, st, asked, &limits);
            let how = Evaluated { types: &types, ..how };
            let text = asked.text;
            let (Some(q), wrong) = bicraft_dax::parse_query(text) else {
                return None;
            };
            if wrong.iter().any(|d| d.severity == Severity::Error) {
                return None;
            }
            st.dq_measures = true;
            let told = over_tables(s, st, (model, &over), (&q, text), (None, &[]), &how).ok()?;
            rows = told.rows;
            Some(told.value)
        };
        let of = (q.as_ref(), text);
        if let Some(value) = super::super::dq::query_from_groups(s, st, &qm, of, &limits, &mut ask) {
            return Ok(Answer { value, rows });
        }
    }
    over_tables(s, st, (model, &qm), (&q, text), (aggregated, &names), &how)
}

/// How a query is evaluated, and what its caller wants told.
struct Evaluated<'a> {
    limits: &'a PreviewLimits,
    timeout: Duration,
    timeout_ms: u64,
    started: Instant,
    detail: bool,
    blocked: bool,
    allow_abf: bool,
    max_rows: usize,
    as_text: bool,
    /// The types of columns known otherwise than by their values, by name.
    types: &'a [(String, DataType)],
}

/// The types of the values of `asked`, by the names of their columns.
fn types_of(
    s: &Session,
    st: &mut State,
    asked: &super::super::dq::Rewritten<'_>,
    limits: &PreviewLimits,
) -> Vec<(String, DataType)> {
    let mut ctx = super::super::Ctx {
        s,
        st,
        model: asked.model,
        limits,
    };
    let mut eng = Engine::new(&mut ctx);
    let mut out = Vec::new();
    for (name, measure) in &asked.values {
        let ty = eng.measure_def(None, measure).and_then(|m| eng.measure_type(&m));
        out.extend(ty.map(|ty| (format!("[{name}]"), ty)));
    }
    out
}

/// The answer to `q`, written `text`, over the rows `st` has of the tables of `qm`, the model `model` with what the query
/// defines; with the note of the aggregation tables it is read from, and the columns to name as it does.
fn over_tables(
    s: &Session,
    st: &mut State,
    (model, qm): (&SemanticModel, &SemanticModel),
    (q, text): (&Query, &str),
    (aggregated, names): (Option<Value>, &[(String, String)]),
    how: &Evaluated<'_>,
) -> Result<Answer, String> {
    let Evaluated {
        limits,
        timeout,
        timeout_ms,
        started,
        detail,
        blocked,
        allow_abf,
        max_rows,
        as_text,
        types,
    } = *how;
    // the DirectQuery tables this query reads from their sources (its `direct_query` entry)
    st.dq_used.clear();
    // the query detail (`preview_eval_trace.rs`): the column store's requests, recorded
    st.trace = detail.then(super::trace::Trace::new);
    let mut ctx = super::super::Ctx {
        s,
        st,
        model: qm,
        limits,
    };
    let shown = Shown {
        max_rows,
        as_text,
        names,
        types,
    };
    let mut turn: Option<bicraft_mem::Turn> = None;
    bicraft_mem::met_others();
    let (run, trace, elapsed, unread, settling) = loop {
        let failures = ctx.st.failures();
        ctx.st.settle_later();
        let settling = super::super::store::Settling::begin();
        let mut eng = Engine::new(&mut ctx);
        eng.max_time = if turn.is_some() {
            timeout.saturating_sub(started.elapsed())
        } else {
            timeout
        };
        eng.max_work = work_budget();
        eng.max_candidates = MAX_CANDIDATES;
        #[cfg(test)]
        if let Some(most) = LISTED_AT_ONCE.with(std::cell::Cell::get) {
            eng.max_candidates = most;
        }
        // ALLSELECTED restores the shadow filter context of the innermost iterator or
        // SUMMARIZECOLUMNS; tracking it costs a filter per iteration, so only when it is used.
        // (what the measures say is kept by the session for its own model)
        eng.shadow = super::window::goes_back(text, || written(q)) || eng.measure_facts().allselected;
        bicraft_env::timings::mark("query: read");
        let listed = eng.shown_alone(q, text);
        eng.ready_together(text, &[], &listed);
        bicraft_env::timings::mark("query: columns ready");
        let named = eng.query_with_variables(q);
        let q = named.as_ref().unwrap_or(q);
        let run = run_query(&mut eng, q, text, timeout_ms, blocked, &shown);
        drop(eng);
        // the detail is taken whatever happened: it never outlives the query
        let trace = ctx.st.trace.take();
        let elapsed = started.elapsed();
        // codes or values that could not be held under the memory limit (lot 5), a part of a column
        // read on demand that could not be read meanwhile (lot 3): no answer from them
        let unread = ctx.st.unread(failures);
        // (refused because others held the memory: asked again in its turn)
        let refused = unread.as_ref().or(run.as_ref().err());
        if turn.is_none() && refused.is_some_and(|why| super::super::wants_room(why)) {
            turn = ctx.st.served_first(s, started.checked_add(timeout));
            if turn.is_some() {
                ctx.st.trace = detail.then(super::trace::Trace::new);
                continue;
            }
        }
        break (run, trace, elapsed, unread, settling);
    };
    drop((settling, turn));
    // the file the columns are from was read whole and is right, or nothing is said of them
    ctx.st.settled()?;
    let Results {
        values,
        texts,
        nothing,
        past,
    } = run.map_err(|e| crate::dax_rename::without_models_mark(&advised(s, e)).into_owned())?;
    let unloaded = nothing && never_loaded(model, ctx.st);
    if let Some(e) = unread {
        return Err(e);
    }
    ctx.st.note_facts(s);
    // built by hand: `json!` would copy the results (it serializes its values)
    let mut o = Map::with_capacity(3);
    o.insert("results".into(), Value::Array(values));
    o.insert("data_source".into(), json!(data_source(s, allow_abf)));
    // (how long it took would size, for a reader held to a server's model roles, the rows it does
    // not see: the first query reads them all to find its own)
    let timed = crate::call_scope::served_now().is_none();
    if timed {
        o.insert(
            "elapsed_ms".into(),
            json!(u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)),
        );
    }
    let mut warnings = currency::past_warnings(past.iter().map(String::as_str));
    if unloaded {
        warnings.push(REFRESH_FIRST.to_string());
    }
    if !warnings.is_empty() {
        o.insert("warnings".into(), json!(warnings));
    }
    if let Some(tr) = &trace {
        let mut detail = tr.to_json(Some(elapsed));
        if !timed {
            super::trace::untimed(&mut detail);
        }
        o.insert("detail".into(), detail);
    }
    if let Some(n) = aggregated {
        if let Some(d) = o.get_mut("detail").and_then(Value::as_object_mut) {
            d.insert("aggregations".into(), n.clone());
        }
        o.insert("aggregations".into(), n);
    }
    let used = std::mem::take(&mut ctx.st.dq_used);
    let mut value = Value::Object(o);
    let roles = ctx.st.security.as_deref();
    super::super::dq::note(
        s,
        model,
        &mut value,
        &used,
        &std::collections::HashMap::new(),
        roles,
    );
    crate::newest_rows::say(s, &mut value, &|| text.to_string());
    Ok(Answer { value, rows: texts })
}

/// How the caller wants the results.
struct Shown<'a> {
    max_rows: usize,
    /// Their rows as JSON text ([`Answer`]).
    as_text: bool,
    /// Columns to name as the query does ([`super::super::user_aggs::QueryHit`]).
    names: &'a [(String, String)],
    /// [`Evaluated::types`].
    types: &'a [(String, DataType)],
}

/// The results of a query's `EVALUATE` statements.
struct Results {
    values: Vec<Value>,
    /// The text of their rows, when it was asked.
    texts: Vec<Vec<u8>>,
    /// They hold no value: no row, or blanks only.
    nothing: bool,
    /// Their columns that hold an amount past what a Currency holds.
    past: Vec<String>,
}

/// The query's definitions (`text`: its text), then each `EVALUATE`.
fn run_query(
    eng: &mut Engine<'_, '_>,
    q: &bicraft_dax::ast::Query,
    text: &str,
    timeout_ms: u64,
    blocked: bool,
    shown: &Shown<'_>,
) -> Result<Results, String> {
    let fc = FCtx::default();
    let mut env = Env::new();
    eng.most_rows = Some(shown.max_rows);
    // the whole query by blocks, where that is asked for and it can be (`preview_eval_batch.rs`)
    let blocks =
        eng.by_blocks(q, text)
            .map_err(|(of, f)| match (of, noted(fail_text(f, timeout_ms), blocked)) {
                (Some(name), t) => format!("{name}: {t}"),
                (None, t) => t,
            })?;
    let defines = if blocks.is_some() {
        &[][..]
    } else {
        q.defines.as_slice()
    };
    let mut blocks = blocks.map(Vec::into_iter);
    for d in defines {
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: 0,
            mdepth: 0,
        };
        // (a table that waits is read again by the filter that asks for it)
        let mut filled = None;
        let bound = match d {
            Define::Var { name, expr, .. } => {
                let waits = eng.store.is_some() && super::topn::waits(expr);
                filled = (!waits)
                    .then(|| eng.listed_in_a_filter(name, expr, &scope))
                    .flatten();
                let b = if waits {
                    Ok(Bind::L(std::rc::Rc::new(super::topn::Lazy {
                        expr: expr.clone(),
                        env: env.clone(),
                        cell: std::cell::OnceCell::new(),
                        fact: None,
                        rels: Vec::new(),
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
                (Bind::D(_), _) => (None, Some(DataType::Double)),
                (Bind::S(_) | Bind::C(_), _) => (None, None),
            };
            eng.define_type(name.to_string(), cols, ty);
            env.extend(filled);
            env.push((name.to_lowercase(), b));
        }
    }

    let mut out = Results {
        values: Vec::with_capacity(q.statements.len()),
        texts: Vec::new(),
        nothing: true,
        past: Vec::new(),
    };
    let mut cells = 0usize;
    let many = q.statements.len() > 1;
    for (k, stmt) in q.statements.iter().enumerate() {
        let made = blocks.as_mut().and_then(Iterator::next);
        evaluate_statement(eng, stmt, made, &env, shown, &mut cells, &mut out).map_err(|f| {
            let t = noted(fail_text(f, timeout_ms), blocked);
            if many {
                format!("EVALUATE {}: {t}", k.saturating_add(1))
            } else {
                t
            }
        })?;
    }
    Ok(out)
}

/// Whether `table` is a query table with a visual shape.
pub(super) fn shaped(defines: &[Define], table: &str) -> bool {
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
    let t = eng.table(expr, scope)?;
    shape_over(eng, table, &t, shape, defines, text)
}

/// [`shaped_table`] over the rows `t` of its expression.
pub(super) fn shape_over(
    eng: &mut Engine<'_, '_>,
    table: &str,
    t: &Tab,
    shape: &VisualShape,
    defines: &[Define],
    text: &str,
) -> Result<Tab, Fail> {
    use super::super::viscalc::shape;
    let rows = eng.tab_values(t)?;
    // new columns, without the lineage of those they come from
    let base: Vec<TCol> = eng
        .tab_cols(t)
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let ty = c.ty.or_else(|| c.lin.and_then(|l| eng.col_type(l)));
            TCol::named(eng.tcol_name(c), ty.or_else(|| type_held(&rows, i)))
        })
        .collect();
    let named: Vec<(String, Option<DataType>)> = base.iter().map(|c| (eng.tcol_name(c), c.ty)).collect();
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
        let ty = eng.type_with(e, known.clone(), 0);
        if let Some(slot) = types.get_mut(k) {
            *slot = ty;
        }
        known.push(TCol::named(c.name.clone(), ty));
    }

    let width = named.len().saturating_add(calcs.len()).saturating_add(1);
    let n = rows.len();
    let _charge = eng.charge_bytes(
        &move || format!("the visual matrix of {n} rows"),
        n.saturating_mul(super::mem::row_bytes(width)),
    )?;
    let (lang, keys) = (eng.lang, eng.text_keys());
    let out = shape::evaluate_shape(&named, rows.to_vec(), shape, &calcs, lang, keys, eng)?;
    eng.tick(out.rows.len().saturating_mul(width))?;

    // a sum of dates is a number
    for (ty, column) in types.iter_mut().zip(&out.values) {
        let numbers = column.iter().any(|v| matches!(v, V::Num(_) | V::Whole(_)));
        if *ty == Some(DataType::DateTime) && numbers {
            *ty = Some(DataType::Double);
        }
    }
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

/// A number the visual calculations give, as the calculation's type stores it (one of a calculation of
/// dates stays a number: no date is that far, [`shape::evaluate_shape`] made dates of the others).
fn typed(v: V, ty: Option<DataType>) -> Result<V, Fail> {
    Ok(match (v, ty) {
        (V::Num(x), Some(DataType::Decimal)) => match currency::from_f64(x) {
            Some(n) => V::Cur(n),
            None => return super::dax_error("a Currency value out of its range"),
        },
        (v, _) => v,
    })
}

/// The column `table[name]` of a query, added to the engine without its values.
pub(super) struct Opened {
    pub(super) table: TabId,
    col: super::ColId,
    /// The expression, the table's own columns named.
    pub(super) expr: Expr,
}

/// Adds the query column `table[name]` to the engine; its values come with [`close_column`].
pub(super) fn open_column(
    eng: &mut Engine<'_, '_>,
    table: &str,
    name: &str,
    expr: &Expr,
) -> Result<Opened, Fail> {
    let Some(t) = eng.table_id(table) else {
        return super::unsupported(format!("unknown table '{table}'"));
    };
    // (that of a column the roles hide is taken too, as in Power BI Desktop 2.161.851.0, 2026-12-29: another
    // column under its name would answer in its place)
    if eng.col_id(table, name).is_some() {
        return super::dax_error(format!("the table already has a column named [{name}]"));
    }
    let mut expr = expr.clone();
    bicraft_dax::name_home_table(&mut expr, table);
    if let Some(s) = &mut eng.store {
        s.private = true;
        s.beside = false;
    }
    let ci = eng.cols.len();
    eng.cols.push(ColInfo {
        table: t,
        name: name.to_string(),
        date: false,
        row_number: false,
        hidden_key: None,
        data: None,
        index: None,
        nums: None,
        ranks: None,
        dates: None,
        date_codes: None,
    });
    if let Some(info) = eng.tabs.get_mut(t) {
        info.cols.push(ci);
    }
    Arc::make_mut(&mut eng.col_ix).insert((table.to_lowercase(), name.to_lowercase()), ci);
    Ok(Opened {
        table: t,
        col: ci,
        expr,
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
    let made = open_column(eng, table, name, expr)?;
    let t = made.table;
    let n = eng.rows(t)?;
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
        values.push(eng.scalar(&made.expr, &scope)?.stored()?);
    }
    close_column(eng, &made, values, None)
}

/// Gives the column `of` the different texts `texts`, which the rows of the codes `codes` hold.
pub(super) fn close_texts(
    eng: &mut Engine<'_, '_>,
    of: &Opened,
    codes: Vec<u32>,
    texts: crate::preview::store::Values,
) {
    let ty = eng.static_type(&of.expr, 0).unwrap_or(DataType::String);
    eng.col_types.insert(of.col, ty);
    eng.measure_types.clear();
    eng.var_types.clear();
    if let Some(info) = eng.cols.get_mut(of.col) {
        info.data = Some(Arc::new(ColData::of_codes(codes, texts)));
        info.date = false;
    }
}

/// Gives the column `of` its values, one a row; `rows`: the code of each row and the place of each code's value among
/// them, when they are the different ones, in the order the rows meet them.
pub(super) fn close_column(
    eng: &mut Engine<'_, '_>,
    of: &Opened,
    mut values: Vec<CellValue>,
    rows: Option<(Arc<Vec<u32>>, &[u32])>,
) -> Result<(), Fail> {
    let ci = of.col;
    let typed = eng.static_type(&of.expr, 0);
    whole::one_kind_as(&mut values, typed);
    let date = values.iter().any(|v| matches!(v, CellValue::DateTime(_)))
        && values
            .iter()
            .all(|v| matches!(v, CellValue::DateTime(_) | CellValue::Null));
    // The type the expression has (as the engine infers it), else the values'.
    let ty = typed.or_else(|| {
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
        eng.measure_types.clear();
        eng.var_types.clear();
    }
    // (two spellings of a text are one value, as in a column of the model)
    let values = crate::datasrc::stored_values(eng.model, false, &values);
    let data = match rows {
        None => ColData::from_stored(values),
        Some((codes, place)) => ColData::from_met(values, codes, place),
    };
    let data = data.map_err(Fail::Miss)?;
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

/// Whether the values of `START AT` are asked for: there are as many as keys at most, and none is a parameter.
pub(super) fn startable(order: &[OrderKey], start: &[Expr]) -> bool {
    let parameter = |e: &Expr| matches!(e, Expr::Name { name, quoted: false, .. } if name.starts_with('@'));
    start.len() <= order.len() && !start.iter().any(parameter)
}

/// The result column an `ORDER BY` key reads, when evaluating the key in the row context of a
/// result row would just return that row's value: the same lookups as [`Engine::scalar`] for a
/// column reference over a row of tuples, in its order (an added column `[name]`; a model column
/// `T[c]` that no measure shadows, at its first place in the row). `None` evaluates the key.
pub(super) fn result_column_key(eng: &mut Engine<'_, '_>, cols: &[TCol], key: &Expr) -> Option<usize> {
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
            lineage_at(cols, c)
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

/// Adds the result of one `EVALUATE` to `out`; `made`: its table, when it is made already; `cells`: how many
/// the results hold so far.
fn evaluate_statement(
    eng: &mut Engine<'_, '_>,
    stmt: &EvaluateStatement,
    made: Option<Result<Answered, Fail>>,
    env: &Env,
    shown: &Shown<'_>,
    cells: &mut usize,
    out: &mut Results,
) -> Result<(), Fail> {
    let max_rows = shown.max_rows;
    let fc = FCtx::default();
    let scope = Scope {
        fc: &fc,
        rc: &[],
        env,
        depth: 0,
        mdepth: 0,
    };
    eng.alone = eng.one_cell([&stmt.expr]);
    // under a memory cap, a grouping cut by `max_rows` is selected without building every row
    let (tab, total, by) = match made.transpose()? {
        Some(a) => (a.tab, a.all, Some((a.keys, a.start))),
        None => match streamed(eng, stmt, &scope, max_rows)? {
            Some((t, n)) => (t, Some(n), None),
            None => (eng.table(&stmt.expr, &scope)?, None, None),
        },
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
    if (total.is_none() || by.is_some()) && (!stmt.order_by.is_empty() || !stmt.start_at.is_empty()) {
        let src: Vec<Option<usize>> = stmt
            .order_by
            .iter()
            .map(|k| match &tab {
                Tab::Tuples { cols, .. } => result_column_key(eng, cols, &k.expr),
                Tab::Rows { .. } => None,
            })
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
                if let Some((by, _)) = &by {
                    let own = by.iter().filter_map(|k| k.get(i));
                    let own = own.map(|v| v.clone().map_err(|e| Fail::clone(&e)));
                    keys.push(own.collect::<Result<_, _>>()?);
                    continue;
                }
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
            for (i, e) in stmt.start_at.iter().enumerate() {
                if let Expr::Name {
                    name, quoted: false, ..
                } = e
                    && name.starts_with('@')
                {
                    return super::unsupported(format!("query parameter {name} in START AT"));
                }
                start.push(match by.as_ref().and_then(|(_, start)| start.get(i)) {
                    Some(v) => v.clone().map_err(|e| Fail::clone(&e))?,
                    None => eng.scalar(e, &scope)?,
                });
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
    // the names given, and the next number of each that several columns have
    let mut given: std::collections::HashMap<String, usize> =
        std::collections::HashMap::with_capacity(cols.len());
    for (i, c) in cols.iter().enumerate() {
        eng.tick_scan(rows.len())?;
        let mut name = super::super::user_aggs::named_as_asked(result_name(eng, c), shown.names);
        if let Some(next) = given.get(&name).copied() {
            let base = name;
            let mut n = next;
            name = format!("{base} ({n})");
            while given.contains_key(&name) {
                n = n.saturating_add(1);
                name = format!("{base} ({n})");
            }
            given.insert(base, n.saturating_add(1));
        }
        given.insert(name.clone(), 2);
        let told = shown.types.iter().find(|(n, _)| *n == name).map(|(_, t)| *t);
        names.push(name);
        let declared = told.or(c.ty).or_else(|| c.lin.and_then(|l| eng.col_type(l)));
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
    let taken = || order.iter().take(take).filter_map(|i| rows.get(*i));
    out.nothing &= taken().flatten().all(|v| matches!(v, V::Blank));
    let mut written = Rows::new(&names, take, shown.as_text);
    for r in taken() {
        eng.tick_scan(r.len())?;
        written.push(r, &types);
    }
    let (written, text) = written.done();
    let columns: Vec<Value> = names
        .iter()
        .zip(&types)
        .map(|(n, t)| json!({"name": n, "type": t}))
        .collect();
    // the columns that hold an amount past a Currency
    let large = |j: usize| taken().any(|r| matches!(r.get(j), Some(V::Large(_))));
    let past = names.iter().enumerate().filter(|(j, _)| large(*j));
    let past: Vec<&String> = past.map(|(_, n)| n).collect();
    out.past.extend(
        past.iter()
            .filter(|n| !out.past.contains(n))
            .map(|n| (*n).clone())
            .collect::<Vec<_>>(),
    );
    // built by hand: `json!` would copy the rows (it serializes its values)
    let mut o = Map::with_capacity(5);
    o.insert("columns".into(), Value::Array(columns));
    o.insert("rows".into(), written);
    o.insert("row_count".into(), json!(row_count));
    o.insert("truncated".into(), Value::Bool(take < row_count));
    if !past.is_empty() {
        o.insert(super::super::PAST_CURRENCY.into(), json!(past));
    }
    out.values.push(Value::Object(o));
    out.texts.extend(text);
    Ok(())
}
