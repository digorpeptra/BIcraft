//! Visuals answered from user-defined aggregations (docs/formats/model-objects.md, "Aggregation
//! hits"): before a visual's detail table is read, each of its values (fields and the measures
//! and aggregations its filters test) is matched with the aggregation tables that summarize it
//! (`table.set_aggregations`, `user_aggs.rs`), the highest precedence first.
//!
//! Role: evaluate visual aggregation
//!
//! A value is taken apart into the aggregates of detail tables it is made of
//! (`preview_user_aggs_parts.rs`): `[Sales] - [Cost]` has two, and Learn decides each subquery on
//! its own, so one may hit while another reads the detail table. A part is covered when it is
//! `SUM`, `MIN`, `MAX`, `COUNT` or `COUNTA` of a detail column with that summarization, `COUNTROWS`
//! of the detail table with Count table rows, `AVERAGE` with both a Sum and a Count of the column
//! (Sum over Count), or `DISTINCTCOUNT` of a column a Group by column maps; the visual's implicit
//! aggregations likewise.
//!
//! An aggregation table can answer a part when every column the visual groups, sorts or filters by,
//! and every column that may filter the part in its measure, is a column of a table the
//! aggregation table reaches through active many-to-one regular relationships (a
//! relationship-based hit; the part's detail table reaches it too), or a detail column one of its
//! Group by columns maps (a GroupBy-based hit: the column is read from the aggregation table
//! instead). A GroupBy-based hit reads those columns from the aggregation table, which no longer
//! filter the detail table, so it is taken only when that table answers every part and nothing else
//! reads the detail table. A measure also read where the detail table must answer keeps its detail
//! expression. Under roles a table answers when each filter of a role that reaches the detail table reaches it too, by the
//! keys of the same tables (Learn: roles must filter both tables), and the filters are written whole for the source
//! (`preview_rls_groups.rs`); a query reads the detail table.
//!
//! A hit evaluates a copy of the model where each covered part reads the aggregation table and
//! each covered implicit aggregation reads a hidden measure of it, on a state of its own
//! (`preview_dq.rs` `isolated`), through the DirectQuery path, so values left to the detail table
//! are still sent to its source as today. The visual's data then holds an `aggregations` note: the
//! tables that answered, each value's table or why it missed, and why each table could not answer;
//! the Performance analyzer's query detail carries the same note.
//!
//! A `dax.evaluate` query ([`for_query`]) is answered the same way, when aggregation tables answer
//! every part of it and nothing else reads a detail table; its result carries the same note.

use std::sync::Arc;

