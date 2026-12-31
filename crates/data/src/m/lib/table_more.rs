// Ported from DashCraft (MIT OR Apache-2.0, used here under MIT),
// crates/pbi-m/src/stdlib/table_rows.rs, table_ops.rs and table.rs@0958fd82b04656ee1797101a2b4df8d114dfebd1
// Copyright (c) 2026 Jack Sweeney and the DashCraft contributors. Licensed under the MIT License.
// See crates/data/LICENSE-MIT-dashcraft and THIRD_PARTY_NOTICES.md at the repository root.

//! More `Table.*` functions (ROADMAP M11.34): ranks and extremes (`AddRankColumn`, `MaxN`,
//! `MinN`), row lookups (`ContainsAll`, `ContainsAny`, `PositionOfAny`, `FindText`,
//! `IsDistinct`, `RemoveMatchingRows`, `ReplaceMatchingRows`), row slices (`AlternateRows`,
//! `RemoveRows`, `ReplaceRows`, `SingleRow`, `Split`, `SplitAt`, `Partition`), columns
//! (`AddJoinColumn`, `AggregateTableColumn`, `CombineColumnsToRecord`, `ColumnsOfType`,
//! `TransformColumnNames`), metadata (`Schema`, `ApproximateRowCount`) and `ToList`. Each
//! follows its Microsoft Learn reference page (`docs/formats/data-sources.md`, *Library*); the
//! logic is DashCraft's, adapted to `data::m` tables (rows of values).

use std::rc::Rc;

use super::criteria::{Equation, RowEquation};
use super::table::{col, count_or_while, index_of, make, make_rows, nested_join, sorted_rows, sub_table};
use super::{
    Builtin, arg, b, conv_err, count, func, items, names, opt_number, out_of_range, record, tbl, text, unfold,
};
use crate::m::eval::{Interp, values_equal};
use crate::m::value::{
    Column, Facet, Kind, MType, Record, Res, Table, Value, expr_err, not_enough, too_many,
};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Table.AddJoinColumn", 5, 5, add_join_column),
    b("Table.AddRankColumn", 3, 4, add_rank_column),
    b("Table.AggregateTableColumn", 3, 3, aggregate_table_column),
    b("Table.AlternateRows", 4, 4, alternate_rows),
    b("Table.ApproximateRowCount", 1, 1, super::table::row_count),
    b("Table.ClearDown", 2, 2, clear_down),
    b("Table.ColumnsOfType", 2, 2, columns_of_type),
    b("Table.CombineColumnsToRecord", 3, 4, combine_columns_to_record),
    b("Table.ContainsAll", 2, 3, contains_all),
    b("Table.ContainsAny", 2, 3, contains_any),
    b("Table.FindText", 2, 2, find_text),
    b("Table.IsDistinct", 1, 2, is_distinct),
    b("Table.MaxN", 3, 3, max_n),
    b("Table.MinN", 3, 3, min_n),
    b("Table.Partition", 4, 4, partition),
    b("Table.PositionOfAny", 2, 4, position_of_any),
    b("Table.RemoveMatchingRows", 2, 3, remove_matching_rows),
    b("Table.RemoveRows", 2, 3, remove_rows),
    b("Table.ReplaceMatchingRows", 2, 3, replace_matching_rows),
    b("Table.ReplaceRows", 4, 4, replace_rows),
    b("Table.Schema", 1, 1, schema),
    b("Table.SingleRow", 1, 1, single_row),
    b("Table.Split", 2, 2, split),
    b("Table.SplitAt", 2, 2, split_at),
    b("Table.ToList", 1, 2, to_list),
    b("Table.TransformColumnNames", 2, 3, transform_column_names),
];

/// A non-negative whole argument named `name` in the out-of-range error; null gives `default`.
fn range_arg(v: &Value, name: &str, default: usize) -> Res<usize> {
    match opt_number(v)? {
        None => Ok(default),
        Some(n) if n >= 0.0 && n.fract() == 0.0 => Ok(if n >= usize::MAX as f64 {
            usize::MAX
        } else {
            n as usize
        }),
        Some(_) => out_of_range(name, v),
    }
}

// ---------------------------------------------------------------------------------------------
// Ranks and extremes
// ---------------------------------------------------------------------------------------------

