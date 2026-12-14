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
//! A column of another table (a dimension) is read through a join: the dimension must be a
//! DirectQuery or Dual table of the same connection, on the one side of an active,
//! single-direction, many-to-one relationship from the fact on whole-number keys. Its query is
//! joined (`Table.NestedJoin` + `Table.ExpandTableColumn`, a `LEFT JOIN` at the source) on its
//! rows whose key is not null, and its key and the columns the visual reads become group keys.
//! The copy of the model then holds, for the dimension, one row per key the groups name, and
//! for the fact the groups with its relationship column holding the dimension's key (blank when
//! no dimension row matched, so those rows go to the blank member, as with the rows). A
//! dimension only an iterator's `RELATED` reads is joined the same way for its values, but is not
//! a group key: the copy holds no row of it. Such a dimension may also be reached through middle
//! tables (fact → m1 → … → dimension, up to five such relationships, the only path between the
//! fact and the dimension through relationships active or not): each table is joined after the
//! one before it, on that table's joined column, so a missing row at any step gives a blank, as
//! `RELATED` does.
//!
//! The visual runs on a state of its own over a copy of the model whose tables have those
//! columns (`State::dq_model`), so nothing of the session sees the groups as the tables' rows.
//! Any other visual, a query the source would not run whole (a key of a non-binary collation,
//! tables of two connections, …) or a failing grouped query takes the row path of
//! `preview_dq.rs`.

use std::collections::HashSet;
use std::sync::Arc;

use bicraft_data::CellValue;
use bicraft_model::{Column, DataType, Measure, SemanticModel, Table};
use bicraft_report::{FieldRef, Visual};
use serde_json::{Value, json};

use super::super::filters::{Applied, Item, Operand};
use super::super::store::{ColData, LiteralTable, literal_key, model_table};
use super::super::{PreviewLimits, State, compute_visual, field_params, format, plan, sparks, viscalc};
use super::{
    Fetched, Pushed, Shape, cache, computed_over, isolated, key_of, m_text, note, options, pushable, run,
    wrap,
};
use crate::Session;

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
}

/// `SUMX(table, e)` or `SUMX(FILTER(table, c), e)` (also `MINX`, `MAXX`, `COUNTX`,
/// `AVERAGEX`), read as the matching aggregate of `e`: of a column of the table (qualified or
/// not) when `e` is one and there is no filter, else of the row expression (bound by
/// `row::bind`).
fn iterator(expr: &str) -> Option<Simple> {
    use bicraft_dax::ast::Expr;
    let (Some(Expr::Call { name, args, .. }), diags) = bicraft_dax::parse_expression(expr) else {
        return None;
    };
    if !diags.is_empty() {
        return None;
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
        });
    }
    Some(Simple {
        func: func.to_string(),
        table: table.clone(),
        column: None,
        row: Some(Box::new((body.clone(), filter))),
        bare: false,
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
    })
}

/// `'table'[column]` in DAX.
fn dax_ref(table: &str, column: &str) -> String {
    format!("'{}'[{}]", table.replace('\'', "''"), column.replace(']', "]]"))
}

fn numeric(t: DataType) -> bool {
    matches!(t, DataType::Int64 | DataType::Double | DataType::Decimal)
}

/// A table the fact reaches through a many-to-one relationship, joined at the source, or
/// through a chain of them (`via`).
struct Dim<'m> {
    table: &'m Table,
    /// The relationship's column (many side: the fact's, or the table's before it in a chain)
    /// and the dimension's key (one side).
    fk: &'m Column,
    key: &'m Column,
    /// For a dimension reached through a table joined before it: the grouped query's
    /// column holding that table's `fk`, the join's left key (else the fact's `fk`).
    via: Option<String>,
    /// Whether the visual reads the dimension: its key and `cols` are group keys, and the copy
    /// holds its rows. Otherwise only iterators' `RELATED` read it (`vals`).
    keyed: bool,
    /// The dimension's other data columns the visual reads.
    cols: Vec<&'m Column>,
    /// The dimension's columns iterators read with `RELATED`, joined but not group keys.
    vals: Vec<&'m Column>,
}

impl<'m> Dim<'m> {
    fn col(&mut self, c: &'m Column) {
        if !std::ptr::eq(c, self.key) && !self.cols.iter().any(|x| std::ptr::eq(*x, c)) {
            self.cols.push(c);
        }
    }

