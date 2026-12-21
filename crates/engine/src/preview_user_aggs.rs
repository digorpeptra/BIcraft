//! Visuals answered from user-defined aggregations (docs/formats/model-objects.md, "Aggregation
//! hits"): before a visual's detail table is read, each of its values (fields and the measures
//! and aggregations its filters test) is matched with the aggregation tables that summarize it
//! (`table.set_aggregations`, `user_aggs.rs`), the highest precedence first.
//!
//! Role: evaluate visual aggregation
//!
//! An aggregation table can answer at the visual's grain when every column the visual groups,
//! sorts or filters by is a column of a table the aggregation table reaches through active
//! many-to-one regular relationships (a relationship-based hit; the value's detail table reaches
//! it too), or a detail column one of its Group by columns maps (a GroupBy-based hit: the column is
//! read from the aggregation table instead). A value is covered when it is `SUM`, `MIN`, `MAX`,
//! `COUNT` or `COUNTA` of a detail column with that summarization, `COUNTROWS` of the detail table
//! with Count table rows, `AVERAGE` with both a Sum and a Count of the column (Sum over Count), or
//! `DISTINCTCOUNT` of a column a Group by column maps; the visual's implicit aggregations
//! likewise. Learn decides each subquery on its own, so one value may hit while another reads the
//! detail table; a GroupBy-based hit reads the group columns from the aggregation table, which no
//! longer filter the detail table, so it is taken only when that table covers every value. A
//! measure another value the aggregation does not cover refers to keeps its detail expression.
//! View as roles read the detail table (Learn: roles must filter both tables; BIcraft does not
//! check that yet).
//!
//! A hit evaluates a copy of the model where each covered measure's expression reads the
//! aggregation table and each covered implicit aggregation reads a hidden measure of it, on a
//! state of its own (`preview_dq.rs` `isolated`), through the DirectQuery path, so values left
//! to the detail table are still sent to its source as today. The visual's data then holds an
//! `aggregations` note: the tables that answered, each value's table or why it missed, and why
//! each table could not answer; the Performance analyzer's query detail carries the same note.

use std::sync::Arc;

use bicraft_dax::ast::Expr;
use bicraft_model::{Measure, Relationship, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use super::filters::{Applied, Cond, Item, Operand};
use super::store::model_table;
use super::{PreviewLimits, State, agg_label, dq};
use crate::Session;
use crate::edit::{dax_column, dax_measure};
use crate::storage_mode::table_mode;
use crate::user_aggs::{Mapping, mapping_of};

/// Prefix of the hidden measures a hit adds to the copy.
const HIDDEN: &str = "bicraft_agg_";
/// Longest relationship chain followed from a table.
const MAX_HOPS: usize = 8;
/// Most measures followed when finding what an uncovered measure refers to.
const MAX_FOLLOWED: usize = 10_000;

/// An aggregation table and its mappings.
struct AggTable<'m> {
    table: &'m Table,
    precedence: i64,
    maps: Vec<(&'m str, Mapping)>,
}

impl AggTable<'_> {
    /// The aggregation column mapping `summ` of `detail[column]` (`column` `None`: Count table
    /// rows).
    fn column(&self, summ: &str, detail: &str, column: Option<&str>) -> Option<&str> {
        self.maps.iter().find_map(|(c, m)| {
            let same_col = match (column, m.base_column.as_deref()) {
                (None, None) => true,
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => false,
            };
            (m.summarization == summ && same_col && m.base_table.eq_ignore_ascii_case(detail)).then_some(*c)
        })
    }

    fn is_detail(&self, table: &str) -> bool {
        self.maps
            .iter()
            .any(|(_, m)| m.base_table.eq_ignore_ascii_case(table))
    }
}

