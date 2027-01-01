//! bicraft's own data snapshot: the rows a refresh loaded, in a file next to a PBIP project
//! (`<Name>.SemanticModel/.pbi/bicraft-data.bin`), read back by the engine's DAX evaluator.
//!
//! The format belongs to bicraft and is not an Analysis Services backup: Power BI Desktop never
//! reads it, and bicraft never writes `.pbi/cache.abf`. Layout (all integers little-endian):
//!
//! | Bytes | Content |
//! |---|---|
//! | 16 | magic `BICRAFT-DATA` + four NUL bytes |
//! | 4 | format version (2) |
//! | 8 | length of the directory |
//! | n | the directory, raw DEFLATE (RFC 1951) |
//! | … | the pieces of every column, one after the other, raw DEFLATE each |
//!
//! The directory: `refreshed_at` and `producer` (strings), a count and that many `(key, value)`
//! string notes, the rows of a piece (`u32`), a table count, then per table: name, fingerprint (`u64`, [`fingerprint`]),
//! origin, row count (`u64`), column count (`u32`), and per column its name, data type (`u8`)
//! and, for each of its pieces, its bytes in the file and once decompressed (`u64` each). Strings are a `u32` byte
//! length and UTF-8. The rows of a piece are in `pieces.rs`. See
//! `docs/formats/data-sources.md`, *BIcraft data snapshot*.
//!
//! Version 1, read still, had one compressed body: the same directory without pieces, each column followed by one tagged
//! value per row (0 blank, 1 `i64`, 2 double, 3 fixed decimal ×10 000, 4 date (double), 5 boolean, 6 text).
//!
//! The pieces are made and read several at once, and a column's rows are never one value for each cell: they are
//! coded, or wait in a temporary file as the bytes the file has ([`StoredColumn::set_aside`]). The rows of a table
//! nobody wants are passed over.

mod pieces;

use std::io::{self, Read, Seek, SeekFrom, Write};
use std::sync::Arc;

use bicraft_env::aside::{FileBytes, Growing, SetAside};
use bicraft_vertipaq::{CellRef, CodedColumn, GrowingColumn, Rows, TextRows};

use self::pieces::Piece;
use crate::{ColumnData, DataType, Error, Limits, TableData, value};

const MAGIC: &[u8; 16] = b"BICRAFT-DATA\0\0\0\0";
const VERSION: u32 = 2;
/// The version whose body is one piece.
const WHOLE: u32 = 1;

/// Rows of a piece.
const PIECE: usize = if cfg!(test) { 7 } else { 1 << 16 };

/// Bytes of the body of version 1 taken from the file at once.
const BLOCK: usize = if cfg!(test) { 50 } else { 256 << 10 };

/// A column of a refreshed table.
#[derive(Debug, Clone)]
pub struct StoredColumn {
    pub name: String,
    pub data_type: DataType,
    held: Held,
}

/// Where the rows of a [`StoredColumn`] are.
#[derive(Debug, Clone)]
enum Held {
    Coded(Arc<CodedColumn>),
    /// So many rows as the file has them, [`PIECE`] of them in each piece but the last.
    Aside(usize, Arc<Vec<Pieces>>),
    /// So many rows that were left in the file ([`read_some`]).
    Left(usize),
}

/// Some pieces of a column one after the other, each told by its bytes there and once decompressed.
#[derive(Debug)]
struct Pieces {
    bytes: FileBytes,
    sizes: Vec<(u64, u64)>,
}

impl Pieces {
    fn held(all: &[Pieces]) -> usize {
        all.iter().fold(0, |n, p| n.saturating_add(p.bytes.held()))
    }
}

impl StoredColumn {
    pub fn new(name: String, data_type: DataType, rows: CodedColumn) -> StoredColumn {
        StoredColumn {
            name,
            data_type,
            held: Held::Coded(Arc::new(rows)),
        }
    }

