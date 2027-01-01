//! Context around a Power Query (M) error (gap G124): the applied step where it starts, the
//! cell (row, column and the value the step read) for an error value in a cell, the step's M and
//! where it is in the query, and a suggested fix in BIcraft's own words for the common causes.
//!
//! The M error's reason and message are never changed: M code can match on them
//! (docs/dev/interoperability.md "Power Query error messages"). The context is found by evaluating
//! the query at each of its steps, from the last one back, until one evaluates without the
//! error: the step after it is where the error starts (docs/dev/mcp.md "M error context").

use std::time::Instant;

use bicraft_data::m::steps::{self, Steps};
use bicraft_data::{Limits, TableData};
use serde_json::{Map, Value, json};

/// Name of the probed step in the wrapping M.
const PROBE: &str = "__bicraft_error_step";
/// Longest step M given, in characters.
const MAX_EXPRESSION_CHARS: usize = 400;
/// Longest value given, in characters.
const MAX_VALUE_CHARS: usize = 60;
/// Longest column name a probe names, in bytes.
const MAX_COLUMN: usize = 4_096;

/// Evaluates M text as a table within `millis`: the caller's evaluator options.
pub(crate) type Load<'a> = dyn Fn(&str, u64) -> Result<TableData, bicraft_data::Error> + 'a;

/// What one step's evaluation gave.
enum Outcome {
    Ok(TableData),
    /// An error value in a cell: its 0-based row, its column, the M reason and message.
    Cell {
        row: usize,
        column: String,
        reason: String,
        message: String,
    },
    /// The step itself raised an M error.
    Step {
        reason: String,
        message: String,
    },
    /// Not an M error (a cap, a refused source…): the walk stops.
    Other,
}

impl Outcome {
    fn failed(&self) -> bool {
        matches!(self, Outcome::Cell { .. } | Outcome::Step { .. })
    }

    /// The M reason and message of a failure: an error keeps both as it flows into later steps.
    fn error(&self) -> Option<(&str, &str)> {
        match self {
            Outcome::Cell { reason, message, .. } | Outcome::Step { reason, message } => {
                Some((reason, message))
            }
            Outcome::Ok(_) | Outcome::Other => None,
        }
    }
}

/// The M reason and message of an error value loaded into a cell (`Reason: message`).
fn split_reason(text: &str) -> Option<(String, String)> {
    let (reason, message) = text.split_once(": ")?;
    let plausible = reason.ends_with(".Error") || reason == "Error" || reason.contains('.');
    (plausible && !reason.contains(' ')).then(|| (reason.to_string(), message.to_string()))
}

/// Whether `e` is an M error (raised by the query, or an error value in a cell), the errors
/// this module explains.
pub(crate) fn is_m_error(e: &bicraft_data::Error) -> bool {
    match e {
        bicraft_data::Error::Evaluation { .. } => true,
        bicraft_data::Error::Value { message, .. } => split_reason(message).is_some(),
        _ => false,
    }
}

fn outcome(r: Result<TableData, bicraft_data::Error>) -> Outcome {
    match r {
        Ok(t) => Outcome::Ok(t),
        Err(bicraft_data::Error::Evaluation { reason, message }) => Outcome::Step { reason, message },
        Err(bicraft_data::Error::Value { row, column, message }) => match split_reason(&message) {
            Some((reason, message)) => Outcome::Cell {
                row: row.saturating_sub(1),
                column,
                reason,
                message,
            },
            None => Outcome::Other,
        },
        Err(_) => Outcome::Other,
    }
}

/// An M text literal of `t`.
fn m_text(t: &str) -> String {
    crate::query_preview::m_text(t)
}

/// The query `text` evaluated at step `i` (the query itself when it is not a `let`).
fn at(text: &str, st: &Steps, i: usize) -> Option<String> {
    if !st.is_let {
        return Some(text.to_string());
    }
    let name = &st.steps.get(i)?.name;
    steps::at_step(text, name, &Limits::default()).ok()
}