    /// The grouped query's column of `c`, the `j`-th dimension's: one the join reads already
    /// (each is joined once), else a `RELATED` column added to it.
    fn joined(&mut self, j: usize, c: &'m Column) -> String {
        if self.keyed && std::ptr::eq(c, self.key) {
            return dim_key(j);
        }
        if let Some(k) = self.cols.iter().position(|x| std::ptr::eq(*x, c)) {
            return dim_col(j, k);
        }
        let k = match self.vals.iter().position(|x| std::ptr::eq(*x, c)) {
            Some(k) => k,
            None => {
                self.vals.push(c);
                self.vals.len() - 1
            }
        };
        dim_val(j, k)
    }
}

/// The group column of dimension `j`'s key, and of its `k`-th column.
fn dim_key(j: usize) -> String {
    format!("bicraft_dq_d{j}_key")
}

fn dim_col(j: usize, k: usize) -> String {
    format!("bicraft_dq_d{j}_{k}")
}

/// The joined column of dimension `j`'s `k`-th `RELATED` column.
fn dim_val(j: usize, k: usize) -> String {
    format!("bicraft_dq_d{j}_v{k}")
}

/// An implicit aggregation of the visual answered by a hidden measure of the copy.
struct Swap {
    field: usize,
    measure: String,
    label: String,
    data_type: &'static str,
}

/// What a visual needs of its DirectQuery table, grouped.
struct Grouped<'m> {
    table: &'m Table,
    /// Data columns of `table` the groups are keyed by.
    keys: Vec<&'m Column>,
    aggs: Vec<Agg>,
    /// Measures rewritten over the aggregate columns: (name, new expression).
    measures: Vec<(String, String)>,
    /// Hidden measures added to the copy: (name, expression).
    added: Vec<(String, String)>,
    swaps: Vec<Swap>,
    dims: Vec<Dim<'m>>,
    /// Source columns of the fact the row expressions read.
    reads: Vec<String>,
    /// Hidden aggregate columns counting the rows whose row expression the source would not
    /// compute as DAX does (`row::Bound::guards`): any count takes the visual to the rows.
    guards: Vec<String>,
}

impl<'m> Grouped<'m> {
    fn key(&mut self, c: &'m Column) {
        if !self.keys.iter().any(|k| std::ptr::eq(*k, c)) {
            self.keys.push(c);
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
        let alias = format!("bicraft_dq_{}", self.aggs.len());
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
        let alias = format!("bicraft_dq_{}", self.aggs.len());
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

    /// `c` read as the groups' `func` of it (an implicit aggregation of the visual).
    fn implicit(&mut self, func: Func, c: &Column) -> Option<()> {
        if let Some(a) = self.aggs.iter().find(|a| a.target == c.name) {
            return (a.func == func).then_some(());
        }
        let alias = format!("bicraft_dq_{}", self.aggs.len());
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

    /// Field `field` (an implicit aggregation labelled `label`) answered by a hidden measure
    /// `expr` of the copy.
    fn swap(&mut self, field: usize, expr: String, label: String, data_type: &'static str) {
        let measure = format!("bicraft_dq_m{}", self.added.len());
        self.added.push((measure.clone(), expr));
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

/// A data column of `t` by name (case-insensitive).
fn data_column<'m>(t: &'m Table, name: &str) -> Option<&'m Column> {
    t.columns
        .iter()
        .find(|c| c.expression.is_none() && c.name.eq_ignore_ascii_case(name))
}

/// The columns of the one active, single-direction, many-to-one relationship from `fact` to
/// `dim` on whole numbers: (the fact's column, the dimension's key).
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
        if backward || !many_to_one || !single || found.is_some() {
            return None;
        }
        let fk = data_column(fact, &r.from_column)?;
        let key = data_column(dim, &r.to_column)?;
        if fk.data_type != DataType::Int64 || key.data_type != DataType::Int64 {
            return None;
        }
        found = Some((fk, key));
    }
    found
}

/// Whether `d` can be read with the fact: a DirectQuery or Dual table the session runs, not
/// computed over another table.
fn readable(s: &Session, model: &SemanticModel, d: &Table) -> bool {
    let mode = crate::storage_mode::table_mode(model, d);
    (mode == "directQuery" || mode == "dual")
        && crate::direct_query::runnable(s, d).is_ok()
        && !computed_over(model, d)
}

/// Dimension `d` of fact `t`, when it can be joined at the source: a DirectQuery table, or a
/// Dual one (read from the source with the fact), on the one side of [`relation`]. `keyed`: the
/// visual reads it.
fn joinable<'m>(
    s: &Session,
    model: &'m SemanticModel,
    t: &'m Table,
    d: &'m Table,
    keyed: bool,
) -> Option<Dim<'m>> {
    if !readable(s, model, d) {
        return None;
    }
    let (fk, key) = relation(model, t, d)?;
    Some(Dim {
        table: d,
        fk,
        key,
        via: None,
        keyed,
        cols: Vec::new(),
        vals: Vec::new(),
    })
}