/// The aggregation tables of `model`, highest precedence first (model order on ties).
fn agg_tables(model: &SemanticModel) -> Vec<AggTable<'_>> {
    let mut out: Vec<AggTable<'_>> = model
        .tables
        .iter()
        .filter_map(|t| {
            let maps: Vec<(&str, Mapping)> = t
                .columns
                .iter()
                .filter_map(|c| Some((c.name.as_str(), c.extra.get("alternateOf").and_then(mapping_of)?)))
                .collect();
            (!maps.is_empty()).then(|| AggTable {
                table: t,
                precedence: t
                    .extra
                    .get("alternateSourcePrecedence")
                    .and_then(Value::as_i64)
                    .unwrap_or(0),
                maps,
            })
        })
        .collect();
    out.sort_by_key(|a| std::cmp::Reverse(a.precedence));
    out
}

/// What a value aggregates: `func` of `table[column]` (`column` `None`: `COUNTROWS(table)`).
#[derive(Debug, Clone)]
struct Simple {
    func: &'static str,
    table: String,
    column: Option<String>,
}

/// A measure's expression when it is one aggregation of one column, or `COUNTROWS` of a table.
fn simple_measure(expr: &str) -> Option<Simple> {
    let (Some(Expr::Call { name, args, .. }), diags) = bicraft_dax::parse_expression(expr) else {
        return None;
    };
    if !diags.is_empty() {
        return None;
    }
    let func = match name.to_ascii_uppercase().as_str() {
        "SUM" => "sum",
        "MIN" => "min",
        "MAX" => "max",
        "COUNT" | "COUNTA" => "count",
        "AVERAGE" => "average",
        "DISTINCTCOUNT" => "distinct",
        "COUNTROWS" => "rows",
        _ => return None,
    };
    match (func, args.as_slice()) {
        ("rows", [Some(Expr::Name { name: t, .. })]) => Some(Simple {
            func,
            table: t.clone(),
            column: None,
        }),
        (
            f,
            [
                Some(Expr::Column {
                    table: Some(t),
                    name: c,
                    variation: None,
                    ..
                }),
            ],
        ) if f != "rows" => Some(Simple {
            func,
            table: t.clone(),
            column: Some(c.clone()),
        }),
        _ => None,
    }
}

/// An implicit aggregation's function (PBIR code name) as a [`Simple`] function.
fn implicit(function: &str) -> Option<&'static str> {
    Some(match function {
        "Sum" => "sum",
        "Min" => "min",
        "Max" => "max",
        "CountNonNull" => "count",
        "Avg" => "average",
        "Count" => "distinct",
        _ => return None,
    })
}

/// The DAX expression over aggregation table `a` that answers `v`, if `a` covers it.
fn answer(a: &AggTable<'_>, v: &Simple) -> Option<String> {
    let t = &a.table.name;
    let col = v.column.as_deref();
    let summed = |c: &str| format!("SUM({})", dax_column(t, c));
    match v.func {
        "sum" | "min" | "max" => {
            let c = a.column(v.func, &v.table, col)?;
            Some(format!("{}({})", v.func.to_ascii_uppercase(), dax_column(t, c)))
        }
        // DAX counts no value as blank, not 0
        "count" => {
            let s = summed(a.column("count", &v.table, col)?);
            Some(format!("IF({s} = 0, BLANK(), {s})"))
        }
        "rows" => Some(summed(a.column("countTableRows", &v.table, None)?)),
        "average" => {
            let s = summed(a.column("sum", &v.table, col)?);
            let n = summed(a.column("count", &v.table, col)?);
            Some(format!("DIVIDE({s}, {n})"))
        }
        "distinct" => {
            let c = a.column("groupBy", &v.table, col)?;
            Some(format!("DISTINCTCOUNT({})", dax_column(t, c)))
        }
        _ => None,
    }
}