/// M that evaluates `m` as the preview loads it: a table's first `rows` rows (only `focus`'s
/// column when given; a step without it gives no rows), nested values as null, error values
/// kept; a value that is not a table, an empty table.
fn probe_m(m: &str, rows: usize, focus: Option<&str>) -> String {
    let table = match focus {
        Some(c) => format!(
            "(if Table.HasColumns({PROBE}, {c}) then Table.SelectColumns({PROBE}, {{{c}}}) else #table({{}}, {{}}))",
            c = m_text(c)
        ),
        None => PROBE.to_string(),
    };
    format!(
        "let\n    {PROBE} =\n{m}\nin\n    if {PROBE} is table then Table.TransformColumns(Table.FirstN({table}, {rows}), \
         {{}}, (v) => if v is table or v is record or v is list or v is function or v is binary \
         then null else v) else #table({{}}, {{}})"
    )
}

/// The step the step `i` reads: the nearest earlier step its M names, else the one before it.
fn input_step(st: &Steps, i: usize) -> Option<usize> {
    let expr = &st.steps.get(i)?.expression;
    (0..i)
        .rev()
        .find(|j| {
            st.steps
                .get(*j)
                .is_some_and(|s| crate::datasrc::mentions(expr, &s.name))
        })
        .or_else(|| i.checked_sub(1))
}

/// `t` cut to `max` characters, with an ellipsis when cut.
fn cut(t: &str, max: usize) -> String {
    if t.chars().count() <= max {
        t.to_string()
    } else {
        let mut s: String = t.chars().take(max).collect();
        s.push('…');
        s
    }
}

/// The name an M message quotes: from its first `'` to the `'` that closes it (before " of
/// the", ": ", " is not" or the final "."; a name or path may hold quotes itself).
fn quoted(message: &str) -> Option<String> {
    let start = message.find('\'')?.checked_add(1)?;
    let rest = message.get(start..)?;
    let end = ["' of the ", "': ", "' is not", "'."]
        .iter()
        .filter_map(|m| rest.find(m))
        .min()
        .or_else(|| rest.rfind('\''))?;
    rest.get(..end).map(str::to_string)
}

/// Edit distance between two names, ignoring case (bounded inputs).
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.to_lowercase().chars().take(256).collect();
    let b: Vec<char> = b.to_lowercase().chars().take(256).collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.iter().enumerate() {
        let mut cur = Vec::with_capacity(b.len() + 1);
        cur.push(i + 1);
        for (j, cb) in b.iter().enumerate() {
            let sub = prev.get(j).copied().unwrap_or(0) + usize::from(ca != cb);
            let del = prev.get(j + 1).copied().unwrap_or(0) + 1;
            let ins = cur.get(j).copied().unwrap_or(0) + 1;
            cur.push(sub.min(del).min(ins));
        }
        prev = cur;
    }
    prev.last().copied().unwrap_or(0)
}

/// The existing column closest to `missing` by name.
pub(crate) fn closest<'a>(missing: &str, columns: &'a [String]) -> Option<&'a str> {
    columns
        .iter()
        .filter(|c| c.as_str() != missing)
        .min_by_key(|c| {
            // a name that holds the other (Amount, Amount USD) before a mere spelling neighbour
            let lc = c.to_lowercase();
            let lm = missing.to_lowercase();
            let holds = !lm.is_empty() && (lc.contains(&lm) || lm.contains(&lc));
            (usize::from(!holds), distance(missing, c))
        })
        .map(String::as_str)
}

/// The type a conversion message names (`Number` of "We couldn't convert to Number.", `Date`
/// of "… provided as a Date value.").
fn target_type(message: &str) -> Option<String> {
    let word = |rest: &str| {
        let w: String = rest.chars().take_while(|c| c.is_alphanumeric()).collect();
        (!w.is_empty()).then_some(w)
    };
    if let Some(at) = message.find("convert to ") {
        return word(message.get(at + "convert to ".len()..)?);
    }
    if let Some(at) = message.find(" as a ") {
        return word(message.get(at + " as a ".len()..)?);
    }
    None
}

/// Names as a sentence lists them, the first ones of a long list.
fn named(names: &[String]) -> String {
    const MOST: usize = 12;
    let mut out: Vec<String> = names
        .iter()
        .take(MOST)
        .map(|n| format!("`{}`", cut(n, 60)))
        .collect();
    let more = names.len().saturating_sub(MOST);
    if more > 0 {
        out.push(format!("and {more} more"));
    }
    out.join(", ")
}

