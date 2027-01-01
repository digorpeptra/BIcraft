//! `query.column_from_examples` (the Power Query editor's Add column › Column from examples,
//! docs/dev/mcp.md "Power Query editor"): the M formula that gives the values typed for some rows.
//!
//! `bicraft_data::m::by_example` lists the formulas of a small, stated set that may give the
//! first example. Every one is then evaluated by BIcraft's M evaluator over the query itself, at
//! the rows of the examples; those that give all of them fit, the simplest first. The answer
//! shows the formula and the column it gives, says when another formula that fits gives other
//! values (one more example would settle it), and says when none fits: nothing is added here.
//!
//! Role: infer column m-expression

use bicraft_data::DateKind;
use bicraft_data::m::by_example::{self, Cell, close};
use bicraft_data::m::transform::ColumnType;
use bicraft_model::NameCase;
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_str};
use crate::query_preview::{evaluate, uint};

/// Rows read when `limit` is not given, and the most.
const DEFAULT_ROWS: u64 = 100;
const MAX_ROWS: u64 = 1_000;
/// Most examples one search takes.
const MAX_EXAMPLES: usize = 100;
/// Formulas that fit compared over every row read.
const COMPARED: usize = 6;

/// The names of the search's own steps, which no query reads by accident.
const QUERY: &str = "__bicraft_examples_query";
const ALL: &str = "__bicraft_examples_all";
const ROWS: &str = "__bicraft_examples_rows";
const TAGGED: &str = "__bicraft_examples_tag";

/// How much dearer than the best formula another one may be to make the answer ambiguous: one far
/// more contrived says nothing against it.
const NEAR: u32 = 8;

/// Gives each value as text that says its kind: `t:` a text, `n:` a number, `l:` true or false,
/// `d:`, `s:` and `h:` a date, a date and time and a time, as the preview shows them.
const TAG: &str = "(v) => if v is null then null else if v is text then \"t:\" & v \
    else if v is number then \"n:\" & Number.ToText(v, \"R\", \"en-US\") \
    else if v is logical then (if v then \"l:true\" else \"l:false\") \
    else if v is date then \"d:\" & Date.ToText(v, \"yyyy-MM-dd\", \"en-US\") \
    else if v is datetime then \"s:\" & DateTime.ToText(v, \"yyyy-MM-ddTHH:mm:ss\", \"en-US\") \
    else if v is time then \"h:\" & Time.ToText(v, \"HH:mm:ss\", \"en-US\") \
    else error \"other\"";

/// An example: the row it is for (0-based, among the rows read) and its text.
struct Example {
    row: usize,
    text: String,
}

/// The `examples` param: `[{row, value}]`, a value typed as text, a number or true/false.
fn examples(p: &Value, rows: usize) -> Result<Vec<Example>, String> {
    let list = match p.get("examples") {
        Some(Value::Array(a)) if !a.is_empty() && a.len() <= MAX_EXAMPLES => a,
        _ => {
            return Err(format!(
                "`examples` must be a list of 1 to {MAX_EXAMPLES} {{row, value}}"
            ));
        }
    };
    let mut out: Vec<Example> = Vec::with_capacity(list.len());
    for (i, x) in list.iter().enumerate() {
        let at = |e: String| format!("examples[{i}]: {e}");
        allow(x, &["row", "value"]).map_err(at)?;
        let row = x
            .get("row")
            .and_then(Value::as_u64)
            .and_then(|r| usize::try_from(r).ok())
            .filter(|r| *r < rows)
            .ok_or_else(|| at(format!("`row` must be a row read (0 is the first, {rows} read)")))?;
        let text = match x.get("value") {
            Some(Value::String(t)) if !t.is_empty() => t.clone(),
            Some(v @ (Value::Number(_) | Value::Bool(_))) => v.to_string(),
            _ => {
                return Err(at(
                    "`value` must be a text (not empty), a number or true/false".into()
                ));
            }
        };
        if text.chars().count() > by_example::MAX_TEXT {
            return Err(at(format!(
                "`value` has more than {} characters",
                by_example::MAX_TEXT
            )));
        }
        if out.iter().any(|e| e.row == row) {
            return Err(at(format!("row {row} has two examples")));
        }
        out.push(Example { row, text });
    }
    Ok(out)
}

