//! The Performance analyzer's hooks in the data preview (ROADMAP review lot 14, `perf.rs`): the
//! visuals of a page evaluated afresh and timed ([`evaluate_page`]), the visuals the viewer
//! computes while a recording runs ([`viewed`]), and the DAX query text BIcraft writes for a
//! visual ([`query_text`]).
//!
//! Each visual evaluated so is traced: its query detail (`preview_eval_trace.rs`) lists the column
//! store's requests it made, and the aggregation tables that answered it (`preview_user_aggs.rs`).
//!
//! The times are BIcraft's own, read from a monotonic clock around its evaluator; they are never
//! compared with another product's. The query text says what BIcraft evaluates as a DAX query
//! (`SUMMARIZECOLUMNS` over the visual's grouping columns, its column filters as filter tables,
//! its top N filters as `TOPN` tables ranked under those, its measures and aggregations as named
//! expressions, and its measure and aggregation filters as a `FILTER` over the rows, evaluated
//! under the same filter tables); report, page, visual filters, slicer selections,
//! cross-filters and relative dates all reach it through [`filters::collect`]. View as roles are
//! not written: they apply to whatever the session evaluates, the copied text included. The
//! preview itself does not run that text, and what the text cannot say is listed in `notes`.

use bicraft_daxlang::{bracket, column_ref, text_literal};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::time::{Duration, Instant};

use bicraft_model::SemanticModel;
use bicraft_report::{FieldRef, Page, Report, Visual};
use serde_json::Value;

use super::filters::{self, Applied, CmpOp, Cond, Item, Operand, TextOp, Val};
use super::general::trace::Trace;
use super::{PreviewLimits, State, agg_label, at_drill_level, compute, status};
use crate::Session;

/// Longest query text written; a longer one is left out with a note.
const MAX_QUERY_BYTES: usize = 1 << 20;
/// Column-store requests kept in the query detail of one recorded visual.
pub(super) const MAX_REQUESTS: usize = 500;

/// The query text of a visual, or why there is none, with what it leaves out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct QueryText {
    pub text: Option<String>,
    pub notes: Vec<String>,
}

/// One visual evaluated and timed.
#[derive(Debug, Clone)]
pub(crate) struct Timed {
    pub visual: String,
    pub visual_type: Option<String>,
    pub elapsed: Duration,
    pub data: Value,
    pub query: QueryText,
    /// The query detail (`preview_eval_trace.rs`): BIcraft's column-store requests and the rest
    /// of its evaluation.
    pub detail: Option<Value>,
}

/// Evaluates the visuals of `page` of `report` (the one named `only`, when given) afresh, without
/// the result cache, each timed on its own; visuals without fields are left out, as the viewer
/// leaves them. The decoded columns stay cached: the times are those of a warm store.
pub(crate) fn evaluate_page(
    s: &Session,
    report: &Report,
    page: &Page,
    only: Option<&str>,
    limits: &PreviewLimits,
) -> Vec<Timed> {
    // (taken before anything is timed, unless the sources may answer without it)
    let mut st = (!super::rls::groups::may(s)).then(|| s.preview.acquire(s));
    let now = limits.now.floor();
    let mut out = Vec::new();
    for v in &page.visuals {
        if v.fields.is_empty() || only.is_some_and(|o| o != v.name) {
            continue;
        }
        let applied = filters::collect(report, page, v, now);
        let drilled = at_drill_level(v);
        let v = drilled.as_ref().unwrap_or(v);
        let mut trace = None;
        let mut run = |st: &mut State| {
            st.trace = Some(Trace::capped(MAX_REQUESTS));
            let d = compute(s, st, v, &applied, limits);
            trace = st.trace.take();
            d
        };
        let start = Instant::now();
        let data = match catch_unwind(AssertUnwindSafe(|| {
            super::rls::groups::answer(s, v, &applied, &mut run)
                .unwrap_or_else(|| run(st.get_or_insert_with(|| s.preview.acquire(s))))
        })) {
            Ok(d) => d,
            Err(_) => status("error", crate::refusal::FAULT_IN_VIEW),
        };
        let elapsed = start.elapsed();
        let detail = trace.map(|t| t.to_json(Some(elapsed)));
        let detail = super::user_aggs::into_detail(detail, &data);
        out.push(Timed {
            visual: v.name.clone(),
            visual_type: v.visual_type.clone(),
            elapsed,
            data,
            query: query_text(v, &applied, s.model.as_ref()),
            detail,
        });
    }
    out
}

