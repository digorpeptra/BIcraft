//! Filters on a measure and top N filters of a DirectQuery visual, sent to the source (G10,
//! BIcraft's own design, `preview_dq_agg.rs` and docs/formats/model-objects.md "Measure filters
//! and top N at the source").
//!
//! Role: filter measure query (direct-query)
//!
//! Both are always answered from the groups, which hold every column and aggregate they read.
//! Where a group of the source is a row of the visual ([`single_groups`]), the source also drops
//! the groups no condition can keep ([`conditions`], a `HAVING`): each condition is sent a little
//! wide, since the evaluator applies the filter again to the values the model stores. Such a
//! visual has no total to compute from the groups dropped (`super::super::compute_inner`).
//!
//! A top N filter over many values is asked of the source on its own ([`tops`]): the column grouped
//! under the visual's column filters, sorted by the measure and cut a little after N values
//! ([`TIES`]). `TOPN` keeps the values tied for the last place and a `LIMIT` does not, so those after
//! N that equal it are kept; when the cut may have left some out, and for a blank value, the filter
//! is evaluated here as before. The values found replace the filter as a list, which is sent like any
//! other list the visual filters by.

use bicraft_data::CellValue;
use bicraft_locale::collation::TextOrder;
use bicraft_model::NameCase;
use bicraft_model::{Column, DataType, SemanticModel, Table};
use bicraft_report::{FieldBinding, FieldRef, Visual};

use super::super::super::filters::{Applied, CmpOp, Cond, Item, Operand, TopN, Val};
use super::super::super::general::{CCond, Matched, V};
use super::super::super::store::{ColData, LiteralTable, model_table};
use super::super::super::{PreviewLimits, State, operand_field, plan, untotalled};
use super::super::{
    MAX_EXACT, MAX_LISTED, Pushed, conjuncts, m_text, measures_narrow, pushable, single_column, texts,
};
use super::{
    Agg, Answer, Func, Grouped, MAX_READ_WHOLE, Reading, SLOW_JOINS, Way, answer, cell, data_column, dax_ref,
    dim_col, dim_key, grouped, joins, others, runs_on, shows_all, slim,
};
use crate::Session;

/// The connectors that filter, sort and cut the groups of a statement
/// (`bicraft_data::connect::Source::folds_having`).
const CONNECTORS: &[&str] = &[
    "postgresql",
    "mysql",
    "mariadb",
    "sqlserver",
    "clickhouse",
    "starburst",
    "db2",
    "bigquery",
    "snowflake",
    "databricks",
    "spark",
    "impala",
    "hivellap",
    "azurehivellap",
];

/// Fewest values of a dimension for which a top N filter is a query of its own.
const MANY_VALUES: usize = 1_000;

/// Most values of a column only a top N filter reads for which the groups are keyed by it (fewer
/// in the tests, whose fake servers hold no such table).
const MANY_KEPT: usize = if cfg!(test) { 1_000 } else { 10_000 };

/// The step that sorts the groups of a query: what comes back is in its order, which is read.
pub(in super::super) const SORTED: &str = "bicraft_dq_sorted";

/// How many values past N a top N query asks for, to see where the values tied for the last place
/// end.
const TIES: usize = 100;

/// What the source does with the groups before it sends them.
#[derive(Debug, Default, Clone)]
pub(super) struct After {
    /// M conditions on the groups' columns.
    pub conds: Vec<String>,
    /// The column the groups are sorted by (descending or not) and how many are sent.
    pub first: Option<(String, bool, usize)>,
    /// That column holds the values of the rows, and only the groups that have one are sent.
    pub by_value: bool,
}

impl After {
    /// The query `text` of the groups with these steps after it.
    pub(super) fn wrap(&self, text: String) -> String {
        if self.conds.is_empty() && self.first.is_none() {
            return text;
        }
        let mut out = format!("let\n    bicraft_dq_groups =\n{text}\n,\n");
        let mut last = "bicraft_dq_groups";
        if !self.conds.is_empty() {
            out.push_str(&format!(
                "    bicraft_dq_having = Table.SelectRows({last}, each {}),\n",
                self.conds.join(" and ")
            ));
            last = "bicraft_dq_having";
        }
        if let Some((column, desc, n)) = &self.first {
            out.push_str(&format!(
                "    {SORTED} = Table.Sort({last}, {{{{{}, {}}}}}),\n    \
                 bicraft_dq_first = Table.FirstN({SORTED}, {n}),\n",
                m_text(column),
                if *desc {
                    "Order.Descending"
                } else {
                    "Order.Ascending"
                },
            ));
            last = "bicraft_dq_first";
        }
        out.push_str(&format!("    bicraft_dq_kept = {last}\nin\n    bicraft_dq_kept"));
        out
    }
}

