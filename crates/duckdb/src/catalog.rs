//! The catalog of a DuckDB database: its schemas, its tables with their columns, and its views
//! (docs/formats/duckdb.md, *Serialization*). A view whose query is `SELECT * FROM` one table is
//! read as that table; other views are listed but BIcraft does not run their SQL.
//!
//! Role: parse duckdb table column

use std::sync::Arc;

use bicraft_env::paged::Paged;

use crate::block::{Header, Image, MetaReader};
use crate::groups::Groups;
use crate::serial::{C, De, Node, path_names};
use crate::table::Rows;
use crate::value::{Phys, Ty, Type, ty_of};
use crate::wal::Changes;
use crate::{Error, Result, corrupt};

/// A column of a table.
#[derive(Debug, Clone)]
pub struct ColumnInfo {
    pub name: String,
    pub ty: Type,
    /// Why BIcraft cannot read this column, when it cannot.
    pub unsupported: Option<String>,
    /// The collation a VARCHAR column declares (`COLLATE NOCASE`), which DuckDB compares it by.
    pub collation: Option<String>,
    /// The expression of a generated column as SQL, or what of it is not printed.
    pub generated: Option<std::result::Result<String, String>>,
    pub(crate) ty_full: Ty,
    /// The column's position among the stored columns (generated columns are not stored).
    pub(crate) stored: Option<usize>,
}

/// A table.
#[derive(Debug, Clone)]
pub struct TableInfo {
    pub schema: String,
    pub name: String,
    pub columns: Vec<ColumnInfo>,
    /// The row count the catalog records (deleted rows included until the next vacuum).
    pub rows: u64,
    pub(crate) pointer: (u64, u64),
    /// The row id of the first row a `.wal` adds: the file's row count, or past it when rows
    /// were vacuumed (storage version 69 keeps the ids of the rows that stay).
    pub(crate) next_row_id: u64,
    /// What a replayed `.wal` changed: rows added, deleted or updated.
    pub(crate) changes: Arc<Changes>,
}

impl TableInfo {
    /// One past the last row id: the file's rows, then the rows a `.wal` added.
    pub(crate) fn end_row_id(&self) -> u64 {
        self.next_row_id
            .saturating_add(self.changes.appended.len() as u64)
    }
}

/// A view.
#[derive(Debug, Clone)]
pub struct ViewInfo {
    pub schema: String,
    pub name: String,
    /// The view's column names, as DuckDB recorded them.
    pub columns: Vec<String>,
    /// For `SELECT * FROM table`: the table's schema (empty when the query names none) and name.
    pub reads: Option<(String, String)>,
    /// The view's SQL, as DuckDB recorded it (may be empty).
    pub sql: String,
}

/// An open DuckDB database.
pub struct Database {
    pub(crate) img: Image,
    pub(crate) header: Header,
    pub(crate) schemas: Vec<String>,
    pub(crate) tables: Vec<TableInfo>,
    pub(crate) views: Vec<ViewInfo>,
}

impl std::fmt::Debug for Database {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Database")
            .field("header", &self.header)
            .field("schemas", &self.schemas)
            .field("tables", &self.tables.len())
            .field("views", &self.views.len())
            .finish()
    }
}

pub(crate) fn column(node: &Node, stored: &mut usize) -> ColumnInfo {
    let name = node.fs(100);
    let ty_full = node.field(101).map(ty_of).unwrap_or_else(|| ty_of(&Node::Null));
    let generated = node.fu(103) == 1;
    let mut unsupported = None;
    if !ty_full.ty.is_supported() {
        unsupported = Some(format!(
            "column {name} has type {}, which BIcraft does not read yet",
            ty_full.ty.name()
        ));
    }
    let position = if generated {
        unsupported
            .get_or_insert_with(|| format!("column {name} is a generated column, which is not stored"));
        None
    } else {
        let at = *stored;
        *stored += 1;
        Some(at)
    };
    if ty_full.phys == Phys::Other && unsupported.is_none() {
        unsupported = Some(format!("column {name} has a type BIcraft does not read yet"));
    }
    // StringTypeInfo: {100 its kind, 200 the collation}
    let collation = node
        .field(101)
        .filter(|_| ty_full.ty == Type::Varchar)
        .and_then(|t| t.field(101))
        .map(|extra| extra.fs(200))
        .filter(|c| !c.is_empty());
    ColumnInfo {
        name,
        collation,
        generated: generated.then(|| match node.field(102) {
            Some(e) => crate::expr::sql(e),
            None => Err("an expression that is not there".into()),
        }),
        ty: ty_full.ty.clone(),
        unsupported,
        ty_full,
        stored: position,
    }
}

