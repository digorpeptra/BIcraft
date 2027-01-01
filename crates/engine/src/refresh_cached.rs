//! The rows a project's `.pbi/cache.abf` holds for a table read by the ranges of its refresh policy: a PBIX
//! saved as a project has them there alone. The first refresh of the project keeps the archive's, which the
//! source may no longer have, as a refresh of the PBIX does (`refresh_pbix.rs`).
//! Role: load partition (import-mode)

use bicraft_data::store::{StoredColumn, StoredTable};
use bicraft_model::{Column, SemanticModel, Table};
use bicraft_pbix::structural::DataModelEditor;

use crate::kept_rows::{data_columns, query_print};
use crate::refresh_ranges::{Held, declared};
use crate::{Session, Source};

/// Whether two data columns are one: the same name, from the same column of the query, as the same type.
fn same(a: &Column, b: &Column) -> bool {
    let source = |c: &Column| c.source_column.clone().unwrap_or_else(|| c.name.clone());
    a.name == b.name && a.data_type == b.data_type && source(a) == source(b)
}

/// The ranges of `t` in the order of the rows `editor` holds, with those of each; `None` when they are not the
/// partitions stored, or their rows lack a column of `t`. `refreshed`: when a partition was read, ISO text.
pub(crate) fn held(
    t: &Table,
    editor: &DataModelEditor<'_>,
    refreshed: impl Fn(&str) -> String,
) -> Result<Option<Vec<Held>>, String> {
    // (rows without a column the table has now, or with another one in its place, are read again)
    let there = editor.base().tables.iter().find(|x| x.name == t.name);
    if !there.is_some_and(|there| data_columns(t).all(|c| data_columns(there).any(|x| same(x, c)))) {
        return Ok(None);
    }
    let stored = editor.stored_partitions(&t.name).map_err(|e| e.to_string())?;
    let place = |p: &str| stored.iter().position(|(n, _)| n == p);
    let rows = |p: &str| {
        let of = place(p).and_then(|i| stored.get(i));
        of.and_then(|(_, n)| usize::try_from(*n).ok()).unwrap_or(0)
    };
    let mut held = declared(t, rows, refreshed).map_err(|e| format!("table '{}': {e}", t.name))?;
    held.sort_by_key(|h| place(&h.name));
    let all = held.len() == stored.len() && held.iter().all(|h| place(&h.name).is_some());
    Ok(all.then_some(held))
}

/// When a table's partition was read, by its FILETIME in the backup.
pub(crate) fn read_at(
    info: Option<&crate::refresh_info::RefreshInfo>,
    table: &str,
    partition: &str,
) -> String {
    let times = info.and_then(|i| i.table(table));
    let ticks = times
        .and_then(|x| x.partition(partition))
        .and_then(|p| p.refreshed);
    ticks
        .and_then(crate::refresh_info::filetime_iso)
        .unwrap_or_default()
}

/// The ranges and the rows the open project's `cache.abf` holds for each of `tables` whose definition is still the
/// one they were read by. A cache that does not read holds none: the ranges are read again.
pub(crate) fn of(s: &Session, model: &SemanticModel, tables: &[&Table]) -> Vec<(Vec<Held>, StoredTable)> {
    let Some(Source::Project { project, .. }) = &s.source else {
        return Vec::new();
    };
    if tables.is_empty() {
        return Vec::new();
    }
    let bytes = match &s.cache_abf {
        Some(_) => crate::cache_abf::read(s).ok().flatten(),
        None => bicraft_pbip::read_cache_abf(project).ok().flatten(),
    };
    let editor = bytes.and_then(|b| {
        // (the file, its backup and the columns read count with the rows of the session)
        let room = s
            .preview
            .memory_pool()
            .reserve(bicraft_mem::Class::Io, b.len())
            .ok()?;
        let editor = DataModelEditor::open(&b, &bicraft_pbix::DataModelLimits::default()).ok()?;
        Some((editor, room))
    });
    let Some((editor, _room)) = editor else {
        return Vec::new();
    };
    let info = crate::refresh_info::load(s);
    let one = |t: &&Table| -> Option<(Vec<Held>, StoredTable)> {
        let there = editor.base().tables.iter().find(|x| x.name == t.name)?;
        if query_print(editor.base(), there, true) != query_print(model, t, true) {
            return None;
        }
        let held = held(t, &editor, |p| read_at(info.as_deref(), &t.name, p)).ok()??;
        let columns = data_columns(t).map(|c| {
            let rows = editor.column_coded(&t.name, &c.name).ok()?;
            Some(StoredColumn::new(c.name.clone(), c.data_type, rows))
        });
        let columns: Vec<StoredColumn> = columns.collect::<Option<_>>()?;
        let table = StoredTable {
            name: t.name.clone(),
            fingerprint: 0,
            origin: crate::refresh::RANGES.into(),
            columns,
        };
        let rows = held.iter().fold(0usize, |a, h| a.saturating_add(h.rows));
        (rows == table.row_count()).then_some((held, table))
    };
    tables.iter().filter_map(one).collect()
}
