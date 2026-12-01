//! Partition keys of G108 (2026-12-01): `Table.PartitionKey`, `Table.ReplacePartitionKey`,
//! `Table.PartitionValues` and `Table.FromPartitions`, after the public Power Query M reference.
//! A table carries its partition key as `Type.TablePartitionKey` reads it from its type; the
//! functions that keep a table's columns and pick some of its rows keep it, as for keys
//! (`docs/formats/data-sources.md`, "Added in G108").

use std::rc::Rc;

use super::table::{col, combine, group_rows, index_of, make};
use super::{Builtin, arg, b, items, list, mtype, tbl, text};
use crate::m::eval::Interp;
use crate::m::value::{MType, Res, Table, Value, expr_err};

pub(crate) static FUNCS: &[Builtin] = &[
    b("Table.PartitionKey", 1, 1, partition_key),
    b("Table.ReplacePartitionKey", 2, 2, replace_partition_key),
    b("Table.PartitionValues", 1, 1, partition_values),
    b("Table.FromPartitions", 2, 3, from_partitions),
];

/// `Table.PartitionKey(table)`: the partition key's columns, or null when it has none.
fn partition_key(_: &mut Interp, a: &[Value]) -> Res<Value> {
    Ok(match &tbl(arg(a, 0))?.partition {
        Some(cols) => Value::list(cols.iter().cloned().map(Value::Text).collect()),
        None => Value::Null,
    })
}

/// `Table.ReplacePartitionKey(table, partitionKey)`: the table with that key (null: none). A
/// column the table does not have is an error.
fn replace_partition_key(_: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?;
    let key = match arg(a, 1) {
        Value::Null => None,
        v => {
            list(v)?;
            let mut cols: Vec<Rc<str>> = Vec::new();
            for c in items(v)? {
                let name = text(&c)?;
                index_of(t, name)?;
                cols.push(name.into());
            }
            Some(cols)
        }
    };
    let mut out = Table::clone(t);
    out.partition = key;
    out.cube = None;
    Ok(Value::table(out))
}

/// `Table.PartitionValues(table)`: one column per partition key column, one row per partition
/// (each distinct combination of their values, in order of first appearance). A table without
/// a partition key is one partition: one row and no column (our reading).
fn partition_values(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let t = tbl(arg(a, 0))?.clone();
    let Some(key) = &t.partition else {
        return make(interp, Vec::new(), vec![Vec::new()]);
    };
    let cols: Vec<usize> = key.iter().map(|n| index_of(&t, n)).collect::<Res<_>>()?;
    let keys: Vec<Vec<&Value>> = t
        .rows
        .iter()
        .map(|r| cols.iter().map(|&c| r.get(c).unwrap_or(&Value::Null)).collect())
        .collect();
    let groups = group_rows(interp, &keys, false)?;
    let rows = groups
        .iter()
        .filter_map(|g| g.first().and_then(|&f| keys.get(f)))
        .map(|k| k.iter().map(|v| (*v).clone()).collect())
        .collect();
    let columns = cols.iter().filter_map(|&c| t.columns.get(c).cloned()).collect();
    make(interp, columns, rows)
}

/// `Table.FromPartitions(partitionColumn, partitions, partitionColumnType)`: the tables of the
/// `{value, table}` pairs combined as `Table.Combine` does, with a last column holding each
/// row's partition value (typed `any` unless a type is given). The result's partition key is
/// that column, followed by the parts' own key when they all have the same one (our reading).
fn from_partitions(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    let name = text(arg(a, 0))?.to_string();
    let ty = match arg(a, 2) {
        Value::Null => MType::any(),
        v => mtype(v)?,
    };
    let mut values = Vec::new();
    let mut parts: Vec<Rc<Table>> = Vec::new();
    for p in items(arg(a, 1))? {
        let pair = items(&p)?;
        let (Some(v), Some(t), 2) = (pair.first(), pair.get(1), pair.len()) else {
            return expr_err("Each partition must be a list of a value and a table.");
        };
        parts.push(tbl(t)?.clone());
        values.push(v.clone());
    }
    let combined = combine(interp, &parts)?;
    let combined = tbl(&combined)?;
    if combined.index(&name).is_some() {
        return expr_err(format!("The column '{name}' already exists in the table."));
    }
    let mut columns = combined.columns.clone();
    columns.push(col(name.as_str(), ty));
    let mut rows = Vec::with_capacity(combined.rows.len());
    let mut it = combined.rows.iter();
    for (part, v) in parts.iter().zip(&values) {
        for row in it.by_ref().take(part.rows.len()) {
            let mut row = row.clone();
            row.push(v.clone());
            rows.push(row);
        }
    }
    let out = make(interp, columns, rows)?;
    let mut out = Table::clone(tbl(&out)?);
    let mut key: Vec<Rc<str>> = vec![name.as_str().into()];
    if let Some(first) = parts.first().and_then(|p| p.partition.clone())
        && parts.iter().all(|p| p.partition.as_ref() == Some(&first))
    {
        key.extend(first);
    }
    out.partition = Some(key);
    Ok(Value::table(out))
}
