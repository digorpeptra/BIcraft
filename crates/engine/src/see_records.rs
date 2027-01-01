//! `visual.records`: "See records" of a data point, as Power BI Desktop's right-click on a point
//! shows the rows behind it (docs/dev/mcp.md "Data view reads"). The point is what the renderer's hit
//! map gives a click (`[{c, v}]`: a data column of the visual and its value, as `view.interact`
//! `select` takes it); the rows are those of the table the visual summarizes (the table its first
//! measure's expression reads, [`measure_table`], else that measure's home table; else the table
//! of its first aggregated column, else of its first column; the rows of that measure's detail
//! rows expression when it has one)
//! under the point's values, computed by BIcraft's DAX evaluator as
//! `EVALUATE CALCULATETABLE('Table', <column> = <value>, …)`, so a value of a related table
//! filters through the model's relationships. A mark that stands for several points (a
//! histogram bin, a Venn set of BIcraft's visuals) sends them all as `points`: the rows of
//! every point, the `UNION` of one `CALCULATETABLE` per point.
//!
//! The report's, the page's and the visual's filters and the page's slicer selections (the
//! reader's, from the view state, as the visual shows them) are added to the query as filter
//! arguments ([`crate::preview::records`]): a filter on a measure keeps the visual's points it
//! keeps (over its grouping columns), a condition over several tables reads the other tables
//! through `RELATED`; what cannot be applied is listed in `not_applied`. When another visual's
//! selection cross-highlights the visual, its filters come from the highlight report (the
//! selection added): the rows of the highlighted part, `cross_highlight` naming the source.

use bicraft_model::NameCase;
use std::collections::HashSet;

use bicraft_daxlang::{column_ref, quote_table};
use bicraft_model::{DataType, SemanticModel};
use bicraft_report::FieldRef;
use serde_json::{Value, json};

use crate::Session;
use crate::params::allow;

/// Rows returned when `limit` is not given.
const DEFAULT_LIMIT: u64 = 1_000;
/// Most rows returned.
const MAX_LIMIT: u64 = 10_000;
/// Most points of one mark (the cap of a `view.interact` selection).
const MAX_POINTS: usize = 100_000;
/// Most points asked for one by one, each in its own `CALCULATETABLE`; past them, as a list of values.
const MAX_APART: usize = 200;
/// Most levels of measures followed to find the table a measure reads.
const MAX_MEASURE_DEPTH: usize = 8;
/// Most measures followed to find it.
const MAX_MEASURES: usize = 256;

/// A DAX literal of `v` for a column of type `ty` (`None`: a blank).
fn literal(v: &Value, ty: DataType) -> Result<Option<String>, String> {
    Ok(Some(match v {
        Value::Null => return Ok(None),
        Value::Bool(b) => if *b { "TRUE()" } else { "FALSE()" }.to_string(),
        Value::Number(n) if ty == DataType::String => format!("\"{n}\""),
        // (every digit of a long identifier: a double keeps 15)
        Value::Number(n) if n.is_i64() => n.to_string(),
        Value::Number(n) => {
            let x = n
                .as_f64()
                .filter(|x| x.is_finite())
                .ok_or("a point value is not a number")?;
            format!("{x}")
        }
        Value::String(s) if ty == DataType::DateTime => {
            let serial =
                crate::preview::filters::parse_as_of(s).map_err(|_| format!("`{s}` is not a date"))?;
            // the serial date: DAX reads a number as a date where a date is compared
            crate::preview::filters::date_dax(serial).ok_or_else(|| format!("`{s}` is not a date"))?
        }
        Value::String(s) => format!("\"{}\"", s.replace('"', "\"\"")),
        _ => return Err("a point value must be text, a number, true/false or null".into()),
    }))
}

/// A selected point.
type Point = Vec<crate::interact::Pv>;

/// A column, by its table and name, and what the mark clicked says of it.
type Clicked = ((String, String), String);