/// A visual the viewer just computed (not answered from the cache) for `page`, or the whole result
/// `visual.rows` evaluates for its windows ([`super::visual_window`]), as `cause` says: recorded
/// when a recording runs. Cheap when none does.
pub(super) fn viewed(
    s: &Session,
    (page, cause): (&Page, crate::perf::Cause),
    v: &Visual,
    applied: &Applied,
    data: &Value,
    elapsed: Duration,
    detail: Option<Value>,
) {
    if !s.perf.recording() {
        return;
    }
    let t = Timed {
        visual: v.name.clone(),
        visual_type: v.visual_type.clone(),
        elapsed,
        data: data.clone(),
        query: query_text(v, applied, s.model.as_ref()),
        detail: super::user_aggs::into_detail(detail, data),
    };
    s.perf.record(&page.name, cause, t);
}

/// The DAX query BIcraft evaluates for visual `v` under `applied`.
pub(super) fn query_text(v: &Visual, applied: &Applied, model: Option<&SemanticModel>) -> QueryText {
    let mut notes = Vec::new();
    let mut groups: Vec<String> = Vec::new();
    let mut values: Vec<(String, String)> = Vec::new();
    for b in &v.fields {
        match &b.field {
            FieldRef::Column { table, column } => {
                let c = column_ref(table, column);
                if !groups.contains(&c) {
                    groups.push(c);
                }
            }
            FieldRef::Measure { table: _, measure } => {
                values.push((
                    b.display_name.clone().unwrap_or_else(|| measure.clone()),
                    bracket(measure),
                ));
            }
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => match agg_function(function) {
                Some(f) => {
                    let name = b
                        .display_name
                        .clone()
                        .unwrap_or_else(|| format!("{} of {column}", agg_label(function)));
                    values.push((name, format!("CALCULATE({f}({}))", column_ref(table, column))));
                }
                None => notes.push(format!(
                    "the aggregation `{function}` of {table}[{column}] is not written"
                )),
            },
            FieldRef::Other { .. } => notes.push(format!(
                "a field of role {} (an expression or a hierarchy level) is not written",
                b.role
            )),
        }
    }
    if groups.is_empty() && values.is_empty() {
        notes.push("the visual has no field the query reads".into());
        return QueryText { text: None, notes };
    }
    // as the evaluator plans them (`preview::plan`): column conditions are filter tables, top N
    // filters are ranked under them, measure and aggregation conditions keep the visual's rows
    let mut defines: Vec<String> = Vec::new();
    let mut tops: Vec<&filters::TopN> = Vec::new();
    let mut row_conds: Vec<String> = Vec::new();
    let mut on_measures: Vec<Cond> = Vec::new();
    for item in &applied.items {
        match item {
            Item::Cond(c) => {
                let ops = c.operands();
                let cols = ops.iter().filter(|o| matches!(o, Operand::Col { .. })).count();
                if cols == ops.len() {
                    match filter_table(c, model) {
                        Some(t) => defines.push(t),
                        None => notes.push("a column filter is not written".into()),
                    }
                } else if cols == 0 {
                    match predicate(c) {
                        Some(p) => {
                            row_conds.push(p);
                            on_measures.push(c.clone());
                        }
                        None => notes
                            .push("a filter on an aggregation BIcraft does not write: not written".into()),
                    }
                } else {
                    notes.push("not applied by BIcraft: a condition mixing columns and measures".into());
                }
            }
            Item::TopN(t) => tops.push(t),
        }
    }
    let filter_names: Vec<String> = (0..defines.len()).map(|i| format!("__Filter{i}")).collect();
    let mut top_defines: Vec<String> = Vec::new();
    for t in tops {
        match top_table(t, &filter_names) {
            Some(d) => top_defines.push(d),
            None => notes.push(format!(
                "the top {} filter on {}[{}] is not written",
                t.n, t.table, t.column
            )),
        }
    }
    for why in &applied.ignored {
        notes.push(format!("not applied by BIcraft: {why}"));
    }
    let mut text = String::new();
    if !defines.is_empty() || !top_defines.is_empty() {
        text.push_str("DEFINE\n");
        for (i, d) in defines.iter().enumerate() {
            text.push_str(&format!("\tVAR __Filter{i} = {d}\n"));
        }
        for (i, d) in top_defines.iter().enumerate() {
            text.push_str(&format!("\tVAR __TopN{i} = {d}\n"));
        }
    }
    let mut all_filters = filter_names;
    all_filters.extend((0..top_defines.len()).map(|i| format!("__TopN{i}")));
    // under the visual's filters: a row's grouping by context transition, the filter tables kept beside it
    let under = |test: String, filters: &[String]| match filters {
        [] => test,
        _ => {
            let keep: Vec<String> = filters.iter().map(|f| format!("KEEPFILTERS({f})")).collect();
            format!("CALCULATE({test}, {})", keep.join(", "))
        }
    };
    // a condition that is on the groups of a matrix's rows filters the query by those it keeps
    // (`preview_untotalled.rs`), in the cells and in the totals
    let kept_by = super::untotalled::kept_by(v, &on_measures);
    let valued = one_valued(&kept_by.valued);
    if kept_by.lines && !row_conds.is_empty() {
        let list = |of: &[String]| [of, &all_filters].concat().join(", ");
        let mut given = all_filters.clone();
        if text.is_empty() {
            text.push_str("DEFINE\n");
        }
        if let Some(valued) = &valued {
            let test = under(valued.clone(), &all_filters);
            text.push_str(&format!(
                "\tVAR __Cells = FILTER(SUMMARIZECOLUMNS({}), {test})\n",
                list(&groups)
            ));
            given.push("__Cells".into());
        }
        let of_rows = |b: &&bicraft_report::FieldBinding| !b.role.eq_ignore_ascii_case("Columns");
        let mut rows: Vec<String> = Vec::new();
        for b in v.fields.iter().filter(of_rows) {
            if let FieldRef::Column { table, column } = &b.field
                && !rows.contains(&column_ref(table, column))
            {
                rows.push(column_ref(table, column));
            }
        }
        let test = under(std::mem::take(&mut row_conds).join(" && "), &given);
        text.push_str(&format!(
            "\tVAR __Rows = FILTER(SUMMARIZECOLUMNS({}), {test})\n",
            list(&rows)
        ));
        all_filters.push("__Rows".into());
    } else if let Some(valued) = valued.filter(|_| !row_conds.is_empty()) {
        row_conds = row_conds.into_iter().map(|c| format!("({c})")).collect();
        row_conds.push(format!("({valued})"));
    }
    let (indent, close) = if row_conds.is_empty() {
        text.push_str("EVALUATE\n\tSUMMARIZECOLUMNS(");
        ("\t\t", "\n\t)\n")
    } else {
        text.push_str("EVALUATE\n\tFILTER(\n\t\tSUMMARIZECOLUMNS(");
        ("\t\t\t", "\n\t\t),\n")
    };
    let mut args: Vec<String> = groups;
    args.extend(all_filters.iter().cloned());
    args.extend(values.iter().map(|(n, e)| format!("{}, {e}", text_literal(n))));
    for (i, a) in args.iter().enumerate() {
        text.push_str(if i == 0 { "\n" } else { ",\n" });
        text.push_str(indent);
        text.push_str(a);
    }
    text.push_str(close);
    if !row_conds.is_empty() {
        let cond = row_conds.join(" && ");
        let cond = under(cond, &all_filters);
        text.push_str(&format!("\t\t{cond}\n\t)\n"));
    }
    if text.len() > MAX_QUERY_BYTES {
        notes.push("the query text would be longer than 1 MiB: left out".into());
        return QueryText { text: None, notes };
    }
    QueryText {
        text: Some(text),
        notes,
    }
}