    /// How many rows it has.
    pub fn len(&self) -> usize {
        match &self.held {
            Held::Coded(c) => c.len(),
            Held::Aside(rows, _) | Held::Left(rows) => *rows,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The rows, read back when they were set aside.
    pub fn rows(&self) -> Result<Arc<CodedColumn>, Error> {
        match &self.held {
            Held::Coded(c) => Ok(Arc::clone(c)),
            Held::Aside(rows, pieces) => {
                let mut column = GrowingColumn::default();
                let mut left = *rows;
                for some in pieces.iter() {
                    let bytes = some.bytes.read().map_err(|e| bad(&e.to_string()))?;
                    add_pieces(&bytes, &some.sizes, (&mut left, PIECE), usize::MAX, &mut column)?;
                }
                column.finish(&on_pool).map(Arc::new).map_err(refused)
            }
            Held::Left(_) => Err(left_there(&self.name)),
        }
    }

    /// Bytes of memory the rows take, about.
    pub fn heap_bytes(&self) -> usize {
        match &self.held {
            Held::Coded(c) => c.heap_bytes(),
            Held::Aside(_, pieces) => Pieces::held(pieces),
            Held::Left(_) => 0,
        }
    }

    /// Puts the rows in `aside`, as the bytes the file has. They stay as they are when the disk does not take them, and
    /// when they take less than a byte each: reading them back would save next to nothing.
    pub fn set_aside(&mut self, aside: &SetAside) -> Result<(), Error> {
        let Held::Coded(rows) = &self.held else {
            return Ok(());
        };
        let held = rows.heap_bytes();
        if held < rows.len().max(LEAST_ASIDE) {
            return Ok(());
        }
        let mut pieces = Vec::with_capacity(rows.len().div_ceil(PIECE));
        let mut works = true;
        each_piece(rows, &mut |some| {
            works = works && aside.works();
            let sizes = some.iter().map(Piece::sizes).collect();
            let bytes: Vec<u8> = some.into_iter().flat_map(|p| p.bytes).collect();
            pieces.push(Pieces {
                bytes: aside.keep(bytes),
                sizes,
            });
            Ok(works)
        })
        .map_err(|e| match e {
            WriteError::Rows(e) => e,
            e => bad(&e.to_string()),
        })?;
        let left = Pieces::held(&pieces);
        // (in tests the pieces are too small for the file)
        if aside.works() && works && (left < held || cfg!(test)) {
            self.held = Held::Aside(rows.len(), Arc::new(pieces));
        }
        Ok(())
    }

    /// Writes the pieces to `out`; gives the bytes of each, there and once decompressed.
    fn write(&self, out: &mut Growing) -> Result<Vec<(u64, u64)>, WriteError> {
        let mut sizes = Vec::with_capacity(self.len().div_ceil(PIECE));
        match &self.held {
            Held::Coded(rows) => each_piece(rows, &mut |some| {
                // (a column of many rows takes seconds)
                bicraft_env::deadline::check()?;
                for p in some {
                    sizes.push(p.sizes());
                    out.put(&p.bytes)?;
                }
                Ok(true)
            })?,
            Held::Aside(_, pieces) => {
                for p in pieces.iter() {
                    bicraft_env::deadline::check()?;
                    sizes.extend_from_slice(&p.sizes);
                    out.put(&p.bytes.read()?)?;
                }
            }
            Held::Left(_) => return Err(left_there(&self.name).into()),
        }
        Ok(sizes)
    }
}

/// Gives `to` the pieces of `rows`, some of them at a time, made by as many threads: what these made does not pile up.
/// `false` ends it.
fn each_piece(
    rows: &CodedColumn,
    to: &mut dyn FnMut(Vec<Piece>) -> io::Result<bool>,
) -> Result<(), WriteError> {
    let count = rows.len().div_ceil(PIECE);
    for first in (0..count).step_by(TOGETHER) {
        let made = bicraft_scan::pool::map(TOGETHER.min(count.saturating_sub(first)), |i| {
            pieces::pack(rows, first.saturating_add(i).saturating_mul(PIECE), PIECE)
        });
        let made = made.ok_or_else(|| bad("the rows could not be compressed"))?;
        if !to(made.into_iter().collect::<Result<_, _>>()?)? {
            break;
        }
    }
    Ok(())
}

/// Appends to `column` the rows of the pieces that `bytes` are, of these `sizes` there and once decompressed, every one of
/// `of` rows but the last, `left` being those still to come.
fn add_pieces(
    bytes: &[u8],
    sizes: &[(u64, u64)],
    (left, of): (&mut usize, usize),
    cell: usize,
    column: &mut GrowingColumn,
) -> Result<(), Error> {
    let before = *left;
    let rows = |i: usize| before.saturating_sub(i.saturating_mul(of)).min(of);
    let mut some = Vec::with_capacity(sizes.len());
    let mut rest = bytes;
    for (there, raw) in sizes {
        let there = usize::try_from(*there).map_err(|_| bad("truncated"))?;
        let (piece, after) = rest.split_at_checked(there).ok_or_else(|| bad("truncated"))?;
        some.push((piece, *raw));
        rest = after;
    }
    let made = bicraft_scan::pool::map(some.len(), |i| {
        let (bytes, raw) = some.get(i).copied().unwrap_or_default();
        pieces::unpack(bytes, raw, rows(i), cell)
    });
    for piece in made.ok_or_else(|| bad("the rows could not be read"))? {
        piece?.append_to(column)?;
    }
    *left = before.saturating_sub(some.len().saturating_mul(of));
    Ok(())
}

/// The smallest column worth a place in a temporary file.
const LEAST_ASIDE: usize = if cfg!(test) { 1 } else { 1 << 20 };

/// The most rows a file may say a piece has: as many threads hold one each.
const MAX_PIECE: usize = 1 << 20;

/// Pieces of a column made, or read, side by side.
const TOGETHER: usize = 16;

/// Runs tasks on the scan pool.
fn on_pool(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    bicraft_scan::pool::run(n, task)
}

fn refused(e: bicraft_vertipaq::Error) -> Error {
    Error::LimitExceeded(e.to_string())
}

/// Why the file of a snapshot was not written.
#[derive(Debug, thiserror::Error)]
pub enum WriteError {
    /// The disk refused it, or did not give back what was set aside.
    #[error(transparent)]
    Io(#[from] io::Error),
    /// Its rows cannot be in one.
    #[error(transparent)]
    Rows(#[from] Error),
    /// The caller did not want it any more.
    #[error("stopped")]
    Stopped,
}

fn left_there(column: &str) -> Error {
    bad(&format!("the rows of column `{column}` were not read"))
}

/// One refreshed table.
#[derive(Debug, Clone)]
pub struct StoredTable {
    pub name: String,
    /// What the rows were loaded from ([`fingerprint`] of the partition and what it reads):
    /// a table whose definition changed since is stale.
    pub fingerprint: u64,
    /// `m` (a Power Query partition), `dax` (a calculated table) or `columns` (calculated
    /// columns added to an imported table, which is then also stored).
    pub origin: String,
    /// All of as many rows, each of its own name ([`checked`]).
    pub columns: Vec<StoredColumn>,
}

impl StoredTable {
    /// Its rows; none without a column.
    pub fn row_count(&self) -> usize {
        self.columns.first().map_or(0, StoredColumn::len)
    }

    /// The column of that very name.
    pub fn column(&self, name: &str) -> Option<&StoredColumn> {
        self.columns.iter().find(|c| c.name == name)
    }
}

/// `columns` as those of one table: what [`TableData::new`] asks of cells, asked of coded rows.
pub fn checked(columns: Vec<StoredColumn>) -> Result<Vec<StoredColumn>, Error> {
    let of = |c: &StoredColumn| ColumnData {
        name: c.name.clone(),
        data_type: c.data_type,
        values: Vec::new(),
    };
    TableData::new(columns.iter().map(of).collect())?;
    let rows = columns.first().map_or(0, StoredColumn::len);
    for c in &columns {
        if c.len() != rows {
            return Err(Error::InvalidTable(format!(
                "column `{}` has {} values, expected {rows}",
                c.name,
                c.len()
            )));
        }
        let Held::Coded(held) = &c.held else { continue };
        let misfit = (0u32..).zip(held.values()).find(|(_, v)| !fits(*v, c.data_type));
        if let Some((code, v)) = misfit {
            return Err(Error::Value {
                row: held.first_row(code).unwrap_or(0).saturating_add(1),
                column: c.name.clone(),
                message: value::misfit(&v.into(), c.data_type),
            });
        }
    }
    Ok(columns)
}

/// [`value::fits`] of a value where it is.
fn fits(v: CellRef<'_>, t: DataType) -> bool {
    match v {
        // (not copied to be told a text)
        CellRef::Text(_) => value::fits(&crate::CellValue::Text(String::new()), t),
        v => value::fits(&v.into(), t),
    }
}

impl TryFrom<TableData> for Vec<StoredColumn> {
    type Error = Error;

    fn try_from(data: TableData) -> Result<Self, Error> {
        let coded = |c: ColumnData| {
            let rows = CodedColumn::from_values(c.values).map_err(refused)?;
            Ok(StoredColumn::new(c.name, c.data_type, rows))
        };
        data.into_columns().into_iter().map(coded).collect()
    }
}

/// A refresh's tables.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    /// ISO 8601 UTC time the refresh started (`2026-10-23T08:15:00Z`).
    pub refreshed_at: String,
    /// The program that wrote it (`bicraft 0.1.0`).
    pub producer: String,
    /// Free `(key, value)` notes (connector, host); never a credential.
    pub notes: Vec<(String, String)>,
    pub tables: Vec<StoredTable>,
}

impl Snapshot {
    /// A table by name (exact, then case-insensitive).
    pub fn table(&self, name: &str) -> Option<&StoredTable> {
        self.tables
            .iter()
            .find(|t| t.name == name)
            .or_else(|| self.tables.iter().find(|t| t.name.eq_ignore_ascii_case(name)))
    }
}

/// A stable 64-bit FNV-1a hash of `parts` (each length-prefixed), for [`StoredTable::fingerprint`].
pub fn fingerprint(parts: &[&str]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut eat = |bytes: &[u8]| {
        for b in bytes {
            h ^= u64::from(*b);
            h = h.wrapping_mul(0x0100_0000_01b3);
        }
    };
    for p in parts {
        eat(&(p.len() as u64).to_le_bytes());
        eat(p.as_bytes());
    }
    h
}

fn type_code(t: DataType) -> u8 {
    match t {
        DataType::Unknown => 0,
        DataType::String => 1,
        DataType::Int64 => 2,
        DataType::Double => 3,
        DataType::Decimal => 4,
        DataType::DateTime => 5,
        DataType::Boolean => 6,
        DataType::Binary => 7,
        DataType::Variant => 8,
    }
}

fn type_of(code: u8) -> Option<DataType> {
    Some(match code {
        0 => DataType::Unknown,
        1 => DataType::String,
        2 => DataType::Int64,
        3 => DataType::Double,
        4 => DataType::Decimal,
        5 => DataType::DateTime,
        6 => DataType::Boolean,
        7 => DataType::Binary,
        8 => DataType::Variant,
        _ => return None,
    })
}

fn put_str(out: &mut Vec<u8>, s: &str) -> Result<(), Error> {
    let n = u32::try_from(s.len()).map_err(|_| Error::LimitExceeded("a text over 4 GiB".into()))?;
    out.extend_from_slice(&n.to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    Ok(())
}

/// The tagged cells of the values of `rows` that `codes` name.
fn put_cells(out: &mut Vec<u8>, rows: &CodedColumn, codes: &[u32]) -> Result<(), Error> {
    out.reserve(codes.len().saturating_mul(9));
    let number = |tag: u8, bits: [u8; 8]| {
        let mut cell = [tag; 9];
        if let Some((_, to)) = cell.split_first_mut() {
            to.copy_from_slice(&bits);
        }
        cell
    };
    for code in codes {
        match rows.value(*code).unwrap_or(CellRef::Null) {
            CellRef::Null => out.push(0),
            CellRef::Int(n) => out.extend_from_slice(&number(1, n.to_le_bytes())),
            CellRef::Real(x) => out.extend_from_slice(&number(2, x.to_bits().to_le_bytes())),
            CellRef::Decimal(n) => out.extend_from_slice(&number(3, n.to_le_bytes())),
            CellRef::DateTime(x) => out.extend_from_slice(&number(4, x.to_bits().to_le_bytes())),
            CellRef::Bool(b) => out.extend_from_slice(&[5, u8::from(b)]),
            CellRef::Text(s) => {
                out.push(6);
                put_str(out, s)?;
            }
        }
    }
    Ok(())
}

/// The file of a snapshot, made and not written yet.
#[derive(Debug)]
pub struct Packed {
    head: Vec<u8>,
    body: FileBytes,
}

impl Packed {
    /// Its bytes.
    pub fn len(&self) -> u64 {
        (self.head.len() as u64).saturating_add(self.body.len() as u64)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn write_to(&self, out: &mut impl Write) -> io::Result<()> {
        const SOME: usize = 8 << 20;
        out.write_all(&self.head)?;
        for from in (0..self.body.len()).step_by(SOME) {
            let to = from.saturating_add(SOME).min(self.body.len());
            bicraft_env::deadline::check()?;
            out.write_all(&self.body.read_range(from..to)?)?;
        }
        Ok(())
    }
}

/// Makes the file of `snap`, its body where `body` puts it. `goes_on` is asked before each column: `false` stops it
/// with [`WriteError::Stopped`]. Rows of more than `most` bytes once decompressed, which would not be read again, are refused.
pub fn pack(
    snap: &Snapshot,
    body: Growing,
    most: usize,
    goes_on: &dyn Fn() -> bool,
) -> Result<Packed, WriteError> {
    let mut body = body;
    let mut taken = 0u64;
    let mut some = Vec::new();
    put_str(&mut some, &snap.refreshed_at)?;
    put_str(&mut some, &snap.producer)?;
    some.extend_from_slice(&(snap.notes.len() as u32).to_le_bytes());
    for (k, v) in &snap.notes {
        put_str(&mut some, k)?;
        put_str(&mut some, v)?;
    }
    some.extend_from_slice(&(PIECE as u32).to_le_bytes());
    some.extend_from_slice(&(snap.tables.len() as u32).to_le_bytes());
    for t in &snap.tables {
        put_str(&mut some, &t.name)?;
        some.extend_from_slice(&t.fingerprint.to_le_bytes());
        put_str(&mut some, &t.origin)?;
        some.extend_from_slice(&(t.row_count() as u64).to_le_bytes());
        some.extend_from_slice(&(t.columns.len() as u32).to_le_bytes());
        for c in &t.columns {
            if !goes_on() {
                return Err(WriteError::Stopped);
            }
            put_str(&mut some, &c.name)?;
            some.push(type_code(c.data_type));
            for (there, raw) in c.write(&mut body)? {
                some.extend_from_slice(&there.to_le_bytes());
                some.extend_from_slice(&raw.to_le_bytes());
                taken = taken.saturating_add(raw);
            }
            if taken > most as u64 {
                let what = format!("the rows take more than {} GiB", most >> 30);
                return Err(Error::LimitExceeded(what).into());
            }
        }
    }
    let directory = miniz_oxide::deflate::compress_to_vec(&some, 6);
    let mut head = MAGIC.to_vec();
    head.extend_from_slice(&VERSION.to_le_bytes());
    head.extend_from_slice(&(directory.len() as u64).to_le_bytes());
    head.extend_from_slice(&directory);
    Ok(Packed {
        head,
        body: body.finish()?,
    })
}

/// The file bytes of `snap`.
pub fn write_snapshot(snap: &Snapshot) -> Result<Vec<u8>, Error> {
    let other = |e: io::Error| bad(&e.to_string());
    let packed = pack(snap, Growing::in_memory(), usize::MAX, &|| true).map_err(|e| match e {
        WriteError::Rows(e) => e,
        WriteError::Io(e) => other(e),
        WriteError::Stopped => bad("stopped"),
    })?;
    let mut out = Vec::new();
    packed.write_to(&mut out).map_err(other)?;
    Ok(out)
}

/// Whether `bytes` start like a snapshot file.
pub fn is_snapshot(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC)
}

/// What a snapshot file says before its tables.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Head {
    pub refreshed_at: String,
    pub producer: String,
    pub notes: Vec<(String, String)>,
}

/// The most of a file's body [`read_head`] inflates.
const MAX_HEAD: usize = 64 << 20;

/// The head of the snapshot file `r`, without reading its rows; `None` when it is not one, is
/// damaged there, or its notes are longer than [`MAX_HEAD`].
pub fn read_head(mut r: impl Read) -> Option<Head> {
    use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit};
    let mut start = [0u8; 28];
    r.read_exact(&mut start).ok()?;
    let mut h = Reader::of(&start);
    if h.take(MAGIC.len()).ok()? != MAGIC || ![VERSION, WHOLE].contains(&h.u32().ok()?) {
        return None;
    }
    // (the directory, or the body of version 1, which starts alike)
    let mut r = r.take(h.u64().ok()?);
    let mut packed = Vec::new();
    let mut limit = 64usize << 10;
    while limit <= MAX_HEAD {
        // enough for `limit` bytes of body, even stored without compression
        let want = limit.saturating_mul(2).saturating_sub(packed.len());
        (&mut r).take(want as u64).read_to_end(&mut packed).ok()?;
        let (body, whole) = match decompress_to_vec_with_limit(&packed, limit) {
            Ok(b) => (b, true),
            Err(e) if e.status == TINFLStatus::HasMoreOutput => (e.output, false),
            Err(_) => return None,
        };
        match head_of(&mut Reader::of(&body), MAX_HEAD) {
            Ok(head) => return Some(head),
            Err(_) if whole => return None,
            Err(_) => limit = limit.saturating_mul(4),
        }
    }
    None
}

/// The refresh time, the producer and the notes a body starts with.
fn head_of(r: &mut Reader<'_>, cell: usize) -> Result<Head, Error> {
    let refreshed_at = r.string(cell)?;
    let producer = r.string(cell)?;
    let notes_n = r.u32()? as usize;
    if notes_n > 4096 {
        return Err(bad("too many notes"));
    }
    let mut notes = Vec::with_capacity(notes_n);
    for _ in 0..notes_n {
        notes.push((r.string(cell)?, r.string(cell)?));
    }
    Ok(Head {
        refreshed_at,
        producer,
        notes,
    })
}

fn bad(what: &str) -> Error {
    Error::InvalidTable(format!("bicraft data file: {what}"))
}

/// Bytes read one after the other, from memory or as a file is decompressed.
struct Reader<'a> {
    held: std::borrow::Cow<'a, [u8]>,
    at: usize,
    more: Option<Inflating<'a>>,
}

/// The rest of a body, compressed.
struct Inflating<'a> {
    from: &'a mut dyn Read,
    /// Compressed bytes not read from the file yet, those read, and where they are used from.
    left: u64,
    packed: Vec<u8>,
    at: usize,
    state: Box<miniz_oxide::inflate::stream::InflateState>,
    /// Bytes the body may still have, of the `most` it may.
    room: usize,
    most: usize,
    done: bool,
}

