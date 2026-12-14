//! The system catalog `MSysObjects` (its definition on page 2): the user tables, linked tables
//! and saved queries it lists (`docs/formats/access.md`, *Catalog*).
//!
//! Role: find access table

use crate::page::Pages;
use crate::{Caps, Object, ObjectKind, Result, Value, malformed, row, tdef};

/// The catalog's table definition page.
const CATALOG_PAGE: u32 = 2;
/// The `ParentId` of the catalog's top-level containers ("Tables", "Databases", …).
const TOP_PARENT: i32 = 0x0F00_0000;
/// `Flags` bits of system objects.
const SYSTEM_FLAGS: u32 = 0x8000_0002;

const TYPE_TABLE: i16 = 1;
const TYPE_LINKED_ODBC: i16 = 4;
const TYPE_QUERY: i16 = 5;
const TYPE_LINKED: i16 = 6;

fn int(v: Option<&Value>) -> Option<i64> {
    match v? {
        Value::Byte(b) => Some(i64::from(*b)),
        Value::Int16(i) => Some(i64::from(*i)),
        Value::Int32(i) => Some(i64::from(*i)),
        Value::Int64(i) => Some(*i),
        _ => None,
    }
}

/// A row of `MSysObjects`.
struct Entry {
    id: i64,
    parent: i64,
    name: String,
    ty: i64,
    flags: u32,
}

/// The rows of `MSysObjects` that have an id and a name, and the id of the container *Tables*.
fn entries(pages: &Pages<'_>, caps: &Caps) -> Result<(Vec<Entry>, Option<i64>)> {
    let def = tdef::read(pages, CATALOG_PAGE)?;
    let find = |name: &str| def.columns.iter().position(|c| c.name.eq_ignore_ascii_case(name));
    let (Some(id), Some(parent), Some(name), Some(ty), Some(flags)) = (
        find("Id"),
        find("ParentId"),
        find("Name"),
        find("Type"),
        find("Flags"),
    ) else {
        return malformed("the catalog MSysObjects lacks one of Id, ParentId, Name, Type, Flags");
    };
    let rows = row::rows(pages, &def, &[id, parent, name, ty, flags], caps)?;
    let entries: Vec<Entry> = rows
        .into_iter()
        .filter_map(|r| {
            let mut r = r.into_iter();
            let (id, parent, name, ty, flags) = (r.next(), r.next(), r.next(), r.next(), r.next());
            let Some(Value::Text(name)) = name else {
                return None;
            };
            Some(Entry {
                id: int(id.as_ref())?,
                parent: int(parent.as_ref()).unwrap_or_default(),
                name,
                ty: int(ty.as_ref()).unwrap_or_default(),
                // the flags are a signed long: keep their bits
                flags: int(flags.as_ref()).unwrap_or_default() as u32,
            })
        })
        .collect();
    let named_tables = |e: &&Entry| e.name.eq_ignore_ascii_case("Tables");
    let tables_id = entries
        .iter()
        .filter(named_tables)
        .find(|e| e.parent == i64::from(TOP_PARENT))
        .or_else(|| entries.iter().find(named_tables))
        .map(|e| e.id);
    Ok((entries, tables_id))
}

/// The definition page of the system table of that name (`MSysQueries`), if the catalog has it.
pub(crate) fn system_table(pages: &Pages<'_>, caps: &Caps, name: &str) -> Result<Option<u32>> {
    let (entries, tables_id) = entries(pages, caps)?;
    Ok(entries
        .iter()
        .find(|e| {
            Some(e.parent) == tables_id
                && i16::try_from(e.ty) == Ok(TYPE_TABLE)
                && e.name.eq_ignore_ascii_case(name)
        })
        .and_then(|e| u32::try_from(e.id).ok()))
}

pub(crate) fn objects(pages: &Pages<'_>, caps: &Caps) -> Result<Vec<Object>> {
    let (entries, tables_id) = entries(pages, caps)?;
    let mut tables = Vec::new();
    let mut queries = Vec::new();
    for e in &entries {
        if e.flags & SYSTEM_FLAGS != 0 {
            continue;
        }
        let in_tables = Some(e.parent) == tables_id;
        let kind = match i16::try_from(e.ty) {
            Ok(TYPE_TABLE) if in_tables => ObjectKind::Table,
            Ok(TYPE_LINKED | TYPE_LINKED_ODBC) if in_tables => ObjectKind::LinkedTable,
            // the engine's own queries (record sources of forms and reports) start with `~`
            Ok(TYPE_QUERY) if !e.name.starts_with('~') => ObjectKind::Query,
            _ => continue,
        };
        // a table's id is its definition's page; a query's is the `ObjectId` of its rows in
        // `MSysQueries`
        if kind != ObjectKind::Query && u32::try_from(e.id).is_err() {
            continue;
        }
        let object = Object {
            name: e.name.clone(),
            kind,
            id: e.id,
        };
        match kind {
            ObjectKind::Query => queries.push(object),
            _ => tables.push(object),
        }
    }
    let by_name = |a: &Object, b: &Object| {
        a.name
            .to_lowercase()
            .cmp(&b.name.to_lowercase())
            .then_with(|| a.name.cmp(&b.name))
    };
    tables.sort_by(by_name);
    queries.sort_by(by_name);
    tables.extend(queries);
    Ok(tables)
}