/// `points` in two: those asked for together as a list of values, when there are many, and those asked for
/// one by one (a list of values does not find a blank).
fn apart(points: &[Point]) -> (Vec<&Point>, Vec<&Point>) {
    let columns = |p: &Point| p.iter().map(|x| x.c).collect::<Vec<_>>();
    let first = points.first().map(columns).unwrap_or_default();
    let many = points.len() > MAX_APART;
    points
        .iter()
        .partition(|p| many && columns(p) == first && p.iter().all(|x| !x.value.is_null()))
}

/// The filter that keeps the values of `points`, all of the same columns.
fn values_of(points: &[&Point]) -> Result<Option<String>, String> {
    let Some(first) = points.first() else {
        return Ok(None);
    };
    let mut rows = Vec::with_capacity(points.len());
    for p in points {
        let of: Vec<String> = p
            .iter()
            .map(|x| Ok(literal(&x.value, x.ty)?.unwrap_or_else(|| "BLANK()".into())))
            .collect::<Result<_, String>>()?;
        rows.push(match of.as_slice() {
            [one] => one.clone(),
            _ => format!("({})", of.join(", ")),
        });
    }
    let columns: Vec<String> = first.iter().map(|x| column_ref(&x.table, &x.column)).collect();
    Ok(Some(format!(
        "TREATAS({{{}}}, {})",
        rows.join(", "),
        columns.join(", ")
    )))
}

/// The table a measure's rows come from: of the tables its expression reads (columns, tables;
/// else those of the measures it calls, a level at a time), the one from which `RELATED`
/// reaches most of the others (the many side), its home table on a tie, else the first by
/// name; `None` when it reads no table.
fn measure_table(model: &SemanticModel, measure: &str) -> Option<String> {
    use bicraft_dax::deps::{ObjectRef, expression_dependencies};
    let find = |name: &str| {
        model.tables.iter().find_map(|t| {
            t.measures
                .iter()
                .find(|m| m.name.same_name(name))
                .map(|m| (t.name.as_str(), m))
        })
    };
    let (home, _) = find(measure)?;
    let mut level: Vec<String> = vec![measure.to_string()];
    let mut seen: Vec<String> = level.clone();
    for _ in 0..MAX_MEASURE_DEPTH {
        let mut tables: Vec<String> = Vec::new();
        let mut next: Vec<String> = Vec::new();
        for name in &level {
            let Some((t, m)) = find(name) else { continue };
            for r in expression_dependencies(model, &m.expression, Some(t), false) {
                match r {
                    ObjectRef::Column { table, .. } | ObjectRef::Table { name: table } => {
                        if !tables.iter().any(|x| x.eq_ignore_ascii_case(&table)) {
                            tables.push(table);
                        }
                    }
                    ObjectRef::Measure { name, .. } => {
                        if !seen.iter().any(|x| x.eq_ignore_ascii_case(&name)) && seen.len() < MAX_MEASURES {
                            seen.push(name.clone());
                            next.push(name);
                        }
                    }
                    ObjectRef::RowFilter { .. } => {}
                }
            }
        }
        if !tables.is_empty() {
            tables.sort();
            let reach = |t: &str| {
                tables
                    .iter()
                    .filter(|o| !o.eq_ignore_ascii_case(t))
                    .filter(|o| crate::preview::records::reaches(model, t, o))
                    .count()
            };
            // most reached, then the home table, then the first by name (sorted, kept by max_by)
            return tables
                .iter()
                .rev()
                .max_by_key(|t| (reach(t), t.eq_ignore_ascii_case(home)))
                .cloned();
        }
        if next.is_empty() {
            return None;
        }
        level = next;
    }
    None
}

/// The value field the records follow: `chosen` (the clicked mark's measure), else the
/// visual's first measure.
fn value_field<'a>(v: &'a bicraft_report::Visual, chosen: Option<&'a FieldRef>) -> Option<&'a FieldRef> {
    chosen.or_else(|| {
        let drawn = v
            .fields
            .iter()
            .filter(|b| !b.role.eq_ignore_ascii_case("Tooltips"));
        drawn
            .chain(&v.fields)
            .map(|b| &b.field)
            .find(|f| matches!(f, FieldRef::Measure { .. }))
    })
}