impl Inflating<'_> {
    /// Adds the next bytes of the body to `out`; none once it is done.
    fn read(&mut self, out: &mut Vec<u8>) -> Result<(), Error> {
        use miniz_oxide::{MZError, MZFlush, MZStatus, inflate::stream::inflate};
        if self.at >= self.packed.len() && self.left > 0 {
            let n = usize::try_from(self.left).unwrap_or(BLOCK).min(BLOCK);
            self.packed.resize(n, 0);
            self.at = 0;
            self.from
                .read_exact(&mut self.packed)
                .map_err(|e| match e.kind() {
                    io::ErrorKind::UnexpectedEof => bad("truncated"),
                    _ => bad(&e.to_string()),
                })?;
            self.left = self.left.saturating_sub(n as u64);
        }
        let held = out.len();
        out.resize(held.saturating_add(BLOCK), 0);
        let input = self.packed.get(self.at..).unwrap_or_default();
        let to = out.get_mut(held..).unwrap_or_default();
        let r = inflate(&mut self.state, input, to, MZFlush::None);
        self.at = self.at.saturating_add(r.bytes_consumed);
        out.truncate(held.saturating_add(r.bytes_written));
        let corrupt = || {
            let most = self.most;
            Error::LimitExceeded(format!("bicraft data file: body over {most} bytes or corrupt"))
        };
        self.room = self.room.checked_sub(r.bytes_written).ok_or_else(corrupt)?;
        match r.status {
            Ok(MZStatus::StreamEnd) => self.done = true,
            Ok(_) | Err(MZError::Buf) if r.bytes_consumed > 0 || r.bytes_written > 0 => {}
            _ => return Err(corrupt()),
        }
        Ok(())
    }
}

