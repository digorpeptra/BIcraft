//! L0: a reader of the flat subset of Apache Parquet files, for Power Query's
//! `Parquet.Document` (`docs/formats/parquet.md`).
//!
//! Read from the Apache Parquet format specification (*File Format*, *Encodings*, *Logical
//! Types*, *Compression*, the Thrift definitions of `parquet.thrift`) and the Thrift compact
//! protocol, Snappy and LZ4 format descriptions. What it reads: the footer and its metadata, data
//! pages v1 and v2, dictionary pages, the `PLAIN`, dictionary, `RLE`, `DELTA_*` and
//! `BYTE_STREAM_SPLIT` encodings, uncompressed, Snappy, GZIP, ZSTD, LZ4 and LZ4_RAW pages, and
//! flat schemas of required and optional columns. A nested group or a repeated field is refused
//! with an error naming the column.
//!
//! Input files are hostile: every size read from the file is checked against the buffer and the
//! caps of [`Caps`] before anything is allocated.
//!
//! ```
//! use bicraft_parquet::{read, write, Caps, ColumnType, Value};
//! let file = write::File::new()
//!     .column(write::Column::int64("Id", vec![Some(1), None, Some(3)]))
//!     .column(write::Column::text("Name", vec![Some("a"), Some("b"), None]))
//!     .to_bytes();
//! let doc = read(&file, &Caps::default())?;
//! assert_eq!(doc.rows, 3);
//! assert_eq!(doc.columns[0].ty, ColumnType::Int64);
//! assert_eq!(doc.columns[1].values[1], Value::Text("b".into()));
//! # Ok::<(), bicraft_parquet::Error>(())
//! ```
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod codec;
mod column;
mod encoding;
mod meta;
mod thrift;
pub mod write;

#[cfg(test)]
mod tests;

pub use encoding::{Phys, PhysType};
use meta::FileMeta;

/// Why a file was not read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bytes are not a well-formed Parquet file.
    #[error("not a valid Parquet file: {0}")]
    Malformed(String),
    /// A well-formed feature this reader does not read (nested columns, a codec, an encoding).
    #[error("{0}")]
    Unsupported(String),
    /// A size over one of the [`Caps`].
    #[error("{0}")]
    Limit(String),
}

pub type Result<T> = std::result::Result<T, Error>;

/// Size caps of one read.
#[derive(Debug, Clone)]
pub struct Caps {
    /// Most rows.
    pub max_rows: usize,
    /// Most columns.
    pub max_columns: usize,
    /// Most cells (rows × columns).
    pub max_cells: u64,
    /// Longest footer metadata, in bytes.
    pub max_metadata_bytes: usize,
    /// Largest page once decompressed, in bytes.
    pub max_page_bytes: usize,
    /// Longest text or binary value, in bytes.
    pub max_value_bytes: usize,
    /// Most bytes of text and binary values in all.
    pub max_value_total: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            max_rows: 10_000_000,
            max_columns: 4096,
            max_cells: 100_000_000,
            max_metadata_bytes: 64 << 20,
            max_page_bytes: 256 << 20,
            max_value_bytes: 1 << 20,
            max_value_total: 1 << 30,
        }
    }
}

/// The text and binary bytes a read may still produce.
#[derive(Debug)]
pub struct Budget {
    max_value: usize,
    left: usize,
}

impl Budget {
    pub fn new(max_value: usize, total: usize) -> Self {
        Self {
            max_value,
            left: total,
        }
    }

    /// Charges one value of `n` bytes.
    pub fn value(&mut self, n: usize) -> Result<()> {
        if n > self.max_value {
            return Err(Error::Limit(format!(
                "a Parquet value is longer than {} bytes",
                self.max_value
            )));
        }
        self.left = self
            .left
            .checked_sub(n)
            .ok_or_else(|| Error::Limit("the Parquet file's text and binary values are too large".into()))?;
        Ok(())
    }
}

/// The type of a column, as `Parquet.Document` types it (`docs/formats/parquet.md`, *Types*).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColumnType {
    /// `BOOLEAN`.
    Logical,
    /// `INT(8, true)`.
    Int8,
    /// `INT(16, true)`.
    Int16,
    /// `INT32` without annotation or `INT(32, true)`.
    Int32,
    /// `INT64`, `INT(64, true)`, `INT(16/32, false)`.
    Int64,
    /// `INT(8, false)`.
    Byte,
    /// `DECIMAL` and `INT(64, false)`.
    Decimal,
    /// `FLOAT`.
    Single,
    /// `DOUBLE`.
    Double,
    Date,
    Time,
    /// A timestamp not adjusted to UTC, or a legacy `INT96` timestamp.
    DateTime,
    /// A timestamp adjusted to UTC.
    DateTimeZone,
    /// `STRING`, `ENUM`, `JSON`, `UUID`.
    Text,
    /// `BYTE_ARRAY` and `FIXED_LEN_BYTE_ARRAY` without a text annotation, `BSON`.
    Binary,
    /// `UNKNOWN`: always null.
    Null,
}

