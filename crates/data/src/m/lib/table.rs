//! `Table.*` and `#table`.

use crate::m::described::{Meta, cell, may_describe};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::criteria::{Equation, RowEquation};
use super::{
    Builtin, arg, b, columns, conv_err, count, func, items, list, mtype, name_taken, names, opt_number,
    out_of_range, position, record, reshape, tbl, text, unfold,
};
use crate::m::cols::{Cells, Col, Joined, Rows};
use crate::m::convert;
use crate::m::eval::{Interp, TICKS_PER_MINUTE, compare_values, row_record, values_equal};
use crate::m::value::{
    Column, Flow, Kind, MType, Places, Record, Res, Table, Value, Values, expr_err, missing_column,
    missing_field, unsupported,
};

pub(crate) static FUNCS: &[Builtin] = &[
    b("#table", 2, 2, hash_table).with(Meta::Rows(1)),
    b("Table.FromRows", 1, 2, from_rows).with(Meta::Rows(0)),
    b("Table.FromRecords", 1, 3, from_records).with(Meta::Rows(0)),
    b("Table.FromColumns", 1, 2, from_columns),
    b("Table.FromList", 1, 5, from_list),
    b("Table.FromValue", 1, 2, from_value),
    b("Table.ToRows", 1, 1, to_rows).with(Meta::Cells),
    b("Table.ToRecords", 1, 1, to_records).with(Meta::Cells),
    b("Table.ToColumns", 1, 1, to_columns).with(Meta::Cells),
    b("Table.TransformRows", 2, 2, transform_rows).with(Meta::Cells),
    b("Table.Column", 2, 2, column).with(Meta::Cells),
    b("Table.ColumnNames", 1, 1, column_names),
    b("Table.ColumnCount", 1, 1, column_count),
    b("Table.RowCount", 1, 1, row_count),
    b("Table.IsEmpty", 1, 1, is_empty),
    b("Table.First", 1, 2, first).with(Meta::Cells),
    b("Table.Last", 1, 2, last).with(Meta::Cells),
    b("Table.FirstValue", 1, 2, first_value),
    b("Table.HasColumns", 2, 2, has_columns),
    b("Table.PromoteHeaders", 1, 2, promote_headers),
    b("Table.DemoteHeaders", 1, 1, demote_headers),
    b("Table.TransformColumnTypes", 2, 3, transform_column_types),
    b("Table.TransformColumns", 2, 4, transform_columns).with(Meta::Cells),
    b("Table.RenameColumns", 2, 3, rename_columns).with(Meta::Cells),
    b("Table.SelectColumns", 2, 3, select_columns_fn).with(Meta::Cells),
    b("Table.RemoveColumns", 2, 3, remove_columns).with(Meta::Cells),
    b("Table.ReorderColumns", 2, 3, reorder_columns).with(Meta::Cells),
    b("Table.DuplicateColumn", 3, 4, duplicate_column),
    b("Table.PrefixColumns", 2, 2, prefix_columns).with(Meta::Cells),
    b("Table.SelectRows", 2, 2, select_rows).with(Meta::Cells),
    b("Table.AddColumn", 3, 4, add_column).with(Meta::Cells),
    b("Table.AddIndexColumn", 2, 5, add_index_column).with(Meta::Cells),
    b("Table.Sort", 2, 2, sort).with(Meta::Cells),
    b("Table.Distinct", 1, 2, distinct).with(Meta::Cells),
    b("Table.FirstN", 2, 2, first_n).with(Meta::Cells),
    b("Table.LastN", 2, 2, last_n).with(Meta::Cells),
    b("Table.Skip", 1, 2, skip).with(Meta::Cells),
    b("Table.RemoveFirstN", 1, 2, skip).with(Meta::Cells),
    b("Table.RemoveLastN", 1, 2, remove_last_n).with(Meta::Cells),
    b("Table.Range", 2, 3, range).with(Meta::Cells),
    b("Table.ReverseRows", 1, 1, reverse_rows).with(Meta::Cells),
    b("Table.Repeat", 2, 2, repeat),
    b("Table.ReplaceValue", 5, 5, replace_value),
    b("Table.ReplaceErrorValues", 2, 2, replace_error_values),
    b("Table.RemoveRowsWithErrors", 1, 2, remove_rows_with_errors),
    b("Table.SelectRowsWithErrors", 1, 2, select_rows_with_errors),
    b("Table.Group", 3, 5, group).with(Meta::Cells),
    b("Table.NestedJoin", 5, 7, nested_join),
    b("Table.Join", 4, 7, join),
    b("Table.ExpandTableColumn", 3, 4, expand_table_column),
    b("Table.ExpandRecordColumn", 3, 4, expand_record_column),
    b("Table.ExpandListColumn", 2, 2, expand_list_column),
    b("Table.Combine", 1, 2, combine_fn).with(Meta::First(&[])),
    b("Table.FillDown", 2, 2, fill_down),
    b("Table.FillUp", 2, 2, fill_up),
    b("Table.Unpivot", 4, 4, unpivot),
    b("Table.UnpivotOtherColumns", 4, 4, unpivot_other),
    b("Table.Pivot", 4, 5, pivot),
    b("Table.SplitColumn", 3, 6, split_column),
    b("Table.CombineColumns", 4, 4, combine_columns),
    b("Table.Transpose", 1, 2, transpose),
    b("Table.InsertRows", 3, 3, insert_rows),
    b("Table.Buffer", 1, 2, identity).with(Meta::Cells),
    b("Table.StopFolding", 1, 1, identity).with(Meta::Cells),
    b("Table.Max", 2, 3, table_max),
    b("Table.Min", 2, 3, table_min),
    b("Table.MatchesAnyRows", 2, 2, matches_any_rows),
    b("Table.MatchesAllRows", 2, 2, matches_all_rows),
    b("Table.Contains", 2, 3, contains),
    b("Table.PositionOf", 2, 4, position_of),
];

// ---------------------------------------------------------------------------
// Helpers.

const MISSING_ERROR: f64 = 0.0;
const MISSING_IGNORE: f64 = 1.0;
pub(crate) const MISSING_NULL: f64 = 2.0;

pub(crate) fn missing_mode(v: &Value) -> Res<f64> {
    Ok(opt_number(v)?.unwrap_or(MISSING_ERROR))
}

pub(crate) fn col(name: impl Into<Rc<str>>, ty: MType) -> Column {
    Column {
        name: name.into(),
        ty,
    }
}

fn any_cols(n: impl IntoIterator<Item = Rc<str>>) -> Vec<Column> {
    n.into_iter().map(|n| col(n, MType::any())).collect()
}

fn default_names(n: usize) -> Vec<Rc<str>> {
    (1..=n).map(|i| Rc::from(format!("Column{i}"))).collect()
}

pub(crate) fn index_of(t: &Table, name: &str) -> Res<usize> {
    match t.index(name) {
        Some(i) => Ok(i),
        None => missing_column(name),
    }
}

pub(crate) fn make(interp: &mut Interp, columns: Vec<Column>, rows: Vec<Vec<Value>>) -> Res<Value> {
    make_rows(interp, columns, rows.into())
}

/// [`make`] with rows in either form.
pub(crate) fn make_rows(interp: &mut Interp, columns: Vec<Column>, rows: Rows) -> Res<Value> {
    interp.check_rows(rows.len())?;
    // most tables are narrow: a hash is worth it only for a wide one
    let mut seen: HashSet<&str> = HashSet::new();
    let wide = columns.len() > 32;
    for (i, c) in columns.iter().enumerate() {
        let repeated = if wide {
            !seen.insert(&c.name)
        } else {
            columns.iter().take(i).any(|d| d.name == c.name)
        };
        if repeated {
            return name_taken(&c.name);
        }
    }
    if columns.len() > interp.limits.max_columns {
        return crate::m::value::fatal(crate::Error::LimitExceeded(format!(
            "{} columns (max {})",
            columns.len(),
            interp.limits.max_columns
        )));
    }
    Ok(Value::table(Table {
        columns,
        rows,
        keys: Vec::new(),
        partition: None,
        cube: None,
    }))
}

pub(crate) fn row_fn(interp: &mut Interp, t: &Table, row: &[Value], f: &Value) -> Res<Value> {
    let names = t.names();
    interp.call(
        f,
        vec![Value::Record(Rc::new(Record {
            names,
            view_error: false,
            ty: None,
            values: row.to_vec().into(),
        }))],
    )
}

/// Calls `f` on every row of `source`, a table that may have metadata on its cells, with a shared
/// names vector.
fn map_rows(
    interp: &mut Interp,
    source: &Value,
    f: &Value,
    mut each: impl FnMut(&mut Interp, usize, Res<Value>) -> Res<()>,
) -> Res<()> {
    let t = tbl(source.plain())?;
    let names = t.names();
    for (i, row) in t.rows.iter().enumerate() {
        interp.tick(1)?;
        let rec = Value::Record(Rc::new(Record {
            names: names.clone(),
            view_error: false,
            ty: None,
            values: row.clone().into(),
        }));
        let r = interp.call_whole(f, vec![source.described_row(i, rec)]);
        each(interp, i, r)?;
    }
    Ok(())
}

pub(crate) fn truthy(v: Res<Value>) -> Res<bool> {
    match v? {
        Value::Logical(b) => Ok(b),
        Value::Null => Ok(false),
        other => conv_err(&other, "Logical"),
    }
}

/// Canonical hash key for scalar values (`None` for lists/records/tables).
pub(crate) fn hash_key(values: &[&Value], ignore_case: bool) -> Option<String> {
    let mut s = String::new();
    for v in values {
        match v {
            Value::Null => s.push('n'),
            Value::Logical(b) => s.push(if *b { 'T' } else { 'F' }),
            Value::Number(n) => {
                let n = if n.f() == 0.0 { 0.0 } else { n.f() };
                s.push('#');
                s.push_str(&n.to_bits().to_string());
            }
            Value::Text(t) => {
                let t = if ignore_case {
                    std::borrow::Cow::Owned(t.to_uppercase())
                } else {
                    std::borrow::Cow::Borrowed(&**t)
                };
                // its length first: it may hold what separates two keys
                s.push_str(&t.len().to_string());
                s.push('"');
                s.push_str(&t);
            }
            Value::Date(d) => s.push_str(&format!("D{d}")),
            Value::DateTime(d) => s.push_str(&format!("T{d}")),
            Value::Time(d) => s.push_str(&format!("t{d}")),
            Value::Duration(d) => s.push_str(&format!("d{d}")),
            Value::DateTimeZone(d, o) => s.push_str(&format!(
                "z{}",
                d.saturating_sub(i64::from(*o) * TICKS_PER_MINUTE)
            )),
            _ => return None,
        }
        s.push('\u{1}');
    }
    Some(s)
}

fn keys_equal(a: &[&Value], b: &[&Value], ignore_case: bool) -> bool {
    a.len() == b.len()
        && a.iter().zip(b.iter()).all(|(x, y)| match (x, y) {
            (Value::Text(p), Value::Text(q)) if ignore_case => p.to_uppercase() == q.to_uppercase(),
            _ => values_equal(x, y),
        })
}

/// Groups row indices by key, in order of first appearance.
pub(crate) fn group_rows(
    interp: &mut Interp,
    keys: &[Vec<&Value>],
    ignore_case: bool,
) -> Res<Vec<Vec<usize>>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut complex: Vec<usize> = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        interp.tick(1)?;
        match hash_key(k, ignore_case) {
            Some(h) => {
                if let Some(&g) = index.get(&h) {
                    if let Some(grp) = groups.get_mut(g) {
                        grp.push(i);
                    }
                } else {
                    index.insert(h, groups.len());
                    groups.push(vec![i]);
                }
            }
            None => {
                let mut hit = None;
                for &g in &complex {
                    let first = groups
                        .get(g)
                        .and_then(|grp| grp.first())
                        .and_then(|&r| keys.get(r));
                    interp.tick(1)?;
                    if first.is_some_and(|f| keys_equal(f, k, ignore_case)) {
                        hit = Some(g);
                        break;
                    }
                }
                match hit.and_then(|g| groups.get_mut(g)) {
                    Some(grp) => grp.push(i),
                    None => {
                        complex.push(groups.len());
                        groups.push(vec![i]);
                    }
                }
            }
        }
    }
    Ok(groups)
}

pub(crate) fn sub_table(t: &Table, rows: &[usize]) -> Table {
    with_rows(t, t.rows.gather(rows))
}

/// `t` with some of its rows.
pub(crate) fn with_rows(t: &Table, rows: Rows) -> Table {
    Table {
        columns: t.columns.clone(),
        rows,
        keys: t.keys.clone(),
        partition: t.partition.clone(),
        cube: None,
    }
}