/// `[column]` of the groups in M.
fn field(alias: &str) -> String {
    format!("[#{}]", m_text(alias))
}

/// The aggregate column of the groups whose value in a group is `o`: a measure that is one
/// aggregate and nothing else, or an implicit aggregation; `None` for any other.
fn value_of<'g>(g: &'g Grouped<'_>, o: &Operand) -> Option<&'g Agg> {
    let of = |func: Func| match func {
        Func::Sum | Func::Count | Func::Rows => "SUM",
        Func::Min => "MIN",
        Func::Max => "MAX",
    };
    match o {
        Operand::Measure { name, .. } => {
            let at = g.parts.lone(name)?;
            let (_, expr) = g.leaves.iter().find(|(i, _)| *i == at)?;
            g.aggs
                .iter()
                .find(|a| *expr == format!("{}({})", of(a.func), dax_ref(&g.table.name, &a.target)))
        }
        Operand::Agg {
            table,
            column,
            function,
        } => {
            let func = match function.as_str() {
                "Sum" => Func::Sum,
                "Min" => Func::Min,
                "Max" => Func::Max,
                _ => return None,
            };
            if !g.table.name.same_name(table) {
                return None;
            }
            let c = data_column(g.table, column)?;
            let source = c.source_column.as_ref().unwrap_or(&c.name);
            // the same value under any name: a field's (the column's own) or a filter's
            g.aggs.iter().find(|a| {
                a.func == func
                    && a.source.as_ref() == Some(source)
                    && (a.target == a.alias || a.target == c.name)
            })
        }
        Operand::Col { .. } => None,
    }
}

/// Whether two values of column `c` of `t` the source tells apart are two values of the model: a
/// whole number, a logical, a date without a time of day, or a text no other value is spelt like
/// (`East` and `east`) nor is empty.
pub(super) fn one_spelling(s: &Session, model: &SemanticModel, t: &Table, c: &Column) -> bool {
    let source = c.source_column.clone().unwrap_or_else(|| c.name.clone());
    if c.data_type == DataType::String {
        let culture = model.culture.as_deref().unwrap_or("en-US");
        let storage = bicraft_vertipaq::system::TextStorage::for_culture(culture, true);
        let mut seen = std::collections::HashSet::new();
        return texts(s, model, t, &source).is_some_and(|values| {
            values
                .iter()
                .all(|v| !storage.stored(v).is_empty() && seen.insert(storage.equivalence_key(v)))
        });
    }
    let Some(src) = super::super::schema(s, model, t).and_then(|x| x.get(&source).copied()) else {
        return false;
    };
    match c.data_type {
        DataType::Int64 | DataType::Boolean => src.ty == c.data_type,
        DataType::DateTime => src.ty == DataType::DateTime && src.date,
        _ => false,
    }
}

/// Whether `c` keeps one value that no blank equals.
fn pins(c: &Cond) -> bool {
    let one = |v: &Val| match v {
        Val::Num(x) | Val::Date(x) => *x != 0.0,
        Val::Whole(n) => *n != 0,
        Val::Text(t) => !t.trim().is_empty(),
        Val::Bool(b) => *b,
        Val::Null => false,
    };
    match c {
        Cond::Cmp {
            op: CmpOp::Eq, right, ..
        } => one(right),
        Cond::In { exprs, rows } => match (exprs.as_slice(), rows.as_slice()) {
            ([_], [row]) => row.first().is_some_and(one),
            _ => false,
        },
        _ => false,
    }
}