/// The table a view reads when its query is exactly `SELECT * FROM schema.table`.
fn trivial_view(query: &Node) -> Option<(String, String)> {
    let node = query.field(100)?;
    if node.fu(100) != 1 || !node.fl(101).is_empty() {
        return None;
    }
    if node.field(102).is_some_and(|cte| !cte.fl(100).is_empty()) {
        return None;
    }
    for id in [202, 206, 207, 208] {
        if node.field(id).is_some_and(|n| !n.is_null()) {
            return None;
        }
    }
    if !node.fl(203).is_empty() || !node.fl(204).is_empty() {
        return None;
    }
    let select = node.fl(200);
    let [star] = select else {
        return None;
    };
    // a plain `*`: class 11, no table qualifier, no EXCLUDE, REPLACE, RENAME, COLUMNS or expression
    if star.fu(100) != 11 || !star.fs(102).is_empty() || !star.fs(200).is_empty() {
        return None;
    }
    if star.fb(203) || star.fb(205) || star.field(204).is_some_and(|n| !n.is_null()) {
        return None;
    }
    if [201, 202, 206, 207].iter().any(|&id| !star.fl(id).is_empty()) {
        return None;
    }
    let from = node.field(201)?;
    if from.fu(100) != 1 || from.field(102).is_some_and(|n| !n.is_null()) {
        return None;
    }
    if !from.fl(202).is_empty() || from.field(204).is_some_and(|n| !n.is_null()) {
        return None;
    }
    if !from.fs(203).is_empty() {
        return None;
    }
    Some(match from.field(205).map(|p| path_names(p.fl(100))) {
        Some((schema, name)) if !name.is_empty() => (schema, name),
        _ => (from.fs(200), from.fs(201)),
    })
}

/// A table from its CreateInfo: {102 schema, 200 name (or 111 their path), 201 columns}.
pub(crate) fn table_info(info: &Node, pointer: (u64, u64), rows: u64) -> TableInfo {
    let mut stored = 0;
    let columns = info
        .field(201)
        .map(|list| list.fl(100))
        .unwrap_or_default()
        .iter()
        .map(|c| column(c, &mut stored))
        .collect();
    let (schema, name) = info.qualified(111, 102, 200);
    TableInfo {
        schema,
        name,
        columns,
        rows,
        next_row_id: rows,
        pointer,
        changes: Arc::default(),
    }
}

/// A schema's name from its CreateInfo: {102 schema}, or {111 its path}, a schema inside others
/// named with them (`outer.inner`). The path ends with an empty name.
pub(crate) fn schema_name(info: &Node) -> String {
    info.qualified(111, 102, 102).0
}

/// A view from its CreateInfo: {102 schema, 106 SQL, 200 name, 201 aliases, 203 query, 204
/// column names}.
pub(crate) fn view_info(info: &Node) -> ViewInfo {
    let (schema, name) = info.qualified(111, 102, 200);
    // the query's own column names, the first ones replaced by the names the view gives
    let mut columns: Vec<String> = info.fl(204).iter().filter_map(Node::str).collect();
    for (column, alias) in columns.iter_mut().zip(info.fl(201)) {
        if let Some(alias) = alias.str() {
            *column = alias;
        }
    }
    ViewInfo {
        schema,
        name,
        columns,
        reads: info
            .field(203)
            .filter(|q| !q.is_null())
            .and_then(trivial_view)
            .filter(|_| info.fl(201).is_empty()),
        sql: info.fs(106),
    }
}

impl Database {
    /// Reads a database's headers and catalog. The caller bounds the size of `bytes`
    /// ([`crate::MAX_FILE_BYTES`]).
    pub fn open(bytes: Vec<u8>) -> Result<Database> {
        Database::open_paged(bytes.into())
    }