/// Whether some cell of `t` is an error.
pub(crate) fn has_error(t: &Table) -> bool {
    let is = |v: &Value| matches!(v, Value::Error(_));
    match t.rows.held_cols() {
        Some(cols) => cols
            .iter()
            .any(|c| c.has_odd() && c.cells().is_none_or(|c| c.odd().iter().any(is))),
        None => t.rows.iter().flatten().any(is),
    }
}

/// A table without rows whose columns have these names.
pub(crate) fn of_names(names: &[Rc<str>]) -> Table {
    Table {
        columns: names.iter().map(|n| col(Rc::clone(n), MType::any())).collect(),
        rows: Vec::new().into(),
        keys: Vec::new(),
        partition: None,
        cube: None,
    }
}

/// A column count, checked against `max_columns` before anything is allocated.
pub(crate) fn column_count_arg(interp: &Interp, v: &Value) -> Res<usize> {
    let n = count(v)?;
    if n > interp.limits.max_columns {
        return crate::m::value::fatal(crate::Error::LimitExceeded(format!(
            "{n} columns (max {})",
            interp.limits.max_columns
        )));
    }
    Ok(n)
}

/// Column types from a `type table` value, a list of names or a count.
fn header(interp: &Interp, v: &Value, width: usize) -> Res<Vec<Column>> {
    match v {
        Value::Null => Ok(any_cols(default_names(width))),
        Value::Number(_) => Ok(any_cols(default_names(column_count_arg(interp, v)?))),
        Value::List(_) => Ok(any_cols(names(v)?)),
        Value::Type(t) => match (&t.kind, &t.fields) {
            (Kind::Table | Kind::Record, Some(f)) => {
                Ok(f.iter().map(|(n, t)| col(n.clone(), t.clone())).collect())
            }
            _ => expr_err("A table type was expected."),
        },
        other => conv_err(other, "Type"),
    }
}

// ---------------------------------------------------------------------------
// Construction.

fn rows_from_lists(
    interp: &mut Interp,
    rows: &[Value],
    width: Option<usize>,
) -> Res<(usize, Vec<Vec<Value>>)> {
    let mut out = Vec::with_capacity(rows.len());
    let mut w = width;
    for r in rows {
        interp.tick(1)?;
        // Cell errors stay in their cells; only the row list itself must be readable.
        let row = list(&r.clone().check()?)?.to_vec();
        let n = *w.get_or_insert(row.len());
        if row.len() != n {
            return expr_err(format!(
                "{} keys were specified, but {} values were provided.",
                n,
                row.len()
            ));
        }
        out.push(row);
    }
    Ok((w.unwrap_or(0), out))
}

fn hash_table(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if arg(a, 0).is_null() {
        return from_rows(interp, &[arg(a, 1).clone(), Value::Null]);
    }
    let rows = list(arg(a, 1))?.clone();
    let cols = match arg(a, 0) {
        Value::Number(_) => any_cols(default_names(column_count_arg(interp, arg(a, 0))?)),
        other => header(interp, other, 0)?,
    };
    let (_, rows) = rows_from_lists(interp, &rows, Some(cols.len()))?;
    make(interp, cols, rows)
}

fn from_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let rows = list(arg(a, 0))?.clone();
    let hdr = arg(a, 1);
    let declared = match hdr {
        Value::Null => None,
        v => Some(header(interp, v, 0)?),
    };
    let (w, rows) = rows_from_lists(interp, &rows, declared.as_ref().map(Vec::len))?;
    let cols = declared.unwrap_or_else(|| any_cols(default_names(w)));
    make(interp, cols, rows)
}

fn from_records(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let recs = items(arg(a, 0))?;
    let missing = missing_mode(arg(a, 2))?;
    if missing == MISSING_IGNORE {
        return expr_err("Table.FromRecords cannot ignore a missing field.");
    }
    let cols: Vec<Column> = match arg(a, 1) {
        Value::Null => match recs.first() {
            Some(Value::Record(r)) => any_cols(r.names.iter().cloned()),
            Some(other) => return conv_err(other, "Record"),
            None => Vec::new(),
        },
        v => header(interp, v, 0)?,
    };
    let names: Vec<Rc<str>> = cols.iter().map(|c| c.name.clone()).collect();
    let mut places = Places::default();
    // a large table's rows are written into columns
    let mut made: Vec<Joined> = if recs.len() < MANY_RECORDS || interp.by_rows {
        Vec::new()
    } else {
        names.iter().map(|_| Joined::with_capacity(recs.len())).collect()
    };
    let by_column = !made.is_empty();
    let mut rows = Vec::with_capacity(if by_column { 0 } else { recs.len() });
    for r in &recs {
        interp.tick(1)?;
        let r = record(r)?;
        let mut row = Vec::with_capacity(if by_column { 0 } else { cols.len() });
        for (i, v) in places.values(r, &names).enumerate() {
            let v = match v {
                Some(v) => v,
                None if missing == MISSING_NULL => &Value::Null,
                None => {
                    let name = names.get(i).map_or("", |n| n);
                    return missing_field(name, &Value::Record(r.clone()));
                }
            };
            match made.get_mut(i) {
                Some(col) => col.push(v),
                None => row.push(v.clone()),
            }
        }
        if !by_column {
            rows.push(row);
        }
    }
    if by_column {
        return make_rows(interp, cols, Rows::of_joined(recs.len(), made));
    }
    make(interp, cols, rows)
}

/// Fewest records `Table.FromRecords` writes into columns.
pub(crate) const MANY_RECORDS: usize = if cfg!(test) { 20 } else { 256 };

fn from_columns(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let lists = items(arg(a, 0))?;
    let lists: Vec<Rc<Values>> = lists.iter().map(|l| list(l).cloned()).collect::<Res<_>>()?;
    let height = lists.iter().map(|l| l.len()).max().unwrap_or(0);
    let cols = header(interp, arg(a, 1), lists.len())?;
    let mut rows = Vec::with_capacity(height);
    for i in 0..height {
        interp.tick(1)?;
        rows.push(
            (0..cols.len())
                .map(|c| {
                    lists
                        .get(c)
                        .and_then(|l| l.get(i))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect(),
        );
    }
    make(interp, cols, rows)
}

fn from_list(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let src = items(arg(a, 0))?;
    let splitter = arg(a, 1).clone();
    let default = arg(a, 3).clone();
    let extra = opt_number(arg(a, 4))?.unwrap_or(1.0);
    let mut split_rows: Vec<Vec<Value>> = Vec::with_capacity(src.len());
    for v in &src {
        interp.tick(1)?;
        let parts = match &splitter {
            Value::Null => match v {
                Value::Text(t) => t.split(',').map(Value::text).collect(),
                other => return conv_err(other, "Text"),
            },
            f => match interp.call(f, vec![v.clone()])? {
                Value::List(l) => l.to_vec(),
                other => vec![other],
            },
        };
        split_rows.push(parts);
    }
    let cols = match arg(a, 2) {
        Value::Null => any_cols(default_names(
            split_rows.iter().map(Vec::len).max().unwrap_or(1).max(1),
        )),
        v => header(interp, v, 0)?,
    };
    let w = cols.len();
    let mut rows = Vec::with_capacity(split_rows.len());
    for mut r in split_rows {
        if r.len() > w {
            match extra as i64 {
                2 => r.truncate(w),
                0 => {
                    let rest: Vec<Value> = r.split_off(w.saturating_sub(1));
                    r.push(Value::list(rest));
                }
                _ => return expr_err("There were more columns in the result than expected."),
            }
        }
        r.resize(w, default.clone());
        rows.push(r);
    }
    make(interp, cols, rows)
}

/// `Table.FromValue(value, [DefaultColumnName])`: a record's fields as rows, a list's items as the
/// rows of one column, or one cell; a table is itself.
fn from_value(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let v = arg(a, 0).clone();
    let name: Rc<str> = match arg(a, 1) {
        Value::Null => "Value".into(),
        o => match record(o)?.get("DefaultColumnName") {
            None | Some(Value::Null) => "Value".into(),
            Some(n) => text(n)?.into(),
        },
    };
    match v {
        Value::Record(r) => {
            let rows = r
                .names
                .iter()
                .zip(r.values.iter())
                .map(|(n, v)| vec![Value::Text(n.clone()), v.clone()])
                .collect();
            make(interp, any_cols(["Name".into(), "Value".into()]), rows)
        }
        Value::List(l) => make(
            interp,
            any_cols([name]),
            l.iter().map(|v| vec![v.clone()]).collect(),
        ),
        other => make(interp, any_cols([name]), vec![vec![other]]),
    }
}

/// `v` with the columns `added` it lacks at its end, all null (`MissingField.UseNull`).
fn with_null_columns(interp: &mut Interp, v: Value, added: &[Column]) -> Res<Value> {
    if added.is_empty() {
        return Ok(v);
    }
    let t = tbl(&v)?.clone();
    let names = t.columns.iter().chain(added);
    let names = Value::list(names.map(|c| Value::Text(c.name.clone())).collect());
    let out = select_columns(interp, &t, &names, &Value::num(MISSING_NULL))?;
    let mut out = Table::clone(tbl(&out)?);
    for (c, a) in out.columns.iter_mut().skip(t.columns.len()).zip(added) {
        c.ty = a.ty.clone().nullable();
    }
    Ok(Value::table(out))
}

/// Notes the column `name` as one to add as null, once.
fn add_missing(added: &mut Vec<Column>, name: &str, ty: MType) {
    if !added.iter().any(|c| &*c.name == name) {
        added.push(col(name, ty));
    }
}

fn to_rows(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?;
    Ok(Value::list(
        t.rows
            .iter()
            .enumerate()
            .map(|(i, r)| arg(a, 0).described_row(i, Value::list(r.clone())))
            .collect(),
    ))
}

fn to_records(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?;
    let names = t.names();
    Ok(Value::list(
        t.rows
            .iter()
            .enumerate()
            .map(|(i, r)| {
                let made = Value::Record(Rc::new(Record {
                    names: names.clone(),
                    view_error: false,
                    ty: None,
                    values: r.clone().into(),
                }));
                arg(a, 0).described_row(i, made)
            })
            .collect(),
    ))
}

fn to_columns(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?;
    Ok(Value::list(
        (0..t.columns.len())
            .map(|c| {
                let made = Value::list(
                    t.rows
                        .iter()
                        .map(|r| r.get(c).cloned().unwrap_or(Value::Null))
                        .collect(),
                );
                arg(a, 0).described_column(c, made)
            })
            .collect(),
    ))
}

fn transform_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?;
    let f = func(arg(a, 1))?.clone();
    let counted = interp.counted();
    if !arg(a, 0).has_described_items()
        && !(interp.describes && may_describe(interp, &f))
        && let Some(made) = columns::transform_rows(interp, t, &f)?
    {
        if !(interp.describes && may_describe(interp, &f)) {
            return Ok(Value::list(
                (0..t.rows.len()).map(|row| made.value(row)).collect(),
            ));
        }
        // a name it was the first to read has metadata, as in `add_column`
        interp.set_counted(counted);
    }
    let mut out = Vec::with_capacity(t.rows.len());
    map_rows(interp, arg(a, 0), &f, |_, _, r| {
        out.push(Value::store(r)?);
        Ok(())
    })?;
    Ok(Value::list(out))
}

fn column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let name = text(arg(a, 1))?;
    let made = interp.field(&Value::Table(Rc::clone(&t)), name, false)?;
    Ok(match t.index(name) {
        Some(c) => arg(a, 0).described_column(c, made),
        None => made,
    })
}

fn column_names(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    Ok(Value::list(
        t.columns.iter().map(|c| Value::Text(c.name.clone())).collect(),
    ))
}

fn column_count(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::num(tbl(arg(a, 0))?.columns.len() as f64))
}

pub(super) fn row_count(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::num(tbl(arg(a, 0))?.rows.len() as f64))
}

fn is_empty(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(Value::Logical(tbl(arg(a, 0))?.rows.is_empty()))
}

fn first(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?;
    Ok(match t.rows.is_empty() {
        false => arg(a, 0).described_row(0, row_record(t, &t.rows.row(0))),
        true => arg(a, 1).clone(),
    })
}

fn last(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?;
    Ok(match t.rows.len().checked_sub(1) {
        Some(i) => arg(a, 0).described_row(i, row_record(t, &t.rows.row(i))),
        None => arg(a, 1).clone(),
    })
}

fn first_value(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    match t.rows.is_empty() || t.columns.is_empty() {
        false => t.rows.value(0, 0).check(),
        true => Ok(arg(a, 1).clone()),
    }
}

fn has_columns(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    let n = names(arg(a, 1))?;
    Ok(Value::Logical(n.iter().all(|n| t.index(n).is_some())))
}

fn identity(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(arg(a, 0).clone())
}

// ---------------------------------------------------------------------------
// Headers and column shape.

