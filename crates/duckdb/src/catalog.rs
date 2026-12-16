//! The catalog of a DuckDB database: its schemas, its tables with their columns, and its views
//! (docs/formats/duckdb.md, *Catalog*). A view whose query is `SELECT * FROM` one table is
//! read as that table; other views are listed but BIcraft does not run their SQL.
//!
//! Role: parse duckdb table column

use crate::block::{Header, Image, MetaReader};
use crate::serial::{C, De, Node};
use crate::table::Rows;
use crate::value::{Phys, Ty, Type, ty_of};
use crate::{Error, Result, corrupt};

/// A column of a table.
#[derive(Debug, Clone)]
pub struct ColumnInfo {
    pub name: String,
    pub ty: Type,
    /// Why BIcraft cannot read this column, when it cannot.
    pub unsupported: Option<String>,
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
    img: Image,
    header: Header,
    schemas: Vec<String>,
    tables: Vec<TableInfo>,
    views: Vec<ViewInfo>,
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

fn column(node: &Node, stored: &mut usize) -> ColumnInfo {
    let name = node.fs(100);
    let ty_full = node.field(101).map(ty_of).unwrap_or_else(|| ty_of(&Node::Null));
    let generated = node.fu(103) == 1;
    let mut unsupported = None;
    if let Type::Unsupported(type_name) = &ty_full.ty {
        unsupported = Some(format!(
            "column {name} has type {type_name}, which BIcraft does not read yet"
        ));
    }
    let position = if generated {
        unsupported.get_or_insert_with(|| {
            format!("column {name} is a generated column, which BIcraft does not compute")
        });
        None
    } else {
        let at = *stored;
        *stored += 1;
        Some(at)
    };
    if ty_full.phys == Phys::Other && unsupported.is_none() {
        unsupported = Some(format!("column {name} has a type BIcraft does not read yet"));
    }
    ColumnInfo {
        name,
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
    Some((from.fs(200), from.fs(201)))
}

impl Database {
    /// Reads a database's headers and catalog. The caller bounds the size of `bytes`
    /// ([`crate::MAX_FILE_BYTES`]).
    pub fn open(bytes: Vec<u8>) -> Result<Database> {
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
            let schema = info.fs(102);
            match entry.fu(99) {
                2 => db.schemas.push(schema),
                1 => {
                    let mut stored = 0;
                    let columns = info
                        .field(201)
                        .map(|list| list.fl(100))
                        .unwrap_or_default()
                        .iter()
                        .map(|c| column(c, &mut stored))
                        .collect();
                    let pointer = entry
                        .field(101)
                        .map(|p| (p.fu(100), p.fu(101)))
                        .unwrap_or((u64::MAX, 0));
                    db.tables.push(TableInfo {
                        schema,
                        name: info.fs(200),
                        columns,
                        rows: entry.fu(102),
                        pointer,
                    });
                }
                3 => db.views.push(ViewInfo {
                    schema,
                    name: info.fs(200),
                    columns: info.fl(204).iter().filter_map(Node::str).collect(),
                    reads: info
                        .field(203)
                        .filter(|q| !q.is_null())
                        .and_then(trivial_view)
                        .filter(|_| info.fl(201).is_empty()),
                    sql: info.fs(106),
                }),
                // indexes, sequences, types and macros: nothing to load
                _ => {}
            }
        }
        Ok(db)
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
}