impl<'a> Reader<'a> {
    fn of(bytes: &'a [u8]) -> Self {
        Reader {
            held: bytes.into(),
            at: 0,
            more: None,
        }
    }

    /// The body of a file, `packed` bytes of `from`, of at most `most` bytes once decompressed.
    fn inflating(from: &'a mut dyn Read, packed: u64, most: usize) -> Self {
        let raw = miniz_oxide::DataFormat::Raw;
        Reader {
            held: Vec::new().into(),
            at: 0,
            more: Some(Inflating {
                from,
                left: packed,
                packed: Vec::new(),
                at: 0,
                state: miniz_oxide::inflate::stream::InflateState::new_boxed(raw),
                room: most,
                most,
                done: false,
            }),
        }
    }

    /// Has the next `n` bytes held, or all that are left.
    fn fill(&mut self, n: usize) -> Result<(), Error> {
        while let Some(more) = self.more.as_mut().filter(|m| !m.done)
            && self.held.len().saturating_sub(self.at) < n
        {
            let held = self.held.to_mut();
            if self.at > 0 {
                held.drain(..self.at);
                self.at = 0;
            }
            more.read(held)?;
        }
        Ok(())
    }

    #[inline]
    fn take(&mut self, n: usize) -> Result<&[u8], Error> {
        if self.held.len().saturating_sub(self.at) < n {
            self.fill(n)?;
        }
        let end = self.at.checked_add(n).ok_or_else(|| bad("truncated"))?;
        let s = self.held.get(self.at..end).ok_or_else(|| bad("truncated"))?;
        self.at = end;
        Ok(s)
    }