/// `Table.MaxN` / `Table.MinN`: the rows sorted by the criteria (largest first for `MaxN`), then
/// the first `count` rows or the leading rows that match the condition.
fn extreme_n(interp: &mut Interp, a: &[Value], largest: bool) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let (mut order, cmp) = sorted_rows(interp, &t, arg(a, 1))?;
    if largest {
        // Descending and stable: rows that tie keep their order.
        order.sort_by(|&x, &y| cmp(y, x));
    }
    let sorted = sub_table(&t, &order);
    let n = match arg(a, 2) {
        Value::Null => 0,
        v => count_or_while(interp, &sorted, v, false)?,
    }
    .min(sorted.rows.len());
    let idx: Vec<usize> = (0..n).collect();
    Ok(Value::table(sub_table(&sorted, &idx)))
}

fn max_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    extreme_n(interp, a, true)
}

fn min_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    extreme_n(interp, a, false)
}

/// The ranks `Table.AddRankColumn` gives rows in their order.
pub(crate) struct Ranks {
    /// `RankKind.Competition` (0), `RankKind.Dense` (1) or `RankKind.Ordinal` (2).
    kind: f64,
    /// The rows ranked, and the last rank of each of the first two kinds.
    rows: usize,
    competition: usize,
    dense: usize,
}

impl Ranks {
    /// Those of the function's last argument.
    pub(crate) fn of(options: &Value) -> Res<Self> {
        let kind = match options {
            Value::Null => 0.0,
            v => match record(v)?.get("RankKind") {
                None | Some(Value::Null) => 0.0,
                Some(k) => opt_number(k)?.unwrap_or(0.0),
            },
        };
        if ![0.0, 1.0, 2.0].contains(&kind) {
            return expr_err("The specified RankKind is invalid.");
        }
        Ok(Self {
            kind,
            rows: 0,
            competition: 0,
            dense: 0,
        })
    }

    /// The rank of the next row, which the criteria find equal to the one before or not (`tie`).
    pub(crate) fn next(&mut self, tie: bool) -> f64 {
        self.rows = self.rows.saturating_add(1);
        if !tie {
            self.competition = self.rows;
            self.dense = self.dense.saturating_add(1);
        }
        (match self.kind {
            1.0 => self.dense,
            2.0 => self.rows,
            _ => self.competition,
        }) as f64
    }
}

/// `Table.AddRankColumn(table, name, criteria, [RankKind])`: the rows in rank order with their
/// rank, `RankKind.Competition` (0, the default: ties share a rank, the next one skips),
/// `RankKind.Dense` (1: no gaps) or `RankKind.Ordinal` (2: every row its own rank).
fn add_rank_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let name = text(arg(a, 1))?;
    let mut ranks = Ranks::of(arg(a, 3))?;
    let (order, cmp) = sorted_rows(interp, &t, arg(a, 2))?;
    let mut rows = Vec::with_capacity(order.len());
    let mut prev: Option<usize> = None;
    for &r in &order {
        interp.tick(1)?;
        let rank = ranks.next(prev.is_some_and(|p| cmp(p, r).is_eq()));
        let mut row = t.rows.get(r).cloned().unwrap_or_default();
        row.push(Value::num(rank));
        rows.push(row);
        prev = Some(r);
    }
    let mut cols = t.columns.clone();
    cols.push(col(name, MType::facet(Kind::Number, Facet::Int64).nullable()));
    make(interp, cols, rows)
}

// ---------------------------------------------------------------------------------------------
// Row lookups
// ---------------------------------------------------------------------------------------------

/// Whether `row` of `t` is one of `recs`, whole rows by default.
fn row_matches_any(
    interp: &mut Interp,
    t: &Table,
    row: &[Value],
    recs: &[Rc<Record>],
    by: &RowEquation,
) -> Res<bool> {
    for rec in recs {
        if by.row_is(interp, t, row, rec, true)? {
            return Ok(true);
        }
    }
    Ok(false)
}

fn records_arg(v: &Value) -> Res<Vec<Rc<Record>>> {
    items(v)?.iter().map(|x| record(x).cloned()).collect()
}

