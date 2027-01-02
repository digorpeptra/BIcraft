//! Aggregations sent to a DirectQuery table's source (G10, second and third lots; BIcraft's own
//! design, see `preview_dq.rs` and docs/formats/model-objects.md "DirectQuery evaluation").
//!
//! A visual whose values are only grouped sums, counts, minimums, maximums, distinct counts and
//! averages of one DirectQuery table (the fact), grouped and filtered by its own columns and by
//! columns of tables it reaches through many-to-one relationships, does not need the fact's
//! rows: [`compute`] asks the source for one row per group instead, by wrapping the fact's query
//! in a `Table.Group` that folds into a `GROUP BY` (docs/formats/data-sources.md "Query
//! folding"), and evaluates the visual over those groups:
//!
//! - the group keys are the visual's columns, their sort-by columns, the columns its filters
//!   test and the columns it counts distinct values of, so every filter, every grouping and every
//!   total of the visual can be computed from the groups exactly;
//! - an implicit `Sum`, `Min` or `Max` of a column reads that column as the groups' sums,
//!   minimums or maximums (adding sums up, the minimum of minimums, …); an implicit average or
//!   count reads a hidden measure of the groups' sums and counts instead (the visual's field is
//!   swapped for it on a copy of the visual, its name and kind kept);
//! - a measure that is `SUM`, `MIN`, `MAX`, `COUNT`, `COUNTA`, `AVERAGE` of a column, or
//!   `COUNTROWS` of the table, reads a hidden column of the groups' aggregate instead (`COUNTROWS`
//!   and the counts are summed, `AVERAGE` is the summed sum over the summed count; a count of 0
//!   is blank, as DAX's `COUNT` of no value), `DISTINCTCOUNT` counts the key's values;
//! - a measure `SUMX`, `AVERAGEX`, `MINX`, `MAXX` or `COUNTX` of the table, or of a `FILTER` of
//!   it, over a row expression (`preview_dq_row.rs`: columns, `RELATED` columns, constants, `+`,
//!   `-`, `*`, divisions, `IF`, `SWITCH`, the filter's conditions) reads a hidden column of the
//!   groups' aggregate of the
//!   rows' values, which the source computes (`List.Sum(Table.TransformRows(_, each …))`); a
//!   row expression with a guard (a division by a column, Currency arithmetic) also gets a hidden
//!   count of the rows the source would not compute as DAX does, and a visual whose groups count
//!   any takes the row path; one whose rows' values may be DAX's +∞, -∞ or NaN (a value divided
//!   by a blank or 0) gets hidden counts of each instead, and the measure gives DAX's aggregate
//!   from them ([`infinite`]); one whose rows mix a Currency with another kind (`IF` branches)
//!   gets the sums and counts of every row's double and of the Currency rows alone, and the
//!   measure takes the Currency aggregate where every value of the group is a Currency.
//!
//! A measure made of several of these (`DIVIDE(SUM(…), [Units])`, a `CALCULATE`, last year's value)
//! has each read so where it stands and the rest evaluated over the groups
//! (`preview_dq_composite.rs`).
//!
//! A dimension is grouped by the columns the visual reads, and by its key only where something
//! reads the key or counts its rows ([`slim`]), or a list may show the member of no row
//! ([`blank_group`]); one small enough is not joined at all, the fact
//! grouped by its own key ([`fewer_joins`]).
//!
//! A column of another table (a dimension) is read through a join: the dimension must be a
//! DirectQuery or Dual table of the same connection, on the one side of an active many-to-one
//! relationship from the fact, filtering one way or both ([`relation`]), on whole-number keys, or
//! on text keys the source matches as the model does ([`text_join`]: as stored, or both sides
//! upper-cased without trailing spaces by a `Table.AddColumn` the join folds on). Text keys no
//! join of the source matches as the model does (a source upper-casing `ß`, `é` or the Turkish
//! `i` otherwise) are not joined: the fact is grouped by its key as stored and the dimension read
//! whole ([`KeyJoin::Whole`], [`Dim::apart`]), so DAX relates them as over the rows; a key the
//! source cannot compare exactly keeps the rows ([`KeyJoin::Unread`]). Every visual
//! that could have been grouped and reads the rows says why in its note (`rows_because`). Its
//! query is joined (`Table.NestedJoin` + `Table.ExpandTableColumn`, a `LEFT JOIN` at the source)
//! on its rows whose key is not null, and its key and the columns the visual reads become group
//! keys. The copy of the model then holds, for the dimension, one row per key the groups name, and
//! for the fact the groups with its relationship column holding the dimension's key (blank when
//! no dimension row matched, so those rows go to the blank member, as with the rows). A
//! dimension the visual reads through another one (a snowflake: fact → d1 → … → dN, up to five
//! such relationships, the only path between the fact and dN) is joined the same way, each table
//! after the one before it on that table's joined column: every table of the chain is a group
//! key, the one before holding the relationship's column, and the copy holds each one's rows.
//! When some group's chain breaks (a fact row reaching no row of a middle table), that row
//! belongs to the blank row of every later table, and which of the visual's groups take it
//! depends on every row of those tables, so the copy holds the dimensions the visual reads as
//! the source holds them, read whole with the visual's filters ([`whole`]). A dimension related
//! many-to-many (a limited relationship, [`relation_many`]) is not joined: the fact's column of
//! the relationship is a group key and the copy holds the dimension read whole, so DAX relates
//! each group to every dimension row of its key, no group to a key the dimension lacks, and the
//! total counts each group once, as over the rows; a table reached through it (or a many-to-many
//! step of a snowflake, the table before it holding the relationship's column) is read whole too
//! ([`Dim::apart`]), and so is a dimension whose relationship's column the groups hold as it is
//! (a many-to-many dimension's, one the visual shows). A
//! dimension only an iterator's `RELATED` reads is joined the same way for its values, but is not
//! a group key: the copy holds no row of it. Such a dimension may also be reached through middle
//! tables (fact → m1 → … → dimension, up to five such relationships, the only path between the
//! fact and the dimension through relationships active or not): each table is joined after the
//! one before it, on that table's joined column, so a missing row at any step gives a blank, as
//! `RELATED` does.
//!
//! Measures that activate an inactive relationship of the fact (`USERELATIONSHIP`) are answered
//! by a query of their own joining its dimension on that relationship, one per relationship and
//! one for the other measures (a pass each, [`Grouped::pass`]), all over the same keys; the copy
//! of the fact holds every pass's groups one after the other, each measure's columns blank in
//! the other passes' groups, and keeps the model's relationships, each such measure activating
//! its own over the groups. A relationship so activated may filter both ways (joined as one way:
//! the copy keeps it) or be many-to-many (its dimension read whole, [`activated_many`]), and a
//! snowflake is joined in every pass, its first step on the relationship the pass activates when
//! that one links the fact to it ([`chain`]); so is a `RELATED` reached through middle tables in
//! such a pass, as `RELATED` follows the activated relationship (G204).
//!
//! Measures of several facts (sales and purchases by product and month) are answered by a query per
//! fact ([`Grouped::several`]), each grouped by the visual's columns that fact reaches: a column it
//! does not reach does not filter it. The copy holds each fact's groups and the dimensions as their
//! source holds them, so DAX relates both facts to them as over the rows. That holds while filters
//! cross relationships one way: one crossing both ways would take a filter from one fact's rows to
//! the other through the dimension's, which groups do not name.
//!
//! Measures that read how many rows have each value (`MEDIAN`, the percentiles, the deviations) make the column a
//! group key and count each group's rows ([`Grouped::counted`]): the copy holds each group as many times, its
//! aggregates once (`super::counted::repeated`), so the source sends the different values of each group
//! with their number. So do the functions over the rows themselves (`composite::Reading`), where a visual cannot be
//! answered otherwise; the copy then lacks the columns the groups do not hold, and an evaluation that asks for one is void.
//!
//! Where a relationship keeps the source from grouping a fact by a dimension's columns (one that filters another fact, a
//! many-to-many one, a table of another connection, a key held twice), each fact is grouped by its own columns of the
//! relationships and the other tables are read whole ([`Way::Apart`]): the copy then relates them as the model does, whichever way
//! filters go. A table related to nothing the visual aggregates (`TREATAS`) is read whole too ([`Grouped::held`]).
//!
//! The tables related to the visual's that it does not read are not read either
//! (`preview_dq_others.rs`).
//!
//! A filter on a measure or an aggregation, and a top N filter, are answered from the groups too,
//! which hold what they read; the source applies them itself where it can
//! (`preview_dq_having.rs`).
//!
//! The visual runs on a state of its own over a copy of the model whose tables have those
//! columns (`State::dq_model`), so nothing of the session sees the groups as the tables' rows.
//! Any other visual, a query the source would not run whole (a key of a non-binary collation,
//! tables of two connections, …) or a failing grouped query takes the row path of
//! `preview_dq.rs`.

use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, DataType, Measure, Relationship, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use super::super::filters::{Applied, Cond, Item, Operand};
use super::super::store::{ColData, LiteralTable, literal_key, model_table};
use super::super::{
    PreviewLimits, State, compute_visual, field_params, format, listed_table, plan, sparks, viscalc,
};
use super::{
    Fetched, Meta, Pushed, Shape, asking, cache, computed_over, isolated, key_of, learn, m_text, note,
    options, pushable, run, runs_whole, wrap,
};
use crate::Session;
use composite::Reading;

#[path = "preview_dq_composite.rs"]
mod composite;
#[path = "preview_dq_flows.rs"]
mod flows;
#[path = "preview_dq_formats.rs"]
pub(super) mod formats;
#[path = "preview_dq_having.rs"]
pub(super) mod having;
#[path = "preview_dq_items.rs"]
pub(super) mod items;
#[path = "preview_dq_levels.rs"]
mod levels;
#[path = "preview_dq_others.rs"]
pub(super) mod others;
#[path = "preview_dq_periods.rs"]
mod periods;
#[path = "preview_dq_query.rs"]
pub(super) mod query;
pub(super) use query::constant;
#[path = "preview_dq_row.rs"]
mod row;

/// What the source computes for one column of the groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Func {
    Sum,
    Min,
    Max,
    /// The non-blank values.
    Count,
    Rows,
}

/// One aggregate column of the groups: its name in the copied table (the visual's column for an
/// implicit aggregation, a hidden alias for a measure's), its source alias, what it computes of
/// which source column, and its type.
#[derive(Debug, Clone)]
struct Agg {
    target: String,
    alias: String,
    func: Func,
    source: Option<String>,
    /// `func` of the rows' values of this M row expression (`source` is `None`).
    row: Option<String>,
    data_type: DataType,
}

/// A DAX measure this module can answer from the groups: `FUNC(table[column])`,
/// `COUNTROWS(table)`, or an iterator `SUMX(table, e)` (`MINX`, `MAXX`, `COUNTX`, `AVERAGEX`,
/// over `table` or `FILTER(table, c)`), read as `SUM` (`MIN`, …) of `column` when `e` is one of
/// the table's columns and there is no filter, else of the row expression `row`.
#[derive(Debug, PartialEq)]
struct Simple {
    func: String,
    table: String,
    column: Option<String>,
    /// An iterator's row expression and its `FILTER` condition.
    row: Option<Box<(bicraft_dax::ast::Expr, Option<bicraft_dax::ast::Expr>)>>,
    /// An iterator names a column without its table (`[a]`): no measure may have that name.
    bare: bool,
    /// `CALCULATE(…, USERELATIONSHIP(a, b))` around it: the two columns, `(table, column)` each.
    activates: Option<Box<[(String, String); 2]>>,
    /// The columns whose combinations are counted ([`COMBINATIONS`], [`MEAN`]), each with its table ([`of_keys`]).
    over: Vec<(String, String)>,
}

/// `COUNTROWS(SUMMARIZE(t, t[a], t[b]))`: how many combinations the rows of `t` hold.
const COMBINATIONS: &str = "COUNT OF COMBINATIONS";
/// `AVERAGEX(SUMMARIZE(t, t[a]), SUM(t[x]))`: what the rows of a combination add up to, on average. The average of the sums is
/// the sum of all by the number of the combinations that have one.
const MEAN: &str = "MEAN OF COMBINATIONS";

/// `SUMX(table, e)` or `SUMX(FILTER(table, c), e)` (also `MINX`, `MAXX`, `COUNTX`,
/// `AVERAGEX`), read as the matching aggregate of `e`: of a column of the table (qualified or
/// not) when `e` is one and there is no filter, else of the row expression (bound by
/// `row::bind`).
/// `COUNTROWS(FILTER(table, c))` counts a constant of the rows kept.
fn iterator_of(e: &bicraft_dax::ast::Expr) -> Option<Simple> {
    use bicraft_dax::ast::Expr;
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    // the rows a filter keeps: a value counted on each
    if name.eq_ignore_ascii_case("COUNTROWS")
        && let [
            Some(
                over @ Expr::Call {
                    name: filter, args, ..
                },
            ),
        ] = args.as_slice()
        && filter.eq_ignore_ascii_case("FILTER")
        && let [Some(Expr::Name { name: table, .. }), Some(c)] = args.as_slice()
    {
        let one = Expr::Number {
            text: "1".into(),
            span: over.span(),
        };
        return Some(Simple {
            func: "COUNT".into(),
            table: table.clone(),
            column: None,
            row: Some(Box::new((one, Some(c.clone())))),
            bare: false,
            activates: None,
            over: Vec::new(),
        });
    }
    let func = match name.to_ascii_uppercase().as_str() {
        "SUMX" => "SUM",
        "MINX" => "MIN",
        "MAXX" => "MAX",
        "COUNTX" => "COUNT",
        "AVERAGEX" => "AVERAGE",
        _ => return None,
    };
    let [Some(over), Some(body)] = args.as_slice() else {
        return None;
    };
    let (table, filter) = match over {
        Expr::Name { name, .. } => (name, None),
        Expr::Call { name, args, .. } if name.eq_ignore_ascii_case("FILTER") => match args.as_slice() {
            [Some(Expr::Name { name, .. }), Some(c)] => (name, Some(c.clone())),
            _ => return None,
        },
        _ => return None,
    };
    if filter.is_none()
        && let Expr::Column {
            table: t,
            name,
            variation: None,
            ..
        } = body
        && t.as_deref().is_none_or(|t| t.eq_ignore_ascii_case(table))
    {
        return Some(Simple {
            func: func.to_string(),
            table: table.clone(),
            column: Some(name.clone()),
            row: None,
            bare: t.is_none(),
            activates: None,
            over: Vec::new(),
        });
    }
    Some(Simple {
        func: func.to_string(),
        table: table.clone(),
        column: None,
        row: Some(Box::new((body.clone(), filter))),
        bare: false,
        activates: None,
        over: Vec::new(),
    })
}

/// `name(table[column])` or `name(table)`, with `'quoted'` table names; `None` for anything else.
fn simple(expr: &str) -> Option<Simple> {
    let b = expr.trim();
    let open = b.find('(')?;
    let func = b.get(..open)?.trim().to_ascii_uppercase();
    if func.is_empty() || !func.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let inner = b.get(open + 1..)?.trim_end().strip_suffix(')')?.trim();
    let (table, rest) = if let Some(q) = inner.strip_prefix('\'') {
        let mut name = String::new();
        let mut it = q.char_indices().peekable();
        let mut end = None;
        while let Some((i, ch)) = it.next() {
            if ch == '\'' {
                if it.peek().is_some_and(|(_, c)| *c == '\'') {
                    it.next();
                    name.push('\'');
                    continue;
                }
                end = Some(i + 1);
                break;
            }
            name.push(ch);
        }
        (name, q.get(end?..)?)
    } else {
        let n = inner
            .find(|c: char| !(c.is_alphanumeric() || c == '_'))
            .unwrap_or(inner.len());
        (inner.get(..n)?.to_string(), inner.get(n..)?)
    };
    if table.is_empty() {
        return None;
    }
    let rest = rest.trim();
    let column = if rest.is_empty() {
        None
    } else {
        let body = rest.strip_prefix('[')?.strip_suffix(']')?;
        // `]]` is an escaped `]`; a lone one ends the name early
        if body.replace("]]", "").contains(']') {
            return None;
        }
        Some(body.replace("]]", "]"))
    };
    Some(Simple {
        func,
        table,
        column,
        row: None,
        bare: false,
        activates: None,
        over: Vec::new(),
    })
}

/// `CALCULATE(m, USERELATIONSHIP(t1[c1], t2[c2]))` where `m` is `FUNC(table[column])`,
/// `COUNTROWS(table)` or an iterator ([`iterator_of`]): `m` read with the relationship it activates.
fn activated(expr: &str) -> Option<Simple> {
    use bicraft_dax::ast::Expr;
    let (Some(Expr::Call { name, args, .. }), diags) = bicraft_dax::parse_expression(expr) else {
        return None;
    };
    if !diags.is_empty() || !name.eq_ignore_ascii_case("CALCULATE") {
        return None;
    }
    let [
        Some(inner),
        Some(Expr::Call {
            name: uses,
            args: cols,
            ..
        }),
    ] = args.as_slice()
    else {
        return None;
    };
    if !uses.eq_ignore_ascii_case("USERELATIONSHIP") {
        return None;
    }
    let column = |e: &Option<Expr>| match e {
        Some(Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        }) => Some((t.clone(), name.clone())),
        _ => None,
    };
    let [a, b] = cols.as_slice() else {
        return None;
    };
    let pair = Box::new([column(a)?, column(b)?]);
    let mut m = match inner {
        Expr::Call { name, args, .. } => match args.as_slice() {
            [
                Some(Expr::Column {
                    table: Some(t),
                    name: c,
                    variation: None,
                    ..
                }),
            ] => Simple {
                func: name.to_ascii_uppercase(),
                table: t.clone(),
                column: Some(c.clone()),
                row: None,
                bare: false,
                activates: None,
                over: Vec::new(),
            },
            [Some(Expr::Name { name: t, .. })] => Simple {
                func: name.to_ascii_uppercase(),
                table: t.clone(),
                column: None,
                row: None,
                bare: false,
                activates: None,
                over: Vec::new(),
            },
            _ => iterator_of(inner)?,
        },
        _ => return None,
    };
    m.activates = Some(pair);
    Some(m)
}

/// `'table'[column]` in DAX.
fn dax_ref(table: &str, column: &str) -> String {
    format!("'{}'[{}]", table.replace('\'', "''"), column.replace(']', "]]"))
}

fn numeric(t: DataType) -> bool {
    matches!(t, DataType::Int64 | DataType::Double | DataType::Decimal)
}

/// The connectors whose sources hold NaN and give it as a column's maximum, where a NaN makes
/// DAX's maximum NaN, not its minimum, and no comparison with it holds: those that order it after every other
/// number (PostgreSQL's "Numeric Types", Snowflake's "Data types for floating-point numbers",
/// Databricks' "NaN semantics"), and those whose connector asks for it (ClickHouse, Trino).
const NAN_GREATEST: &[&str] = &["postgresql", "snowflake", "databricks", "clickhouse", "starburst"];

/// A table the fact reaches through a many-to-one relationship, joined at the source, or
/// through a chain of them (`via`), each table of a chain the visual reads keyed.
struct Dim<'m> {
    table: &'m Table,
    /// The relationship's column (many side: the fact's, or the table's before it in a chain)
    /// and the dimension's key (one side).
    fk: &'m Column,
    key: &'m Column,
    /// For a dimension reached through a table joined before it: the grouped query's
    /// column holding that table's `fk`, the join's left key (else the fact's `fk`).
    via: Option<String>,
    /// The dimension of the chain before it, by its index in [`Grouped::dims`] (`None`: related
    /// to the fact).
    after: Option<usize>,
    /// Whether the visual reads the dimension: its key and `cols` are group keys, and the copy
    /// holds its rows. Otherwise only iterators' `RELATED` read it (`vals`).
    keyed: bool,
    /// The dimension's other data columns the visual reads.
    cols: Vec<&'m Column>,
    /// The dimension's columns iterators read with `RELATED`, joined but not group keys.
    vals: Vec<&'m Column>,
    /// The pass whose query joins it ([`Grouped::pass`]).
    pass: usize,
    /// Joined on its text keys upper-cased, trailing spaces dropped ([`text_join`]), each side a
    /// `Table.AddColumn` of `Text.Upper(Text.TrimEnd(key, " "))`.
    upper: bool,
    /// Not joined: the table before it (the fact, or the dimension before it in a chain) holds
    /// the relationship's column as a key, and the dimension is read as its source holds it
    /// ([`whole`]): related many-to-many ([`relation_many`]), reached through such a dimension,
    /// or whose relationship's column the groups also hold as it is ([`grouped`]'s end).
    apart: bool,
    /// Whether the visual or a filter reads its key column itself.
    key_read: bool,
    /// Grouped by the columns the visual reads and not by its key ([`slim`]).
    keyless: bool,
    /// Joined as its first [`JOINED_ROWS`] rows, which are all of them ([`joins`]).
    cut: bool,
    /// Its days as the groups stand on them, the first of each period (`preview_dq_periods.rs`).
    periods: Option<Arc<periods::Periods>>,
}

impl<'m> Dim<'m> {
    fn col(&mut self, c: &'m Column) {
        self.key_read |= std::ptr::eq(c, self.key);
        if !std::ptr::eq(c, self.key) && !self.cols.iter().any(|x| std::ptr::eq(*x, c)) {
            self.cols.push(c);
        }
    }

    /// The grouped query's column of `c`, the `j`-th dimension's: one the join reads already
    /// (each is joined once), else a `RELATED` column added to it.
    fn joined(&mut self, j: usize, c: &'m Column) -> String {
        if self.keyed && std::ptr::eq(c, self.key) {
            return dim_key(self.pass, j);
        }
        if let Some(k) = self.cols.iter().position(|x| std::ptr::eq(*x, c)) {
            return dim_col(self.pass, j, k);
        }
        let k = match self.vals.iter().position(|x| std::ptr::eq(*x, c)) {
            Some(k) => k,
            None => {
                self.vals.push(c);
                self.vals.len() - 1
            }
        };
        dim_val(self.pass, j, k)
    }
}

/// The start of the names pass `pass` adds to the copy (the first pass's as before passes).
fn prefix(pass: usize) -> String {
    if pass == 0 {
        "bicraft_dq_".to_string()
    } else {
        format!("bicraft_dq_p{pass}_")
    }
}