/// The table one step from `from` across `r`, when `r` is active and `from` is on its many side
/// (or either side of a one-to-one relationship).
fn one_side<'a>(r: &'a Relationship, from: &str) -> Option<&'a str> {
    if !r.is_active {
        return None;
    }
    let card = |c: &Option<String>, dflt: &str| c.as_deref().unwrap_or(dflt).to_ascii_lowercase();
    let (fc, tc) = (card(&r.from_cardinality, "many"), card(&r.to_cardinality, "one"));
    if r.from_table.eq_ignore_ascii_case(from) && tc == "one" && (fc == "many" || fc == "one") {
        return Some(&r.to_table);
    }
    if r.to_table.eq_ignore_ascii_case(from) && fc == "one" && (tc == "many" || tc == "one") {
        return Some(&r.from_table);
    }
    None
}

/// Whether `to` is reached from `from` through active many-to-one relationships; with `regular`,
/// only relationships between tables of storage modes that make them regular (Learn: Import with
/// Import or Dual, DirectQuery with DirectQuery or Dual, Dual with Dual).
fn reaches(model: &SemanticModel, from: &str, to: &str, regular: bool) -> bool {
    let mut seen: Vec<String> = vec![from.to_lowercase()];
    let mut todo: Vec<(String, usize)> = vec![(from.to_string(), 0)];
    while let Some((cur, hops)) = todo.pop() {
        if cur.eq_ignore_ascii_case(to) {
            return true;
        }
        if hops >= MAX_HOPS {
            continue;
        }
        for r in &model.relationships {
            let Some(next) = one_side(r, &cur) else {
                continue;
            };
            if seen.iter().any(|x| x.eq_ignore_ascii_case(next)) {
                continue;
            }
            if regular {
                let mode = |n: &str| model_table(model, n).map(|t| table_mode(model, t));
                let (Some(a), Some(b)) = (mode(&cur), mode(next)) else {
                    continue;
                };
                if crate::storage_mode::limited(a, b) {
                    continue;
                }
            }
            seen.push(next.to_lowercase());
            todo.push((next.to_string(), hops.saturating_add(1)));
        }
    }
    false
}

/// Columns as `(table, column)`.
type Cols = Vec<(String, String)>;
/// A detail column read from an aggregation table's Group by column: `(detail table, detail
/// column, aggregation column)`.
type GroupSwap<'a> = (String, String, &'a str);

/// One value of the visual: a field or a filter's operand that aggregates.
#[derive(Debug, Clone)]
enum Kind {
    /// A model measure, by its table and name.
    Measure { table: String, name: String },
    /// An implicit aggregation (`function`: PBIR code name).
    Implicit {
        table: String,
        column: String,
        function: String,
    },
}

#[derive(Debug, Clone)]
struct ValueRef {
    kind: Kind,
    /// What it aggregates, when it is one aggregation BIcraft can match.
    simple: Option<Simple>,
    /// The name the note gives it.
    label: String,
}

/// Whether two values read the same measure or the same implicit aggregation.
fn same_kind(a: &Kind, b: &Kind) -> bool {
    match (a, b) {
        (Kind::Measure { name: a, .. }, Kind::Measure { name: b, .. }) => a.eq_ignore_ascii_case(b),
        (
            Kind::Implicit {
                table: t1,
                column: c1,
                function: f1,
            },
            Kind::Implicit {
                table: t2,
                column: c2,
                function: f2,
            },
        ) => t1.eq_ignore_ascii_case(t2) && c1.eq_ignore_ascii_case(c2) && f1 == f2,
        _ => false,
    }
}

fn find_measure<'m>(model: &'m SemanticModel, name: &str) -> Option<(&'m Table, &'m Measure)> {
    model
        .tables
        .iter()
        .find_map(|t| Some((t, t.measures.iter().find(|m| m.name.eq_ignore_ascii_case(name))?)))
}

fn value_of(model: &SemanticModel, k: Kind) -> ValueRef {
    match &k {
        Kind::Measure { name, .. } => ValueRef {
            simple: find_measure(model, name).and_then(|(_, m)| simple_measure(&m.expression)),
            label: name.clone(),
            kind: k,
        },
        Kind::Implicit {
            table,
            column,
            function,
        } => ValueRef {
            simple: implicit(function).map(|func| Simple {
                func,
                table: table.clone(),
                column: Some(column.clone()),
            }),
            label: format!("{} of {column}", agg_label(function)),
            kind: k,
        },
    }
}