/// Column names made different from those before them: `Name`, `Name_1`, `Name_2`…
#[derive(Default)]
pub(crate) struct UniqueNames {
    taken: HashSet<Rc<str>>,
    /// The first number not tried yet of each repeated name: the numbers before it are taken.
    next: HashMap<Rc<str>, usize>,
}

impl UniqueNames {
    pub(crate) fn name(&mut self, base: &str) -> Rc<str> {
        let base: Rc<str> = base.into();
        if self.taken.insert(base.clone()) {
            return base;
        }
        let i = self.next.entry(base.clone()).or_insert(1);
        loop {
            let candidate: Rc<str> = format!("{base}_{i}").into();
            *i += 1;
            if self.taken.insert(candidate.clone()) {
                return candidate;
            }
        }
    }
}

pub(crate) fn promote_headers(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let all_scalars = match arg(a, 1) {
        Value::Record(r) => matches!(r.get("PromoteAllScalars"), Some(Value::Logical(true))),
        _ => false,
    };
    let culture = super::culture_arg(interp, arg(a, 1))?;
    promote(interp, &t, all_scalars, &culture)
}

/// `Table.PromoteHeaders(t, [PromoteAllScalars = true])`.
pub(crate) fn promote_all(interp: &mut Interp, v: &Value) -> Res<Value> {
    let t = tbl(v)?.clone();
    let culture = interp.culture.clone();
    promote(interp, &t, true, &culture)
}

fn promote(
    interp: &mut Interp,
    t: &Rc<Table>,
    all_scalars: bool,
    culture: &convert::CultureInfo,
) -> Res<Value> {
    if t.rows.is_empty() {
        return Ok(Value::Table(t.clone()));
    }
    let mut cols: Vec<Column> = Vec::with_capacity(t.columns.len());
    let mut names = UniqueNames::default();
    for (i, c) in t.columns.iter().enumerate() {
        let v = t.rows.value(0, i).check()?;
        let name: Option<String> = match &v {
            Value::Text(s) => Some(s.to_string()),
            Value::Null => None,
            Value::Number(_) => convert::to_text(&v, culture),
            other if all_scalars => convert::to_text(other, culture),
            _ => None,
        };
        let name = match name {
            Some(n) if !n.is_empty() => n,
            Some(_) | None => c.name.to_string(),
        };
        let name = names.name(&name);
        cols.push(col(name, MType::any()));
    }
    make_rows(interp, cols, t.rows.range(1..t.rows.len()))
}

fn demote_headers(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    interp.check_room(t.rows.len().saturating_mul(t.columns.len()).saturating_mul(9))?;
    if let Some(rows) = unfold::demote(interp, t) {
        return make_rows(interp, any_cols(default_names(t.columns.len())), rows);
    }
    let mut rows = Vec::with_capacity(t.rows.len() + 1);
    rows.push(t.columns.iter().map(|c| Value::Text(c.name.clone())).collect());
    rows.extend(t.rows.iter().cloned());
    let cols = any_cols(default_names(t.columns.len()));
    make(interp, cols, rows)
}

/// `{"A", fn}` / `{{"A", fn}, {"B", fn}}` → pairs.
pub(crate) fn pairs(v: &Value) -> Res<Vec<Vec<Value>>> {
    let l = items(v)?;
    if l.first().is_some_and(|x| !matches!(x, Value::List(_))) {
        return Ok(vec![l]);
    }
    l.iter().map(items).collect()
}

fn transform_column_types(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let culture = super::culture_arg(interp, arg(a, 2))?;
    let missing = match arg(a, 2) {
        Value::Record(r) => missing_mode(r.get("MissingField").unwrap_or(&Value::Null))?,
        _ => MISSING_ERROR,
    };
    let mut cols = t.columns.clone();
    let mut added: Vec<Column> = Vec::new();
    let mut ops: Vec<(usize, MType)> = Vec::new();
    for p in pairs(arg(a, 1))? {
        let name = text(p.first().unwrap_or(&Value::Null))?;
        let ty = mtype(p.get(1).unwrap_or(&Value::Null))?;
        let Some(i) = t.index(name) else {
            if missing == MISSING_NULL {
                add_missing(&mut added, name, ty);
            } else if missing != MISSING_IGNORE {
                return missing_column(name);
            }
            continue;
        };
        if let Some(c) = cols.get_mut(i) {
            c.ty = ty.clone();
        }
        ops.push((i, ty));
    }
    if let Some(rows) = columns::convert(interp, &t, &ops, &culture)? {
        let out = make_rows(interp, cols, rows)?;
        return with_null_columns(interp, out, &added);
    }
    let losing: Vec<_> = ops
        .iter()
        .map(|(i, ty)| columns::losing(interp, &t, *i, ty))
        .collect();
    let mut rows = t.rows.to_vec();
    for row in &mut rows {
        interp.tick(ops.len() as u64)?;
        for ((i, ty), losing) in ops.iter().zip(&losing) {
            if let Some(cell) = row.get_mut(*i) {
                if matches!(cell, Value::Error(_)) {
                    continue;
                }
                convert::note_changed(losing.as_ref(), cell, &culture);
                let r = convert::convert_to(cell, ty, &culture);
                *cell = Value::store(r)?;
            }
        }
    }
    let out = make(interp, cols, rows)?;
    with_null_columns(interp, out, &added)
}

fn transform_columns(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let missing = missing_mode(arg(a, 3))?;
    let mut cols = t.columns.clone();
    let mut added: Vec<Column> = Vec::new();
    let mut ops: Vec<(usize, Value)> = Vec::new();
    for p in pairs(arg(a, 1))? {
        let name = text(p.first().unwrap_or(&Value::Null))?;
        let f = func(p.get(1).unwrap_or(&Value::Null))?.clone();
        let Some(i) = t.index(name) else {
            if missing == MISSING_NULL {
                add_missing(&mut added, name, p.get(2).map_or(Ok(MType::any()), mtype)?);
            } else if missing != MISSING_IGNORE {
                return missing_column(name);
            }
            continue;
        };
        if let (Some(c), Some(ty)) = (cols.get_mut(i), p.get(2)) {
            c.ty = mtype(ty)?;
        } else if let Some(c) = cols.get_mut(i) {
            c.ty = MType::any();
        }
        ops.push((i, f));
    }
    let default = match arg(a, 2) {
        Value::Null => None,
        f => Some(func(f)?.clone()),
    };
    if default.is_some() {
        for (i, c) in cols.iter_mut().enumerate() {
            if !ops.iter().any(|(j, _)| *j == i) {
                c.ty = MType::any();
            }
        }
    }
    let describes = |interp: &Interp| {
        interp.describes
            && ops
                .iter()
                .map(|(_, f)| f)
                .chain(&default)
                .any(|f| may_describe(interp, f))
    };
    let counted = interp.counted();
    let mut again = None;
    if !arg(a, 0).has_described_items()
        && !describes(interp)
        && let Some(rows) = columns::transform(interp, &t, &ops, default.as_ref())?
    {
        if !describes(interp) {
            let out = make_rows(interp, cols, rows)?;
            return with_null_columns(interp, out, &added);
        }
        again = Some(interp.counted());
        interp.set_counted(counted);
    }
    let mut rows = t.rows.to_vec();
    let mut described = Vec::new();
    for (at, row) in rows.iter_mut().enumerate() {
        // the cells as the functions get them, with their metadata
        let source = match arg(a, 0).has_described_items() {
            true => arg(a, 0).described_row(at, Value::list(row.clone())).woven(),
            false => Value::Null,
        };
        for i in 0..row.len() {
            let f = match ops.iter().find(|(j, _)| *j == i) {
                Some((_, f)) => f,
                None => match &default {
                    Some(f) => f,
                    None => continue,
                },
            };
            interp.tick(1)?;
            if let Some(cell) = row.get_mut(i) {
                if matches!(cell, Value::Error(_)) {
                    continue;
                }
                let whole = match &source {
                    Value::List(l) => l.get(i).cloned().unwrap_or(Value::Null),
                    _ => cell.clone(),
                };
                let made = Value::store(interp.call_whole(f, vec![whole]))?;
                *cell = made.plain().clone();
                if matches!(made, Value::Described(_)) {
                    described.push((at, i, made));
                }
            }
        }
    }
    // (the steps of the work done twice are counted once)
    again.into_iter().for_each(|n| interp.set_counted(n));
    let out = make(interp, cols, rows)?;
    let out = with_null_columns(interp, out, &added)?;
    // the cells of the other columns keep theirs
    let kept = |c: usize| (default.is_none() && !ops.iter().any(|(j, _)| *j == c)).then_some(c);
    Ok(arg(a, 0).describing_columns(out, |_, c| kept(c), described))
}

fn rename_columns(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let missing = missing_mode(arg(a, 2))?;
    let mut cols = t.columns.clone();
    let mut added: Vec<Column> = Vec::new();
    for p in pairs(arg(a, 1))? {
        let old = text(p.first().unwrap_or(&Value::Null))?;
        let new = text(p.get(1).unwrap_or(&Value::Null))?;
        // the names are those of the table given: two columns may exchange theirs
        match t.index(old).and_then(|i| cols.get_mut(i)) {
            Some(c) => c.name = new.into(),
            None if missing == MISSING_ERROR => return missing_column(old),
            None if missing == MISSING_NULL => add_missing(&mut added, new, MType::any()),
            None => {}
        }
    }
    let out = make_rows(interp, cols, t.rows.clone())?;
    let out = with_null_columns(interp, out, &added)?;
    Ok(arg(a, 0).describing_columns(out, |_, c| Some(c), Vec::new()))
}

pub(crate) fn select_columns(
    interp: &mut Interp,
    t: &Rc<Table>,
    which: &Value,
    missing: &Value,
) -> Res<Value> {
    let missing = missing_mode(missing)?;
    let wanted = names(which)?;
    let mut src: Vec<Option<usize>> = Vec::with_capacity(wanted.len());
    let mut cols = Vec::with_capacity(wanted.len());
    for n in &wanted {
        match t.index(n) {
            Some(i) => {
                src.push(Some(i));
                cols.push(
                    t.columns
                        .get(i)
                        .cloned()
                        .unwrap_or_else(|| col(n.clone(), MType::any())),
                );
            }
            None if missing == MISSING_NULL => {
                src.push(None);
                cols.push(col(n.clone(), MType::any()));
            }
            None if missing == MISSING_IGNORE => {}
            None => return missing_column(n),
        }
    }
    interp.tick(t.rows.len() as u64)?;
    if let Some(rows) = columns::select(interp, t, &src) {
        return make_rows(interp, cols, rows);
    }
    let rows = t
        .rows
        .iter()
        .map(|r| {
            src.iter()
                .map(|s| s.and_then(|i| r.get(i)).cloned().unwrap_or(Value::Null))
                .collect()
        })
        .collect();
    make(interp, cols, rows)
}

fn select_columns_fn(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let out = select_columns(interp, &t, arg(a, 1), arg(a, 2))?;
    Ok(arg(a, 0).describing_named(out))
}

fn remove_columns(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let missing = missing_mode(arg(a, 2))?;
    let drop = names(arg(a, 1))?;
    for n in &drop {
        if t.index(n).is_none() && missing == MISSING_ERROR {
            return missing_column(n);
        }
    }
    let keep: Vec<Value> = t
        .columns
        .iter()
        .filter(|c| !drop.contains(&c.name))
        .map(|c| Value::Text(c.name.clone()))
        .collect();
    let out = select_columns(interp, &t, &Value::list(keep), &Value::Null)?;
    Ok(arg(a, 0).describing_named(out))
}

fn reorder_columns(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut t = tbl(arg(a, 0).plain())?.clone();
    let missing = missing_mode(arg(a, 2))?;
    if missing == MISSING_NULL {
        // the columns the table lacks are added at its end, then take their place in the order
        let mut added: Vec<Column> = Vec::new();
        for n in names(arg(a, 1))?.iter().filter(|n| t.index(n).is_none()) {
            add_missing(&mut added, n, MType::any());
        }
        t = tbl(&with_null_columns(interp, Value::Table(t), &added)?)?.clone();
    }
    let order: Vec<Rc<str>> = names(arg(a, 1))?
        .into_iter()
        .filter(|n| t.index(n).is_some() || missing == MISSING_ERROR)
        .collect();
    for n in &order {
        index_of(&t, n)?;
    }
    // Columns named in `order` take the slots those columns occupy, in the new order.
    let mut slots: Vec<Rc<str>> = t.columns.iter().map(|c| c.name.clone()).collect();
    let positions: Vec<usize> = slots
        .iter()
        .enumerate()
        .filter(|(_, n)| order.contains(n))
        .map(|(i, _)| i)
        .collect();
    for (p, n) in positions.iter().zip(order.iter()) {
        if let Some(s) = slots.get_mut(*p) {
            *s = n.clone();
        }
    }
    let list = Value::list(slots.into_iter().map(Value::Text).collect());
    let out = select_columns(interp, &t, &list, &Value::Null)?;
    Ok(arg(a, 0).describing_named(out))
}