/// The value `f` of a visual as a DAX expression; `None`: a column, or a value that is not written.
pub(super) fn value_dax(f: &FieldRef) -> Option<String> {
    match f {
        FieldRef::Measure { measure, .. } => Some(bracket(measure)),
        FieldRef::Aggregation {
            table,
            column,
            function,
        } => agg_function(function).map(|f| format!("CALCULATE({f}({}))", column_ref(table, column))),
        _ => None,
    }
}

/// Whether one of `values` is not blank, as a DAX condition; `None`: one of them is not written, or there is none.
pub(super) fn one_valued(values: &[FieldRef]) -> Option<String> {
    let one = |f: &FieldRef| Some(format!("NOT(ISBLANK({}))", value_dax(f)?));
    let all = values.iter().map(one).collect::<Option<Vec<_>>>()?;
    (!all.is_empty()).then(|| all.join(" || "))
}

/// The DAX function of a PBIR aggregation (`Count` is a distinct count, `CountNonNull` counts the
/// non-blank values; the deviation and variance are the population forms the preview computes).
pub(super) fn agg_function(function: &str) -> Option<&'static str> {
    Some(match function {
        "Sum" => "SUM",
        "Avg" => "AVERAGE",
        "Count" => "DISTINCTCOUNT",
        "Min" => "MIN",
        "Max" => "MAX",
        "CountNonNull" => "COUNTA",
        "Median" => "MEDIAN",
        "StandardDeviation" => "STDEV.P",
        "Variance" => "VAR.P",
        _ => return None,
    })
}