use bicraft_dax::Span;
use bicraft_dax::ast::{Define, Query};
use bicraft_model::{Measure, Relationship, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use super::filters::{Applied, Cond, Item, Operand};
use super::store::model_table;
use super::{PreviewLimits, State, agg_label, dq};
use crate::Session;
use crate::edit::dax_column;
use crate::storage_mode::table_mode;
use crate::user_aggs::{Mapping, mapping_of};

#[path = "preview_user_aggs_parts.rs"]
mod parts;

use parts::{Cols, Found, Measures, Names, Part, Place, Simple, add_col, edited};

/// Prefix of the hidden measures a hit adds to the copy.
const HIDDEN: &str = "bicraft_agg_";
/// Why nothing hits under View as.
const UNDER_ROLES: &str = "View as roles apply, whose filters cannot be told to the source whole: the rows they keep of the detail \
                          table are read";
/// Why nothing hits while a calculation group rewrites every measure: what its expression reads is
/// not among a measure's own columns.
const UNSELECTED: &str =
    "a calculation group's no selection expression applies to the measures: BIcraft reads the detail table";
/// Why a visual of columns alone reads the detail table.
const LISTED: &str = "the visual lists the combinations the rows of the detail table hold";
/// Why the detail table answered in the end.
pub(super) const FAILED: &str = "the answer from the aggregation tables failed";
/// Longest relationship chain followed from a table.
const MAX_HOPS: usize = 8;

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

/// The DAX expression over aggregation table `a` that answers `v`, if `a` covers it; `typed`: of
/// the type of `v`, which a query's result shows.
fn answer(a: &AggTable<'_>, v: &Simple, typed: bool) -> Option<String> {
    let t = &a.table.name;
    let convert = |e: String, ty: &str| if typed { format!("CONVERT({e}, {ty})") } else { e };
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
            Some(convert(format!("IF({s} = 0, BLANK(), {s})"), "INTEGER"))
        }
        "rows" => Some(summed(a.column("countTableRows", &v.table, None)?)),
        "average" => {
            let sum = a.column("sum", &v.table, col)?;
            let n = summed(a.column("count", &v.table, col)?);
            let mean = format!("DIVIDE({}, {n})", summed(sum));
            let currency = a
                .table
                .column(sum)
                .is_some_and(|c| c.data_type == bicraft_model::DataType::Decimal);
            Some(if currency { convert(mean, "CURRENCY") } else { mean })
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
    /// The name the note gives it; `None`: a measure the visual only sorts or formats by.
    label: Option<String>,
    /// The aggregates of detail tables it is made of (indices of [`Read::parts`]).
    parts: Vec<usize>,
}

/// What a visual or a query shows, taken apart.
#[derive(Debug, Default)]
struct Read {
    /// The columns it groups, sorts or filters by.
    cols: Cols,
    values: Vec<ValueRef>,
    parts: Vec<Part>,
    measures: Measures,
    /// All that is read besides the parts, `cols` included.
    whole: Found,
    /// A query, all of which must be answered, and what its own text reads.
    query: bool,
    own: Found,
}

impl Read {
    /// Adds the parts and the reads of the measures once every value is there.
    fn finish(&mut self) {
        self.measures.surround();
        let mut first: Vec<Vec<usize>> = Vec::with_capacity(self.measures.all.len());
        for (i, m) in self.measures.all.iter().enumerate() {
            let parts = self.measures.parts(i);
            let from = self.parts.len();
            first.push((from..from.saturating_add(parts.len())).collect());
            self.parts.extend(parts);
            self.whole.add(m.found.clone());
        }
        for (t, c) in &self.cols {
            add_col(&mut self.whole.cols, t, c);
        }
        for v in &mut self.values {
            if let Kind::Measure { name, .. } = &v.kind
                && let Some(i) = self
                    .measures
                    .all
                    .iter()
                    .position(|m| m.name.eq_ignore_ascii_case(name))
            {
                v.parts = self
                    .measures
                    .reached(i)
                    .iter()
                    .filter_map(|j| first.get(*j))
                    .flatten()
                    .copied()
                    .collect();
            }
        }
    }

    /// The columns and tables that may filter `p`.
    fn filters_of(&self, p: &Part) -> Cols {
        let mut cols = self.cols.clone();
        for (t, c) in &p.cols {
            add_col(&mut cols, t, c);
        }
        cols
    }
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

/// What the texts over `model` are read against.
fn names<'m>(model: &'m SemanticModel, aggs: &[AggTable<'_>]) -> Names<'m> {
    let mut details: Vec<String> = Vec::new();
    for (_, m) in aggs.iter().flat_map(|a| &a.maps) {
        if !details.iter().any(|d| d.eq_ignore_ascii_case(&m.base_table)) {
            details.push(m.base_table.clone());
        }
    }
    Names {
        model,
        details,
        functions: bicraft_dax::udf::model_function_names(model),
        own: Vec::new(),
    }
}

/// Adds the value an operand reads, if it aggregates.
fn push_operand(names: &Names<'_>, o: &Operand, out: &mut Read) {
    let (kind, label) = match o {
        Operand::Col { .. } => return,
        Operand::Measure { table, name } => (
            Kind::Measure {
                table: table.clone(),
                name: name.clone(),
            },
            name.clone(),
        ),
        Operand::Agg {
            table,
            column,
            function,
        } => (
            Kind::Implicit {
                table: table.clone(),
                column: column.clone(),
                function: function.clone(),
            },
            format!("{} of {column}", agg_label(function)),
        ),
    };
    if out.values.iter().any(|v| same_kind(&v.kind, &kind)) {
        return;
    }
    let mut parts = Vec::new();
    match &kind {
        Kind::Measure { name, .. } => {
            out.measures.read(names, name);
        }
        Kind::Implicit {
            table,
            column,
            function,
        } => match implicit(function).filter(|_| names.is_detail(table)) {
            Some(func) => {
                parts.push(out.parts.len());
                out.parts.push(Part {
                    simple: Simple {
                        func,
                        table: table.clone(),
                        column: Some(column.clone()),
                    },
                    place: Place::Implicit,
                    cols: Vec::new(),
                    opaque: None,
                });
            }
            None => {
                add_col(&mut out.whole.cols, table, column);
            }
        },
    }
    out.values.push(ValueRef {
        kind,
        label: Some(label),
        parts,
    });
}

/// The visual taken apart: the columns it groups, sorts or filters by, and its values; `Err`: a
/// field BIcraft does not match with aggregations.
fn read_visual(names: &Names<'_>, v: &Visual, applied: &Applied) -> Result<Read, &'static str> {
    let model = names.model;
    let mut out = Read::default();
    for b in &v.fields {
        match &b.field {
            FieldRef::Column { table, column } => {
                add_col(&mut out.cols, table, column);
                if let Some(sort) = model_table(model, table)
                    .and_then(|t| t.columns.iter().find(|c| c.name.eq_ignore_ascii_case(column)))
                    .and_then(|c| c.sort_by_column.as_deref())
                {
                    add_col(&mut out.cols, table, sort);
                }
            }
            FieldRef::Measure { table, measure } => push_operand(
                names,
                &Operand::Measure {
                    table: table.clone(),
                    name: measure.clone(),
                },
                &mut out,
            ),
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => push_operand(
                names,
                &Operand::Agg {
                    table: table.clone(),
                    column: column.clone(),
                    function: function.clone(),
                },
                &mut out,
            ),
            FieldRef::Other { .. } => return Err("a hierarchy or expression field"),
        }
    }
    for it in &applied.items {
        match it {
            Item::Cond(c) => {
                for o in c.operands() {
                    match o {
                        Operand::Col { table, column } => {
                            add_col(&mut out.cols, table, column);
                        }
                        _ => push_operand(names, o, &mut out),
                    }
                }
            }
            Item::TopN(t) => {
                add_col(&mut out.cols, &t.table, &t.column);
                push_operand(names, &t.by, &mut out);
            }
        }
    }
    // the measures it sorts or formats by read the same copy of the model
    let text = serde_json::to_string(&v.visual_extra).unwrap_or_default();
    for (t, m) in model
        .tables
        .iter()
        .flat_map(|t| t.measures.iter().map(move |m| (t, m)))
    {
        let kind = Kind::Measure {
            table: t.name.clone(),
            name: m.name.clone(),
        };
        if text.contains(&serde_json::to_string(&m.name).unwrap_or_default())
            && !out.values.iter().any(|v| same_kind(&v.kind, &kind))
        {
            out.measures.read(names, &m.name);
            out.values.push(ValueRef {
                kind,
                label: None,
                parts: Vec::new(),
            });
        }
    }
    // and so do its aggregations: a conditional format's, an error bar's bounds
    let mut found = Vec::new();
    for x in v.visual_extra.values() {
        implicits(x, 0, &mut found);
    }
    for o in &found {
        let before = out.values.len();
        push_operand(names, o, &mut out);
        for added in out.values.iter_mut().skip(before) {
            added.label = None;
        }
    }
    out.finish();
    Ok(out)
}

/// Deepest JSON of a visual looked into for the fields it names (what a file holds parses to 128 levels).
const MAX_NESTED: usize = 256;

/// The field `x`, a part of a visual, is, if it is one.
fn field_of(x: &Value) -> Option<FieldRef> {
    let o = x.as_object().filter(|o| o.len() == 1)?;
    let kind = o.keys().next()?;
    // (what is no field is not copied)
    if !["Column", "Measure", "Aggregation"].contains(&kind.as_str()) {
        return None;
    }
    match bicraft_report::query::field_ref(Some(x)) {
        FieldRef::Other { .. } => None,
        f => Some(f),
    }
}

/// The implicit aggregations `x`, a part of a visual, names.
fn implicits(x: &Value, depth: usize, out: &mut Vec<Operand>) {
    if depth > MAX_NESTED {
        return;
    }
    let next = depth.saturating_add(1);
    match x {
        Value::Array(items) => items.iter().for_each(|i| implicits(i, next, out)),
        Value::Object(o) => match field_of(x) {
            Some(FieldRef::Aggregation {
                table,
                column,
                function,
            }) => out.push(Operand::Agg {
                table,
                column,
                function,
            }),
            None => o.values().for_each(|i| implicits(i, next, out)),
            Some(_) => {}
        },
        _ => {}
    }
}

/// `x`, a part of a visual, with each field it names that `to` gives another for replaced by it.
fn rename_fields(x: &mut Value, depth: usize, to: &dyn Fn(&FieldRef) -> Option<FieldRef>) {
    if depth > MAX_NESTED {
        return;
    }
    let next = depth.saturating_add(1);
    if let Some(f) = field_of(x) {
        if let Some(new) = to(&f) {
            *x = bicraft_report::query::field_json(&new);
        }
        return;
    }
    match x {
        Value::Array(items) => items.iter_mut().for_each(|i| rename_fields(i, next, to)),
        Value::Object(o) => o.values_mut().for_each(|i| rename_fields(i, next, to)),
        _ => {}
    }
}

/// The query taken apart: the columns and tables its own text names, and its values, the measures
/// and aggregates it names. `names` learns the query's variables and tables.
fn read_query(names: &mut Names<'_>, q: &Query) -> Read {
    let mut out = Read {
        query: true,
        ..Read::default()
    };
    let mut exprs = Vec::new();
    for d in &q.defines {
        match d {
            Define::Var { name, expr, .. } => {
                names.own.push(name.to_lowercase());
                exprs.push(expr);
            }
            Define::Table { name, expr, .. } => {
                names.own.push(name.to_lowercase());
                exprs.push(expr);
                out.whole.naming = Some("a query TABLE".into());
            }
            Define::Column { table, expr, .. } => {
                add_col(&mut out.whole.cols, table, "");
                exprs.push(expr);
            }
            // (read where it is named, from the query's model; functions are expanded already)
            Define::Measure { .. } | Define::Function { .. } => {}
        }
    }
    for st in &q.statements {
        exprs.push(&st.expr);
        exprs.extend(st.order_by.iter().map(|k| &k.expr));
        exprs.extend(&st.start_at);
    }
    for e in exprs {
        out.whole.add(names.scan(e, &mut Vec::new()));
    }
    out.cols = out.whole.cols.clone();
    out.own = out.whole.clone();
    for (span, simple) in std::mem::take(&mut out.whole.calls) {
        let label = simple.text();
        let i = out.parts.len();
        let kind = Kind::Implicit {
            table: simple.table.clone(),
            column: simple.column.clone().unwrap_or_default(),
            function: simple.func.to_string(),
        };
        out.parts.push(Part {
            simple,
            place: Place::Query(span),
            cols: Vec::new(),
            opaque: None,
        });
        match out.values.iter_mut().find(|v| same_kind(&v.kind, &kind)) {
            Some(v) => v.parts.push(i),
            None => out.values.push(ValueRef {
                kind,
                label: Some(label),
                parts: vec![i],
            }),
        }
    }
    for name in std::mem::take(&mut out.whole.measures) {
        push_operand(
            names,
            &Operand::Measure {
                table: String::new(),
                name,
            },
            &mut out,
        );
    }
    out.finish();
    out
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
            // (its own columns do not filter the detail table)
            return Err(format!("{} is itself grouped or filtered by", a.table.name));
        }
        if c.is_empty() && a.is_detail(t) {
            return Err(format!("the detail table {t} is read as a table"));
        }
        if let Some(g) = a.column("groupBy", t, Some(c)) {
            swaps.push((t.clone(), c.clone(), g));
            continue;
        }
        if !a.is_detail(t) && reaches(model, &a.table.name, t, true) {
            continue;
        }
        let what = if c.is_empty() {
            format!("table {t}")
        } else {
            dax_column(t, c)
        };
        return Err(format!(
            "{} groups or filters by {what}, which it neither groups by nor reaches through regular \
             many-to-one relationships",
            a.table.name
        ));
    }
    Ok(swaps)
}

/// Whether value `v` over its detail table is filtered by every column of `cols` that
/// aggregation table `a` reaches through relationships (the detail table reaches it too).
fn same_filters(model: &SemanticModel, a: &AggTable<'_>, v: &Simple, cols: &[(String, String)]) -> bool {
    cols.iter().all(|(t, _)| {
        a.is_detail(t) && t.eq_ignore_ascii_case(&v.table)
            || reaches(model, &v.table, t, false) && same_keys(model, a, &v.table, t)
    })
}

/// Whether aggregation table `a` is related to `to` (or to a table on the way to it) by the key `detail`
/// is: a column of `a` that maps the order date of `detail` answers nothing by month when `detail` is
/// related to the calendar by its ship date. A column that maps none is taken at its word (G670).
fn same_keys(model: &SemanticModel, a: &AggTable<'_>, detail: &str, to: &str) -> bool {
    // (what relates `from` to the table one step away: its column, that table, the column there)
    let step = |r: &'_ Relationship, from: &str| -> Option<(String, String, String)> {
        let next = one_side(r, from)?.to_string();
        let (own, other) = match r.from_table.eq_ignore_ascii_case(from) {
            true => (&r.from_column, &r.to_column),
            false => (&r.to_column, &r.from_column),
        };
        Some((own.clone(), next, other.clone()))
    };
    model.relationships.iter().all(|r| {
        let Some((own, next, key)) = step(r, &a.table.name) else {
            return true;
        };
        let mapped = a.maps.iter().find_map(|(c, m)| {
            (m.summarization == "groupBy"
                && c.eq_ignore_ascii_case(&own)
                && m.base_table.eq_ignore_ascii_case(detail))
            .then_some(m.base_column.as_deref()?)
        });
        let Some(mapped) = mapped.filter(|_| reaches(model, &next, to, true)) else {
            return true;
        };
        model.relationships.iter().any(|d| {
            step(d, detail).is_some_and(|(c, n, k)| {
                c.eq_ignore_ascii_case(mapped)
                    && n.eq_ignore_ascii_case(&next)
                    && k.eq_ignore_ascii_case(&key)
            })
        })
    })
}

/// Whether a calculation group has an expression for when nothing is selected in it.
fn applies_unselected(model: &SemanticModel) -> bool {
    model.tables.iter().any(|t| {
        t.extra
            .get("calculationGroup")
            .is_some_and(|g| g.get("noSelectionExpression").is_some())
    })
}

/// Whether a relationship of `table` filters it from both ends: its rows then filter the tables
/// around it.
fn filters_back(model: &SemanticModel, table: &str) -> bool {
    let one = |c: &Option<String>, dflt: &str| c.as_deref().unwrap_or(dflt).eq_ignore_ascii_case("one");
    model.relationships.iter().any(|r| {
        (r.from_table.eq_ignore_ascii_case(table) || r.to_table.eq_ignore_ascii_case(table))
            && (r
                .cross_filtering_behavior
                .as_deref()
                .is_some_and(|b| b.eq_ignore_ascii_case("bothDirections"))
                || one(&r.from_cardinality, "many") && one(&r.to_cardinality, "one"))
    })
}

/// Where a part is answered: the index of its aggregation table and the DAX over it, or why not.
type Answer = Result<(usize, String), String>;

/// Where each part is answered.
struct Plan {
    answers: Vec<Answer>,
    /// The Group by swaps of a GroupBy-based hit, from the one table that answers every part.
    swaps: Vec<(String, String, String)>,
    /// Why each aggregation table that answered nothing could not answer at the visual's grain.
    reasons: Vec<String>,
}

/// The swaps aggregation table `a` needs to answer all of `r` alone (none: relationship-based), or
/// why it cannot.
fn whole<'a>(
    model: &SemanticModel,
    names: &Names<'_>,
    a: &'a AggTable<'_>,
    r: &Read,
) -> Result<Vec<GroupSwap<'a>>, String> {
    if let Some(f) = &r.whole.opaque {
        return Err(format!("{f} is not read from an aggregation table"));
    }
    let swaps = grain(model, a, &r.whole.cols)?;
    if swaps.is_empty() {
        return Ok(swaps);
    }
    if let Some(f) = &r.whole.naming {
        return Err(format!(
            "{f} sees the names of the columns {} would replace",
            a.table.name
        ));
    }
    let named = |b: &String| {
        swaps
            .iter()
            .any(|(_, c, g)| c.eq_ignore_ascii_case(b) || g.eq_ignore_ascii_case(b))
    };
    if let Some(b) = r.whole.bare.iter().find(|b| named(b)) {
        return Err(format!("[{b}] is named without its table"));
    }
    // what is read besides the parts loses the filters the detail table passes on
    if (r.query || r.whole.cols.len() > r.cols.len())
        && names
            .details
            .iter()
            .any(|d| a.is_detail(d) && filters_back(model, d))
    {
        return Err("a relationship of the detail table filters both ways".into());
    }
    Ok(swaps)
}