/// The group column of pass `pass`'s dimension `j`'s key, and of its `k`-th column.
fn dim_key(pass: usize, j: usize) -> String {
    format!("{}d{j}_key", prefix(pass))
}

fn dim_col(pass: usize, j: usize, k: usize) -> String {
    format!("{}d{j}_{k}", prefix(pass))
}

/// The joined column of pass `pass`'s dimension `j`'s `k`-th `RELATED` column.
fn dim_val(pass: usize, j: usize, k: usize) -> String {
    format!("{}d{j}_v{k}", prefix(pass))
}

/// An implicit aggregation of the visual answered by a hidden measure of the copy.
struct Swap {
    field: usize,
    measure: String,
    label: String,
    data_type: &'static str,
}

/// Whether visual `v` has a value beside its columns.
fn valued(v: &Visual) -> bool {
    v.fields
        .iter()
        .any(|f| matches!(f.field, FieldRef::Measure { .. } | FieldRef::Aggregation { .. }))
}

/// Whether visual `v` shows the items of a field that have no data.
pub(super) fn shows_all(v: &Visual) -> bool {
    let query = v.visual_extra.get("query");
    v.fields
        .iter()
        .any(|b| bicraft_report::query::show_all(query, &b.role))
}

/// Whether visual `v` has values, and none where the rows of the tables they aggregate give none
/// ([`composite::Composite::strict`]).
pub(in crate::preview) fn valued_by_rows(model: &SemanticModel, v: &Visual, applied: &Applied) -> bool {
    let p = plan(applied);
    let text = serde_json::to_string(v).unwrap_or_default();
    let filtered = |m: &Measure| {
        p.items
            .iter()
            .filter_map(|it| match it {
                Item::TopN(t) => Some(&t.by),
                Item::Cond(_) => None,
            })
            .chain(p.values.iter().flat_map(Cond::operands))
            .any(|o| matches!(o, Operand::Measure { name, .. } if name.eq_ignore_ascii_case(&m.name)))
    };
    let named: Vec<(&str, &str)> = model
        .tables
        .iter()
        .flat_map(|t| t.measures.iter())
        .filter(|m| text.contains(&serde_json::to_string(&m.name).unwrap_or_default()) || filtered(m))
        .map(|m| (m.name.as_str(), m.expression.as_str()))
        .collect();
    valued(v)
        && !having::blank_passes(model, &p.values)
        && !shows_all(v)
        && !items::apply(model, v, applied)
        && composite::read(model, &named, &[], None, Reading::Groups).is_some_and(|c| c.strict)
}

/// What a visual needs of its DirectQuery table, grouped.
struct Grouped<'m> {
    table: &'m Table,
    /// Data columns of `table` the groups are keyed by.
    keys: Vec<&'m Column>,
    aggs: Vec<Agg>,
    /// The visual's measures taken apart, and its leaves this pass answers, each rewritten over
    /// the aggregate columns: (its place in the leaves, its new expression).
    parts: composite::Composite<'m>,
    leaves: Vec<(usize, String)>,
    /// Hidden measures added to the copy: (name, expression).
    added: Vec<(String, String)>,
    swaps: Vec<Swap>,
    dims: Vec<Dim<'m>>,
    /// Source columns of the fact the row expressions read.
    reads: Vec<String>,
    /// Hidden aggregate columns counting the rows whose row expression the source would not
    /// compute as DAX does (`row::Bound::guards`): any count takes the visual to the rows.
    guards: Vec<String>,
    /// Hidden maximums of the double columns whose NaN the source compares otherwise than DAX does
    /// ([`NAN_GREATEST`]): a NaN in one takes the visual to the rows.
    nans: Vec<String>,
    /// Which of the visual's `passes` this is: the measures of one set of relationships (those
    /// that activate one inactive relationship by `USERELATIONSHIP`, or those that activate
    /// none), answered by a query of their own whose groups the copy stacks with the others'.
    pass: usize,
    passes: usize,
    /// The passes are the visual's facts, one each, and not sets of relationships of one fact.
    several: bool,
    /// Whether the visual has values where the groups are only ([`composite::Composite::strict`]);
    /// not over several facts, a dimension row of one having none of another.
    strict: bool,
    /// The visual's aggregations its filters read, answered by hidden measures of the copy
    /// ([`Swap`] for a field): (the operand, the measure).
    operands: Vec<(Operand, String)>,
    /// What the source does with the groups before it sends them.
    after: having::After,
    /// Whether how many rows each group has is seen: the column that counts them.
    counted: Option<String>,
    /// The tables read as they are, with the columns read of each: those that no fact reaches, and with
    /// [`Way::Apart`] every table but the facts.
    held: Vec<(&'m Table, Vec<&'m Column>)>,
    /// The way the visual is answered.
    way: Way,
    /// The columns whose distinct values the source counts for each cell ([`Way::Counts`]), each with what reads it.
    distinct: Vec<levels::Asked<'m>>,
    /// The columns of the fact whose values the measures count or weigh, group keys for that.
    seen: Vec<&'m Column>,
    levels: Vec<levels::Level>,
}

/// The ways to answer a visual from groups, tried in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// The dimensions joined, the distinct counts of columns of many values the source's own (`preview_dq_levels.rs`).
    Counts,
    /// The dimensions joined to the fact, or read beside it.
    Joined(Reading),
    /// Every table but the facts read whole, each fact grouped by its columns of the relationships.
    Apart(Reading),
}

const WAYS: [Way; 7] = [
    Way::Counts,
    Way::Joined(Reading::Groups),
    Way::Apart(Reading::Groups),
    Way::Joined(Reading::Rows),
    Way::Apart(Reading::Rows),
    Way::Joined(Reading::Iterated),
    Way::Apart(Reading::Iterated),
];

impl Way {
    fn reading(self) -> Reading {
        match self {
            Way::Counts => Reading::Groups,
            Way::Joined(r) | Way::Apart(r) => r,
        }
    }

    fn apart(self) -> bool {
        matches!(self, Way::Apart(_))
    }
}

impl<'m> Grouped<'m> {
    fn key(&mut self, c: &'m Column) {
        if !self.keys.iter().any(|k| std::ptr::eq(*k, c)) {
            self.keys.push(c);
        }
    }

    /// The hidden column that counts the rows of each group, if there is one.
    fn hidden_rows(&self) -> Option<&str> {
        let a = self
            .aggs
            .iter()
            .find(|a| a.func == Func::Rows && a.target == a.alias)?;
        Some(&a.alias)
    }

    /// Column `c` read of the table held `t`.
    fn hold(&mut self, t: &'m Table, c: &'m Column) {
        if let Some((_, cols)) = self.held.iter_mut().find(|(x, _)| std::ptr::eq(*x, t))
            && !cols.iter().any(|x| std::ptr::eq(*x, c))
        {
            cols.push(c);
        }
    }

    /// The hidden aggregate column of `func` over `c` (`None`: the rows), added once.
    fn hidden(&mut self, func: Func, c: Option<&Column>) -> String {
        let source = c.map(|c| c.source_column.clone().unwrap_or_else(|| c.name.clone()));
        if let Some(a) = self
            .aggs
            .iter()
            .find(|a| a.func == func && a.source == source && a.row.is_none() && a.target == a.alias)
        {
            return a.target.clone();
        }
        let alias = format!("{}{}", prefix(self.pass), self.aggs.len());
        let data_type = match (func, c) {
            (Func::Count | Func::Rows, _) | (_, None) => DataType::Int64,
            (_, Some(c)) => c.data_type,
        };
        self.aggs.push(Agg {
            target: alias.clone(),
            alias: alias.clone(),
            func,
            source,
            row: None,
            data_type,
        });
        alias
    }

    /// The hidden aggregate column of `func` over the rows' values of the row expression `m` of
    /// kind `kind`, added once: a whole number for a count.
    fn hidden_row(&mut self, func: Func, m: &str, kind: row::Kind) -> String {
        if let Some(a) = self
            .aggs
            .iter()
            .find(|a| a.func == func && a.row.as_deref() == Some(m))
        {
            return a.target.clone();
        }
        let alias = format!("{}{}", prefix(self.pass), self.aggs.len());
        let data_type = if func == Func::Count {
            DataType::Int64
        } else {
            kind.data_type()
        };
        self.aggs.push(Agg {
            target: alias.clone(),
            alias: alias.clone(),
            func,
            source: None,
            row: Some(m.to_string()),
            data_type,
        });
        alias
    }

    /// A fact column both a group key and a joined dimension's relationship column (the column
    /// of a many-to-many dimension, one the visual shows or counts): that dimension is read whole
    /// instead ([`Dim::apart`]), the column holding its own values, which DAX relates as over the
    /// rows; so is each dimension joined after one read whole. `None` when such a dimension is
    /// one `RELATED` reads (its values come from the join).
    fn settle(&mut self) -> Option<()> {
        while let Some(j) = self.dims.iter().position(|d| {
            !d.apart
                && match d.after {
                    None => d.keyed && self.keys.iter().any(|k| std::ptr::eq(*k, d.fk)),
                    Some(p) => self.dims.get(p).is_some_and(|x| x.apart),
                }
        }) {
            let d = self.dims.get_mut(j)?;
            if !d.keyed || !d.vals.is_empty() {
                return None;
            }
            d.apart = true;
            d.via = None;
        }
        Some(())
    }

    /// Dimension `j` read whole rather than joined ([`Dim::apart`]), the table before it holding
    /// the relationship's column as it is (a group key of the fact, or a column of the join of the
    /// dimension before it), so DAX relates the two in the copy as it relates the rows, by the
    /// model's own comparison of the keys; then [`Grouped::settle`]. `None` for a dimension
    /// `RELATED` reads (its values come from the join) or whose fact column an implicit
    /// aggregation reads.
    fn apart(&mut self, j: usize) -> Option<()> {
        let d = self.dims.get(j)?;
        let (fk, after) = (d.fk, d.after);
        if !d.keyed || !d.vals.is_empty() {
            return None;
        }
        match after {
            None => {
                if self.aggs.iter().any(|a| a.target.eq_ignore_ascii_case(&fk.name)) {
                    return None;
                }
                self.key(fk);
            }
            Some(p) => self.dims.get_mut(p)?.col(fk),
        }
        let d = self.dims.get_mut(j)?;
        d.apart = true;
        d.via = None;
        d.upper = false;
        self.settle()
    }

    /// `c` read as the groups' `func` of it (an implicit aggregation of the visual).
    fn implicit(&mut self, func: Func, c: &Column) -> Option<()> {
        if let Some(a) = self.aggs.iter().find(|a| a.target == c.name) {
            return (a.func == func).then_some(());
        }
        let alias = format!("{}{}", prefix(self.pass), self.aggs.len());
        self.aggs.push(Agg {
            target: c.name.clone(),
            alias,
            func,
            source: Some(c.source_column.clone().unwrap_or_else(|| c.name.clone())),
            row: None,
            data_type: c.data_type,
        });
        Some(())
    }

    /// A hidden measure `expr` of the copy: its name.
    fn measure(&mut self, expr: String) -> String {
        let measure = format!("{}m{}", prefix(self.pass), self.added.len());
        self.added.push((measure.clone(), expr));
        measure
    }

    /// The implicit aggregation `function` of `c` read from the groups: as the copy's column of
    /// that name (`None`), or as a DAX expression over hidden ones with what the visual calls it
    /// and its type.
    #[allow(clippy::type_complexity)]
    fn aggregation(
        &mut self,
        function: &str,
        c: &'m Column,
    ) -> Option<Option<(String, &'static str, &'static str)>> {
        let ordered = numeric(c.data_type) || c.data_type == DataType::DateTime;
        // the relationship's column of a dimension joined holds the dimension's key in the copy
        let related = self
            .dims
            .iter()
            .any(|d| d.keyed && d.after.is_none() && std::ptr::eq(d.fk, c));
        let (func, what) = match function {
            "Sum" => (Func::Sum, "Sum"),
            "Min" => (Func::Min, "Min"),
            _ => (Func::Max, "Max"),
        };
        match function {
            "Sum" | "Min" | "Max" if related && ordered && (func != Func::Sum || numeric(c.data_type)) => {
                let column = dax_ref(&self.table.name, &self.hidden(func, Some(c)));
                let expr = format!("{}({column})", what.to_ascii_uppercase());
                return Some(Some((expr, what, c.data_type.as_tmsl()?)));
            }
            "Sum" if numeric(c.data_type) => self.implicit(Func::Sum, c)?,
            "Min" if ordered => self.implicit(Func::Min, c)?,
            "Max" if ordered => self.implicit(Func::Max, c)?,
            // "Count" is the distinct count: its values are keys
            "Count" => {
                self.seen.push(c);
                self.key(c);
            }
            "Avg" if numeric(c.data_type) => {
                let sum = dax_ref(&self.table.name, &self.hidden(Func::Sum, Some(c)));
                let count = dax_ref(&self.table.name, &self.hidden(Func::Count, Some(c)));
                let expr = format!("DIVIDE(SUM({sum}), SUM({count}))");
                return Some(Some((expr, "Average", "double")));
            }
            "CountNonNull" if c.data_type != DataType::String => {
                let count = dax_ref(&self.table.name, &self.hidden(Func::Count, Some(c)));
                return Some(Some((format!("SUM({count})"), "Count", "int64")));
            }
            _ => return None,
        }
        Some(None)
    }

    /// The same of a filter, over hidden columns: the visual may show another aggregation of `c`.
    /// `None` inside: read as the copy's column of that name (a distinct count).
    fn operand(&mut self, function: &str, c: &'m Column) -> Option<Option<String>> {
        let func = match function {
            "Sum" => Func::Sum,
            "Min" => Func::Min,
            "Max" => Func::Max,
            _ => return Some(self.aggregation(function, c)?.map(|(expr, ..)| expr)),
        };
        if !(numeric(c.data_type) || (func != Func::Sum && c.data_type == DataType::DateTime)) {
            return None;
        }
        let column = dax_ref(&self.table.name, &self.hidden(func, Some(c)));
        Some(Some(format!("{}({column})", function.to_ascii_uppercase())))
    }

    /// Field `field` (an implicit aggregation labelled `label`) answered by a hidden measure
    /// `expr` of the copy.
    fn swap(&mut self, field: usize, expr: String, label: String, data_type: &'static str) {
        let measure = self.measure(expr);
        self.swaps.push(Swap {
            field,
            measure,
            label,
            data_type,
        });
    }
}

/// The DAX of an iterator `func` (`SUM`, `AVERAGE`, `COUNT`, `MIN`, `MAX`) whose groups' aggregate
/// of the finite values is `expr`, given the counts of the rows whose value is +∞ (`pos`), -∞
/// (`neg`) and NaN (`nan`), as the evaluator gives it over the rows: a sum or an average is NaN
/// with a NaN or both infinities, else the infinity there is, else `expr`; a count counts them;
/// a minimum is -∞ with a -∞, else `expr`, else +∞ with a +∞ (a maximum the other way round;
/// with a NaN the visual takes the rows).
fn infinite(func: &str, expr: &str, pos: &str, neg: &str, nan: &str) -> Option<String> {
    Some(match func {
        "SUM" | "AVERAGE" => format!(
            "VAR bicraft_p = {pos} VAR bicraft_n = {neg} VAR bicraft_q = {nan} RETURN \
             IF(bicraft_q > 0 || (bicraft_p > 0 && bicraft_n > 0), 0 / 0, IF(bicraft_p > 0, 1 / 0, \
             IF(bicraft_n > 0, (-1) / 0, {expr})))"
        ),
        "COUNT" => {
            format!("VAR bicraft_c = {expr} + {pos} + {neg} + {nan} RETURN IF(bicraft_c > 0, bicraft_c)")
        }
        "MIN" => format!(
            "IF({neg} > 0, (-1) / 0, VAR bicraft_f = {expr} RETURN IF(ISBLANK(bicraft_f) && {pos} > 0, 1 / 0, bicraft_f))"
        ),
        "MAX" => format!(
            "IF({pos} > 0, 1 / 0, VAR bicraft_f = {expr} RETURN IF(ISBLANK(bicraft_f) && {neg} > 0, (-1) / 0, bicraft_f))"
        ),
        _ => return None,
    })
}

/// The column of `t` whose values are as many as those of `column`, named with its table, for any rows of `t`: itself, or that of the
/// relationship to another table which has one value of it for each of its keys, where at most one key of `t` has no row there
/// (the blank member, which is then one key too).
fn of_keys<'m>(
    s: &Session,
    model: &'m SemanticModel,
    t: &'m Table,
    (table, column): &(String, String),
) -> Option<&'m Column> {
    if t.name.same_name(table) {
        return data_column(t, column);
    }
    let d = model_table(model, table)?;
    let c = data_column(d, column)?;
    let (fk, key) = relation(model, t, d)?;
    if !readable(s, model, d) {
        return None;
    }
    let ids = others::Ids::of(model);
    let one = others::keys(s, model, d, key)?;
    let held: HashSet<others::Id> = one.iter().filter_map(|v| ids.id(v)).collect();
    let known = |v: &CellValue| ids.id(v).is_some_and(|v| held.contains(&v));
    let lone = others::keys(s, model, t, fk)?
        .iter()
        .filter(|v| !known(v))
        .count();
    // (a limited relationship leaves such a row out of the combinations)
    let limited = model
        .relationships
        .iter()
        .any(|r| r.is_active && links(model, r, t, d) && crate::storage_mode::is_limited(model, r));
    if lone > usize::from(!limited) || held.len() != one.len() {
        return None;
    }
    if !std::ptr::eq(c, key) {
        let values = others::keys(s, model, d, c)?;
        let distinct: HashSet<others::Id> = values.iter().filter_map(|v| ids.id(v)).collect();
        if distinct.len() != super::counted::rows(s, model, d)? {
            return None;
        }
    }
    Some(fk)
}

/// A data column of `t` by name (case-insensitive).
fn data_column<'m>(t: &'m Table, name: &str) -> Option<&'m Column> {
    t.columns
        .iter()
        .find(|c| c.expression.is_none() && c.name.same_name(name))
}

/// Whether a relationship from `fk` to `key` may be joined at the source: on whole numbers, on
/// dates (the join folds on two columns of dates without a time of day only), or on texts, whose
/// matches [`text_join`] checks before the join is sent.
fn key_kinds(fk: &Column, key: &Column) -> bool {
    matches!(
        (fk.data_type, key.data_type),
        (DataType::Int64, DataType::Int64)
            | (DataType::DateTime, DataType::DateTime)
            | (DataType::String, DataType::String)
    )
}

/// How a dimension on text keys is read ([`text_join`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyJoin {
    /// Joined on the keys as they are (keys of another kind than text too).
    Exact,
    /// Joined on their upper-cased texts without trailing spaces ([`Dim::upper`]).
    Upper,
    /// Not joined: the source matches the keys otherwise than the model, so the dimension is read
    /// whole and the copy relates it to the table before it by the model's own comparison
    /// ([`Grouped::apart`]).
    Whole,
    /// The distinct values of a key are not read under an exact comparison (a collation BIcraft
    /// does not know, [`COLLATION`]): the rows.
    Unread,
}

/// How the source joins dimension `d` so that each row of the table before it meets the
/// dimension rows the model relates it to ([`KeyJoin`]). The source compares the keys exactly,
/// or up to trailing spaces (a padded collation, or the explicit binary one of
/// `bicraft_data::connect::JoinKey::collation`); the model compares the values it stores by its
/// text identity (`datasrc::relationship_keys`; en-US: ASCII letters without case, trailing
/// blanks and control characters dropped on import). Both are checked on the distinct values of
/// both keys at the source ([`super::texts`], read under the comparison the join uses, at most
/// `MAX_DISTINCT_TEXTS` each, kept for the session; [`KeyJoin::Unread`] when the source does not
/// read them so):
///
/// - as they are, when each value the model identifies with a dimension key is spelt one way only
///   (`East` and `east` in the fact for the dimension's `east`, or `East` and `EAST` in the
///   dimension, are not);
/// - else upper-cased, when every value is ASCII (where each source's `UPPER` agrees with
///   `Text.Upper`), two values have the same upper-cased text without trailing spaces exactly when
///   the model identifies them, and no two dimension keys do (a fact row would meet both);
/// - else (a value outside ASCII, whose upper-casing differs between sources: `é` to `É` or not,
///   `ß` to `SS` or not, `ı` to `I`; or a key joined on a column of a dimension joined before it)
///   upper-cased, when the source's own upper-casing, read back, meets with each value exactly the
///   dimension key the model relates it to ([`upper_agrees`]);
/// - else not joined at all ([`KeyJoin::Whole`]): no single join of the source gives the model's
///   matches, while the fact grouped by its key as stored, beside the dimension read whole, does.
///
/// A case-insensitive collation of the source is never used for the join: its equivalences
/// (accents, widths, expansions) are not the model's.
fn text_join(s: &Session, model: &SemanticModel, d: &Dim<'_>) -> KeyJoin {
    if d.key.data_type != DataType::String {
        return KeyJoin::Exact;
    }
    let Some(from) = model
        .tables
        .iter()
        .find(|t| t.columns.iter().any(|c| std::ptr::eq(c, d.fk)))
    else {
        return KeyJoin::Unread;
    };
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let (Some(many), Some(one)) = (
        super::texts(s, model, from, &source(d.fk)),
        super::texts(s, model, d.table, &source(d.key)),
    ) else {
        return KeyJoin::Unread;
    };
    let culture = model.culture.as_deref().unwrap_or("en-US");
    let storage = bicraft_vertipaq::system::TextStorage::for_culture(culture, true);
    let values = || {
        one.iter()
            .map(|v| (v, true))
            .chain(many.iter().map(|v| (v, false)))
    };
    // by the model's value: its first spelling, whether another one was met, whether a key has it
    let mut seen: HashMap<bicraft_vertipaq::system::EquivalenceKey, (&str, bool, bool)> = HashMap::new();
    for (v, key) in values() {
        let e = seen
            .entry(storage.equivalence_key(v))
            .or_insert((v.as_str(), false, false));
        e.1 |= e.0 != v.as_str();
        e.2 |= key;
    }
    if !seen.values().any(|(_, several, key)| *several && *key) {
        return KeyJoin::Exact;
    }
    // values outside ASCII, or a key joined on a column of a dimension joined before it: the
    // source's own upper-casing, read back
    if d.via.is_some() || !values().all(|(v, _)| v.is_ascii()) {
        return if upper_agrees(s, model, from, d, (many.as_slice(), one.as_slice()), &storage) {
            KeyJoin::Upper
        } else {
            KeyJoin::Whole
        };
    }
    let upper = |v: &str| v.trim_end_matches(' ').to_ascii_uppercase();
    // by upper-cased text: the model's value and the dimension key spelt so
    let mut by_upper: HashMap<String, (bicraft_vertipaq::system::EquivalenceKey, Option<&str>)> =
        HashMap::new();
    let mut by_model: HashMap<bicraft_vertipaq::system::EquivalenceKey, String> = HashMap::new();
    for (v, key) in values() {
        let e = storage.equivalence_key(v);
        let u = upper(v);
        if *by_model.entry(e.clone()).or_insert_with(|| u.clone()) != u {
            return KeyJoin::Whole;
        }
        let at = by_upper.entry(u).or_insert((e.clone(), None));
        if at.0 != e {
            return KeyJoin::Whole;
        }
        if key {
            match at.1 {
                Some(k) if k != v.as_str() => return KeyJoin::Whole,
                _ => at.1 = Some(v.as_str()),
            }
        }
    }
    KeyJoin::Upper
}

