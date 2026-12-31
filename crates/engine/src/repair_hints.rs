//! What an agent repairing a file is told beside a check's result: the command that repairs what the
//! check found, and what is valid but gives wrong totals.
//!
//! - `model.validate` `warnings` ([`model_warnings`]): an active many-to-many relationship, whose
//!   totals repeat, and time intelligence over the date column of a table on the many side of a
//!   relationship, which leaves the other columns' filters (its year, its month) in place.
//! - `next` ([`MISSING_NAMES`], [`report_next`]): the commands that repair what a check found.
//! - `report.validate`: texts too small to read ([`small_texts`]).
//! - An unknown command's nearest ids ([`unknown_command`]).
//!
//! Role: describe error command

use bicraft_dax::ast::Expr;
use bicraft_model::SemanticModel;
use bicraft_report::Report;
use serde_json::{Value, json};

use crate::edit::{dax_column, dax_measure};

/// Deepest expression read; deeper ones are left out.
const MAX_DEPTH: usize = 64;
/// Most warnings of one kind.
const MAX_LISTED: usize = 50;
/// Texts under this size, in points, are said to be too small.
const SMALL_TEXT_PT: f64 = 8.0;
/// Most ids named for an unknown command.
const MAX_IDS: usize = 5;

/// The functions that move or widen a period from the dates they are given.
const PERIODS: &[&str] = &[
    "CLOSINGBALANCEMONTH",
    "CLOSINGBALANCEQUARTER",
    "CLOSINGBALANCEYEAR",
    "DATEADD",
    "DATESINPERIOD",
    "DATESMTD",
    "DATESQTD",
    "DATESYTD",
    "NEXTDAY",
    "NEXTMONTH",
    "NEXTQUARTER",
    "NEXTYEAR",
    "OPENINGBALANCEMONTH",
    "OPENINGBALANCEQUARTER",
    "OPENINGBALANCEYEAR",
    "PARALLELPERIOD",
    "PREVIOUSDAY",
    "PREVIOUSMONTH",
    "PREVIOUSQUARTER",
    "PREVIOUSYEAR",
    "SAMEPERIODLASTYEAR",
    "TOTALMTD",
    "TOTALQTD",
    "TOTALYTD",
];

/// `f` on `e` and every expression inside it, down to [`MAX_DEPTH`].
fn walk(e: &Expr, depth: usize, f: &mut dyn FnMut(&Expr)) {
    let Some(left) = depth.checked_sub(1) else {
        return;
    };
    f(e);
    let mut go = |x: &Expr| walk(x, left, f);
    match e {
        Expr::Call { args, .. } => args.iter().flatten().for_each(go),
        Expr::Unary { operand, .. } => go(operand),
        Expr::Binary { lhs, rhs, .. } => {
            go(lhs);
            go(rhs);
        }
        Expr::Chain { operands: items, .. }
        | Expr::TableCtor { rows: items, .. }
        | Expr::Tuple { items, .. } => items.iter().for_each(go),
        Expr::Var { bindings, body, .. } => {
            bindings.iter().for_each(|b| go(&b.value));
            go(body);
        }
        Expr::Number { .. }
        | Expr::Str { .. }
        | Expr::Date { .. }
        | Expr::Bool { .. }
        | Expr::Name { .. }
        | Expr::Column { .. } => {}
    }
}

/// The date columns of tables on the many side of a relationship that `dax` gives a time
/// intelligence function.
fn fact_dates(m: &SemanticModel, dax: &str) -> Vec<String> {
    let upper = dax.to_ascii_uppercase();
    if !PERIODS.iter().any(|p| upper.contains(p)) {
        return Vec::new();
    }
    let (Some(e), _) = bicraft_dax::parse_expression(dax) else {
        return Vec::new();
    };
    let mut out: Vec<String> = Vec::new();
    walk(&e, MAX_DEPTH, &mut |x| {
        let Expr::Call { name, args, .. } = x else {
            return;
        };
        if !PERIODS.iter().any(|p| p.eq_ignore_ascii_case(name)) {
            return;
        }
        for a in args.iter().flatten() {
            let Expr::Column {
                table: Some(t),
                name,
                variation: None,
                ..
            } = a
            else {
                continue;
            };
            let many = m.relationships.iter().any(|r| {
                r.from_table.eq_ignore_ascii_case(t)
                    && !r
                        .from_cardinality
                        .as_deref()
                        .is_some_and(|c| c.eq_ignore_ascii_case("one"))
            });
            let marked = m
                .table(t)
                .and_then(|t| t.extra.get("dataCategory")?.as_str())
                .is_some_and(|c| c.eq_ignore_ascii_case("time"));
            let text = dax_column(t, name);
            if many && !marked && !out.contains(&text) {
                out.push(text);
            }
        }
    });
    out
}

