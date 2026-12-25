//! A mutable copy of the metadata rows with the few operations the structural writer needs:
//! find by ID or foreign key, delete, update, insert with the table's column set, allocate IDs.

use std::collections::{HashMap, HashSet};

use crate::Error;
use crate::input::{MetaRow, MetaValue, MetadataTables, Row, column_key};
use crate::row_shape::RowShape;
use crate::structural::data::StoragePlan;
use crate::structural::names;

/// `RefreshedTime` of objects never refreshed (system partitions, columns): 1699-12-31T00:00Z as
/// FILETIME ticks (the engine's DMVs show that date). Observed on every column and system
/// partition of the real file.
pub(crate) const NEVER: i64 = 31_240_512_000_000_000;

pub(crate) struct Store {
    /// Read by callers, changed here only: `places` and `shapes` follow it.
    pub(crate) t: MetadataTables,
    /// Where each object's row is, by table (its stored name) and ID.
    places: HashMap<String, HashMap<i64, usize>>,
    /// The `Column` rows of each table, by its ID: their IDs, in row order.
    columns_of: HashMap<i64, Vec<i64>>,
    /// The columns of the tables rows were added to.
    shapes: HashMap<String, RowShape>,
    /// The paths of `plan.add`, in lower case.
    new_paths: HashSet<String>,
    pub(crate) now: i64,
    max_id: i64,
    allocated: bool,
    pub(crate) plan: StoragePlan,
    /// Tables whose rows changed (for `ModifiedTime` bookkeeping by callers).
    pub(crate) touched_tables: HashSet<i64>,
}

impl Store {
    pub(crate) fn new(base: &MetadataTables, now: i64) -> Result<Self, Error> {
        let mut seen = HashSet::new();
        let mut max_id = 0i64;
        for (name, rows) in base.iter() {
            if name.eq_ignore_ascii_case("DBPROPERTIES") {
                continue;
            }
            for r in rows {
                if let Some(id) = Row(r).id() {
                    if !seen.insert(id) {
                        return Err(Error::Invalid(format!("object ID {id} is used twice")));
                    }
                    max_id = max_id.max(id);
                }
            }
        }
        if let Some(m) = base
            .rows("DBPROPERTIES")
            .iter()
            .find(|r| is_maxid(r))
            .and_then(|r| Row(r).int("VALUE"))
        {
            max_id = max_id.max(m);
        }
        let mut columns_of: HashMap<i64, Vec<i64>> = HashMap::new();
        for r in base.rows("Column").iter().map(Row) {
            if let (Some(table), Some(id)) = (r.int("TableID"), r.id()) {
                columns_of.entry(table).or_default().push(id);
            }
        }
        Ok(Self {
            columns_of,
            places: base
                .iter()
                .map(|(name, rows)| (name.to_string(), places(rows)))
                .collect(),
            shapes: HashMap::new(),
            new_paths: HashSet::new(),
            t: base.clone(),
            now,
            max_id,
            allocated: false,
            plan: StoragePlan::default(),
            touched_tables: HashSet::new(),
        })
    }

    pub(crate) fn alloc(&mut self) -> Result<i64, Error> {
        let id = self
            .max_id
            .checked_add(1)
            .ok_or_else(|| Error::Invalid("object IDs exhausted".into()))?;
        self.max_id = id;
        self.allocated = true;
        Ok(id)
    }