/// The value field of `p.measure`: a data column of the visual (`c`, as a point's entries
/// count them: the fields at the visual's drill level) that holds a measure or an aggregated
/// column, or the name of a measure the visual shows.
fn chosen_measure(
    v: &bicraft_report::Visual,
    p: &Value,
    model: &SemanticModel,
) -> Result<Option<FieldRef>, String> {
    let value_like = |f: &FieldRef| matches!(f, FieldRef::Measure { .. } | FieldRef::Aggregation { .. });
    match p.get("measure") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(name)) => v
            .fields
            .iter()
            .map(|b| &b.field)
            .find(|f| matches!(f, FieldRef::Measure { measure, .. } if measure.eq_ignore_ascii_case(name)))
            .cloned()
            .map(Some)
            .ok_or_else(|| format!("visual `{}` shows no measure `{name}`", v.name)),
        Some(Value::Number(n)) => {
            let c = n
                .as_u64()
                .and_then(|c| usize::try_from(c).ok())
                .ok_or("`measure` must be a data column index or a measure's name")?;
            let f = crate::interact::data_field(v, c, Some(model))
                .ok_or_else(|| format!("the visual has no data column {c}"))?;
            if !value_like(&f) {
                return Err(format!(
                    "data column {c} is not a measure or an aggregated column"
                ));
            }
            Ok(Some(f))
        }
        Some(_) => Err("`measure` must be a data column index or a measure's name".into()),
    }
}

