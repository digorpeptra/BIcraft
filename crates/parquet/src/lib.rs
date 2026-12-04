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

use std::borrow::Cow;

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
    /// Largest column chunk (one column of one row group), compressed, in bytes: the most read
    /// from the file at once.
    pub max_chunk_bytes: usize,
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
            max_chunk_bytes: 1 << 30,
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

/// Where a file's bytes come from: memory ([`read`]) or a file read range by range
/// ([`FileSource`]), so a large file is never held whole.
pub trait Source {
    /// The file's length in bytes.
    fn size(&self) -> u64;
    /// `len` bytes from `offset`; an error when the range is not inside the file.
    fn read_at(&mut self, offset: u64, len: usize) -> Result<Cow<'_, [u8]>>;
}

impl Source for &[u8] {
    fn size(&self) -> u64 {
        self.len() as u64
    }

    fn read_at(&mut self, offset: u64, len: usize) -> Result<Cow<'_, [u8]>> {
        let start = usize::try_from(offset).map_err(|_| malformed("a range lies outside the file"))?;
        let end = start
            .checked_add(len)
            .ok_or_else(|| malformed("a range lies outside the file"))?;
        self.get(start..end)
            .map(Cow::Borrowed)
            .ok_or_else(|| malformed("a range lies outside the file"))
    }
}

/// A file on disk, read range by range.
#[derive(Debug)]
pub struct FileSource {
    file: std::fs::File,
    size: u64,
}

impl FileSource {
    pub fn open(path: &std::path::Path) -> std::io::Result<Self> {
        let file = std::fs::File::open(path)?;
        let size = file.metadata()?.len();
        Ok(Self { file, size })
    }
}

impl Source for FileSource {
    fn size(&self) -> u64 {
        self.size
    }

    fn read_at(&mut self, offset: u64, len: usize) -> Result<Cow<'_, [u8]>> {
        use std::io::{Read, Seek, SeekFrom};
        if offset.checked_add(len as u64).is_none_or(|end| end > self.size) {
            return Err(malformed("a range lies outside the file"));
        }
        let mut buf = Vec::new();
        buf.try_reserve_exact(len)
            .map_err(|_| Error::Limit(format!("cannot hold {len} bytes of the Parquet file")))?;
        let io = |e: std::io::Error| Error::Malformed(format!("the file could not be read: {e}"));
        self.file.seek(SeekFrom::Start(offset)).map_err(io)?;
        (&mut self.file)
            .take(len as u64)
            .read_to_end(&mut buf)
            .map_err(io)?;
        if buf.len() != len {
            return Err(malformed("truncated"));
        }
        Ok(Cow::Owned(buf))
    }
}

/// The footer's metadata.
fn footer(src: &mut impl Source, caps: &Caps) -> Result<FileMeta> {
    let size = src.size();
    if size < 12 || src.read_at(0, 4)?.as_ref() != &MAGIC[..] {
        return Err(malformed("the file does not start with PAR1"));
    }
    let tail = src.read_at(size - 8, 8)?.into_owned();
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
    let len = u64::from(u32::from_le_bytes(len_bytes));
    let end = size - 8;
    let start = end
        .checked_sub(len)
        .filter(|s| *s >= 4)
        .ok_or_else(|| malformed("the metadata length is larger than the file"))?;
    let len = usize::try_from(len).map_err(|_| malformed("the metadata length is larger than the file"))?;
    if len > caps.max_metadata_bytes {
        return Err(Error::Limit(format!(
            "the Parquet metadata is larger than {} bytes",
            caps.max_metadata_bytes
        )));
    }
    meta::file_meta(&src.read_at(start, len)?)
}

/// An open Parquet file: its schema and row groups, read one row group at a time
/// ([`Reader::read_group`]), so only the rows kept are held.
#[derive(Debug)]
pub struct Reader<S> {
    src: S,
    meta: FileMeta,
    leaves: Vec<column::Leaf>,
    caps: Caps,
    rows: usize,
    groups: Vec<usize>,
}