/// Adds the value an operand reads, if it aggregates.
fn push_operand(model: &SemanticModel, o: &Operand, values: &mut Vec<ValueRef>) {
    let k = match o {
        Operand::Col { .. } => return,
        Operand::Measure { table, name } => Kind::Measure {
            table: table.clone(),
            name: name.clone(),
        },
        Operand::Agg {
            table,
            column,
            function,
        } => Kind::Implicit {
            table: table.clone(),
            column: column.clone(),
            function: function.clone(),
        },
    };
    if !values.iter().any(|v| same_kind(&v.kind, &k)) {
        values.push(value_of(model, k));
    }
}

/// The columns the visual groups, sorts or filters by, and its values; `Err`: a field BIcraft
/// does not match with aggregations.
fn read_visual(
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
) -> Result<(Cols, Vec<ValueRef>), &'static str> {
    let mut cols: Vec<(String, String)> = Vec::new();
    let add_col = |t: &str, c: &str, cols: &mut Vec<(String, String)>| {
        if !cols
            .iter()
            .any(|(a, b)| a.eq_ignore_ascii_case(t) && b.eq_ignore_ascii_case(c))
        {
            cols.push((t.to_string(), c.to_string()));
        }
    };
    let mut values: Vec<ValueRef> = Vec::new();
    for b in &v.fields {
        match &b.field {
            FieldRef::Column { table, column } => {
                add_col(table, column, &mut cols);
                if let Some(sort) = model_table(model, table)
                    .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)))
                    .and_then(|c| c.sort_by_column.as_deref())
                {
                    add_col(table, sort, &mut cols);
                }
            }
            FieldRef::Measure { table, measure } => push_operand(
                model,
                &Operand::Measure {
                    table: table.clone(),
                    name: measure.clone(),
                },
                &mut values,
            ),
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => push_operand(
                model,
                &Operand::Agg {
                    table: table.clone(),
                    column: column.clone(),
                    function: function.clone(),
                },
                &mut values,
            ),
            FieldRef::Other { .. } => return Err("a hierarchy or expression field"),
        }
    }
    for it in &applied.items {
        match it {
            Item::Cond(c) => {
                for o in c.operands() {
                    match o {
                        Operand::Col { table, column } => add_col(table, column, &mut cols),
                        _ => push_operand(model, o, &mut values),
                    }
                }
            }
            Item::TopN(t) => {
                add_col(&t.table, &t.column, &mut cols);
                push_operand(model, &t.by, &mut values);
            }
        }
    }
    Ok((cols, values))
}

/// How aggregation table `a` reads the columns `cols` at the visual's grain: the detail columns
/// it reads from its Group by columns (`(detail table, detail column, aggregation column)`), or
/// why it cannot.
fn grain<'a>(
    model: &SemanticModel,
    a: &'a AggTable<'_>,
    cols: &[(String, String)],
) -> Result<Vec<GroupSwap<'a>>, String> {
    let mut swaps = Vec::new();
    for (t, c) in cols {
        if t.eq_ignore_ascii_case(&a.table.name) {
            continue;
        }
        if let Some(g) = a.column("groupBy", t, Some(c)) {
            swaps.push((t.clone(), c.clone(), g));
            continue;
        }
        if !a.is_detail(t) && reaches(model, &a.table.name, t, true) {
            continue;
        }
        return Err(format!(
            "{} groups or filters by {}, which it neither groups by nor reaches through regular \
             many-to-one relationships",
            a.table.name,
            dax_column(t, c)
        ));
    }
    Ok(swaps)
}