/// The detail rows expression of the measure the records follow ([`value_field`]), when it has
/// a non-empty one.
fn detail_expression(
    v: &bicraft_report::Visual,
    model: &SemanticModel,
    chosen: Option<&FieldRef>,
) -> Option<String> {
    let FieldRef::Measure { measure: name, .. } = value_field(v, chosen)? else {
        return None;
    };
    let m = model
        .tables
        .iter()
        .flat_map(|t| &t.measures)
        .find(|m| m.name.same_name(name))?;
    let e = m.extra.get("detailRowsDefinition")?.get("expression")?;
    // a TMSL expression may be an array of lines
    let text = match e {
        Value::String(s) => s.clone(),
        Value::Array(lines) => lines.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(
            "
",
        ),
        _ => return None,
    };
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// The table whose rows the visual summarizes: that of `chosen` (the clicked mark's measure or
/// aggregated column) when given, else of the visual's first measure, else of its first
/// aggregated column, else of its first column.
fn fact_table(
    v: &bicraft_report::Visual,
    model: &SemanticModel,
    chosen: Option<&FieldRef>,
) -> Option<String> {
    let home = |measure: &str, table: &str| {
        measure_table(model, measure)
            .or_else(|| {
                model
                    .tables
                    .iter()
                    .find(|t| t.measures.iter().any(|m| m.name.same_name(measure)))
                    .map(|t| t.name.clone())
            })
            .or_else(|| (!table.is_empty()).then(|| table.to_string()))
    };
    let fields = || chosen.into_iter().chain(v.fields.iter().map(|b| &b.field));
    let own = match chosen {
        Some(FieldRef::Measure { table, measure }) => home(measure, table),
        Some(FieldRef::Aggregation { table, .. }) => Some(table.clone()),
        _ => None,
    };
    own.or_else(|| {
        fields().find_map(|f| match f {
            FieldRef::Measure { table, measure } => home(measure, table),
            _ => None,
        })
    })
    .or_else(|| {
        fields().find_map(|f| match f {
            FieldRef::Aggregation { table, .. } => Some(table.clone()),
            _ => None,
        })
    })
    .or_else(|| {
        fields().find_map(|f| match f {
            FieldRef::Column { table, .. } => Some(table.clone()),
            _ => None,
        })
    })
    .and_then(|t| {
        model
            .tables
            .iter()
            .find(|x| x.name.eq_ignore_ascii_case(&t))
            .map(|x| x.name.clone())
    })
}

/// The value `pv` of a point as a filter argument.
fn holds(pv: &crate::interact::Pv, model: &SemanticModel) -> Result<String, String> {
    let col = column_ref(&pv.table, &pv.column);
    // (`=` takes `é` for `É` in a table read live, and the mark is of one of them)
    let text = pv.ty == DataType::String;
    let apart = text && crate::preview::records::is_live(model, &pv.table);
    Ok(match literal(&pv.value, pv.ty)? {
        Some(l) if apart => format!("TREATAS({{{l}}}, {col})"),
        Some(l) => format!("{col} = {l}"),
        None => format!("ISBLANK({col})"),
    })
}

/// What `points`, those of the mark clicked, say of each column: one filter argument, of any of their values.
fn clicked(points: &[Point], model: &SemanticModel) -> Result<Vec<Clicked>, String> {
    let Some(first) = points.first() else {
        return Ok(Vec::new());
    };
    let mut out = Vec::with_capacity(first.len());
    for pv in first {
        let same = |x: &&crate::interact::Pv| x.table == pv.table && x.column == pv.column;
        let values: Vec<_> = points.iter().filter_map(|p| p.iter().find(same)).collect();
        // (a point that says nothing of the column is of all its values)
        if values.len() < points.len() {
            continue;
        }
        let mut seen = HashSet::new();
        let (mut list, mut blank) = (Vec::new(), false);
        for v in values.iter().filter(|v| seen.insert(v.value.to_string())) {
            match literal(&v.value, v.ty)? {
                Some(l) => list.push(l),
                None => blank = true,
            }
        }
        let col = column_ref(&pv.table, &pv.column);
        let arg = match (seen.len(), blank) {
            (1, _) => holds(pv, model)?,
            (_, false) => format!("TREATAS({{{}}}, {col})", list.join(", ")),
            // (a list of values does not find a blank)
            (_, true) => format!("ISBLANK({col}) || {col} IN {{{}}}", list.join(", ")),
        };
        out.push(((pv.table.clone(), pv.column.clone()), arg));
    }
    Ok(out)
}

/// `visual.records`; see the module docs.
pub(crate) fn visual_records(s: &Session, p: &Value) -> Result<Value, String> {
    records_in(s, &s.interactions, p)
}

/// See records under a reader state of its own (`view.interact {action: "records"}`: a
/// viewer's state over a shared session).
pub(crate) fn records_in(s: &Session, view: &crate::Interactions, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["page", "visual", "point", "points", "measure", "limit", "sort"],
    )?;
    let sort = crate::query_preview::sort_param(p)?;
    let limit = match p.get("limit") {
        None | Some(Value::Null) => DEFAULT_LIMIT,
        Some(v) => v
            .as_u64()
            .filter(|n| (1..=MAX_LIMIT).contains(n))
            .ok_or_else(|| format!("`limit` must be a whole number from 1 to {MAX_LIMIT}"))?,
    };
    // the reader's own View as, as its snapshot is read under it
    let _view_as = crate::call_scope::view_as(view.view_as().cloned());
    let base = crate::report::report_ref(s)?;
    // the reader's state (slicer selections, cross-filters), as the visual shows it
    let effective = crate::interact::effective_shown(s, view, base);
    let report = effective.as_ref().map_or(base, |e| &e.data);
    let model = crate::commands::model(s)?;
    let (page, v) = crate::interact::find_visual(report, p)?;
    // a visual that needs an object the server's model roles hide says no more than its snapshot
    if s.conceals(v) {
        return Err(crate::snapshot::CONCEALED.into());
    }
    // a mark standing for several points (a histogram bin, a Venn set, a Sankey node of
    // BIcraft's visuals) sends them all as `points`, `point` the first: the rows of every one
    let mut points: Vec<Vec<crate::interact::Pv>> = Vec::new();
    let listed = crate::interact::points::listed(s, view, p)?;
    let p = listed.as_ref().unwrap_or(p);
    match p.get("points") {
        None | Some(Value::Null) => {}
        Some(list) => {
            let list = list
                .as_array()
                .ok_or("`points` must be an array of points ([{c, v}] each)")?;
            if list.len() > MAX_POINTS {
                return Err(format!("`points` holds at most {MAX_POINTS} points"));
            }
            let mut seen = HashSet::new();
            for (x, pv) in list
                .iter()
                .zip(crate::interact::resolve_points(v, list, Some(model))?)
            {
                if seen.insert(x.to_string()) {
                    points.push(pv);
                }
            }
        }
    }
    if let Some(pt) = p.get("point").filter(|x| !x.is_null()) {
        let pv = crate::interact::resolve_point(v, pt, Some(model))?;
        if !points.contains(&pv) {
            points.insert(0, pv);
        }
    }
    let point = points.first().cloned().unwrap_or_default();
    let chosen = chosen_measure(v, p, model)?;
    let table = fact_table(v, model, chosen.as_ref()).ok_or_else(|| {
        format!(
            "visual `{}` summarizes no table of the model: it has no records to show",
            v.name
        )
    })?;
    // each point's conditions, ANDed in its own CALCULATETABLE; several points: their union
    // (their rows are distinct, since two points differ on a column)
    let clicked = clicked(&points, model)?;
    let mut by_point: Vec<Vec<String>> = Vec::new();
    let (together, apart) = apart(&points);
    by_point.extend(values_of(&together)?.map(|x| vec![x]));
    if apart.len() > MAX_APART {
        return Err(format!(
            "the mark stands for more than {MAX_APART} points with a blank value: their records cannot be listed"
        ));
    }
    let mut met = HashSet::new();
    for pt in apart {
        let (mut conds, mut of_rows) = (Vec::new(), Vec::new());
        for pv in pt {
            let held = holds(pv, model)?;
            if crate::preview::records::filters_rows(model, &pv.table, &table) {
                of_rows.push(held.clone());
            }
            conds.push(held);
        }
        // (two points told apart by a column that does not filter the rows have the same ones)
        if met.insert(of_rows) {
            by_point.push(conds);
        }
    }
    if by_point.is_empty() {
        by_point.push(Vec::new());
    }
    // a visual another visual's selection cross-highlights: the rows of the highlighted part,
    // its filters taken from the highlight report (the selection added to them)
    let highlighted = effective.as_ref().and_then(|e| {
        let on = e
            .highlight_targets
            .iter()
            .any(|(pg, vis)| *pg == page.name && *vis == v.name);
        let hp = e.highlight.as_ref()?.pages.iter().find(|x| x.name == page.name)?;
        let hv = hp.visuals.iter().find(|x| x.name == v.name)?;
        on.then_some((e.highlight.as_ref()?, hp, hv))
    });
    let source = highlighted
        .as_ref()
        .and_then(|_| view.selection_source(&page.name).map(str::to_string));
    let (freport, fpage, fvisual) = highlighted.unwrap_or((report, page, v));
    let groups = grouping_columns(v, model);
    let scope = crate::preview::records::RecordScope {
        fact: &table,
        groups: &groups,
        model,
        clicked: &clicked,
    };
    let mut ctx = crate::preview::records::record_filters(
        freport,
        fpage,
        fvisual,
        crate::preview::filters::clock(s),
        &scope,
    );
    // (the query is BIcraft's own: where a reader held to a server's model roles may not know of a name in it, a
    // filter of the author reads what they hide, and the name is not told)
    let served = crate::call_scope::served_now().is_some();
    let told = |e: String| match served && e.starts_with(crate::preview::NOT_VALID) {
        true => crate::snapshot::CONCEALED.to_string(),
        false => e,
    };
    // a card's measure filters: its one value meets them, or the card is blank and has no rows
    let mut failed = false;
    for check in std::mem::take(&mut ctx.checks) {
        let q = format!("EVALUATE ROW(\"Keep\", {check})");
        match crate::preview::dax_evaluate(s, &json!({"query": q, "max_rows": 1})) {
            Ok(r) => {
                let keep = r
                    .pointer("/results/0/rows/0")
                    .and_then(Value::as_object)
                    .and_then(|row| row.values().next())
                    .is_some_and(|x| x.as_bool() == Some(true));
                failed |= !keep;
            }
            Err(e) => ctx.not_applied.push(format!(
                "a filter on the measure of a visual without grouping columns: {}",
                told(e)
            )),
        }
    }
    if failed {
        let first = model_table_columns(model, &table)
            .first()
            .map(|c| column_ref(&table, &c.name));
        match first {
            Some(c) => ctx.args.push(format!("FILTER(ALL({c}), FALSE())")),
            None => ctx.not_applied.push(format!(
                "the visual's measure filter fails, but `{table}` has no column to filter"
            )),
        }
    }
    let wrap = |rows: String| {
        let parts: Vec<String> = by_point
            .iter()
            .map(|conds| {
                let mut filters = conds.clone();
                filters.extend(ctx.args.iter().cloned());
                if filters.is_empty() {
                    rows.clone()
                } else {
                    format!("CALCULATETABLE({rows}, {})", filters.join(", "))
                }
            })
            .collect();
        match parts.as_slice() {
            [one] => format!("EVALUATE {one}"),
            _ => format!("EVALUATE UNION({})", parts.join(", ")),
        }
    };
    // the first measure's detail rows expression, when it has one: its rows instead of the table's
    let mut detail_rows = false;
    let mut query = String::new();
    let mut r = Err(String::new());
    if let Some(expr) = detail_expression(v, model, chosen.as_ref()) {
        let q = wrap(expr);
        match crate::preview::dax_evaluate(s, &json!({"query": q, "max_rows": limit})) {
            Ok(x) => {
                query = q;
                r = Ok(x);
                detail_rows = true;
            }
            Err(e) => ctx.not_applied.push(format!(
                "the measure's detail rows expression, which could not be evaluated: {}",
                told(e)
            )),
        }
    }
    if !detail_rows {
        query = wrap(quote_table(&table));
        r = crate::preview::dax_evaluate(s, &json!({"query": query, "max_rows": limit}));
    }
    // calculated columns the data does not hold (added in BIcraft, a literal table's): their
    // expressions computed row by row instead
    let has_calc = model_table_columns(model, &table)
        .iter()
        .any(|c| c.expression.is_some());
    if r.is_err() && has_calc && !detail_rows {
        // (a column the roles hide is not named)
        let secured = s.secured_model();
        let seen: Option<HashSet<String>> = secured.as_ref().map(|m| {
            let of = model_table_columns(m, &table);
            of.iter().map(|c| c.name.to_lowercase()).collect()
        });
        let cols: Vec<String> = model_table_columns(model, &table)
            .iter()
            .filter(|c| seen.as_ref().is_none_or(|s| s.contains(&c.name.to_lowercase())))
            .map(|c| {
                let value = match &c.expression {
                    Some(e) => format!("({e})"),
                    None => column_ref(&table, &c.name),
                };
                format!("\"{}\", {value}", c.name.replace('"', "\"\""))
            })
            .collect();
        let q = wrap(format!(
            "SELECTCOLUMNS({}, {})",
            quote_table(&table),
            cols.join(", ")
        ));
        if let Ok(v) = crate::preview::dax_evaluate(s, &json!({"query": q, "max_rows": limit})) {
            query = q;
            r = Ok(v);
        }
    }
    let mut r = r.map_err(told)?;
    // sorted over all the records before the row limit: the query again, ORDER BY that column
    if let Some((column, desc)) = &sort {
        let names: Vec<String> = r
            .pointer("/results/0/columns")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|c| c.get("name").and_then(Value::as_str).map(str::to_string))
            .collect();
        let key = names
            .iter()
            .find(|n| short_name(n).eq_ignore_ascii_case(column))
            .map(|n| match n.strip_suffix(']').and_then(|x| x.rsplit_once('[')) {
                Some((t, c)) if !t.is_empty() => column_ref(t, &c.replace("]]", "]")),
                _ => format!("[{}]", n.replace(']', "]]")),
            })
            .ok_or_else(|| format!("the records have no column `{column}` to sort on"))?;
        let q = format!("{query} ORDER BY {key} {}", if *desc { "DESC" } else { "ASC" });
        r = crate::preview::dax_evaluate(s, &json!({"query": q, "max_rows": limit})).map_err(told)?;
        query = q;
    }
    let res = r.pointer("/results/0").ok_or("the evaluator returned no table")?;
    let cols: Vec<String> = res
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|c| c.get("name").and_then(Value::as_str).map(str::to_string))
        .collect();
    let types: Vec<Value> = res
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| json!({"name": short_name(c.get("name").and_then(Value::as_str).unwrap_or("")), "data_type": c.get("type")}))
        .collect();
    let rows: Vec<Value> = res
        .get("rows")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|row| {
            Value::Array(
                cols.iter()
                    .map(|c| row.get(c).cloned().unwrap_or(Value::Null))
                    .collect(),
            )
        })
        .collect();
    Ok(json!({
        "page": page.name,
        "visual": v.name,
        "table": table,
        "detail_rows": detail_rows,
        "measure": match value_field(v, chosen.as_ref()) {
            Some(FieldRef::Measure { measure, .. }) => json!(measure),
            Some(FieldRef::Aggregation { table, column, function }) => {
                json!(format!("{function}({})", column_ref(table, column)))
            }
            _ => Value::Null,
        },
        "point": point.iter().map(|pv| json!({"table": pv.table, "column": pv.column, "value": pv.value})).collect::<Vec<_>>(),
        "points": points.len(),
        "query": query,
        "columns": types,
        "rows": rows,
        "row_count": res.get("row_count").cloned().unwrap_or(Value::Null),
        "truncated": res.get("truncated").cloned().unwrap_or(Value::Bool(false)),
        "filters_applied": if ctx.args.is_empty() { "point" } else { "point and filters" },
        "filters": ctx.args,
        "not_applied": ctx.not_applied,
        "cross_highlight": source,
        "sort": sort.map(|(column, desc)| json!({"column": column, "descending": desc})),
    }))
}