/// Whether each group the source makes of `g` is one row of visual `v` (or, for a column only a
/// filter reads, of no row): every column the groups are keyed by is one the visual shows, or one
/// a filter of `applied` keeps a single value of, and has one spelling of each value. The
/// conditions that keep the groups of the filters' rows only; with `exact` (the groups are
/// counted, so none may be there that a filter drops), `None` too when a filter was not sent
/// (`pushed`).
fn single_groups(
    s: &Session,
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
    g: &Grouped<'_>,
    pushed: &[(&Table, Vec<Pushed>)],
    exact: bool,
) -> Option<Vec<String>> {
    if g.passes != 1 || !g.strict || !g.guards.is_empty() || g.dims.iter().any(|d| d.apart) || shows_all(v) {
        return None;
    }
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let p = plan(applied);
    let mut conds: Vec<&Cond> = Vec::new();
    for it in &p.items {
        if let Item::Cond(c) = it {
            conjuncts(c, &mut conds);
        }
    }
    let mut keys: Vec<(&Table, &Column, String)> = g.keys.iter().map(|c| (g.table, *c, source(c))).collect();
    for (j, d) in g.dims.iter().enumerate().filter(|(_, d)| d.keyed) {
        if !d.keyless {
            keys.push((d.table, d.key, dim_key(d.pass, j)));
        }
        keys.extend(
            d.cols
                .iter()
                .enumerate()
                .map(|(k, c)| (d.table, *c, dim_col(d.pass, j, k))),
        );
    }
    let mut out = Vec::new();
    for (t, c, alias) in keys {
        let is = |table: &str, column: &str| t.name.same_name(table) && c.name.same_name(column);
        let shown = v
            .fields
            .iter()
            .any(|f| matches!(&f.field, FieldRef::Column { table, column } if is(table, column)));
        let on: Vec<&&Cond> = conds
            .iter()
            .filter(|x| single_column(x).is_some_and(|(table, column)| is(table, column)))
            .collect();
        if !(shown || on.iter().any(|x| pins(x))) || !one_spelling(s, model, t, c) {
            return None;
        }
        if exact && !on.is_empty() {
            let name = source(c);
            let sent = pushed
                .iter()
                .find(|(x, _)| std::ptr::eq(*x, t))
                .map_or(0, |(_, p)| p.iter().filter(|p| p.column == name).count());
            if sent != on.len() {
                return None;
            }
            // a dimension's row dropped by its filter leaves its fact rows without one
            if !std::ptr::eq(t, g.table) {
                out.push(format!("{} <> null", field(&alias)));
            }
        }
    }
    // a condition over several columns is sent to no source
    if exact && conds.iter().any(|c| single_column(c).is_none()) {
        return None;
    }
    Some(out)
}

/// Whether `c` holds where every value it reads is blank.
pub(in super::super) fn holds_blank(model: &SemanticModel, c: &Cond) -> bool {
    let lang = TextOrder::for_culture(model.culture.as_deref());
    CCond::compile(c, &|_| Some(0), &|_| Matched::default(), lang).is_none_or(|cc| cc.holds(&[V::Blank]))
}

/// Whether the conditions `values` (on measures and aggregations) keep a row that has no value: one
/// the rows give and no group does.
pub(in crate::preview) fn blank_passes(model: &SemanticModel, values: &[Cond]) -> bool {
    !values.is_empty() && values.iter().all(|c| holds_blank(model, c))
}

/// The M conditions on the groups of `g` that drop only groups the conditions `values` (on
/// measures and aggregations) drop: the bounds of each comparison of one aggregate with a number,
/// one unit wide where the value the model stores may be rounded. A comparison a blank passes is
/// not sent.
fn conditions(model: &SemanticModel, g: &Grouped<'_>, values: &[Cond]) -> Vec<String> {
    let mut found: Vec<&Cond> = Vec::new();
    for c in values {
        conjuncts(c, &mut found);
    }
    let mut out = Vec::new();
    for c in found {
        let Cond::Cmp {
            op,
            left,
            right: Val::Num(x),
        } = c
        else {
            continue;
        };
        let Some(a) = value_of(g, left) else { continue };
        if holds_blank(model, c) || !x.is_finite() || x.abs() >= MAX_EXACT {
            continue;
        }
        let wide = if matches!(a.func, Func::Count | Func::Rows) {
            0.0
        } else {
            1.0
        };
        let f = field(&a.alias);
        if matches!(op, CmpOp::Eq | CmpOp::Gt | CmpOp::Ge) {
            out.push(format!("{f} >= {:.0}", x.floor() - wide));
        }
        if matches!(op, CmpOp::Eq | CmpOp::Lt | CmpOp::Le) {
            out.push(format!("{f} <= {:.0}", x.ceil() + wide));
        }
    }
    out
}