    #[inline]
    fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        self.take(N)?
            .first_chunk()
            .copied()
            .ok_or_else(|| bad("truncated"))
    }

    fn u8(&mut self) -> Result<u8, Error> {
        self.array().map(|[b]| b)
    }

    fn u32(&mut self) -> Result<u32, Error> {
        self.array().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Result<u64, Error> {
        self.array().map(u64::from_le_bytes)
    }

    /// The bytes of a text, of at most `max`.
    fn text(&mut self, max: usize) -> Result<&[u8], Error> {
        let n = self.u32()? as usize;
        if n > max {
            return Err(Error::LimitExceeded(format!(
                "bicraft data file: a text of {n} bytes"
            )));
        }
        self.take(n)
    }

    fn string(&mut self, max: usize) -> Result<String, Error> {
        let s = self.text(max)?;
        String::from_utf8(s.to_vec()).map_err(|_| bad("text is not UTF-8"))
    }

    /// Whether nothing is left.
    fn ended(&mut self) -> Result<bool, Error> {
        self.fill(1)?;
        Ok(self.at >= self.held.len())
    }
}

/// Goes past the bytes of `rows` cells.
fn skip_cells(r: &mut Reader<'_>, rows: usize, cell: usize) -> Result<(), Error> {
    for _ in 0..rows {
        match r.u8()? {
            0 => {}
            1..=4 => {
                r.take(8)?;
            }
            5 => {
                r.take(1)?;
            }
            6 => {
                r.text(cell)?;
            }
            _ => return Err(bad("value tag")),
        }
    }
    Ok(())
}

/// Consecutive cells of one kind and blanks, or of no kind yet.
#[derive(Default)]
struct Run {
    tag: u8,
    numbers: Vec<u64>,
    blank: Vec<bool>,
    texts: TextRows,
}

impl Run {
    /// The cells, as a column takes them.
    fn append(&mut self, column: &mut GrowingColumn) -> Result<(), Error> {
        let Run {
            tag,
            numbers,
            mut blank,
            texts,
        } = std::mem::take(self);
        if !blank.iter().any(|b| *b) {
            blank = Vec::new();
        }
        let whole = |n: Vec<u64>| n.into_iter().map(|n| n as i64).collect();
        let real = |n: Vec<u64>| n.into_iter().map(f64::from_bits).collect();
        let rows = match tag {
            2 => Rows::Real(real(numbers), blank),
            3 => Rows::Decimal(whole(numbers), blank),
            4 => Rows::DateTime(real(numbers), blank),
            5 => {
                let cell = |(at, n): (usize, u64)| match blank.get(at) {
                    Some(true) => crate::CellValue::Null,
                    _ => crate::CellValue::Bool(n != 0),
                };
                let cells = numbers.into_iter().enumerate().map(cell);
                return column
                    .append_with(&on_pool, |c| c.extend(cells))
                    .and_then(|r| r)
                    .map_err(refused);
            }
            6 => Rows::Texts(texts),
            // (blanks alone too)
            _ => Rows::Int(whole(numbers), blank),
        };
        column.append(rows, &on_pool).map_err(refused)
    }
}

/// Appends the next `rows` cells to `column`, their texts of at most `cell` bytes.
fn read_cells(r: &mut Reader<'_>, rows: usize, cell: usize, column: &mut GrowingColumn) -> Result<(), Error> {
    let mut left = rows;
    while left > 0 {
        let piece = left.min(PIECE);
        let mut run = Run::default();
        for _ in 0..piece {
            let tag = r.u8()?;
            if tag != run.tag && tag != 0 {
                if run.tag != 0 {
                    run.append(column)?;
                } else if tag == 6 {
                    // the blanks met so far
                    run.blank.iter().for_each(|_| run.texts.push_blank());
                    (run.numbers, run.blank) = Default::default();
                }
                run.tag = tag;
            }
            match tag {
                0 if run.tag == 6 => run.texts.push_blank(),
                0 => {
                    run.numbers.push(0);
                    run.blank.push(true);
                }
                1..=4 => {
                    run.numbers.push(r.u64()?);
                    run.blank.push(false);
                }
                5 => {
                    run.numbers.push(u64::from(r.u8()?));
                    run.blank.push(false);
                }
                6 => {
                    let t = std::str::from_utf8(r.text(cell)?).map_err(|_| bad("text is not UTF-8"))?;
                    if !run.texts.push(t) {
                        run.append(column)?;
                        run.tag = 6;
                        if !run.texts.push(t) {
                            return Err(Error::LimitExceeded("a text over 4 GiB".into()));
                        }
                    }
                }
                _ => return Err(bad("value tag")),
            }
        }
        run.append(column)?;
        left = left.saturating_sub(piece);
    }
    Ok(())
}

/// Reads a snapshot file, within `limits` (`max_bytes` caps the file and its body, `max_rows`
/// the rows of a table, `max_columns` its columns, `max_cell_bytes` a text).
pub fn read_snapshot(bytes: &[u8], limits: &Limits) -> Result<Snapshot, Error> {
    limits.check_bytes(bytes.len(), "bicraft data file")?;
    read_some(io::Cursor::new(bytes), limits, &|_| true, &mut |_| Ok(()))
}