/// `Table[Column]` as the Data view names a column: `Column`.
fn short_name(n: &str) -> String {
    n.strip_suffix(']')
        .and_then(|x| x.rsplit_once('[').map(|(_, c)| c.replace("]]", "]")))
        .unwrap_or_else(|| n.to_string())
}

/// The visual's grouping columns (its columns outside the tooltips), as the model names them.
fn grouping_columns(v: &bicraft_report::Visual, model: &SemanticModel) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for b in &v.fields {
        let FieldRef::Column { table, column } = &b.field else {
            continue;
        };
        if b.role.eq_ignore_ascii_case("Tooltips") {
            continue;
        }
        let Some(t) = model.tables.iter().find(|t| t.name.same_name(table)) else {
            continue;
        };
        let Some(c) = t.columns.iter().find(|c| c.name.same_name(column)) else {
            continue;
        };
        let key = (t.name.clone(), c.name.clone());
        if !out.contains(&key) {
            out.push(key);
        }
    }
    out
}

/// The columns of table `name` (without the hidden row number).
fn model_table_columns<'m>(model: &'m SemanticModel, name: &str) -> Vec<&'m bicraft_model::Column> {
    model
        .tables
        .iter()
        .find(|t| t.name.same_name(name))
        .map(|t| t.columns.iter().filter(|c| !c.is_row_number()).collect())
        .unwrap_or_default()
}