    /// The row of `table` with `ID` = `id`.
    pub(crate) fn row(&self, table: &str, id: i64) -> Option<Row<'_>> {
        if id == 0 {
            return None;
        }
        self.t.rows(table).get(self.place(table, id)?).map(Row)
    }

    /// The `Column` rows of the table `table_id`, in row order.
    pub(crate) fn columns_of(&self, table_id: i64) -> impl Iterator<Item = Row<'_>> {
        self.columns_of
            .get(&table_id)
            .into_iter()
            .flatten()
            .filter_map(|id| self.row("Column", *id))
    }

    /// Where the row of `table` with `ID` = `id` is.
    fn place(&self, table: &str, id: i64) -> Option<usize> {
        self.places.get(self.t.key(table)?)?.get(&id).copied()
    }

    /// An integer column of the row `table[id]`.
    pub(crate) fn int(&self, table: &str, id: i64, col: &str) -> Option<i64> {
        self.row(table, id).and_then(|r| r.int(col))
    }

    /// A non-zero reference held by `table[id].col`.
    pub(crate) fn reference(&self, table: &str, id: i64, col: &str) -> Option<i64> {
        self.row(table, id).and_then(|r| r.reference(col))
    }

    pub(crate) fn text(&self, table: &str, id: i64, col: &str) -> Option<String> {
        self.row(table, id)
            .and_then(|r| r.raw_text(col))
            .map(str::to_string)
    }

    /// IDs of the rows of `table` whose `col` equals `value`.
    pub(crate) fn ids_where(&self, table: &str, col: &str, value: i64) -> Vec<i64> {
        self.t
            .rows(table)
            .iter()
            .map(Row)
            .filter(|r| r.int(col) == Some(value))
            .filter_map(|r| r.id())
            .collect()
    }

    /// IDs of the rows of `table` matching `pred`.
    pub(crate) fn ids_matching(&self, table: &str, pred: impl Fn(Row<'_>) -> bool) -> Vec<i64> {
        self.t
            .rows(table)
            .iter()
            .map(Row)
            .filter(|r| pred(*r))
            .filter_map(|r| r.id())
            .collect()
    }

    /// Deletes the row of `table` with `ID` = `id` (no-op when absent).
    pub(crate) fn delete(&mut self, table: &str, id: i64) {
        let (Some(at), Some(key)) = (self.place(table, id), self.t.key(table).map(str::to_string)) else {
            return;
        };
        if let Some(rows) = self.t.rows_mut(&key)
            && at < rows.len()
        {
            let row = rows.remove(at);
            if key.eq_ignore_ascii_case("Column")
                && let Some(ids) = Row(&row).int("TableID").and_then(|t| self.columns_of.get_mut(&t))
            {
                ids.retain(|x| *x != id);
            }
            self.shapes.remove(&key);
            let left = places(rows);
            self.places.insert(key, left);
        }
    }

    /// Sets `col` of `table[id]` when the row has that column and the value differs. Returns
    /// whether something changed.
    pub(crate) fn set(&mut self, table: &str, id: i64, col: &str, v: MetaValue) -> bool {
        let Some(at) = self.place(table, id) else {
            return false;
        };
        let Some(row) = self.t.rows_mut(table).and_then(|rows| rows.get_mut(at)) else {
            return false;
        };
        let Some(key) = column_key(row, col).map(str::to_string) else {
            return false;
        };
        if row.get(&key) == Some(&v) {
            return false;
        }
        row.insert(key, v);
        if let Some(shape) = self.t.key(table).and_then(|k| self.shapes.get_mut(k)) {
            shape.changed(col);
        }
        true
    }

    /// Marks a user table changed: `ModifiedTime` and `StructureModifiedTime` become now.
    pub(crate) fn touch_table(&mut self, table_id: i64) {
        if self.touched_tables.insert(table_id) {
            let now = MetaValue::Integer(self.now);
            self.set("Table", table_id, "ModifiedTime", now.clone());
            self.set("Table", table_id, "StructureModifiedTime", now);
        }
    }

    /// Appends a row to `table`. When the table has rows, the new row takes exactly their
    /// columns: a cell for a column they lack is dropped if it is NULL and kept otherwise (the
    /// SQLite adapter then reports it), and a column the cells do not name gets the integer every
    /// existing row shares, else NULL. An empty table takes the cells as given.
    pub(crate) fn insert(&mut self, table: &str, cells: Vec<(&str, MetaValue)>) {
        let key = self.t.key(table).unwrap_or(table).to_string();
        let rows = self.t.rows(&key);
        let shape = self
            .shapes
            .entry(key.clone())
            .or_insert_with(|| RowShape::of(rows));
        let row = shape.row(rows, cells, |v| v, Some);
        shape.push(&row);
        if let Some(id) = Row(&row).id() {
            let at = rows.len();
            self.places
                .entry(key.clone())
                .or_default()
                .entry(id)
                .or_insert(at);
            if key.eq_ignore_ascii_case("Column")
                && let Some(table) = Row(&row).int("TableID")
            {
                self.columns_of.entry(table).or_default().push(id);
            }
        }
        self.t.push_row(&key, row);
    }

    // --- storage files and folders -----------------------------------------------------------

    /// The ABF logical path of a `StorageFile` row.
    pub(crate) fn file_path(&self, file_id: i64) -> Option<String> {
        let f = self.row("StorageFile", file_id)?;
        let name = f.raw_text("FileName")?;
        let folder = f
            .reference("StorageFolderID")
            .and_then(|id| self.text("StorageFolder", id, "Path"))
            .unwrap_or_default();
        Some(names::logical_path(&folder, name))
    }

    /// Deletes a `StorageFile` row and queues its ABF file for removal.
    pub(crate) fn drop_file(&mut self, file_id: i64) {
        if file_id == 0 {
            return;
        }
        if let Some(path) = self.file_path(file_id)
            && !self.plan.remove.contains(&path)
        {
            self.plan.remove.push(path);
        }
        self.delete("StorageFile", file_id);
    }

    /// Deletes the file referenced by `table[id].col` (a `StorageFileID`).
    pub(crate) fn drop_file_of(&mut self, table: &str, id: i64, col: &str) {
        if let Some(f) = self.reference(table, id, col) {
            self.drop_file(f);
        }
    }

    /// Deletes every `StorageFile` owned by `owner` (any owner type).
    pub(crate) fn drop_files_owned_by(&mut self, owner: i64) {
        for f in self.ids_where("StorageFile", "OwnerID", owner) {
            self.drop_file(f);
        }
    }

    /// Deletes a `StorageFolder` row and every file stored in it.
    pub(crate) fn drop_folder(&mut self, folder_id: i64) {
        if folder_id == 0 {
            return;
        }
        for f in self.ids_where("StorageFile", "StorageFolderID", folder_id) {
            self.drop_file(f);
        }
        self.delete("StorageFolder", folder_id);
    }

    /// Inserts a `StorageFolder` row; returns its ID.
    pub(crate) fn new_folder(&mut self, owner: i64, owner_type: i64, path: &str) -> Result<i64, Error> {
        let id = self.alloc()?;
        self.insert(
            "StorageFolder",
            vec![
                ("ID", id.into()),
                ("OwnerID", owner.into()),
                ("OwnerType", owner_type.into()),
                ("Path", path.into()),
            ],
        );
        Ok(id)
    }

    /// Inserts a `StorageFile` row for `bytes` and queues the file; returns the row ID.
    pub(crate) fn new_file(
        &mut self,
        owner: i64,
        owner_type: i64,
        folder_id: i64,
        name: &str,
        bytes: crate::structural::data::FileBytes,
    ) -> Result<i64, Error> {
        let folder = self
            .text("StorageFolder", folder_id, "Path")
            .ok_or_else(|| Error::Invalid(format!("storage folder {folder_id} is missing")))?;
        let path = names::logical_path(&folder, name);
        if !self.new_paths.insert(path.to_ascii_lowercase()) {
            return Err(Error::Invalid(format!("two new files share the path `{path}`")));
        }
        let id = self.alloc()?;
        self.insert(
            "StorageFile",
            vec![
                ("ID", id.into()),
                ("OwnerID", owner.into()),
                ("OwnerType", owner_type.into()),
                ("StorageFolderID", folder_id.into()),
                ("FileName", name.into()),
            ],
        );
        self.plan
            .add
            .push(crate::structural::data::FileToWrite { path, bytes });
        Ok(id)
    }

    /// Deletes the rows that hang off object (`kind`, `id`) through `ObjectType`/`ObjectID`.
    pub(crate) fn drop_dependents(&mut self, kind: i64, id: i64) {
        for table in [
            "Annotation",
            "ExtendedProperty",
            "ChangedProperty",
            "ObjectTranslation",
            "ExcludedArtifact",
        ] {
            for d in self.ids_matching(table, |r| {
                r.int("ObjectType") == Some(kind) && r.int("ObjectID") == Some(id)
            }) {
                self.delete(table, d);
            }
        }
    }

    /// The final rows: `DBPROPERTIES.MAXID` raised to the last allocated ID.
    pub(crate) fn finish(mut self) -> (MetadataTables, StoragePlan) {
        if self.allocated
            && let Some(rows) = self.t.rows_mut("DBPROPERTIES")
            && let Some(row) = rows.iter_mut().find(|r| is_maxid(r))
        {
            let key = column_key(row, "VALUE").unwrap_or("VALUE").to_string();
            row.insert(key, MetaValue::Integer(self.max_id));
        }
        (self.t, self.plan)
    }
}

fn is_maxid(r: &MetaRow) -> bool {
    Row(r)
        .text("NAME")
        .is_some_and(|n| n.eq_ignore_ascii_case("MAXID"))
}

/// Where the row of each ID is among `rows`.
fn places(rows: &[MetaRow]) -> HashMap<i64, usize> {
    let mut out = HashMap::with_capacity(rows.len());
    for (at, r) in rows.iter().enumerate() {
        if let Some(id) = Row(r).id() {
            out.entry(id).or_insert(at);
        }
    }
    out
}