/// Whether the message of a `DataFormat.Error` says that a whole file, or a table of a database file, cannot be
/// read, as the readers of `crates/data/src/m/lib` write it.
fn unreadable(message: &str) -> bool {
    const SAID: &[&str] = &[
        "The file is not a valid ",
        "The Delta table is not valid",
        "The rollback journal '",
        "The write-ahead log ",
    ];
    const HELD: &[&str] = &[
        "' is not a DuckDB database",
        "' is not a SQLite database",
        "' is not a readable ",
        "` is unreadable: ",
        "` is not a valid ",
    ];
    SAID.iter().any(|t| message.starts_with(t)) || HELD.iter().any(|t| message.contains(t))
}

/// The suggested fix for an M error of these reason and message, in BIcraft's own words:
/// `{kind, text, …}` with the names it uses, or none for a cause it does not know.
fn suggestion(
    reason: &str,
    message: &str,
    column: Option<&str>,
    value: Option<&Value>,
    columns: &dyn Fn() -> Vec<String>,
    step: &str,
) -> Option<Value> {
    if reason == "DataFormat.Error"
        && (message.starts_with("We couldn't convert to ")
            || message.starts_with("We couldn't parse the input"))
    {
        let ty = target_type(message);
        let what = ty.clone().unwrap_or_else(|| "value of that type".into());
        let shown = value.map(|v| match v {
            Value::String(s) => format!("\"{s}\""),
            other => other.to_string(),
        });
        let text = format!(
            "The step changes a column's type{}, but the value{} is not a {what}. Correct the \
             value in the source, keep the column as text, or replace or remove the errors in \
             this column after the step.",
            column.map(|c| format!(" (`{c}`)")).unwrap_or_default(),
            shown.map(|s| format!(" {s}")).unwrap_or_default(),
        );
        return Some(json!({"kind": "type_change", "text": text, "column": column, "type": ty}));
    }
    if reason == "Expression.Error" && message.starts_with("The column '") && message.contains("wasn't found")
    {
        let missing = quoted(message)?;
        let cols = columns();
        // a column the step names already is not the one that was renamed
        let free: Vec<String> = cols
            .iter()
            .filter(|c| !step.contains(&m_text(c)))
            .cloned()
            .collect();
        let near = closest(&missing, &free)
            .or_else(|| closest(&missing, &cols))
            .map(str::to_string);
        let text = match &near {
            Some(n) => format!(
                "No column `{missing}` reaches this step: an earlier step or the source renamed or \
                 removed it. The closest column is `{n}`: use that name here, or change the step \
                 that renamed or removed it. The columns are {}.",
                named(&cols)
            ),
            None => format!(
                "No column `{missing}` reaches this step: an earlier step or the source renamed or \
                 removed it. Use a column that exists, or change the step that renamed or removed it."
            ),
        };
        return Some(json!({"kind": "missing_column", "text": text, "column": missing, "closest": near}));
    }
    if reason == "Expression.Error"
        && message.starts_with("The field '")
        && message.contains("of the record wasn't found")
    {
        let key = quoted(message)?;
        let cols = columns();
        let near = closest(&key, &cols).map(str::to_string);
        let text = match &near {
            Some(n) => format!(
                "The record has no field `{key}`. In a row, the fields are the table's columns: \
                 the closest is `{n}`. Use that name, or check that the field was not renamed \
                 or removed upstream."
            ),
            None => format!(
                "The record has no field `{key}`: check the name, or that the field was not \
                 renamed or removed upstream."
            ),
        };
        return Some(json!({"kind": "key_not_found", "text": text, "key": key, "closest": near}));
    }
    if reason == "Expression.Error" && message.starts_with("The key didn't match any rows") {
        let text = "No row of the table matches the key this step looks up (a sheet, table or \
                    item name, for example): check that the name still exists in the source, or \
                    pick the item again in the navigation step.";
        return Some(json!({"kind": "key_not_found", "text": text, "key": null, "closest": null}));
    }
    if reason == "DataSource.Error"
        && (message.starts_with(bicraft_data::NO_SUCH_FILE)
            || message.starts_with("Could not read file '")
            || message.ends_with("is not a file."))
    {
        let path = quoted(message);
        let text = format!(
            "The file or folder{} cannot be read: check that it exists and that the path is \
             right, or change the source (Data source settings; sources.rebase {{from, to}} moves a \
             file or a folder).",
            path.as_deref().map(|p| format!(" `{p}`")).unwrap_or_default()
        );
        return Some(json!({"kind": "missing_file", "text": text, "path": path}));
    }
    if reason == "DataFormat.Error" && unreadable(message) {
        let text = "The file is damaged, cut short (a copy or a download that stopped) or of another kind than its \
                    name says: copy it again from where it comes, or write it again with the program that made it, \
                    then refresh. If that program still opens it, the file may hold what BIcraft does not read: \
                    the message says where.";
        return Some(json!({"kind": "damaged_file", "text": text}));
    }
    None
}

