//! L0: a reader of the flat subset of Apache Parquet files, for Power Query's
//! `Parquet.Document` (`docs/formats/parquet.md`).
//!
//! Read from the Apache Parquet format specification (*File Format*, *Encodings*, *Logical
//! Types*, *Compression*, the Thrift definitions of `parquet.thrift`) and the Thrift compact
//! protocol, Snappy and LZ4 format descriptions. What it reads: the footer and its metadata, data
//! pages v1 and v2, dictionary pages, the `PLAIN`, dictionary, `RLE`, `DELTA_*` and
//! `BYTE_STREAM_SPLIT` encodings, uncompressed, Snappy, GZIP, ZSTD, LZ4 and LZ4_RAW pages, and
//! flat schemas of required and optional columns. A nested group or a repeated field is refused
//! with an error naming the column, or left aside ([`Reader::open_some`]); [`nested`] reads such columns
//! as trees.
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
mod few;
mod inflate;
mod meta;
pub mod metadata;
pub mod nested;
mod thrift;
mod typed;
mod wild;
pub mod write;
pub mod write_nested;
mod zstd;

#[cfg(test)]
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_edges;
#[cfg(test)]
mod tests_nested;

use std::borrow::Cow;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

pub use encoding::{Phys, PhysType};
pub use few::{Few, Of, Over, Wholes};
use meta::FileMeta;
pub use typed::{ColumnValues, GAP, Marks, TextPart, TextValues, Texts, Validity, plain_at};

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
    /// The total the columns decoded at the same time all charge, so together they never hold
    /// more than one budget's bytes (`None`: `left` alone).
    shared: Option<Arc<AtomicUsize>>,
}

impl Budget {
    pub fn new(max_value: usize, total: usize) -> Self {
        Self {
            max_value,
            left: total,
            shared: None,
        }
    }

    /// A budget of `total` bytes that others charge too ([`Budget::share`]).
    pub fn shared(max_value: usize, total: usize) -> Self {
        Self::pooled(max_value, Arc::new(AtomicUsize::new(total)))
    }

    /// Another budget that charges the same bytes when this one is [`Budget::shared`], else one with
    /// none to give.
    #[must_use]
    pub fn share(&self) -> Self {
        Self {
            max_value: self.max_value,
            left: 0,
            shared: self.shared.clone(),
        }
    }

    /// A budget that charges `pool`, which other threads' budgets charge too.
    fn pooled(max_value: usize, pool: Arc<AtomicUsize>) -> Self {
        Self {
            max_value,
            left: 0,
            shared: Some(pool),
        }
    }

    /// Gives back `n` bytes charged for values that are not kept.
    pub(crate) fn refund(&mut self, n: usize) {
        match &self.shared {
            Some(pool) => {
                pool.fetch_add(n, Ordering::Relaxed);
            }
            None => self.left = self.left.saturating_add(n),
        }
    }

    /// The longest value it takes.
    pub(crate) fn max_value(&self) -> usize {
        self.max_value
    }

    /// Charges one value of `n` bytes.
    pub fn value(&mut self, n: usize) -> Result<()> {
        self.check_value(n)?;
        self.charge(n)
    }

    /// Refuses a value of `n` bytes without charging it (a typed column charges a page's values
    /// together, after checking each).
    pub(crate) fn check_value(&self, n: usize) -> Result<()> {
        if n > self.max_value {
            return Err(Error::Limit(format!(
                "a Parquet value is longer than {} bytes",
                self.max_value
            )));
        }
        Ok(())
    }

