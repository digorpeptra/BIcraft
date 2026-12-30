//! A PBIX built without an existing `DataModel` (M5): `file.save_as` / `file.convert` /
//! `bicraft-cli convert` to `.pbix` from a new model (`model.new`, `project.new`), a `model.bim`, a
//! PBIT, or a PBIP project without `.pbi/cache.abf`.
//!
//! The model-level part of the model becomes the image of a brand-new database
//! (`bicraft_pbix::fresh`); then the structural save of `crate::pbix_struct` adds every table
//! with its data, exactly as when tables are added to an existing PBIX: M partitions run in
//! bicraft's Power Query evaluator (files only under the session's `data_root`), DAX literal
//! and calculated tables and calculated columns in the DAX evaluator. The rows a project keeps from
//! its last refresh (`crate::refresh`) are written as they are. A table whose source
//! bicraft cannot run (an external connector: SQL, web, …) is refused with its name, unless
//! `empty_tables` asks for it to be written without rows (Desktop fills it on the next refresh).
//! See `docs/formats/datamodel-fresh.md`.

use std::path::Path;
use std::sync::Arc;

use bicraft_model::{Column, DataType, SemanticModel, Table};
use bicraft_opc::{FileBytes, Part};

/// The `DataModel` part of `model`, built from scratch. `root`: the folder Power Query sources
/// may read. `kept`: the rows a project keeps from its last refresh, written as they are; `read`: those imports
/// read ([`crate::pbix_struct::Load::read`]); `told`: who is told how far it is.
/// `empty_tables`: write the tables whose source bicraft cannot run without rows
/// instead of refusing them; their names are returned (with the DirectQuery tables), in model
/// order.
pub(crate) fn data_model(
    model: &SemanticModel,
    root: Option<&Path>,
    kept: Option<Arc<crate::kept_rows::Kept>>,
    read: Option<(&crate::read_rows::ReadRows, &crate::source_settings::UserPrivacy)>,
    told: Option<crate::Teller>,
    empty_tables: bool,
) -> Result<(FileBytes, Vec<String>), String> {
    let model = bicraft_pbix::fresh::with_model_name(model);
    // a DirectQuery table holds no imported rows: it is always written without them
    let (write, direct) = without_rows(&model);
    let now = filetime_now()?;
    // the default measure is named once the tables are there, by the save below
    let mut first = model.clone();
    first.extra.shift_remove("defaultMeasure");
    let empty = bicraft_pbix::fresh::empty_data_model_at(&first, now)
        .map_err(|e| format!("the new DataModel cannot be written: {e}"))?;
    let empty = Part::new(bicraft_pbix::DATA_MODEL, empty, true);
    // a source that cannot run is found by running it, as the table is written: its query stays
    let unrun = std::sync::Mutex::new(Vec::new());
    let ld = crate::pbix_struct::Load {
        emptied: empty_tables.then_some(&unrun),
        kept,
        read,
        told,
        ..crate::pbix_struct::Load::files(root)
    };
    let mut part = crate::pbix_struct::written_part(&empty, &write, &ld)?;
    if !direct.is_empty() {
        let bytes = part
            .into_vec()
            .map_err(|e| format!("the new DataModel cannot be read back: {e}"))?;
        part = restore_queries(&bytes, &model, &direct)?.into();
    }
    let unrun = unrun
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let emptied = model
        .tables
        .iter()
        .filter(|t| direct.contains(&t.name) || unrun.contains(&t.name))
        .map(|t| t.name.clone())
        .collect();
    Ok((part, emptied))
}

/// Windows FILETIME ticks now.
pub(crate) fn filetime_now() -> Result<i64, String> {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "the system clock is before 1970".to_string())?;
    i64::try_from(since.as_nanos() / 100)
        .ok()
        .and_then(|t| t.checked_add(116_444_736_000_000_000))
        .ok_or_else(|| "clock overflow".to_string())
}

/// The M type name of a column for an empty `#table`.
fn m_type(t: DataType) -> &'static str {
    match t {
        DataType::Int64 => "Int64.Type",
        DataType::Double => "number",
        DataType::Decimal => "Currency.Type",
        DataType::DateTime => "datetime",
        DataType::Boolean => "logical",
        DataType::Binary => "binary",
        _ => "text",
    }
}

/// An empty, typed `#table` with the data columns of `t` (by source column).
pub(crate) fn empty_table_query(t: &Table) -> String {
    let cols: Vec<String> = t
        .columns
        .iter()
        .filter(|c: &&Column| c.expression.is_none())
        .map(|c| {
            let name = c.source_column.as_deref().unwrap_or(&c.name);
            format!(
                "{} = {}",
                bicraft_mlang::quoted_identifier(name),
                m_type(c.data_type)
            )
        })
        .collect();
    format!("#table(type table [{}], {{}})", cols.join(", "))
}

/// `model` with every DirectQuery table given an empty literal source (so it is written without
/// rows), and those tables' names.
fn without_rows(model: &SemanticModel) -> (SemanticModel, Vec<String>) {
    let mut m = model.clone();
    let mut names = Vec::new();
    for t in &mut m.tables {
        if crate::storage_mode::is_direct_query(model, t) {
            let query = empty_table_query(t);
            if let Some(p) = t.partitions.first_mut() {
                p.expression = Some(query);
            }
            names.push(t.name.clone());
        }
    }
    (m, names)
}

/// Puts the original M queries of `tables` back into the written `DataModel` (they were
/// written with an empty literal source).
fn restore_queries(part: &[u8], model: &SemanticModel, tables: &[String]) -> Result<Vec<u8>, String> {
    let queries: Vec<(String, String)> = tables
        .iter()
        .filter_map(|name| {
            let t = model.tables.iter().find(|t| &t.name == name)?;
            let q = t.partitions.first()?.expression.clone()?;
            Some((name.clone(), q))
        })
        .collect();
    bicraft_pbix::fresh::set_partition_queries(part, &queries)
        .map_err(|e| format!("the source queries of the empty tables cannot be written: {e}"))
}