/// 1-based line and column (in characters) of byte `at` of `text`.
fn line_column(text: &str, at: usize) -> (usize, usize) {
    let before = text.get(..at).unwrap_or(text);
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
    (line, col)
}

/// The context of the M error of query `text` (as evaluated, at its step): see the module docs.
/// `rows` is how many rows the caller read; `focus`, a column whose error values to explain
/// (`query.check`'s error cells); `budget_ms`, the time all the evaluations may take. None when
/// the query has no steps to walk or its last step evaluates without an M error.
pub(crate) fn explain(
    text: &str,
    rows: usize,
    focus: Option<&str>,
    load: &Load<'_>,
    budget_ms: u64,
) -> Option<Value> {
    let started = Instant::now();
    let focus = focus.filter(|c| c.len() <= MAX_COLUMN);
    let remaining = || {
        let spent = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        budget_ms.saturating_sub(spent)
    };
    let st = steps::steps(text, &Limits::default()).ok()?;
    let last = if st.is_let {
        st.result_step.or_else(|| st.steps.len().checked_sub(1))?
    } else {
        0
    };
    let probe = |i: usize, n: usize, focus: Option<&str>| -> Outcome {
        let left = remaining();
        if left == 0 {
            return Outcome::Other;
        }
        match at(text, &st, i) {
            Some(m) => outcome(load(&probe_m(&m, n, focus), left)),
            None => Outcome::Other,
        }
    };
    // from the last step back while each fails with the same error: the earliest of them is
    // where it starts (an earlier step's other error, say an error value a later step drops, is
    // not)
    let mut failed: Option<(usize, Outcome)> = None;
    let mut i = last;
    loop {
        let o = probe(i, rows, focus);
        if !o.failed() {
            break;
        }
        if let Some((_, later)) = &failed
            && later.error() != o.error()
        {
            break;
        }
        failed = Some((i, o));
        if i == 0 || !st.is_let {
            break;
        }
        i -= 1;
    }
    let (i, o) = failed?;
    let step = st.steps.get(i);
    let mut ctx = Map::new();
    let name = step.map_or_else(|| steps::SOURCE.to_string(), |s| s.name.clone());
    ctx.insert("step".into(), json!(name));
    ctx.insert("step_index".into(), json!(i));
    if let Some(s) = step {
        ctx.insert(
            "expression".into(),
            json!(cut(&s.expression, MAX_EXPRESSION_CHARS)),
        );
        let (line, column) = line_column(text, s.expr_span.start);
        ctx.insert(
            "span".into(),
            json!({"start": s.expr_span.start, "end": s.expr_span.end, "line": line, "column": column}),
        );
    }
    let input = if st.is_let { input_step(&st, i) } else { None };
    let (reason, message, cell) = match o {
        Outcome::Cell {
            row,
            column,
            reason,
            message,
        } => (reason, message, Some((row, column))),
        Outcome::Step { reason, message } => (reason, message, None),
        Outcome::Ok(_) | Outcome::Other => return None,
    };
    ctx.insert("reason".into(), json!(reason));
    ctx.insert("message".into(), json!(message));
    // the value the step read: the input step's cell at that row and column
    let mut value = None;
    if let Some((row, column)) = &cell {
        ctx.insert("row".into(), json!(row));
        ctx.insert("column".into(), json!(column));
        if let Some(m) = input.and_then(|j| at(text, &st, j)) {
            let one = format!(
                "let\n    {PROBE} =\n{m}\nin\n    Table.TransformColumns(Table.SelectColumns(Table.Range({PROBE}, {row}, 1), {{{c}}}), \
                 {{}}, (v) => if v is table or v is record or v is list or v is function or v is binary \
                 then null else v)",
                c = m_text(column)
            );
            if let Ok(t) = load(&one, remaining().max(1))
                && let Some(c) = t.columns().first()
                && let Some(v) = c.values.first()
            {
                value = Some(match crate::preview::cell_json(v) {
                    Value::String(s) => Value::String(cut(&s, MAX_VALUE_CHARS)),
                    other => other,
                });
            }
        }
        ctx.insert("value".into(), value.clone().unwrap_or(Value::Null));
    }
    let columns = || -> Vec<String> {
        let Some(j) = input else { return Vec::new() };
        match probe(j, 0, None) {
            Outcome::Ok(t) => t.columns().iter().map(|c| c.name.clone()).collect(),
            _ => Vec::new(),
        }
    };
    let column = cell.as_ref().map(|(_, c)| c.as_str());
    ctx.insert(
        "suggestion".into(),
        suggestion(
            &reason,
            &message,
            column,
            value.as_ref(),
            &columns,
            step.map_or("", |s| s.expression.as_str()),
        )
        .unwrap_or(Value::Null),
    );
    Some(Value::Object(ctx))
}