/// What the source may drop of the groups of `g` for the measure filters of visual `v`.
pub(super) fn of(
    s: &Session,
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
    g: &Grouped<'_>,
) -> After {
    let conds = conditions(model, g, &plan(applied).values);
    // (in a matrix with columns they are on the groups of its rows, not on each cell)
    // (the total beside a table that no relationship ties to the fact is that of every group: the groups kept do not filter it)
    if conds.is_empty()
        || !g.held.is_empty()
        || untotalled::across(v)
        || !runs_on(s, g.table, CONNECTORS)
        || single_groups(s, model, v, applied, g, &[], false).is_none()
    {
        return After::default();
    }
    After {
        conds,
        ..After::default()
    }
}

/// Whether the first rows of `v`, an export, may be those of the first groups of its source: each of its values is that of its group,
/// and none reads the others.
pub(super) fn may_cut(model: &SemanticModel, v: &Visual, applied: &Applied, limits: &PreviewLimits) -> bool {
    let plain = |f: &FieldBinding| f.show_as.is_none();
    limits.top_rows
        && limits.offset == 0
        && limits.rows_per_visual > 0
        && matches!(v.visual_type.as_deref(), Some("tableEx"))
        && v.fields.iter().all(plain)
        && !super::super::super::viscalc::split(v).is_some_and(|sp| sp.has_calculations())
        && plan(applied).values.is_empty()
        && applied.items.iter().all(|it| matches!(it, Item::Cond(_)))
        && !model
            .tables
            .iter()
            .any(|t| t.extra.contains_key("calculationGroup"))
        && measures_narrow(model, v, applied)
}

/// The first groups of `g` in the order of visual `v`, a few more than `n`: those of the first values of a number or a day, or of the
/// largest of an aggregate, where each group is a row of it. `None`: another order, or so many groups have one value that these would
/// be too many.
pub(super) fn first_groups(
    s: &Session,
    model: &SemanticModel,
    (v, applied): (&Visual, &Applied),
    g: &Grouped<'_>,
    pushed: &[(&Table, Vec<Pushed>)],
    n: usize,
) -> Option<After> {
    if !g.held.is_empty() || !runs_on(s, g.table, CONNECTORS) {
        return None;
    }
    let is_column: Vec<bool> = (v.fields.iter())
        .map(|f| matches!(f.field, FieldRef::Column { .. }))
        .collect();
    let (at, desc) = super::super::super::order_spec(v, &is_column).first().copied()?;
    let extra = (n / 2).checked_add(TIES)?;
    let most = n.checked_add(extra)?;
    let by = &v.fields.get(at)?.field;
    let FieldRef::Column { table, column } = by else {
        return largest_groups(s, model, (v, applied), g, pushed, (by, desc), (n, most));
    };
    let t = model_table(model, table)?;
    let c = data_column(t, column)?;
    let ordered = matches!(
        c.data_type,
        DataType::Int64 | DataType::Decimal | DataType::DateTime
    );
    if !ordered || c.sort_by_column.is_some() {
        return None;
    }
    let (alias, _) = names_of(g, t, c)?;
    let rows = super::super::counted::rows(s, model, g.table)?;
    let values = super::super::counted::values(s, model, t, c)?;
    if rows <= n.saturating_mul(4) && !s.direct_query.sent || rows / values.max(1) > extra / 2 {
        return None;
    }
    let conds = single_groups(s, model, v, applied, g, pushed, true)?;
    Some(After {
        conds,
        first: Some((alias, desc, most)),
        by_value: false,
    })
}