/// A preview value as the search reads it (`None`: blank, or of a kind it does not read).
fn cell(v: &CellValue, kind: Option<DateKind>) -> Option<Cell> {
    Some(match v {
        CellValue::Text(t) => Cell::Text(t.clone()),
        CellValue::Int(n) => Cell::Number(*n as f64),
        CellValue::Real(_) if kind == Some(DateKind::Duration) => return None,
        CellValue::Real(x) => Cell::Number(*x),
        CellValue::Decimal(n) => Cell::Number(*n as f64 / 10_000.0),
        CellValue::DateTime(x) => match kind {
            Some(DateKind::Time) => Cell::Time,
            Some(DateKind::DateTimeZone) => return None,
            _ => {
                if !x.is_finite() || x.abs() > 1e7 {
                    return None;
                }
                // days since 1899-12-30, 25569 days before the Unix epoch
                let day = (x.floor() as i64).saturating_sub(25_569);
                let (year, month, day) = bicraft_locale::calendar::civil_from_days(day);
                Cell::Date {
                    year,
                    month,
                    day,
                    time: kind != Some(DateKind::Date),
                }
            }
        },
        CellValue::Null | CellValue::Bool(_) => return None,
    })
}

/// Whether tagged value `got` is what the example says.
fn gives(got: &str, example: &str) -> bool {
    match (got.get(..2), got.get(2..)) {
        (Some("n:"), Some(n)) => match (n.parse::<f64>(), by_example::plain_number(example)) {
            (Ok(a), Some(b)) => close(a, b),
            _ => false,
        },
        (Some("l:"), Some(b)) => b.eq_ignore_ascii_case(example.trim()),
        // a date at midnight is the date typed
        (Some("s:"), Some(s)) => s == example || s.strip_suffix("T00:00:00") == Some(example),
        (Some(_), Some(s)) => s == example,
        _ => false,
    }
}

/// A tagged value as the preview shows it.
fn shown(got: Option<&str>) -> Value {
    let Some((tag, v)) = got.and_then(|g| Some((g.get(..2)?, g.get(2..)?))) else {
        return Value::Null;
    };
    match tag {
        "n:" => v.parse::<f64>().map_or(Value::Null, |n| {
            if n.fract() == 0.0 && n.abs() < 9e15 {
                json!(n as i64)
            } else {
                json!(n)
            }
        }),
        "l:" => json!(v == "true"),
        // midnight shows as the date alone, as the preview does
        "s:" => json!(v.strip_suffix("T00:00:00").unwrap_or(v)),
        _ => json!(v),
    }
}

/// The type of a column holding `values`: that of its values when they have one.
fn column_type(values: &[Option<String>]) -> ColumnType {
    let mut found: Option<ColumnType> = None;
    for v in values.iter().flatten() {
        let ty = match (v.get(..2), v.get(2..)) {
            (Some("t:"), _) => ColumnType::Text,
            (Some("n:"), Some(n)) if n.contains(['.', 'E', 'e', 'N', 'I']) => ColumnType::Decimal,
            (Some("n:"), _) => ColumnType::Whole,
            (Some("l:"), _) => ColumnType::Logical,
            (Some("d:"), _) => ColumnType::Date,
            (Some("s:"), _) => ColumnType::DateTime,
            (Some("h:"), _) => ColumnType::Time,
            _ => ColumnType::Any,
        };
        found = Some(match (found, ty) {
            (None, t) => t,
            (Some(a), b) if a == b => a,
            (Some(ColumnType::Whole | ColumnType::Decimal), ColumnType::Whole | ColumnType::Decimal) => {
                ColumnType::Decimal
            }
            _ => return ColumnType::Any,
        });
    }
    match found {
        // whole numbers in the rows read say nothing of the others
        Some(ColumnType::Whole) | None => ColumnType::Any,
        Some(t) => t,
    }
}