/// Whether the source, joining the non-null values of `d`'s relationship column (`from`'s) to
/// `d`'s keys, both upper-cased without trailing spaces as [`Dim::upper`] joins them, meets with
/// each value exactly the dimension key the model relates it to (none when it relates it to
/// none). No upper-casing is assumed: the source's own is read back as the distinct pairs (value,
/// key met) of that join, one folded `GROUP BY` over the `LEFT JOIN` (at most
/// `MAX_DISTINCT_TEXTS` pairs, the verdict kept for the session). The pairs must name each of the
/// column's distinct values (`texts.0`, read under the join's comparison) once per key met, and no
/// two dimension keys (`texts.1`) may be spelt the same once upper-cased by Unicode's case
/// mapping (`é` and `É`, `ß` and `SS`, `ı` and `i`): a grouping of the pairs under the key's own
/// collation could merge what each meets. `false` when the source would not answer it whole.
fn upper_agrees(
    s: &Session,
    model: &SemanticModel,
    from: &Table,
    d: &Dim<'_>,
    (many, one): (&[String], &[String]),
    storage: &bicraft_vertipaq::system::TextStorage,
) -> bool {
    let (Some(left), Some(right)) = (
        crate::direct_query::source_query(from),
        crate::direct_query::source_query(d.table),
    ) else {
        return false;
    };
    let source = |c: &Column| m_text(&c.source_column.clone().unwrap_or_else(|| c.name.clone()));
    let (fk, key) = (source(d.fk), source(d.key));
    let upper = |c: &str| format!("each Text.Upper(Text.TrimEnd([#{c}], \" \"))");
    let text = format!(
        "let\n    bicraft_dq_l0 =\n{left}\n,\n    \
         bicraft_dq_l1 = Table.SelectColumns(bicraft_dq_l0, {{{fk}}}),\n    \
         bicraft_dq_l2 = Table.SelectRows(bicraft_dq_l1, each [#{fk}] <> null),\n    \
         bicraft_dq_l3 = Table.AddColumn(bicraft_dq_l2, \"bicraft_dq_u\", {}),\n    \
         bicraft_dq_r0 =\n{right}\n,\n    \
         bicraft_dq_r1 = Table.SelectRows(bicraft_dq_r0, each [#{key}] <> null),\n    \
         bicraft_dq_r2 = Table.AddColumn(bicraft_dq_r1, \"bicraft_dq_u\", {}),\n    \
         bicraft_dq_n = Table.NestedJoin(bicraft_dq_l3, {{\"bicraft_dq_u\"}}, bicraft_dq_r2, \
         {{\"bicraft_dq_u\"}}, \"bicraft_dq_n\", JoinKind.LeftOuter),\n    \
         bicraft_dq_e = Table.ExpandTableColumn(bicraft_dq_n, \"bicraft_dq_n\", {{{key}}}, \
         {{\"bicraft_dq_k\"}}),\n    \
         bicraft_dq_g = Table.Group(bicraft_dq_e, {{{fk}, \"bicraft_dq_k\"}}, {{}})\n\
         in\n    bicraft_dq_g",
        upper(&fk),
        upper(&key),
    );
    let cache_key = key_of(s, from, &text);
    let known = cache(s).upper.get(&cache_key).copied();
    if let Some(known) = known {
        return known;
    }
    let pairs = || -> Option<Vec<(String, Option<String>)>> {
        let mut opts = options(s, model, from, &left, &text).ok()?;
        let folded = asking(s, || bicraft_data::m::folding::probe(&text, &opts))
            .is_ok_and(|p| p.folding == bicraft_data::m::folding::Folding::Folded);
        if !folded {
            return None;
        }
        opts.limits.max_rows = opts.limits.max_rows.min(super::MAX_DISTINCT_TEXTS);
        let data = asking(s, || bicraft_data::m::folding::diagnose(&text, &opts))
            .ok()?
            .result
            .ok()?;
        let cols = data.columns();
        let (values, keys) = (cols.first()?, cols.get(1)?);
        values
            .values
            .iter()
            .zip(&keys.values)
            .map(|(v, k)| match (v, k) {
                (CellValue::Text(v), CellValue::Text(k)) => Some((v.clone(), Some(k.clone()))),
                (CellValue::Text(v), CellValue::Null) => Some((v.clone(), None)),
                _ => None,
            })
            .collect()
    };
    let agrees = pairs().is_some_and(|pairs| {
        // the dimension keys: none spelt like another once upper-cased, by the model's value
        let mut spelt: HashSet<String> = HashSet::new();
        let mut keys: HashMap<bicraft_vertipaq::system::EquivalenceKey, &str> = HashMap::new();
        for k in one {
            if !spelt.insert(k.trim_end_matches(' ').to_uppercase())
                || keys.insert(storage.equivalence_key(k), k.as_str()).is_some()
            {
                return false;
            }
        }
        let mut met: HashMap<&str, Vec<Option<&str>>> = HashMap::new();
        for (v, k) in &pairs {
            met.entry(v.as_str()).or_default().push(k.as_deref());
        }
        met.len() == many.len()
            && many.iter().all(|v| {
                let want = keys.get(&storage.equivalence_key(v)).copied();
                met.get(v.as_str()).is_some_and(|got| got.as_slice() == [want])
            })
    });
    learn(s, |c| c.upper.insert(cache_key, agrees));
    agrees
}

/// The columns of the one active many-to-one relationship from `fact` to `dim` on whole numbers
/// or texts ([`key_kinds`]), filtering one way or both: (the fact's column, the dimension's key).
/// One filtering both ways is joined as one filtering one way: the copy keeps it, so the filters
/// reach the dimension through the groups as they reach it through the rows (the groups hold every
/// column a filter or the visual reads, and a dimension row no group names has no fact row any
/// filter could keep).
fn relation<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    dim: &'m Table,
) -> Option<(&'m Column, &'m Column)> {
    let mut found = None;
    for r in &model.relationships {
        let (Some(from), Some(to)) = (model_table(model, &r.from_table), model_table(model, &r.to_table))
        else {
            continue;
        };
        let forward = std::ptr::eq(from, fact) && std::ptr::eq(to, dim);
        let backward = std::ptr::eq(from, dim) && std::ptr::eq(to, fact);
        if !r.is_active || !(forward || backward) {
            continue;
        }
        let many_to_one = r
            .from_cardinality
            .as_deref()
            .is_none_or(|c| c.eq_ignore_ascii_case("many"))
            && r.to_cardinality
                .as_deref()
                .is_none_or(|c| c.eq_ignore_ascii_case("one"));
        let single = r
            .cross_filtering_behavior
            .as_deref()
            .is_none_or(|c| c.eq_ignore_ascii_case("oneDirection") || c.eq_ignore_ascii_case("automatic"));
        let two_ways = r
            .cross_filtering_behavior
            .as_deref()
            .is_some_and(|c| c.eq_ignore_ascii_case("bothDirections"));
        if backward || !many_to_one || !(single || two_ways) || found.is_some() {
            return None;
        }
        let fk = data_column(fact, &r.from_column)?;
        let key = data_column(dim, &r.to_column)?;
        if !key_kinds(fk, key) {
            return None;
        }
        found = Some((fk, key));
    }
    found
}

/// The columns of the one active many-to-many relationship from `fact` to `dim` (a limited
/// relationship: `toCardinality` many, the fact on its many `from` side) on whole numbers or texts
/// ([`key_kinds`]), filtering one way or both: the fact's column and the dimension's; `None`
/// when another active relationship links the two tables. A fact row then belongs to every
/// group of the dimension holding its key, a key no dimension row holds to none (no blank row),
/// and the total counts it once: the copy holds the fact's groups by its column and the
/// dimension as its source holds it, and DAX relates them as it relates the rows.
fn relation_many<'m>(
    model: &'m SemanticModel,
    fact: &'m Table,
    dim: &'m Table,
) -> Option<(&'m Column, &'m Column)> {
    let mut found = None;
    for r in &model.relationships {
        if !r.is_active || !links(model, r, fact, dim) {
            continue;
        }
        let is = |c: Option<&str>, v: &str| c.is_some_and(|c| c.eq_ignore_ascii_case(v));
        let from_fact = model_table(model, &r.from_table).is_some_and(|x| std::ptr::eq(x, fact));
        if found.is_some()
            || !from_fact
            || !is(r.to_cardinality.as_deref(), "many")
            || is(r.from_cardinality.as_deref(), "one")
        {
            return None;
        }
        let fk = data_column(fact, &r.from_column)?;
        let key = data_column(dim, &r.to_column)?;
        if !key_kinds(fk, key) {
            return None;
        }
        found = Some((fk, key));
    }
    found
}

/// The tables the filters of `t`'s rows may come from: `d` is one when active relationships lead
/// from `t`, the many side, to it.
fn reaches(model: &SemanticModel, t: &Table, d: &Table) -> bool {
    let mut seen: Vec<&Table> = vec![t];
    let mut i = 0;
    while let Some(&at) = seen.get(i) {
        for r in model.relationships.iter().filter(|r| r.is_active) {
            if model_table(model, &r.from_table).is_some_and(|x| std::ptr::eq(x, at))
                && let Some(to) = model_table(model, &r.to_table)
                && !seen.iter().any(|x| std::ptr::eq(*x, to))
            {
                seen.push(to);
            }
        }
        i += 1;
    }
    seen.iter().skip(1).any(|x| std::ptr::eq(*x, d))
}

/// Whether each of `facts` can be grouped on its own ([`Grouped::several`]), `read` the tables the visual reads: no
/// filter goes from one fact to another, nor to a fact from a table read that it does not reach.
fn apart_facts(model: &SemanticModel, facts: &[&Table], read: &[&Table]) -> bool {
    facts.iter().all(|t| {
        let filters = flows::filtering(model, t);
        read.iter().chain(facts).all(|d| {
            std::ptr::eq(*t, *d)
                || !filters.iter().any(|x| std::ptr::eq(*x, *d))
                || (reaches(model, t, d) && !facts.iter().any(|f| std::ptr::eq(*f, *d)))
        })
    })
}

/// Whether relationship `r` links tables `a` and `b` (either way).
fn links(model: &SemanticModel, r: &Relationship, a: &Table, b: &Table) -> bool {
    match (model_table(model, &r.from_table), model_table(model, &r.to_table)) {
        (Some(x), Some(y)) => {
            (std::ptr::eq(x, a) && std::ptr::eq(y, b)) || (std::ptr::eq(x, b) && std::ptr::eq(y, a))
        }
        _ => false,
    }
}

/// The relationship of `model` between the columns `pair` names (`USERELATIONSHIP`'s two
/// arguments, in either order), when it is inactive; `Ok(None)` when it is active (activating
/// it changes nothing); `Err` when there is no such relationship.
fn activatable<'m>(
    model: &'m SemanticModel,
    pair: &[(String, String); 2],
) -> Result<Option<&'m Relationship>, ()> {
    let [a, b] = pair;
    let is = |table: &str, column: &str, c: &(String, String)| {
        table.eq_ignore_ascii_case(&c.0) && column.eq_ignore_ascii_case(&c.1)
    };
    let r = model
        .relationships
        .iter()
        .find(|r| {
            (is(&r.from_table, &r.from_column, a) && is(&r.to_table, &r.to_column, b))
                || (is(&r.from_table, &r.from_column, b) && is(&r.to_table, &r.to_column, a))
        })
        .ok_or(())?;
    Ok((!r.is_active).then_some(r))
}

/// The columns of the inactive relationship `r` an activation follows, when it is one
/// [`relation`] would follow if it were active: many-to-one, filtering one way or both (joined as
/// one filtering one way: the copy keeps it and each activating measure activates it over the
/// groups, so the filters cross it as over the rows, see [`relation`]), on whole numbers or texts
/// (the many side's column, the one side's key).
fn activated_relation<'m>(model: &'m SemanticModel, r: &'m Relationship) -> Option<(&'m Column, &'m Column)> {
    let many_to_one = r
        .from_cardinality
        .as_deref()
        .is_none_or(|c| c.eq_ignore_ascii_case("many"))
        && r.to_cardinality
            .as_deref()
            .is_none_or(|c| c.eq_ignore_ascii_case("one"));
    let direction = r.cross_filtering_behavior.as_deref().is_none_or(|c| {
        ["oneDirection", "automatic", "bothDirections"]
            .iter()
            .any(|x| c.eq_ignore_ascii_case(x))
    });
    if !many_to_one || !direction {
        return None;
    }
    let fk = data_column(model_table(model, &r.from_table)?, &r.from_column)?;
    let key = data_column(model_table(model, &r.to_table)?, &r.to_column)?;
    key_kinds(fk, key).then_some((fk, key))
}

/// The columns of the inactive relationship `r` from fact `t` an activation follows, when it is
/// many-to-many ([`relation_many`] would read it if it were active: `toCardinality` many, the fact
/// on its many `from` side, on whole numbers or texts, filtering one way or both): the fact's
/// column and the dimension's. The dimension is then read whole ([`Dim::apart`]) and the copy keeps
/// the relationship, each activating measure activating it over the groups keyed by the fact's
/// column.
fn activated_many<'m>(
    model: &'m SemanticModel,
    r: &'m Relationship,
    t: &'m Table,
) -> Option<(&'m Column, &'m Column)> {
    let is = |c: Option<&str>, v: &str| c.is_some_and(|c| c.eq_ignore_ascii_case(v));
    if !model_table(model, &r.from_table).is_some_and(|x| std::ptr::eq(x, t))
        || !is(r.to_cardinality.as_deref(), "many")
        || is(r.from_cardinality.as_deref(), "one")
    {
        return None;
    }
    let fk = data_column(t, &r.from_column)?;
    let key = data_column(model_table(model, &r.to_table)?, &r.to_column)?;
    key_kinds(fk, key).then_some((fk, key))
}

/// The columns of the many-to-many relationship pass `over` follows from `from` to `x`
/// (`from`'s column, `x`'s): the relationship `over` activates when it links the fact `t` to `x`
/// ([`activated_many`]), else the active one ([`relation_many`]).
fn many_step<'m>(
    model: &'m SemanticModel,
    t: &'m Table,
    (from, x): (&'m Table, &'m Table),
    over: Option<&'m Relationship>,
) -> Option<(&'m Column, &'m Column)> {
    match over.filter(|r| std::ptr::eq(from, t) && links(model, r, from, x)) {
        Some(r) => activated_many(model, r, t),
        None => relation_many(model, from, x),
    }
}

/// Whether `d` can be read with the fact: a DirectQuery or Dual table the session runs, not
/// computed over another table.
pub(super) fn readable(s: &Session, model: &SemanticModel, d: &Table) -> bool {
    let mode = crate::storage_mode::table_mode(model, d);
    (mode == "directQuery" || mode == "dual")
        && crate::direct_query::runnable(s, d).is_ok()
        && !computed_over(model, d)
}

/// Dimension `d` of fact `t`, when it can be joined at the source: a DirectQuery table, or a
/// Dual one (read from the source with the fact), on the one side of [`relation`] (or of `over`,
/// the relationship pass `pass` activates). `keyed`: the visual reads it.
fn joinable<'m>(
    s: &Session,
    model: &'m SemanticModel,
    t: &'m Table,
    d: &'m Table,
    keyed: bool,
    (over, pass): (Option<&'m Relationship>, usize),
) -> Option<Dim<'m>> {
    if !readable(s, model, d) {
        return None;
    }
    // the relationship a measure activates replaces the active one between the two tables
    let (fk, key) = match over.filter(|r| links(model, r, t, d)) {
        Some(r) => {
            if !model_table(model, &r.from_table).is_some_and(|x| std::ptr::eq(x, t)) {
                return None;
            }
            activated_relation(model, r)?
        }
        None => relation(model, t, d)?,
    };
    Some(Dim {
        table: d,
        fk,
        key,
        via: None,
        after: None,
        keyed,
        cols: Vec::new(),
        vals: Vec::new(),
        pass,
        upper: false,
        apart: false,
        key_read: false,
        keyless: false,
        cut: false,
        periods: None,
    })
}

/// The most relationships a `RELATED` column is followed through at the source (fact → d1 → … →
/// dN); a longer chain reads the rows.
const MAX_HOPS: usize = 5;

/// Why a visual that could be answered from groups reads the rows, for its note: text keys spelt
/// several ways that the source cannot match as the model does ([`text_join`]).
const SPELT: &str = "a text key whose values are spelt several ways (case, trailing spaces) where \
                     the source cannot match them as the model does (non-ASCII keys, or keys joined \
                     through another dimension, that the source's own upper-casing meets otherwise \
                     than the model), of a dimension a RELATED reads, which cannot be read whole: \
                     the rows are read";

/// Why: a text key whose distinct values the source does not read under an exact comparison
/// ([`KeyJoin::Unread`]).
const COLLATION: &str = "a text key the source does not compare exactly, even under an explicit binary \
                         collation (a MySQL column whose collation could not be read), or with more \
                         distinct values than are read: the rows are read";

/// Why: row-level security applies to the session.
const SECURED: &str = "row-level security applies: the rows are read";

/// Why: something of the visual reads more than the values of its own cells.
const FEATURES: &str = "the visual uses what groups cannot answer (an aggregation beside a calculation \
                        group, a decomposition tree, Show value as, sparklines, visual calculations, \
                        conditional formatting, error bars or field parameters): the rows are read";

/// Why: a measure or field that is not made of aggregates of the fact the source computes.
const MEASURES: &str = "a measure or field that is not made of aggregates of the DirectQuery table's \
                        columns the source computes (SUM, MIN, MAX, COUNT, AVERAGE, COUNTROWS, \
                        DISTINCTCOUNT, an iterator over a row expression) and of functions the \
                        groups answer: the rows are read";

/// Why: aggregates of several tables that are not facts apart ([`apart_facts`]).
const SEVERAL: &str = "measures of several DirectQuery tables, one of which filters another, or in a \
                       model where a relationship filters both ways or is not many-to-one: the rows are read";

/// Why: the combinations of the columns listed are another table's than the one a filter aggregates.
const LISTED: &str = "columns of several tables alone, whose combinations are the rows of another table \
                      than the one a filter aggregates: the rows are read";

/// Why: a filter that is not a condition on columns.
const FILTERS: &str = "a filter the groups cannot test (not a condition on columns): the rows are read";

/// Why: the aggregated table is not a DirectQuery table the session reads from its source.
const FACT: &str = "the table the visual aggregates is not a DirectQuery table read from its \
                    source here: the rows are read";

/// Why: `USERELATIONSHIP` measures beside what another pass cannot hold.
const PASSES: &str = "measures activating a relationship (USERELATIONSHIP) beside implicit \
                      aggregations or distinct counts, or a relationship of another table: the rows \
                      are read";

/// Why: a table the visual reads that the fact's query cannot join.
const TABLES: &str = "a table the visual reads (a column, a filter, a RELATED) that cannot be joined \
                      to the DirectQuery fact at the source (another connection or storage mode, a \
                      relationship of another kind, an ambiguous or longer path, a many-to-many one \
                      beside measures activating another relationship): the rows are read";

/// Why: a column, implicit aggregation or row expression the groups cannot hold.
const COLUMNS: &str = "a column, an implicit aggregation or a row expression the groups cannot hold: \
                       the rows are read";

/// Why: an iterator's row expression the source does not compute, or its `RELATED` across a
/// relationship the join does not follow.
const ROW: &str = "an iterator whose row expression the source cannot compute as DAX does, or whose \
                   RELATED follows a relationship the join cannot (many-to-many, inactive, \
                   ambiguous, longer): the rows are read";

/// Why: a joined dimension's key is not unique at the source.
const UNIQUE: &str = "a dimension whose key is not unique at the source (the join would repeat the \
                      fact's rows): the rows are read";

/// Why: the blank member a relationship may give is not known ([`others::of`]).
const UNTOLD: &str = "a value every item has, beside a relationship whose keys the source does \
                      not tell (its rows without a match give the \"(Blank)\" item): the rows are read";

/// Why: the groups would be about as many as the rows ([`spread`]).
const SPREAD: &str = "the measures need about as many groups as the table has rows (each customer's \
                      days, for the last thirty of them by customer): the rows are read";

/// Why: a top N filter would make too many groups ([`having::crowded`]).
const CROWDED: &str = "a top N filter over many values of a column the visual does not show, which the \
                       source did not tell: the rows are read";

/// Why: the grouped query was not answered as the model's rows would be.
const SENT: &str = "the grouped query would not run whole at the source, failed, counted rows the \
                    source does not compute as DAX does, or the visual could not be evaluated over \
                    its groups: the rows are read";

/// Why: the visual could not be evaluated over the groups.
const UNEVALUATED: &str =
    "the visual could not be evaluated over the groups its source sent: the rows are read";