/// [`first_groups`] in the order of the value `by`, the largest first: those without one come after the others, and are not asked for.
/// Groups in the order of the smallest begin with those without a value, which no order of the source tells from a zero.
fn largest_groups(
    s: &Session,
    model: &SemanticModel,
    (v, applied): (&Visual, &Applied),
    g: &Grouped<'_>,
    pushed: &[(&Table, Vec<Pushed>)],
    (by, desc): (&FieldRef, bool),
    (n, most): (usize, usize),
) -> Option<After> {
    let by = match by {
        FieldRef::Measure { table, measure } => Operand::Measure {
            table: table.clone(),
            name: measure.clone(),
        },
        FieldRef::Aggregation {
            table,
            column,
            function,
        } => Operand::Agg {
            table: table.clone(),
            column: column.clone(),
            function: function.clone(),
        },
        _ => return None,
    };
    let a = value_of(g, &by)?;
    // (many groups have one number of rows)
    if !desc || matches!(a.func, Func::Count | Func::Rows) {
        return None;
    }
    let rows = super::super::counted::rows(s, model, g.table)?;
    if rows <= n.saturating_mul(4) && !s.direct_query.sent {
        return None;
    }
    // (and so they have of a quantity from 1 to 10)
    if let Some(source) = &a.source {
        let named = |c: &&Column| c.source_column.as_ref().unwrap_or(&c.name) == source;
        let c = g.table.columns.iter().find(named)?;
        if rows / super::super::counted::values(s, model, g.table, c)?.max(1) > most.saturating_sub(n) / 2 {
            return None;
        }
    }
    let mut conds = single_groups(s, model, v, applied, g, pushed, true)?;
    conds.push(format!("{} <> null", field(&a.alias)));
    Some(After {
        conds,
        first: Some((a.alias.clone(), desc, most)),
        by_value: true,
    })
}

/// What the groups of `g` name the column `c` of `t` they are keyed by: in their query, and in what it sends.
fn names_of(g: &Grouped<'_>, t: &Table, c: &Column) -> Option<(String, String)> {
    if std::ptr::eq(t, g.table) {
        let keyed = g.keys.iter().any(|k| std::ptr::eq(*k, c));
        let source = c.source_column.clone().unwrap_or_else(|| c.name.clone());
        return keyed.then(|| (source, c.name.to_lowercase()));
    }
    let (j, d) = (g.dims.iter().enumerate()).find(|(_, d)| d.keyed && std::ptr::eq(d.table, t))?;
    if std::ptr::eq(d.key, c) && !d.keyless {
        let sent = match d.via {
            None => d.fk.name.to_lowercase(),
            Some(_) => dim_key(d.pass, j).to_lowercase(),
        };
        return Some((dim_key(d.pass, j), sent));
    }
    let k = d.cols.iter().position(|x| std::ptr::eq(*x, c))?;
    let name = dim_col(d.pass, j, k);
    Some((name.clone(), name.to_lowercase()))
}

/// Leaves of the groups `a` of `g` those before the last value they are in the order of, where the source was to send no more: others
/// may have it too. Whether it was; `None`: no more than `n` are left.
pub(super) fn those_before_the_last(g: &Grouped<'_>, a: &mut Answer, n: usize) -> Option<bool> {
    let (alias, _, most) = g.after.first.as_ref()?;
    let rows = a.data.rows;
    if rows < *most {
        // (those without a value were not sent)
        return (!g.after.by_value).then_some(false);
    }
    let keys = (g.keys.iter().map(|c| (g.table, *c))).chain((g.dims.iter()).flat_map(|d| {
        std::iter::once(d.key)
            .chain(d.cols.iter().copied())
            .map(|c| (d.table, c))
    }));
    let mut named = keys.filter_map(|(t, c)| names_of(g, t, c));
    let sent = match g.after.by_value {
        true => g.aggs.iter().find(|x| x.alias == *alias)?.target.to_lowercase(),
        false => named.find(|(x, _)| x == alias)?.1,
    };
    let by = a.data.columns.get(&sent)?;
    // (what is no number is not where every source puts it)
    if g.after.by_value && !(0..rows).all(|r| number(&cell(by, r)).is_some()) {
        return None;
    }
    let last = by.codes.get(rows.checked_sub(1)?)?;
    let mut kept = rows;
    while kept > 0 && by.codes.get(kept - 1) == Some(last) {
        kept -= 1;
    }
    if kept <= n {
        return None;
    }
    let mut columns = std::collections::HashMap::new();
    for (name, c) in &a.data.columns {
        let values = (0..kept).map(|r| cell(c, r)).collect();
        columns.insert(
            name.clone(),
            std::sync::Arc::new(ColData::from_stored(values).ok()?),
        );
    }
    a.data = std::sync::Arc::new(LiteralTable::of(kept, columns));
    Some(true)
}