/// The operations whose every value is a whole number.
const WHOLE: &[&str] = &[
    "Text.Length(",
    "Date.Year(",
    "Date.Month(",
    "Date.Day(",
    "Date.QuarterOfYear(",
    "Date.DayOfYear(",
    "Date.WeekOfYear(",
    "Date.WeekOfMonth(",
    "Date.DayOfWeek(",
    "Date.DaysInMonth(",
    "Time.Hour(",
    "Time.Minute(",
    "Number.RoundUp(",
    "Number.RoundDown(",
    "Number.Sign(",
];

/// Each formula's tagged values, and how many errors each gave.
type Tagged = (Vec<Vec<Option<String>>>, Vec<usize>);

/// Each formula's values over rows `rows` of the query (`None`: every row read), tagged ([`TAG`]);
/// a blank or an error is `None`, told apart by the second list: each formula's errors.
fn values(
    s: &Session,
    p: &Value,
    (name, text): (&str, &str),
    read: usize,
    rows: Option<&[usize]>,
    formulas: &[&str],
) -> Result<Tagged, String> {
    let picked = match rows {
        Some(r) => {
            let items: Vec<String> = r.iter().map(|i| format!("{ALL}{{{i}}}")).collect();
            format!("{{{}}}", items.join(", "))
        }
        None => ALL.into(),
    };
    let columns: Vec<String> = formulas
        .iter()
        .map(|f| format!("List.Transform({ROWS}, each try {TAGGED}({f}) otherwise \"!\")"))
        .collect();
    let names: Vec<String> = (0..formulas.len())
        .map(|i| format!("c{i} = nullable text"))
        .collect();
    let m = format!(
        "let\n    {QUERY} =\n{text}\n,\n    {ALL} = List.Buffer(Table.ToRecords(Table.FirstN({QUERY}, {read}))),\n    \
         {ROWS} = {picked},\n    {TAGGED} = {TAG}\nin\n    Table.FromColumns({{{}}}, type table [{}])",
        columns.join(", "),
        names.join(", ")
    );
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        for k in [
            "name",
            "partition",
            "step",
            "examples",
            "columns",
            "new_name",
            "limit",
        ] {
            o.remove(k);
        }
    }
    q["of"] = json!(name);
    q["expression"] = json!(m);
    let ev = evaluate(s, &q, None, false)?;
    let mut errors = Vec::with_capacity(formulas.len());
    let out = ev
        .data
        .columns()
        .iter()
        .map(|c| {
            let mut failed = 0usize;
            let v = c
                .values
                .iter()
                .map(|v| match v {
                    CellValue::Text(t) if t == "!" => {
                        failed = failed.saturating_add(1);
                        None
                    }
                    CellValue::Text(t) => Some(t.clone()),
                    _ => None,
                })
                .collect();
            errors.push(failed);
            v
        })
        .collect();
    Ok((out, errors))
}