/// The tables through which fact `t` reaches `d` in [`relation`]s or [`relation_many`]s
/// (`t` → m1 → … → `d`, `d` last), or from `t` through `over`, the relationship the pass
/// activates, at most [`MAX_HOPS`] of them, when that chain is the only path between `t` and `d`
/// through relationships, active or not, in either direction; `None` for no such chain or another
/// path (an ambiguous one). The path is the only one when no relationship but its own links each
/// step's two tables through the rest of the model.
fn chain<'m>(
    model: &'m SemanticModel,
    t: &'m Table,
    d: &'m Table,
    over: Option<&'m Relationship>,
) -> Option<Vec<&'m Table>> {
    // a step from the fact on the relationship the pass activates
    let activated = |b: &Table| over.is_some_and(|r| links(model, r, t, b));
    // the pairs of tables a relationship links, active or not
    let links: Vec<(&Table, &Table)> = model
        .relationships
        .iter()
        .filter_map(|r| {
            Some((
                model_table(model, &r.from_table)?,
                model_table(model, &r.to_table)?,
            ))
        })
        .collect();
    // breadth-first over the relationships `relation` and `relation_many` follow: (table, the one
    // before, steps)
    let mut seen: Vec<(&Table, usize, usize)> = vec![(t, 0, 0)];
    let mut i = 0;
    let mut end = None;
    while let Some(&(at, _, steps)) = seen.get(i) {
        if steps >= MAX_HOPS {
            break;
        }
        for &(a, b) in &links {
            if !std::ptr::eq(a, at) || seen.iter().any(|(x, _, _)| std::ptr::eq(*x, b)) {
                continue;
            }
            if (std::ptr::eq(at, t) && activated(b))
                || relation(model, at, b).is_some()
                || relation_many(model, at, b).is_some()
            {
                seen.push((b, i, steps + 1));
                if std::ptr::eq(b, d) {
                    end = Some(seen.len() - 1);
                    break;
                }
            }
        }
        if end.is_some() {
            break;
        }
        i += 1;
    }
    let mut path = Vec::new();
    let mut k = end?;
    while k != 0 {
        let &(x, before, _) = seen.get(k)?;
        path.push(x);
        k = before;
    }
    path.reverse();
    // each step's tables linked only by their own relationships
    let mut from = t;
    for &to in &path {
        if linked_around(&links, from, to) {
            return None;
        }
        from = to;
    }
    Some(path)
}

/// Whether `a` reaches `b` through `links` without a link between the two.
fn linked_around(links: &[(&Table, &Table)], a: &Table, b: &Table) -> bool {
    let pair = |x: &Table, y: &Table| {
        (std::ptr::eq(x, a) && std::ptr::eq(y, b)) || (std::ptr::eq(x, b) && std::ptr::eq(y, a))
    };
    let mut reached = vec![a];
    let mut i = 0;
    while let Some(&at) = reached.get(i) {
        for &(x, y) in links {
            if pair(x, y) {
                continue;
            }
            let next = if std::ptr::eq(x, at) {
                y
            } else if std::ptr::eq(y, at) {
                x
            } else {
                continue;
            };
            if std::ptr::eq(next, b) {
                return true;
            }
            if !reached.iter().any(|r| std::ptr::eq(*r, next)) {
                reached.push(next);
            }
        }
        i += 1;
    }
    false
}

/// The grouping pass `pass` of `v` needs (see [`Grouped::pass`]), when it can be answered from
/// groups of one DirectQuery table and the dimensions it reaches; else `why` says what stopped it
/// (the reason of the stage it was at), unless groups were not tried at all.
fn grouped<'m>(
    s: &Session,
    st: &State,
    model: &'m SemanticModel,
    v: &Visual,
    applied: &Applied,
    (way, pass): (Way, usize),
    why: &mut Option<&'static str>,
) -> Option<Grouped<'m>> {
    if s.direct_query.allow.is_empty() || s.direct_query.rows_only || v.fields.is_empty() {
        return None;
    }
    if st.held_to_roles() {
        *why = Some(SECURED);
        return None;
    }
    // what reads more than the values of the visual's own cells
    *why = Some(FEATURES);
    let rules = format::Rules::of(v, Some(model));
    // the expressions of the calculation items that may apply ([`items::with_measures`])
    let measures_of = |is: fn(&Measure) -> bool| -> Vec<(&'m str, &'m str)> {
        let all = model.tables.iter().flat_map(|t| t.measures.iter());
        all.filter(|m| is(m))
            .map(|m| (m.name.as_str(), m.expression.as_str()))
            .collect()
    };
    let itemed = measures_of(items::is_item);
    // (an aggregation that only a title or a background reads is of no group: it would be blank)
    let beside = |f: &FieldRef| matches!(f, FieldRef::Aggregation { .. } | FieldRef::Other { .. });
    if itemed.is_empty() && items::apply(model, v, applied)
        || v.visual_type.as_deref() == Some("decompositionTreeVisual")
        || v.fields.iter().any(|f| f.show_as.is_some())
        || sparks::split(v).is_some()
        || viscalc::split(v).is_some()
        || rules.fields().next().is_some()
        || rules.visual_fields().iter().any(beside)
        || !crate::visual_extras::error_bars(v).is_empty()
        || field_params::expand(model, v, applied).is_some()
    {
        return None;
    }
    let p = plan(applied);
    // what its filters on values and its top N filters read
    let mut operands: Vec<&Operand> = p.values.iter().flat_map(Cond::operands).collect();
    operands.extend(p.items.iter().filter_map(|it| match it {
        Item::TopN(t) => Some(&t.by),
        Item::Cond(_) => None,
    }));
    if operands.iter().any(|o| matches!(o, Operand::Col { .. })) {
        *why = Some(FILTERS);
        return None;
    }
    // the measures the visual may evaluate (named anywhere in it), made of simple aggregates
    *why = Some(MEASURES);
    let text = serde_json::to_string(v).unwrap_or_default();
    let mut named: Vec<(&'m str, &'m str)> = Vec::new();
    for m in model.tables.iter().flat_map(|t| t.measures.iter()) {
        let quoted = serde_json::to_string(&m.name).unwrap_or_default();
        let filters = operands
            .iter()
            .any(|o| matches!(o, Operand::Measure { name, .. } if name.eq_ignore_ascii_case(&m.name)));
        if text.contains(&quoted) || filters {
            named.push((m.name.as_str(), m.expression.as_str()));
        }
    }
    // the format string expressions of those it shows
    let shown = measures_of(formats::is_format);
    named.extend(&itemed);
    let mut parts = composite::read(model, &named, &shown, None, way.reading())?;
    // aggregates of several tables: those of the dimensions of one of them are the dimensions'
    // own, computed from their rows
    let top = composite::fact(model, &parts, |t, d| {
        relation(model, t, d).is_some() || chain(model, t, d, None).is_some()
    });
    if let Some(Some(t)) = top {
        parts = composite::read(model, &named, &shown, Some(t), way.reading())?;
    }
    parts.itemed = !itemed.is_empty();
    // (the items are rows of the model's own, which no source and no group holds)
    parts.columns.retain(|(t, _)| !items::is_group(t));
    parts.rows.retain(|t| !items::is_group(t));
    parts.sets.retain(|t| !items::is_group(t));
    // a filter on a value that a blank passes keeps what no group holds, and so do items with no data
    parts.strict &= !having::blank_passes(model, &p.values) && !shows_all(v);
    // `[a]` names a measure before a column: such a name is not read as a column
    let is_measure = |c: &str| {
        model
            .tables
            .iter()
            .flat_map(|t| t.measures.iter())
            .any(|x| x.name.same_name(c))
    };
    if parts
        .leaves
        .iter()
        .any(|l| l.simple.bare && l.simple.column.iter().any(|c| is_measure(c)))
    {
        return None;
    }
    let measures: Vec<&Simple> = parts.leaves.iter().map(|l| &l.simple).collect();
    // the facts: the tables the aggregations and measures read, one but for a visual over several
    let mut facts: Vec<&'m Table> = composite::aggregated(model, &parts)?;
    let mut one = |table: &str| -> Option<()> {
        let t = model_table(model, table)?;
        if !facts.iter().any(|x| std::ptr::eq(*x, t)) {
            facts.push(t);
        }
        Some(())
    };
    for f in &v.fields {
        match &f.field {
            FieldRef::Aggregation { table, .. } => one(table)?,
            FieldRef::Other { .. } => return None,
            _ => {}
        }
    }
    for o in &operands {
        if let Operand::Agg { table, .. } = o {
            one(table)?;
        }
    }
    // no aggregate, but the rows or the combinations of a table: the one that reaches the others
    if facts.is_empty() && way.reading() > Reading::Groups {
        let of_rows: Vec<&'m Table> = parts.rows.iter().chain(&parts.sets).copied().collect();
        let top = of_rows.iter().copied().find(|t| {
            of_rows
                .iter()
                .all(|d| std::ptr::eq(*d, *t) || reaches(model, t, d))
        });
        facts.extend(top);
    }
    let several = facts.len() > 1 || way.apart();
    // every table the visual reads
    let mut read: Vec<&'m Table> = Vec::new();
    let mut add = |name: &str| -> Option<()> {
        let t = model_table(model, name)?;
        if !items::is_group(t) && !read.iter().any(|x| std::ptr::eq(*x, t)) {
            read.push(t);
        }
        Some(())
    };
    for f in &v.fields {
        if let FieldRef::Column { table, .. } | FieldRef::Aggregation { table, .. } = &f.field {
            add(table)?;
        }
    }
    for t in &facts {
        add(&t.name)?;
    }
    for t in parts
        .columns
        .iter()
        .map(|(t, _)| *t)
        .chain(parts.rows.iter().copied())
        .chain(parts.sets.iter().copied())
    {
        add(&t.name)?;
    }
    *why = Some(FILTERS);
    for it in &p.items {
        let c = match it {
            Item::Cond(c) => c,
            Item::TopN(t) => {
                add(&t.table)?;
                continue;
            }
        };
        for o in c.operands() {
            let Operand::Col { table, .. } = o else {
                return None;
            };
            add(table)?;
        }
    }
    *why = Some(MEASURES);
    let t = match (facts.as_slice(), read.as_slice()) {
        ([t], _) | ([], [t]) => *t,
        ([_, _, ..], _) => *facts.get(pass)?,
        _ => return None,
    };
    // columns alone, listed from the rows of another table than the one a top N filter reads
    if listed_table(model, v).is_some_and(|x| !x.eq_ignore_ascii_case(&t.name)) {
        *why = Some(LISTED);
        return None;
    }
    if facts.is_empty() {
        facts.push(t);
    }
    let of_facts = |of: &[&Table]| of.iter().any(|x| facts.iter().any(|f| std::ptr::eq(*f, *x)));
    // the groups are not the table's rows, but one for each that differs in the columns read
    if of_facts(&parts.told_apart) || (way.reading() == Reading::Groups && of_facts(&parts.rows)) {
        return None;
    }
    // (rows of a fact as a filter filter its dimensions too, and through them another fact)
    if several
        && !way.apart()
        && (of_facts(&parts.sets) || of_facts(&parts.rows) || !apart_facts(model, &facts, &read))
    {
        *why = Some(SEVERAL);
        return None;
    }
    if way.apart() && !(facts.len() > 1 || worth_apart(s, model, t, &read)) {
        *why = Some(TABLES);
        return None;
    }
    *why = Some(FACT);
    if !crate::storage_mode::is_direct_query(model, t)
        || crate::direct_query::runnable(s, t).is_err()
        || computed_over(model, t)
    {
        return None;
    }
    *why = Some(PASSES);
    // `USERELATIONSHIP`: the measures go by the relationship of the fact they activate (or none),
    // each set a pass of its own; no implicit aggregation reads the fact beside an activation,
    // and beside another pass no measure counts distinct values (a key of every pass's groups,
    // which the other passes' groups would count in the blank row)
    let mut activations: Vec<Option<&'m Relationship>> = Vec::with_capacity(measures.len());
    for m in &measures {
        activations.push(match m.activates.as_deref() {
            Some(pair) => activatable(model, pair).ok()?,
            None => None,
        });
    }
    let same = |a: Option<&Relationship>, b: Option<&Relationship>| match (a, b) {
        (Some(x), Some(y)) => std::ptr::eq(x, y),
        (None, None) => true,
        _ => false,
    };
    let mut overs: Vec<Option<&'m Relationship>> = Vec::new();
    for a in &activations {
        if !overs.iter().any(|o| same(*o, *a)) {
            overs.push(*a);
        }
    }
    if overs.is_empty() {
        overs.push(None);
    }
    let over = *overs.get(if several { 0 } else { pass })?;
    if several && !way.apart() && overs.iter().any(Option::is_some) {
        return None;
    }
    // (with the fact's own columns of the relationships, a measure activates one over the groups)
    if !way.apart()
        && (overs.iter().flatten().any(|r| {
        !model_table(model, &r.from_table).is_some_and(|x| std::ptr::eq(x, t))
            || v.fields
                .iter()
                .any(|f| matches!(f.field, FieldRef::Aggregation { .. }))
    }) || (overs.len() > 1
        && way != Way::Counts
        && (way.reading() != Reading::Groups
            || measures
                .iter()
                .any(|m| m.func == "DISTINCTCOUNT" || composite::STATISTICS.contains(&m.func.as_str()))))
        // the other passes' groups hold a blank key of the relationships they do not join, which
        // only the aggregates pass over
        || (overs.iter().any(Option::is_some) && !parts.strict))
    {
        return None;
    }
    // a visual by a column of the fact's own lists the rows that a filter of another table keeps by the active
    // relationship, whose key a pass that activates another does not hold: the groups with both are the ones apart
    let own =
        |f: &FieldRef| matches!(f, FieldRef::Column { table, .. } if table.eq_ignore_ascii_case(&t.name));
    if !way.apart()
        && overs.iter().all(Option::is_some)
        && v.fields.iter().any(|f| own(&f.field))
        && read
            .iter()
            .any(|d| !std::ptr::eq(*d, t) && flows::linked(model, t, d).is_some())
    {
        return None;
    }
    let mut g = Grouped {
        table: t,
        keys: Vec::new(),
        aggs: Vec::new(),
        parts: composite::Composite::default(),
        leaves: Vec::new(),
        added: Vec::new(),
        swaps: Vec::new(),
        dims: Vec::new(),
        reads: Vec::new(),
        guards: Vec::new(),
        nans: Vec::new(),
        pass,
        passes: if several { facts.len() } else { overs.len() },
        several,
        // (a column alone lists the rows of its table, the blank one as its keys give it)
        strict: parts.strict && !several && (valued(v) || read.iter().all(|x| std::ptr::eq(*x, t))),
        operands: Vec::new(),
        after: having::After::default(),
        counted: None,
        held: Vec::new(),
        way,
        distinct: Vec::new(),
        seen: Vec::new(),
        levels: Vec::new(),
    };
    *why = Some(TABLES);
    if way.apart() {
        let activated: Vec<&'m Relationship> = overs.iter().flatten().copied().collect();
        hold_apart(s, model, &mut g, (&facts, &read), &activated)?;
        read.retain(|x| std::ptr::eq(*x, t));
    }
    // a table whose rows are a filter filters those it reaches too
    let filters_more = |d: &Table| {
        let is = |of: &[&Table]| of.iter().any(|x| std::ptr::eq(*x, d));
        (is(&parts.sets) || is(&parts.rows)) && model.tables.iter().any(|x| reaches(model, d, x))
    };
    for d in read.iter().copied().filter(|x| !std::ptr::eq(*x, t)) {
        if g.dims.iter().any(|x| std::ptr::eq(x.table, d)) {
            continue;
        }
        // of several facts, each is grouped by what it reaches; what none reaches is no group
        if several && !reaches(model, t, d) {
            if !facts.iter().any(|f| std::ptr::eq(*f, d) || reaches(model, f, d)) {
                if filters_more(d) {
                    return None;
                }
                hold_loose(s, model, &mut g, d, (&facts, &read))?;
            }
            continue;
        }
        if !several && flows::linked(model, t, d).is_none() {
            if filters_more(d) {
                return None;
            }
            hold_loose(s, model, &mut g, d, (&facts, &read))?;
            continue;
        }
        if let Some(dim) = joinable(s, model, t, d, true, (over, pass)) {
            g.dims.push(dim);
            continue;
        }
        // many-to-many: the fact grouped by its column, the dimension read whole (the
        // relationship the pass activates when it links the two)
        if readable(s, model, d)
            && let Some((fk, key)) = many_step(model, t, (t, d), over)
        {
            g.key(fk);
            g.dims.push(Dim {
                table: d,
                fk,
                key,
                via: None,
                after: None,
                keyed: true,
                cols: Vec::new(),
                vals: Vec::new(),
                pass,
                upper: false,
                apart: true,
                key_read: false,
                keyless: false,
                cut: false,
                periods: None,
            });
            continue;
        }
        // a dimension of a dimension (a snowflake): each table of the chain joined and read, the
        // one before it holding the relationship's column, the first step on the relationship the
        // pass activates when it links the fact to that table; from a many-to-many step on, each
        // table is read whole ([`Dim::apart`])
        let mut before: Option<usize> = None;
        let mut from = t;
        for x in chain(model, t, d, over)? {
            let at = match g.dims.iter().position(|y| std::ptr::eq(y.table, x)) {
                Some(at) => at,
                None => {
                    if !readable(s, model, x) {
                        return None;
                    }
                    let after = before.and_then(|p| g.dims.get(p)).is_some_and(|y| y.apart);
                    let joined = match (before, after) {
                        (_, true) => None,
                        (None, false) => joinable(s, model, t, x, true, (over, pass)),
                        (Some(p), false) => match relation(model, from, x) {
                            Some((fk, key)) => {
                                let prev = g.dims.get_mut(p)?;
                                prev.col(fk);
                                let via = prev.joined(p, fk);
                                Some(Dim {
                                    table: x,
                                    fk,
                                    key,
                                    via: Some(via),
                                    after: Some(p),
                                    keyed: true,
                                    cols: Vec::new(),
                                    vals: Vec::new(),
                                    pass,
                                    upper: false,
                                    apart: false,
                                    key_read: false,
                                    keyless: false,
                                    cut: false,
                                    periods: None,
                                })
                            }
                            None => None,
                        },
                    };
                    let dim = match joined {
                        Some(dim) => dim,
                        None => {
                            let (fk, key) = match many_step(model, t, (from, x), over) {
                                Some(keys) => keys,
                                None if after => relation(model, from, x)?,
                                None => return None,
                            };
                            match before {
                                None => g.key(fk),
                                Some(p) => g.dims.get_mut(p)?.col(fk),
                            }
                            Dim {
                                table: x,
                                fk,
                                key,
                                via: None,
                                after: before,
                                keyed: true,
                                cols: Vec::new(),
                                vals: Vec::new(),
                                pass,
                                upper: false,
                                apart: true,
                                key_read: false,
                                keyless: false,
                                cut: false,
                                periods: None,
                            }
                        }
                    };
                    g.dims.push(dim);
                    g.dims.len() - 1
                }
            };
            before = Some(at);
            from = x;
        }
    }
    // a column of the fact is a key; one of a dimension a column of its join
    *why = Some(COLUMNS);
    let column = |g: &mut Grouped<'m>, table: &str, name: &str| -> Option<()> {
        let tt = model_table(model, table)?;
        // (an imported table has its calculated columns too)
        if items::is_group(tt) {
            return Some(());
        }
        if g.held.iter().any(|(x, _)| std::ptr::eq(*x, tt)) && imported(model, tt) {
            return Some(());
        }
        let c = data_column(tt, name)?;
        let by = c.sort_by_column.as_deref().map(|b| data_column(tt, b));
        if std::ptr::eq(tt, t) {
            g.key(c);
            if let Some(b) = by {
                g.key(b?);
            }
        } else if g.held.iter().any(|(x, _)| std::ptr::eq(*x, tt)) {
            g.hold(tt, c);
            if let Some(b) = by {
                g.hold(tt, b?);
            }
        } else {
            let Some(d) = g.dims.iter_mut().find(|d| std::ptr::eq(d.table, tt)) else {
                // another fact's, or a dimension this one does not reach: it filters no row of it
                return several.then_some(());
            };
            d.col(c);
            if let Some(b) = by {
                d.col(b?);
            }
        }
        Some(())
    };
    for (i, f) in v.fields.iter().enumerate() {
        match &f.field {
            FieldRef::Column { table, column: name } => column(&mut g, table, name)?,
            FieldRef::Aggregation {
                table,
                column,
                function,
            } => {
                if !t.name.same_name(table) {
                    continue;
                }
                let c = data_column(t, column)?;
                if way == Way::Counts && function == "Count" {
                    g.distinct.push(levels::Asked::of(levels::Reads::Field(i), c));
                    continue;
                }
                if let Some((expr, what, data_type)) = g.aggregation(function, c)? {
                    g.swap(i, expr, format!("{what} of {}", c.name), data_type);
                }
            }
            FieldRef::Measure { .. } | FieldRef::Other { .. } => {}
        }
    }
    for o in &operands {
        if let Operand::Agg {
            table,
            column,
            function,
        } = o
            && t.name.same_name(table)
            && !g.operands.iter().any(|(x, _)| x == *o)
            && let Some(expr) = g.operand(function, data_column(t, column)?)?
        {
            let measure = g.measure(expr);
            g.operands.push(((*o).clone(), measure));
        }
    }
    for it in &p.items {
        match it {
            Item::Cond(c) => {
                for o in c.operands() {
                    if let Operand::Col { table, column: name } = o {
                        column(&mut g, table, name)?;
                    }
                }
            }
            Item::TopN(x) => column(&mut g, &x.table, &x.column)?,
        }
    }
    for (x, name) in &parts.columns {
        column(&mut g, &x.name, name)?;
        // (`SUMMARIZE` of the table by them: a group for each)
        if way.reading() > Reading::Groups && std::ptr::eq(*x, t) {
            g.seen.push(data_column(t, name)?);
        }
    }
    *why = Some(MEASURES);
    let mut nan_reads: Vec<String> = Vec::new();
    for ((leaf, m), a) in measures.iter().enumerate().zip(&activations) {
        if !(way.apart() || same(*a, over)) || !t.name.same_name(&m.table) {
            continue;
        }
        // the copy keeps the model's relationships: an activating measure still activates its
        // relationship over the groups
        let activate = |expr: String| match (a, m.activates.as_deref()) {
            (Some(_), Some([(t1, c1), (t2, c2)])) => format!(
                "CALCULATE(({expr}), USERELATIONSHIP({}, {}))",
                dax_ref(t1, c1),
                dax_ref(t2, c2)
            ),
            _ => expr,
        };
        let col = match &m.column {
            Some(c) => Some(data_column(t, c)?),
            None => None,
        };
        if let Some(it) = &m.row {
            *why = Some(ROW);
            let (value, filter) = &**it;
            // a `RELATED` column: a joined column of its dimension, which may only be joined; one
            // reached through middle tables is joined after the last of them, each on the column
            // of the one before it
            let mut related = |d: &'m Table, c: &'m Column| -> Option<String> {
                if way.apart() {
                    return None;
                }
                let j = match g.dims.iter().position(|x| std::ptr::eq(x.table, d)) {
                    // `RELATED` does not follow a many-to-many relationship
                    Some(j) if g.dims.get(j).is_some_and(|x| x.apart) => return None,
                    Some(j) => j,
                    None => match joinable(s, model, t, d, false, (over, pass)) {
                        Some(dim) => {
                            g.dims.push(dim);
                            g.dims.len() - 1
                        }
                        None => {
                            // in a pass activating a relationship of the fact, its first step is
                            // that relationship, as `RELATED` follows it (G204)
                            let mut before: Option<usize> = None;
                            let mut from = t;
                            for x in chain(model, t, d, over)? {
                                let at = match g.dims.iter().position(|y| std::ptr::eq(y.table, x)) {
                                    // `RELATED` reads no value of a dimension read whole
                                    Some(at) if g.dims.get(at).is_some_and(|y| y.apart) => return None,
                                    Some(at) => at,
                                    None => {
                                        let dim = match before {
                                            None => joinable(s, model, t, x, false, (over, pass))?,
                                            Some(p) => {
                                                if !readable(s, model, x) {
                                                    return None;
                                                }
                                                let (fk, key) = relation(model, from, x)?;
                                                let via = g.dims.get_mut(p)?.joined(p, fk);
                                                Dim {
                                                    table: x,
                                                    fk,
                                                    key,
                                                    via: Some(via),
                                                    after: Some(p),
                                                    keyed: false,
                                                    cols: Vec::new(),
                                                    vals: Vec::new(),
                                                    pass,
                                                    upper: false,
                                                    apart: false,
                                                    key_read: false,
                                                    keyless: false,
                                                    cut: false,
                                                    periods: None,
                                                }
                                            }
                                        };
                                        g.dims.push(dim);
                                        g.dims.len() - 1
                                    }
                                };
                                before = Some(at);
                                from = x;
                            }
                            before?
                        }
                    },
                };
                let dim = g.dims.get_mut(j)?;
                Some(dim.joined(j, c))
            };
            // a text condition's values, read from the source of the column's table (the fact,
            // or a dimension `RELATED` reads) when it compares them exactly
            let mut texts = |x: &'m Table, c: &'m Column| -> Option<Arc<Vec<String>>> {
                let source = c.source_column.clone().unwrap_or_else(|| c.name.clone());
                super::texts(s, model, x, &source)
            };
            let dates = |x: &'m Table, c: &'m Column| {
                let source = c.source_column.as_ref().unwrap_or(&c.name);
                super::schema(s, model, x).is_some_and(|x| x.get(source).is_some_and(|c| c.date))
            };
            let tells = runs_on(s, t, &["sqlserver", "snowflake"]);
            let wide = |x: &'m Table, c: &'m Column| {
                let source = c.source_column.as_ref().unwrap_or(&c.name);
                let held = || super::schema(s, model, x)?.get(source).copied();
                tells && held().is_some_and(|c| c.ty != DataType::Int64)
            };
            let mut asked = row::Asked {
                related: &mut related,
                texts: &mut texts,
                dates: &dates,
                wide: &wide,
                ordered: orders_texts(s, t),
            };
            let b = row::bind(model, t, value, filter.as_ref(), &mut asked)?;
            let mut of =
                |func: Func, m: &str, kind: row::Kind| dax_ref(&t.name, &g.hidden_row(func, m, kind));
            let expr = match m.func.as_str() {
                "SUM" => format!("SUM({})", of(Func::Sum, &b.m, b.kind)),
                "MIN" => format!("MIN({})", of(Func::Min, &b.m, b.kind)),
                "MAX" => format!("MAX({})", of(Func::Max, &b.m, b.kind)),
                "COUNT" => format!("SUM({})", of(Func::Count, &b.m, b.kind)),
                "AVERAGE" => {
                    let sum = of(Func::Sum, &b.m, b.kind);
                    let count = of(Func::Count, &b.m, b.kind);
                    format!("DIVIDE(SUM({sum}), SUM({count}))")
                }
                _ => return None,
            };
            let past = (m.func == "COUNT").then(|| row::uncounted(value, &b)).flatten();
            let mut fatal: Vec<&String> = b.guards.iter().chain(&past).collect();
            let expr = if b.resolved.is_empty() {
                expr
            } else {
                // MINX / MAXX of a NaN: the rows (the evaluator's order of NaN is its own)
                if matches!(m.func.as_str(), "MIN" | "MAX") {
                    fatal.extend(b.resolved.iter().map(|r| &r.nan));
                }
                let mut total = |pick: fn(&row::Resolved) -> &String| -> String {
                    let parts: Vec<String> = b
                        .resolved
                        .iter()
                        .map(|r| {
                            format!(
                                "SUM({})",
                                dax_ref(&t.name, &g.hidden_row(Func::Count, pick(r), row::Kind::Whole))
                            )
                        })
                        .collect();
                    format!("({})", parts.join(" + "))
                };
                infinite(
                    &m.func,
                    &expr,
                    &total(|r| &r.pos),
                    &total(|r| &r.neg),
                    &total(|r| &r.nan),
                )?
            };
            for guard in fatal {
                let alias = g.hidden_row(Func::Count, guard, row::Kind::Whole);
                if !g.guards.contains(&alias) {
                    g.guards.push(alias);
                }
            }
            // (an `if` holds the comparisons of a condition or of a branch)
            let compares = matches!(m.func.as_str(), "MIN" | "MAX") || b.m.contains("if ");
            // the same of a column `RELATED` reads: what is no number is not 0 when taken from itself
            if compares && runs_on(s, t, NAN_GREATEST) {
                let double = |c: &&Column| c.data_type == DataType::Double;
                let mut doubles: Vec<String> = Vec::new();
                for (j, d) in g.dims.iter().enumerate() {
                    let cols = d.cols.iter().enumerate().filter(|(_, c)| double(c));
                    doubles.extend(cols.map(|(k, _)| dim_col(d.pass, j, k)));
                    let vals = d.vals.iter().enumerate().filter(|(_, c)| double(c));
                    doubles.extend(vals.map(|(k, _)| dim_val(d.pass, j, k)));
                }
                for c in doubles.iter().filter(|c| b.m.contains(c.as_str())) {
                    let c = format!("[#{}]", super::m_text(c));
                    let guard = format!("if ((List.Sum({{{c}, (-{c})}})) ?? 0) <> 0 then 1 else null");
                    let alias = g.hidden_row(Func::Count, &guard, row::Kind::Whole);
                    if !g.guards.contains(&alias) {
                        g.guards.push(alias);
                    }
                }
            }
            for c in b.reads {
                if compares {
                    nan_reads.push(c.source_column.clone().unwrap_or_else(|| c.name.clone()));
                }
                g.reads
                    .push(c.source_column.clone().unwrap_or_else(|| c.name.clone()));
            }
            g.leaves.push((leaf, activate(expr)));
            *why = Some(MEASURES);
            continue;
        }
        let sum_of = |g: &mut Grouped<'m>, func: Func| dax_ref(&t.name, &g.hidden(func, col));
        let expr = match (m.func.as_str(), col) {
            ("COUNTROWS", None) => format!("SUM({})", sum_of(&mut g, Func::Rows)),
            ("SUM", Some(c)) if numeric(c.data_type) => format!("SUM({})", sum_of(&mut g, Func::Sum)),
            ("MIN", Some(c)) if numeric(c.data_type) || c.data_type == DataType::DateTime => {
                format!("MIN({})", sum_of(&mut g, Func::Min))
            }
            ("MAX", Some(c)) if numeric(c.data_type) || c.data_type == DataType::DateTime => {
                format!("MAX({})", sum_of(&mut g, Func::Max))
            }
            ("COUNT" | "COUNTA", Some(c)) if c.data_type != DataType::String => {
                format!("SUM({})", sum_of(&mut g, Func::Count))
            }
            ("AVERAGE", Some(c)) if numeric(c.data_type) => {
                let sum = sum_of(&mut g, Func::Sum);
                let count = sum_of(&mut g, Func::Count);
                format!("DIVIDE(SUM({sum}), SUM({count}))")
            }
            ("DISTINCTCOUNT", Some(c)) if way == Way::Counts => {
                g.distinct.push(levels::Asked::of(levels::Reads::Leaf(leaf), c));
                continue;
            }
            (COMBINATIONS | MEAN, _) if way == Way::Counts => {
                let over = m.over.iter().map(|c| of_keys(s, model, t, c));
                let (valued, mean) = match (m.func.as_str(), col) {
                    (MEAN, Some(c)) if numeric(c.data_type) => (Some(c), Some(sum_of(&mut g, Func::Sum))),
                    (MEAN, Some(_)) => return None,
                    (MEAN, None) => (None, Some(sum_of(&mut g, Func::Rows))),
                    _ => (None, None),
                };
                g.distinct.push(levels::Asked {
                    read: levels::Reads::Leaf(leaf),
                    columns: over.collect::<Option<_>>()?,
                    valued,
                    mean,
                });
                continue;
            }
            ("DISTINCTCOUNT", Some(c)) => {
                g.seen.push(c);
                g.key(c);
                continue;
            }
            // the values, each as many times as the rows have it
            (func, Some(c)) if composite::STATISTICS.contains(&func) && numeric(c.data_type) => {
                g.seen.push(c);
                g.key(c);
                g.counted = Some(String::new());
                continue;
            }
            _ => return None,
        };
        g.leaves.push((leaf, activate(expr)));
    }
    // (a cell of a total, or of last year, is no level of the visual)
    if way == Way::Counts
        && (g.counted.is_some()
            || !p.values.is_empty()
            || !(parts.moved && parts.rows.is_empty())
            || !(g.distinct.is_empty() && pass > 0 || levels::worth(s, model, &g)))
    {
        return None;
    }
    if way == Way::Counts {
        g.hidden(Func::Rows, None);
    }
    if g.counted.is_some() || parts.rows.iter().any(|x| std::ptr::eq(*x, t)) {
        g.counted = Some(g.hidden(Func::Rows, None));
    }
    if g.settle().is_none() {
        *why = Some(COLUMNS);
        return None;
    }
    // a minimum or a comparison passes over a NaN at the source, and its maximum tells there is one
    if runs_on(s, t, NAN_GREATEST) {
        let double = |c: &&Column| c.data_type == DataType::Double;
        let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
        let compared: Vec<&Column> = t
            .columns
            .iter()
            .filter(double)
            .filter(|c| {
                nan_reads.contains(&source(c))
                    || g.aggs.iter().any(|a| {
                        matches!(a.func, Func::Min | Func::Max)
                            && a.row.is_none()
                            && a.source.as_deref() == Some(source(c).as_str())
                    })
            })
            .collect();
        for c in compared {
            let alias = g.hidden(Func::Max, Some(c));
            g.nans.push(alias);
        }
    }
    // names the copy adds: never one the model has
    let taken = |n: &str| {
        t.columns.iter().any(|c| c.name.same_name(n))
            || model
                .tables
                .iter()
                .flat_map(|x| x.measures.iter())
                .any(|m| m.name.same_name(n))
    };
    let dim_names = g.dims.iter().enumerate().flat_map(|(j, d)| {
        std::iter::once(dim_key(d.pass, j))
            .chain((0..d.cols.len()).map(move |k| dim_col(d.pass, j, k)))
            .chain((0..d.vals.len()).map(move |k| dim_val(d.pass, j, k)))
    });
    if g.aggs.iter().any(|a| {
        g.keys.iter().any(|k| k.name.same_name(&a.target))
            || (a.target == a.alias && taken(&a.alias))
    }) || g.added.iter().any(|(n, _)| taken(n))
        || dim_names.into_iter().any(|n| taken(&n))
        || (g.keys.is_empty() && g.aggs.is_empty() && g.dims.is_empty())
        // (a table read whole, or not at all: no group of it)
        || (way.apart() && g.aggs.is_empty() && !valued(v))
    {
        *why = Some(COLUMNS);
        return None;
    }
    g.parts = parts;
    *why = None;
    Some(g)
}