fn duplicate_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let i = index_of(&t, text(arg(a, 1))?)?;
    let name = text(arg(a, 2))?;
    let ty = match arg(a, 3) {
        Value::Null => t.columns.get(i).map_or_else(MType::any, |c| c.ty.clone()),
        v => mtype(v)?,
    };
    let mut cols = t.columns.clone();
    cols.push(col(name, ty));
    let src: Vec<Option<usize>> = (0..t.columns.len()).chain([i]).map(Some).collect();
    if let Some(rows) = columns::select(interp, &t, &src) {
        return make_rows(interp, cols, rows);
    }
    let rows = t
        .rows
        .iter()
        .map(|r| {
            let mut r = r.clone();
            r.push(r.get(i).cloned().unwrap_or(Value::Null));
            r
        })
        .collect();
    make(interp, cols, rows)
}

fn prefix_columns(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let p = text(arg(a, 1))?;
    let cols = t
        .columns
        .iter()
        .map(|c| col(format!("{p}.{}", c.name), c.ty.clone()))
        .collect();
    let out = make_rows(interp, cols, t.rows.clone())?;
    Ok(arg(a, 0).describing_columns(out, |_, c| Some(c), Vec::new()))
}

// ---------------------------------------------------------------------------
// Rows.

fn select_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let mut t = tbl(arg(a, 0).plain())?.clone();
    let f = func(arg(a, 1))?.clone();
    let mut source = arg(a, 0);
    let tried;
    if !source.has_described_items() {
        if let Some((rows, whole)) = interp.rows_to_try(&t, &f)? {
            interp.tick((rows.len() as u64).saturating_add(1))?;
            t = Rc::new(sub_table(&t, &rows));
            if whole {
                return Ok(Value::Table(t));
            }
            tried = Value::Table(t.clone());
            source = &tried;
        }
        if let Some(rows) = columns::filter(interp, &t, &f)? {
            return Ok(Value::table(with_rows(&t, rows)));
        }
    }
    let mut keep = Vec::new();
    map_rows(interp, source, &f, |_, i, r| {
        if truthy(r.map(Value::bare))? {
            keep.push(i);
        }
        Ok(())
    })?;
    Ok(source.describing_rows(Value::table(sub_table(&t, &keep)), keep))
}

fn add_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let name = text(arg(a, 1))?;
    let f = func(arg(a, 2))?.clone();
    let ty = mtype(arg(a, 3))?;
    let mut cols = t.columns.clone();
    cols.push(col(name, ty));
    let counted = interp.counted();
    let mut again = None;
    if !arg(a, 0).has_described_items()
        && !(interp.describes && may_describe(interp, &f))
        && let Some(rows) = columns::add(interp, &t, &f)?
    {
        if !(interp.describes && may_describe(interp, &f)) {
            return make_rows(interp, cols, rows);
        }
        // a name it was the first to read has metadata: the rows are made again, with it
        again = Some(interp.counted());
        interp.set_counted(counted);
    }
    let mut rows = t.rows.to_vec();
    let last = t.columns.len();
    let mut described = Vec::new();
    map_rows(interp, arg(a, 0), &f, |_, i, r| {
        let v = Value::store(r)?;
        if let Some(row) = rows.get_mut(i) {
            row.push(v.plain().clone());
        }
        if matches!(v, Value::Described(_)) {
            described.push((i, last, v));
        }
        Ok(())
    })?;
    again.into_iter().for_each(|n| interp.set_counted(n));
    let out = make(interp, cols, rows)?;
    Ok(arg(a, 0).describing_columns(out, |_, c| Some(c), described))
}

fn add_index_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let name = text(arg(a, 1))?;
    let start_num = super::opt_num(arg(a, 2))?;
    let start = start_num.map_or(0.0, |n| n.f());
    let step = opt_number(arg(a, 3))?.unwrap_or(1.0);
    let ty = match arg(a, 4) {
        Value::Null => MType::facet(Kind::Number, crate::m::value::Facet::Int64),
        v => mtype(v)?,
    };
    let mut cols = t.columns.clone();
    cols.push(col(name, ty));
    let at = |i: usize| match start_num {
        Some(n) if i == 0 => Value::Number(n),
        _ => Value::num(start + step * i as f64),
    };
    if let Some(rows) = columns::push(interp, &t, at) {
        let out = make_rows(interp, cols, rows)?;
        return Ok(arg(a, 0).describing_columns(out, |_, c| Some(c), Vec::new()));
    }
    let rows = t
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let mut r = r.clone();
            r.push(at(i));
            r
        })
        .collect();
    let out = make(interp, cols, rows)?;
    Ok(arg(a, 0).describing_columns(out, |_, c| Some(c), Vec::new()))
}

/// One sort criterion: a column index or key function, and descending.
pub(crate) enum Key {
    Col(usize),
    Fn(Value),
}

pub(crate) fn criteria(t: &Table, v: &Value) -> Res<Vec<(Key, bool)>> {
    let one = |x: &Value| -> Res<(Key, bool)> {
        match x {
            Value::Text(n) => Ok((Key::Col(index_of(t, n)?), false)),
            Value::Function(_) => {
                if Interp::arity(x) == 2 {
                    return unsupported(
                        "a two-argument comparer function among several criteria or outside `Table.Sort`",
                    );
                }
                Ok((Key::Fn(x.clone()), false))
            }
            Value::List(l) => {
                let k = match l.first() {
                    Some(Value::Text(n)) => Key::Col(index_of(t, n)?),
                    Some(f @ Value::Function(_)) => Key::Fn(f.clone()),
                    _ => return expr_err("A sort criterion must name a column."),
                };
                let desc = match l.get(1) {
                    Some(Value::Number(n)) => n.f() == 1.0,
                    None | Some(Value::Null) => false,
                    Some(other) => return conv_err(other, "Number"),
                };
                Ok((k, desc))
            }
            other => conv_err(other, "Text"),
        }
    };
    match v {
        Value::List(l) if l.first().is_some_and(|x| matches!(x, Value::List(_))) => {
            l.iter().map(one).collect()
        }
        Value::List(l) if l.len() == 2 && matches!(l.get(1), Some(Value::Number(_))) => Ok(vec![one(v)?]),
        Value::List(l) => l.iter().map(one).collect(),
        other => Ok(vec![one(other)?]),
    }
}

fn sort(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    if let Some((f, desc)) = row_comparer(arg(a, 1)) {
        // The comparer is called with two rows as records.
        let n = t.rows.len() as u64;
        interp.tick(n.saturating_mul(64 - n.leading_zeros() as u64))?;
        let recs: Vec<Value> = t.rows.iter().map(|r| row_record(&t, r)).collect();
        let rec = |i: usize| recs.get(i).cloned().unwrap_or(Value::Null);
        let order = super::list::merge_sort((0..t.rows.len()).collect(), |&x, &y| {
            super::list::comparer_puts_second_first(interp, &f, rec(x), rec(y), desc)
        })?;
        return Ok(arg(a, 0).describing_rows(Value::table(sub_table(&t, &order)), order));
    }
    let order = sorted(interp, &t, arg(a, 1))?;
    Ok(arg(a, 0).describing_rows(Value::table(sub_table(&t, &order)), order))
}

/// The rows of `t` in the order of `Table.Sort(t, v)`.
pub(crate) fn sorted(interp: &mut Interp, t: &Table, v: &Value) -> Res<Vec<usize>> {
    let crit = criteria(t, v)?;
    match columns::order(interp, t, &crit)? {
        Some(order) => Ok(order),
        None => Ok(sorted_rows(interp, t, v)?.0),
    }
}

/// The first `n` rows of `Table.Sort(t, v)`, found without ordering every row: the keys of
/// every row are read (raising what the sort raises) and the best `n` kept, ties in their input
/// order as the stable sort keeps them. `None` when `v` is a comparer (the caller sorts).
pub(crate) fn top_rows(interp: &mut Interp, t: &Table, v: &Value, n: usize) -> Res<Option<Value>> {
    if row_comparer(v).is_some() {
        return Ok(None);
    }
    if n >= t.rows.len() {
        let order = sorted(interp, t, v)?;
        return Ok(Some(Value::table(sub_table(t, &order))));
    }
    let crit = criteria(t, v)?;
    if let Some(rows) = columns::first_rows(interp, t, &crit, n)? {
        return Ok(Some(Value::table(sub_table(t, &rows))));
    }
    let Some(mut heap) = TopRows::new(t, v, n)? else {
        return Ok(None);
    };
    heap.push(interp, &t.rows)?;
    Ok(Some(Value::table(heap.finish(t))))
}

/// The best `n` rows of a table by the criteria of `Table.Sort(t, v)`, found while the rows go
/// by ([`top_rows`]): the keys of every row are read (raising what the sort raises) and only the best `n` are
/// kept, ties in their input order as the stable sort keeps them.
struct TopRows {
    crit: Vec<(Key, bool)>,
    /// The criteria's orders, descending or not.
    desc: Rc<[bool]>,
    /// The table's column names, for a key function's record.
    names: Rc<Vec<Rc<str>>>,
    n: usize,
    /// The rows offered so far.
    seen: usize,
    heap: std::collections::BinaryHeap<Ranked>,
}

impl TopRows {
    /// The criteria `v` of `Table.Sort(t, v)`; `None` when it is a comparer (the caller sorts).
    fn new(t: &Table, v: &Value, n: usize) -> Res<Option<Self>> {
        if row_comparer(v).is_some() {
            return Ok(None);
        }
        let crit = criteria(t, v)?;
        let desc: Rc<[bool]> = crit.iter().map(|(_, d)| *d).collect();
        Ok(Some(Self {
            crit,
            desc,
            names: t.names(),
            n,
            seen: 0,
            heap: std::collections::BinaryHeap::new(),
        }))
    }

    /// Offers the rows of the table.
    fn push(&mut self, interp: &mut Interp, rows: &Rows) -> Res<()> {
        let log = 64 - (self.n as u64).leading_zeros() as u64;
        let names = Rc::clone(&self.names);
        for r in 0..rows.len() {
            interp.tick((self.crit.len() as u64).saturating_add(log))?;
            let mut key = Vec::with_capacity(self.crit.len());
            for (c, _) in &self.crit {
                key.push(match c {
                    Key::Col(i) => rows.value(r, *i).check()?,
                    Key::Fn(f) => interp.call(
                        f,
                        vec![Value::Record(Rc::new(Record {
                            names: names.clone(),
                            view_error: false,
                            ty: None,
                            values: rows.row(r).into(),
                        }))],
                    )?,
                });
            }
            let index = self.seen;
            self.seen = self.seen.saturating_add(1);
            let row = Ranked {
                key,
                index,
                desc: Rc::clone(&self.desc),
            };
            if self.heap.len() < self.n {
                self.heap.push(row);
            } else if self.heap.peek().is_some_and(|worst| row.cmp(worst).is_lt()) {
                self.heap.pop();
                self.heap.push(row);
            }
        }
        Ok(())
    }

    /// The table `t`'s best rows, in order.
    fn finish(self, t: &Table) -> Table {
        let best = self.heap.into_sorted_vec();
        let order: Vec<usize> = best.iter().map(|r| r.index).collect();
        sub_table(t, &order)
    }
}

/// A row by its sort keys, then its position (the order of a stable sort).
struct Ranked {
    key: Vec<Value>,
    index: usize,
    desc: Rc<[bool]>,
}

impl Ord for Ranked {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        for ((a, b), desc) in self.key.iter().zip(&other.key).zip(self.desc.iter()) {
            let o = compare_values(a, b, false);
            let o = if *desc { o.reverse() } else { o };
            if o.is_ne() {
                return o;
            }
        }
        self.index.cmp(&other.index)
    }
}

