//! `Parquet.Metadata`: a Parquet file's footer metadata as a record, read by `bicraft-parquet`.
//! Role: parse parquet schema
//!
//! The Power Query M reference gives the function's name and arity only, no shape, so the record
//! follows the Apache Parquet format specification's `FileMetaData` (`parquet.thrift`): its
//! field names, its enumerations by their names, a union (`LogicalType`) as a record of its one
//! member (`docs/formats/parquet.md`, *Metadata*). Only the footer is read: a file whose columns
//! `Parquet.Document` refuses still gives its metadata.

use std::rc::Rc;

use bicraft_parquet::metadata::{self, ColumnChunk, Field, Logical, Metadata, RowGroup};

use super::parquet::{caps, pq_err, source};
use super::table::{col, make};
use super::{Builtin, arg, b, conv_err};
use crate::m::eval::Interp;
use crate::m::value::{Facet, Kind, MType, Num, Record, Res, Value};

pub(crate) static FUNCS: &[Builtin] = &[b("Parquet.Metadata", 1, 1, parquet_metadata)];

/// `Parquet.Metadata(binary)`: `[version, schema, num_rows, row_groups, key_value_metadata,
/// created_by]`, the schema, row groups (each with its column chunks) and key-value pairs as
/// tables.
fn parquet_metadata(interp: &mut Interp, a: &[Value]) -> Res<Value> {
    if !matches!(arg(a, 0), Value::Binary(_)) {
        return conv_err(arg(a, 0), "Binary");
    }
    let mut src = source(arg(a, 0))?;
    let m = match metadata::read(&mut src, &caps(&interp.limits)) {
        Ok(m) => m,
        Err(e) => return pq_err(e),
    };
    record(interp, m)
}

fn record(interp: &mut Interp, m: Metadata) -> Res<Value> {
    let chunks: usize = m.row_groups.iter().map(|g| g.columns.len()).sum();
    interp.tick((m.schema.len() + m.row_groups.len() + chunks + m.key_value_metadata.len()) as u64)?;
    let schema = schema(interp, m.schema)?;
    let groups = m
        .row_groups
        .into_iter()
        .map(|g| row_group(interp, g))
        .collect::<Res<Vec<_>>>()?;
    let row_groups = make(
        interp,
        vec![
            col("columns", MType::prim(Kind::Table)),
            col("total_byte_size", int64()),
            col("num_rows", int64()),
        ],
        groups,
    )?;
    let key_values = make(
        interp,
        vec![
            col("key", MType::prim(Kind::Text)),
            col("value", MType::prim(Kind::Text).nullable()),
        ],
        m.key_value_metadata
            .into_iter()
            .map(|(k, v)| vec![Value::text(k), opt_text(v)])
            .collect(),
    )?;
    Ok(Value::record(vec![
        ("version", int(i64::from(m.version))),
        ("schema", schema),
        ("num_rows", int(m.num_rows)),
        ("row_groups", row_groups),
        ("key_value_metadata", key_values),
        ("created_by", opt_text(m.created_by)),
    ]))
}

fn schema(interp: &mut Interp, fields: Vec<Field>) -> Res<Value> {
    let text = || MType::prim(Kind::Text).nullable();
    let num = || int32().nullable();
    make(
        interp,
        vec![
            col("name", MType::prim(Kind::Text)),
            col("type", text()),
            col("type_length", num()),
            col("repetition_type", text()),
            col("num_children", num()),
            col("converted_type", text()),
            col("scale", num()),
            col("precision", num()),
            col("logical_type", MType::prim(Kind::Record).nullable()),
        ],
        fields
            .into_iter()
            .map(|f| {
                vec![
                    Value::text(f.name),
                    opt_text(f.physical_type),
                    opt_int(f.type_length),
                    opt_text(f.repetition_type),
                    opt_int(f.num_children),
                    opt_text(f.converted_type),
                    opt_int(f.scale),
                    opt_int(f.precision),
                    f.logical_type.map_or(Value::Null, |l| logical(&l)),
                ]
            })
            .collect(),
    )
}

fn row_group(interp: &mut Interp, g: RowGroup) -> Res<Vec<Value>> {
    let columns = make(
        interp,
        vec![
            col("file_path", MType::prim(Kind::Text).nullable()),
            col("type", MType::prim(Kind::Text)),
            col("encodings", MType::prim(Kind::List)),
            col("path_in_schema", MType::prim(Kind::List)),
            col("codec", MType::prim(Kind::Text)),
            col("num_values", int64()),
            col("total_uncompressed_size", int64()),
            col("total_compressed_size", int64()),
            col("data_page_offset", int64()),
            col("dictionary_page_offset", int64().nullable()),
        ],
        g.columns.into_iter().map(chunk).collect(),
    )?;
    Ok(vec![columns, int(g.total_byte_size), int(g.num_rows)])
}

fn chunk(c: ColumnChunk) -> Vec<Value> {
    let texts = |v: Vec<String>| Value::list(v.into_iter().map(Value::text).collect());
    vec![
        opt_text(c.file_path),
        Value::text(c.physical_type),
        texts(c.encodings),
        texts(c.path_in_schema),
        Value::text(c.codec),
        int(c.num_values),
        int(c.total_uncompressed_size),
        int(c.total_compressed_size),
        int(c.data_page_offset),
        c.dictionary_page_offset.map_or(Value::Null, int),
    ]
}

/// A `LogicalType` union: a record whose one field is the member, its value the member's fields
/// (a `TimeUnit`, itself a union of empty members, by its member's name).
fn logical(l: &Logical) -> Value {
    let fields: Vec<(&str, Value)> = match *l {
        Logical::Decimal { scale, precision } => vec![
            ("scale", int(i64::from(scale))),
            ("precision", int(i64::from(precision))),
        ],
        Logical::Time { utc, unit } | Logical::Timestamp { utc, unit } => vec![
            ("isAdjustedToUTC", Value::Logical(utc)),
            ("unit", Value::text(metadata::unit_name(unit))),
        ],
        Logical::Integer { bits, signed } => vec![
            ("bitWidth", int(i64::from(bits))),
            ("isSigned", Value::Logical(signed)),
        ],
        _ => Vec::new(),
    };
    let member = Value::record(fields);
    Value::Record(Rc::new(Record::new(vec![(
        Rc::from(metadata::logical_name(l)),
        member,
    )])))
}

fn int64() -> MType {
    MType::facet(Kind::Number, Facet::Int64)
}

fn int32() -> MType {
    MType::facet(Kind::Number, Facet::Int32)
}

fn int(i: i64) -> Value {
    Value::Number(Num::int(i128::from(i)))
}

fn opt_int(i: Option<i32>) -> Value {
    i.map_or(Value::Null, |i| int(i64::from(i)))
}

fn opt_text(s: Option<String>) -> Value {
    s.map_or(Value::Null, Value::text)
}