/// `query.column_from_examples`; see the module docs.
pub(crate) fn query_column_from_examples(s: &Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "name",
            "partition",
            "expression",
            "step",
            "queries",
            "data_root",
            "allow_connectors",
            "timeout_ms",
            "limit",
            "examples",
            "columns",
            "new_name",
        ],
    )?;
    let limit = usize::try_from(uint(p, "limit", DEFAULT_ROWS, 1, MAX_ROWS)?).unwrap_or(100);
    let from = crate::query_steps::list(p, "columns")?;
    let new_name = opt_str(p, "new_name")?.map(str::trim).filter(|n| !n.is_empty());
    let (_, name, text) = crate::query_preview::source(s, p)?;
    let text = match opt_str(p, "step")? {
        Some(st) => crate::query_steps::at_step(&text, st)?,
        None => text,
    };
    let mut q = p.clone();
    if let Some(o) = q.as_object_mut() {
        for k in ["examples", "columns", "new_name", "limit"] {
            o.remove(k);
        }
    }
    let ev = evaluate(s, &q, Some(limit), false)?;
    let cols = ev.data.columns();
    let read = cols.first().map_or(0, |c| c.values.len()).min(limit);
    let examples = examples(p, read)?;
    if let Some(c) = from.iter().find(|c| !cols.iter().any(|x| x.name == **c)) {
        return Err(format!("the query has no column `{c}`"));
    }
    if let Some(n) = new_name
        && cols.iter().any(|c| c.name == n)
    {
        return Err(format!("the query already has a column `{n}`"));
    }
    let first = examples.first().ok_or("`examples` is empty")?;
    let row: Vec<(String, Cell)> = cols
        .iter()
        .enumerate()
        .filter(|(_, c)| from.is_empty() || from.contains(&c.name))
        .filter_map(|(i, c)| {
            let v = c.values.get(first.row)?;
            Some((c.name.clone(), cell(v, ev.data.date_kind(i))?))
        })
        .collect();
    let tried = by_example::candidates(&row, &first.text, examples.len());
    let formulas: Vec<&str> = tried.iter().map(|c| c.formula.as_str()).collect();
    let rows: Vec<usize> = examples.iter().map(|e| e.row).collect();
    let mut fit = Vec::new();
    if !formulas.is_empty() {
        let (got, _) = values(s, p, (&name, &text), read, Some(&rows), &formulas)?;
        for (c, v) in tried.iter().zip(&got) {
            let all = v.len() == examples.len()
                && v.iter()
                    .zip(&examples)
                    .all(|(g, e)| g.as_deref().is_some_and(|g| gives(g, &e.text)));
            if all {
                fit.push(c);
            }
        }
    }
    let mut out = json!({"name": name, "step": p.get("step"), "rows_read": read, "tried": tried.len(),
        "columns": row.iter().map(|(n, _)| n).collect::<Vec<_>>()});
    let Some(best) = fit.first() else {
        out["found"] = json!(false);
        out["reason"] = json!(format!(
            "no formula BIcraft tries gives {}: it looks for {}. Change an example, pick the columns to \
             read, or write the formula (add_column)",
            if examples.len() == 1 {
                "this example"
            } else {
                "all these examples"
            },
            by_example::FAMILIES.join("; ")
        ));
        return Ok(out);
    };
    let compared: Vec<&str> = fit.iter().take(COMPARED).map(|c| c.formula.as_str()).collect();
    let (mut got, errors) = values(s, p, (&name, &text), read, None, &compared)?;
    if got.len() != compared.len() {
        return Err("internal: a formula gave no column".into());
    }
    let mine = got.remove(0);
    let mut ty = column_type(&mine);
    if ty == ColumnType::Any && mine.iter().flatten().all(|v| v.starts_with("n:")) {
        let whole = WHOLE
            .iter()
            .any(|f| best.formula.starts_with(f) && best.formula.find(')') == Some(best.formula.len() - 1));
        ty = if whole {
            ColumnType::Whole
        } else {
            ColumnType::Decimal
        };
    }
    let new_name = new_name.map_or_else(
        || {
            let taken = |n: &str| cols.iter().any(|c| c.name.same_name(n));
            (0..=cols.len())
                .map(|i| {
                    if i == 0 {
                        best.name.to_string()
                    } else {
                        format!("{}.{i}", best.name)
                    }
                })
                .find(|n| !taken(n))
                .unwrap_or_else(|| "Custom".into())
        },
        str::to_string,
    );
    // the formulas that fit too: how many of the rows read they give another value for
    let others: Vec<Value> = compared
        .iter()
        .skip(1)
        .zip(&got)
        .map(|(f, v)| {
            let differ = v.iter().zip(&mine).filter(|(a, b)| a != b).count();
            json!({"formula": f, "differs": differ})
        })
        .collect();
    out["found"] = json!(true);
    out["formula"] = json!(best.formula);
    out["type"] = json!(ty.name());
    out["new_name"] = json!(new_name);
    out["values"] = json!(mine.iter().map(|v| shown(v.as_deref())).collect::<Vec<_>>());
    out["errors"] = json!(errors.first().copied().unwrap_or(0));
    out["fits"] = json!(fit.len());
    out["others"] = json!(others);
    let near = fit
        .iter()
        .skip(1)
        .filter(|c| c.cost <= best.cost.saturating_add(NEAR))
        .count();
    out["ambiguous"] = json!(got.iter().take(near).any(|v| *v != mine));
    out["apply"] = json!({"kind": "add_column", "name": new_name, "formula": best.formula,
        "type": ty.name()});
    Ok(out)
}

#[cfg(test)]
#[path = "query_by_example_tests.rs"]
mod tests;