/// The failure text of a partition whose load `e` failed: its message
/// ([`crate::datasrc::describe`], with `root` as the files it may read), then, when the `m`
/// query `expr` run with `opts` raised an M error, where it starts (G124). Only a failing table
/// pays for finding it.
pub(crate) fn load_failure(
    e: &bicraft_data::Error,
    expr: &str,
    opts: &bicraft_data::SourceOptions,
    root: Option<&std::path::Path>,
) -> String {
    let mut text = crate::datasrc::describe(e, root);
    if is_m_error(e)
        && let Some(c) = crate::query_preview::explain_load(expr, opts)
    {
        text.push_str(&as_text(&c));
    }
    text
}

/// The context as lines of text after an error message (the CLI and an agent read it there).
pub(crate) fn as_text(ctx: &Value) -> String {
    let mut out = String::new();
    let st = ctx.get("step").and_then(Value::as_str).unwrap_or_default();
    let mut at = format!("at step `{st}`");
    if let Some(r) = ctx.get("row").and_then(Value::as_u64) {
        at.push_str(&format!(", row {r} (0-based)"));
    }
    if let Some(c) = ctx.get("column").and_then(Value::as_str) {
        at.push_str(&format!(", column `{c}`"));
    }
    match ctx.get("value") {
        Some(Value::Null) | None => {}
        Some(v) => at.push_str(&format!(", value {v}")),
    }
    out.push_str("\n— ");
    out.push_str(&at);
    if let Some(e) = ctx.get("expression").and_then(Value::as_str) {
        let line = ctx.pointer("/span/line").and_then(Value::as_u64).unwrap_or(0);
        out.push_str(&format!(
            "\n— the step's M (line {line}): {}",
            e.replace('\n', " ")
        ));
    }
    if let Some(t) = ctx.pointer("/suggestion/text").and_then(Value::as_str) {
        out.push_str(&format!("\n— suggestion: {t}"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_closest_column_prefers_a_name_that_holds_the_missing_one() {
        let cols = vec!["Amount USD".to_string(), "Amout".to_string(), "City".to_string()];
        assert_eq!(closest("Amount", &cols), Some("Amount USD"));
        let cols = vec!["Cty".to_string(), "Product".to_string()];
        assert_eq!(closest("City", &cols), Some("Cty"));
    }

    #[test]
    fn an_error_value_text_splits_into_reason_and_message_only_when_it_is_one() {
        assert!(split_reason("DataFormat.Error: We couldn't convert to Number.").is_some());
        assert!(split_reason("a table value cannot be loaded: into a column").is_none());
    }
}
