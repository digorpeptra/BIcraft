//! A Parquet file's footer metadata as the Apache Parquet format specification names it
//! (`FileMetaData` and its parts in `parquet.thrift`), for Power Query's `Parquet.Metadata`.
//! Role: parse parquet schema
//!
//! Only the footer is read, so a file whose columns the reader refuses (nested groups, repeated
//! fields, unknown types) still gives its metadata. Enumerations are given by the specification's
//! names (`INT64`, `OPTIONAL`, `SNAPPY`, `PLAIN`, `UTF8`); a value the specification does not
//! name is given as its number in text. Sizes are bounded by [`Caps::max_metadata_bytes`]: every
//! item read takes at least one byte of the footer.

use crate::meta::{FileMeta, SchemaElement};
use crate::{Caps, Result, Source};

pub use crate::meta::{Logical, Unit};

/// `FileMetaData`: the file's metadata.
#[derive(Debug, Clone, PartialEq)]
pub struct Metadata {
    /// `version`: the format version the writer followed.
    pub version: i32,
    /// `schema`: the schema's elements, depth first, the root first.
    pub schema: Vec<Field>,
    /// `num_rows`.
    pub num_rows: i64,
    /// `row_groups`.
    pub row_groups: Vec<RowGroup>,
    /// `key_value_metadata`: each key with its value (absent for a key without one).
    pub key_value_metadata: Vec<(String, Option<String>)>,
    /// `created_by`: the application that wrote the file.
    pub created_by: Option<String>,
}

/// `SchemaElement`: a column or a group of the schema.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    /// `type`: the physical type of a column; absent for a group.
    pub physical_type: Option<String>,
    pub type_length: Option<i32>,
    pub repetition_type: Option<String>,
    pub num_children: Option<i32>,
    pub converted_type: Option<String>,
    pub scale: Option<i32>,
    pub precision: Option<i32>,
    pub logical_type: Option<Logical>,
}

/// `RowGroup`.
#[derive(Debug, Clone, PartialEq)]
pub struct RowGroup {
    pub columns: Vec<ColumnChunk>,
    pub total_byte_size: i64,
    pub num_rows: i64,
}

/// `ColumnChunk` with its `ColumnMetaData`.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnChunk {
    /// `file_path`: another file holding the chunk; absent when it is in this file.
    pub file_path: Option<String>,
    /// `type`.
    pub physical_type: String,
    pub encodings: Vec<String>,
    pub path_in_schema: Vec<String>,
    /// `codec`.
    pub codec: String,
    pub num_values: i64,
    pub total_uncompressed_size: i64,
    pub total_compressed_size: i64,
    pub data_page_offset: i64,
    pub dictionary_page_offset: Option<i64>,
}

/// Reads the footer's metadata of a file.
pub fn read(src: &mut impl Source, caps: &Caps) -> Result<Metadata> {
    Ok(from_meta(crate::footer(src, caps)?))
}

fn from_meta(m: FileMeta) -> Metadata {
    Metadata {
        version: m.version,
        schema: m.schema.into_iter().map(field).collect(),
        num_rows: m.num_rows,
        row_groups: m
            .row_groups
            .into_iter()
            .map(|g| RowGroup {
                columns: g
                    .columns
                    .into_iter()
                    .map(|c| ColumnChunk {
                        file_path: c.file_path,
                        physical_type: physical_type(c.ty),
                        encodings: c.encodings.into_iter().map(encoding).collect(),
                        path_in_schema: c.path_in_schema,
                        codec: codec(c.codec),
                        num_values: c.num_values,
                        total_uncompressed_size: c.total_uncompressed,
                        total_compressed_size: c.total_compressed,
                        data_page_offset: c.data_page_offset,
                        dictionary_page_offset: c.dictionary_page_offset,
                    })
                    .collect(),
                total_byte_size: g.total_byte_size,
                num_rows: g.num_rows,
            })
            .collect(),
        key_value_metadata: m.key_value,
        created_by: m.created_by,
    }
}

fn field(e: SchemaElement) -> Field {
    Field {
        name: e.name,
        physical_type: e.ty.map(physical_type),
        type_length: e.type_length,
        repetition_type: e.repetition.map(repetition_type),
        num_children: e.num_children,
        converted_type: e.converted.map(converted_type),
        scale: e.scale,
        precision: e.precision,
        logical_type: e.logical,
    }
}

fn named(names: &[&str], v: i32) -> String {
    usize::try_from(v)
        .ok()
        .and_then(|i| names.get(i))
        .map_or_else(|| v.to_string(), |s| (*s).to_string())
}

/// `Type`.
fn physical_type(v: i32) -> String {
    named(
        &[
            "BOOLEAN",
            "INT32",
            "INT64",
            "INT96",
            "FLOAT",
            "DOUBLE",
            "BYTE_ARRAY",
            "FIXED_LEN_BYTE_ARRAY",
        ],
        v,
    )
}

/// `Encoding` (1 is not used by the specification).
fn encoding(v: i32) -> String {
    match v {
        0 | 2..=9 => crate::encoding::name(v),
        _ => v.to_string(),
    }
}

/// `FieldRepetitionType`.
fn repetition_type(v: i32) -> String {
    named(&["REQUIRED", "OPTIONAL", "REPEATED"], v)
}

/// `CompressionCodec`.
fn codec(v: i32) -> String {
    named(
        &[
            "UNCOMPRESSED",
            "SNAPPY",
            "GZIP",
            "LZO",
            "BROTLI",
            "LZ4",
            "ZSTD",
            "LZ4_RAW",
        ],
        v,
    )
}

/// `ConvertedType`.
fn converted_type(v: i32) -> String {
    named(
        &[
            "UTF8",
            "MAP",
            "MAP_KEY_VALUE",
            "LIST",
            "ENUM",
            "DECIMAL",
            "DATE",
            "TIME_MILLIS",
            "TIME_MICROS",
            "TIMESTAMP_MILLIS",
            "TIMESTAMP_MICROS",
            "UINT_8",
            "UINT_16",
            "UINT_32",
            "UINT_64",
            "INT_8",
            "INT_16",
            "INT_32",
            "INT_64",
            "JSON",
            "BSON",
            "INTERVAL",
        ],
        v,
    )
}

/// The member name of a `LogicalType` union.
pub fn logical_name(l: &Logical) -> String {
    match l {
        Logical::String => "STRING".into(),
        Logical::Map => "MAP".into(),
        Logical::List => "LIST".into(),
        Logical::Enum => "ENUM".into(),
        Logical::Decimal { .. } => "DECIMAL".into(),
        Logical::Date => "DATE".into(),
        Logical::Time { .. } => "TIME".into(),
        Logical::Timestamp { .. } => "TIMESTAMP".into(),
        Logical::Integer { .. } => "INTEGER".into(),
        Logical::Unknown => "UNKNOWN".into(),
        Logical::Json => "JSON".into(),
        Logical::Bson => "BSON".into(),
        Logical::Uuid => "UUID".into(),
        Logical::Float16 => "FLOAT16".into(),
        Logical::Other(id) => id.to_string(),
    }
}

/// The member name of a `TimeUnit` union.
pub fn unit_name(u: Unit) -> &'static str {
    match u {
        Unit::Millis => "MILLIS",
        Unit::Micros => "MICROS",
        Unit::Nanos => "NANOS",
    }
}