/// One cell.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Double(f64),
    /// An exact decimal: `unscaled / 10^scale`.
    Decimal {
        unscaled: i128,
        scale: u32,
    },
    /// Days since 1970-01-01.
    Date(i32),
    /// Milliseconds since midnight.
    Time(i64),
    /// Milliseconds since 1970-01-01T00:00 (UTC for [`ColumnType::DateTimeZone`]).
    Timestamp(i64),
    Text(String),
    Bytes(Vec<u8>),
}

/// One column of a [`Document`].
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: ColumnType,
    /// One value per row.
    pub values: Vec<Value>,
}

/// A file's columns, in schema order.
#[derive(Debug, Clone, PartialEq)]
pub struct Document {
    pub columns: Vec<Column>,
    pub rows: usize,
}

const MAGIC: &[u8; 4] = b"PAR1";

fn malformed(what: &str) -> Error {
    Error::Malformed(what.to_string())
}

/// The footer's metadata.
fn footer(bytes: &[u8], caps: &Caps) -> Result<FileMeta> {
    if bytes.len() < 12 || bytes.get(..4) != Some(&MAGIC[..]) {
        return Err(malformed("the file does not start with PAR1"));
    }
    let tail = bytes
        .get(bytes.len() - 8..)
        .ok_or_else(|| malformed("truncated"))?;
    if tail.get(4..) == Some(&b"PARE"[..]) {
        return Err(Error::Unsupported("encrypted Parquet files are not read".into()));
    }
    if tail.get(4..) != Some(&MAGIC[..]) {
        return Err(malformed("the file does not end with PAR1"));
    }
    let len_bytes: [u8; 4] = tail
        .get(..4)
        .and_then(|s| s.try_into().ok())
        .ok_or_else(|| malformed("truncated"))?;
    let len = u32::from_le_bytes(len_bytes) as usize;
    let end = bytes.len() - 8;
    let start = end
        .checked_sub(len)
        .filter(|s| *s >= 4)
        .ok_or_else(|| malformed("the metadata length is larger than the file"))?;
    if len > caps.max_metadata_bytes {
        return Err(Error::Limit(format!(
            "the Parquet metadata is larger than {} bytes",
            caps.max_metadata_bytes
        )));
    }
    meta::file_meta(bytes.get(start..end).ok_or_else(|| malformed("truncated"))?)
}

/// Reads a whole Parquet file.
pub fn read(bytes: &[u8], caps: &Caps) -> Result<Document> {
    let meta = footer(bytes, caps)?;
    let leaves = column::leaves(&meta)?;
    if leaves.len() > caps.max_columns {
        return Err(Error::Limit(format!(
            "{} columns (max {})",
            leaves.len(),
            caps.max_columns
        )));
    }
    let rows = usize::try_from(meta.num_rows).map_err(|_| malformed("a negative row count"))?;
    if rows > caps.max_rows {
        return Err(Error::Limit(format!("more than {} rows", caps.max_rows)));
    }
    if (rows as u64).saturating_mul(leaves.len() as u64) > caps.max_cells {
        return Err(Error::Limit(format!("more than {} cells", caps.max_cells)));
    }
    let mut sum = 0usize;
    for g in &meta.row_groups {
        let n = usize::try_from(g.num_rows).map_err(|_| malformed("a negative row count"))?;
        sum = sum
            .checked_add(n)
            .ok_or_else(|| malformed("row counts overflow"))?;
        if g.columns.len() != leaves.len() {
            return Err(malformed(
                "a row group has another number of columns than the schema",
            ));
        }
    }
    if sum != rows {
        return Err(malformed(
            "the row groups' row counts do not add up to the file's",
        ));
    }
    let mut budget = Budget::new(caps.max_value_bytes, caps.max_value_total);
    let mut columns = Vec::with_capacity(leaves.len());
    for (i, leaf) in leaves.iter().enumerate() {
        let mut values = Vec::with_capacity(rows);
        for g in &meta.row_groups {
            let chunk = g
                .columns
                .get(i)
                .ok_or_else(|| malformed("missing column chunk"))?;
            let n = usize::try_from(g.num_rows).unwrap_or(0);
            column::read_chunk(bytes, chunk, leaf, n, caps, &mut budget, &mut values)
                .map_err(|e| column::name_error(e, &leaf.name))?;
        }
        columns.push(Column {
            name: leaf.name.clone(),
            ty: leaf.ty,
            values,
        });
    }
    Ok(Document { columns, rows })
}

/// Reads `data` with small caps and ignores the result (the fuzz targets' entry point).
pub fn fuzz(data: &[u8]) {
    let caps = Caps {
        max_rows: 100_000,
        max_columns: 64,
        max_cells: 1_000_000,
        max_metadata_bytes: 1 << 20,
        max_page_bytes: 4 << 20,
        max_value_bytes: 1 << 16,
        max_value_total: 8 << 20,
    };
    let _ = read(data, &caps);
}