impl PartialOrd for Ranked {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Ranked {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Ranked {}

/// The criterion of `Table.Sort` when it is a two-argument comparer, alone (`f`) or with an
/// order (`{f, Order.Descending}`): the comparer and whether the order is descending.
pub(crate) fn row_comparer(v: &Value) -> Option<(Value, bool)> {
    let is_comparer = |f: &Value| matches!(f, Value::Function(_)) && Interp::arity(f) == 2;
    match v {
        f if is_comparer(f) => Some((f.clone(), false)),
        Value::List(l)
            if l.first().is_some_and(is_comparer)
                && (l.len() == 1 || (l.len() == 2 && matches!(l.get(1), Some(Value::Number(_))))) =>
        {
            let desc = matches!(l.get(1), Some(Value::Number(n)) if n.f() == 1.0);
            l.first().map(|f| (f.clone(), desc))
        }
        _ => None,
    }
}

/// The rows of `t` in the order of the comparison criteria `v` (stable), and the comparison
/// of two rows by them (`Equal` for ties).
pub(crate) fn sorted_rows(
    interp: &mut Interp,
    t: &Table,
    v: &Value,
) -> Res<(Vec<usize>, impl Fn(usize, usize) -> std::cmp::Ordering + use<>)> {
    let crit = criteria(t, v)?;
    // Precompute the keys of every row.
    let mut keys: Vec<Vec<Value>> = Vec::with_capacity(t.rows.len());
    let names = t.names();
    for r in 0..t.rows.len() {
        interp.tick(crit.len() as u64)?;
        let mut k = Vec::with_capacity(crit.len());
        for (c, _) in &crit {
            k.push(match c {
                Key::Col(i) => t.rows.value(r, *i).check()?,
                Key::Fn(f) => interp.call(
                    f,
                    vec![Value::Record(Rc::new(Record {
                        names: names.clone(),
                        view_error: false,
                        ty: None,
                        values: t.rows.row(r).into(),
                    }))],
                )?,
            });
        }
        keys.push(k);
    }
    let n = t.rows.len();
    interp.tick((n as u64).saturating_mul(64 - (n as u64).leading_zeros() as u64))?;
    let cmp = move |x: usize, y: usize| {
        let (Some(kx), Some(ky)) = (keys.get(x), keys.get(y)) else {
            return std::cmp::Ordering::Equal;
        };
        for (((_, desc), a), b) in crit.iter().zip(kx.iter()).zip(ky.iter()) {
            let o = compare_values(a, b, false);
            let o = if *desc { o.reverse() } else { o };
            if o != std::cmp::Ordering::Equal {
                return o;
            }
        }
        std::cmp::Ordering::Equal
    };
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&x, &y| cmp(x, y));
    Ok((order, cmp))
}

/// The columns an equation criterion compares, and whether their texts match in any case; `None`
/// when it needs a function called on the rows.
fn plain_equation(t: &Table, by: &RowEquation) -> Res<Option<(Vec<usize>, bool)>> {
    Ok(match by.plain() {
        None => None,
        Some((None, ci)) => Some(((0..t.columns.len()).collect(), ci)),
        Some((Some(names), ci)) => Some((names.iter().map(|n| index_of(t, n)).collect::<Res<_>>()?, ci)),
    })
}

/// The columns whose values `Table.Distinct(t, v)` compares as they are; `None` when it does something else.
pub(crate) fn distinct_on(t: &Table, v: &Value) -> Option<Vec<usize>> {
    match plain_equation(t, &RowEquation::parse(v).ok()?) {
        Ok(Some((cols, false))) => Some(cols),
        _ => None,
    }
}

/// The first row of each set of rows the equation criterion `v` matches.
pub(crate) fn distinct_rows(interp: &mut Interp, t: &Table, v: &Value) -> Res<Vec<usize>> {
    let by = RowEquation::parse(v)?;
    let Some((cols, ci)) = plain_equation(t, &by)? else {
        let firsts = by.first_matches(interp, t)?;
        return Ok((0..)
            .zip(firsts)
            .filter(|(r, f)| r == f)
            .map(|(r, _)| r)
            .collect());
    };
    if let Some(g) = columns::groups(interp, t, &cols, ci)? {
        return Ok(g.first_rows().into_iter().map(|r| r as usize).collect());
    }
    let keys: Vec<Vec<&Value>> = t
        .rows
        .iter()
        .map(|r| cols.iter().map(|&c| r.get(c).unwrap_or(&Value::Null)).collect())
        .collect();
    let groups = group_rows(interp, &keys, ci)?;
    Ok(groups.iter().filter_map(|g| g.first().copied()).collect())
}

fn distinct(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let firsts = distinct_rows(interp, &t, arg(a, 1))?;
    let out = Value::table(sub_table(&t, &firsts));
    Ok(arg(a, 0).describing_rows(out, firsts))
}

/// `count` or `each condition` (rows while the condition holds).
pub(crate) fn count_or_while(interp: &mut Interp, t: &Table, v: &Value, rev: bool) -> Res<usize> {
    match v {
        Value::Function(_) => {
            let mut n = 0usize;
            let rows: Vec<&Vec<Value>> = if rev {
                t.rows.iter().rev().collect()
            } else {
                t.rows.iter().collect()
            };
            for r in rows {
                interp.tick(1)?;
                if !truthy(row_fn(interp, t, r, v))? {
                    break;
                }
                n += 1;
            }
            Ok(n)
        }
        Value::Null => Ok(1),
        other => count(other),
    }
}

fn first_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let n = count_or_while(interp, &t, arg(a, 1), false)?.min(t.rows.len());
    let rows = 0..n;
    let out = Value::table(with_rows(&t, t.rows.range(rows.clone())));
    Ok(arg(a, 0).describing_rows(out, rows))
}

fn last_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let n = count_or_while(interp, &t, arg(a, 1), true)?.min(t.rows.len());
    let rows = t.rows.len() - n..t.rows.len();
    let out = Value::table(with_rows(&t, t.rows.range(rows.clone())));
    Ok(arg(a, 0).describing_rows(out, rows))
}

fn skip(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let n = count_or_while(interp, &t, arg(a, 1), false)?.min(t.rows.len());
    let rows = n..t.rows.len();
    let out = Value::table(with_rows(&t, t.rows.range(rows.clone())));
    Ok(arg(a, 0).describing_rows(out, rows))
}

fn remove_last_n(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let n = count_or_while(interp, &t, arg(a, 1), true)?.min(t.rows.len());
    let rows = 0..t.rows.len() - n;
    let out = Value::table(with_rows(&t, t.rows.range(rows.clone())));
    Ok(arg(a, 0).describing_rows(out, rows))
}

fn range(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let off = position(arg(a, 1), "offset")?.min(t.rows.len());
    let n = match arg(a, 2) {
        Value::Null => t.rows.len() - off,
        v => count(v)?.min(t.rows.len() - off),
    };
    let rows = off..off + n;
    let out = Value::table(with_rows(&t, t.rows.range(rows.clone())));
    Ok(arg(a, 0).describing_rows(out, rows))
}

fn reverse_rows(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0).plain())?.clone();
    let idx: Vec<usize> = (0..t.rows.len()).rev().collect();
    Ok(arg(a, 0).describing_rows(Value::table(sub_table(&t, &idx)), idx))
}

fn repeat(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let n = count(arg(a, 1))?;
    interp.check_rows(t.rows.len().saturating_mul(n))?;
    let mut rows = Vec::new();
    for _ in 0..n {
        interp.tick(t.rows.len() as u64)?;
        rows.extend(t.rows.iter().cloned());
    }
    make(interp, t.columns.clone(), rows)
}

fn insert_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let off = position(arg(a, 1), "offset")?;
    if off > t.rows.len() {
        return out_of_range("offset", arg(a, 1));
    }
    let mut new_rows = Vec::new();
    for r in items(arg(a, 2))? {
        let r = record(&r)?;
        let cells = t.columns.iter().map(|c| match r.get(&c.name) {
            Some(v) => Ok(v.clone()),
            None => missing_field(&c.name, &Value::Record(r.clone())),
        });
        new_rows.push(cells.collect::<Res<Vec<_>>>()?);
    }
    let mut rows = t.rows.to_vec();
    let tail = rows.split_off(off);
    rows.extend(new_rows);
    rows.extend(tail);
    make(interp, t.columns.clone(), rows)
}

// ---------------------------------------------------------------------------
// Values.

fn replace_value(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let old = arg(a, 1).clone();
    let new = arg(a, 2).clone();
    let replacer = func(arg(a, 3))?.clone();
    let cols: Vec<usize> = names(arg(a, 4))?
        .iter()
        .map(|n| index_of(&t, n))
        .collect::<Res<_>>()?;
    let row_dependent = matches!(old, Value::Function(_)) || matches!(new, Value::Function(_));
    if let Some(rows) = columns::replace(interp, &t, &cols, &replacer, &old, &new)? {
        return make_rows(interp, t.columns.clone(), rows);
    }
    let mut rows = t.rows.to_vec();
    for (ri, row) in rows.iter_mut().enumerate() {
        let (o, n) = if row_dependent {
            let src = t.rows.get(ri).map(Vec::as_slice).unwrap_or(&[]);
            let o = match &old {
                f @ Value::Function(_) => row_fn(interp, &t, src, f)?,
                v => v.clone(),
            };
            let n = match &new {
                f @ Value::Function(_) => row_fn(interp, &t, src, f)?,
                v => v.clone(),
            };
            (o, n)
        } else {
            (old.clone(), new.clone())
        };
        for &c in &cols {
            interp.tick(1)?;
            if let Some(cell) = row.get_mut(c) {
                if matches!(cell, Value::Error(_)) {
                    continue;
                }
                let r = interp.call(&replacer, vec![cell.clone(), o.clone(), n.clone()]);
                *cell = Value::store(r)?;
            }
        }
    }
    make(interp, t.columns.clone(), rows)
}

fn replace_error_values(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let mut ops = Vec::new();
    for p in pairs(arg(a, 1))? {
        let i = index_of(&t, text(p.first().unwrap_or(&Value::Null))?)?;
        if ops.iter().any(|(j, _)| *j == i) {
            return expr_err("A column has only one replacement for its errors.");
        }
        ops.push((i, p.get(1).cloned().unwrap_or(Value::Null)));
    }
    if let Some(rows) = unfold::replace_errors(interp, &t, &ops) {
        return make_rows(interp, t.columns.clone(), rows);
    }
    let mut rows = t.rows.to_vec();
    for row in &mut rows {
        for (i, v) in &ops {
            if let Some(cell) = row.get_mut(*i)
                && matches!(cell, Value::Error(_))
            {
                *cell = v.clone();
            }
        }
    }
    make(interp, t.columns.clone(), rows)
}

fn error_rows(interp: &Interp, t: &Table, cols: &Value, with_errors: bool) -> Res<Vec<usize>> {
    let idx: Vec<usize> = match cols {
        Value::Null => (0..t.columns.len()).collect(),
        v => names(v)?.iter().map(|n| index_of(t, n)).collect::<Res<_>>()?,
    };
    if let Some(rows) = columns::error_rows(interp, t, &idx, with_errors) {
        return Ok(rows);
    }
    Ok(t.rows
        .iter()
        .enumerate()
        .filter(|(_, r)| idx.iter().any(|&c| matches!(r.get(c), Some(Value::Error(_)))) == with_errors)
        .map(|(i, _)| i)
        .collect())
}

fn remove_rows_with_errors(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let keep = error_rows(interp, &t, arg(a, 1), false)?;
    Ok(Value::table(sub_table(&t, &keep)))
}

fn select_rows_with_errors(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let keep = error_rows(interp, &t, arg(a, 1), true)?;
    Ok(Value::table(sub_table(&t, &keep)))
}

fn fill(interp: &mut Interp, a: &[Value], up: bool) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let cols: Vec<usize> = names(arg(a, 1))?
        .iter()
        .map(|n| index_of(&t, n))
        .collect::<Res<_>>()?;
    if let Some(rows) = columns::fill(interp, &t, &cols, up)? {
        return make_rows(interp, t.columns.clone(), rows);
    }
    let mut rows = t.rows.to_vec();
    for &c in &cols {
        let mut last: Option<Value> = None;
        let order: Vec<usize> = if up {
            (0..rows.len()).rev().collect()
        } else {
            (0..rows.len()).collect()
        };
        for r in order {
            if let Some(cell) = rows.get_mut(r).and_then(|row| row.get_mut(c)) {
                if cell.is_null() {
                    if let Some(v) = &last {
                        *cell = v.clone();
                    }
                } else {
                    last = Some(cell.clone());
                }
            }
        }
        interp.tick(rows.len() as u64)?;
    }
    make(interp, t.columns.clone(), rows)
}

fn fill_down(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    fill(interp, a, false)
}

fn fill_up(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    fill(interp, a, true)
}

/// `Table.Max` / `Table.Min(table, comparisonCriteria, default)`: the first of the largest or
/// smallest rows by a column, or by the criteria of `Table.Sort`.
fn column_extreme(interp: &mut Interp, a: &[Value], max: bool) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let (order, cmp) = sorted_rows(interp, &t, arg(a, 1))?;
    let best = if max {
        order.last().map(|&last| {
            order
                .iter()
                .copied()
                .find(|&r| cmp(r, last).is_eq())
                .unwrap_or(last)
        })
    } else {
        order.first().copied()
    };
    Ok(match best.and_then(|b| t.rows.get(b)) {
        Some(r) => row_record(&t, r),
        None => arg(a, 2).clone(),
    })
}

fn table_max(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    column_extreme(interp, a, true)
}

fn table_min(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    column_extreme(interp, a, false)
}