/// `applied` with each top N filter the source answers replaced by the list of the values it
/// keeps, and the statements sent for them; `None` when there is none.
pub(in super::super) fn tops(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Option<(Applied, Vec<String>)> {
    // (under a filter on a value the first of a total are told again, among what that filter keeps)
    if !plan(applied).values.is_empty() {
        return None;
    }
    let on_columns = |it: &&Item| match it {
        Item::Cond(c) => c.operands().iter().all(|o| matches!(o, Operand::Col { .. })),
        Item::TopN(_) => false,
    };
    // evaluated under the column filters only, as the evaluator does (`outer_ctx`)
    let under = Applied {
        items: applied.items.iter().filter(on_columns).cloned().collect(),
        ..applied.clone()
    };
    let mut queries = Vec::new();
    let mut out = applied.clone();
    for it in &mut out.items {
        if let Item::TopN(t) = it
            && let Some((cond, sent)) = top_values(s, st, model, v, &under, t)
                .or_else(|| told_here(s, st, model, v, &under, t, limits))
        {
            queries.extend(sent);
            *it = Item::Cond(cond);
        }
    }
    (!queries.is_empty()).then_some((out, queries))
}

/// The table of the column of `t` and of the value it orders by.
fn by_value(t: &TopN) -> Visual {
    let bound = |field: FieldRef| FieldBinding {
        role: "Values".into(),
        field,
        ..FieldBinding::default()
    };
    Visual {
        name: "bicraft_dq_top".into(),
        visual_type: Some("tableEx".into()),
        fields: vec![
            bound(FieldRef::Column {
                table: t.table.clone(),
                column: t.column.clone(),
            }),
            bound(operand_field(&t.by)),
        ],
        ..Visual::default()
    }
}

/// The values of the measure `of` (its table, its name) by the column `key` (the same) of a table, each with a value and the
/// blank among them, from groups of their source and under no filter; `None`: more than `most`, or not so answered.
pub(in crate::preview) fn by_key(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    key: (&str, &str),
    of: (&str, &str),
    most: usize,
) -> Option<Vec<(CellValue, CellValue)>> {
    let bound = |field: FieldRef| FieldBinding {
        role: "Values".into(),
        field,
        ..FieldBinding::default()
    };
    let v = Visual {
        name: "bicraft_dq_by_key".into(),
        visual_type: Some("tableEx".into()),
        fields: vec![
            bound(FieldRef::Column {
                table: key.0.into(),
                column: key.1.into(),
            }),
            bound(FieldRef::Measure {
                table: of.0.into(),
                measure: of.1.into(),
            }),
        ],
        ..Visual::default()
    };
    let limits = PreviewLimits {
        rows_per_visual: most.saturating_add(1),
        ..super::super::super::rls::unlimited(s)
    };
    let mut why = None;
    let told = super::compute(s, st, model, &v, &Applied::default(), &limits, &mut why)?;
    let rows = told["rows"].as_array()?;
    if rows.len() > most || told["truncated"] == true {
        return None;
    }
    let cell = |v: &serde_json::Value| match v {
        serde_json::Value::Null => Some(CellValue::Null),
        serde_json::Value::Bool(b) => Some(CellValue::Bool(*b)),
        serde_json::Value::String(t) => Some(CellValue::Text(t.clone())),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(n) => Some(CellValue::Int(n)),
            None => n.as_f64().map(CellValue::Real),
        },
        _ => None,
    };
    rows.iter()
        .map(|r| Some((cell(r.get(0)?)?, cell(r.get(1)?)?)))
        .collect()
}