/// The most relationships a `RELATED` column is followed through at the source (fact → d1 → … →
/// dN); a longer chain reads the rows.
const MAX_HOPS: usize = 5;

/// The tables through which fact `t` reaches `d` in [`relation`]s (`t` → m1 → … → `d`, `d` last),
/// at most [`MAX_HOPS`] of them, when that chain is the only path between `t` and `d` through
/// relationships, active or not, in either direction; `None` for no such chain or another path
/// (an ambiguous one). The path is the only one when no relationship but its own links each step's
/// two tables through the rest of the model.
fn chain<'m>(model: &'m SemanticModel, t: &'m Table, d: &'m Table) -> Option<Vec<&'m Table>> {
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
    // breadth-first over the relationships `relation` follows: (table, the one before, steps)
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
            if relation(model, at, b).is_some() {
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

/// The grouping `v` needs, when it can be answered from groups of one DirectQuery table and the
/// dimensions it reaches.
fn grouped<'m>(
    s: &Session,
    st: &State,
    model: &'m SemanticModel,
    v: &Visual,
    applied: &Applied,
) -> Option<Grouped<'m>> {
    if st.security.is_some()
        || s.direct_query.allow.is_empty()
        || s.direct_query.rows_only
        || v.fields.is_empty()
    {
        return None;
    }
    // what reads more than the values of the visual's own cells
    if model
        .tables
        .iter()
        .any(|t| t.extra.get("calculationGroup").is_some())
        || v.visual_type.as_deref() == Some("decompositionTreeVisual")
        || v.fields.iter().any(|f| f.show_as.is_some())
        || sparks::split(v).is_some()
        || viscalc::split(v).is_some()
        || format::Rules::of(v, Some(model)).fields().next().is_some()
        || !crate::visual_extras::error_bars(v).is_empty()
        || field_params::expand(model, v, applied).is_some()
    {
        return None;
    }
    let p = plan(applied);
    if !p.values.is_empty() {
        return None;
    }
    // the measures the visual may evaluate (named anywhere in it), each a simple aggregate
    let text = serde_json::to_string(v).unwrap_or_default();
    let mut measures: Vec<(&str, Simple)> = Vec::new();
    for m in model.tables.iter().flat_map(|t| t.measures.iter()) {
        let quoted = serde_json::to_string(&m.name).unwrap_or_default();
        if text.contains(&quoted) {
            if m.extra.get("formatStringDefinition").is_some() {
                return None;
            }
            let s = simple(&m.expression).or_else(|| iterator(&m.expression))?;
            // `[a]` names a measure before a column: such a name is not read as a column
            let named = |c: &str| {
                model
                    .tables
                    .iter()
                    .flat_map(|t| t.measures.iter())
                    .any(|x| x.name.eq_ignore_ascii_case(c))
            };
            if s.bare && s.column.iter().any(|c| named(c)) {
                return None;
            }
            measures.push((m.name.as_str(), s));
        }
    }
    // the fact: the one table every aggregation and measure reads
    let mut fact: Option<&'m Table> = None;
    let mut one = |t: &'m Table| -> Option<()> {
        match fact {
            Some(x) if !std::ptr::eq(x, t) => None,
            _ => {
                fact = Some(t);
                Some(())
            }
        }
    };
    for f in &v.fields {
        match &f.field {
            FieldRef::Aggregation { table, .. } => one(model_table(model, table)?)?,
            FieldRef::Other { .. } => return None,
            _ => {}
        }
    }
    for (_, m) in &measures {
        one(model_table(model, &m.table)?)?;
    }
    // every table the visual reads
    let mut read: Vec<&'m Table> = Vec::new();
    let mut add = |name: &str| -> Option<()> {
        let t = model_table(model, name)?;
        if !read.iter().any(|x| std::ptr::eq(*x, t)) {
            read.push(t);
        }
        Some(())
    };
    for f in &v.fields {
        if let FieldRef::Column { table, .. } | FieldRef::Aggregation { table, .. } = &f.field {
            add(table)?;
        }
    }
    for (_, m) in &measures {
        add(&m.table)?;
    }
    for it in &p.items {
        let Item::Cond(c) = it else { return None };
        for o in c.operands() {
            let Operand::Col { table, .. } = o else {
                return None;
            };
            add(table)?;
        }
    }
    let t = match (fact, read.as_slice()) {
        (Some(t), _) => t,
        (None, [t]) => *t,
        _ => return None,
    };
    if !crate::storage_mode::is_direct_query(model, t)
        || crate::direct_query::runnable(s, t).is_err()
        || computed_over(model, t)
    {
        return None;
    }
    let mut g = Grouped {
        table: t,
        keys: Vec::new(),
        aggs: Vec::new(),
        measures: Vec::new(),
        added: Vec::new(),
        swaps: Vec::new(),
        dims: Vec::new(),
        reads: Vec::new(),
        guards: Vec::new(),
    };
    for d in read.iter().copied().filter(|x| !std::ptr::eq(*x, t)) {
        g.dims.push(joinable(s, model, t, d, true)?);
    }
    // a column of the fact is a key; one of a dimension a column of its join
    let column = |g: &mut Grouped<'m>, table: &str, name: &str| -> Option<()> {
        let tt = model_table(model, table)?;
        let c = data_column(tt, name)?;
        let by = c.sort_by_column.as_deref().map(|b| data_column(tt, b));
        if std::ptr::eq(tt, t) {
            g.key(c);
            if let Some(b) = by {
                g.key(b?);
            }
        } else {
            let d = g.dims.iter_mut().find(|d| std::ptr::eq(d.table, tt))?;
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
            FieldRef::Aggregation { column, function, .. } => {
                let c = data_column(t, column)?;
                let label = |what: &str| format!("{what} of {}", c.name);
                match function.as_str() {
                    "Sum" if numeric(c.data_type) => g.implicit(Func::Sum, c)?,
                    "Min" if numeric(c.data_type) || c.data_type == DataType::DateTime => {
                        g.implicit(Func::Min, c)?
                    }
                    "Max" if numeric(c.data_type) || c.data_type == DataType::DateTime => {
                        g.implicit(Func::Max, c)?
                    }
                    // "Count" is the distinct count: its values are keys
                    "Count" => g.key(c),
                    "Avg" if numeric(c.data_type) => {
                        let sum = dax_ref(&t.name, &g.hidden(Func::Sum, Some(c)));
                        let count = dax_ref(&t.name, &g.hidden(Func::Count, Some(c)));
                        let expr = format!("DIVIDE(SUM({sum}), SUM({count}))");
                        g.swap(i, expr, label("Average"), "double");
                    }
                    "CountNonNull" if c.data_type != DataType::String => {
                        let count = dax_ref(&t.name, &g.hidden(Func::Count, Some(c)));
                        g.swap(i, format!("SUM({count})"), label("Count"), "int64");
                    }
                    _ => return None,
                }
            }
            FieldRef::Measure { .. } | FieldRef::Other { .. } => {}
        }
    }
    for it in &p.items {
        if let Item::Cond(c) = it {
            for o in c.operands() {
                if let Operand::Col { table, column: name } = o {
                    column(&mut g, table, name)?;
                }
            }
        }
    }
    for (name, m) in &measures {
        let col = match &m.column {
            Some(c) => Some(data_column(t, c)?),
            None => None,
        };
        if let Some(it) = &m.row {
            let (value, filter) = &**it;
            // a `RELATED` column: a joined column of its dimension, which may only be joined; one
            // reached through middle tables is joined after the last of them, each on the column
            // of the one before it
            let mut related = |d: &'m Table, c: &'m Column| -> Option<String> {
                let j = match g.dims.iter().position(|x| std::ptr::eq(x.table, d)) {
                    Some(j) => j,
                    None => match joinable(s, model, t, d, false) {
                        Some(dim) => {
                            g.dims.push(dim);
                            g.dims.len() - 1
                        }
                        None => {
                            let mut before: Option<usize> = None;
                            let mut from = t;
                            for x in chain(model, t, d)? {
                                let at = match g.dims.iter().position(|y| std::ptr::eq(y.table, x)) {
                                    Some(at) => at,
                                    None => {
                                        let dim = match before {
                                            None => joinable(s, model, t, x, false)?,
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
                                                    keyed: false,
                                                    cols: Vec::new(),
                                                    vals: Vec::new(),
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
            let b = row::bind(model, t, value, filter.as_ref(), &mut related, &mut texts)?;
            let mut of =
                |func: Func, m: &str, kind: row::Kind| dax_ref(&t.name, &g.hidden_row(func, m, kind));
            let expr = match (m.func.as_str(), &b.cur) {
                ("SUM", None) => format!("SUM({})", of(Func::Sum, &b.m, b.kind)),
                ("MIN", None) => format!("MIN({})", of(Func::Min, &b.m, b.kind)),
                ("MAX", None) => format!("MAX({})", of(Func::Max, &b.m, b.kind)),
                ("COUNT", _) => format!("SUM({})", of(Func::Count, &b.m, b.kind)),
                ("AVERAGE", None) => {
                    let sum = of(Func::Sum, &b.m, b.kind);
                    let count = of(Func::Count, &b.m, b.kind);
                    format!("DIVIDE(SUM({sum}), SUM({count}))")
                }
                // rows mixing a Currency with another kind: the Currency aggregate of the
                // Currency values where every value of the group is one, else the double one of
                // every value (`iterate_agg`); a minimum or maximum keeps the winning row's type
                // in the evaluator, which no column of the groups follows: the rows
                ("SUM" | "AVERAGE", Some(cur)) => {
                    let all = of(Func::Count, &b.m, b.kind);
                    let curs = of(Func::Count, cur, row::Kind::Currency);
                    let double = of(Func::Sum, &b.m, b.kind);
                    let currency = of(Func::Sum, cur, row::Kind::Currency);
                    if m.func == "SUM" {
                        format!("IF(SUM({all}) > SUM({curs}), SUM({double}), SUM({currency}))")
                    } else {
                        format!(
                            "IF(SUM({all}) > SUM({curs}), DIVIDE(SUM({double}), SUM({all})), \
                             DIVIDE(SUM({currency}), SUM({all})))"
                        )
                    }
                }
                _ => return None,
            };
            let mut fatal: Vec<&String> = b.guards.iter().collect();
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
            for c in b.reads {
                g.reads
                    .push(c.source_column.clone().unwrap_or_else(|| c.name.clone()));
            }
            g.measures.push(((*name).to_string(), expr));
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
            ("DISTINCTCOUNT", Some(c)) => {
                g.key(c);
                continue;
            }
            _ => return None,
        };
        g.measures.push(((*name).to_string(), expr));
    }
    // names the copy adds: never one the model has
    let taken = |n: &str| {
        t.columns.iter().any(|c| c.name.eq_ignore_ascii_case(n))
            || model
                .tables
                .iter()
                .flat_map(|x| x.measures.iter())
                .any(|m| m.name.eq_ignore_ascii_case(n))
    };
    let dim_names = g.dims.iter().enumerate().flat_map(|(j, d)| {
        std::iter::once(dim_key(j))
            .chain((0..d.cols.len()).map(move |k| dim_col(j, k)))
            .chain((0..d.vals.len()).map(move |k| dim_val(j, k)))
    });
    if g.aggs.iter().any(|a| {
        g.keys.iter().any(|k| k.name.eq_ignore_ascii_case(&a.target)) || (a.target == a.alias && taken(&a.alias))
    }) || g.added.iter().any(|(n, _)| taken(n))
        || dim_names.into_iter().any(|n| taken(&n))
        // the relationship's column holds the dimension's key: not a key of its own too
        || g.dims.iter().any(|d| d.keyed && g.keys.iter().any(|k| std::ptr::eq(*k, d.fk)))
        || (g.keys.is_empty() && g.aggs.is_empty() && g.dims.is_empty())
    {
        return None;
    }
    Some(g)
}

/// The source query of `g`: the fact's columns `read` and conditions (in `pushed`, by table),
/// each dimension joined on its non-null keys with its own conditions, and the grouping `group`
/// (the arguments of `Table.Group` after the table).
fn joined_query(
    g: &Grouped<'_>,
    read: &[String],
    pushed: &[(&Table, Vec<Pushed>)],
    group: &str,
) -> Option<String> {
    let expr = g.table.partitions.first()?.expression.as_deref()?;
    let conds: &[Pushed] = pushed
        .iter()
        .find(|(x, _)| std::ptr::eq(*x, g.table))
        .map_or(&[], |(_, c)| c.as_slice());
    if g.dims.is_empty() {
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
    for (j, d) in g.dims.iter().enumerate() {
        let dexpr = d.table.partitions.first()?.expression.as_deref()?;
        let key = source(d.key);
        let mut dconds = vec![format!("[#{}] <> null", m_text(&key))];
        if let Some((_, c)) = pushed.iter().find(|(x, _)| std::ptr::eq(*x, d.table)) {
            dconds.extend(c.iter().map(|p| p.m.clone()));
        }
        let (mut cols, mut names) = if d.keyed {
            (vec![key.clone()], vec![dim_key(j)])
        } else {
            (Vec::new(), Vec::new())
        };
        for (k, c) in d.cols.iter().enumerate() {
            cols.push(source(c));
            names.push(dim_col(j, k));
        }
        for (k, c) in d.vals.iter().enumerate() {
            cols.push(source(c));
            names.push(dim_val(j, k));
        }
        out.push_str(&format!(
            "    bicraft_dq_dim{j}_source =\n{dexpr}\n,\n    \
             bicraft_dq_dim{j} = Table.SelectRows(bicraft_dq_dim{j}_source, each {}),\n    \
             bicraft_dq_nested{j} = Table.NestedJoin({last}, {{{}}}, bicraft_dq_dim{j}, {{{}}}, \"bicraft_dq_n{j}\", JoinKind.LeftOuter),\n    \
             bicraft_dq_joined{j} = Table.ExpandTableColumn(bicraft_dq_nested{j}, \"bicraft_dq_n{j}\", {{{}}}, {{{}}}),\n",
            dconds.join(" and "),
            m_text(&d.via.clone().unwrap_or_else(|| source(d.fk))),
            m_text(&key),
            list(&cols),
            list(&names),
        ));
        last = format!("bicraft_dq_joined{j}");
    }
    out.push_str(&format!(
        "    bicraft_dq_group = Table.Group({last}, {group}),\n    bicraft_dq_result = bicraft_dq_group\nin\n    bicraft_dq_result"
    ));
    Some(out)
}

/// Whether the key of dimension `d` holds each non-null value once at the source: the number of
/// its non-null rows (one folded `COUNT(*)`) equals the number of its distinct non-null values
/// (one folded `GROUP BY` of the key), kept for the session. A key held twice would repeat the
/// fact's rows in the join, while DAX relates each fact row to every dimension row of its key
/// value, so such a dimension leaves the visual on the rows. `false` when the source would not
/// answer both queries whole.
fn unique_key(s: &Session, model: &SemanticModel, d: &Dim<'_>) -> bool {
    let Some(expr) = d.table.partitions.first().and_then(|p| p.expression.as_deref()) else {
        return false;
    };
    let key = d.key.source_column.clone().unwrap_or_else(|| d.key.name.clone());
    let read = [key.clone()];
    let not_null = [Pushed {
        column: key.clone(),
        m: format!("[#{}] <> null", m_text(&key)),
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
    let cache_key = key_of(s, d.table, &distinct);
    let known = cache(s).unique.get(&cache_key).copied();
    if let Some(u) = known {
        return u;
    }
    let read = |text: &str| -> Option<Vec<CellValue>> {
        let opts = options(s, model, d.table, expr, text).ok()?;
        let folded = bicraft_data::m::folding::probe(text, &opts)
            .is_ok_and(|p| p.folding == bicraft_data::m::folding::Folding::Folded);
        if !folded {
            return None;
        }
        let data = bicraft_data::m::folding::diagnose(text, &opts)
            .ok()?
            .result
            .ok()?;
        Some(data.columns().first()?.values.clone())
    };
    let count = |v: &CellValue| match v {
        CellValue::Int(n) => usize::try_from(*n).ok(),
        CellValue::Real(x) if x.is_finite() && *x >= 0.0 && x.fract() == 0.0 => format!("{x}").parse().ok(),
        _ => None,
    };
    let unique = match (read(&rows), read(&distinct)) {
        (Some(n), Some(keys)) => {
            let n = n.first().map_or(Some(0), count);
            n == Some(keys.len())
        }
        _ => false,
    };
    cache(s).unique.insert(cache_key, unique);
    unique
}

/// The rows of dimension `d` (the `j`-th) the groups name: one per distinct key, from the
/// fact's relationship column and the dimension's group columns; the other columns blank. None
/// for a dimension the visual does not read (only `RELATED` does).
fn dim_rows(d: &Dim<'_>, j: usize, groups: &LiteralTable) -> Option<LiteralTable> {
    let fk = match d.keyed {
        true => Some(&**groups.columns.get(&d.fk.name.to_lowercase())?),
        false => None,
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
    let value_at = |c: &ColData, r: usize| {
        c.codes
            .get(r)
            .and_then(|k| c.values.get(usize::try_from(k).ok()?))
            .cloned()
            .unwrap_or(CellValue::Null)
    };
    let mut columns = std::collections::HashMap::new();
    for dc in d.table.columns.iter().filter(|c| c.expression.is_none()) {
        let from: Option<&ColData> = if std::ptr::eq(dc, d.key) {
            fk
        } else {
            match d.cols.iter().position(|x| std::ptr::eq(*x, dc)) {
                Some(k) => Some(groups.columns.get(&dim_col(j, k).to_lowercase())?),
                None => None,
            }
        };
        let values: Vec<CellValue> = match from {
            Some(c) => rows.iter().map(|r| value_at(c, *r)).collect(),
            None => vec![CellValue::Null; rows.len()],
        };
        columns.insert(
            dc.name.to_lowercase(),
            Arc::new(ColData::from_stored(values).ok()?),
        );
    }
    Some(LiteralTable {
        rows: rows.len(),
        columns,
    })
}

/// The data of `v` from groups its DirectQuery table's source computed; `None`: the visual takes
/// the row path (`preview_dq.rs`).
pub(super) fn compute(
    s: &Session,
    st: &mut State,
    model: &SemanticModel,
    v: &Visual,
    applied: &Applied,
    limits: &PreviewLimits,
) -> Option<Value> {
    let g = grouped(s, st, model, v, applied)?;
    if !g.dims.iter().all(|d| unique_key(s, model, d)) {
        return None;
    }
    let t = g.table;
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    // the copied table: keys as they are, implicit aggregates in their column, a relationship's
    // column holding its dimension's key, the aggregates of measures and the dimensions' columns
    // hidden, the other columns blank
    let mut fetched: Vec<Column> = g.keys.iter().map(|c| (*c).clone()).collect();
    let mut absent: Vec<Column> = Vec::new();
    for c in t.columns.iter().filter(|c| c.expression.is_none()) {
        if g.keys.iter().any(|k| std::ptr::eq(*k, c)) {
            continue;
        }
        if let Some(j) = g.dims.iter().position(|d| d.keyed && std::ptr::eq(d.fk, c)) {
            fetched.push(Column {
                source_column: Some(dim_key(j)),
                ..c.clone()
            });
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
    for (j, d) in g.dims.iter().enumerate() {
        for (k, c) in d.cols.iter().enumerate() {
            fetched.push(Column {
                name: dim_col(j, k),
                data_type: c.data_type,
                source_column: Some(dim_col(j, k)),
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
    let mut copy = model.clone();
    let at = model.tables.iter().position(|x| std::ptr::eq(x, t))?;
    let ct = copy.tables.get_mut(at)?;
    ct.columns = fetched.iter().chain(&absent).cloned().collect();
    for (name, expr) in &g.added {
        ct.measures.push(Measure {
            name: name.clone(),
            expression: expr.clone(),
            is_hidden: true,
            ..Measure::default()
        });
    }
    for (name, expr) in &g.measures {
        for m in copy.tables.iter_mut().flat_map(|x| x.measures.iter_mut()) {
            if m.name == *name {
                m.expression = expr.clone();
            }
        }
    }
    // a Dual dimension is read like a DirectQuery one: from what the source sent
    let mut dim_at: Vec<usize> = Vec::with_capacity(g.dims.len());
    for d in &g.dims {
        let i = model.tables.iter().position(|x| std::ptr::eq(x, d.table))?;
        for p in &mut copy.tables.get_mut(i)?.partitions {
            p.mode = Some("directQuery".into());
        }
        dim_at.push(i);
    }
    let t2 = copy.tables.get(at)?.clone();

    // the source query: the columns read, the filters that can go along, the joins, the grouping
    let mut read: Vec<String> = Vec::new();
    for name in g
        .keys
        .iter()
        .map(|c| source(c))
        .chain(g.dims.iter().filter(|d| d.via.is_none()).map(|d| source(d.fk)))
        .chain(g.aggs.iter().filter_map(|a| a.source.clone()))
        .chain(g.reads.iter().cloned())
    {
        if !read.contains(&name) {
            read.push(name);
        }
    }
    let mut keys: Vec<String> = g.keys.iter().map(|c| m_text(&source(c))).collect();
    for (j, d) in g.dims.iter().enumerate().filter(|(_, d)| d.keyed) {
        keys.push(m_text(&dim_key(j)));
        keys.extend((0..d.cols.len()).map(|k| m_text(&dim_col(j, k))));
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
    let pushed = pushable(s, st, model, v, applied);
    let conds: Vec<Pushed> = pushed
        .iter()
        .find(|(x, _)| std::ptr::eq(*x, t))
        .map(|(_, c)| c.clone())
        .unwrap_or_default();
    let expr = t.partitions.first()?.expression.as_deref()?;
    let text = joined_query(&g, &read, &pushed, &group)?;
    let key = key_of(s, t, &text);

    // only a query the source runs whole: else the rows, as before
    let known = cache(s).folds.get(&key).copied();
    let folds = match known {
        Some(f) => f,
        None => {
            let f = options(s, model, t, expr, &text).ok().is_some_and(|opts| {
                bicraft_data::m::folding::probe(&text, &opts)
                    .is_ok_and(|p| p.folding == bicraft_data::m::folding::Folding::Folded)
            });
            cache(s).folds.insert(key.clone(), f);
            f
        }
    };
    if !folds {
        return None;
    }
    let cached = cache(s).get(&key);
    let f: Arc<Fetched> = match cached {
        Some(f) => f,
        None => {
            let shape = Shape {
                fetched: &fetched,
                absent: &absent,
                zero_blank: &zero_blank,
                path: "aggregate",
            };
            let f = Arc::new(run(s, model, t, expr, &text, &conds, &shape).ok()?);
            cache(s).put(key, Arc::clone(&f));
            f
        }
    };
    let data: Arc<LiteralTable> = Arc::clone(&f.data);
    // a row the source did not compute as DAX does (a division by 0, a Currency out of range):
    // the rows
    for alias in &g.guards {
        let counted = data.columns.get(&alias.to_lowercase())?;
        if counted
            .values
            .iter()
            .any(|v| !matches!(v, CellValue::Null | CellValue::Int(0)))
        {
            return None;
        }
    }
    let mut iso = isolated(st);
    for (j, (d, i)) in g.dims.iter().zip(&dim_at).enumerate() {
        let rows = dim_rows(d, j, &data)?;
        let dt = copy.tables.get(*i)?;
        iso.literal
            .insert(d.table.name.to_lowercase(), (literal_key(dt), Ok(Arc::new(rows))));
    }
    iso.dq_model = Some(Arc::new(copy));
    iso.literal
        .insert(t.name.to_lowercase(), (literal_key(&t2), Ok(Arc::clone(&data))));
    // implicit averages and counts: their fields read the hidden measures
    let swapped;
    let visual = if g.swaps.is_empty() {
        v
    } else {
        let mut w = v.clone();
        for sw in &g.swaps {
            let b = w.fields.get_mut(sw.field)?;
            b.field = FieldRef::Measure {
                table: t.name.clone(),
                measure: sw.measure.clone(),
            };
        }
        swapped = w;
        &swapped
    };
    let mut d = compute_visual(s, &mut iso, visual, applied, limits);
    if d.get("status").and_then(Value::as_str) != Some("ok") {
        return None;
    }
    // the swapped fields keep their name, kind and type
    for sw in &g.swaps {
        let shown = v.fields.get(sw.field).and_then(|b| b.display_name.clone());
        if let Some(c) = d.get_mut("columns").and_then(|c| c.get_mut(sw.field)) {
            c["name"] = json!(shown.unwrap_or_else(|| sw.label.clone()));
            c["kind"] = json!("aggregation");
            c["data_type"] = json!(sw.data_type);
        }
    }
    let mut metas = std::collections::HashMap::new();
    let mut used = iso.dq_used.clone();
    for name in std::iter::once(t)
        .chain(g.dims.iter().map(|d| d.table))
        .map(|x| x.name.to_lowercase())
    {
        metas.insert(name.clone(), Arc::clone(&f.meta));
        used.insert(name);
    }
    note(s, model, &mut d, &used, &metas);
    Some(d)
}

#[cfg(test)]
mod tests {
    use super::*;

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

    #[test]
    fn simple_measures_are_read_and_anything_else_is_not() {
        let s = |f: &str, t: &str, c: Option<&str>| Simple {
            func: f.into(),
            table: t.into(),
            column: c.map(str::to_string),
            row: None,
            bare: false,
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
