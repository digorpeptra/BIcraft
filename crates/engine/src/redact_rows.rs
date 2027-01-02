//! The stored rows of a redacted copy (`file.redact`): which rows a project's copy gets, and the
//! search of the written ones.
//!
//! Role: copy table (import-mode)
//!
//! A project may keep its rows twice: Desktop's `.pbi/cache.abf`, and those BIcraft read since
//! (`.pbi/bicraft-data.bin`, [`crate::kept_rows`]). The copy has, for each table, the newest ones, as the
//! project shows them. A table whose newest rows are no longer those of its definition is written
//! without rows: the cache's are older, and may hold rows deleted since.

use std::sync::{Mutex, PoisonError};

use bicraft_model::SemanticModel;
use bicraft_vertipaq::CellValue;

use crate::preview::store::VertipaqStore;
use crate::{Session, Source};

/// Most rows of a column read to be searched.
const MAX_SEARCHED_ROWS: usize = 2_000_000_000;

/// A project's rows as a `DataModel`, before anything is replaced.
pub(crate) struct Rows {
    pub bytes: Vec<u8>,
    /// The model they are written under.
    pub model: SemanticModel,
    /// The tables written without rows.
    pub without: Vec<String>,
}

/// The newest rows of the project open in `s`, whose model is `model`; `None`: it has none.
pub(crate) fn newest(s: &Session, model: &SemanticModel) -> Result<Option<Rows>, String> {
    let Some(Source::Project { project, .. }) = &s.source else {
        return Ok(None);
    };
    let cache = bicraft_pbip::read_cache_abf(project).map_err(|e| e.to_string())?;
    let kept = match crate::kept_rows::Kept::of(s, model, true) {
        Ok(k) => k.filter(|k| k.is_newest()),
        // rows deleted since the cache are only known from what does not read
        Err(_) if crate::refresh::active_snapshot(s).is_some() => {
            return Err(
                "the rows of the last refresh cannot be read, and .pbi/cache.abf has older ones".into(),
            );
        }
        Err(_) => None,
    };
    // the tables given another query since the cache: its rows of them are none of theirs
    let view = crate::newest_rows::of(s).and_then(|n| n.view.clone());
    let other = |t: &bicraft_model::Table| {
        let lower = t.name.to_lowercase();
        let query = t.partitions.iter().all(|p| crate::mquery::is_m(&p.source_type));
        query
            && !kept.as_ref().is_some_and(|k| k.has(t))
            && view
                .as_ref()
                .is_some_and(|v| v.defined.contains(&lower) || v.incomplete.contains(&lower))
    };
    if cache.is_none() && kept.is_none() {
        return Ok(None);
    }
    if kept.is_none() && view.is_none() {
        return Ok(cache.map(|bytes| Rows {
            bytes,
            model: model.clone(),
            without: Vec::new(),
        }));
    }
    let shaped = kept.as_ref().map_or_else(|| model.clone(), |k| k.shaped(model));
    let mut without = kept.as_ref().map_or_else(Vec::new, |k| k.outdated(model));
    // (a query over files or a source is not run for a copy)
    for t in shaped.tables.iter().filter(|t| other(t)) {
        if !without.contains(&t.name) && !crate::kept_data::runs_by_itself(s, t) {
            without.push(t.name.clone());
        }
    }
    // no rows, whatever the cache has
    let mut read = shaped.clone();
    for t in read.tables.iter_mut().filter(|t| without.contains(&t.name)) {
        let empty = crate::pbix_new::empty_table_query(t);
        for p in &mut t.partitions {
            p.source_type = "m".into();
            p.expression = Some(empty.clone());
        }
    }
    let cached = cache
        .as_deref()
        .and_then(|c| bicraft_pbix::read_data_model(c).ok());
    let left = Mutex::new(Vec::new());
    let (bytes, without) = match (cache, cached) {
        (Some(cache), Some(cached)) => {
            let read = crate::newest_rows::aligned(&read, &cached);
            // a table the last refresh did not read has the cache's rows
            let held = |n: &str| cached.tables.iter().any(|t| t.name == n);
            let stored = read
                .tables
                .iter()
                .filter(|t| t.partitions.iter().all(|p| crate::mquery::is_m(&p.source_type)))
                .filter(|t| held(&t.name) && !without.contains(&t.name) && !other(t))
                .filter(|t| !kept.as_ref().is_some_and(|k| k.has(t)))
                .map(|t| t.name.clone());
            let ld = crate::pbix_struct::Load {
                pool: Some(s.preview.memory_pool()),
                stored: stored.collect(),
                kept,
                left: Some(&left),
                ..crate::pbix_struct::Load::files(None)
            };
            let part = bicraft_opc::Part::new(bicraft_pbix::DATA_MODEL, cache, true);
            (crate::pbix_struct::written_part(&part, &read, &ld)?, without)
        }
        // no cache, or one that does not read
        _ => {
            let (bytes, emptied) = crate::pbix_new::data_model(&read, None, kept, None, None, true)?;
            let mut all = without;
            all.extend(emptied);
            (bytes, all)
        }
    };
    // what is computed from other rows and cannot be computed again still says the older ones
    let left = left.into_inner().unwrap_or_else(PoisonError::into_inner);
    if !left.is_empty() {
        let names: Vec<&str> = left.iter().map(|l| l.table.as_str()).collect();
        return Err(format!(
            "the calculated columns or tables of {} cannot be computed over the newest rows",
            crate::kept_rows::named(&names)
        ));
    }
    let bytes = bytes
        .into_vec()
        .map_err(|e| format!("the rows cannot be read back: {e}"))?;
    Ok(Some(Rows {
        bytes,
        model: shaped,
        without,
    }))
}