/// [`top_values`] where the source does not order them itself, for a column of many values that `v` does not show: they are those
/// of a table of the column and the value, answered from groups of its own. The visual then has no group for each value.
fn told_here(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    v: &Visual,
    under: &Applied,
    t: &TopN,
    limits: &PreviewLimits,
) -> Option<(Cond, Vec<String>)> {
    let only = Applied {
        items: vec![Item::TopN(t.clone())],
        ..Applied::default()
    };
    let column = data_column(model_table(model, &t.table)?, &t.column)?;
    if t.n == 0
        || t.n > MAX_LISTED
        || !matches!(
            column.data_type,
            DataType::String | DataType::Int64 | DataType::Boolean
        )
        || !keyed_by_more(
            s,
            model,
            v,
            &only,
            if s.direct_query.sent { 0 } else { MANY_KEPT },
        )
    {
        return None;
    }
    let mut under = under.clone();
    under.items.extend(only.items);
    let limits = PreviewLimits {
        rows_per_visual: MAX_LISTED.saturating_mul(2),
        top_rows: false,
        offset: 0,
        reduce: false,
        ..*limits
    };
    let mut why = None;
    let told = super::compute(s, st, model, &by_value(t), &under, &limits, &mut why)?;
    let rows = told["rows"].as_array()?;
    if rows.len() >= limits.rows_per_visual || told["truncated"] == true {
        return None;
    }
    let listed = rows.iter().map(|r| match r.get(0)? {
        serde_json::Value::String(t) if !t.is_empty() => Some(vec![Val::Text(t.clone())]),
        serde_json::Value::Bool(true) => Some(vec![Val::Bool(true)]),
        serde_json::Value::Number(n) => {
            let n = n.as_i64().filter(|n| *n != 0 && n.unsigned_abs() < (1 << 53))?;
            Some(vec![Val::Num(n as f64)])
        }
        // (a blank in a list is 0 and an empty text too)
        _ => None,
    });
    let kept = Cond::In {
        exprs: vec![Operand::Col {
            table: t.table.clone(),
            column: t.column.clone(),
        }],
        rows: listed.collect::<Option<_>>()?,
    };
    let tables = told["direct_query"]["tables"].as_array().into_iter().flatten();
    let sent = tables.flat_map(|t| t["queries"].as_array().into_iter().flatten());
    let mut queries: Vec<String> = Vec::new();
    for q in sent.filter_map(|q| q.as_str()) {
        if !queries.iter().any(|x| x == q) {
            queries.push(q.to_string());
        }
    }
    (!queries.is_empty()).then_some((kept, queries))
}

/// The values top N filter `t` keeps under the filters `under`, as a condition on its column, and
/// the statement the source answered; `None` when it is not worth a query or not the source's to
/// tell.
fn top_values(
    s: &Session,
    st: &State,
    model: &SemanticModel,
    v: &Visual,
    under: &Applied,
    t: &TopN,
) -> Option<(Cond, Vec<String>)> {
    if t.n == 0 || t.n > MAX_LISTED {
        return None;
    }
    let table = model_table(model, &t.table)?;
    let column = data_column(table, &t.column)?;
    let by_value = by_value(t);
    let mut why = None;
    let mut g = grouped(
        s,
        st,
        model,
        &by_value,
        under,
        (Way::Joined(Reading::Groups), 0),
        &mut why,
    )?;
    if !runs_on(s, g.table, CONNECTORS) {
        return None;
    }
    // such a server groups by a joined table's texts far slower than it sends the rows
    let joined = g.dims.iter().any(|d| std::ptr::eq(d.table, table));
    if joined && column.data_type == DataType::String && runs_on(s, g.table, SLOW_JOINS) {
        return None;
    }
    let counts = joins(s, model, &mut g, &mut why)?;
    // few values: the visual's groups hold them all, and one query is better than two
    if let Some(j) = g.dims.iter().position(|d| std::ptr::eq(d.table, table))
        && !s.direct_query.sent
    {
        let keys = counts.get(j).copied().flatten()?;
        let alone = v.fields.iter().all(|f| match &f.field {
            FieldRef::Column { table: x, .. } => table.name.same_name(x),
            _ => true,
        });
        if keys <= MANY_VALUES || (alone && keys <= MAX_READ_WHOLE) {
            return None;
        }
    }
    slim(&mut g);
    let pushed = pushable(s, st, model, &by_value, under);
    let mut conds = single_groups(s, model, &by_value, under, &g, &pushed, true)?;
    let a = value_of(&g, &t.by)?;
    let (alias, target) = (a.alias.clone(), a.target.to_lowercase());
    // a blank value is never kept; a count of 0 is blank
    conds.push(if a.func == Func::Count {
        format!("{} >= 1", field(&alias))
    } else {
        format!("{} <> null", field(&alias))
    });
    let shown = match g
        .dims
        .iter()
        .enumerate()
        .find(|(_, d)| std::ptr::eq(d.table, table))
    {
        None => column.name.to_lowercase(),
        // its key is in the fact's column of the relationship
        Some((j, d)) if std::ptr::eq(d.key, column) => match d.via {
            None => d.fk.name.to_lowercase(),
            Some(_) => dim_key(d.pass, j).to_lowercase(),
        },
        Some((j, d)) => {
            let k = d.cols.iter().position(|c| std::ptr::eq(*c, column))?;
            dim_col(d.pass, j, k).to_lowercase()
        }
    };
    let most = t.n.checked_add(TIES)?;
    g.after = After {
        conds,
        first: Some((alias, t.desc, most)),
        by_value: true,
    };
    let sent = answer(s, model, &g, &pushed)?;
    let (names, by) = (sent.data.columns.get(&shown)?, sent.data.columns.get(&target)?);
    let mut kept = sent.data.rows.min(t.n);
    if sent.data.rows > t.n {
        let last = cell(by, t.n.checked_sub(1)?);
        while kept < sent.data.rows && tied(&cell(by, kept), &last)? {
            kept += 1;
        }
        // tied up to the cut: there may be more
        if kept == most {
            return None;
        }
    }
    // (its texts as the column holds them, which the list is compared with)
    let storage = crate::datasrc::text_storage(model, true);
    let member = |v: CellValue| match v {
        CellValue::Text(t) => value(CellValue::Text(storage.stored(&t).into_owned())),
        v => value(v),
    };
    let rows = (0..kept)
        .map(|r| {
            number(&cell(by, r))?;
            member(cell(names, r)).map(|v| vec![v])
        })
        .collect::<Option<Vec<_>>>()?;
    let kept = Cond::In {
        exprs: vec![Operand::Col {
            table: t.table.clone(),
            column: t.column.clone(),
        }],
        rows,
    };
    Some((kept, sent.f.meta.queries.clone()))
}