/// A filter condition over columns as a filter table: `TREATAS` for a list of values, else
/// `FILTER` over the columns it reads, or, where one is read live from its source, the members a list of texts
/// keeps (`IN` takes `É` for `é`, which such a column keeps apart). `None` when it reads a measure or an aggregation.
fn filter_table(c: &Cond, model: Option<&SemanticModel>) -> Option<String> {
    let cols: Vec<String> = c
        .operands()
        .into_iter()
        .map(|o| match o {
            Operand::Col { table, column } => Some(column_ref(table, column)),
            _ => None,
        })
        .collect::<Option<_>>()?;
    if let Cond::In { exprs, rows } = c {
        let list = rows.iter().map(|r| tuple(r)).collect::<Vec<_>>().join(", ");
        let targets = exprs.iter().map(operand).collect::<Option<Vec<_>>>()?.join(", ");
        return Some(format!("TREATAS({{{list}}}, {targets})"));
    }
    let live = c.operands().into_iter().any(|o| match o {
        Operand::Col { table, .. } => model.is_some_and(|m| super::records::is_live(m, table)),
        _ => false,
    });
    if live {
        let mut each: Vec<String> = Vec::new();
        for c in &cols {
            if !each.contains(c) {
                each.push(c.clone());
            }
        }
        let all: Vec<String> = each.iter().map(|c| format!("ALL({c})")).collect();
        let base = match all.as_slice() {
            [one] => one.clone(),
            many => format!("CROSSJOIN({})", many.join(", ")),
        };
        if let Some(kept) = super::records::members_among(c, &base, Some(&each), 0) {
            return Some(kept);
        }
    }
    let table = match cols.as_slice() {
        [one] => format!("ALL({one})"),
        many => format!(
            "CROSSJOIN({})",
            many.iter()
                .map(|c| format!("ALL({c})"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    };
    Some(format!("FILTER({table}, {})", predicate(c)?))
}

/// A condition as a DAX boolean expression.
fn predicate(c: &Cond) -> Option<String> {
    Some(match c {
        Cond::In { exprs, rows } => {
            let left = match exprs.as_slice() {
                [one] => operand(one)?,
                many => format!(
                    "({})",
                    many.iter().map(operand).collect::<Option<Vec<_>>>()?.join(", ")
                ),
            };
            let list = rows.iter().map(|r| tuple(r)).collect::<Vec<_>>().join(", ");
            format!("{left} IN {{{list}}}")
        }
        Cond::Cmp { op, left, right } => {
            let l = operand(left)?;
            match (op, right) {
                (CmpOp::Eq, Val::Null) => format!("ISBLANK({l})"),
                _ => {
                    let o = match op {
                        CmpOp::Eq => "=",
                        CmpOp::Gt => ">",
                        CmpOp::Ge => ">=",
                        CmpOp::Lt => "<",
                        CmpOp::Le => "<=",
                    };
                    format!("{l} {o} {}", literal(right))
                }
            }
        }
        Cond::Text { op, left, right } => {
            let l = operand(left)?;
            let r = text_literal(right);
            match op {
                TextOp::Contains => format!("CONTAINSSTRING({l}, {r})"),
                TextOp::StartsWith => format!("LEFT({l}, {}) = {r}", right.chars().count()),
                TextOp::EndsWith => format!("RIGHT({l}, {}) = {r}", right.chars().count()),
            }
        }
        Cond::Not(c) => format!("NOT({})", predicate(c)?),
        Cond::And(a, b) => format!("({} && {})", predicate(a)?, predicate(b)?),
        Cond::Or(a, b) => format!("({} || {})", predicate(a)?, predicate(b)?),
    })
}

/// A top N filter as a filter table: the column's values ranked by the operand under the column
/// filters `filters`, blanks left out and ties kept (as the evaluator's `top_n`).
fn top_table(t: &filters::TopN, filters: &[String]) -> Option<String> {
    let by = operand(&t.by).filter(|_| !matches!(t.by, Operand::Col { .. }))?;
    let mut args = vec![column_ref(&t.table, &t.column)];
    args.extend(filters.iter().cloned());
    args.push(format!("\"__Rank\", {by}"));
    let order = if t.desc { "DESC" } else { "ASC" };
    Some(format!(
        "TOPN({}, SUMMARIZECOLUMNS({}), [__Rank], {order})",
        t.n,
        args.join(", ")
    ))
}

/// An operand as a DAX expression: a column, a measure, or an aggregation of a column.
fn operand(o: &Operand) -> Option<String> {
    match o {
        Operand::Col { table, column } => Some(column_ref(table, column)),
        Operand::Measure { name, .. } => Some(bracket(name)),
        Operand::Agg {
            table,
            column,
            function,
        } => agg_function(function).map(|f| format!("CALCULATE({f}({}))", column_ref(table, column))),
    }
}

/// One row of an `In` list: a value, or a tuple of values.
fn tuple(r: &[Val]) -> String {
    match r {
        [one] => literal(one),
        many => format!("({})", many.iter().map(literal).collect::<Vec<_>>().join(", ")),
    }
}

/// A value as a DAX literal.
fn literal(v: &Val) -> String {
    match v {
        Val::Null => "BLANK()".into(),
        Val::Num(x) if x.is_finite() => format!("{x}"),
        Val::Whole(n) => n.to_string(),
        Val::Num(_) => "BLANK()".into(),
        Val::Text(t) => text_literal(t),
        Val::Bool(true) => "TRUE".into(),
        Val::Bool(false) => "FALSE".into(),
        Val::Date(d) => date(*d),
    }
}

/// Days since 1899-12-30 as `DATE(y, m, d)`, plus `TIME(h, m, s)` when there is a time of day.
fn date(x: f64) -> String {
    if !x.is_finite() || x.abs() > 3_000_000.0 {
        return "BLANK()".into();
    }
    let days = x.floor();
    let secs = ((x - days) * 86_400.0).round() as i64;
    let (days, secs) = if secs >= 86_400 {
        (days as i64 + 1, secs - 86_400)
    } else {
        (days as i64, secs)
    };
    let (y, m, d) = bicraft_locale::calendar::civil_from_serial(days);
    if secs == 0 {
        format!("DATE({y}, {m}, {d})")
    } else {
        format!(
            "(DATE({y}, {m}, {d}) + TIME({}, {}, {}))",
            secs / 3600,
            (secs / 60) % 60,
            secs % 60
        )
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn query_text_escapes_names_and_values() {
        let v: Visual = serde_json::from_value(json!({
            "name": "v",
            "visual_type": "tableEx",
            "fields": [
                {"role": "Values", "field": {"kind": "column", "table": "O'Brien", "column": "a]b"}},
                {"role": "Values", "field": {"kind": "measure", "table": "O'Brien", "measure": "Say \"hi\""}, "display_name": "Q\"x"}
            ]
        }))
        .unwrap();
        let q = query_text(&v, &Applied::default(), None);
        let t = q.text.unwrap();
        assert!(t.contains("'O''Brien'[a]]b]"), "{t}");
        assert!(t.contains("\"Q\"\"x\", [Say \"hi\"]"), "{t}");
        let none: Visual = serde_json::from_value(json!({"name": "e"})).unwrap();
        let q = query_text(&none, &Applied::default(), None);
        assert!(q.text.is_none() && !q.notes.is_empty());
    }

    #[test]
    fn literals_and_predicates() {
        assert_eq!(literal(&Val::Date(45_322.0)), "DATE(2024, 1, 31)");
        assert_eq!(
            literal(&Val::Date(45_322.5)),
            "(DATE(2024, 1, 31) + TIME(12, 0, 0))"
        );
        assert_eq!(literal(&Val::Num(f64::NAN)), "BLANK()");
        assert_eq!(literal(&Val::Bool(true)), "TRUE");
        let c = Operand::Col {
            table: "T".into(),
            column: "C".into(),
        };
        let cond = Cond::Or(
            Box::new(Cond::Text {
                op: TextOp::StartsWith,
                left: c.clone(),
                right: "Bé".into(),
            }),
            Box::new(Cond::Not(Box::new(Cond::Cmp {
                op: CmpOp::Eq,
                left: c.clone(),
                right: Val::Null,
            }))),
        );
        assert_eq!(
            filter_table(&cond, None).unwrap(),
            "FILTER(ALL('T'[C]), (LEFT('T'[C], 2) = \"Bé\" || NOT(ISBLANK('T'[C]))))"
        );
        let m = Cond::Cmp {
            op: CmpOp::Gt,
            left: Operand::Measure {
                table: "T".into(),
                name: "M".into(),
            },
            right: Val::Num(1.0),
        };
        assert!(filter_table(&m, None).is_none());
    }
}