/// Whether value `v` over its detail table is filtered by every column of `cols` that
/// aggregation table `a` reaches through relationships (the detail table reaches it too).
fn same_filters(model: &SemanticModel, a: &AggTable<'_>, v: &Simple, cols: &[(String, String)]) -> bool {
    cols.iter().all(|(t, _)| {
        t.eq_ignore_ascii_case(&a.table.name)
            || a.is_detail(t) && t.eq_ignore_ascii_case(&v.table)
            || reaches(model, &v.table, t, false)
    })
}

/// The measures `names` refer to, directly or through other measures (by `[name]` in their
/// expressions), `names` included.
fn referred(model: &SemanticModel, names: &[String]) -> Vec<String> {
    let mut out: Vec<String> = names.to_vec();
    let mut i = 0;
    while let Some(n) = out.get(i).cloned() {
        i = i.saturating_add(1);
        if i > MAX_FOLLOWED {
            break;
        }
        let Some((_, m)) = find_measure(model, &n) else {
            continue;
        };
        let text = m.expression.to_lowercase();
        for x in model.tables.iter().flat_map(|t| t.measures.iter()) {
            if !out.iter().any(|o| o.eq_ignore_ascii_case(&x.name))
                && text.contains(&dax_measure(&x.name).to_lowercase())
            {
                out.push(x.name.clone());
            }
        }
    }
    out
}

/// Where each value of a visual is answered: the index of its aggregation table, or why not.
struct Plan {
    answers: Vec<Result<(usize, String), String>>,
    /// The Group by swaps of a GroupBy-based hit, from the one table that answers every value.
    swaps: Vec<(String, String, String)>,
    /// Why each aggregation table that answered nothing could not answer at the visual's grain.
    reasons: Vec<String>,
}