fn matches_rows(interp: &mut Interp, a: &[Value], all: bool) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let f = func(arg(a, 1))?.clone();
    for r in &t.rows {
        interp.tick(1)?;
        let hit = truthy(row_fn(interp, &t, r, &f))?;
        if hit != all {
            return Ok(Value::Logical(!all));
        }
    }
    Ok(Value::Logical(all))
}

fn matches_any_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    matches_rows(interp, a, false)
}

fn matches_all_rows(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    matches_rows(interp, a, true)
}

/// The rows of `t` that match the record `r` by the equation criterion `by`: every one, or the
/// first alone.
fn matching_rows(interp: &mut Interp, t: &Table, r: &Rc<Record>, by: &Value, all: bool) -> Res<Vec<usize>> {
    let by = RowEquation::parse(by)?;
    let mut hits = Vec::new();
    for (i, row) in t.rows.iter().enumerate() {
        interp.tick(1)?;
        if by.row_is(interp, t, row, r, false)? {
            hits.push(i);
            if !all {
                break;
            }
        }
    }
    Ok(hits)
}

fn contains(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let r = record(arg(a, 1))?.clone();
    let hits = matching_rows(interp, &t, &r, arg(a, 2), false)?;
    Ok(Value::Logical(!hits.is_empty()))
}

fn position_of(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let r = record(arg(a, 1))?.clone();
    let all = opt_number(arg(a, 2))?.is_some_and(|o| o != 0.0);
    let hits = matching_rows(interp, &t, &r, arg(a, 3), all)?;
    super::list_more::occurrence(arg(a, 2), hits)
}

// ---------------------------------------------------------------------------
// Grouping and joins.

fn group(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let whole = arg(a, 0);
    let t = tbl(whole.plain())?.clone();
    let key_names = names(arg(a, 1))?;
    let key_cols: Vec<usize> = key_names.iter().map(|n| index_of(&t, n)).collect::<Res<_>>()?;
    let aggs: Vec<Vec<Value>> = match arg(a, 2) {
        Value::List(l) if l.is_empty() => Vec::new(),
        v => pairs(v)?,
    };
    let local = opt_number(arg(a, 3))? == Some(0.0);
    let by = Equation::comparer(arg(a, 4))?;
    let ignore_case = by.ignores_case();
    let found = if !by.by_equality() {
        None
    } else if local {
        columns::runs(interp, &t, &key_cols, ignore_case)
    } else {
        columns::groups(interp, &t, &key_cols, ignore_case)?
    };
    if !whole.has_described_items()
        && let Some(g) = found
        && let Some(cols) = t.rows.held_cols()
    {
        let (columns, fns) = aggregated(&t, &key_cols, &aggs)?;
        return super::grouped::group(interp, &t, cols, &key_cols, columns, &fns, &g);
    }
    let keys: Vec<Vec<&Value>> = t
        .rows
        .iter()
        .map(|r| {
            key_cols
                .iter()
                .map(|&c| r.get(c).unwrap_or(&Value::Null))
                .collect()
        })
        .collect();
    let groups: Vec<Vec<usize>> = if !by.by_equality() {
        // the comparer gets the two keys: records of the key columns, or the values of a column
        // named by a text; a row is compared with the first one of a group
        let single = matches!(arg(a, 1), Value::Text(_));
        let key_of = |k: &Vec<&Value>| match k.first() {
            Some(v) if single => (*v).clone(),
            _ => Value::Record(Rc::new(Record::new(
                key_names
                    .iter()
                    .cloned()
                    .zip(k.iter().map(|v| (*v).clone()))
                    .collect(),
            ))),
        };
        let mut firsts: Vec<Value> = Vec::new();
        let mut gs: Vec<Vec<usize>> = Vec::new();
        for (i, k) in keys.iter().enumerate() {
            let k = key_of(k).check()?;
            let from = if local { gs.len().saturating_sub(1) } else { 0 };
            let found = by.find(interp, firsts.get(from..).unwrap_or(&[]), &k)?;
            match found.and_then(|f| gs.get_mut(from.saturating_add(f))) {
                Some(g) => g.push(i),
                None => {
                    gs.push(vec![i]);
                    firsts.push(k);
                }
            }
        }
        gs
    } else if local {
        let mut gs: Vec<Vec<usize>> = Vec::new();
        for (i, k) in keys.iter().enumerate() {
            let same = gs
                .last()
                .and_then(|g| g.first())
                .and_then(|&f| keys.get(f))
                .is_some_and(|f| keys_equal(f, k, ignore_case));
            match gs.last_mut() {
                Some(g) if same => g.push(i),
                _ => gs.push(vec![i]),
            }
        }
        gs
    } else {
        group_rows(interp, &keys, ignore_case)?
    };
    let key_values: Vec<Vec<Value>> = groups
        .iter()
        .map(|g| {
            let first = g.first().and_then(|&f| t.rows.get(f));
            key_cols
                .iter()
                .map(|&c| {
                    let plain = first.and_then(|r| r.get(c)).cloned().unwrap_or(Value::Null);
                    whole.described_item(g.first().map(|&f| cell(&t, f, c)), plain)
                })
                .collect()
        })
        .collect();
    aggregate(interp, whole, &key_cols, &aggs, &groups, key_values)
}

/// `Table.Group`'s result once the groups are known: per group, its key values (`keys`, one
/// per key column) and one value per aggregation `{name, function, type}` of its rows. The cells of `whole`, the table,
/// keep their metadata in the keys and in the groups, as in Power BI Desktop 2.161.851.0 (2026-12-29).
pub(crate) fn aggregate(
    interp: &mut Interp,
    whole: &Value,
    key_cols: &[usize],
    aggs: &[Vec<Value>],
    groups: &[Vec<usize>],
    keys: Vec<Vec<Value>>,
) -> Res<Value> {
    let t = tbl(whole.plain())?;
    let (cols, fns) = aggregated(t, key_cols, aggs)?;
    let mut rows = Vec::with_capacity(keys.len());
    let mut described = Vec::new();
    for (g, mut row) in groups.iter().zip(keys) {
        if g.is_empty() {
            continue;
        }
        let sub = whole.describing_rows(Value::table(sub_table(t, g)), g.iter().copied());
        for f in &fns {
            interp.tick(1)?;
            let r = interp.call_whole(f, vec![sub.clone()]);
            row.push(Value::store(r)?);
        }
        for (c, v) in row.iter_mut().enumerate() {
            if matches!(v, Value::Described(_)) {
                let plain = v.plain().clone();
                described.push((rows.len(), c, std::mem::replace(v, plain)));
            }
        }
        rows.push(row);
    }
    let out = make(interp, cols, rows)?;
    Ok(Value::describing_cells(out, described))
}

/// The columns of a `Table.Group` by `key_cols` and the function of each aggregation
/// `{name, function, type}`.
pub(super) fn aggregated(
    t: &Table,
    key_cols: &[usize],
    aggs: &[Vec<Value>],
) -> Res<(Vec<Column>, Vec<Value>)> {
    let mut cols: Vec<Column> = key_cols
        .iter()
        .filter_map(|&c| t.columns.get(c).cloned())
        .collect();
    let mut fns = Vec::with_capacity(aggs.len());
    for p in aggs {
        let name = text(p.first().unwrap_or(&Value::Null))?;
        let f = func(p.get(1).unwrap_or(&Value::Null))?.clone();
        let ty = mtype(p.get(2).unwrap_or(&Value::Null))?;
        cols.push(col(name, ty));
        fns.push(f);
    }
    Ok((cols, fns))
}

/// The `JoinKind` number: 0 inner, 1 left outer, 2 right outer, 3 full outer, 4 left anti,
/// 5 right anti, 6 left semi, 7 right semi.
pub(crate) fn join_kind(v: &Value) -> Res<u8> {
    let k = opt_number(v)?.unwrap_or(1.0);
    match u8::try_from(k as i64).ok().filter(|k| *k <= 7) {
        Some(k) => Ok(k),
        None => expr_err("Unknown join kind."),
    }
}

/// The right rows that some left row matched (`matched`) or that none did, in order.
fn right_rows(right: &Table, matches: &[Vec<usize>], matched: bool) -> Vec<usize> {
    let mut hit = vec![false; right.rows.len()];
    for &i in matches.iter().flatten() {
        if let Some(h) = hit.get_mut(i) {
            *h = true;
        }
    }
    hit.iter()
        .enumerate()
        .filter(|(_, h)| **h == matched)
        .map(|(i, _)| i)
        .collect()
}

/// `rows` of `right` grouped by their key, in order of first appearance.
fn right_groups(interp: &mut Interp, right: &Table, rk: &[usize], rows: &[usize]) -> Res<Vec<Vec<usize>>> {
    let keys: Vec<Vec<&Value>> = rows
        .iter()
        .map(|&i| {
            rk.iter()
                .map(|&c| right.rows.get(i).and_then(|r| r.get(c)).unwrap_or(&Value::Null))
                .collect()
        })
        .collect();
    let groups = group_rows(interp, &keys, false)?;
    Ok(groups
        .into_iter()
        .map(|g| g.into_iter().filter_map(|j| rows.get(j).copied()).collect())
        .collect())
}

/// For each left row, the matching right rows (key equality as in M; null matches null).
fn match_rows(
    interp: &mut Interp,
    left: &Table,
    lk: &[usize],
    right: &Table,
    rk: &[usize],
) -> Res<Vec<Vec<usize>>> {
    if lk.len() != rk.len() {
        return expr_err("The number of keys in the two tables must be the same.");
    }
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();
    let mut complex: Vec<usize> = Vec::new();
    for (i, r) in right.rows.iter().enumerate() {
        interp.tick(1)?;
        let k: Vec<&Value> = rk.iter().map(|&c| r.get(c).unwrap_or(&Value::Null)).collect();
        match hash_key(&k, false) {
            Some(h) => index.entry(h).or_default().push(i),
            None => complex.push(i),
        }
    }
    let mut out = Vec::with_capacity(left.rows.len());
    let mut total = 0usize;
    for r in &left.rows {
        interp.tick(1)?;
        let k: Vec<&Value> = lk.iter().map(|&c| r.get(c).unwrap_or(&Value::Null)).collect();
        let mut hits = match hash_key(&k, false) {
            Some(h) => {
                let hits = index.get(&h).map_or(&[][..], Vec::as_slice);
                total = total.saturating_add(hits.len());
                interp.check_rows(total)?;
                hits.to_vec()
            }
            None => Vec::new(),
        };
        for &i in &complex {
            let rkv: Vec<&Value> = rk
                .iter()
                .map(|&c| {
                    right
                        .rows
                        .get(i)
                        .and_then(|row| row.get(c))
                        .unwrap_or(&Value::Null)
                })
                .collect();
            if keys_equal(&k, &rkv, false) {
                hits.push(i);
            }
        }
        hits.sort_unstable();
        out.push(hits);
    }
    Ok(out)
}

pub(crate) fn key_cols(t: &Table, v: &Value) -> Res<Vec<usize>> {
    names(v)?.iter().map(|n| index_of(t, n)).collect()
}

pub(crate) fn nested_join(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let left = tbl(arg(a, 0))?.clone();
    let lk = key_cols(&left, arg(a, 1))?;
    let right = tbl(arg(a, 2))?.clone();
    let rk = key_cols(&right, arg(a, 3))?;
    let name = text(arg(a, 4))?;
    let kind = join_kind(arg(a, 5))?;
    if let Some(rows) = columns::nested_join(interp, &left, &lk, &right, &rk, kind)? {
        let mut cols = left.columns.clone();
        cols.push(col(name, right.ty()));
        return make_rows(interp, cols, rows);
    }
    let matches = match_rows(interp, &left, &lk, &right, &rk)?;
    nested_join_matched(interp, &left, &right, &rk, name, kind, (&matches, None))
}