/// Whether `table` only links others, as the table of a customer's several accounts does: each of its columns is an end
/// of a relationship, it relates two tables or more, and it has nothing to add up. Values that repeat are what it is for.
fn bridge(m: &SemanticModel, table: &str) -> bool {
    let Some(t) = m.table(table) else { return false };
    let ends: Vec<(&str, &str)> = m
        .relationships
        .iter()
        .filter_map(|r| {
            let from = (r.from_column.as_str(), r.to_table.as_str());
            let to = (r.to_column.as_str(), r.from_table.as_str());
            match (
                r.from_table.eq_ignore_ascii_case(table),
                r.to_table.eq_ignore_ascii_case(table),
            ) {
                (true, false) => Some(from),
                (false, true) => Some(to),
                _ => None,
            }
        })
        .collect();
    let mut others: Vec<String> = ends.iter().map(|(_, o)| o.to_lowercase()).collect();
    others.sort();
    others.dedup();
    let mut columns = t.columns.iter().filter(|c| !c.is_row_number());
    others.len() > 1
        && t.measures.is_empty()
        && columns.all(|c| ends.iter().any(|(e, _)| e.eq_ignore_ascii_case(&c.name)))
}

/// What is valid in the model but gives wrong totals, each with the way to repair it.
pub(crate) fn model_warnings(m: &SemanticModel) -> Vec<Value> {
    let many = |c: &Option<String>| c.as_deref().is_some_and(|c| c.eq_ignore_ascii_case("many"));
    let mut out: Vec<Value> = m
        .relationships
        .iter()
        // without a `fromCardinality` the from side is the many side
        .filter(|r| r.is_active && many(&r.to_cardinality))
        .filter(|r| r.from_cardinality.is_none() || many(&r.from_cardinality))
        .filter(|r| !bridge(m, &r.from_table) && !bridge(m, &r.to_table))
        .take(MAX_LISTED)
        .map(|r| {
            let (f, t) = (
                dax_column(&r.from_table, &r.from_column),
                dax_column(&r.to_table, &r.to_column),
            );
            json!({
                "kind": "many_to_many",
                "relationship": r.name,
                "from": f,
                "to": t,
                "message": format!(
                    "{f} and {t} are related many-to-many: a value of one table repeats for each group of \
                     the other, so rows do not add up to their total"
                ),
                "next": format!(
                    "to give both one table to filter them: relationship.remove, table.import {{name, dax: \
                     \"DISTINCT(UNION(DISTINCT({f}), DISTINCT({t})))\"}}, relationship.add from {f} and from {t} \
                     to it, relate the other shared columns (dates) the same way, then report.rebind {{from, \
                     to, replace: true}} for the visuals"
                ),
            })
        })
        .collect();
    let measures = m.tables.iter().flat_map(|t| &t.measures);
    let found = measures.flat_map(|x| fact_dates(m, &x.expression).into_iter().map(move |c| (x, c)));
    out.extend(found.take(MAX_LISTED).map(|(x, c)| {
        let me = dax_measure(&x.name);
        json!({
            "kind": "time_intelligence_without_date_table",
            "measure": x.name,
            "column": c,
            "message": format!(
                "{me} moves through time over {c}, a column of a table that is not a date table: the filters \
                 of its other columns (a year, a month) stay, so earlier periods come out blank"
            ),
            "next": format!(
                "use a date table's column: model.add_date_table {{relate_to: [\"{c}\"]}} when there is none, \
                 model.replace_dax {{find: \"{c}\", replace: \"'Date'[Date]\", scope: {{kinds: [\"measure\"]}}}}, \
                 then report.rebind {{from, to, replace: true}} for the visuals' year and month"
            ),
        })
    }));
    out
}