fn plan(
    model: &SemanticModel,
    aggs: &[AggTable<'_>],
    cols: &[(String, String)],
    values: &[ValueRef],
) -> Plan {
    let mut answers: Vec<Option<(usize, String)>> = vec![None; values.len()];
    let mut reasons = Vec::new();
    let mut swaps_out = Vec::new();
    for (ai, a) in aggs.iter().enumerate() {
        let swaps = match grain(model, a, cols) {
            Ok(s) => s,
            Err(e) => {
                reasons.push(e);
                continue;
            }
        };
        let covers = |v: &ValueRef| {
            let s = v.simple.as_ref()?;
            if !swaps.is_empty() && !a.is_detail(&s.table) {
                return None;
            }
            if !same_filters(model, a, s, cols) {
                return None;
            }
            answer(a, s)
        };
        if !swaps.is_empty() {
            // the group columns read from this table no longer filter the detail table
            if answers.iter().any(Option::is_some) {
                reasons.push(format!(
                    "{} groups by detail columns and another aggregation table answers some values",
                    a.table.name
                ));
                continue;
            }
            let all: Option<Vec<String>> = values.iter().map(covers).collect();
            match all {
                Some(exprs) if !values.is_empty() => {
                    answers = exprs.into_iter().map(|e| Some((ai, e))).collect();
                    swaps_out = swaps.into_iter().map(|(t, c, g)| (t, c, g.to_string())).collect();
                    break;
                }
                _ => {
                    reasons.push(format!(
                        "{} groups by detail columns and does not answer every value of the visual",
                        a.table.name
                    ));
                    continue;
                }
            }
        }
        let mut any = false;
        for (slot, v) in answers.iter_mut().zip(values) {
            if slot.is_none()
                && let Some(e) = covers(v)
            {
                *slot = Some((ai, e));
                any = true;
            }
        }
        if !any {
            reasons.push(format!("{} answers none of the visual's values", a.table.name));
        }
    }
    let answers = answers
        .into_iter()
        .zip(values)
        .map(|(a, v)| {
            a.ok_or_else(|| match &v.simple {
                None => format!(
                    "{} is not SUM, MIN, MAX, COUNT, AVERAGE or DISTINCTCOUNT of a column or \
                     COUNTROWS of a table",
                    v.label
                ),
                Some(_) => format!(
                    "no aggregation table summarizes {} at the visual's grain",
                    v.label
                ),
            })
        })
        .collect();
    Plan {
        answers,
        swaps: swaps_out,
        reasons,
    }
}

/// The visual's data with the `aggregations` note: from the aggregation tables when some value
/// is covered, else from the detail table as without aggregations. `None`: the model has no
/// aggregation table whose detail table the visual reads (nothing changes).
pub(super) fn compute(
    s: &Session,
    st: &mut State,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Option<Value> {
    if st.dq_model.is_some() {
        return None;
    }
    let model = s.model.as_ref()?;
    let aggs = agg_tables(model);
    if aggs.is_empty() {
        return None;
    }
    let read = read_visual(model, v, applied);
    let detail_of = |t: &str| aggs.iter().any(|a| a.is_detail(t));
    // only visuals whose values read a detail table get the note
    let relevant = match &read {
        Ok((_, values)) => values.iter().any(|x| match (&x.simple, &x.kind) {
            (Some(s), _) => detail_of(&s.table),
            (None, Kind::Measure { table, .. }) => detail_of(table),
            (None, Kind::Implicit { table, .. }) => detail_of(table),
        }),
        Err(_) => v.fields.iter().any(|b| match &b.field {
            FieldRef::Measure { table, .. } | FieldRef::Aggregation { table, .. } => detail_of(table),
            _ => false,
        }),
    };
    if !relevant {
        return None;
    }
    let miss = |st: &mut State, why: Vec<String>| {
        let mut d = dq::compute(s, st, v, applied, limits);
        if let Some(o) = d.as_object_mut() {
            o.insert(
                "aggregations".into(),
                json!({"hit": false, "tables": [], "values": [], "reasons": why}),
            );
        }
        d
    };
    let (cols, values) = match read {
        Ok(x) => x,
        Err(e) => return Some(miss(st, vec![format!("the visual has {e}")])),
    };
    if st.security.is_some() || st.user.is_some() {
        return Some(miss(
            st,
            vec!["View as roles apply: BIcraft reads the detail table under roles".into()],
        ));
    }
    let mut p = plan(model, &aggs, &cols, &values);
    // a measure a value read from the detail table refers to keeps its detail expression
    let uncovered: Vec<String> = values
        .iter()
        .zip(&p.answers)
        .filter_map(|(x, a)| match (&x.kind, a) {
            (Kind::Measure { name, .. }, Err(_)) => Some(name.clone()),
            _ => None,
        })
        .collect();
    if !uncovered.is_empty() && p.swaps.is_empty() {
        let kept = referred(model, &uncovered);
        for (x, a) in values.iter().zip(p.answers.iter_mut()) {
            if let Kind::Measure { name, .. } = &x.kind
                && a.is_ok()
                && kept.iter().any(|k| k.eq_ignore_ascii_case(name))
            {
                *a = Err(format!(
                    "{name} is referred to by a measure of the visual read from the detail table"
                ));
            }
        }
    }
    if p.answers.iter().all(Result::is_err) {
        let mut why = p.reasons.clone();
        why.extend(p.answers.iter().filter_map(|a| a.as_ref().err().cloned()));
        return Some(miss(st, why));
    }
    let hit = rewrite(model, &aggs, v, applied, &values, &mut p)?;
    let mut iso = dq::isolated(st);
    iso.dq_model = Some(Arc::new(hit.model));
    iso.trace = st.trace.take();
    let mut d = dq::compute(s, &mut iso, &hit.visual, &hit.applied, limits);
    st.trace = iso.trace.take();
    // the swapped fields keep their name, kind and type
    for (i, name, kind, dt) in &hit.fixes {
        if let Some(c) = d.get_mut("columns").and_then(|c| c.get_mut(*i)) {
            c["name"] = json!(name);
            c["kind"] = json!(kind);
            if let Some(dt) = dt {
                c["data_type"] = json!(dt);
            }
        }
    }
    let mut tables: Vec<&str> = Vec::new();
    let mut list = Vec::new();
    for (x, a) in values.iter().zip(&p.answers) {
        match a {
            Ok((ai, _)) => {
                let name = aggs.get(*ai).map_or("", |t| t.table.name.as_str());
                if !tables.contains(&name) {
                    tables.push(name);
                }
                list.push(json!({"value": x.label, "table": name}));
            }
            Err(e) => list.push(json!({"value": x.label, "missed": e})),
        }
    }
    let reasons: Vec<&String> = p.reasons.iter().collect();
    if let Some(o) = d.as_object_mut() {
        o.insert(
            "aggregations".into(),
            json!({"hit": true, "tables": tables, "values": list, "reasons": reasons}),
        );
    }
    Some(d)
}

/// A hit: the copied model, the visual and filters that read it, and the output columns to
/// rename `(index, name, kind, data type)`.
struct Hit {
    model: SemanticModel,
    visual: Visual,
    applied: Applied,
    fixes: Vec<(usize, String, &'static str, Option<String>)>,
}

/// The data type an implicit aggregation's column shows (as `compute_fast` names it).
fn implicit_type(model: &SemanticModel, table: &str, column: &str, function: &str) -> String {
    match function {
        "Min" | "Max" => model_table(model, table)
            .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)))
            .and_then(|c| c.data_type.as_tmsl())
            .unwrap_or("unknown")
            .to_string(),
        "Count" | "CountNonNull" => "int64".into(),
        _ => "double".into(),
    }
}