fn plan(model: &SemanticModel, names: &Names<'_>, aggs: &[AggTable<'_>], r: &Read) -> Plan {
    let mut answers: Vec<Option<(usize, String)>> = vec![None; r.parts.len()];
    let mut reasons = Vec::new();
    let mut swaps_out = Vec::new();
    let filters: Vec<Cols> = r.parts.iter().map(|p| r.filters_of(p)).collect();
    for (ai, a) in aggs.iter().enumerate() {
        let swaps = match grain(model, a, &r.cols) {
            Ok(s) => s,
            Err(e) => {
                reasons.push(e);
                continue;
            }
        };
        let covers = |p: &Part, cols: &Cols| {
            (p.opaque.is_none() && same_filters(model, a, &p.simple, cols))
                .then(|| answer(a, &p.simple, r.query))
                .flatten()
        };
        // all of it from this table
        let alone = if answers.iter().any(Option::is_some) {
            Err("another aggregation table answers some values".to_string())
        } else {
            whole(model, names, a, r).and_then(|sw| {
                let all: Option<Vec<String>> =
                    r.parts.iter().zip(&filters).map(|(p, f)| covers(p, f)).collect();
                match all {
                    Some(exprs) => Ok((sw, exprs)),
                    None => Err("does not answer every value".to_string()),
                }
            })
        };
        match alone {
            Ok((sw, exprs)) => {
                answers = exprs.into_iter().map(|e| Some((ai, e))).collect();
                swaps_out = sw.into_iter().map(|(t, c, g)| (t, c, g.to_string())).collect();
                break;
            }
            // the group columns read from this table no longer filter the detail table
            Err(e) if !swaps.is_empty() => {
                reasons.push(format!(
                    "{} groups by detail columns and must then answer all of it: {e}",
                    a.table.name
                ));
                continue;
            }
            Err(_) => {}
        }
        let mut any = false;
        for ((slot, p), cols) in answers.iter_mut().zip(&r.parts).zip(&filters) {
            if slot.is_none()
                && grain(model, a, cols).is_ok_and(|s| s.is_empty())
                && let Some(e) = covers(p, cols)
            {
                *slot = Some((ai, e));
                any = true;
            }
        }
        if !any {
            reasons.push(format!("{} answers none of the values", a.table.name));
        }
    }
    let answers = answers
        .into_iter()
        .zip(&r.parts)
        .map(|(a, p)| {
            a.ok_or_else(|| match &p.opaque {
                Some(f) => format!("{} is under {f}", p.simple.text()),
                None => format!(
                    "no aggregation table summarizes {} at the grain it is read at",
                    p.simple.text()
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

/// The `aggregations` note: the tables that answered, each value's table (its parts' when they
/// differ) or why it missed, and `reasons`.
fn note(aggs: &[AggTable<'_>], r: &Read, p: &Plan, hit: bool) -> Value {
    let name = |ai: usize| aggs.get(ai).map_or("", |t| t.table.name.as_str());
    let mut tables: Vec<&str> = Vec::new();
    let mut list = Vec::new();
    for v in &r.values {
        let Some(label) = &v.label else { continue };
        let parts: Vec<(&Part, &Answer)> = v
            .parts
            .iter()
            .filter_map(|i| Some((r.parts.get(*i)?, p.answers.get(*i)?)))
            .collect();
        let answered: Vec<&str> = parts
            .iter()
            .filter_map(|(_, a)| a.as_ref().ok().map(|(ai, _)| name(*ai)))
            .collect();
        for t in &answered {
            if !tables.contains(t) {
                tables.push(t);
            }
        }
        let first = answered.first().copied().unwrap_or_default();
        list.push(if parts.is_empty() {
            json!({"value": label, "missed": format!(
                "{label} holds no SUM, MIN, MAX, COUNT, AVERAGE or DISTINCTCOUNT of a column of a \
                 detail table and no COUNTROWS of one"
            )})
        } else if answered.is_empty() {
            let why = parts.iter().find_map(|(_, a)| a.as_ref().err());
            json!({"value": label, "missed": why})
        } else if answered.len() == parts.len() && answered.iter().all(|t| *t == first) {
            json!({"value": label, "table": first})
        } else {
            let parts: Vec<Value> = parts
                .iter()
                .map(|(x, a)| match a {
                    Ok((ai, _)) => json!({"value": x.simple.text(), "table": name(*ai)}),
                    Err(e) => json!({"value": x.simple.text(), "missed": e}),
                })
                .collect();
            json!({"value": label, "parts": parts})
        });
    }
    if !hit {
        tables.clear();
    }
    json!({"hit": hit, "tables": tables, "values": list, "reasons": p.reasons})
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
    // (the tables as the roles of the caller leave them, `preview_rls_groups.rs`)
    let seen = st.dq_seen.clone();
    if let Some(over) = &st.dq_model
        && seen.as_ref().is_none_or(|x| !Arc::ptr_eq(x, over))
    {
        return None;
    }
    let model = seen.as_deref().or(s.model.as_ref())?;
    let aggs = agg_tables(model);
    if aggs.is_empty() {
        return None;
    }
    let names = names(model, &aggs);
    let read = read_visual(&names, v, applied);
    let detail_of = |t: &str| names.is_detail(t);
    // only visuals whose values read a detail table get the note
    let relevant = match &read {
        Ok(r) => r
            .values
            .iter()
            .filter(|x| x.label.is_some())
            .any(|x| match &x.kind {
                _ if !x.parts.is_empty() => true,
                Kind::Measure { table, .. } | Kind::Implicit { table, .. } => detail_of(table),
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
    let read = match read {
        Ok(x) => x,
        Err(e) => return Some(miss(st, vec![format!("the visual has {e}")])),
    };
    if st.held_to_roles() || st.user.is_some() && seen.is_none() {
        return Some(miss(st, vec![UNDER_ROLES.into()]));
    }
    if applies_unselected(model) {
        return Some(miss(st, vec![UNSELECTED.into()]));
    }
    let p = plan(model, &names, &aggs, &read);
    if p.answers.iter().all(Result::is_err) {
        let mut why = p.reasons.clone();
        for e in p.answers.iter().filter_map(|a| a.as_ref().err()) {
            if !why.contains(e) {
                why.push(e.clone());
            }
        }
        return Some(miss(st, why));
    }
    // columns alone whose combinations are the detail table's rows: they stay related to it, and it stays
    // filtered by what the aggregation table's Group by columns would replace
    let listed = super::listed_table(model, v).is_some_and(|t| detail_of(&t));
    let replaced = |f: &FieldRef| match f {
        FieldRef::Column { table, column } => p
            .swaps
            .iter()
            .any(|(t, c, _)| t.eq_ignore_ascii_case(table) && c.eq_ignore_ascii_case(column)),
        _ => false,
    };
    if listed && !p.swaps.is_empty() && !v.fields.iter().any(|b| replaced(&b.field)) {
        return Some(miss(st, vec![LISTED.into()]));
    }
    // (nor do the values of a measure that filters them say what is listed, G355)
    let column = |f: &FieldRef| matches!(f, FieldRef::Column { .. });
    if v.fields.iter().all(|b| column(&b.field)) && !super::plan(applied).values.is_empty() {
        return Some(miss(st, vec![LISTED.into()]));
    }
    let hit = rewrite(model, &aggs, v, applied, &read, &p, listed && p.swaps.is_empty())?;
    let mut iso = dq::isolated(st);
    iso.dq_model = Some(Arc::new(hit.model));
    iso.trace = st.trace.take();
    let mut d = dq::compute(s, &mut iso, &hit.visual, &hit.applied, limits);
    st.trace = iso.trace.take();
    // what the evaluator cannot do over the aggregation tables it may over the detail table
    let told = |d: &Value, k: &str| d.get(k).and_then(Value::as_str).map(str::to_string);
    let failed = |d: &Value| told(d, "status").as_deref() != Some("ok");
    if failed(&d) {
        let why = told(&d, "reason").unwrap_or_default();
        let detail = miss(st, vec![format!("{FAILED}: {why}")]);
        if !failed(&detail) {
            return Some(detail);
        }
    }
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
    // and a matrix's levels are named, and their subtotals set, by the visual's own fields
    let groups: Vec<bool> = d
        .get("columns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|c| c.get("kind").and_then(Value::as_str) == Some("column"))
        .collect();
    for (key, own) in super::matrix::hierarchy_keys(v, &groups) {
        if let Some(held) = d.get_mut(&key) {
            *held = own;
        }
    }
    if let Some(o) = d.as_object_mut() {
        o.insert("aggregations".into(), note(&aggs, &read, &p, true));
    }
    Some(d)
}

/// How a `dax.evaluate` query over `model` (the session's with the query's measures) is answered.
pub(super) enum Asked {
    /// From the aggregation tables.
    Hit(Box<QueryHit>),
    /// From the detail table: the note saying why.
    Miss(Value),
}

/// A query read from the aggregation tables.
pub(super) struct QueryHit {
    /// The model with its measures read from them.
    pub model: SemanticModel,
    /// The query's text, when it names what is read from them itself.
    pub text: Option<String>,
    /// Result columns to name as the query does: `(name, the query's)`.
    pub names: Vec<(String, String)>,
    pub note: Value,
}

/// Whether aggregation tables answer all of query `q` (`text`, its user-defined functions
/// expanded) over `model`. `None`: the query aggregates no detail table.
pub(super) fn for_query(st: &State, model: &SemanticModel, text: &str, q: &Query) -> Option<Asked> {
    let aggs = agg_tables(model);
    if aggs.is_empty() {
        return None;
    }
    let mut names = names(model, &aggs);
    let read = read_query(&mut names, q);
    if read.parts.is_empty() {
        return None;
    }
    let missed = |why: Vec<String>| {
        Some(Asked::Miss(
            json!({"hit": false, "tables": [], "values": [], "reasons": why}),
        ))
    };
    if st.security.is_some() || st.user.is_some() {
        return missed(vec![UNDER_ROLES.into()]);
    }
    if applies_unselected(model) {
        return missed(vec![UNSELECTED.into()]);
    }
    let mut p = plan(model, &names, &aggs, &read);
    // read by the query besides its parts, and by no aggregation table
    if p.swaps.is_empty()
        && let Some((t, c)) = read.whole.cols.iter().find(|(t, _)| names.is_detail(t))
    {
        p.reasons.push(if c.is_empty() {
            format!("the query reads the detail table {t} itself")
        } else {
            format!("the query reads {} itself", dax_column(t, c))
        });
        return Some(Asked::Miss(note(&aggs, &read, &p, false)));
    }
    if read.whole.opaque.is_some() || p.answers.iter().any(Result::is_err) {
        p.reasons.push(match &read.whole.opaque {
            Some(f) => format!("{f} is not read from an aggregation table"),
            None => "a query is read from aggregation tables whole or not at all".into(),
        });
        return Some(Asked::Miss(note(&aggs, &read, &p, false)));
    }
    let mut copy = model.clone();
    let edits = rewrite_measures(model, &mut copy, &aggs, &read, &p, (false, true))?;
    let text = if edits.is_empty() {
        None
    } else {
        Some(edited(text, edits)?)
    };
    let agg_name = p
        .answers
        .iter()
        .find_map(|a| a.as_ref().ok())
        .and_then(|(ai, _)| aggs.get(*ai))
        .map(|a| a.table.name.clone())?;
    let spelled = |t: &str, c: &str| {
        let t = model_table(model, t);
        let c = t.and_then(|t| t.columns.iter().find(|x| x.name.eq_ignore_ascii_case(c)));
        Some(format!("{}[{}]", t?.name, c?.name))
    };
    let renamed = p
        .swaps
        .iter()
        .filter_map(|(t, c, g)| Some((format!("{agg_name}[{g}]"), spelled(t, c)?)))
        .collect();
    let note = note(&aggs, &read, &p, true);
    Some(Asked::Hit(Box::new(QueryHit {
        model: copy,
        text,
        names: renamed,
        note,
    })))
}

/// The name of a result column of a query answered from aggregation tables, as the query names it.
pub(super) fn named_as_asked(name: String, names: &[(String, String)]) -> String {
    match names.iter().find(|(a, _)| *a == name) {
        Some((_, asked)) => asked.clone(),
        None => name,
    }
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

/// Makes the measures of `copy` read the aggregation tables where they answer, and the group
/// columns read from one; returns the same edits of the query's own text. When nothing reads a
/// detail table any more, `copy` relates it to nothing: the rows a dimension lacks are then
/// looked for in the aggregation tables, not at the detail table's source. `listed`: a visual lists the
/// combinations its rows hold, so it stays related. `blanks`: a value may show the blank member of a
/// dimension, so an inactive relationship stays too: no aggregation table holds its keys, and those
/// without a match give the dimension that member.
fn rewrite_measures(
    model: &SemanticModel,
    copy: &mut SemanticModel,
    aggs: &[AggTable<'_>],
    r: &Read,
    p: &Plan,
    (listed, blanks): (bool, bool),
) -> Option<Vec<(Span, String)>> {
    let agg_name = p
        .answers
        .iter()
        .find_map(|a| a.as_ref().ok())
        .and_then(|(ai, _)| aggs.get(*ai))
        .map(|a| a.table.name.clone())?;
    let swapped = |found: &Found| -> Vec<(Span, String)> {
        found
            .sites
            .iter()
            .filter_map(|(span, t, c)| {
                let (_, _, g) = p
                    .swaps
                    .iter()
                    .find(|(a, b, _)| a.eq_ignore_ascii_case(t) && b.eq_ignore_ascii_case(c))?;
                Some((*span, dax_column(&agg_name, g)))
            })
            .collect()
    };
    let mut own = Vec::new();
    let mut edits: Vec<Vec<(Span, String)>> = r.measures.all.iter().map(|m| swapped(&m.found)).collect();
    for (part, a) in r.parts.iter().zip(&p.answers) {
        let Ok((_, expr)) = a else { continue };
        match part.place {
            Place::Measure(i, span) => edits.get_mut(i)?.push((span, format!("({expr})"))),
            Place::Query(span) => own.push((span, format!("({expr})"))),
            Place::Implicit => {}
        }
    }
    for (m, e) in r.measures.all.iter().zip(edits) {
        if e.is_empty() {
            continue;
        }
        let text = edited(&m.text, e)?;
        for x in copy.tables.iter_mut().flat_map(|t| t.measures.iter_mut()) {
            if x.name.eq_ignore_ascii_case(&m.name) {
                x.expression = text.clone();
            }
        }
    }
    if r.query {
        own.extend(swapped(&r.own));
    }
    let answered: Vec<&AggTable<'_>> = p
        .answers
        .iter()
        .filter_map(|a| aggs.get(a.as_ref().ok()?.0))
        .collect();
    let detail = |t: &str| aggs.iter().any(|a| a.is_detail(t));
    let apart = !listed
        && answered.len() == p.answers.len()
        && r.whole.opaque.is_none()
        && r.whole.cols.iter().all(|c| {
            answered.iter().any(|a| {
                grain(model, a, std::slice::from_ref(c)).is_ok_and(|s| s.is_empty() || !p.swaps.is_empty())
            })
        });
    if apart {
        // (one that filters both ways also filters the tables around it)
        copy.relationships.retain(|x| {
            let of = |t: &str| detail(t) && !filters_back(model, t);
            blanks && !x.is_active || !of(&x.from_table) && !of(&x.to_table)
        });
    }
    Some(own)
}

fn rewrite(
    model: &SemanticModel,
    aggs: &[AggTable<'_>],
    v: &Visual,
    applied: &Applied,
    r: &Read,
    p: &Plan,
    listed: bool,
) -> Option<Hit> {
    let mut copy = model.clone();
    let blanks = !dq::valued_by_rows(model, v, applied);
    rewrite_measures(model, &mut copy, aggs, r, p, (listed, blanks))?;
    let mut hidden: Vec<(Kind, String, String)> = Vec::new(); // implicit → (agg table, measure)
    for (n, x) in r.values.iter().enumerate() {
        let Kind::Implicit { table, column, .. } = &x.kind else {
            continue;
        };
        let Some(Ok((ai, expr))) = x.parts.first().and_then(|i| p.answers.get(*i)) else {
            continue;
        };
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
                    // (named as a share of a total is, when it is one)
                    let own = format!("{} of {column}", agg_label(function));
                    let label = shown.unwrap_or_else(|| match b.show_as {
                        Some(k) => format!("{} {own}", k.prefix()),
                        None => own,
                    });
                    let dt = implicit_type(model, table, column, function);
                    fixes.push((i, label, "aggregation", Some(dt)));
                    b.field = FieldRef::Measure { table: t, measure: m };
                }
            }
            _ => {}
        }
    }
    // its query reads the same fields: a projection keeps its name and its drill flag, which say
    // what the levels of a matrix are called and which ones show
    let raw = w.visual_extra.get("query");
    if bicraft_report::query::derive(raw) != v.fields
        && let Some(q) = bicraft_report::query::regenerate(raw, &v.fields)
    {
        w.visual_extra.insert("query".into(), q);
    }
    // and so do its sort, its conditional formats, its error bars and its shares of a total
    let renamed = |f: &FieldRef| match f {
        FieldRef::Column { table, column } => swap_of(table, column).map(|g| FieldRef::Column {
            table: agg_name.clone(),
            column: g,
        }),
        FieldRef::Aggregation {
            table,
            column,
            function,
        } => hidden_of(&Kind::Implicit {
            table: table.clone(),
            column: column.clone(),
            function: function.clone(),
        })
        .map(|(table, measure)| FieldRef::Measure { table, measure }),
        _ => None,
    };
    for x in w.visual_extra.values_mut() {
        rename_fields(x, 0, &renamed);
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