impl<S: Source> Reader<S> {
    /// Reads and checks the footer: the columns' count against [`Caps::max_columns`], the row
    /// groups' counts. The rows are not capped here but by what is read ([`Reader::read_rows`]).
    pub fn open(mut src: S, caps: &Caps) -> Result<Self> {
        let meta = footer(&mut src, caps)?;
        let leaves = column::leaves(&meta)?;
        if leaves.len() > caps.max_columns {
            return Err(Error::Limit(format!(
                "{} columns (max {})",
                leaves.len(),
                caps.max_columns
            )));
        }
        let rows = usize::try_from(meta.num_rows).map_err(|_| malformed("a negative row count"))?;
        let mut groups = Vec::with_capacity(meta.row_groups.len());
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
            groups.push(n);
        }
        if sum != rows {
            return Err(malformed(
                "the row groups' row counts do not add up to the file's",
            ));
        }
        Ok(Self {
            src,
            meta,
            leaves,
            caps: caps.clone(),
            rows,
            groups,
        })
    }

    /// The file's rows (the footer's count).
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The columns' names and types, in schema order.
    pub fn columns(&self) -> Vec<(String, ColumnType)> {
        self.leaves.iter().map(|l| (l.name.clone(), l.ty)).collect()
    }

    /// The rows of each row group.
    pub fn groups(&self) -> &[usize] {
        &self.groups
    }

    /// The values of the first `take` rows of row group `i` (its pages after them are not
    /// decoded), one list per column, `take` at most [`Caps::max_rows`]; text and binary values
    /// are charged to `budget`.
    pub fn read_group(&mut self, i: usize, take: usize, budget: &mut Budget) -> Result<Vec<Vec<Value>>> {
        let g = self
            .meta
            .row_groups
            .get(i)
            .ok_or_else(|| malformed("no such row group"))?;
        let n = self.groups.get(i).copied().unwrap_or(0);
        let take = take.min(n);
        if take > self.caps.max_rows {
            return Err(Error::Limit(format!("more than {} rows", self.caps.max_rows)));
        }
        if (take as u64).saturating_mul(self.leaves.len() as u64) > self.caps.max_cells {
            return Err(Error::Limit(format!("more than {} cells", self.caps.max_cells)));
        }
        let mut out = Vec::with_capacity(self.leaves.len());
        for (c, leaf) in self.leaves.iter().enumerate() {
            let named = |e: Error| column::name_error(e, &leaf.name);
            let chunk = g
                .columns
                .get(c)
                .ok_or_else(|| malformed("missing column chunk"))?;
            let (start, len) = column::chunk_range(chunk).map_err(named)?;
            if len > self.caps.max_chunk_bytes {
                return Err(Error::Limit(format!(
                    "a Parquet column chunk is larger than {} bytes",
                    self.caps.max_chunk_bytes
                )));
            }
            let data = self
                .src
                .read_at(start, len)
                .map_err(|_| named(malformed("a column chunk lies outside the file")))?;
            let mut values = Vec::new();
            values
                .try_reserve_exact(take)
                .map_err(|_| Error::Limit(format!("cannot hold {take} Parquet values")))?;
            column::read_chunk(&data, chunk, leaf, (n, take), &self.caps, budget, &mut values)
                .map_err(named)?;
            out.push(values);
        }
        Ok(out)
    }

    /// The first `max` rows (all of them with `None`), read row group by row group up to the
    /// last group needed. More rows kept than [`Caps::max_rows`], or cells than
    /// [`Caps::max_cells`], is [`Error::Limit`].
    pub fn read_rows(&mut self, max: Option<usize>) -> Result<Document> {
        let want = max.map_or(self.rows, |m| m.min(self.rows));
        if want > self.caps.max_rows {
            return Err(Error::Limit(format!("more than {} rows", self.caps.max_rows)));
        }
        if (want as u64).saturating_mul(self.leaves.len() as u64) > self.caps.max_cells {
            return Err(Error::Limit(format!("more than {} cells", self.caps.max_cells)));
        }
        let mut budget = Budget::new(self.caps.max_value_bytes, self.caps.max_value_total);
        let mut columns: Vec<Column> = Vec::with_capacity(self.leaves.len());
        for l in &self.leaves {
            let mut values = Vec::new();
            values
                .try_reserve_exact(want)
                .map_err(|_| Error::Limit(format!("cannot hold {want} Parquet rows")))?;
            columns.push(Column {
                name: l.name.clone(),
                ty: l.ty,
                values,
            });
        }
        let mut got = 0usize;
        for i in 0..self.groups.len() {
            if got >= want {
                break;
            }
            let take = want - got;
            let group = self.read_group(i, take, &mut budget)?;
            for (c, vals) in columns.iter_mut().zip(group) {
                c.values.extend(vals);
            }
            got = got.saturating_add(self.groups.get(i).copied().unwrap_or(0).min(take));
        }
        Ok(Document { columns, rows: want })
    }
}

/// Reads a whole Parquet file.
pub fn read(bytes: &[u8], caps: &Caps) -> Result<Document> {
    Reader::open(bytes, caps)?.read_rows(None)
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
        max_chunk_bytes: 8 << 20,
    };
    let _ = read(data, &caps);
}