fn contains_rows(interp: &mut Interp, a: &[Value], all: bool) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let recs = records_arg(arg(a, 1))?;
    let by = RowEquation::parse(arg(a, 2))?;
    for rec in &recs {
        let mut found = false;
        for row in &t.rows {
            interp.tick(1)?;
            if by.row_is(interp, &t, row, rec, false)? {
                found = true;
                break;
            }
        }
        if found != all {
            return Ok(Value::Logical(found));
        }
    }
    Ok(Value::Logical(all))
}

fn contains_all(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    contains_rows(interp, a, true)
}

fn contains_any(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    contains_rows(interp, a, false)
}

fn position_of_any(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let recs = records_arg(arg(a, 1))?;
    let by = RowEquation::parse(arg(a, 3))?;
    let mut hits = Vec::new();
    for (i, row) in t.rows.iter().enumerate() {
        interp.tick(recs.len().max(1) as u64)?;
        if row_matches_any(interp, &t, row, &recs, &by)? {
            hits.push(i);
        }
    }
    super::list_more::occurrence(arg(a, 2), hits)
}

fn remove_matching_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let recs = records_arg(arg(a, 1))?;
    let by = RowEquation::parse(arg(a, 2))?;
    let mut keep = Vec::new();
    for (i, row) in t.rows.iter().enumerate() {
        interp.tick(recs.len().max(1) as u64)?;
        if !row_matches_any(interp, &t, row, &recs, &by)? {
            keep.push(i);
        }
    }
    Ok(Value::table(sub_table(&t, &keep)))
}

/// The cells of record `r` as a row of `columns` (missing fields are null).
fn record_row(r: &Record, columns: &[Column]) -> Vec<Value> {
    columns
        .iter()
        .map(|c| r.get(&c.name).cloned().unwrap_or(Value::Null))
        .collect()
}

/// `Table.ReplaceMatchingRows(table, {{oldRow, newRow}, …})`: each row equal to an old record
/// becomes the new one (the first pair that matches).
fn replace_matching_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let l = items(arg(a, 1))?;
    // one pair may be given alone
    let pairs: Vec<Value> = if matches!(l.first(), Some(Value::Record(_))) {
        vec![Value::list(l)]
    } else {
        l
    };
    let mut replacements: Vec<(Rc<Record>, Rc<Record>)> = Vec::new();
    for p in &pairs {
        match items(p)?.as_slice() {
            [Value::Record(old), Value::Record(new)] => replacements.push((old.clone(), new.clone())),
            _ => return expr_err("Table.ReplaceMatchingRows expects {oldRow, newRow} pairs of records."),
        }
    }
    let by = RowEquation::parse(arg(a, 2))?;
    let mut rows = Vec::with_capacity(t.rows.len());
    for row in &t.rows {
        interp.tick(replacements.len().max(1) as u64)?;
        let mut new_row = None;
        for (old, new) in &replacements {
            if by.row_is(interp, &t, row, old, true)? {
                new_row = Some(record_row(new, &t.columns));
                break;
            }
        }
        rows.push(new_row.unwrap_or_else(|| row.clone()));
    }
    make(interp, t.columns.clone(), rows)
}

/// `Table.FindText(table, text)`: the rows with a cell that holds `text`, in a text or inside a
/// list or record (not tables, binaries or other values).
fn find_text(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let needle = text(arg(a, 1))?;
    let max_depth = interp.limits.max_eval_depth;
    let mut keep = Vec::new();
    for (i, row) in t.rows.iter().enumerate() {
        for v in row {
            interp.tick(1)?;
            if has_text(interp, v, needle, max_depth)? {
                keep.push(i);
                break;
            }
        }
    }
    Ok(Value::table(sub_table(&t, &keep)))
}