/// Whether a top N filter of `applied`, one the source did not answer ([`tops`]), would key the
/// groups by more than [`MANY_KEPT`] values of a column visual `v` does not show: a group per
/// customer and year for the sales by year of the ten best customers.
pub(super) fn crowded(s: &Session, model: &SemanticModel, v: &Visual, applied: &Applied) -> bool {
    keyed_by_more(s, model, v, applied, MANY_KEPT)
}

/// [`crowded`], of more than `most` values.
fn keyed_by_more(s: &Session, model: &SemanticModel, v: &Visual, applied: &Applied, most: usize) -> bool {
    applied.items.iter().any(|it| {
        let Item::TopN(t) = it else { return false };
        let shown = v.fields.iter().any(|f| {
            matches!(&f.field, FieldRef::Column { table, column }
                if table.eq_ignore_ascii_case(&t.table) && column.eq_ignore_ascii_case(&t.column))
        });
        let values = || {
            let table = model_table(model, &t.table)?;
            others::keys(s, model, table, data_column(table, &t.column)?)
        };
        !shown && values().is_none_or(|v| v.len() > most)
    })
}

/// Whether two values order a top N alike; `None`: one of them is no number. Whole numbers and amounts are compared as they are: past
/// 2^53 two of them may have one double.
fn tied(a: &CellValue, b: &CellValue) -> Option<bool> {
    let (x, y) = (number(a)?, number(b)?);
    Some(match (a, b) {
        (CellValue::Int(a), CellValue::Int(b)) | (CellValue::Decimal(a), CellValue::Decimal(b)) => a == b,
        _ => x == y,
    })
}

/// The finite number a value is ordered by.
fn number(v: &CellValue) -> Option<f64> {
    let x = match v {
        CellValue::Int(n) | CellValue::Decimal(n) => *n as f64,
        CellValue::Real(x) | CellValue::DateTime(x) => *x,
        _ => return None,
    };
    x.is_finite().then_some(x)
}

/// The filter value of a column's value that no blank equals.
fn value(v: CellValue) -> Option<Val> {
    match v {
        CellValue::Int(n) if n != 0 && n.unsigned_abs() < (1 << 53) => Some(Val::Num(n as f64)),
        CellValue::DateTime(x) if x != 0.0 => Some(Val::Date(x)),
        CellValue::Text(t) if !t.is_empty() => Some(Val::Text(t)),
        CellValue::Bool(true) => Some(Val::Bool(true)),
        _ => None,
    }
}
