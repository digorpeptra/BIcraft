//! L0: a reader of R's saved workspaces (`.RData`, `.rda`) and single-object files (`.rds`) in
//! the XDR serialization format, versions 2 and 3, for Power Query's `RData.FromBinary`
//! (`docs/formats/rdata.md`).
//!
//! Role: parse rdata
//!
//! Its knowledge of the format comes from two MIT-licensed readers, read and not ported (files and
//! commits in `docs/formats/rdata.md`): the Python package `rdata` and the C library `librdata`.
//! What it reads: the file's magic and serialization header, gzip compression, every item of the
//! format (so a workspace holding functions, environments or byte code is walked past them), and
//! from the items the data frames: lists of class `data.frame` whose columns are logical,
//! integer, double or character vectors, factors (as their levels' text), `Date` and `POSIXct`
//! vectors, with R's missing values. bzip2 and xz compression, the ASCII and native binary
//! formats and long vectors are refused with [`Error::Unsupported`]; other columns (lists,
//! complex numbers, raw bytes, matrices) are [`ColumnData::Error`] saying why.
//!
//! Input files are hostile: every length is checked against the bytes left, recursion is bounded
//! by [`Caps::max_depth`], the decompressed size by [`Caps::max_bytes`] and the rows of a frame by
//! [`Caps::max_rows`].
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

use std::io::Read;

mod frame;
mod sexp;

#[cfg(test)]
mod tests;

pub use frame::{Column, ColumnData, Frame};

/// Why a file was not read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bytes are not a well-formed R file.
    #[error("not a valid R data file: {0}")]
    Malformed(String),
    /// A well-formed file this reader does not read (bzip2 or xz compression, the ASCII or native
    /// binary format, long vectors).
    #[error("{0}")]
    Unsupported(String),
    /// A size over one of the [`Caps`].
    #[error("{0}")]
    Limit(String),
}

pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn malformed<T>(what: impl Into<String>) -> Result<T> {
    Err(Error::Malformed(what.into()))
}

/// Size caps of one read.
#[derive(Debug, Clone)]
pub struct Caps {
    /// Most bytes of the serialized stream, after decompression.
    pub max_bytes: usize,
    /// Most rows of one data frame.
    pub max_rows: usize,
    /// Most levels of items nested in one another.
    pub max_depth: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Caps {
            max_bytes: 1 << 30,
            max_rows: 10_000_000,
            max_depth: 256,
        }
    }
}

/// What kind of file was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A saved workspace (`save`, `save.image`): named objects.
    Workspace,
    /// One object (`saveRDS`), without a name.
    Single,
}

/// A named object of the file that is a data frame, or why that data frame does not read.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The object's name in the workspace; [`Kind::Single`] files have none (an empty name).
    pub name: String,
    pub frame: std::result::Result<Frame, String>,
}

/// The data frames of a file, in the file's order. Objects that are not data frames are left
/// out, and counted in `skipped`.
#[derive(Debug, Clone, PartialEq)]
pub struct File {
    pub kind: Kind,
    /// The serialization format version, 2 or 3.
    pub version: u32,
    pub frames: Vec<Entry>,
    /// The names of the objects that are not data frames (functions, vectors, lists, …).
    pub skipped: Vec<String>,
}

const GZIP: &[u8] = &[0x1F, 0x8B];
const BZIP2: &[u8] = b"BZh";
const XZ: &[u8] = &[0xFD, b'7', b'z', b'X', b'Z', 0x00];
const ZSTD: &[u8] = &[0x28, 0xB5, 0x2F, 0xFD];

/// Reads a file: optionally gzip-compressed, then a workspace (`RDX2`, `RDX3`) or a single
/// object (`X\n`) in the XDR format.
pub fn read(bytes: &[u8], caps: &Caps) -> Result<File> {
    if bytes.starts_with(GZIP) {
        let data = gunzip(bytes, caps.max_bytes)?;
        if data.starts_with(GZIP) {
            return malformed("a gzip stream inside a gzip stream");
        }
        return read_plain(&data, caps);
    }
    read_plain(bytes, caps)
}

/// The bytes of a gzip file (all its members), at most `max` of them.
fn gunzip(bytes: &[u8], max: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
    let mut decoder = flate2::read::MultiGzDecoder::new(bytes).take(limit);
    if let Err(e) = decoder.read_to_end(&mut out) {
        return malformed(format!("its gzip stream does not decompress ({e})"));
    }
    if out.len() > max {
        return Err(Error::Limit(format!(
            "the file decompresses to more than {max} bytes"
        )));
    }
    Ok(out)
}

fn read_plain(bytes: &[u8], caps: &Caps) -> Result<File> {
    if bytes.starts_with(BZIP2) {
        return Err(Error::Unsupported(
            "files compressed with bzip2 are not read (save them with gzip compression, R's default)".into(),
        ));
    }
    if bytes.starts_with(XZ) {
        return Err(Error::Unsupported(
            "files compressed with xz are not read (save them with gzip compression, R's default)".into(),
        ));
    }
    if bytes.starts_with(ZSTD) {
        return Err(Error::Unsupported(
            "files compressed with zstd are not read (save them with gzip compression, R's default)".into(),
        ));
    }
    let (kind, body, magic_version) = match bytes.get(..5) {
        Some(b"RDX2\n") => (Kind::Workspace, bytes.get(5..), Some(2)),
        Some(b"RDX3\n") => (Kind::Workspace, bytes.get(5..), Some(3)),
        Some(b"RDA2\n" | b"RDA3\n") => {
            return Err(Error::Unsupported(
                "workspaces saved in R's ASCII format are not read (save them with ascii = FALSE)".into(),
            ));
        }
        Some(b"RDB2\n" | b"RDB3\n") => {
            return Err(Error::Unsupported(
                "workspaces saved in R's native binary format are not read (save them in the default XDR format)"
                    .into(),
            ));
        }
        _ => (Kind::Single, Some(bytes), None),
    };
    let body = body.unwrap_or_default();
    match body.get(..2) {
        Some(b"X\n") => {}
        Some(b"A\n" | b"B\n") => {
            return Err(Error::Unsupported(
                "objects saved in R's ASCII or native binary format are not read (save them in the default XDR format)"
                    .into(),
            ));
        }
        _ => return malformed("it does not start as an R workspace or serialized object"),
    }
    let mut parser = sexp::Parser::new(body.get(2..).unwrap_or_default(), caps);
    let version = parser.header()?;
    if magic_version.is_some_and(|m| m != version) {
        return malformed(format!(
            "the workspace header and the serialization disagree on the version ({version})"
        ));
    }
    let objects = match kind {
        Kind::Workspace => parser.workspace()?,
        Kind::Single => vec![(String::new(), parser.item()?)],
    };
    let native = parser.native_encoding();
    let mut frames = Vec::new();
    let mut skipped = Vec::new();
    for (name, obj) in objects {
        if frame::is_data_frame(&obj) {
            let frame = frame::frame(&obj, &native, caps)?;
            frames.push(Entry { name, frame });
        } else {
            skipped.push(name);
        }
    }
    Ok(File {
        kind,
        version,
        frames,
        skipped,
    })
}

/// Reads the whole of a file with small caps, for the fuzz targets: never panics.
pub fn fuzz(data: &[u8]) {
    let caps = Caps {
        max_bytes: 1 << 22,
        max_rows: 10_000,
        max_depth: 64,
    };
    let _ = read(data, &caps);
}