fn has_text(interp: &mut Interp, v: &Value, needle: &str, depth: usize) -> Res<bool> {
    if depth == 0 {
        return crate::m::value::fatal(crate::Error::LimitExceeded(
            "Table.FindText: values nested too deep".into(),
        ));
    }
    match v {
        Value::Text(s) => Ok(s.contains(needle)),
        Value::List(l) => {
            for x in l.iter() {
                interp.tick(1)?;
                if has_text(interp, x, needle, depth - 1)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        Value::Record(r) => {
            for x in &r.values {
                interp.tick(1)?;
                if has_text(interp, x, needle, depth - 1)? {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        _ => Ok(false),
    }
}

fn is_distinct(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let n = super::table::distinct_rows(interp, &t, arg(a, 1))?.len();
    Ok(Value::Logical(n == t.rows.len()))
}

// ---------------------------------------------------------------------------------------------
// Row slices
// ---------------------------------------------------------------------------------------------

/// `Table.AlternateRows(table, offset, skip, take)`: the first `offset` rows, then alternately
/// `skip` rows left out and `take` rows kept.
fn alternate_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let n = t.rows.len();
    let offset = range_arg(arg(a, 1), "offset", 0)?.min(n);
    let skip = range_arg(arg(a, 2), "skip", 0)?;
    let take = range_arg(arg(a, 3), "take", 0)?;
    let mut rows: Vec<usize> = (0..offset).collect();
    if skip.saturating_add(take) > 0 {
        let mut i = offset;
        while i < n {
            interp.tick(1)?;
            i = i.saturating_add(skip);
            let end = i.saturating_add(take).min(n);
            rows.extend(i.min(n)..end);
            i = end;
        }
    }
    Ok(Value::table(sub_table(&t, &rows)))
}

/// `t` with rows `offset..offset + remove` replaced by `insert`.
fn splice_rows(
    interp: &mut Interp,
    t: &Table,
    offset: usize,
    remove: usize,
    insert: Vec<Vec<Value>>,
) -> Res<Value> {
    let n = t.rows.len();
    let Some(end) = offset.checked_add(remove).filter(|&e| e <= n) else {
        return not_enough(&Value::Table(Rc::new(t.clone())));
    };
    interp.check_rows(n.saturating_sub(remove).saturating_add(insert.len()))?;
    let mut rows = Vec::with_capacity(n - remove + insert.len());
    rows.extend(t.rows.get(..offset).unwrap_or(&[]).iter().cloned());
    rows.extend(insert);
    rows.extend(t.rows.get(end..).unwrap_or(&[]).iter().cloned());
    make(interp, t.columns.clone(), rows)
}

fn remove_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let offset = count(arg(a, 1))?;
    let n = match arg(a, 2) {
        Value::Null => 1,
        v => count(v)?,
    };
    splice_rows(interp, &t, offset, n, Vec::new())
}

fn replace_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let offset = count(arg(a, 1))?;
    let n = count(arg(a, 2))?;
    let rows: Vec<Vec<Value>> = records_arg(arg(a, 3))?
        .iter()
        .map(|r| record_row(r, &t.columns))
        .collect();
    splice_rows(interp, &t, offset, n, rows)
}

fn single_row(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    match t.rows.as_slice() {
        [] => not_enough(arg(a, 0)),
        [row] => Ok(crate::m::eval::row_record(t, row)),
        _ => too_many(arg(a, 0)),
    }
}

fn split(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let size = range_arg(arg(a, 1), "pageSize", 0)?;
    if size == 0 {
        return out_of_range("pageSize", arg(a, 1));
    }
    let all: Vec<usize> = (0..t.rows.len()).collect();
    interp.tick(all.len() as u64)?;
    Ok(Value::list(
        all.chunks(size)
            .map(|rows| Value::table(sub_table(&t, rows)))
            .collect(),
    ))
}

fn split_at(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let n = count(arg(a, 1))?.min(t.rows.len());
    interp.tick(t.rows.len() as u64)?;
    let first: Vec<usize> = (0..n).collect();
    let rest: Vec<usize> = (n..t.rows.len()).collect();
    Ok(Value::list(vec![
        Value::table(sub_table(&t, &first)),
        Value::table(sub_table(&t, &rest)),
    ]))
}

/// `Table.Partition(table, column, groups, hash)`: row `r` goes to table `hash(r[column])
/// mod groups`; a row whose hash modulo `groups` is negative or fractional is in no table.
fn partition(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let ci = index_of(&t, text(arg(a, 1))?)?;
    let groups = count(arg(a, 2))?;
    let hash = func(arg(a, 3))?.clone();
    interp.check_rows(groups)?;
    let mut buckets: Vec<Vec<usize>> = vec![Vec::new(); groups];
    if groups > 0 {
        for (r, row) in t.rows.iter().enumerate() {
            interp.tick(1)?;
            let v = row.get(ci).cloned().unwrap_or(Value::Null).check()?;
            let h = match interp.call(&hash, vec![v])? {
                Value::Number(n) => n.f(),
                other => return conv_err(&other, "Number"),
            };
            let m = h % groups as f64;
            if m >= 0.0
                && m.fract() == 0.0
                && let Some(bucket) = buckets.get_mut(m as usize)
            {
                bucket.push(r);
            }
        }
    }
    Ok(Value::list(
        buckets
            .iter()
            .map(|rows| Value::table(sub_table(&t, rows)))
            .collect(),
    ))
}

// ---------------------------------------------------------------------------------------------
// Columns
// ---------------------------------------------------------------------------------------------

/// `Table.AddJoinColumn`: `Table.NestedJoin` with `JoinKind.LeftOuter`.
fn add_join_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut args: Vec<Value> = a.iter().take(5).cloned().collect();
    args.push(Value::num(1.0));
    nested_join(interp, &args)
}

/// `Table.AggregateTableColumn(table, column, {{column, aggregation, name}, …})`: the nested
/// tables of `column` replaced by one column per aggregation (an empty table aggregates
/// `{null}`).
fn aggregate_table_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let ci = index_of(&t, text(arg(a, 1))?)?;
    let mut specs: Vec<(Rc<str>, Value, Rc<str>)> = Vec::new();
    for s in items(arg(a, 2))? {
        match items(&s)?.as_slice() {
            [c, f, n] => specs.push((text(c)?.into(), func(f)?.clone(), text(n)?.into())),
            _ => return expr_err("Table.AggregateTableColumn expects {column, function, name} lists."),
        }
    }
    let mut cols: Vec<Column> = Vec::with_capacity(t.columns.len() + specs.len());
    for (i, c) in t.columns.iter().enumerate() {
        if i == ci {
            cols.extend(specs.iter().map(|(_, _, n)| col(n.clone(), MType::any())));
        } else {
            cols.push(c.clone());
        }
    }
    let plain: Vec<(Rc<str>, Value)> = specs.iter().map(|(c, f, _)| (Rc::clone(c), f.clone())).collect();
    if let Some(rows) = unfold::aggregate_join(interp, &t, ci, &plain)? {
        return make_rows(interp, cols, rows);
    }
    let mut rows = Vec::with_capacity(t.rows.len());
    for row in &t.rows {
        interp.tick(specs.len().max(1) as u64)?;
        let nested = row.get(ci).cloned().unwrap_or(Value::Null).check()?;
        let mut values = Vec::with_capacity(specs.len());
        match &nested {
            Value::Null => values.resize(specs.len(), Value::Null),
            Value::Table(nt) => {
                for (c, f, _) in &specs {
                    let column: Vec<Value> = if nt.rows.is_empty() {
                        vec![Value::Null]
                    } else {
                        let i = index_of(nt, c)?;
                        nt.rows
                            .iter()
                            .map(|r| r.get(i).cloned().unwrap_or(Value::Null))
                            .collect()
                    };
                    values.push(Value::store(interp.call(f, vec![Value::list(column)]))?);
                }
            }
            other => return conv_err(other, "Table"),
        }
        let mut out = Vec::with_capacity(cols.len());
        for (i, v) in row.iter().enumerate() {
            if i == ci {
                out.append(&mut values);
            } else {
                out.push(v.clone());
            }
        }
        rows.push(out);
    }
    make(interp, cols, rows)
}