/// `Table.NestedJoin`'s result once each left row's matching right rows are known (`kind` a
/// [`join_kind`]; right rows left over are grouped by their `rk` key). `scores` adds a column to
/// the nested tables holding each match's score, null for the right rows left over.
pub(crate) fn nested_join_matched(
    interp: &mut Interp,
    left: &Table,
    right: &Table,
    rk: &[usize],
    name: &str,
    kind: u8,
    (matches, scores): (&[Vec<usize>], Option<Scores>),
) -> Res<Value> {
    let mut cols = left.columns.clone();
    // the rows `hits` of the right table, with their scores
    let nested = |interp: &mut Interp, hits: &[usize], scored: &[f64]| -> Res<Value> {
        let sub = sub_table(right, hits);
        let Some((score, _)) = scores else {
            return Ok(Value::table(sub));
        };
        let mut cols = sub.columns.clone();
        cols.push(col(score, MType::prim(Kind::Number).nullable()));
        let rows = sub.rows.iter().enumerate().map(|(i, r)| {
            let mut r = r.clone();
            r.push(scored.get(i).copied().map_or(Value::Null, Value::num));
            r
        });
        make(interp, cols, rows.collect())
    };
    let ty = nested(interp, &[], &[])?;
    cols.push(col(name, tbl(&ty)?.ty()));
    let mut rows = Vec::new();
    for (li, (r, hits)) in left.rows.iter().zip(matches.iter()).enumerate() {
        interp.tick(1)?;
        let keep = match kind {
            0 | 2 | 6 => !hits.is_empty(),
            4 => hits.is_empty(),
            1 | 3 => true,
            _ => false,
        };
        if !keep {
            continue;
        }
        let mut row = r.clone();
        let scored = scores.and_then(|(_, s)| s.get(li)).map_or(&[][..], Vec::as_slice);
        row.push(nested(interp, hits, scored)?);
        rows.push(row);
    }
    // The right rows of the right kinds, one row per key: left columns null, the rows nested.
    let extra = match kind {
        2 | 3 | 5 => Some(false),
        7 => Some(true),
        _ => None,
    };
    if let Some(matched) = extra {
        let picked = right_rows(right, matches, matched);
        for g in right_groups(interp, right, rk, &picked)? {
            let mut row = vec![Value::Null; left.columns.len()];
            row.push(nested(interp, &g, &[])?);
            rows.push(row);
            interp.check_rows(rows.len())?;
        }
    }
    make(interp, cols, rows)
}

fn join(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let left = tbl(arg(a, 0))?.clone();
    let lk = key_cols(&left, arg(a, 1))?;
    let right = tbl(arg(a, 2))?.clone();
    let rk = key_cols(&right, arg(a, 3))?;
    let kind = match opt_number(arg(a, 4))? {
        None => 0,
        Some(_) => join_kind(arg(a, 4))?,
    };
    // An inner join's keys of the same name are one column: the right one is set aside under
    // another name, then dropped.
    let mut twins: Vec<Value> = Vec::new();
    let right = if kind == 0 {
        let mut renamed = Table::clone(&right);
        let mut names = UniqueNames::default();
        for c in left.columns.iter().chain(&right.columns) {
            names.name(&c.name);
        }
        for (&l, &r) in lk.iter().zip(&rk) {
            if let (Some(lc), Some(rc)) = (left.columns.get(l), renamed.columns.get_mut(r))
                && lc.name == rc.name
            {
                rc.name = names.name(&rc.name);
                twins.push(Value::Text(rc.name.clone()));
            }
        }
        Rc::new(renamed)
    } else {
        right
    };
    let joined = join_tables(interp, &left, &lk, &right, &rk, kind)?;
    if twins.is_empty() {
        return Ok(joined);
    }
    remove_columns(interp, &[joined, Value::list(twins), Value::Null])
}

fn join_tables(
    interp: &mut Interp,
    left: &Rc<Table>,
    lk: &[usize],
    right: &Rc<Table>,
    rk: &[usize],
    kind: u8,
) -> Res<Value> {
    if let Some(rows) = reshape::join(interp, left, lk, right, rk, kind)? {
        let cols = match kind {
            4 | 6 => left.columns.clone(),
            5 | 7 => right.columns.clone(),
            _ => left.columns.iter().chain(&right.columns).cloned().collect(),
        };
        return make_rows(interp, cols, rows);
    }
    let matches = match_rows(interp, left, lk, right, rk)?;
    join_matched(interp, left, right, kind, &matches, None)
}

/// A similarity column for [`join_matched`]: its name, and one score per match.
pub(crate) type Scores<'a> = (&'a str, &'a [Vec<f64>]);

/// `Table.Join`'s result once each left row's matching right rows are known (`kind` a
/// [`join_kind`]). `scores` adds a column holding each matched pair's score (null for rows
/// without a match); the anti and semi kinds, which keep one side, do not get it.
pub(crate) fn join_matched(
    interp: &mut Interp,
    left: &Table,
    right: &Table,
    kind: u8,
    matches: &[Vec<usize>],
    scores: Option<Scores>,
) -> Res<Value> {
    // The anti and semi kinds keep one side's rows and columns.
    match kind {
        4 | 6 => {
            let mut rows = Vec::new();
            for (r, hits) in left.rows.iter().zip(matches.iter()) {
                interp.tick(1)?;
                if hits.is_empty() == (kind == 4) {
                    rows.push(r.clone());
                }
            }
            return make(interp, left.columns.clone(), rows);
        }
        5 | 7 => {
            let picked = right_rows(right, matches, kind == 7);
            let rows = picked
                .iter()
                .filter_map(|&i| right.rows.get(i).cloned())
                .collect();
            return make(interp, right.columns.clone(), rows);
        }
        _ => {}
    }
    let mut cols = left.columns.clone();
    cols.extend(right.columns.iter().cloned());
    if let Some((name, _)) = scores {
        cols.push(col(name, MType::prim(Kind::Number).nullable()));
    }
    let blank = usize::from(scores.is_some());
    let mut rows = Vec::new();
    for (li, (r, hits)) in left.rows.iter().zip(matches.iter()).enumerate() {
        interp.tick(1)?;
        if hits.is_empty() && (kind == 1 || kind == 3) {
            let mut row = r.clone();
            row.extend(std::iter::repeat_n(Value::Null, right.columns.len() + blank));
            rows.push(row);
        }
        for (hi, &h) in hits.iter().enumerate() {
            let mut row = r.clone();
            row.extend(right.rows.get(h).cloned().unwrap_or_default());
            if let Some((_, s)) = scores {
                let score = s.get(li).and_then(|v| v.get(hi)).copied();
                row.push(score.map_or(Value::Null, Value::num));
            }
            rows.push(row);
            interp.check_rows(rows.len())?;
        }
    }
    // Right and full outer: the right rows no left row matched, left columns null.
    if kind == 2 || kind == 3 {
        for i in right_rows(right, matches, false) {
            interp.tick(1)?;
            let mut row = vec![Value::Null; left.columns.len()];
            row.extend(right.rows.get(i).cloned().unwrap_or_default());
            row.extend(std::iter::repeat_n(Value::Null, blank));
            rows.push(row);
            interp.check_rows(rows.len())?;
        }
    }
    make(interp, cols, rows)
}

/// The error `e` of a cell of the row `r` of `t`, with the file the row lists: *Combine files* keeps its name as
/// `Source.Name`, and a folder lists it as `Name` beside its `Content`.
fn of_file(e: Flow, t: &Table, r: &[Value]) -> Flow {
    let listed = || t.index("Content").and_then(|_| t.index("Name"));
    match (e, t.index("Source.Name").or_else(listed).and_then(|i| r.get(i))) {
        (Flow::Err(e), Some(Value::Text(name))) if e.file.is_none() => {
            let mut e = (*e).clone();
            e.file = Some(Rc::clone(name));
            Flow::Err(Rc::new(e))
        }
        (e, _) => e,
    }
}

fn expand_table_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let c = index_of(&t, text(arg(a, 1))?)?;
    let fields = names(arg(a, 2))?;
    let new_names = match arg(a, 3) {
        Value::Null => fields.clone(),
        v => names(v)?,
    };
    if new_names.len() != fields.len() {
        return expr_err("The number of new column names must match the number of columns to expand.");
    }
    let declared = t.columns.get(c).and_then(|cc| cc.ty.fields.clone());
    let mut cols: Vec<Column> = Vec::new();
    for (i, cc) in t.columns.iter().enumerate() {
        if i == c {
            for (f, n) in fields.iter().zip(new_names.iter()) {
                let ty = declared
                    .as_ref()
                    .and_then(|d| d.iter().find(|(m, _)| m == f))
                    .map_or_else(MType::any, |(_, t)| t.clone());
                cols.push(col(n.clone(), ty));
            }
        } else {
            cols.push(cc.clone());
        }
    }
    if let Some(rows) = columns::expand(interp, &t, c, &fields)? {
        return make_rows(interp, cols, rows);
    }
    if let Some(rows) = unfold::expand_tables(interp, &t, c, &fields)? {
        return make_rows(interp, cols, rows);
    }
    let mut rows = Vec::new();
    for r in &t.rows {
        interp.tick(1)?;
        let cell = r.get(c).cloned().unwrap_or(Value::Null).check();
        let cell = cell.map_err(|e| of_file(e, &t, r))?;
        // a table a connector reads when it is used (an OData navigation column)
        let cell = crate::m::remote::force_value(interp, cell)?;
        let push = |rows: &mut Vec<Vec<Value>>, vals: Vec<Value>| {
            let mut row = Vec::with_capacity(r.len() + vals.len());
            row.extend(r.iter().take(c).cloned());
            row.extend(vals);
            row.extend(r.iter().skip(c + 1).cloned());
            rows.push(row);
        };
        match cell {
            Value::Null => push(&mut rows, vec![Value::Null; fields.len()]),
            Value::Table(nt) => {
                let idx: Vec<Option<usize>> = fields.iter().map(|f| nt.index(f)).collect();
                if nt.rows.is_empty() {
                    push(&mut rows, vec![Value::Null; fields.len()]);
                }
                for nr in &nt.rows {
                    push(
                        &mut rows,
                        idx.iter()
                            .map(|i| i.and_then(|i| nr.get(i)).cloned().unwrap_or(Value::Null))
                            .collect(),
                    );
                    interp.check_rows(rows.len())?;
                }
            }
            // a list of records is read as a table; a field a record lacks is null
            Value::List(l) => {
                if l.is_empty() {
                    push(&mut rows, vec![Value::Null; fields.len()]);
                }
                for x in l.iter() {
                    let x = x.clone().check()?;
                    let rec = record(&x)?;
                    let cell = |f: &Rc<str>| rec.get(f).cloned().unwrap_or(Value::Null);
                    push(&mut rows, fields.iter().map(cell).collect());
                    interp.check_rows(rows.len())?;
                }
            }
            other => return conv_err(&other, "Table"),
        }
    }
    make(interp, cols, rows)
}

fn expand_record_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let c = index_of(&t, text(arg(a, 1))?)?;
    let fields = names(arg(a, 2))?;
    let new_names = match arg(a, 3) {
        Value::Null => fields.clone(),
        v => names(v)?,
    };
    let mut cols: Vec<Column> = Vec::new();
    for (i, cc) in t.columns.iter().enumerate() {
        if i == c {
            cols.extend(new_names.iter().map(|n| col(n.clone(), MType::any())));
        } else {
            cols.push(cc.clone());
        }
    }
    if new_names.len() == fields.len()
        && let Some(rows) = reshape::expand_record(interp, &t, c, &fields)?
    {
        return make_rows(interp, cols, rows);
    }
    let mut rows = Vec::with_capacity(t.rows.len());
    for r in &t.rows {
        interp.tick(1)?;
        let cell = r.get(c).cloned().unwrap_or(Value::Null).check();
        let cell = cell.map_err(|e| of_file(e, &t, r))?;
        // a record a connector reads when it is used (an OData navigation column)
        let cell = interp.read(cell)?;
        let vals: Vec<Value> = match &cell {
            Value::Null => vec![Value::Null; fields.len()],
            Value::Record(rec) => fields
                .iter()
                .map(|f| rec.get(f).cloned().unwrap_or(Value::Null))
                .collect(),
            other => return conv_err(other, "Record"),
        };
        let mut row = Vec::with_capacity(r.len() + vals.len());
        row.extend(r.iter().take(c).cloned());
        row.extend(vals);
        row.extend(r.iter().skip(c + 1).cloned());
        rows.push(row);
    }
    make(interp, cols, rows)
}

fn expand_list_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let c = index_of(&t, text(arg(a, 1))?)?;
    let mut cols = t.columns.clone();
    if let Some(cc) = cols.get_mut(c) {
        // the items' type, when the column says it (`type {date}`)
        let item = cc.ty.ext.as_ref().and_then(|e| e.item.clone());
        cc.ty = item.map_or_else(MType::any, |mut t| {
            // an empty list and a null give a null row
            t.nullable = true;
            t
        });
    }
    if let Some(rows) = unfold::expand_lists(interp, &t, c)? {
        return make_rows(interp, cols, rows);
    }
    let mut rows = Vec::new();
    for r in &t.rows {
        interp.tick(1)?;
        let cell = r.get(c).cloned().unwrap_or(Value::Null).check();
        let cell = cell.map_err(|e| of_file(e, &t, r))?;
        // a table is the list of its rows
        let cell = match crate::m::remote::force_value(interp, cell)? {
            Value::Table(nt) => {
                interp.check_rows(rows.len().saturating_add(nt.rows.len()))?;
                Value::list(nt.rows.iter().map(|r| row_record(&nt, r)).collect())
            }
            other => other,
        };
        match cell {
            Value::List(l) => {
                if l.is_empty() {
                    let mut row = r.clone();
                    if let Some(x) = row.get_mut(c) {
                        *x = Value::Null;
                    }
                    rows.push(row);
                }
                for v in l.iter() {
                    let mut row = r.clone();
                    if let Some(x) = row.get_mut(c) {
                        *x = v.clone();
                    }
                    rows.push(row);
                    interp.check_rows(rows.len())?;
                }
            }
            Value::Null => rows.push(r.clone()),
            other => return conv_err(&other, "List"),
        }
    }
    make(interp, cols, rows)
}