fn rewrite(
    model: &SemanticModel,
    aggs: &[AggTable<'_>],
    v: &Visual,
    applied: &Applied,
    values: &[ValueRef],
    p: &mut Plan,
) -> Option<Hit> {
    let mut copy = model.clone();
    let mut hidden: Vec<(Kind, String, String)> = Vec::new(); // implicit → (agg table, measure)
    for (n, (x, a)) in values.iter().zip(&p.answers).enumerate() {
        let Ok((ai, expr)) = a else {
            continue;
        };
        match &x.kind {
            Kind::Measure { name, .. } => {
                for m in copy.tables.iter_mut().flat_map(|t| t.measures.iter_mut()) {
                    if m.name.eq_ignore_ascii_case(name) {
                        m.expression = expr.clone();
                    }
                }
            }
            Kind::Implicit { table, column, .. } => {
                let at = aggs.get(*ai)?.table.name.clone();
                let ti = copy
                    .tables
                    .iter()
                    .position(|t| t.name.eq_ignore_ascii_case(&at))?;
                let fmt = model_table(model, table)
                    .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)))
                    .and_then(|c| c.format_string.clone());
                let name = format!("{HIDDEN}m{n}");
                copy.tables.get_mut(ti)?.measures.push(Measure {
                    name: name.clone(),
                    expression: expr.clone(),
                    format_string: fmt,
                    is_hidden: true,
                    ..Measure::default()
                });
                hidden.push((x.kind.clone(), at, name));
            }
        }
    }
    // GroupBy-based: the detail columns read from the aggregation table's Group by columns, which
    // take the detail columns' sort-by columns
    let swap_of = |t: &str, c: &str| {
        p.swaps
            .iter()
            .find(|(a, b, _)| a.eq_ignore_ascii_case(t) && b.eq_ignore_ascii_case(c))
            .map(|(_, _, g)| g.clone())
    };
    let agg_name = p
        .answers
        .iter()
        .find_map(|a| a.as_ref().ok())
        .and_then(|(ai, _)| aggs.get(*ai))
        .map(|a| a.table.name.clone())?;
    if !p.swaps.is_empty() {
        let ti = copy
            .tables
            .iter()
            .position(|t| t.name.eq_ignore_ascii_case(&agg_name))?;
        for (dt, dc, g) in &p.swaps {
            let sort = model_table(model, dt)
                .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(dc)))
                .and_then(|c| c.sort_by_column.clone())
                .and_then(|sc| swap_of(dt, &sc));
            if let Some(c) = copy
                .tables
                .get_mut(ti)?
                .columns
                .iter_mut()
                .find(|c| c.name.eq_ignore_ascii_case(g))
            {
                c.sort_by_column = sort;
            }
        }
    }
    let hidden_of = |k: &Kind| {
        hidden
            .iter()
            .find_map(|(h, t, m)| same_kind(h, k).then(|| (t.clone(), m.clone())))
    };
    let mut w = v.clone();
    let mut fixes = Vec::new();
    for (i, b) in w.fields.iter_mut().enumerate() {
        let shown = b.display_name.clone();
        match &b.field {
            FieldRef::Column { table, column } => {
                if let Some(g) = swap_of(table, column) {
                    fixes.push((i, shown.unwrap_or_else(|| column.clone()), "column", None));
                    b.field = FieldRef::Column {
                        table: agg_name.clone(),
                        column: g,
                    };
                }
            }
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => {
                let k = Kind::Implicit {
                    table: table.clone(),
                    column: column.clone(),
                    function: function.clone(),
                };
                if let Some((t, m)) = hidden_of(&k) {
                    let label = shown.unwrap_or_else(|| format!("{} of {column}", agg_label(function)));
                    let dt = implicit_type(model, table, column, function);
                    fixes.push((i, label, "aggregation", Some(dt)));
                    b.field = FieldRef::Measure { table: t, measure: m };
                }
            }
            _ => {}
        }
    }
    let operand = |o: &Operand| -> Operand {
        match o {
            Operand::Col { table, column } => match swap_of(table, column) {
                Some(g) => Operand::Col {
                    table: agg_name.clone(),
                    column: g,
                },
                None => o.clone(),
            },
            Operand::Agg {
                table,
                column,
                function,
            } => {
                let k = Kind::Implicit {
                    table: table.clone(),
                    column: column.clone(),
                    function: function.clone(),
                };
                match hidden_of(&k) {
                    Some((t, m)) => Operand::Measure { table: t, name: m },
                    None => o.clone(),
                }
            }
            Operand::Measure { .. } => o.clone(),
        }
    };
    let mut a2 = applied.clone();
    for it in &mut a2.items {
        match it {
            Item::Cond(c) => *c = map_cond(c, &operand),
            Item::TopN(t) => {
                if let Some(g) = swap_of(&t.table, &t.column) {
                    t.table = agg_name.clone();
                    t.column = g;
                }
                t.by = operand(&t.by);
            }
        }
    }
    Some(Hit {
        model: copy,
        visual: w,
        applied: a2,
        fixes,
    })
}

