//! The relationship indexes that a backup holds ([MS-XLDM] §2.4.3; docs/formats/abf.md, `R$` tables): for each data id
//! of the many side's column, the row of the other table with the same key. A question that crosses a relationship between
//! texts reads a few MiB here, where matching the keys reads both dictionaries and hashes every text.
//!
//! An index says what the keys were when the file was written, by the language of the model it was written with: it
//! is asked for by the columns of the same backup ([`super::Codes::origin`]) and that language, or it says nothing.
//!
//! Role: read relationship column

use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use bicraft_vertipaq::{EncodingKind, Limits, parse_idfmeta};

use super::{Miss, SqlRow, VertipaqStore, by_id, decode_parallel, int, text};

/// Where the index of a relationship is: `(.idf, .idfmeta)`.
type Place = (Range<usize>, Range<usize>);

/// The indexes of a backup.
#[derive(Debug, Default)]
pub(super) struct Joins {
    /// The language of its model.
    culture: Option<String>,
    /// By the columns it goes from and to ([`super::ColumnLoc::id`]).
    places: HashMap<(u64, u64), Place>,
    /// Those read before they are asked for ([`VertipaqStore::read_join`]).
    read: Mutex<HashMap<(u64, u64), Vec<u32>>>,
}

/// The rows of the metadata that say where they are.
pub(super) struct Told<'t> {
    pub models: &'t [SqlRow],
    pub relationships: &'t [SqlRow],
    pub storages: &'t [SqlRow],
    pub indexes: &'t [SqlRow],
    pub columns: &'t [SqlRow],
}

impl Told<'_> {
    /// The indexes whose columns are at `ids` (by their `Column.ID`) and whose one partition `part` gives, by
    /// their `ColumnStorage.ID`.
    pub fn joins(&self, ids: &HashMap<i64, u64>, part: impl Fn(i64) -> Option<Place>) -> Joins {
        let culture = match self.models {
            [model] => text(model, "Culture").map(str::to_string),
            _ => return Joins::default(),
        };
        let (storages, indexes) = (by_id(self.storages), by_id(self.indexes));
        let columns = self.columns.iter().filter(|c| int(c, "Type") != Some(3));
        let by_table: HashMap<i64, &SqlRow> = columns.filter_map(|c| Some((int(c, "TableID")?, c))).collect();
        let place = |r: &SqlRow| -> Option<((u64, u64), Place)> {
            // (1: one row of the other table at most has a key)
            (int(r, "ToCardinality")? == 1).then_some(())?;
            let from = ids.get(&int(r, "FromColumnID")?)?;
            let to = ids.get(&int(r, "ToColumnID")?)?;
            let storage = storages.get(&int(r, "RelationshipStorageID")?)?;
            let index = indexes.get(&int(storage, "RelationshipIndexStorageID")?)?;
            let table = int(index, "SystemTableID").filter(|t| *t != 0)?;
            let column = by_table.get(&table).filter(|c| {
                let name = text(c, "ExplicitName").or_else(|| text(c, "InferredName"));
                name == Some("INDEX")
            })?;
            Some(((*from, *to), part(int(column, "ColumnStorageID")?)?))
        };
        Joins {
            culture,
            places: self.relationships.iter().filter_map(place).collect(),
            read: Mutex::default(),
        }
    }
}

impl VertipaqStore {
    /// For each data id of the column `from` of the backup, the row of the column `to` that has its key, from 1 on; 0:
    /// none has. `None`: the backup has no such index for a model of the language `culture`, or it cannot be read.
    pub fn joined_rows(&self, from: u64, to: u64, culture: Option<&str>) -> Option<Vec<u32>> {
        if self.joins.culture.as_deref() != culture {
            return None;
        }
        let mut read = self.joins.read.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(rows) = read.remove(&(from, to)) {
            return Some(rows);
        }
        drop(read);
        self.rows_joined((from, to))
    }

    /// Reads the index of the relationship between two columns, `(table, column)` each, for the question that is about to ask
    /// for it.
    pub fn read_join(&self, from: &(String, String), to: &(String, String)) {
        let id = |(table, column): &(String, String)| {
            let loc = self.columns.get(&(table.to_lowercase(), column.to_lowercase()));
            // (numbers on a line over their ids are matched as fast)
            loc.filter(|l| l.encoding.kind == EncodingKind::Hash)
                .map(|l| l.id)
        };
        if let Some(of) = id(from).zip(id(to))
            && let Some(rows) = self.rows_joined(of)
        {
            let mut read = self.joins.read.lock().unwrap_or_else(PoisonError::into_inner);
            read.insert(of, rows);
        }
    }

    /// Lets go of the indexes read and not asked for: the question has its columns.
    pub fn forget_joins(&self) {
        let mut read = self.joins.read.lock().unwrap_or_else(PoisonError::into_inner);
        read.clear();
    }

    fn rows_joined(&self, of: (u64, u64)) -> Option<Vec<u32>> {
        let (idf, meta) = self.joins.places.get(&of)?;
        let error = |e: bicraft_vertipaq::Error| Miss::Error(e.to_string());
        let meta = self.read(meta, |b| parse_idfmeta(b).map_err(error)).ok()?;
        // (a row is written one more than it is, 0 being none, where the first run says so: docs/formats/vertipaq.md)
        if meta.segments.iter().any(|s| s.first_run_value != u32::MAX) {
            return None;
        }
        let rows = self.read(idf, |b| decode_parallel(b, &meta, &Limits::default()));
        bicraft_env::timings::mark("relationship: index read");
        rows.ok()
    }
}

/// [`Joins`], shared by the stores of one backup.
pub(super) type Shared = Arc<Joins>;