    /// Charges `n` bytes of text or binary values, each already checked with [`Self::check_value`]
    /// when it is one value.
    pub(crate) fn charge(&mut self, n: usize) -> Result<()> {
        let over = || Error::Limit("the Parquet file's text and binary values are too large".into());
        match &self.shared {
            Some(pool) => {
                pool.try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(n))
                    .map_err(|_| over())?;
            }
            None => self.left = self.left.checked_sub(n).ok_or_else(over)?,
        }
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
    /// Ticks of 100 ns since midnight.
    Time(i64),
    /// Ticks of 100 ns since 1970-01-01T00:00 (UTC for [`ColumnType::DateTimeZone`]).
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

/// Smallest row group whose columns are each worth a thread: about a CSV parse chunk
/// (`crates/data/src/csvscan.rs`, `MIN_CHUNK`).
const PARALLEL_BYTES: usize = 256 << 10;

/// The threads one row group's columns are decoded on: those BIcraft may keep at work, at most 32
/// (the CSV fast path's rule).
fn threads() -> usize {
    bicraft_env::threads::processors().min(32)
}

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
    /// [`Source::read_at`] into a buffer of the caller's, whose memory may be used again.
    fn read_into(&mut self, offset: u64, len: usize, _spare: Vec<u8>) -> Result<Vec<u8>> {
        self.read_at(offset, len).map(Cow::into_owned)
    }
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
        self.read_into(offset, len, Vec::new()).map(Cow::Owned)
    }

    fn read_into(&mut self, offset: u64, len: usize, spare: Vec<u8>) -> Result<Vec<u8>> {
        use std::io::{Read, Seek, SeekFrom};
        if offset.checked_add(len as u64).is_none_or(|end| end > self.size) {
            return Err(malformed("a range lies outside the file"));
        }
        let mut buf = spare;
        buf.clear();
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
        Ok(buf)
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

/// One column chunk of a row group: its leaf, the bytes read, or the error its turn reports.
struct Chunk<'a> {
    leaf: &'a column::Leaf,
    data: Option<(&'a meta::ChunkMeta, Vec<u8>)>,
    error: Option<Error>,
}

/// An open Parquet file: its schema and row groups, read one row group at a time
/// ([`Reader::read_group`]), so only the rows kept are held.
#[derive(Debug)]
pub struct Reader<S> {
    src: S,
    meta: FileMeta,
    /// The columns read, and the place of each among the row groups' column chunks.
    leaves: Vec<column::Leaf>,
    places: Vec<usize>,
    /// The names of the others ([`Reader::open_some`]), with the place of their first leaf.
    left: Vec<(usize, String)>,
    caps: Caps,
    rows: usize,
    groups: Vec<usize>,
    /// The memory of the last row group's column chunks and pages, for the next one's: touching
    /// fresh memory costs as much as reading a file the system has cached.
    chunks: Pages,
    pages: Pages,
    marked: Option<(Marks, bool)>,
    /// By column read, what is asked of its numbers.
    few: Vec<Option<Few>>,
}

/// A column of a row group, read and ready to be decoded ([`Reader::open_column`]).
pub struct ColumnChunk {
    column: usize,
    pieces: column::Pieces,
}

/// Where to cut a row group of `rows` rows into about `parts` ranges that threads decode apart from one
/// another: the first row of each range, and `rows`. A page cut in two is decompressed twice, so the
/// cuts are made where the pages of the largest column start, and are fewer when the pages of the
/// others would cost too much.
pub fn cuts(columns: &[&ColumnChunk], rows: usize, parts: usize) -> Vec<usize> {
    let sized: Vec<(&column::Pieces, usize)> = columns.iter().map(|c| (&c.pieces, c.pieces.size())).collect();
    let largest = sized.iter().max_by_key(|(_, size)| *size);
    let starts: Vec<usize> = largest.map(|(c, _)| c.starts().collect()).unwrap_or_default();
    let all = sized
        .iter()
        .fold(0usize, |sum, (_, size)| sum.saturating_add(*size));
    let mut parts = parts;
    while parts > 1 {
        let mut cuts = vec![0usize];
        for k in 1..parts {
            let ideal = (rows as u128 * k as u128 / parts as u128) as usize;
            // the page start nearest to it
            let after = starts.partition_point(|s| *s < ideal);
            let near = [after.checked_sub(1), Some(after)];
            let near = near.into_iter().flatten().filter_map(|at| starts.get(at));
            if let Some(&cut) = near.min_by_key(|s| s.abs_diff(ideal))
                && cuts.last().is_some_and(|last| *last < cut)
                && cut < rows
            {
                cuts.push(cut);
            }
        }
        let twice = |(c, size): &(&column::Pieces, usize)| {
            let starts: Vec<usize> = c.starts().collect();
            let inside = cuts
                .iter()
                .filter(|cut| starts.binary_search(cut).is_err())
                .count();
            size / starts.len().max(1) * inside
        };
        let twice = sized.iter().map(twice).fold(0usize, usize::saturating_add);
        if twice <= all / 8 {
            cuts.push(rows);
            return cuts;
        }
        parts /= 2;
    }
    vec![0, rows]
}

/// Buffers of decompressed pages no longer used, for the next pages (of any thread).
#[derive(Debug, Default)]
struct Pages(Mutex<Vec<Vec<u8>>>);

impl Pages {
    fn take(&self) -> Vec<u8> {
        let pages = self.0.lock().ok();
        pages.and_then(|mut pages| pages.pop()).unwrap_or_default()
    }

    fn give(&self, page: Vec<u8>) {
        if let Ok(mut pages) = self.0.lock() {
            pages.push(page);
        }
    }
}

impl<S: Source> Reader<S> {
    /// Reads and checks the footer: the columns' count against [`Caps::max_columns`], the row
    /// groups' counts. The rows are not capped here but by what is read ([`Reader::read_rows`]). A
    /// file with a nested or repeated column is refused.
    pub fn open(src: S, caps: &Caps) -> Result<Self> {
        Self::open_with(src, caps, None)
    }

    /// [`Reader::open`] for the flat columns `keep` says yes to, given their types: the others, and the
    /// nested and repeated ones, are not read ([`Reader::left`]).
    pub fn open_some(src: S, caps: &Caps, keep: &dyn Fn(ColumnType) -> bool) -> Result<Self> {
        Self::open_with(src, caps, Some(keep))
    }

    fn open_with(mut src: S, caps: &Caps, keep: Option<&dyn Fn(ColumnType) -> bool>) -> Result<Self> {
        let meta = footer(&mut src, caps)?;
        let column::Columns { flat, nested, chunks } = column::columns(&meta)?;
        let (read, left) = match (keep, nested.first()) {
            (None, Some(first)) => return Err(first.refused()),
            (None, None) => (flat, Vec::new()),
            (Some(keep), _) => {
                let (read, left): (Vec<_>, Vec<_>) = flat.into_iter().partition(|(_, l)| keep(l.ty));
                let left = left.into_iter().map(|(chunk, l)| (chunk, l.name));
                let mut left: Vec<_> = left
                    .chain(nested.into_iter().map(|n| (n.chunk, n.name)))
                    .collect();
                left.sort_by_key(|(chunk, _)| *chunk);
                (read, left)
            }
        };
        let (places, leaves): (Vec<usize>, Vec<_>) = read.into_iter().unzip();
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
            if g.columns.len() != chunks {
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
            places,
            left,
            caps: caps.clone(),
            rows,
            groups,
            chunks: Pages::default(),
            pages: Pages::default(),
            marked: None,
            few: Vec::new(),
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

    /// Reads the columns at `places` of [`Reader::columns`] only, in that order.
    pub fn select(&mut self, places: &[usize]) {
        let leaves = places
            .iter()
            .filter_map(|at| self.leaves.get(*at))
            .cloned()
            .collect();
        self.places = places
            .iter()
            .filter_map(|at| self.places.get(*at))
            .copied()
            .collect();
        self.leaves = leaves;
        self.left.clear();
        self.few.clear();
    }

    /// [`Reader::read_piece`] may give the texts of plain pages as they are in them
    /// ([`TextValues::Pages`]), with what `marked` says of their bytes; `several`: in several buffers, a long page being one
    /// of its own, so that what it holds is not copied.
    pub fn mark_texts(&mut self, marked: Marks, several: bool) {
        self.marked = Some((marked, several));
    }

    /// [`Reader::read_piece`] may give the numbers of the columns it says so of, by their places in [`Reader::columns`], in few bytes
    /// ([`ColumnValues::Few`]).
    pub fn keep_few(&mut self, few: Vec<Option<Few>>) {
        self.few = few;
    }

    /// The names of the columns [`Reader::open_some`] leaves unread, in schema order.
    pub fn left(&self) -> Vec<String> {
        self.left.iter().map(|(_, name)| name.clone()).collect()
    }

    /// Every column in schema order: the place in [`Reader::columns`] of one that is read, the name of
    /// one that is not.
    pub fn order(&self) -> Vec<std::result::Result<usize, String>> {
        let read = self.places.iter().enumerate().map(|(i, chunk)| (*chunk, Ok(i)));
        let left = self.left.iter().map(|(chunk, name)| (*chunk, Err(name.clone())));
        let mut all: Vec<_> = read.chain(left).collect();
        all.sort_by_key(|(chunk, _)| *chunk);
        all.into_iter().map(|(_, c)| c).collect()
    }

    /// The name of every column of the file, nested ones too, and the number its writer gave it.
    pub fn numbers(&self) -> Vec<(&str, Option<i32>)> {
        let mut out = Vec::new();
        // the fields still to come of the groups passed: those of the root are the columns
        let mut inside = 0i64;
        for e in self.meta.schema.iter().skip(1) {
            if inside == 0 {
                out.push((e.name.as_str(), e.field_id));
            }
            inside = (inside - 1).max(0);
            inside = inside.saturating_add(i64::from(e.num_children.unwrap_or(0).max(0)));
        }
        out
    }

    /// The rows of each row group.
    pub fn groups(&self) -> &[usize] {
        &self.groups
    }

    /// The values of the first `take` rows of row group `i` (its pages after them are not
    /// decoded), one list per column, `take` at most [`Caps::max_rows`]; text and binary values
    /// are charged to `budget`. The columns' chunks are readable independently, so they are
    /// decoded on the machine's cores, one per column, and their values are handed back in
    /// column order (a small group's on this thread).
    pub fn read_group(&mut self, i: usize, take: usize, budget: &mut Budget) -> Result<Vec<Vec<Value>>> {
        self.read_group_as::<AsValues>(i, take, budget)
    }

    /// [`Reader::read_group`] into typed buffers ([`ColumnValues`], G136): one buffer per column
    /// instead of a [`Value`] per cell, text as a dictionary and codes or offsets and bytes.
    pub fn read_group_typed(
        &mut self,
        i: usize,
        take: usize,
        budget: &mut Budget,
    ) -> Result<Vec<ColumnValues>> {
        self.read_group_as::<AsTyped>(i, take, budget)
    }

    fn read_group_as<D: Decode>(
        &mut self,
        i: usize,
        take: usize,
        budget: &mut Budget,
    ) -> Result<Vec<D::Col>> {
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
        // Each column chunk's bytes, read in column order (the source is read one range at a
        // time); a column's error waits its turn in the order the values come back.
        let mut chunks: Vec<Chunk<'_>> = Vec::with_capacity(self.leaves.len());
        let mut bytes = 0usize;
        for (leaf, place) in self.leaves.iter().zip(&self.places) {
            let named = |e: Error| column::name_error(e, &leaf.name);
            let Some(chunk) = g.columns.get(*place) else {
                chunks.push(Chunk {
                    leaf,
                    data: None,
                    error: Some(malformed("missing column chunk")),
                });
                continue;
            };
            let (start, len) = match column::chunk_range(chunk) {
                Ok(range) => range,
                Err(e) => {
                    chunks.push(Chunk {
                        leaf,
                        data: None,
                        error: Some(named(e)),
                    });
                    continue;
                }
            };
            if len > self.caps.max_chunk_bytes {
                return Err(Error::Limit(format!(
                    "a Parquet column chunk is larger than {} bytes",
                    self.caps.max_chunk_bytes
                )));
            }
            match self.src.read_into(start, len, self.chunks.take()) {
                Ok(data) => {
                    bytes = bytes.saturating_add(len);
                    chunks.push(Chunk {
                        leaf,
                        data: Some((chunk, data)),
                        error: None,
                    });
                }
                Err(_) => chunks.push(Chunk {
                    leaf,
                    data: None,
                    error: Some(named(malformed("a column chunk lies outside the file"))),
                }),
            }
        }
        let count = threads().min(chunks.len());
        let parallel = count > 1 && bytes >= PARALLEL_BYTES;
        let mut out: Vec<Option<Result<D::Col>>> = Vec::with_capacity(chunks.len());
        if parallel {
            // The columns charge one pool holding the budget's remaining total, so together they
            // hold no more text than the serial read would; what is left goes back after.
            let own = || Arc::new(AtomicUsize::new(budget.left));
            let pool = budget.shared.clone().unwrap_or_else(own);
            let with = (&self.caps, &self.pages);
            let work = |c: &Chunk<'_>| {
                let (chunk, data) = c.data.as_ref()?;
                let named = |e: Error| column::name_error(e, &c.leaf.name);
                let mut local = Budget::pooled(with.0.max_value_bytes, Arc::clone(&pool));
                Some(D::decode(data, chunk, c.leaf, (n, take), with, &mut local).map_err(named))
            };
            // each thread takes the next column, the largest first so that they end together
            let mut order: Vec<usize> = (0..chunks.len()).collect();
            let size = |c: &Chunk<'_>| c.data.as_ref().map_or(0, |(_, data)| data.len());
            order.sort_by_key(|i| std::cmp::Reverse(chunks.get(*i).map_or(0, size)));
            let next = AtomicUsize::new(0);
            let columns = || {
                let mut done = Vec::new();
                while let Some(&i) = order.get(next.fetch_add(1, Ordering::Relaxed)) {
                    done.push((i, chunks.get(i).and_then(work)));
                }
                done
            };
            out.resize_with(chunks.len(), || None);
            std::thread::scope(|s| {
                let spawned: Vec<_> = (1..count).map(|_| s.spawn(columns)).collect();
                let mut done = columns();
                done.extend(spawned.into_iter().filter_map(|h| h.join().ok()).flatten());
                for (i, column) in done {
                    if let Some(slot) = out.get_mut(i) {
                        *slot = column;
                    }
                }
            });
            // the columns of a worker that panicked are redone on this thread
            for (c, slot) in chunks.iter().zip(&mut out) {
                if slot.is_none() {
                    *slot = work(c);
                }
            }
            if budget.shared.is_none() {
                budget.left = pool.load(Ordering::Relaxed);
            }
        } else {
            for c in &chunks {
                let Some((chunk, data)) = &c.data else {
                    out.push(None);
                    continue;
                };
                let named = |e: Error| column::name_error(e, &c.leaf.name);
                out.push(Some(
                    D::decode(data, chunk, c.leaf, (n, take), (&self.caps, &self.pages), budget)
                        .map_err(named),
                ));
            }
        }
        // The values in column order, the first error where it was found.
        let mut values = Vec::with_capacity(chunks.len());
        for (c, decoded) in chunks.into_iter().zip(out) {
            if let Some(e) = c.error {
                return Err(e);
            }
            let Some(decoded) = decoded else {
                return Err(malformed("missing column chunk"));
            };
            values.push(decoded?);
            if let Some((_, data)) = c.data {
                self.chunks.give(data);
            }
        }
        Ok(values)
    }

    /// Refuses row group `i` when its rows, or its cells, are over the [`Caps`].
    pub fn check_group(&self, i: usize) -> Result<()> {
        let rows = self.groups.get(i).copied().unwrap_or(0);
        if rows > self.caps.max_rows {
            return Err(Error::Limit(format!("more than {} rows", self.caps.max_rows)));
        }
        if (rows as u64).saturating_mul(self.leaves.len() as u64) > self.caps.max_cells {
            return Err(Error::Limit(format!("more than {} cells", self.caps.max_cells)));
        }
        Ok(())
    }

    /// How many columns are read.
    pub fn width(&self) -> usize {
        self.leaves.len()
    }

    /// The bytes of column `c` of row group `i`, as the file says: once decompressed, or as they are when
    /// that is more.
    pub fn column_size(&self, i: usize, c: usize) -> u64 {
        let group = self.meta.row_groups.get(i);
        let chunk = group
            .zip(self.places.get(c))
            .and_then(|(g, place)| g.columns.get(*place));
        let size = chunk.map_or(0, |c| c.total_uncompressed.max(c.total_compressed));
        u64::try_from(size).unwrap_or(0)
    }

    /// [`Reader::column_size`] of all the columns read.
    pub fn group_size(&self, i: usize) -> u64 {
        let sizes = (0..self.width()).map(|c| self.column_size(i, c));
        sizes.fold(0, u64::saturating_add)
    }

    /// Reads column `c` of row group `i` from `src`, a source of the same bytes: its pages are found and
    /// its dictionary decoded, for [`Reader::read_piece`] to decode its rows on any thread.
    pub fn open_column(
        &self,
        src: &mut impl Source,
        i: usize,
        c: usize,
        budget: &mut Budget,
    ) -> Result<ColumnChunk> {
        let of = self.leaves.get(c).zip(self.places.get(c));
        let (leaf, place) = of.ok_or_else(|| malformed("no such column"))?;
        let group = self.meta.row_groups.get(i);
        let mut open = || {
            let chunk = group.and_then(|g| g.columns.get(*place));
            let chunk = chunk.ok_or_else(|| malformed("missing column chunk"))?;
            let (start, len) = column::chunk_range(chunk)?;
            if len > self.caps.max_chunk_bytes {
                return Err(Error::Limit(format!(
                    "a Parquet column chunk is larger than {} bytes",
                    self.caps.max_chunk_bytes
                )));
            }
            let place = column::Place { start, len };
            let rows = self.groups.get(i).copied().unwrap_or(0);
            let with = (&self.caps, (&self.chunks, &self.pages));
            column::Pieces::new(src, place, (chunk, leaf), rows, with, budget)
        };
        let pieces = open().map_err(|e| column::name_error(e, &leaf.name))?;
        Ok(ColumnChunk { column: c, pieces })
    }

    /// The values of the rows `rows` of a column, from the source it was opened from; `coded`: a column of numbers or dates that its pages
    /// give by a small dictionary is left as its entries and codes ([`ColumnValues::Coded`]).
    pub fn read_piece(
        &self,
        src: &mut impl Source,
        chunk: &ColumnChunk,
        rows: std::ops::Range<usize>,
        coded: bool,
        budget: &mut Budget,
    ) -> Result<ColumnValues> {
        let leaf = self.leaves.get(chunk.column);
        let leaf = leaf.ok_or_else(|| malformed("no such column"))?;
        let with = (&self.caps, (&self.chunks, &self.pages));
        let few = self.few.get(chunk.column).copied().flatten();
        let values = chunk
            .pieces
            .read(src, leaf, rows, with, budget, (coded, self.marked, few));
        values.map_err(|e| column::name_error(e, &leaf.name))
    }

    /// Takes back the memory of a column no longer read, for the next ones'.
    pub fn close_column(&self, chunk: ColumnChunk) {
        if let Some(data) = chunk.pieces.into_data() {
            self.chunks.give(data);
        }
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

/// How a row group's columns are decoded ([`Reader::read_group`], [`Reader::read_group_typed`]).
trait Decode {
    type Col: Send;
    fn decode(
        data: &[u8],
        chunk: &meta::ChunkMeta,
        leaf: &column::Leaf,
        rows: (usize, usize),
        with: (&Caps, &Pages),
        budget: &mut Budget,
    ) -> Result<Self::Col>;
}

struct AsValues;

impl Decode for AsValues {
    type Col = Vec<Value>;

    /// One column chunk's values: `take` of its `n` rows, reserved up front; text and binary
    /// values are charged to `budget`.
    fn decode(
        data: &[u8],
        chunk: &meta::ChunkMeta,
        leaf: &column::Leaf,
        (n, take): (usize, usize),
        with: (&Caps, &Pages),
        budget: &mut Budget,
    ) -> Result<Vec<Value>> {
        let mut values = Vec::new();
        values
            .try_reserve_exact(take)
            .map_err(|_| Error::Limit(format!("cannot hold {take} Parquet values")))?;
        column::read_chunk(data, chunk, leaf, (n, take), with, budget, &mut values)?;
        Ok(values)
    }
}

struct AsTyped;

impl Decode for AsTyped {
    type Col = ColumnValues;

    fn decode(
        data: &[u8],
        chunk: &meta::ChunkMeta,
        leaf: &column::Leaf,
        (n, take): (usize, usize),
        with: (&Caps, &Pages),
        budget: &mut Budget,
    ) -> Result<ColumnValues> {
        column::read_chunk_typed(data, chunk, leaf, (n, take), with, budget)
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
    let _ = metadata::read(&mut &data[..], &caps);
    let _ = nested::read(data, &caps, &|_| true);
}