/// The columns of `model` whose dictionary, in the `DataModel` `part`, holds a text that no row has
/// any more: (table, column).
pub(crate) fn unused_texts(
    part: &bicraft_opc::Part,
    model: &SemanticModel,
) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let store = crate::preview::open_part(part)?;
    texts(&store, model, &mut |table, column, _, unused| {
        let this = (table.to_string(), column.to_string());
        if unused && out.last() != Some(&this) {
            out.push(this);
        }
        Ok(())
    })?;
    Ok(out)
}

/// The texts of a column given at once, in bytes: a little more than that.
const PIECE: usize = 4 << 20;

/// Takes a stored column, in one or several pieces: its table, its name, its texts, whether some are of no row.
type Column<'a> = dyn FnMut(&str, &str, &str, bool) -> Result<(), String> + 'a;

/// Each stored column that holds texts, through `f`: its table, its name, the texts of its
/// dictionary (one a line) and whether some are of no row.
pub(crate) fn texts(store: &VertipaqStore, model: &SemanticModel, f: &mut Column<'_>) -> Result<(), String> {
    for t in model.tables.iter().filter(|t| store.has_table(&t.name)) {
        for c in t.columns.iter().filter(|c| !c.is_row_number()) {
            if !matches!(
                c.data_type,
                bicraft_model::DataType::String | bicraft_model::DataType::Variant
            ) {
                continue;
            }
            // (a column added since the rows were stored has none)
            let data = match store.column_unsettled(&t.name, &c.name, MAX_SEARCHED_ROWS) {
                Ok(d) => d,
                Err(crate::preview::store::Miss::Unavailable(_)) => continue,
                Err(crate::preview::store::Miss::Error(e)) => {
                    return Err(format!("'{}'[{}]: {e}", t.name, c.name));
                }
            };
            let first = data.rows_of_codes();
            let unused = data
                .values
                .iter()
                .enumerate()
                .filter(|(_, v)| matches!(v, CellValue::Text(_)))
                .any(|(i, _)| first.as_ref().is_some_and(|f| f.get(i) == Some(&u32::MAX)));
            // (a text is never cut: what is looked for in it is whole)
            let mut all = String::new();
            for v in data.values.iter() {
                if let CellValue::Text(s) = v {
                    all.push_str(s);
                    all.push('\n');
                }
                if all.len() >= PIECE {
                    f(&t.name, &c.name, &all, unused)?;
                    all.clear();
                }
            }
            f(&t.name, &c.name, &all, unused)?;
        }
    }
    store.part_settled()
}

/// The texts of a backup's metadata database, by table. Those the model holds are searched with it;
/// here is every other record too.
pub(crate) fn metadata_texts(abf: &[u8]) -> Result<Vec<(String, String)>, String> {
    let abf = bicraft_abf::Abf::parse(abf).map_err(|e| e.to_string())?;
    let db = abf.metadata_sqlitedb().ok_or("no metadata.sqlitedb")?;
    let db = bicraft_sqlite::Database::from_bytes(db).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for t in db.tables() {
        for row in db.rows(&t.name).map_err(|e| e.to_string())? {
            let row = row.map_err(|e| e.to_string())?;
            for v in row.values {
                if let bicraft_sqlite::Value::Text(s) = v {
                    out.push((t.name.clone(), s));
                }
            }
        }
    }
    Ok(out)
}