/// Appends tables, matching columns by name (first-seen order; missing → null).
pub(crate) fn combine(interp: &mut Interp, tables: &[Rc<Table>]) -> Res<Value> {
    let mut cols: Vec<Column> = Vec::new();
    for t in tables {
        for c in &t.columns {
            match cols.iter_mut().find(|d| d.name == c.name) {
                Some(d) => {
                    if d.ty.kind != c.ty.kind || d.ty.facet != c.ty.facet {
                        d.ty = MType::any();
                    } else if c.ty.nullable {
                        d.ty.nullable = true;
                    }
                }
                None => cols.push(c.clone()),
            }
        }
    }
    if let Some(rows) = reshape::combine(interp, tables, &cols)? {
        return make_rows(interp, cols, rows);
    }
    // A column missing from one of the tables becomes nullable any-compatible.
    let mut rows = Vec::new();
    for t in tables {
        let map: Vec<Option<usize>> = cols.iter().map(|c| t.index(&c.name)).collect();
        for r in &t.rows {
            interp.tick(1)?;
            rows.push(
                map.iter()
                    .map(|m| m.and_then(|i| r.get(i)).cloned().unwrap_or(Value::Null))
                    .collect(),
            );
        }
        interp.check_rows(rows.len())?;
    }
    make(interp, cols, rows)
}

fn combine_fn(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let whole = items(arg(a, 0))?;
    let ts: Vec<Rc<Table>> = whole
        .iter()
        .map(|t| tbl(t.plain()).cloned())
        .collect::<Res<_>>()?;
    let out = Value::describing_appended(&whole, combine(interp, &ts)?);
    match arg(a, 1) {
        Value::Null => Ok(out),
        cols => {
            let t = tbl(out.plain())?.clone();
            if !matches!(cols, Value::Type(_)) {
                let picked = select_columns(interp, &t, cols, &Value::num(MISSING_NULL))?;
                return Ok(out.describing_named(picked));
            }
            let typed = header(interp, cols, 0)?;
            let names = Value::list(typed.iter().map(|c| Value::Text(c.name.clone())).collect());
            let picked = select_columns(interp, &t, &names, &Value::num(MISSING_NULL))?;
            let made = make_rows(interp, typed, tbl(&picked)?.rows.clone())?;
            Ok(out.describing_named(made))
        }
    }
}

// ---------------------------------------------------------------------------
// Reshaping.

fn unpivot_impl(interp: &mut Interp, t: &Table, pivot: &[usize], attr: &str, value: &str) -> Res<Value> {
    let keep: Vec<usize> = (0..t.columns.len()).filter(|i| !pivot.contains(i)).collect();
    let mut cols: Vec<Column> = keep.iter().filter_map(|&i| t.columns.get(i).cloned()).collect();
    cols.push(col(attr, MType::prim(Kind::Text)));
    cols.push(col(value, MType::any()));
    if let Some(rows) = reshape::unpivot(interp, t, &keep, pivot)? {
        return make_rows(interp, cols, rows);
    }
    let mut rows = Vec::new();
    for r in &t.rows {
        for &p in pivot {
            interp.tick(1)?;
            let v = r.get(p).cloned().unwrap_or(Value::Null);
            if v.is_null() {
                continue;
            }
            let mut row: Vec<Value> = keep
                .iter()
                .map(|&i| r.get(i).cloned().unwrap_or(Value::Null))
                .collect();
            row.push(Value::Text(
                t.columns
                    .get(p)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "".into()),
            ));
            row.push(v);
            rows.push(row);
        }
        interp.check_rows(rows.len())?;
    }
    make(interp, cols, rows)
}

fn unpivot(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let pivot = key_cols(&t, arg(a, 1))?;
    unpivot_impl(interp, &t, &pivot, text(arg(a, 2))?, text(arg(a, 3))?)
}

fn unpivot_other(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let keep = key_cols(&t, arg(a, 1))?;
    let pivot: Vec<usize> = (0..t.columns.len()).filter(|i| !keep.contains(i)).collect();
    unpivot_impl(interp, &t, &pivot, text(arg(a, 2))?, text(arg(a, 3))?)
}

/// The error of a cell two rows of `Table.Pivot` go to, without an aggregation.
pub(super) const TOO_MANY: &str =
    "There were too many elements in the enumeration to complete the operation.";

fn pivot(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let values: Vec<Rc<str>> = names(arg(a, 1))?;
    let attr = index_of(&t, text(arg(a, 2))?)?;
    let val = index_of(&t, text(arg(a, 3))?)?;
    let agg = arg(a, 4).clone();
    let keep: Vec<usize> = (0..t.columns.len()).filter(|&i| i != attr && i != val).collect();
    let mut cols: Vec<Column> = keep.iter().filter_map(|&i| t.columns.get(i).cloned()).collect();
    cols.extend(values.iter().map(|v| col(v.clone(), MType::any())));
    if let Some(rows) = reshape::pivot(interp, &t, &keep, &values, attr, val, &agg)? {
        return make_rows(interp, cols, rows);
    }
    let keys: Vec<Vec<&Value>> = t
        .rows
        .iter()
        .map(|r| keep.iter().map(|&c| r.get(c).unwrap_or(&Value::Null)).collect())
        .collect();
    let groups = group_rows(interp, &keys, false)?;
    let mut rows = Vec::with_capacity(groups.len());
    for g in &groups {
        let Some(&first) = g.first() else { continue };
        let mut row: Vec<Value> = keep
            .iter()
            .map(|&c| {
                t.rows
                    .get(first)
                    .and_then(|r| r.get(c))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .collect();
        for v in &values {
            interp.tick(g.len() as u64)?;
            let hits: Vec<Value> = g
                .iter()
                .filter_map(|&i| t.rows.get(i))
                .filter(|r| matches!(r.get(attr), Some(Value::Text(x)) if x == v))
                .map(|r| r.get(val).cloned().unwrap_or(Value::Null))
                .collect();
            let cell = match &agg {
                Value::Null => match hits.len() {
                    0 => Value::Null,
                    1 => hits.into_iter().next().unwrap_or(Value::Null),
                    _ => Value::store(expr_err(TOO_MANY))?,
                },
                f => Value::store(interp.call(f, vec![Value::list(hits)]))?,
            };
            row.push(cell);
        }
        rows.push(row);
    }
    make(interp, cols, rows)
}

fn split_column(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let name = text(arg(a, 1))?;
    let c = index_of(&t, name)?;
    let splitter = func(arg(a, 2))?.clone();
    let default = arg(a, 4).clone();
    // a cell with more parts than columns: a list in the last column (`ExtraValues.List`), an
    // error, or the first ones (the default)
    let extra = match opt_number(arg(a, 5))? {
        None => 2.0,
        Some(e) if [0.0, 1.0, 2.0].contains(&e) => e,
        Some(_) => return expr_err("The specified ExtraValues is invalid."),
    };
    let split = if extra == 2.0 || (default.is_null() && !arg(a, 3).is_null()) {
        reshape::split(interp, &t, c, arg(a, 2), false)?
    } else {
        None
    };
    let mut called = None;
    if split.is_none() && extra == 2.0 && default.is_null() {
        called = reshape::split_by(interp, &t, c, &splitter)?;
    }
    let mut parts: Vec<Vec<Value>> = Vec::new();
    if split.is_none() && called.is_none() {
        for r in &t.rows {
            interp.tick(1)?;
            let cell = r.get(c).cloned().unwrap_or(Value::Null).check()?;
            let p = match cell {
                Value::Null => vec![Value::Null],
                v => match interp.call(&splitter, vec![v])? {
                    Value::List(l) => l.to_vec(),
                    other => vec![other],
                },
            };
            parts.push(p);
        }
    }
    let new_names: Vec<Rc<str>> = match arg(a, 3) {
        Value::Null => {
            let most = parts.iter().map(Vec::len).max().unwrap_or(1);
            let by_function = called.as_ref().map(Vec::len);
            let n = split
                .as_ref()
                .map(|s| s.most)
                .or(by_function)
                .unwrap_or(most)
                .max(1);
            (1..=n).map(|i| Rc::from(format!("{name}.{i}"))).collect()
        }
        Value::Number(_) => (1..=column_count_arg(interp, arg(a, 3))?)
            .map(|i| Rc::from(format!("{name}.{i}")))
            .collect(),
        v => names(v)?,
    };
    let w = new_names.len();
    let mut cols: Vec<Column> = Vec::new();
    for (i, cc) in t.columns.iter().enumerate() {
        if i == c {
            cols.extend(new_names.iter().map(|n| col(n.clone(), MType::any())));
        } else {
            cols.push(cc.clone());
        }
    }
    if let Some(split) = split
        && let Some(held) = t.rows.held_cols()
    {
        if extra == 1.0 && split.most > w {
            return expr_err("There were more columns in the result than expected.");
        }
        let mut made = held.to_vec();
        made.splice(
            c..=c,
            match w.checked_sub(1).filter(|_| extra == 0.0) {
                Some(last) => {
                    let mut firsts = split.columns(last, &default);
                    firsts.push(Rc::new(Col::Lists(split.rest(last))));
                    firsts
                }
                None => split.columns(w, &default),
            },
        );
        return make_rows(interp, cols, Rows::of_cols(t.rows.len(), made));
    }
    if let Some(mut called) = called
        && let Some(held) = t.rows.held_cols()
    {
        let nulls = Rc::new(Col::Cells(Cells::nulls(t.rows.len())));
        called.resize(w, nulls);
        let mut made = held.to_vec();
        made.splice(c..=c, called);
        return make_rows(interp, cols, Rows::of_cols(t.rows.len(), made));
    }
    let mut rows = Vec::with_capacity(t.rows.len());
    for (r, mut p) in t.rows.iter().zip(parts) {
        if extra == 1.0 && p.len() > w {
            return expr_err("There were more columns in the result than expected.");
        }
        if extra == 0.0
            && let Some(last) = w.checked_sub(1)
            && p.len() > last
        {
            let rest = p.split_off(last);
            p.push(Value::list(rest));
        }
        p.truncate(w);
        p.resize(w, default.clone());
        let mut row = Vec::with_capacity(r.len() + w);
        row.extend(r.iter().take(c).cloned());
        row.extend(p);
        row.extend(r.iter().skip(c + 1).cloned());
        rows.push(row);
    }
    make(interp, cols, rows)
}

fn combine_columns(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let src = key_cols(&t, arg(a, 1))?;
    let combiner = func(arg(a, 2))?.clone();
    let name = text(arg(a, 3))?;
    let first = src.iter().copied().min().unwrap_or(0);
    let mut cols: Vec<Column> = Vec::new();
    for (i, cc) in t.columns.iter().enumerate() {
        if i == first {
            cols.push(col(name, MType::any()));
        } else if !src.contains(&i) {
            cols.push(cc.clone());
        }
    }
    if let Some(made) = reshape::combine_columns(interp, &t, &src, arg(a, 2))?
        && let Some(held) = t.rows.held_cols()
    {
        let of = |(i, c): (usize, &Rc<Col>)| match i == first {
            true => Some(Rc::clone(&made)),
            false => (!src.contains(&i)).then(|| Rc::clone(c)),
        };
        let out = held.iter().enumerate().filter_map(of).collect();
        return make_rows(interp, cols, Rows::of_cols(t.rows.len(), out));
    }
    let mut rows = Vec::with_capacity(t.rows.len());
    for r in &t.rows {
        interp.tick(1)?;
        let vals: Vec<Value> = src
            .iter()
            .map(|&i| r.get(i).cloned().unwrap_or(Value::Null))
            .collect();
        let combined = Value::store(interp.call(&combiner, vec![Value::list(vals)]))?;
        let mut row = Vec::with_capacity(cols.len());
        for (i, v) in r.iter().enumerate() {
            if i == first {
                row.push(combined.clone());
            } else if !src.contains(&i) {
                row.push(v.clone());
            }
        }
        rows.push(row);
    }
    make(interp, cols, rows)
}

fn transpose(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let n = t.rows.len();
    let cols = header(interp, arg(a, 1), n)?;
    let rows = (0..t.columns.len())
        .map(|c| {
            (0..cols.len())
                .map(|r| {
                    t.rows
                        .get(r)
                        .and_then(|row| row.get(c))
                        .cloned()
                        .unwrap_or(Value::Null)
                })
                .collect()
        })
        .collect();
    make(interp, cols, rows)
}