/// [`read_snapshot`] of the file that `from` starts, a piece at a time, with the rows of the tables whose names are
/// `wanted`: those of the others are left there, their columns and their number told. `read` gets each table
/// wanted once its rows are there, before the next one's are read.
pub fn read_some(
    mut from: impl Read + Seek,
    limits: &Limits,
    wanted: &dyn Fn(&str) -> bool,
    read: &mut dyn FnMut(&mut StoredTable) -> Result<(), Error>,
) -> Result<Snapshot, Error> {
    let mut start = [0u8; 28];
    let short = |e: io::Error| match e.kind() {
        io::ErrorKind::UnexpectedEof => bad("truncated"),
        _ => bad(&e.to_string()),
    };
    from.read_exact(&mut start).map_err(short)?;
    let mut head = Reader::of(&start);
    if head.take(MAGIC.len())? != MAGIC {
        return Err(bad("not a bicraft data file (refresh again)"));
    }
    let version = head.u32()?;
    if version == VERSION {
        return read_pieces(from, head.u64()?, limits, wanted, read);
    }
    if version != WHOLE {
        return Err(bad(&format!(
            "format version {version} (this bicraft reads versions {WHOLE} and {VERSION}): refresh again"
        )));
    }
    let mut r = Reader::inflating(&mut from, head.u64()?, limits.max_bytes);
    let cell = limits.max_cell_bytes;
    let Head {
        refreshed_at,
        producer,
        notes,
    } = head_of(&mut r, cell)?;
    let tables_n = r.u32()? as usize;
    if tables_n > 100_000 {
        return Err(bad("too many tables"));
    }
    let mut tables = Vec::with_capacity(tables_n.min(1024));
    for _ in 0..tables_n {
        let name = r.string(cell)?;
        let fingerprint = r.u64()?;
        let origin = r.string(cell)?;
        let rows = usize::try_from(r.u64()?).map_err(|_| bad("row count"))?;
        limits.check_rows(rows).map_err(|_| {
            Error::LimitExceeded(format!("bicraft data file: table '{name}' has {rows} rows"))
        })?;
        let cols_n = r.u32()? as usize;
        limits.check_columns(cols_n)?;
        let wanted = wanted(&name);
        let mut columns = Vec::new();
        for _ in 0..cols_n {
            let cname = r.string(cell)?;
            let data_type = type_of(r.u8()?).ok_or_else(|| bad("data type"))?;
            let held = if wanted {
                let mut column = GrowingColumn::default();
                read_cells(&mut r, rows, cell, &mut column)?;
                Held::Coded(Arc::new(column.finish(&on_pool).map_err(refused)?))
            } else {
                skip_cells(&mut r, rows, cell)?;
                Held::Left(rows)
            };
            columns.push(StoredColumn {
                name: cname,
                data_type,
                held,
            });
        }
        let mut table = StoredTable {
            name,
            fingerprint,
            origin,
            columns: checked(columns)?,
        };
        if wanted {
            read(&mut table)?;
        }
        tables.push(table);
    }
    if !r.ended()? {
        return Err(bad("trailing bytes"));
    }
    Ok(Snapshot {
        refreshed_at,
        producer,
        notes,
        tables,
    })
}

/// The most of a directory once decompressed: pieces of sixteen bytes each, for more columns than any model has.
const MAX_DIRECTORY: usize = 1 << 30;