/// How to re-point the DAX that names a renamed object.
pub(crate) const MISSING_NAMES: &str = "names the model lacks were renamed or removed: \
    model.replace_dax {find: \"[Old]\", replace: \"[New]\"} rewrites the DAX (one call for each name), \
    report.rebind {from: \"Table[Old]\", to: \"Table[New]\"} the report";

/// The commands that repair what `report.validate` found (its answer `v`), one line each.
pub(crate) fn report_next(v: &Value) -> Vec<&'static str> {
    let issues = || v.get("issues").and_then(Value::as_array).into_iter().flatten();
    let says = |what: &str| {
        issues().any(|i| {
            i.get("message")
                .and_then(Value::as_str)
                .is_some_and(|m| m.contains(what))
        })
    };
    let missing = issues().any(|i| {
        i.get("field").is_some()
            && i.get("message")
                .and_then(Value::as_str)
                .is_some_and(|m| m.starts_with("no ") || m.contains(" has no "))
    });
    let mut out = Vec::new();
    if missing {
        out.push(
            "a field the model lacks was renamed or removed: report.rebind {from, to} points every \
             reference to it at a field the model has",
        );
    }
    if says("overlaps visual") || says("does not fit on page") {
        out.push("page.arrange {page} lays the page's visuals out again, none over another");
    }
    if says("too small to read") {
        out.push("report.contrast {failures_only: true} lists the texts whose colour does not read either");
    }
    out
}

/// The objects of `r`'s visuals whose texts are smaller than [`SMALL_TEXT_PT`]: where, and what
/// to say.
pub(crate) fn small_texts(r: &Report) -> Vec<(Value, String)> {
    let mut out = Vec::new();
    for page in &r.pages {
        for v in page.visuals.iter().filter(|v| !v.is_hidden) {
            let mut small: Vec<String> = Vec::new();
            for part in ["objects", "visualContainerObjects"] {
                let objects = v.visual_extra.get(part).and_then(Value::as_object);
                for (name, items) in objects.into_iter().flatten() {
                    let sizes = items.as_array().into_iter().flatten().filter_map(|i| {
                        let text = i.pointer("/properties/fontSize/expr/Literal/Value")?.as_str()?;
                        text.trim_end_matches(['D', 'L', 'd', 'l']).parse::<f64>().ok()
                    });
                    for pt in sizes.filter(|pt| *pt > 0.0 && *pt < SMALL_TEXT_PT) {
                        let text = format!("{name} {pt} pt");
                        if !small.contains(&text) {
                            small.push(text);
                        }
                    }
                }
            }
            if !small.is_empty() {
                out.push((
                    json!({"page": page.display_name, "visual": v.name}),
                    format!(
                        "texts too small to read ({}): set their font_size with visual.format",
                        small.join(", ")
                    ),
                ));
            }
        }
    }
    out
}

/// The error of an id no command has, for a caller that has `list_commands`.
pub(crate) fn unknown_command(id: &str) -> String {
    let (error, area) = unknown(id);
    match area {
        Some(a) => format!("{error} list_commands {{filter: \"{a}\"}} gives their parameters"),
        None => error,
    }
}

/// The error of an id no command has, with the ids closest to it (those of its last word, then
/// its area's), and the area when some are named.
pub(crate) fn unknown(id: &str) -> (String, Option<&str>) {
    let ids = || crate::COMMANDS.iter().map(|c| c.id);
    let (area, word) = id.rsplit_once('.').unwrap_or(("", id));
    let mut near: Vec<&str> = bicraft_visuals::suggest(id, ids()).into_iter().collect();
    let mut add = |found: &mut dyn Iterator<Item = &'static str>| {
        for c in found {
            if near.len() < MAX_IDS && !near.contains(&c) {
                near.push(c);
            }
        }
    };
    if !area.is_empty() && !word.is_empty() {
        add(&mut ids().filter(|c| c.starts_with(area) && c.contains(word)));
        // the commands that read or change an object of that kind
        for verb in ["summary", "get", "list", "set"] {
            add(&mut ids().filter(|c| c.split_once('.') == Some((area, verb))));
        }
    }
    let error = format!("unknown command `{id}` (see `list_commands`)");
    if near.is_empty() {
        return (error, None);
    }
    let near: Vec<String> = near.iter().map(|c| format!("`{c}`")).collect();
    (
        format!("{error}: did you mean {}?", near.join(", ")),
        Some(if area.is_empty() { word } else { area }),
    )
}
