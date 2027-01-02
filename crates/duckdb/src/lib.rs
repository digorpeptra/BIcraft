//! L0: a pure-Rust reader of DuckDB database files (storage versions 64, the format DuckDB 0.9
//! to 1.5 write by default, to 68, DuckDB 1.5's own): the headers, the catalog's schemas, tables
//! and views, and the rows of plain tables (docs/formats/duckdb.md).
//!
//! Role: parse duckdb
//!
//! Input files are hostile: every length, offset and count read from the file is bounded
//! before use, every block checksum is checked, and what this reader does not decode
//! (a compression no release writes, types such as VARIANT, newer storage versions) is refused by name, never
//! guessed.

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::indexing_slicing
)]
#![cfg_attr(test, allow(clippy::indexing_slicing))]

mod alp;
mod block;
mod catalog;
mod chimp;
mod compress;
mod expr;
mod fsst;
mod geometry;
mod groups;
mod roaring;
mod serial;
mod table;
mod value;
mod variant;
mod wal;
mod zstd;

pub use block::{Header, LATEST_STORAGE_VERSION, STORAGE_VERSION};
pub use catalog::{ColumnInfo, Database, TableInfo, ViewInfo};
pub use groups::{Column, ColumnValues, Groups};
pub use table::Rows;
pub use value::{MAX_DECIMAL_BIGNUM_BYTES, Type, Value, bignum_decimal};

/// The largest file [`Database::open`] accepts by default (callers may lower it).
pub const MAX_FILE_BYTES: u64 = 4 << 30;
/// The most rows a row group may claim.
pub const MAX_ROW_GROUP_ROWS: u64 = 1 << 20;

/// Why a DuckDB file could not be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The file could not be read from the disk.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The bytes are not a DuckDB database at all.
    #[error("not a DuckDB database: {0}")]
    NotDuckDb(&'static str),
    /// The file is damaged or inconsistent.
    #[error("the DuckDB database is damaged: {0}")]
    Corrupt(String),
    /// A valid DuckDB construct this reader does not decode yet, named.
    #[error("not supported in this DuckDB database: {0}")]
    Unsupported(String),
    /// A table or view that the catalog does not hold.
    #[error("{0}")]
    NotFound(String),
}

/// A result of this crate.
pub type Result<T> = std::result::Result<T, Error>;

pub(crate) fn corrupt(msg: impl Into<String>) -> Error {
    Error::Corrupt(msg.into())
}

pub(crate) fn unsupported(msg: impl Into<String>) -> Error {
    Error::Unsupported(msg.into())
}