/// The dimensions of `g` grouped by the columns the visual reads instead of by their key
/// ([`Dim::keyless`]): a visual by category and year then gets a group per category and year, not
/// one per product and day. Only a dimension related to the fact itself, read by no other table's
/// join, its key by nothing, and whose rows no measure counts ([`composite::Composite::rows`]):
/// nothing then sees how many rows of it a value of its columns has, nor whether a blank one is a
/// row's or the blank row's.
fn slim(g: &mut Grouped<'_>) {
    if g.passes != 1 && !g.several {
        return;
    }
    let before: Vec<usize> = g.dims.iter().filter_map(|d| d.after).collect();
    for (j, d) in g.dims.iter_mut().enumerate() {
        d.keyless = d.keyed
            && !d.apart
            && d.after.is_none()
            && !d.key_read
            && !d.cols.is_empty()
            && !before.contains(&j)
            && !g.parts.rows.iter().any(|x| std::ptr::eq(*x, d.table));
    }
}

/// Whether some group of `data` has blanks alone in the columns of dimension `d`, the `j`-th: a row's, or no row's.
fn blank_group(d: &Dim<'_>, j: usize, data: &LiteralTable) -> Option<bool> {
    let columns = (0..d.cols.len()).map(|k| data.columns.get(&dim_col(d.pass, j, k).to_lowercase()));
    let columns: Vec<&Arc<ColData>> = columns.collect::<Option<_>>()?;
    // (code 0 is blank)
    Some((0..data.rows).any(|r| columns.iter().all(|c| c.codes.get(r) == Some(0))))
}

/// The groups `data` related to dimension `d`, the `j`-th, read without its key: a number per
/// combination of the columns read, in the groups' relationship column and as the key of the
/// dimension's rows. The rows are the groups' combinations, or with `held` (the dimension as its
/// source holds it, [`whole`]) those of its rows, each once; a group then of no such row, whose
/// columns are all blank, belongs to the blank row. `None` for a group of another combination
/// (the source changed between the two queries).
fn numbered(
    model: &SemanticModel,
    d: &Dim<'_>,
    j: usize,
    data: &LiteralTable,
    held: Option<&LiteralTable>,
) -> Option<(LiteralTable, LiteralTable)> {
    let first = held.map_or(0, |h| h.rows);
    let rows = first.checked_add(data.rows)?;
    // each column's values of both, coded together: a text spelt two ways is one value
    let mut cols: Vec<Arc<ColData>> = Vec::with_capacity(d.cols.len());
    for (k, c) in d.cols.iter().enumerate() {
        let of = data.columns.get(&dim_col(d.pass, j, k).to_lowercase())?;
        cols.push(match held {
            None => Arc::clone(of),
            Some(h) => {
                let own = h.columns.get(&c.name.to_lowercase())?;
                let values: Vec<CellValue> = (0..h.rows)
                    .map(|r| cell(own, r))
                    .chain((0..data.rows).map(|r| cell(of, r)))
                    .collect();
                let values = crate::datasrc::stored_values(model, true, &values);
                Arc::new(ColData::from_stored(values).ok()?)
            }
        });
    }
    let key = |n: u32| match d.key.data_type {
        DataType::String => CellValue::Text(n.to_string()),
        DataType::DateTime => CellValue::DateTime(f64::from(n)),
        _ => CellValue::Int(i64::from(n)),
    };
    let mut seen: HashMap<Vec<u32>, u32> = HashMap::new();
    let mut kept: Vec<usize> = Vec::new();
    let mut fk: Vec<CellValue> = Vec::with_capacity(data.rows);
    for r in 0..rows {
        let row: Vec<u32> = cols.iter().map(|c| c.codes.get(r)).collect::<Option<_>>()?;
        let known = seen.get(&row).copied();
        let n = match known {
            Some(n) => Some(n),
            // code 0 is blank
            None if held.is_some() && r >= first => {
                if row.iter().any(|c| *c != 0) {
                    return None;
                }
                None
            }
            None => {
                let n = u32::try_from(seen.len()).ok()?.checked_add(1)?;
                seen.insert(row, n);
                kept.push(r);
                Some(n)
            }
        };
        if r >= first {
            fk.push(n.map_or(CellValue::Null, key));
        }
    }
    let mut groups = data.columns.clone();
    groups.insert(d.fk.name.to_lowercase(), Arc::new(ColData::from_stored(fk).ok()?));
    let mut columns = HashMap::new();
    for c in d
        .table
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
    {
        let values: Vec<CellValue> = if std::ptr::eq(c, d.key) {
            (1..=u32::try_from(kept.len()).ok()?).map(key).collect()
        } else {
            match d.cols.iter().position(|x| std::ptr::eq(*x, c)) {
                Some(k) => {
                    let from = cols.get(k)?;
                    kept.iter().map(|r| cell(from, *r)).collect()
                }
                None => vec![CellValue::Null; kept.len()],
            }
        };
        columns.insert(
            c.name.to_lowercase(),
            Arc::new(ColData::from_stored(values).ok()?),
        );
    }
    Some((
        LiteralTable::of(data.rows, groups),
        LiteralTable::of(kept.len(), columns),
    ))
}

/// What a query joins and keeps otherwise than the groups' own.
#[derive(Default)]
struct Joining<'a> {
    /// A fact row whose dimension's row a filter drops is dropped too, not grouped as one without a dimension.
    inner: bool,
    /// Which dimensions are joined (all of them).
    needed: Option<&'a [bool]>,
    /// The columns kept of the joined rows (all of them).
    only: Option<&'a [String]>,
}

