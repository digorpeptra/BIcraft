//! L0: a reader of Microsoft Access database files (`.accdb`, `.mdb`) in the Jet 4 and ACE
//! formats, for Power Query's `Access.Database` (`docs/formats/access.md`).
//!
//! Role: parse access
//!
//! Its knowledge of the file layout comes from the Apache-2.0 Jackcess library (read, not ported;
//! the files and commit are cited in `docs/formats/access.md`) and from databases BIcraft's own
//! script created with the Access database engine (`oracles/access-fixtures`). What it reads: the
//! header and format version, pages, usage maps, the system catalog (`MSysObjects`) for the user
//! tables and saved queries, table definitions, and the rows of data pages (deleted rows skipped,
//! overflow rows followed) for the column types text (with Unicode compression), memo (inline or
//! on other pages), yes/no, byte, integer, long, big integer, single, double, currency,
//! date/time, GUID, decimal, binary and autonumber. OLE objects, attachments, multi-value fields
//! and extended dates are cells holding [`Value::Error`]. Encrypted or password-protected files
//! and the Jet 3 format are refused with [`Error::Unsupported`]. Saved queries: their SQL is
//! rebuilt from the system table `MSysQueries` and the simple select queries run over the tables
//! (one table or one join on equal columns, a column list, `WHERE`, `ORDER BY`, `DISTINCT`,
//! `TOP`); other queries are [`Error::Unsupported`] with why and their SQL.
//!
//! Input files are hostile: every offset read from the file is checked against its page, page
//! numbers against the file's page count, chains of pages are bounded by that count, and rows and
//! long values by the caps of [`Caps`].
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

mod catalog;
mod header;
mod page;
mod query;
mod row;
mod sql;
mod tdef;

#[cfg(test)]
mod tests;

pub use header::Format;
pub use tdef::ColumnType;

/// Why a file was not read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The bytes are not a well-formed Access database.
    #[error("not a valid Access database: {0}")]
    Malformed(String),
    /// A well-formed file this reader does not read (encrypted, password-protected, Jet 3).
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
    /// Most rows of one table.
    pub max_rows: usize,
    /// Most bytes of one long value (a memo).
    pub max_value_bytes: usize,
    /// Most bytes of the texts and binaries of one table together.
    pub max_total_bytes: usize,
}

impl Default for Caps {
    fn default() -> Self {
        Caps {
            max_rows: 10_000_000,
            max_value_bytes: 64 << 20,
            max_total_bytes: 1 << 30,
        }
    }
}

/// A cell's value.
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Byte(u8),
    Int16(i16),
    Int32(i32),
    Int64(i64),
    Single(f32),
    Double(f64),
    /// Currency in ten-thousandths.
    Currency(i64),
    /// Milliseconds since 1899-12-30T00:00, the day number's fraction read as the time of day
    /// whatever its sign (so -1.25 is 1899-12-29T06:00).
    DateTime(i64),
    /// The 16 bytes in the order a GUID is written (`{00112233-4455-6677-8899-aabbccddeeff}`).
    Guid([u8; 16]),
    /// `magnitude × 10^-scale`, negative when `negative`.
    Decimal {
        magnitude: u128,
        scale: u8,
        negative: bool,
    },
    Text(String),
    Binary(Vec<u8>),
    /// A cell this reader does not read (an OLE object, an attachment) or whose bytes are
    /// broken, with the reason.
    Error(String),
}

/// What a catalog entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObjectKind {
    /// A table of the database.
    Table,
    /// A table linked from another database or an ODBC source: not read.
    LinkedTable,
    /// A saved query: listed, not run.
    Query,
}

/// A user table or saved query of the catalog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Object {
    pub name: String,
    pub kind: ObjectKind,
    /// The catalog's id: a table's definition page, a query's `ObjectId` in `MSysQueries`.
    id: i64,
}

/// A column of a table.
#[derive(Debug, Clone, PartialEq)]
pub struct Column {
    pub name: String,
    pub ty: ColumnType,
}

/// A table's columns and rows (each row holds one value per column).
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub columns: Vec<Column>,
    pub rows: Vec<Vec<Value>>,
}

/// An open database: the file's bytes, checked to be a Jet 4 or ACE file that is not encrypted.
pub struct Database<'a> {
    pages: page::Pages<'a>,
    format: Format,
    caps: Caps,
}

impl<'a> Database<'a> {
    /// Checks the header: an Access database of the Jet 4 or ACE format, neither encrypted nor
    /// protected by a password.
    pub fn open(bytes: &'a [u8], caps: &Caps) -> Result<Self> {
        let format = header::check(bytes)?;
        Ok(Database {
            pages: page::Pages::new(bytes),
            format,
            caps: caps.clone(),
        })
    }

    /// The file's format.
    pub fn format(&self) -> Format {
        self.format
    }

    /// The user tables, linked tables and saved queries of the catalog: tables first, then
    /// queries, each sorted by name (ignoring case). System objects and the engine's hidden
    /// queries (names starting with `~`) are left out.
    pub fn objects(&self) -> Result<Vec<Object>> {
        catalog::objects(&self.pages, &self.caps)
    }

    /// The SQL of a saved query of [`Self::objects`], rebuilt from its rows in `MSysQueries`;
    /// [`Error::Unsupported`] says why when it is not (an action query, parameters, several
    /// joins).
    pub fn query_sql(&self, object: &Object) -> Result<String> {
        if object.kind != ObjectKind::Query {
            return Err(Error::Unsupported(format!(
                "`{}` is not a saved query",
                object.name
            )));
        }
        query::query_sql(self, object)
    }

    /// Reads a table of [`Self::objects`], or runs a saved query: one table, or two joined on
    /// equal columns, with a column list, `WHERE`, `ORDER BY`, `DISTINCT` and `TOP`. Another
    /// query is [`Error::Unsupported`], with why and its rebuilt SQL.
    pub fn read(&self, object: &Object) -> Result<Table> {
        match object.kind {
            ObjectKind::Table => {}
            ObjectKind::LinkedTable => {
                return Err(Error::Unsupported(format!(
                    "the table `{}` is linked from another database, which BIcraft does not open",
                    object.name
                )));
            }
            ObjectKind::Query => return query::run(self, object, 0),
        }
        let Ok(page) = u32::try_from(object.id) else {
            return malformed(format!("the table `{}` has no definition page", object.name));
        };
        let def = tdef::read(&self.pages, page)?;
        let all: Vec<usize> = (0..def.columns.len()).collect();
        let rows = row::rows(&self.pages, &def, &all, &self.caps)?;
        Ok(Table {
            columns: def
                .columns
                .iter()
                .map(|c| Column {
                    name: c.name.clone(),
                    ty: c.ty,
                })
                .collect(),
            rows,
        })
    }

    /// Reads the table of that name (the catalog's names, ignoring case).
    pub fn table(&self, name: &str) -> Result<Table> {
        let objects = self.objects()?;
        match objects.iter().find(|o| o.name.eq_ignore_ascii_case(name)) {
            Some(o) => self.read(o),
            None => malformed(format!("the database has no table `{name}`")),
        }
    }
}

/// Reads the whole of a file with small caps, for the fuzz targets: never panics.
pub fn fuzz(data: &[u8]) {
    let caps = Caps {
        max_rows: 10_000,
        max_value_bytes: 1 << 16,
        max_total_bytes: 1 << 20,
    };
    let Ok(db) = Database::open(data, &caps) else {
        return;
    };
    if let Ok(objects) = db.objects() {
        for o in objects.iter().take(64) {
            let _ = db.read(o);
            let _ = db.query_sql(o);
        }
    }
}