/// [`read_some`] of a file of version 2 whose first bytes were read, its directory being of `directory` bytes.
fn read_pieces(
    mut from: impl Read + Seek,
    directory: u64,
    limits: &Limits,
    wanted: &dyn Fn(&str) -> bool,
    read: &mut dyn FnMut(&mut StoredTable) -> Result<(), Error>,
) -> Result<Snapshot, Error> {
    let damaged = |e: io::Error| bad(&e.to_string());
    let some = |from: &mut dyn Read, n: u64| {
        let mut bytes = Vec::new();
        from.take(n).read_to_end(&mut bytes).map_err(damaged)?;
        match bytes.len() as u64 == n {
            true => Ok(bytes),
            false => Err(bad("truncated")),
        }
    };
    let packed = some(&mut from, directory)?;
    let most = limits.max_bytes.min(MAX_DIRECTORY);
    let inflated = miniz_oxide::inflate::decompress_to_vec_with_limit(&packed, most).map_err(|_| {
        Error::LimitExceeded(format!(
            "bicraft data file: directory over {most} bytes or corrupt"
        ))
    })?;
    drop(packed);
    let mut r = Reader::of(&inflated);
    let cell = limits.max_cell_bytes;
    let Head {
        refreshed_at,
        producer,
        notes,
    } = head_of(&mut r, cell)?;
    let of = r.u32()? as usize;
    if of == 0 || of > MAX_PIECE {
        return Err(bad("the rows of a piece"));
    }
    let tables_n = r.u32()? as usize;
    if tables_n > 100_000 {
        return Err(bad("too many tables"));
    }
    let mut at = from.stream_position().map_err(damaged)?;
    let end = from.seek(SeekFrom::End(0)).map_err(damaged)?;
    let mut room = limits.max_bytes as u64;
    let mut tables = Vec::with_capacity(tables_n.min(1024));
    for _ in 0..tables_n {
        let name = r.string(cell)?;
        let fingerprint = r.u64()?;
        let origin = r.string(cell)?;
        let rows = usize::try_from(r.u64()?).map_err(|_| bad("row count"))?;
        limits.check_rows(rows).map_err(|_| {
            Error::LimitExceeded(format!("bicraft data file: table '{name}' has {rows} rows"))
        })?;
        let cols_n = r.u32()? as usize;
        limits.check_columns(cols_n)?;
        let wanted = wanted(&name);
        let mut columns = Vec::new();
        for _ in 0..cols_n {
            let cname = r.string(cell)?;
            let data_type = type_of(r.u8()?).ok_or_else(|| bad("data type"))?;
            let mut sizes = Vec::new();
            let start = at;
            for _ in 0..rows.div_ceil(of) {
                let (there, raw) = (r.u64()?, r.u64()?);
                at = at
                    .checked_add(there)
                    .filter(|at| *at <= end)
                    .ok_or_else(|| bad("truncated"))?;
                room = room.checked_sub(raw).ok_or_else(|| {
                    let most = limits.max_bytes;
                    Error::LimitExceeded(format!("bicraft data file: rows over {most} bytes"))
                })?;
                sizes.push((there, raw));
            }
            let held = if wanted {
                from.seek(SeekFrom::Start(start)).map_err(damaged)?;
                let mut column = GrowingColumn::default();
                let mut left = rows;
                for sizes in sizes.chunks(TOGETHER) {
                    let there = sizes.iter().fold(0u64, |n, (there, _)| n.saturating_add(*there));
                    let bytes = some(&mut from, there)?;
                    add_pieces(&bytes, sizes, (&mut left, of), cell, &mut column)?;
                }
                Held::Coded(Arc::new(column.finish(&on_pool).map_err(refused)?))
            } else {
                Held::Left(rows)
            };
            columns.push(StoredColumn {
                name: cname,
                data_type,
                held,
            });
        }
        let mut table = StoredTable {
            name,
            fingerprint,
            origin,
            columns: checked(columns)?,
        };
        if wanted {
            read(&mut table)?;
        }
        tables.push(table);
    }
    if !r.ended()? || at != end {
        return Err(bad("trailing bytes"));
    }
    Ok(Snapshot {
        refreshed_at,
        producer,
        notes,
        tables,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CellValue;

    fn sample() -> Snapshot {
        let data = TableData::new(vec![
            ColumnData {
                name: "Libellé".into(),
                data_type: DataType::String,
                values: vec![
                    CellValue::Text("Café".into()),
                    CellValue::Null,
                    CellValue::Text(String::new()),
                ],
            },
            ColumnData {
                name: "Montant".into(),
                data_type: DataType::Decimal,
                values: vec![
                    CellValue::Decimal(-125_000),
                    CellValue::Decimal(0),
                    CellValue::Null,
                ],
            },
            ColumnData {
                name: "Date".into(),
                data_type: DataType::DateTime,
                values: vec![
                    CellValue::DateTime(46_027.5),
                    CellValue::Null,
                    CellValue::DateTime(-1.25),
                ],
            },
            ColumnData {
                name: "N".into(),
                data_type: DataType::Int64,
                values: vec![
                    CellValue::Int(i64::MIN),
                    CellValue::Int(i64::MAX),
                    CellValue::Null,
                ],
            },
            ColumnData {
                name: "X".into(),
                data_type: DataType::Double,
                values: vec![
                    CellValue::Real(f64::NAN),
                    CellValue::Real(-0.0),
                    CellValue::Real(1e300),
                ],
            },
            ColumnData {
                name: "B".into(),
                data_type: DataType::Boolean,
                values: vec![CellValue::Bool(true), CellValue::Bool(false), CellValue::Null],
            },
        ])
        .unwrap();
        Snapshot {
            refreshed_at: "2026-10-23T08:00:00Z".into(),
            producer: "bicraft test".into(),
            notes: vec![("connector".into(), "databricks".into())],
            tables: vec![
                StoredTable {
                    name: "Transactions".into(),
                    fingerprint: fingerprint(&["a", "b"]),
                    origin: "m".into(),
                    columns: data.try_into().unwrap(),
                },
                StoredTable {
                    name: "Vide".into(),
                    fingerprint: 7,
                    origin: "dax".into(),
                    columns: Vec::new(),
                },
            ],
        }
    }

    #[test]
    fn round_trip() {
        let s = sample();
        let bytes = write_snapshot(&s).unwrap();
        assert!(is_snapshot(&bytes));
        let back = read_snapshot(&bytes, &Limits::default()).unwrap();
        assert_eq!(back.refreshed_at, s.refreshed_at);
        assert_eq!(back.notes, s.notes);
        assert_eq!(back.tables.len(), 2);
        let (a, b) = (&back.tables[0], &s.tables[0]);
        assert_eq!(a.row_count(), 3);
        assert_eq!(a.columns.len(), b.columns.len());
        for (x, y) in a.columns.iter().zip(&b.columns) {
            assert_eq!(x.name, y.name);
            assert_eq!(x.data_type, y.data_type);
            for (p, q) in x.rows().unwrap().iter().zip(y.rows().unwrap().iter()) {
                match (p, q) {
                    (CellValue::Real(p), CellValue::Real(q)) => assert_eq!(p.to_bits(), q.to_bits()),
                    _ => assert_eq!(p, q),
                }
            }
        }
        assert_eq!(back.table("transactions").map(|t| t.origin.as_str()), Some("m"));
    }

    /// Columns of every kind, alone and mixed, of more rows than are read or written at once.
    fn long() -> Snapshot {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let mut tables = Vec::new();
        for t in 0..6 {
            let rows = [0, 1, 7, 50, 400, 3_000][t];
            let columns = (0..9usize).map(|kind| {
                let mut value = || match (kind, next(10)) {
                    (_, 0) | (7, _) => CellValue::Null,
                    (0, n) => CellValue::Int(n as i64 - 5),
                    (1, n) => CellValue::Decimal((n << 40) as i64 + next(1 << 30) as i64),
                    (2, _) => CellValue::Real(f64::from_bits(next(u64::MAX))),
                    (3, n) => CellValue::DateTime(46_000.5 + n as f64),
                    (4, n) => CellValue::Bool(n % 2 == 0),
                    (5, n) => CellValue::Text(["é", "É", "", "a "][n as usize % 4].into()),
                    (6, _) => CellValue::Text(format!("{:x}", next(1 << 40)).repeat(next(9) as usize)),
                    (_, n @ 1..4) => CellValue::Text(format!("t{n}")),
                    (_, n @ 4..6) => CellValue::Bool(n == 4),
                    (_, n) => CellValue::Int(n as i64),
                };
                let values: Vec<CellValue> = (0..rows).map(|_| value()).collect();
                let types = [
                    DataType::Int64,
                    DataType::Decimal,
                    DataType::Double,
                    DataType::DateTime,
                ];
                let more = [
                    DataType::Boolean,
                    DataType::String,
                    DataType::String,
                    DataType::Binary,
                ];
                let data_type = types.iter().chain(&more).nth(kind).copied();
                let rows = CodedColumn::from_values(values).unwrap();
                StoredColumn::new(format!("c{kind}"), data_type.unwrap_or(DataType::Variant), rows)
            });
            tables.push(StoredTable {
                name: format!("T{t}"),
                fingerprint: t as u64,
                origin: "m".into(),
                columns: columns.collect(),
            });
        }
        Snapshot { tables, ..sample() }
    }

    /// The file as it was made before it was written a piece at a time: its body whole, then compressed.
    fn made_whole(snap: &Snapshot) -> Vec<u8> {
        let mut body = Vec::new();
        let count = |body: &mut Vec<u8>, n: usize| body.extend_from_slice(&(n as u32).to_le_bytes());
        for t in [&snap.refreshed_at, &snap.producer] {
            put_str(&mut body, t).unwrap();
        }
        count(&mut body, snap.notes.len());
        for (k, v) in &snap.notes {
            put_str(&mut body, k).unwrap();
            put_str(&mut body, v).unwrap();
        }
        count(&mut body, snap.tables.len());
        for t in &snap.tables {
            put_str(&mut body, &t.name).unwrap();
            body.extend_from_slice(&t.fingerprint.to_le_bytes());
            put_str(&mut body, &t.origin).unwrap();
            body.extend_from_slice(&(t.row_count() as u64).to_le_bytes());
            count(&mut body, t.columns.len());
            for c in &t.columns {
                put_str(&mut body, &c.name).unwrap();
                body.push(type_code(c.data_type));
                for v in c.rows().unwrap().iter() {
                    let (tag, bits) = match v {
                        CellValue::Null => (0, None),
                        CellValue::Int(n) => (1, Some(*n as u64)),
                        CellValue::Real(x) => (2, Some(x.to_bits())),
                        CellValue::Decimal(n) => (3, Some(*n as u64)),
                        CellValue::DateTime(x) => (4, Some(x.to_bits())),
                        CellValue::Bool(b) => {
                            body.extend_from_slice(&[5, u8::from(*b)]);
                            continue;
                        }
                        CellValue::Text(s) => {
                            body.push(6);
                            put_str(&mut body, s).unwrap();
                            continue;
                        }
                    };
                    body.push(tag);
                    body.extend(bits.into_iter().flat_map(u64::to_le_bytes));
                }
            }
        }
        let packed = miniz_oxide::deflate::compress_to_vec(&body, 6);
        let mut out = MAGIC.to_vec();
        out.extend_from_slice(&WHOLE.to_le_bytes());
        out.extend_from_slice(&(packed.len() as u64).to_le_bytes());
        out.extend_from_slice(&packed);
        out
    }

    fn cells(t: &StoredTable) -> String {
        let of = |c: &StoredColumn| (c.name.clone(), c.data_type, c.rows().unwrap().to_vec());
        format!("{:?}", t.columns.iter().map(of).collect::<Vec<_>>())
    }

    /// G438: the bytes are the same whether the rows are held or were set aside, and a disk that takes nothing loses nothing.
    #[test]
    fn a_file_written_from_rows_set_aside_is_the_same_to_the_byte() {
        let dir = crate::tempdir::TempDir::new("snapshot-aside");
        for snap in [sample(), long()] {
            let want = write_snapshot(&snap).unwrap();
            for (dir, taken) in [(dir.to_path_buf(), true), (dir.join("not there"), false)] {
                // (pieces so small stay in memory: a column is set aside all the same)
                let aside = SetAside::new(dir, 0);
                let mut other = snap.clone();
                let mut any = false;
                for (t, was) in other.tables.iter_mut().zip(&snap.tables) {
                    for c in &mut t.columns {
                        c.set_aside(&aside).unwrap();
                        any |= matches!(c.held, Held::Aside(..));
                    }
                    assert_eq!(cells(t), cells(was));
                }
                assert_eq!(any, taken);
                assert!(write_snapshot(&other).unwrap() == want);
            }
            let small = pack(&snap, Growing::in_memory(), 100, &|| true);
            assert!(matches!(small, Err(WriteError::Rows(Error::LimitExceeded(_)))));
            let stopped = pack(&snap, Growing::in_memory(), usize::MAX, &|| false);
            assert!(matches!(stopped, Err(WriteError::Stopped)));
        }
    }

    /// G438: a file written before the rows were in pieces gives the rows one written now does, and so does its head.
    #[test]
    fn a_file_of_the_first_version_is_read_still() {
        for snap in [sample(), long()] {
            for bytes in [made_whole(&snap), write_snapshot(&snap).unwrap()] {
                let back = read_snapshot(&bytes, &Limits::default()).unwrap();
                assert_eq!(back.tables.len(), snap.tables.len());
                for (t, was) in back.tables.iter().zip(&snap.tables) {
                    assert_eq!((&t.name, t.fingerprint), (&was.name, was.fingerprint));
                    assert_eq!(cells(t), cells(was));
                    for (c, was) in t.columns.iter().zip(&was.columns) {
                        // (to the code: what is made of the rows is then the same too)
                        assert!(c.rows().unwrap().codes().to_vec() == was.rows().unwrap().codes().to_vec());
                    }
                }
                assert_eq!(read_head(&bytes[..]).unwrap().notes, snap.notes);
            }
        }
    }

    /// G916: a table left in the file is told, its rows are not there, and the others are as if it had been read.
    #[test]
    fn the_tables_not_wanted_are_left_in_the_file() {
        let snap = long();
        let odd = |name: &str| name.as_bytes().last().is_some_and(|b| b % 2 == 1);
        for bytes in [made_whole(&snap), write_snapshot(&snap).unwrap()] {
            left_there_told(&snap, &bytes, &odd);
        }
    }

    fn left_there_told(snap: &Snapshot, bytes: &[u8], odd: &dyn Fn(&str) -> bool) {
        let mut met = Vec::new();
        let some = read_some(io::Cursor::new(bytes), &Limits::default(), odd, &mut |t| {
            met.push(t.name.clone());
            Ok(())
        })
        .unwrap();
        assert_eq!(met, ["T1", "T3", "T5"]);
        for (t, was) in some.tables.iter().zip(&snap.tables) {
            assert_eq!(t.row_count(), was.row_count());
            if odd(&t.name) {
                assert_eq!(cells(t), cells(was));
            } else {
                assert_eq!(t.columns.len(), was.columns.len());
                assert!(t.columns.iter().all(|c| c.rows().is_err()));
            }
        }
        assert!(
            write_snapshot(&some).is_err(),
            "a file without rows is not written"
        );
    }

    #[test]
    fn the_head_is_read_without_the_rows() {
        let mut s = sample();
        // longer than the first piece inflated, and not compressible to nothing
        let long: String = (0..60_000u64)
            .map(|i| format!("{:x}", i.wrapping_mul(0x9E37_79B9_7F4A_7C15)))
            .collect();
        s.notes.push(("long".into(), long));
        let bytes = write_snapshot(&s).unwrap();
        let head = read_head(&bytes[..]).unwrap();
        assert_eq!((&head.refreshed_at, &head.notes), (&s.refreshed_at, &s.notes));
        // (what follows the directory is not read)
        let directory = u64::from_le_bytes(*bytes[20..].first_chunk().unwrap()) as usize;
        assert_eq!(read_head(&bytes[..28 + directory]), Some(head));
        for n in (0..28 + directory).step_by(997) {
            assert_eq!(read_head(&bytes[..n]), None, "truncated at {n}");
        }
        // damaged anywhere: an answer or none, never a panic
        let small = write_snapshot(&sample()).unwrap();
        for i in 0..small.len() {
            let mut bad = small.clone();
            bad[i] ^= 0x41;
            let _ = read_head(&bad[..]);
        }
    }

    #[test]
    fn fingerprint_is_stable_and_length_prefixed() {
        assert_eq!(fingerprint(&[]), 0xcbf2_9ce4_8422_2325);
        assert_ne!(fingerprint(&["ab", "c"]), fingerprint(&["a", "bc"]));
        assert_eq!(fingerprint(&["x"]), fingerprint(&["x"]));
    }

    #[test]
    fn hostile_files_are_errors() {
        for bytes in [made_whole(&sample()), write_snapshot(&sample()).unwrap()] {
            hostile(&bytes);
        }
    }

    fn hostile(bytes: &[u8]) {
        // every truncation and many single-byte corruptions fail cleanly
        for n in 0..bytes.len() {
            assert!(
                read_snapshot(&bytes[..n], &Limits::default()).is_err(),
                "truncated at {n}"
            );
        }
        let mut seed = 12345u32;
        for _ in 0..2000 {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let mut b = bytes.to_vec();
            let i = (seed as usize >> 4) % b.len();
            b[i] ^= (seed >> 24) as u8 | 1;
            let _ = read_snapshot(&b, &Limits::default());
        }
        let tiny = Limits {
            max_rows: 2,
            ..Limits::default()
        };
        assert!(matches!(
            read_snapshot(bytes, &tiny),
            Err(Error::LimitExceeded(_))
        ));
        let mut wrong = bytes.to_vec();
        wrong[16] = 9;
        let e = read_snapshot(&wrong, &Limits::default()).unwrap_err();
        assert!(e.to_string().contains("version 9"), "{e}");
    }
}