    /// Reads the headers and catalog of a database; of a file on the disk, the blocks of a table are read when its rows are.
    pub fn open_paged(bytes: Paged) -> Result<Database> {
        let (img, header) = Image::open(bytes)?;
        let mut db = Database {
            img,
            header,
            schemas: Vec::new(),
            tables: Vec::new(),
            views: Vec::new(),
        };
        if db.header.meta_block == u64::MAX {
            return Ok(db);
        }
        let catalog = {
            let mut r = MetaReader::new(&db.img, db.header.meta_block, 0)?;
            De::new(&mut r).object(C::Catalog)?
        };
        for entry in catalog.fl(100) {
            let Some(info) = entry.field(100).filter(|n| !n.is_null()) else {
                return Err(corrupt("a catalog entry without its description"));
            };
            match entry.fu(99) {
                2 => db.schemas.push(schema_name(info)),
                1 => {
                    let pointer = entry
                        .field(101)
                        .map(|p| (p.fu(100), p.fu(101)))
                        .unwrap_or((u64::MAX, 0));
                    let mut table = table_info(info, pointer, entry.fu(102));
                    if let Some(next) = entry.field(105).and_then(Node::u) {
                        if next < table.rows {
                            return Err(corrupt(format!("the next row id of table {}", table.name)));
                        }
                        table.next_row_id = next;
                    }
                    db.tables.push(table);
                }
                3 => db.views.push(view_info(info)),
                // indexes, sequences, types and macros: nothing to load
                _ => {}
            }
        }
        Ok(db)
    }

    /// Applies the changes of the database's `.wal` file (the bytes of `<file>.wal`): the
    /// transactions it committed, as DuckDB replays them when it opens the file. An entry kind
    /// BIcraft does not apply is refused by name, never skipped, and an error leaves the
    /// database as it was (docs/formats/duckdb.md, *Write-ahead log*).
    pub fn replay_wal(&mut self, wal: &[u8]) -> Result<()> {
        crate::wal::replay(self, wal, &[])
    }

    /// As [`Database::replay_wal`], with `<file>.wal.checkpoint`, the log DuckDB writes the
    /// commits made while a checkpoint runs to (empty when there is none): after a checkpoint
    /// DuckDB stopped in, the two are replayed as its recovery replays them, the `.wal` first,
    /// or the `.wal.checkpoint` alone when the checkpoint had finished (docs/formats/duckdb.md,
    /// *Write-ahead log*).
    pub fn replay_wal_with_checkpoint(&mut self, wal: &[u8], checkpoint: &[u8]) -> Result<()> {
        crate::wal::replay(self, wal, checkpoint)
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Schema names, in catalog order (`main` first in files DuckDB wrote).
    pub fn schemas(&self) -> &[String] {
        &self.schemas
    }

    pub fn tables(&self) -> &[TableInfo] {
        &self.tables
    }

    pub fn views(&self) -> &[ViewInfo] {
        &self.views
    }

    /// A table by schema and name (DuckDB compares names without regard to case).
    pub fn table(&self, schema: &str, name: &str) -> Result<&TableInfo> {
        self.tables
            .iter()
            .find(|t| t.schema.eq_ignore_ascii_case(schema) && t.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| Error::NotFound(format!("the DuckDB database has no table {schema}.{name}")))
    }

    /// The table a view reads, for a view that is `SELECT * FROM` one table.
    pub fn view_table(&self, view: &ViewInfo) -> Option<&TableInfo> {
        let (schema, name) = view.reads.as_ref()?;
        let schema = if schema.is_empty() { &view.schema } else { schema };
        self.table(schema, name).ok()
    }

    /// The rows of a table, with the columns at `columns` (positions in [`TableInfo::columns`]).
    /// A column BIcraft cannot read is refused with its reason.
    pub fn rows<'a>(&'a self, table: &TableInfo, columns: &[usize]) -> Result<Rows<'a>> {
        Rows::open(&self.img, table, columns)
    }

    /// The same rows by row group, as typed columns; the groups may be read by several threads.
    pub fn groups<'a>(&'a self, table: &TableInfo, columns: &[usize]) -> Result<Groups<'a>> {
        Groups::open(&self.img, table, columns)
    }
}