/// `Table.CombineColumnsToRecord(table, name, columns)`: the columns replaced by one record
/// column at the place of the first of them.
fn combine_columns_to_record(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let name = text(arg(a, 1))?;
    let src: Vec<usize> = names(arg(a, 2))?
        .iter()
        .map(|n| index_of(&t, n))
        .collect::<Res<_>>()?;
    let field_names: Rc<Vec<Rc<str>>> = Rc::new(
        src.iter()
            .filter_map(|&i| t.columns.get(i).map(|c| c.name.clone()))
            .collect(),
    );
    for (i, n) in field_names.iter().enumerate() {
        if field_names.iter().take(i).any(|m| m == n) {
            return expr_err(format!("The field '{n}' already exists in the record."));
        }
    }
    let first = src.iter().copied().min().unwrap_or(0);
    let mut cols: Vec<Column> = Vec::new();
    for (i, c) in t.columns.iter().enumerate() {
        if i == first {
            cols.push(col(name, MType::prim(Kind::Record)));
        } else if !src.contains(&i) {
            cols.push(c.clone());
        }
    }
    let mut rows = Vec::with_capacity(t.rows.len());
    for r in &t.rows {
        interp.tick(1)?;
        let rec = Value::Record(Rc::new(Record {
            names: field_names.clone(),
            view_error: false,
            ty: None,
            values: src
                .iter()
                .map(|&i| r.get(i).cloned().unwrap_or(Value::Null))
                .collect(),
        }));
        let mut row = Vec::with_capacity(cols.len());
        for (i, v) in r.iter().enumerate() {
            if i == first {
                row.push(rec.clone());
            } else if !src.contains(&i) {
                row.push(v.clone());
            }
        }
        rows.push(row);
    }
    make(interp, cols, rows)
}