fn map_cond(c: &Cond, f: &dyn Fn(&Operand) -> Operand) -> Cond {
    match c {
        Cond::In { exprs, rows } => Cond::In {
            exprs: exprs.iter().map(f).collect(),
            rows: rows.clone(),
        },
        Cond::Cmp { op, left, right } => Cond::Cmp {
            op: *op,
            left: f(left),
            right: right.clone(),
        },
        Cond::Text { op, left, right } => Cond::Text {
            op: *op,
            left: f(left),
            right: right.clone(),
        },
        Cond::Not(x) => Cond::Not(Box::new(map_cond(x, f))),
        Cond::And(a, b) => Cond::And(Box::new(map_cond(a, f)), Box::new(map_cond(b, f))),
        Cond::Or(a, b) => Cond::Or(Box::new(map_cond(a, f)), Box::new(map_cond(b, f))),
    }
}

/// The query detail of a visual, with the visual's `aggregations` note when it has one.
pub(super) fn into_detail(detail: Option<Value>, data: &Value) -> Option<Value> {
    let mut d = detail?;
    if let (Some(n), Some(o)) = (data.get("aggregations"), d.as_object_mut()) {
        o.insert("aggregations".into(), n.clone());
    }
    Some(d)
}

#[cfg(test)]
#[path = "preview_user_aggs_tests.rs"]
mod tests;