/// The source query of `g`: the fact's columns `read` and conditions (in `pushed`, by table),
/// each dimension joined on its non-null keys with its own conditions, and the grouping `group`
/// (the arguments of `Table.Group` after the table).
fn joined_query(
    g: &Grouped<'_>,
    read: &[String],
    pushed: &[(&Table, Vec<Pushed>)],
    group: &str,
    how: &Joining<'_>,
) -> Option<String> {
    let needed = |j: usize| how.needed.is_none_or(|n| n.get(j) == Some(&true));
    let joined = |(j, d): &(usize, &Dim<'_>)| !d.apart && needed(*j);
    let expr = crate::direct_query::source_query(g.table)?;
    let expr = expr.as_str();
    let conds: &[Pushed] = pushed
        .iter()
        .find(|(x, _)| std::ptr::eq(*x, g.table))
        .map_or(&[], |(_, c)| c.as_slice());
    // a many-to-many dimension is not joined ([`Dim::apart`])
    // (and the columns only the conditions read are left out by a step of its own)
    let every = how.only.is_none_or(|only| read.iter().all(|c| only.contains(c)));
    if every && !g.dims.iter().enumerate().any(|d| joined(&d)) {
        return Some(wrap(expr, Some(read), conds, Some(group)));
    }
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    let list = |names: &[String]| names.iter().map(|n| m_text(n)).collect::<Vec<_>>().join(", ");
    let mut out = format!("let\n    bicraft_dq_source =\n{expr}\n,\n");
    out.push_str(&format!(
        "    bicraft_dq_columns = Table.SelectColumns(bicraft_dq_source, {{{}}}),\n",
        list(read)
    ));
    let mut last = "bicraft_dq_columns".to_string();
    if !conds.is_empty() {
        let c: Vec<&str> = conds.iter().map(|f| f.m.as_str()).collect();
        out.push_str(&format!(
            "    bicraft_dq_rows = Table.SelectRows({last}, each {}),\n",
            c.join(" and ")
        ));
        last = "bicraft_dq_rows".into();
    }
    for (j, d) in g.dims.iter().enumerate().filter(joined) {
        let dexpr = crate::direct_query::source_query(d.table)?;
        let key = source(d.key);
        let mut dconds = vec![format!("[#{}] <> null", m_text(&key))];
        let mut kind = "LeftOuter";
        if let Some((_, c)) = pushed.iter().find(|(x, _)| std::ptr::eq(*x, d.table)) {
            dconds.extend(c.iter().map(|p| p.m.clone()));
            if how.inner && !c.is_empty() {
                kind = "Inner";
            }
        }
        let (mut cols, mut names) = if d.keyed && !d.keyless {
            (vec![key.clone()], vec![dim_key(d.pass, j)])
        } else {
            (Vec::new(), Vec::new())
        };
        for (k, c) in d.cols.iter().enumerate() {
            cols.push(source(c));
            names.push(dim_col(d.pass, j, k));
        }
        for (k, c) in d.vals.iter().enumerate() {
            cols.push(source(c));
            names.push(dim_val(d.pass, j, k));
        }
        out.push_str(&format!(
            "    bicraft_dq_dim{j}_source =\n{dexpr}\n,\n    \
             bicraft_dq_dim{j} = Table.SelectRows(bicraft_dq_dim{j}_source, each {}),\n",
            dconds.join(" and "),
        ));
        let (mut left, mut right) = (last.clone(), format!("bicraft_dq_dim{j}"));
        if d.cut {
            out.push_str(&format!(
                "    bicraft_dq_dimrows{j} = Table.FirstN({right}, {JOINED_ROWS}),\n"
            ));
            right = format!("bicraft_dq_dimrows{j}");
        }
        let (mut lkey, mut rkey) = (d.via.clone().unwrap_or_else(|| source(d.fk)), key.clone());
        // keys spelt several ways: both upper-cased without trailing spaces ([`text_join`])
        if d.upper {
            let upper = |c: &str| format!("each Text.Upper(Text.TrimEnd([#{}], \" \"))", m_text(c));
            let u = format!("bicraft_dq_u{j}");
            out.push_str(&format!(
                "    bicraft_dq_upper{j} = Table.AddColumn({left}, {}, {}),\n    \
                 bicraft_dq_dimupper{j} = Table.AddColumn({right}, {}, {}),\n",
                m_text(&u),
                upper(&lkey),
                m_text(&u),
                upper(&rkey),
            ));
            (left, right) = (format!("bicraft_dq_upper{j}"), format!("bicraft_dq_dimupper{j}"));
            (lkey, rkey) = (u.clone(), u);
        }
        out.push_str(&format!(
            "    bicraft_dq_nested{j} = Table.NestedJoin({left}, {{{}}}, {right}, {{{}}}, \"bicraft_dq_n{j}\", JoinKind.{kind}),\n    \
             bicraft_dq_joined{j} = Table.ExpandTableColumn(bicraft_dq_nested{j}, \"bicraft_dq_n{j}\", {{{}}}, {{{}}}),\n",
            m_text(&lkey),
            m_text(&rkey),
            list(&cols),
            list(&names),
        ));
        last = format!("bicraft_dq_joined{j}");
    }
    if let Some(only) = how.only {
        out.push_str(&format!(
            "    bicraft_dq_only = Table.SelectColumns({last}, {{{}}}),\n",
            list(only)
        ));
        last = "bicraft_dq_only".into();
    }
    out.push_str(&format!(
        "    bicraft_dq_group = Table.Group({last}, {group}),\n    bicraft_dq_result = bicraft_dq_group\nin\n    bicraft_dq_result"
    ));
    Some(out)
}

/// The first column of the answer to `text`, a query over `t`'s, when the source runs it whole and gives at most `most` rows.
pub(super) fn first_column(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    text: &str,
    most: Option<usize>,
) -> Option<Vec<CellValue>> {
    let expr = crate::direct_query::source_query(t)?;
    let mut opts = options(s, model, t, &expr, text).ok()?;
    let folded = asking(s, || bicraft_data::m::folding::probe(text, &opts))
        .is_ok_and(|p| p.folding == bicraft_data::m::folding::Folding::Folded);
    if !folded {
        return None;
    }
    opts.limits.max_rows = most.map_or(opts.limits.max_rows, |n| opts.limits.max_rows.min(n));
    let data = asking(s, || bicraft_data::m::folding::diagnose(text, &opts))
        .ok()?
        .result
        .ok()?;
    Some(data.columns().first()?.values.clone())
}

/// A row count a source sent.
pub(super) fn counted(v: &CellValue) -> Option<usize> {
    match v {
        CellValue::Int(n) => usize::try_from(*n).ok(),
        CellValue::Real(x) if x.is_finite() && *x >= 0.0 && x.fract() == 0.0 => format!("{x}").parse().ok(),
        _ => None,
    }
}

/// Most rows of a dimension read whole rather than joined at the source.
const MAX_READ_WHOLE: usize = 100_000;

/// Most groups the dimensions read whole rather than joined may make, where there are several.
const MAX_SPLIT: f64 = 10_000.0;

/// The same where the source joins slowly ([`SLOW_JOINS`]), when each of those groups stands for
/// [`FEW_GROUPS`] rows or more.
const MAX_SPLIT_SLOW: f64 = 200_000.0;
const FEW_GROUPS: f64 = 20.0;

/// The connectors whose servers join by looking each row of the fact up (nested loops): grouping
/// the fact by its keys and relating the groups is quicker, and so is a joined table cut to its
/// first rows, which such a server keeps and indexes by the key instead of merging it into the
/// statement (G281, measured on MariaDB 10.11).
const SLOW_JOINS: &[&str] = &["mysql", "mariadb"];

/// The rows a small dimension is cut to where joins are slow ([`Dim::cut`]): far more than it has
/// ([`MAX_READ_WHOLE`]). A large one kept so would cost more than its lookups.
const JOINED_ROWS: usize = 1_000_000;

/// Whether every connector of the query of `t` is one of `names`.
pub(super) fn runs_on(s: &Session, t: &Table, names: &[&str]) -> bool {
    let Some(expr) = crate::direct_query::source_query(t) else {
        return false;
    };
    let used = crate::query_folding::needed_connectors(s, &expr);
    !used.is_empty() && used.iter().all(|c| names.contains(c))
}

/// Whether the source of `t` orders the texts it compares exactly ([`bicraft_data::connect::Source::folds_text_order`]).
fn orders_texts(s: &Session, t: &Table) -> bool {
    const ORDERED: &[&str] = &[
        "postgresql",
        "vertica",
        "mysql",
        "mariadb",
        "sqlserver",
        "snowflake",
        "databricks",
        "bigquery",
    ];
    // (Redshift, whose order is not documented, is read by the connector of PostgreSQL)
    let redshift = |q: String| q.contains("AmazonRedshift.Database");
    runs_on(s, t, ORDERED) && !crate::direct_query::source_query(t).is_some_and(redshift)
}

/// How many combinations of the columns read of `d` its rows `rows` hold.
fn combinations(d: &Dim<'_>, rows: &LiteralTable) -> usize {
    let cols: Vec<&ColData> = d
        .cols
        .iter()
        .filter_map(|c| rows.columns.get(&c.name.to_lowercase()).map(|c| &**c))
        .collect();
    let distinct: HashSet<Vec<Option<u32>>> = (0..rows.rows)
        .map(|r| cols.iter().map(|c| c.codes.get(r)).collect())
        .collect();
    distinct.len()
}

/// How many groups dimension `d`, whose rows are `rows`, makes of one row of the fact for each.
fn groups_of(d: &Dim<'_>, rows: &LiteralTable) -> usize {
    match &d.periods {
        Some(p) => p.count(),
        None if d.keyless => combinations(d, rows),
        None => rows.rows,
    }
}

/// `n` as a factor of a number of groups, at least 1.
fn factor(n: usize) -> f64 {
    u32::try_from(n).map_or(f64::INFINITY, f64::from).max(1.0)
}

/// Reads whole the dimensions of `g` the source need not join ([`Grouped::apart`]): the fact is
/// grouped by its own key of each, which spares the source a join of every row, and a grouping by
/// the dimension's texts. That makes a group per key and not per combination of the columns read,
/// so with several dimensions only those that keep the groups within [`MAX_SPLIT`], the one that
/// adds fewest first; the only one, up to [`MAX_READ_WHOLE`] rows. `counts`: each dimension's
/// keys, where it is joined.
fn fewer_joins(
    s: &Session,
    model: &SemanticModel,
    g: &mut Grouped<'_>,
    counts: &[Option<usize>],
    pushed: &[(&Table, Vec<Pushed>)],
) {
    // the groups the fact's own columns make already: a count of clients has one for each
    let own = if !g.seen.is_empty() && !g.dims.is_empty() && super::counted::large(s, model, g.table) {
        own_groups(s, model, g)
    } else {
        1.0
    };
    if let [Some(keys)] = counts {
        if g.dims.first().is_some_and(|d| d.periods.is_none())
            && *keys <= MAX_READ_WHOLE
            && !(factor(*keys) * own > MAX_SPLIT && joined_fewer(s, model, g, *keys, own, pushed))
        {
            g.apart(0);
        }
        return;
    }
    // every dimension related to the fact itself, joined and small
    let mut groups = 1.0f64;
    let mut adds: Vec<(usize, f64)> = Vec::with_capacity(counts.len());
    for (j, (d, keys)) in g.dims.iter().zip(counts).enumerate() {
        let Some(keys) = keys.filter(|k| *k <= MAX_READ_WHOLE && d.keyed && d.after.is_none()) else {
            return;
        };
        let read = if let Some(p) = &d.periods {
            p.count()
        } else if d.key_read {
            keys
        } else {
            let Some((rows, _)) = whole(s, model, d, pushed) else {
                return;
            };
            combinations(d, &rows)
        };
        groups *= factor(read);
        if d.vals.is_empty() && d.periods.is_none() {
            adds.push((j, factor(keys) / factor(read)));
        }
    }
    adds.sort_by(|a, b| a.1.total_cmp(&b.1));
    // (beside a count of clients, each key would make a group per client: joined, unless the source is slow at it)
    if own > 1.0 {
        let rows = super::counted::rows(s, model, g.table).unwrap_or(usize::MAX);
        if !joined_slowly(
            s,
            g.table,
            super::counted::likely(groups * own, factor(rows)),
            rows,
        ) {
            groups *= own;
        }
    }
    let within = |most: f64| -> Vec<usize> { splits(groups, &adds, most) };
    let mut chosen = within(MAX_SPLIT);
    // the rows are counted only where more groups would spare a join
    if within(MAX_SPLIT_SLOW) != chosen
        && runs_on(s, g.table, SLOW_JOINS)
        && let Some(rows) = fact_rows(s, model, g, pushed).and_then(|n| u32::try_from(n).ok())
    {
        chosen = within((f64::from(rows) / FEW_GROUPS).clamp(MAX_SPLIT, MAX_SPLIT_SLOW));
    }
    for j in chosen {
        g.apart(j);
    }
}

/// How many groups the columns of the fact of `g` whose values are counted make on their own at most; 1 where they are not known.
/// (Those the visual shows or filters by multiply the groups alike, however a dimension is read.)
fn own_groups(s: &Session, model: &SemanticModel, g: &Grouped<'_>) -> f64 {
    let known = |c: &&Column| super::counted::values(s, model, g.table, c);
    let counted = g
        .keys
        .iter()
        .filter(|c| g.seen.iter().any(|x| std::ptr::eq(*x, **c)));
    counted.filter_map(known).map(factor).product()
}

/// Whether the only dimension of `g`, of `keys` keys, makes far fewer groups joined, by the columns read of it, than by its key,
/// beside the `own` groups the fact's columns make.
fn joined_fewer(
    s: &Session,
    model: &SemanticModel,
    g: &Grouped<'_>,
    keys: usize,
    own: f64,
    pushed: &[(&Table, Vec<Pushed>)],
) -> bool {
    let Some(d) = g.dims.first().filter(|d| !d.key_read && d.after.is_none()) else {
        return false;
    };
    let (Some((rows, _)), Some(n)) = (
        whole(s, model, d, pushed),
        super::counted::rows(s, model, g.table),
    ) else {
        return false;
    };
    let groups = |of: usize| super::counted::likely(factor(of) * own, factor(n));
    let joined = groups(combinations(d, &rows));
    joined * FEWER_JOINED < groups(keys) && !joined_slowly(s, g.table, joined, n)
}

/// Most groups by a joined table's columns that a server of [`SLOW_JOINS`] makes sooner than it sends a group for each key:
/// past them it writes them to its disk (2.5 million took over a minute on MariaDB 10.11, their ten million rows 27 s).
const MOST_JOINED: f64 = 1_000_000.0;

/// Whether the source of `t` makes `groups` groups by a joined table's columns more slowly than it sends its `rows` rows, which it
/// may.
fn joined_slowly(s: &Session, t: &Table, groups: f64, rows: usize) -> bool {
    groups > MOST_JOINED && rows <= s.direct_query.max_rows() && runs_on(s, t, SLOW_JOINS)
}

/// How many times the groups of a dimension read whole may be those of the same joined, past [`MAX_SPLIT`] of them.
const FEWER_JOINED: f64 = 3.0;

/// Which dimensions are read whole for `groups` groups to stay within `most`: each of `adds` (the
/// dimension, how many times the groups its keys make), fewest first, while they do.
fn splits(mut groups: f64, adds: &[(usize, f64)], most: f64) -> Vec<usize> {
    let mut out = Vec::new();
    for (j, by) in adds {
        if groups * by <= most {
            groups *= by;
            out.push(*j);
        }
    }
    out
}

/// Fewest combinations of the dimensions for which [`spread`] counts the fact's rows.
const MANY_COMBINATIONS: f64 = 1_000_000.0;

/// Whether `rows` rows spread over `combinations` of the dimensions fill more groups than half
/// the rows, each combination as likely as another.
fn few_per_group(combinations: f64, rows: f64) -> bool {
    combinations * (1.0 - (-rows / combinations).exp()) > rows / 2.0
}

/// Whether the groups of `g`, whose dimensions are read whole, would be about as many as the
/// fact's rows: last year's value by customer keeps a group per customer and day. Sending, relating
/// and evaluating them then costs more than the rows. The dimensions' combinations are counted
/// first, and the rows at the source only when there are many. `beside`: another fact of the visual has many rows.
fn spread(
    s: &Session,
    model: &SemanticModel,
    g: &Grouped<'_>,
    pushed: &[(&Table, Vec<Pushed>)],
    beside: bool,
) -> bool {
    if g.way != Way::Joined(Reading::Groups) || g.counted.is_some() {
        if s.direct_query.counted {
            return false;
        }
        // (the groups of a small table are no more than its rows, beside a large one, or where its rows may not all come)
        if !super::counted::large(s, model, g.table) {
            return !beside && !super::counted::tried(s, model, g.table, &g.keys, 1.0);
        }
        let mut more = 1.0f64;
        for d in g.dims.iter().filter(|d| d.keyed && !d.apart) {
            let Some((rows, _)) = whole(s, model, d, pushed) else {
                return true;
            };
            more *= factor(groups_of(d, &rows));
        }
        return !super::counted::spares(s, model, g.table, &g.keys, more)
            && !super::counted::tried(s, model, g.table, &g.keys, more);
    }
    if g.strict {
        return false;
    }
    let mut many = 1.0f64;
    for d in g.dims.iter().filter(|d| d.keyed && d.after.is_none()) {
        let Some((rows, _)) = whole(s, model, d, pushed) else {
            return false;
        };
        many *= factor(groups_of(d, &rows));
    }
    many >= MANY_COMBINATIONS
        && fact_rows(s, model, g, pushed)
            .and_then(|n| u32::try_from(n).ok())
            .is_some_and(|n| few_per_group(many, f64::from(n)))
}

/// How many rows of the fact of `g` its own conditions among `pushed` keep, counted at the source
/// and kept for the session.
fn fact_rows(
    s: &Session,
    model: &SemanticModel,
    g: &Grouped<'_>,
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<usize> {
    let expr = crate::direct_query::source_query(g.table)?;
    let conds = pushed
        .iter()
        .find(|(x, _)| std::ptr::eq(*x, g.table))
        .map_or(&[][..], |(_, c)| c.as_slice());
    let text = wrap(&expr, None, conds, Some("{}, {{\"n\", each Table.RowCount(_)}}"));
    let key = key_of(s, g.table, &text);
    let known = cache(s).counts.get(&key).copied();
    if let Some(n) = known {
        return n;
    }
    let n = first_column(s, model, g.table, &text, None).and_then(|n| n.first().and_then(counted));
    learn(s, |c| c.counts.insert(key, n));
    n
}

/// Whether the key of dimension `d` holds each non-null value once at the source ([`held_once`]). A key held twice would repeat the
/// fact's rows in the join, while DAX relates each fact row to every dimension row of its key
/// value, so such a dimension leaves the visual on the rows.
fn unique_key(s: &Session, model: &SemanticModel, d: &Dim<'_>) -> Option<usize> {
    held_once(s, model, d.table, d.key)
}

/// Whether the column `key` of `t` holds each non-null value once at the source: the number of
/// its non-null rows (one folded `COUNT(*)`) equals the number of its distinct non-null values
/// (one folded `GROUP BY` of the key), kept for the session. The number of keys; `None` when some
/// key is held twice or the source would not answer both queries whole.
pub(super) fn held_once(s: &Session, model: &SemanticModel, t: &Table, key: &Column) -> Option<usize> {
    let expr = crate::direct_query::source_query(t)?;
    let expr = expr.as_str();
    let key = key.source_column.clone().unwrap_or_else(|| key.name.clone());
    let read = [key.clone()];
    let not_null = [Pushed {
        column: key.clone(),
        m: format!("[#{}] <> null", m_text(&key)),
        roles: false,
    }];
    let distinct = wrap(
        expr,
        Some(&read),
        &not_null,
        Some(&format!("{{{}}}, {{}}", m_text(&key))),
    );
    let rows = wrap(
        expr,
        Some(&read),
        &not_null,
        Some("{}, {{\"n\", each Table.RowCount(_)}}"),
    );
    let cache_key = key_of(s, t, &distinct);
    let known = cache(s).unique.get(&cache_key).copied();
    if let Some(u) = known {
        return u;
    }
    let read = |text: &str| first_column(s, model, t, text, None);
    let unique = match (read(&rows), read(&distinct)) {
        (Some(n), Some(keys)) => {
            let n = n.first().map_or(Some(0), counted);
            n.filter(|n| *n == keys.len())
        }
        _ => None,
    };
    learn(s, |c| c.unique.insert(cache_key, unique));
    unique
}

/// The rows of dimension `d` (the `j`-th) the groups name: one per distinct key, from the
/// fact's relationship column and the dimension's group columns; the other columns blank. None
/// for a dimension the visual does not read (only `RELATED` does).
fn dim_rows(d: &Dim<'_>, j: usize, groups: &LiteralTable) -> Option<LiteralTable> {
    // the joined key: in the fact's relationship column, or for a dimension joined through
    // another one in a hidden column of its own
    let fk = match (d.keyed, &d.via) {
        (false, _) => None,
        (true, None) => Some(&**groups.columns.get(&d.fk.name.to_lowercase())?),
        (true, Some(_)) => Some(&**groups.columns.get(&dim_key(d.pass, j).to_lowercase())?),
    };
    let mut seen: HashSet<u32> = HashSet::new();
    let mut rows: Vec<usize> = Vec::new();
    let n = if fk.is_some() { groups.rows } else { 0 };
    for r in 0..n {
        let code = fk?.codes.get(r)?;
        // code 0 is blank: no dimension row
        if code != 0 && seen.insert(code) {
            rows.push(r);
        }
    }
    let mut columns = std::collections::HashMap::new();
    for dc in d
        .table
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
    {
        let from: Option<&ColData> = if std::ptr::eq(dc, d.key) {
            fk
        } else {
            match d.cols.iter().position(|x| std::ptr::eq(*x, dc)) {
                Some(k) => Some(groups.columns.get(&dim_col(d.pass, j, k).to_lowercase())?),
                None => None,
            }
        };
        let values: Vec<CellValue> = match from {
            Some(c) => rows.iter().map(|r| cell(c, *r)).collect(),
            None => vec![CellValue::Null; rows.len()],
        };
        columns.insert(
            dc.name.to_lowercase(),
            Arc::new(ColData::from_stored(values).ok()?),
        );
    }
    Some(LiteralTable::of(rows.len(), columns))
}

/// The value of row `r` of `c` (blank past its rows).
fn cell(c: &ColData, r: usize) -> CellValue {
    c.codes
        .get(r)
        .and_then(|k| usize::try_from(k).ok())
        .map_or(CellValue::Null, |k| c.values.cell(k).into_owned())
}

/// The rows of `parts` one after the other, each column blank in a part that lacks it.
fn stacked(parts: &[&LiteralTable]) -> Option<LiteralTable> {
    let mut names: Vec<&String> = Vec::new();
    for p in parts {
        for n in p.columns.keys() {
            if !names.contains(&n) {
                names.push(n);
            }
        }
    }
    let rows = parts.iter().try_fold(0usize, |n, p| n.checked_add(p.rows))?;
    let mut columns = HashMap::new();
    for n in names {
        let mut values = Vec::with_capacity(rows);
        for p in parts {
            match p.columns.get(n) {
                Some(c) => values.extend((0..p.rows).map(|r| cell(c, r))),
                None => values.extend(std::iter::repeat_n(CellValue::Null, p.rows)),
            }
        }
        columns.insert(n.clone(), Arc::new(ColData::from_stored(values).ok()?));
    }
    Some(LiteralTable::of(rows, columns))
}

/// The rows of `a` and then those of `b` whose value of column `key` (lower-cased) `a` does not
/// hold: one dimension's rows named by two passes, each key once.
fn union_rows(a: &LiteralTable, b: &LiteralTable, key: &str) -> Option<LiteralTable> {
    let all = stacked(&[a, b])?;
    let k = all.columns.get(key)?;
    let mut seen: HashSet<u32> = HashSet::new();
    let keep: Vec<usize> = (0..all.rows)
        .filter(|r| k.codes.get(*r).is_some_and(|c| seen.insert(c)))
        .collect();
    let mut columns = HashMap::new();
    for (n, c) in &all.columns {
        let values = keep.iter().map(|r| cell(c, *r)).collect();
        columns.insert(n.clone(), Arc::new(ColData::from_stored(values).ok()?));
    }
    Some(LiteralTable::of(keep.len(), columns))
}

/// What the source sent for one pass: the fact's columns its query returns, as the copy names
/// them, and the groups; `broken`: some group's chain of dimensions breaks at a middle table.
struct Answer {
    fetched: Vec<Column>,
    f: Arc<Fetched>,
    /// The groups as the copy holds them (numbered by [`numbered`] for a dimension without key).
    data: Arc<LiteralTable>,
    broken: bool,
}

/// The groups of pass `g` from the source, the conditions `pushed` (by table) sent along; `None`
/// when its query would not run whole at the source, fails, or counts a row the source does not
/// compute as DAX does.
fn answer(
    s: &Session,
    model: &SemanticModel,
    g: &Grouped<'_>,
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<Answer> {
    let t = g.table;
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    // the copied table: keys as they are, implicit aggregates in their column, a relationship's
    // column holding its dimension's key, the aggregates of measures and the dimensions' columns
    // hidden, the other columns blank
    let mut fetched: Vec<Column> = g.keys.iter().map(|c| (*c).clone()).collect();
    let mut absent: Vec<Column> = Vec::new();
    for c in t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
    {
        if g.keys.iter().any(|k| std::ptr::eq(*k, c)) {
            continue;
        }
        if let Some((j, d)) = g
            .dims
            .iter()
            .enumerate()
            .find(|(_, d)| d.keyed && std::ptr::eq(d.fk, c))
        {
            if d.keyless {
                // numbered here ([`numbered`])
                absent.push(c.clone());
            } else {
                fetched.push(Column {
                    source_column: Some(dim_key(d.pass, j)),
                    ..c.clone()
                });
            }
            continue;
        }
        match g.aggs.iter().find(|a| a.target == c.name) {
            Some(a) => fetched.push(Column {
                source_column: Some(a.alias.clone()),
                ..c.clone()
            }),
            None => absent.push(c.clone()),
        }
    }
    for a in g.aggs.iter().filter(|a| a.target == a.alias) {
        fetched.push(Column {
            name: a.alias.clone(),
            data_type: a.data_type,
            source_column: Some(a.alias.clone()),
            is_hidden: true,
            ..Column::default()
        });
    }
    for (j, d) in g.dims.iter().enumerate().filter(|(_, d)| !d.apart) {
        if d.keyed && d.via.is_some() {
            fetched.push(Column {
                name: dim_key(d.pass, j),
                data_type: d.key.data_type,
                source_column: Some(dim_key(d.pass, j)),
                is_hidden: true,
                ..Column::default()
            });
        }
        for (k, c) in d.cols.iter().enumerate() {
            fetched.push(Column {
                name: dim_col(d.pass, j, k),
                data_type: c.data_type,
                source_column: Some(dim_col(d.pass, j, k)),
                is_hidden: true,
                ..Column::default()
            });
        }
    }
    let zero_blank: Vec<String> = g
        .aggs
        .iter()
        .filter(|a| a.func == Func::Count)
        .map(|a| a.target.to_lowercase())
        .collect();

    // the source query: the columns read, the filters that can go along, the joins, the grouping
    let mut read: Vec<String> = Vec::new();
    for name in g
        .keys
        .iter()
        .map(|c| source(c))
        .chain(
            g.dims
                .iter()
                .filter(|d| d.via.is_none() && !d.apart)
                .map(|d| source(d.fk)),
        )
        .chain(g.aggs.iter().filter_map(|a| a.source.clone()))
        .chain(g.reads.iter().cloned())
    {
        if !read.contains(&name) {
            read.push(name);
        }
    }
    // (the first day of a period is known here)
    let stood: Vec<String> = g
        .dims
        .iter()
        .enumerate()
        .flat_map(|(j, d)| periods::left_out(j, d))
        .collect();
    let sent: Vec<Column> = fetched
        .iter()
        .filter(|c| !c.source_column.as_ref().is_some_and(|k| stood.contains(k)))
        .cloned()
        .collect();
    let mut keys: Vec<String> = g.keys.iter().map(|c| m_text(&source(c))).collect();
    for (j, d) in g.dims.iter().enumerate().filter(|(_, d)| d.keyed && !d.apart) {
        let own = std::iter::once(dim_key(d.pass, j)).filter(|_| !d.keyless);
        let read = own.chain((0..d.cols.len()).map(|k| dim_col(d.pass, j, k)));
        keys.extend(read.filter(|k| !stood.contains(k)).map(|k| m_text(&k)));
    }
    let aggs: Vec<String> = g
        .aggs
        .iter()
        .map(|a| {
            // a row expression: the list of the rows' values (`Table.TransformRows`)
            let field = match &a.row {
                Some(m) => format!("Table.TransformRows(_, each {m})"),
                None => a
                    .source
                    .as_deref()
                    .map(|c| format!("[#{}]", m_text(c)))
                    .unwrap_or_default(),
            };
            let f = match a.func {
                Func::Sum => format!("List.Sum({field})"),
                Func::Min => format!("List.Min({field})"),
                Func::Max => format!("List.Max({field})"),
                Func::Count => format!("List.NonNullCount({field})"),
                Func::Rows => "Table.RowCount(_)".to_string(),
            };
            format!("{{{}, each {f}}}", m_text(&a.alias))
        })
        .collect();
    let group = format!("{{{}}}, {{{}}}", keys.join(", "), aggs.join(", "));
    let conds: Vec<Pushed> = pushed
        .iter()
        .find(|(x, _)| std::ptr::eq(*x, t))
        .map(|(_, c)| c.clone())
        .unwrap_or_default();
    let expr = crate::direct_query::source_query(t)?;
    let expr = expr.as_str();
    let how = Joining {
        inner: g.way == Way::Counts,
        ..Joining::default()
    };
    let text = g.after.wrap(joined_query(g, &read, pushed, &group, &how)?);

    // only a query the source runs whole: else the rows, as before
    if !runs_whole(s, model, t, &text) {
        return None;
    }
    // two visuals may send one statement and read a column of it by two names: an implicit sum as
    // the fact's own column, a measure's as a hidden one
    let names: Vec<(&str, Option<&str>)> = sent
        .iter()
        .map(|c| (c.name.as_str(), c.source_column.as_deref()))
        .collect();
    let key = key_of(s, t, &format!("{text}\n{names:?}"));
    let cached = cache(s).get(&key);
    let mut f: Arc<Fetched> = match cached {
        Some(f) => f,
        None => {
            let shape = Shape {
                fetched: &sent,
                absent: &absent,
                zero_blank: &zero_blank,
                path: "aggregate",
            };
            let f = Arc::new(run(s, model, t, expr, &text, &conds, &shape).ok()?);
            cache(s).put(key, Arc::clone(&f));
            f
        }
    };
    if !stood.is_empty() {
        f = Arc::new(periods::stand(model, g, &f, &fetched)?);
    }
    let data = &f.data;
    // a row the source did not compute as DAX does (a division by 0, a Currency out of range):
    // the rows
    for alias in &g.guards {
        let counted = data.columns.get(&alias.to_lowercase())?;
        if counted
            .values
            .cells()
            .any(|v| !matches!(v.as_ref(), CellValue::Null | CellValue::Int(0)))
        {
            return None;
        }
    }
    // MySQL's cast of a sum past 64 bits is the nearest of its bounds, which other sources refuse;
    // ClickHouse's connector gives that bound for any value of a row past them too
    let counts = |a: &&Agg| matches!(a.func, Func::Count | Func::Rows);
    for a in g
        .aggs
        .iter()
        .filter(|a| a.func == Func::Sum || (a.row.is_some() && !counts(a)))
    {
        let sums = data.columns.get(&a.target.to_lowercase())?;
        let bound = |v: &CellValue| matches!(v, CellValue::Int(i64::MIN | i64::MAX));
        if sums.values.iter().any(bound) {
            return None;
        }
    }
    for alias in &g.nans {
        let most = data.columns.get(&alias.to_lowercase())?;
        if most
            .values
            .iter()
            .any(|v| matches!(v, CellValue::Real(x) if x.is_nan()))
        {
            return None;
        }
    }
    // a fact row that reaches no row of a dimension read through another one (a chain broken at
    // some step): see [`whole`]
    let mut broken = false;
    for (j, d) in g.dims.iter().enumerate() {
        if d.keyed && d.via.is_some() {
            let key = data.columns.get(&dim_key(d.pass, j).to_lowercase())?;
            broken |= (0..data.rows).any(|r| key.codes.get(r) == Some(0));
        }
    }
    let mut data = Arc::clone(&f.data);
    if !g.levels.is_empty() {
        let (with, added) = levels::attach(s, model, g, &f, &fetched, pushed)?;
        (data, f) = (Arc::clone(&with.data), Arc::new(with));
        fetched.extend(added);
    }
    Some(Answer {
        fetched,
        f,
        data,
        broken,
    })
}

/// Dimension `d` as its source holds it, with the conditions `pushed` sends it (its key and the
/// columns the copy reads, the others blank), and how it was read. For a visual whose groups
/// break a chain of dimensions: such a fact row belongs to the blank row of every table after
/// the break, and which of the visual's groups take those rows depends on every row of those
/// tables (a row of a blank value no group names, a table's blank row), which a copy holding
/// only the rows the groups name does not reproduce; the tables read as with the rows do.
fn whole(
    s: &Session,
    model: &SemanticModel,
    d: &Dim<'_>,
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<(LiteralTable, Arc<Meta>)> {
    let cols: Vec<&Column> = std::iter::once(d.key).chain(d.cols.iter().copied()).collect();
    whole_by(s, model, d.table, &cols, pushed)
}

/// [`whole`], with the columns `cols` of dimension `t`.
fn whole_by(
    s: &Session,
    model: &SemanticModel,
    t: &Table,
    cols: &[&Column],
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<(LiteralTable, Arc<Meta>)> {
    let (data, meta) = read_held(s, model, (t, cols), pushed)?;
    let mut columns = data.columns.clone();
    for c in t
        .columns
        .iter()
        .filter(|c| c.expression.is_none() && !c.is_row_number())
    {
        if let std::collections::hash_map::Entry::Vacant(e) = columns.entry(c.name.to_lowercase()) {
            e.insert(Arc::new(
                ColData::from_stored(vec![CellValue::Null; data.rows]).ok()?,
            ));
        }
    }
    Some((LiteralTable::of(data.rows, columns), meta))
}

/// The columns `cols` of table `t` as its source holds it, with the conditions `pushed` sends it.
fn read_held(
    s: &Session,
    model: &SemanticModel,
    (t, cols): (&Table, &[&Column]),
    pushed: &[(&Table, Vec<Pushed>)],
) -> Option<(Arc<LiteralTable>, Arc<Meta>)> {
    let conds: &[Pushed] = pushed
        .iter()
        .find(|(x, _)| std::ptr::eq(*x, t))
        .map_or(&[], |(_, c)| c.as_slice());
    let mut wanted: Vec<String> = cols.iter().map(|c| c.name.clone()).collect();
    if wanted.is_empty() {
        wanted.extend(
            t.columns
                .iter()
                .find(|c| c.expression.is_none())
                .map(|c| c.name.clone()),
        );
    }
    let f = super::table(s, model, t, conds, Some(&wanted)).ok()?;
    Some((Arc::clone(&f.data), Arc::clone(&f.meta)))
}

/// Whether `t` holds its own rows here: an imported table, or one a DAX expression gives.
fn imported(model: &SemanticModel, t: &Table) -> bool {
    crate::storage_mode::table_mode(model, t) == "import"
}

/// Whether grouping fact `t` by its own columns of the relationships may do what a join cannot: a table read is related to
/// it another way, or lives elsewhere, than [`joinable`] takes.
fn worth_apart(s: &Session, model: &SemanticModel, t: &Table, read: &[&Table]) -> bool {
    let related = |d: &&&Table| !std::ptr::eq(**d, t) && flows::linked(model, t, d).is_some();
    read.iter()
        .filter(related)
        .any(|d| imported(model, d) || readable(s, model, d))
}

/// Table `d`, which the visual reads and no fact reaches, read as it is beside the groups; `None` when a filter goes
/// between the two through some relationship.
fn hold_loose<'m>(
    s: &Session,
    model: &'m SemanticModel,
    g: &mut Grouped<'m>,
    d: &'m Table,
    (facts, read): (&[&'m Table], &[&'m Table]),
) -> Option<()> {
    if facts.iter().any(|f| {
        [(f, &d), (&d, f)]
            .iter()
            .any(|(a, b)| flows::filtering(model, a).iter().any(|x| std::ptr::eq(*x, **b)))
    }) || !(imported(model, d) || readable(s, model, d))
    {
        return None;
    }
    let of: Vec<&'m Table> = read.iter().copied().chain(facts.iter().copied()).collect();
    hold(model, g, d, &of)
}

/// Table `d` read as it is, with its columns of the relationships to the tables `of`.
fn hold<'m>(model: &'m SemanticModel, g: &mut Grouped<'m>, d: &'m Table, of: &[&'m Table]) -> Option<()> {
    if !g.held.iter().any(|(x, _)| std::ptr::eq(*x, d)) {
        g.held.push((d, Vec::new()));
    }
    if !imported(model, d) {
        for (_, c) in flows::columns_to(model, d, of)? {
            g.hold(d, c);
        }
    }
    Some(())
}

/// Every table that a filter between two of the visual's may cross, but the facts, read as it is, and the fact of `g` grouped by
/// its columns of the relationships to them ([`Way::Apart`]).
fn hold_apart<'m>(
    s: &Session,
    model: &'m SemanticModel,
    g: &mut Grouped<'m>,
    (facts, read): (&[&'m Table], &[&'m Table]),
    activated: &[&'m Relationship],
) -> Option<()> {
    let of = flows::between(model, facts.iter().chain(read).copied(), activated);
    for x in &of {
        if facts.iter().any(|f| std::ptr::eq(*f, *x)) {
            continue;
        }
        if !(imported(model, x) || readable(s, model, x)) {
            return None;
        }
        hold(model, g, x, &of)?;
    }
    for (r, c) in flows::columns_to(model, g.table, &of)? {
        if r.is_active || activated.iter().any(|a| std::ptr::eq(*a, r)) {
            g.key(c);
        }
    }
    Some(())
}

/// How the source joins each dimension of `g` ([`Dim::upper`], [`Dim::cut`]), or that it is read
/// whole; how many keys each one joined has. `None`, with `why`, when one cannot be read so.
fn joins(
    s: &Session,
    model: &SemanticModel,
    g: &mut Grouped<'_>,
    why: &mut Option<&'static str>,
) -> Option<Vec<Option<usize>>> {
    let slow = runs_on(s, g.table, SLOW_JOINS);
    let mut counts: Vec<Option<usize>> = vec![None; g.dims.len()];
    // the dimensions in the order they were joined, each before those joined after it
    for j in 0..g.dims.len() {
        let d = g.dims.get(j)?;
        if d.apart {
            continue;
        }
        let upper = match text_join(s, model, d) {
            KeyJoin::Exact => false,
            KeyJoin::Upper => true,
            // text keys the source cannot match as the model does: the dimension read whole,
            // DAX relating the keys as stored
            KeyJoin::Whole => {
                if g.apart(j).is_none() {
                    *why = Some(SPELT);
                    return None;
                }
                continue;
            }
            KeyJoin::Unread => {
                *why = Some(COLLATION);
                return None;
            }
        };
        let Some(keys) = unique_key(s, model, d) else {
            *why = Some(UNIQUE);
            return None;
        };
        let d = g.dims.get_mut(j)?;
        d.upper = upper;
        d.cut = slow && keys <= MAX_READ_WHOLE;
        if let Some(x) = counts.get_mut(j) {
            *x = Some(keys);
        }
    }
    Some(counts)
}

/// The dimensions several facts share related to each by the same numbers: one is grouped without
/// its key ([`Dim::keyless`]) for every fact, by the same columns, or for none.
fn same_keys(gs: &mut [Grouped<'_>]) {
    let mut keyed: Vec<*const Table> = Vec::new();
    for d in gs.iter().flat_map(|g| g.dims.iter()) {
        let same = gs
            .iter()
            .flat_map(|g| g.dims.iter())
            .filter(|x| std::ptr::eq(x.table, d.table))
            .all(|x| {
                x.keyless
                    && std::ptr::eq(x.key, d.key)
                    && x.cols.len() == d.cols.len()
                    && x.cols.iter().zip(&d.cols).all(|(a, b)| std::ptr::eq(*a, *b))
            });
        if !same {
            keyed.push(std::ptr::from_ref(d.table));
        }
    }
    for d in gs.iter_mut().flat_map(|g| g.dims.iter_mut()) {
        d.keyless &= !keyed.contains(&std::ptr::from_ref(d.table));
    }
}

/// `o` read as the operand `read_as` gives for it.
fn read_operand(o: &mut Operand, read_as: &[(&Operand, Operand)]) {
    if let Some((_, to)) = read_as.iter().find(|(from, _)| **from == *o) {
        *o = to.clone();
    }
}

/// The operands of `c` read as `read_as` gives them.
fn read_operands(c: &mut Cond, read_as: &[(&Operand, Operand)]) {
    match c {
        Cond::In { exprs, .. } => exprs.iter_mut().for_each(|o| read_operand(o, read_as)),
        Cond::Cmp { left, .. } | Cond::Text { left, .. } => read_operand(left, read_as),
        Cond::Not(x) => read_operands(x, read_as),
        Cond::And(a, b) | Cond::Or(a, b) => {
            read_operands(a, read_as);
            read_operands(b, read_as);
        }
    }
}

/// The data of `v` from groups its DirectQuery table's source computed; `None`: the visual takes
/// the row path (`preview_dq.rs`). A visual of several passes ([`Grouped::pass`]) sends one
/// query per pass, each over the same keys, and the copy of the fact holds the groups of every
/// pass one after the other: a measure's hidden columns are blank in the other passes' groups,
/// and a relationship's column holds the joined key only in the groups of the passes that join
/// its dimension, so each measure adds up its own pass's groups, through its own relationship,
/// and a group one pass has and another lacks shows blank for the other's measures, as DAX does.
///
/// The formats of its values come from the same groups when a measure has a dynamic format string
/// (`preview_dq_formats.rs`) and the caller shows them ([`State::dq_formats`]).
pub(super) fn compute(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
    why: &mut Option<&'static str>,
) -> Option<Value> {
    if s.direct_query.allow.is_empty() || s.direct_query.rows_only {
        return each_way(s, st, model, v, applied, (limits, None), why);
    }
    if items::apply(model, v, applied) {
        *why = Some(FEATURES);
        // (the caller shows the formats, or asks for the values alone)
        if !st.dq_formats && (formats::has_any(model, v) || items::has_formats(model)) {
            return None;
        }
        let with = items::with_measures(model, v, applied)?;
        return each_way(s, st, &with, v, applied, (limits, None), why);
    }
    if !formats::has_any(model, v) {
        return each_way(s, st, model, v, applied, (limits, None), why);
    }
    *why = Some(MEASURES);
    if !st.dq_formats {
        return None;
    }
    let with = formats::with_measures(model, v)?;
    each_way(s, st, &with, v, applied, (limits, None), why)
}

/// What evaluates a query over a state that holds the groups, in place of the visual made of it ([`query`]).
type Asking<'a> = dyn FnMut(&mut State) -> Option<Value> + 'a;

/// The data of `v` by the first of [`WAYS`] that gives it; `why` says what stopped the first.
fn each_way(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
    (limits, mut ask): (&PreviewLimits, Option<&mut Asking<'_>>),
    why: &mut Option<&'static str>,
) -> Option<Value> {
    // (the first rows of an export: the first groups alone, where the source orders them)
    if ask.is_none() && having::may_cut(model, v, applied, limits) {
        let way = Way::Joined(Reading::Groups);
        let told = from_groups(s, st, model, v, applied, (limits, None, true), (way, &mut None));
        if told.is_some() {
            *why = None;
            return told;
        }
    }
    for way in WAYS {
        let mut stopped = None;
        let asking = ask.as_deref_mut();
        let told = from_groups(
            s,
            st,
            model,
            v,
            applied,
            (limits, asking, false),
            (way, &mut stopped),
        );
        if told.is_some() {
            *why = None;
            return told;
        }
        if way == Way::Joined(Reading::Groups) {
            *why = stopped;
        }
        // nothing another way changes
        if stopped.is_none_or(|w| [SECURED, FEATURES, FILTERS, LISTED, FACT, UNEVALUATED].contains(&w))
            || s.is_cancelled()
        {
            return None;
        }
    }
    None
}

fn from_groups(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
    (limits, mut ask, cut): (&PreviewLimits, Option<&mut Asking<'_>>, bool),
    (way, why): (Way, &mut Option<&'static str>),
) -> Option<Value> {
    let first = grouped(s, st, model, v, applied, (way, 0), why)?;
    let mut gs: Vec<Grouped<'_>> = Vec::with_capacity(first.passes);
    let passes = first.passes;
    gs.push(first);
    for pass in 1..passes {
        gs.push(grouped(s, st, model, v, applied, (way, pass), why)?);
    }
    let several = gs.first()?.several;
    if having::crowded(s, model, v, applied) {
        *why = Some(CROWDED);
        return None;
    }
    let pushed = pushable(s, st, model, v, applied);
    for g in &mut gs {
        let counts = joins(s, model, g, why)?;
        periods::find(s, model, g, (v, applied), &pushed);
        if (passes == 1 || several) && !s.direct_query.joined && way != Way::Counts && !cut {
            fewer_joins(s, model, g, &counts, &pushed);
        }
        slim(g);
        if !g.distinct.is_empty() {
            *why = Some(COLUMNS);
            g.counts(s, model, (v, applied), &pushed)?;
        }
    }
    // (an item changes a reference to a measure, and no aggregation of the visual's own)
    if gs
        .iter()
        .any(|g| g.parts.itemed && !(g.swaps.is_empty() && g.operands.is_empty()))
    {
        *why = Some(FEATURES);
        return None;
    }
    if several {
        same_keys(&mut gs);
    }
    let Some(mut others) = others::of(s, model, &mut gs, &pushed) else {
        *why = Some(UNTOLD);
        return None;
    };
    if let [g] = gs.as_mut_slice() {
        g.after = match cut {
            true => having::first_groups(s, model, (v, applied), g, &pushed, limits.rows_per_visual)?,
            false => having::of(s, model, v, applied, g),
        };
    } else if cut {
        return None;
    }
    let beside = |gs: &[Grouped<'_>]| {
        way != Way::Joined(Reading::Groups) && gs.iter().any(|g| super::counted::large(s, model, g.table))
    };
    if way != Way::Counts && !cut && gs.iter().any(|g| spread(s, model, g, &pushed, beside(&gs))) {
        *why = Some(SPREAD);
        return None;
    }
    *why = Some(SENT);
    let mut answers: Vec<Answer> = super::together(model, &gs, |g| answer(s, model, g, &pushed))
        .into_iter()
        .collect::<Option<_>>()?;
    // (the last of the groups sent may have others beside it in the order)
    let more = match (cut, gs.as_slice(), answers.as_mut_slice()) {
        (true, [g], [a]) => having::those_before_the_last(g, a, limits.rows_per_visual)?,
        _ => false,
    };
    // a list under a filter on a measure leaves out the member of the rows without a match (`listed_with_values`), which
    // only the key tells from a row whose columns are blank
    let list = v
        .fields
        .iter()
        .all(|b| matches!(b.field, FieldRef::Column { .. }));
    if list && !plan(applied).values.is_empty() {
        let mut unsure: Vec<*const Table> = Vec::new();
        for (g, a) in gs.iter().zip(&answers) {
            for (j, d) in g.dims.iter().enumerate() {
                if d.keyless && blank_group(d, j, &a.data)? {
                    unsure.push(std::ptr::from_ref(d.table));
                }
            }
        }
        if !unsure.is_empty() {
            for d in gs.iter_mut().flat_map(|g| g.dims.iter_mut()) {
                d.keyless &= !unsure.contains(&std::ptr::from_ref(d.table));
            }
            if let [g] = gs.as_mut_slice() {
                g.after = having::of(s, model, v, applied, g);
            }
            if way != Way::Counts && gs.iter().any(|g| spread(s, model, g, &pushed, beside(&gs))) {
                *why = Some(SPREAD);
                return None;
            }
            answers = super::together(model, &gs, |g| answer(s, model, g, &pushed))
                .into_iter()
                .collect::<Option<_>>()?;
        }
    }
    // the facts: the table every pass groups, or each pass's own
    let mut facts: Vec<&Table> = Vec::new();
    for g in &gs {
        if !facts.iter().any(|x| std::ptr::eq(*x, g.table)) {
            facts.push(g.table);
        }
    }
    let mut copy = model.clone();
    crate::storage_mode::settle(&mut copy);
    // (an inactive one would still give a blank row)
    others.left_out.sort_unstable();
    for i in others.left_out.iter().rev() {
        if *i < copy.relationships.len() {
            copy.relationships.remove(*i);
        }
    }
    for t in &facts {
        // the copied fact: the columns some pass returns, then the model's others (blank)
        let mut columns: Vec<Column> = Vec::new();
        let returned = gs.iter().zip(&answers).filter(|(g, _)| std::ptr::eq(g.table, *t));
        for c in returned.flat_map(|(_, a)| a.fetched.iter()).chain(
            t.columns
                .iter()
                .filter(|c| c.expression.is_none() && !c.is_row_number()),
        ) {
            if !columns.iter().any(|x| x.name == c.name) {
                columns.push(c.clone());
            }
        }
        let at = model.tables.iter().position(|x| std::ptr::eq(x, *t))?;
        let ct = copy.tables.get_mut(at)?;
        ct.columns = columns;
        let own = gs.iter().filter(|g| std::ptr::eq(g.table, *t));
        for (name, expr) in own.flat_map(|g| g.added.iter()) {
            ct.measures.push(Measure {
                name: name.clone(),
                expression: expr.clone(),
                is_hidden: true,
                ..Measure::default()
            });
        }
    }
    let edits: Vec<&(usize, String)> = gs.iter().flat_map(|g| g.leaves.iter()).collect();
    for (name, expr) in gs.first()?.parts.rewritten(&edits)? {
        for m in copy.tables.iter_mut().flat_map(|x| x.measures.iter_mut()) {
            if m.name == name {
                m.expression = expr.clone();
            }
        }
    }
    items::put_back(&mut copy);
    // a Dual dimension is read like a DirectQuery one: from what the source sent
    for d in gs.iter().flat_map(|g| g.dims.iter()) {
        let i = model.tables.iter().position(|x| std::ptr::eq(x, d.table))?;
        for p in &mut copy.tables.get_mut(i)?.partitions {
            p.mode = Some("directQuery".into());
        }
    }
    // each dimension's rows the groups name, from every pass that joins it; a dimension the
    // visual reads as the source holds it when a chain breaks ([`whole`])
    let broken = answers.iter().any(|a| a.broken);
    // (facts may be related to a dimension by other columns of it)
    let mut every: Vec<(&Table, Vec<&Column>)> = Vec::new();
    for d in gs.iter().flat_map(|g| &g.dims) {
        let at = match every.iter().position(|(t, _)| std::ptr::eq(*t, d.table)) {
            Some(at) => at,
            None => {
                every.push((d.table, Vec::new()));
                every.len() - 1
            }
        };
        let cols = &mut every.get_mut(at)?.1;
        for c in std::iter::once(d.key).chain(d.cols.iter().copied()) {
            if !cols.iter().any(|x| std::ptr::eq(*x, c)) {
                cols.push(c);
            }
        }
    }
    let whole = |d: &Dim<'_>| {
        let (_, cols) = every.iter().find(|(t, _)| std::ptr::eq(*t, d.table))?;
        whole_by(s, model, d.table, cols, &pushed)
    };
    let mut dims: Vec<(usize, LiteralTable)> = Vec::new();
    let mut read_whole: Vec<(String, Arc<Meta>)> = Vec::new();
    for (g, a) in gs.iter().zip(answers.iter_mut()) {
        for (j, d) in g.dims.iter().enumerate() {
            let i = model.tables.iter().position(|x| std::ptr::eq(x, d.table))?;
            if d.keyless {
                let held = if g.strict {
                    None
                } else {
                    let (rows, meta) = whole(d)?;
                    read_whole.push((d.table.name.to_lowercase(), meta));
                    Some(rows)
                };
                let (data, rows) = numbered(model, d, j, &a.data, held.as_ref())?;
                a.data = Arc::new(data);
                // several facts: numbered from the dimension's rows, the same for each
                if !dims.iter().any(|(x, _)| *x == i) {
                    dims.push((i, rows));
                }
                continue;
            }
            // a many-to-many dimension is always read so ([`relation_many`])
            // a value outside the groups may be a dimension row's no group names
            let rows = if ((broken || !g.strict) && d.keyed) || d.apart {
                if dims.iter().any(|(x, _)| *x == i) {
                    continue;
                }
                let (rows, meta) = whole(d)?;
                read_whole.push((d.table.name.to_lowercase(), meta));
                rows
            } else {
                dim_rows(d, j, &a.data)?
            };
            match dims.iter_mut().find(|(x, _)| *x == i) {
                Some((_, have)) => *have = union_rows(have, &rows, &d.key.name.to_lowercase())?,
                None => dims.push((i, rows)),
            }
        }
    }
    let mut iso = isolated(st);
    // the tables read as they are (an imported one is the session's own)
    let mut held: Vec<(usize, &[&Column])> = Vec::new();
    for (t, cols) in gs
        .iter()
        .flat_map(|g| &g.held)
        .filter(|(t, _)| !imported(model, t))
    {
        let i = model.tables.iter().position(|x| std::ptr::eq(x, *t))?;
        match held.iter_mut().find(|(x, _)| *x == i) {
            // (every fact's reading names the columns the visual reads of it; the relationships' are the same)
            Some((_, have)) if have.len() < cols.len() => *have = cols,
            Some(_) => {}
            None => held.push((i, cols)),
        }
    }
    for (i, cols) in held {
        let t = model.tables.get(i)?;
        let (rows, meta) = read_held(s, model, (t, cols), &pushed)?;
        read_whole.push((t.name.to_lowercase(), meta));
        iso.dq_columns.insert(
            t.name.to_lowercase(),
            cols.iter().map(|c| c.name.clone()).collect(),
        );
        let ct = copy.tables.get_mut(i)?;
        for p in &mut ct.partitions {
            p.mode = Some("directQuery".into());
        }
        iso.literal
            .insert(ct.name.to_lowercase(), (literal_key(ct), Ok(rows)));
    }
    for x in &others.blank {
        let rows = Arc::new(others::blank_row(x)?);
        iso.literal
            .insert(x.name.to_lowercase(), (literal_key(x), Ok(rows)));
    }
    for t in &facts {
        let parts: Vec<&Arc<LiteralTable>> = gs
            .iter()
            .zip(&answers)
            .filter(|(g, _)| std::ptr::eq(g.table, *t))
            .map(|(_, a)| &a.data)
            .collect();
        let data = match parts.as_slice() {
            [data] => Arc::clone(data),
            _ => Arc::new(stacked(&parts.iter().map(|d| &***d).collect::<Vec<_>>())?),
        };
        let own = || gs.iter().zip(&answers).filter(|(g, _)| std::ptr::eq(g.table, *t));
        let data = if matches!(way, Way::Counts | Way::Joined(Reading::Groups)) {
            data
        } else {
            // a column the groups do not hold is missing, not blank: an evaluation that asks for it is void
            let mut has: HashSet<String> = HashSet::new();
            for (g, a) in own() {
                has.extend(a.fetched.iter().map(|c| c.name.to_lowercase()));
                let related = g.dims.iter().filter(|d| d.keyed && d.after.is_none());
                has.extend(related.map(|d| d.fk.name.to_lowercase()));
            }
            let columns = data.columns.iter().filter(|(n, _)| has.contains(*n));
            let columns = columns.map(|(n, c)| (n.clone(), Arc::clone(c))).collect();
            iso.dq_columns
                .insert(t.name.to_lowercase(), has.into_iter().collect());
            Arc::new(LiteralTable::of(data.rows, columns))
        };
        let numbers: Vec<String> = own().filter_map(|(g, _)| g.counted.clone()).collect();
        let data = if numbers.is_empty() {
            data
        } else {
            let once = own().flat_map(|(g, _)| g.aggs.iter().map(|a| a.target.clone()));
            Arc::new(super::counted::repeated(
                &data,
                &numbers,
                &once.collect::<Vec<_>>(),
            )?)
        };
        let at = model.tables.iter().position(|x| std::ptr::eq(x, *t))?;
        iso.literal.insert(
            t.name.to_lowercase(),
            (literal_key(copy.tables.get(at)?), Ok(data)),
        );
    }
    for (i, rows) in dims {
        let dt = copy.tables.get(i)?;
        iso.literal
            .insert(dt.name.to_lowercase(), (literal_key(dt), Ok(Arc::new(rows))));
    }
    // a table stored here too (Dual), whose rows come from its source: those the roles keep, asked for with their condition
    if let Some(sec) = iso.security.take() {
        let of_source = |t: &&Table| {
            let rows = sec.rows_of(&t.name);
            let restricted = rows.is_ok_and(|r| r.is_some_and(|r| !r.is_all()));
            let asked = t.partitions.iter().any(|p| {
                let m = p.expression.as_deref();
                m.is_some_and(|m| m.contains(super::ROLE_ROWS))
            });
            restricted && asked
        };
        let held = gs.iter().flat_map(|g| &g.held).map(|(t, _)| *t);
        let read = gs.iter().flat_map(|g| &g.dims).map(|d| d.table);
        let read = read.chain(held.filter(|t| !imported(model, t)));
        let read: HashSet<String> = read.filter(of_source).map(|t| t.name.to_lowercase()).collect();
        iso.security = match sec.is_beside() && !read.is_empty() {
            true => sec.but(&read).map(Arc::new),
            false => Some(sec),
        };
    }
    iso.dq_model = Some(Arc::new(copy));
    // implicit averages and counts: their fields read the hidden measures
    let swaps: Vec<(&Table, &Swap)> = gs
        .iter()
        .flat_map(|g| g.swaps.iter().map(move |sw| (g.table, sw)))
        .collect();
    let swapped;
    let visual = if swaps.is_empty() {
        v
    } else {
        let mut w = v.clone();
        for (t, sw) in &swaps {
            let b = w.fields.get_mut(sw.field)?;
            b.field = FieldRef::Measure {
                table: t.name.clone(),
                measure: sw.measure.clone(),
            };
        }
        // it sorts by the same fields
        for x in w
            .visual_extra
            .get_mut("query")
            .and_then(|q| q.pointer_mut("/sortDefinition/sort"))
            .and_then(Value::as_array_mut)
            .into_iter()
            .flatten()
        {
            let by = bicraft_report::query::field_ref(x.get("field"));
            if let Some((_, sw)) = swaps.iter().find(|(_, sw)| {
                v.fields
                    .get(sw.field)
                    .is_some_and(|b| crate::refs::same_field(&b.field, &by))
            }) && let Some(b) = w.fields.get(sw.field)
            {
                x["field"] = bicraft_report::query::field_json(&b.field);
            }
        }
        swapped = w;
        &swapped
    };
    // and the filters on them
    let read_as: Vec<(&Operand, Operand)> = gs
        .iter()
        .flat_map(|g| g.operands.iter().map(move |o| (g.table, o)))
        .map(|(t, (o, measure))| {
            let table = t.name.clone();
            let name = measure.clone();
            (o, Operand::Measure { table, name })
        })
        .collect();
    let replaced;
    let applied = if read_as.is_empty() {
        applied
    } else {
        let mut a = applied.clone();
        for it in &mut a.items {
            match it {
                Item::Cond(c) => read_operands(c, &read_as),
                Item::TopN(t) => read_operand(&mut t.by, &read_as),
            }
        }
        replaced = a;
        &replaced
    };
    // the values may be too many one by one, and not all at once
    let answered = |d: &Value| d.get("status").and_then(Value::as_str) == Some("ok");
    *why = Some(UNEVALUATED);
    let mut evaluated = |iso: &mut State| match ask.as_deref_mut() {
        Some(ask) => match ask(iso) {
            Some(d) => (d, true),
            None => (Value::Null, false),
        },
        None => {
            let d = compute_visual(s, iso, visual, applied, limits);
            let ok = answered(&d);
            (d, ok)
        }
    };
    let (mut d, mut ok) = evaluated(&mut iso);
    // too many cells one by one: all at once, which may read a table no measure filters (none
    // here activates a relationship, so the tables filtered are held)
    if !ok
        && gs
            .iter()
            .flat_map(|g| &g.parts.leaves)
            .all(|l| l.simple.activates.is_none())
    {
        iso.dq_groups = true;
        (d, ok) = evaluated(&mut iso);
    }
    if iso.dq_short {
        // (a function that reads whole rows: each is needed)
        return None;
    }
    if !ok {
        return None;
    }
    if more {
        // (groups without a value are no row: too few of the others may be left)
        let o = d.as_object_mut()?;
        if o.get("rows")?.as_array()?.len() < limits.rows_per_visual {
            return None;
        }
        o.insert("truncated".into(), json!(true));
        o.insert("total_rows".into(), Value::Null);
        o.insert("total_rows_over".into(), json!(limits.rows_per_visual));
    }
    *why = None;
    if formats::has_any(model, v) || (gs.first()?.parts.itemed && items::has_formats(model)) {
        super::super::general::formats::add(s, &mut iso, visual, applied, limits, &mut d);
        formats::settle(&mut d);
    }
    // the swapped fields keep their name, kind and type
    for (_, sw) in &swaps {
        let shown = v.fields.get(sw.field).and_then(|b| b.display_name.clone());
        if let Some(c) = d.get_mut("columns").and_then(|c| c.get_mut(sw.field)) {
            c["name"] = json!(shown.unwrap_or_else(|| sw.label.clone()));
            c["kind"] = json!("aggregation");
            c["data_type"] = json!(sw.data_type);
        }
    }
    let mut metas = std::collections::HashMap::new();
    let mut used = iso.dq_used.clone();
    used.retain(|t| !others.blank.iter().any(|x| x.name.same_name(t)));
    for t in &facts {
        // one note for every pass's statement
        let of: Vec<(&Grouped<'_>, &Meta)> = gs
            .iter()
            .zip(&answers)
            .filter(|(g, _)| std::ptr::eq(g.table, *t))
            .map(|(g, a)| (g, &*a.f.meta))
            .collect();
        let mut filters: Vec<String> = Vec::new();
        for f in of.iter().flat_map(|(_, m)| m.filters.iter()) {
            if !filters.contains(f) {
                filters.push(f.clone());
            }
        }
        let meta = Arc::new(Meta {
            connectors: of.first()?.1.connectors.clone(),
            queries: of.iter().flat_map(|(_, m)| m.queries.iter().cloned()).collect(),
            rows: of.iter().map(|(_, m)| m.rows).sum(),
            millis: of.iter().fold(0u64, |n, (_, m)| n.saturating_add(m.millis)),
            filters,
            path: "aggregate",
            read_at: of.iter().map(|(_, m)| m.read_at).min().unwrap_or_default(),
        });
        for name in std::iter::once(*t)
            .chain(of.iter().flat_map(|(g, _)| g.dims.iter()).map(|d| d.table))
            .map(|x| x.name.to_lowercase())
        {
            metas.entry(name.clone()).or_insert_with(|| Arc::clone(&meta));
            used.insert(name);
        }
    }
    metas.extend(read_whole);
    note(s, model, &mut d, &used, &metas, None);
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// [`iterator_of`] of the text `expr`.
    fn iterator(expr: &str) -> Option<Simple> {
        let (Some(e), diags) = bicraft_dax::parse_expression(expr) else {
            return None;
        };
        if !diags.is_empty() {
            return None;
        }
        iterator_of(&e)
    }

    /// The evaluator's iterators over rows `a / b` (0 divisors: +∞, -∞, NaN for 0 / 0, both
    /// infinities) are what [`infinite`] gives from the finite rows' aggregate and the counts by
    /// sign, each written as text (`inf`, `-inf`, `NaN`, a number, blank), which keeps them apart.
    #[test]
    fn iterators_of_infinities_are_computed_from_their_counts() {
        let sets: &[&[(i64, i64)]] = &[
            &[(3, 2), (1, 4)],
            &[(3, 0), (1, 4)],
            &[(-3, 0), (1, 4), (5, 2)],
            &[(3, 0), (-3, 0), (1, 4)],
            &[(0, 0), (1, 4)],
            &[(3, 0)],
            &[(-3, 0), (-1, 0)],
            &[(0, 0), (3, 0)],
        ];
        let mut s = crate::Session::new();
        s.execute("model.new", &json!({"name": "Inf"})).unwrap();
        let text = |s: &mut crate::Session, e: &str| {
            let q = format!("EVALUATE ROW(\"x\", ({e}) & \"\")");
            s.execute("dax.evaluate", &json!({ "query": q })).unwrap()["results"].to_string()
        };
        let mut seen = String::new();
        for rows in sets {
            let cells: Vec<String> = rows.iter().map(|(a, b)| format!("{{{a}, {b}}}")).collect();
            let t = format!(
                "DATATABLE(\"a\", INTEGER, \"b\", INTEGER, {{{}}})",
                cells.join(", ")
            );
            let count = |keep: fn(i64) -> bool| {
                let n = rows.iter().filter(|(a, b)| *b == 0 && keep(*a)).count();
                if n == 0 {
                    "BLANK()".to_string()
                } else {
                    n.to_string()
                }
            };
            let (pos, neg, nan) = (count(|a| a > 0), count(|a| a < 0), count(|a| a == 0));
            for func in ["SUM", "AVERAGE", "COUNT", "MIN", "MAX"] {
                // a NaN in a minimum or a maximum takes the visual to the rows
                if matches!(func, "MIN" | "MAX") && nan != "BLANK()" {
                    continue;
                }
                let want = text(&mut s, &format!("{func}X({t}, [a] / [b])"));
                let finite = format!("{func}X(FILTER({t}, [b] <> 0), [a] / [b])");
                let got = text(&mut s, &infinite(func, &finite, &pos, &neg, &nan).unwrap());
                assert_eq!(got, want, "{func} {rows:?}");
                seen.push_str(&want);
            }
        }
        for v in ["\"inf\"", "\"-inf\"", "\"NaN\""] {
            assert!(seen.contains(v), "{v}: {seen}");
        }
    }

    /// The dimensions that add the fewest groups are read whole first, those past the bound joined.
    #[test]
    fn dimensions_are_read_whole_while_the_groups_stay_few() {
        let adds = [(2, 2.0), (0, 50.0), (1, 365.0)];
        assert_eq!(splits(21.0, &adds, 41.0), Vec::<usize>::new());
        assert_eq!(splits(21.0, &adds, 10_000.0), [2, 0]);
        assert_eq!(splits(21.0, &adds, 1_000_000.0), [2, 0, 1]);
    }

    /// Grouping is for fewer groups than rows: many rows over few combinations, not few rows over
    /// many, whatever the number of combinations past the rows.
    #[test]
    fn groups_as_many_as_the_rows_are_told_apart() {
        for rows in [2e6, 5e6, 1e9] {
            assert!(!few_per_group(rows / 100.0, rows));
            assert!(few_per_group(rows, rows));
            assert!(few_per_group(rows * 1e6, rows));
        }
    }

    #[test]
    fn simple_measures_are_read_and_anything_else_is_not() {
        let s = |f: &str, t: &str, c: Option<&str>| Simple {
            func: f.into(),
            table: t.into(),
            column: c.map(str::to_string),
            row: None,
            bare: false,
            activates: None,
            over: Vec::new(),
        };
        assert_eq!(
            simple(" sum ( Orders[AMOUNT] ) "),
            Some(s("SUM", "Orders", Some("AMOUNT")))
        );
        assert_eq!(simple("COUNTROWS('My ''T')"), Some(s("COUNTROWS", "My 'T", None)));
        assert_eq!(simple("MAX('T'[a]]b])"), Some(s("MAX", "T", Some("a]b"))));
        for e in [
            "SUM(Orders[AMOUNT]) + 1",
            "SUM(Orders[A]) - SUM(Orders[B])",
            "CALCULATE(SUM(Orders[A]))",
            "SUM(Orders[A] )x",
            "SUM([A])",
            "SUM('Orders)",
            "SUM(Orders[a]b])",
            "",
            "(",
        ] {
            assert_eq!(simple(e), None, "{e}");
        }
    }

    #[test]
    fn iterators_are_read_as_a_column_or_a_row_expression() {
        let it = |f: &str, t: &str, c: &str, bare: bool| Simple {
            func: f.into(),
            table: t.into(),
            column: Some(c.into()),
            row: None,
            bare,
            activates: None,
            over: Vec::new(),
        };
        assert_eq!(
            iterator("MINX(Sales, Sales[Qty])"),
            Some(it("MIN", "Sales", "Qty", false))
        );
        assert_eq!(
            iterator("countx('My T', [a])"),
            Some(it("COUNT", "My T", "a", true))
        );
        let row = |e: &str| iterator(e).and_then(|s| s.row.map(|r| (s.func, s.table, r.1.is_some())));
        assert_eq!(
            row("SUMX(Sales, Sales[Qty] * Sales[Price])"),
            Some(("SUM".into(), "Sales".into(), false))
        );
        assert_eq!(
            row("AVERAGEX(FILTER(Sales, Sales[Qty] > 1), Sales[Qty])"),
            Some(("AVERAGE".into(), "Sales".into(), true))
        );
        for e in [
            "PRODUCTX(Sales, Sales[Qty] * Sales[Price])",
            "SUMX(Sales, Sales[Qty] * Sales[Price]) + 1",
            "SUMX(FILTER(ALL(Sales), Sales[Qty] > 1), Sales[Qty])",
            "SUMX(VALUES(Sales[Qty]), Sales[Qty])",
            "SUMX(Sales, Sales[Qty] * Sales[Price]",
        ] {
            assert_eq!(iterator(e), None, "{e}");
        }
    }
}