/// Whether values of type `a` are always compatible with type `b` (`Type.Is`).
pub(crate) fn type_compatible(a: &MType, b: &MType) -> bool {
    match b.kind {
        Kind::Any => true,
        Kind::AnyNonNull => !a.nullable && a.kind != Kind::Null,
        _ if a.kind == Kind::None => true,
        _ if a.kind == Kind::Null => b.nullable || b.kind == Kind::Null,
        k => a.kind == k && (b.nullable || !a.nullable),
    }
}

fn columns_of_type(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    let wanted: Vec<MType> = items(arg(a, 1))?
        .iter()
        .map(|v| match v {
            Value::Type(ty) => Ok((**ty).clone()),
            other => conv_err(other, "Type"),
        })
        .collect::<Res<_>>()?;
    Ok(Value::list(
        t.columns
            .iter()
            .filter(|c| wanted.iter().any(|w| type_compatible(&c.ty, w)))
            .map(|c| Value::Text(c.name.clone()))
            .collect(),
    ))
}

/// `Table.TransformColumnNames(table, nameGenerator, [MaxLength, Comparer])`: a name longer than
/// `MaxLength` is cut, and a name an earlier column has (by `Comparer`) ends with the first number
/// that makes it new, within `MaxLength`.
fn transform_column_names(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let f = func(arg(a, 1))?.clone();
    let option = |n: &str| match arg(a, 2) {
        Value::Null => Ok(Value::Null),
        v => Ok(record(v)?.get(n).cloned().unwrap_or(Value::Null)),
    };
    let max = match option("MaxLength")? {
        Value::Null => usize::MAX,
        v => count(&v)?,
    };
    let by = Equation::comparer(&option("Comparer")?)?;
    let mut taken: Vec<Value> = Vec::with_capacity(t.columns.len());
    let mut cols = t.columns.clone();
    for c in &mut cols {
        interp.tick(1)?;
        let name = match interp.call(&f, vec![Value::Text(c.name.clone())])? {
            Value::Text(n) => n,
            other => return conv_err(&other, "Text"),
        };
        let cut = |n: usize| -> String {
            let units: Vec<u16> = name.encode_utf16().take(n).collect();
            String::from_utf16_lossy(&units)
        };
        let mut new = Value::text(cut(max));
        let mut i = 0usize;
        while by.find(interp, &taken, &new)?.is_some() {
            interp.tick(1)?;
            i = i.saturating_add(1);
            let number = i.to_string();
            let Some(room) = max.checked_sub(number.len()) else {
                return expr_err("MaxLength leaves no room for distinct column names.");
            };
            new = Value::text(cut(room) + &number);
        }
        c.name = text(&new)?.into();
        taken.push(new);
    }
    super::table::make_rows(interp, cols, t.rows.clone())
}

/// `Table.ClearDown(table, columns)`: the listed columns are null in each row that has, in all of
/// them, the values of the row before it.
fn clear_down(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let which: Vec<usize> = super::table::key_cols(&t, arg(a, 1))?;
    let mut rows = Vec::with_capacity(t.rows.len());
    let mut before: Option<Vec<Value>> = None;
    for row in &t.rows {
        interp.tick(1)?;
        let own: Vec<Value> = which
            .iter()
            .map(|&c| row.get(c).cloned().unwrap_or(Value::Null).check())
            .collect::<Res<_>>()?;
        let mut row = row.clone();
        let repeated = before
            .as_ref()
            .is_some_and(|b| b.iter().zip(&own).all(|(x, y)| values_equal(x, y)));
        if repeated {
            for &c in &which {
                if let Some(cell) = row.get_mut(c) {
                    *cell = Value::Null;
                }
            }
        }
        rows.push(row);
        before = Some(own);
    }
    let mut cols = t.columns.clone();
    for &c in &which {
        if let Some(c) = cols.get_mut(c) {
            c.ty.nullable = true;
        }
    }
    make(interp, cols, rows)
}

// ---------------------------------------------------------------------------------------------
// Metadata and conversions
// ---------------------------------------------------------------------------------------------

const SCHEMA_COLUMNS: [&str; 19] = [
    "Name",
    "Position",
    "TypeName",
    "Kind",
    "IsNullable",
    "NumericPrecisionBase",
    "NumericPrecision",
    "NumericScale",
    "IsSigned",
    "DateTimePrecision",
    "IsUtc",
    "MaxLength",
    "IsVariableLength",
    "NativeTypeName",
    "NativeDefaultExpression",
    "NativeExpression",
    "Description",
    "IsWritable",
    "FieldCaption",
];

/// The library name of a column type: `Int64.Type` for a facet, else `Text.Type`, ….
fn type_name(ty: &MType) -> String {
    let facet = match ty.facet {
        Facet::None => None,
        Facet::Int64 => Some("Int64"),
        Facet::Int32 => Some("Int32"),
        Facet::Int16 => Some("Int16"),
        Facet::Int8 => Some("Int8"),
        Facet::Byte => Some("Byte"),
        Facet::Double => Some("Double"),
        Facet::Single => Some("Single"),
        Facet::Decimal => Some("Decimal"),
        Facet::Currency => Some("Currency"),
        Facet::Percentage => Some("Percentage"),
    };
    match facet {
        Some(f) => format!("{f}.Type"),
        None => format!("{}.Type", super::kind_title(ty.kind)),
    }
}

/// `Table.Schema`: one row per column (name, position, type name, kind, nullable, and the facets
/// its type carries); the other columns are null.
pub(crate) fn schema(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let rows: Vec<Vec<Value>> = t
        .columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let mut row = vec![
                Value::Text(c.name.clone()),
                Value::num(i as f64),
                Value::text(type_name(&c.ty)),
                Value::text(c.ty.name()),
                Value::Logical(c.ty.nullable),
            ];
            row.resize(SCHEMA_COLUMNS.len(), Value::Null);
            // the facets `Type.ReplaceFacets` set
            for (name, _) in super::types::FACETS {
                if let Some(slot) = SCHEMA_COLUMNS
                    .iter()
                    .position(|n| *n == name)
                    .and_then(|i| row.get_mut(i))
                {
                    *slot = super::types::facet_value(&c.ty, name);
                }
            }
            row
        })
        .collect();
    let fixed = [Kind::Text, Kind::Number, Kind::Text, Kind::Text, Kind::Logical];
    let cols = SCHEMA_COLUMNS
        .iter()
        .enumerate()
        .map(|(i, n)| col(*n, fixed.get(i).map_or_else(MType::any, |k| MType::prim(*k))))
        .collect();
    make(interp, cols, rows)
}

/// `Table.ToList(table, combiner)`: each row's values given to the combiner as a list; the
/// default combiner joins texts with commas (null as empty text).
fn to_list(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let combiner = match arg(a, 1) {
        Value::Null => None,
        v => Some(func(v)?.clone()),
    };
    let mut out = Vec::with_capacity(t.rows.len());
    for row in &t.rows {
        interp.tick(1)?;
        let v = match &combiner {
            Some(f) => interp.call(f, vec![Value::list(row.clone())]),
            None => join_texts(interp, row),
        };
        out.push(Value::store(v)?);
    }
    Ok(Value::list(out))
}

fn join_texts(interp: &mut Interp, cells: &[Value]) -> Res<Value> {
    let mut s = String::new();
    for (i, c) in cells.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        match c.clone().check()? {
            Value::Null => {}
            Value::Text(t) => s.push_str(&t),
            other => return conv_err(&other, "Text"),
        }
        interp.check_text(s.len())?;
    }
    Ok(Value::text(s))
}
