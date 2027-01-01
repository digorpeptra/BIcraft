//! Structural model edits of a PBIX `DataModel`: tables, columns and relationships added,
//! removed, renamed or given new data, written with their VertiPaq storage.
//!
//! [`DataModelEditor::open`] decompresses the part once. [`DataModelEditor::changes`] diffs an
//! edited model against the stored one ([`Changes`]); the caller supplies the values of every
//! new table and column ([`StructuralData`]) and [`DataModelEditor::write`] produces the new
//! part:
//!
//! 1. Values are encoded with `bicraft-vertipaq` (dictionary or value encoding, `.idf`,
//!    `.idfmeta`, `.hidx`), with the `H$` attribute hierarchy of each column and the `R$` index
//!    of each new relationship (keys read from the new values or decoded from the backup).
//! 2. `bicraft-metadata` writes the storage rows (`write_structural_sqlitedb_renamed_at`),
//!    renames first, and lists the ABF files to remove and add.
//! 3. A table whose partition changed (new data for an existing table) is replaced in two
//!    stages: removed with the relationships that touch it, then added back with the same
//!    name, lineage tags, measures and relationships.
//! 4. The ABF is re-packed (`AbfWriter`), re-compressed like the original part and read back.
//!
//! Without structural changes, [`DataModelEditor::write`] is the metadata-only writer.
//! See `docs/formats/pbix-package.md`, "Structural saves".

mod early;
mod keys;
mod settle;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bicraft_env::aside::{FileBytes, Growing, SetAside};
use bicraft_metadata as md;
use bicraft_metadata::{MetaRow, MetaValue, MetadataTables};
use bicraft_model::{Column, DataType, Relationship, SemanticModel, Table};
use bicraft_vertipaq::encode::{
    DEFAULT_SEGMENT_ROWS, EncodeOptions, EncodingRequest, encode_aside, encode_rows, far_apart,
};
use bicraft_vertipaq::system::{
    AttributeHierarchy, AttributeHierarchyOptions, Collation, TextStorage, UserHierarchyLevel,
    are_numbers_alike, build_attribute_hierarchy_with, build_ordered_hierarchy, build_text_hierarchy,
    build_user_hierarchy, number_members, text_places,
};
use bicraft_vertipaq::{
    CellRef, CellValue, CodedColumn, Codes, ColumnEncoding, Dictionary, EncodingKind, FIRST_DATA_ID,
    FromKeys, LogicalType, NULL_DATA_ID, NumberPlaces, StorageType, StoredDictionary, TextPool, ToRows,
    build_index_of, convert, decode_data_ids, dictionary_holds, distinct_ids_to_values, encode_row_number,
    ids_to_values, parse_dictionary, parse_idfmeta, some_values,
};
use serde::Serialize;

use self::keys::{Keys, UniqueRows};
use crate::metadata_save::{Edits, StoredModel, unread};
use crate::{DataModelLimits, Error, decompress_data_model, metadata_error};

pub use bicraft_metadata::user_hierarchies;
pub use bicraft_vertipaq::CellValue as Cell;
pub use early::EncodedTable;
pub use settle::{same_rows, settled};

/// Most rows of one table written by a structural save: the format's limit
/// ([`bicraft_vertipaq::MAX_TABLE_ROWS`]). The memory a table takes is bounded by the caller's
/// memory limit and by the decode limits, not by this count.
pub const MAX_ROWS: usize = bicraft_vertipaq::MAX_TABLE_ROWS as usize;

/// Values of one column of a new (or replaced) table, one per row, held as distinct values and
/// row codes ([`CodedColumn`]).
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnValues {
    pub name: String,
    pub values: CodedColumn,
}

impl ColumnValues {
    /// A column from one value per row.
    pub fn new(name: impl Into<String>, values: Vec<CellValue>) -> Result<Self, Error> {
        Ok(ColumnValues {
            name: name.into(),
            values: CodedColumn::from_values(values).map_err(|e| structural(e.to_string()))?,
        })
    }
}

/// Values of every column of a new or replaced table (the row-number column excluded).
#[derive(Debug, Clone, PartialEq)]
pub struct TableValues {
    pub name: String,
    pub columns: Vec<ColumnValues>,
}

/// Values of a new column of an existing table, one per stored row.
#[derive(Debug, Clone, PartialEq)]
pub struct NewColumnValues {
    pub table: String,
    pub column: String,
    pub values: CodedColumn,
}

/// The data a structural write needs: see [`Changes::tables_needing_data`] and
/// [`Changes::added_columns`].
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StructuralData {
    pub tables: Vec<TableValues>,
    pub columns: Vec<NewColumnValues>,
    /// New values of kept columns of tables that keep their rows ([`Changes::redefined_columns`],
    /// and those whose values another change moves): their storage alone is written again, with the
    /// relationships and user hierarchies over them.
    pub replaced_columns: Vec<NewColumnValues>,
}

/// Rows of each partition of a new or replaced table of several partitions (model order): the
/// values of its [`TableValues`] are those partitions' rows concatenated. A table of one needs it only
/// to say when its rows were read. See
/// [`DataModelEditor::write_partitioned`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PartitionRows {
    pub table: String,
    pub rows: Vec<u64>,
    /// When each partition's rows were read (FILETIME ticks); `None`, or none given: by this
    /// write.
    pub refreshed: Vec<Option<i64>>,
}

/// Structural differences between the stored model and an edited one. Names are the edited
/// model's, except for removals (the stored names).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Changes {
    pub added_tables: Vec<String>,
    pub removed_tables: Vec<String>,
    /// Existing tables whose partitions changed: their data is replaced.
    pub replaced_tables: Vec<String>,
    /// (old, new).
    pub renamed_tables: Vec<(String, String)>,
    /// (table, column) of kept tables.
    pub added_columns: Vec<(String, String)>,
    pub removed_columns: Vec<(String, String)>,
    /// (table, column) of kept tables: columns whose definition is not the stored one (the
    /// expression, the data type, the source column, whether they are available in MDX). They need
    /// values, given as [`StructuralData::replaced_columns`].
    pub redefined_columns: Vec<(String, String)>,
    /// (table, old column name, new column name), the table by its new name.
    pub renamed_columns: Vec<(String, String, String)>,
    pub added_relationships: Vec<String>,
    pub removed_relationships: Vec<String>,
    /// (table, hierarchy) of user hierarchies added to new or kept tables, or restructured
    /// (levels changed: also in `removed_hierarchies`).
    pub added_hierarchies: Vec<(String, String)>,
    /// (table, hierarchy) of kept tables, the table by its new name.
    pub removed_hierarchies: Vec<(String, String)>,
}

impl Changes {
    /// No structural change: a metadata-only save.
    pub fn is_empty(&self) -> bool {
        self.added_tables.is_empty()
            && self.removed_tables.is_empty()
            && self.replaced_tables.is_empty()
            && self.renamed_tables.is_empty()
            && self.added_columns.is_empty()
            && self.removed_columns.is_empty()
            && self.redefined_columns.is_empty()
            && self.renamed_columns.is_empty()
            && self.added_relationships.is_empty()
            && self.removed_relationships.is_empty()
            && self.added_hierarchies.is_empty()
            && self.removed_hierarchies.is_empty()
    }

    /// Tables whose every column needs values: added and replaced ones.
    pub fn tables_needing_data(&self) -> impl Iterator<Item = &String> {
        self.added_tables.iter().chain(&self.replaced_tables)
    }
}

/// The stored `DataModel` part.
enum Stored<'s> {
    /// Its backup, decompressed.
    Whole {
        info: bicraft_xpress9::DataModelInfo,
        abf: Vec<u8>,
        /// Its files, read once for every question.
        list: bicraft_abf::AbfList,
        base: Box<SemanticModel>,
    },
    /// Read where it is.
    Ranged(Box<StoredModel<'s>>),
}

/// The files of the stored backup, for one write or one read.
enum Original<'s> {
    Whole(Box<bicraft_abf::Abf<'s>>),
    Ranged(&'s StoredModel<'s>),
}

impl Stored<'_> {
    fn original(&self) -> Original<'_> {
        match self {
            Stored::Whole { abf, list, .. } => Original::Whole(Box::new(bicraft_abf::Abf::listed(abf, list))),
            Stored::Ranged(m) => Original::Ranged(m),
        }
    }
}

impl<'s> Original<'s> {
    fn sqlitedb(&self) -> Result<&'s [u8], Error> {
        match self {
            Original::Whole(abf) => abf.metadata_sqlitedb().ok_or(Error::NoMetadata),
            Original::Ranged(m) => Ok(m.sqlitedb()),
        }
    }

    fn read(&self, path: &str) -> Option<Cow<'s, [u8]>> {
        match self {
            Original::Whole(abf) => abf.read(path).map(Cow::Borrowed),
            Original::Ranged(m) => m.file(path).map(Cow::Owned),
        }
    }

    fn size(&self, path: &str) -> Option<usize> {
        match self {
            Original::Whole(abf) => abf.read(path).map(<[u8]>::len),
            Original::Ranged(m) => m.size(path),
        }
    }
}

/// The stored model with the texts it is taken to have, and these: (table, text).
type Restated = (Box<SemanticModel>, Vec<(String, String)>);

/// A stored `DataModel` part, ready for structural writes.
pub struct DataModelEditor<'s> {
    stored: Stored<'s>,
    /// Rows per segment of the columns written ([`DataModelEditor::with_segment_rows`]).
    segment_rows: u64,
    /// [`DataModelEditor::with_encoding_room`].
    encoding_room: usize,
    /// [`DataModelEditor::with_count`].
    count: Option<Count<'s>>,
    /// [`DataModelEditor::with_encoded`].
    encoded: Vec<EncodedTable>,
    /// [`DataModelEditor::with_set_aside`].
    aside: Option<Arc<SetAside>>,
    /// The bytes of the new part that stay in memory all the same.
    part_held: usize,
    /// [`DataModelEditor::with_restated`]: the stored model with the new texts, and them.
    restated: Option<Restated>,
    /// The metadata as stored, read when first asked for: what follows asks once for each column.
    tables: OnceLock<MetadataTables>,
}

#[cfg(test)]
thread_local! {
    /// The times the stored metadata was read for a question about the rows.
    static METADATA_READS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Told of each column of a table the editor writes again without being given its rows (table, column,
/// values), before it is encoded: an error refuses the write.
pub type Count<'s> = &'s (dyn Fn(&str, &str, Again<'_>) -> Result<(), String> + Sync + 's);

/// A stored column written again, to be counted before it is read, then as it is.
#[derive(Debug, Clone, Copy)]
pub enum Again<'a> {
    /// Its rows, as the metadata says.
    Rows(u64),
    Read(&'a CodedColumn),
}

/// Bytes of the backup `part` decompresses to, as its framing declares them, read without decoding it.
pub fn backup_size(part: &[u8]) -> Result<u64, Error> {
    let info = bicraft_xpress9::inspect_datamodel(part)?;
    Ok(match info.layout {
        bicraft_xpress9::Layout::Uncompressed => part.len() as u64,
        _ => info.total_uncompressed,
    })
}

fn eq(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn find<'a, T>(items: &'a [T], name: &str, get: impl Fn(&T) -> &str) -> Option<&'a T> {
    items
        .iter()
        .find(|x| get(x) == name)
        .or_else(|| items.iter().find(|x| eq(get(x), name)))
}

fn structural(msg: impl Into<String>) -> Error {
    Error::Structural(msg.into())
}

/// Refusals of the structural metadata writer, listed.
fn structural_error(e: md::Error) -> Error {
    match e {
        md::Error::UnsupportedChange(list) => Error::Structural(
            list.iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; "),
        ),
        other => Error::Metadata(other),
    }
}

/// The stored table an edited table stands for: same name, else the same lineage tag (a rename).
fn base_table<'a>(base: &'a SemanticModel, model: &SemanticModel, t: &Table) -> Option<&'a Table> {
    if let Some(b) = find(&base.tables, &t.name, |x| &x.name) {
        // A stored table with this name, unless it was renamed away and another took the name.
        let another = |list: &[Table], tag: &Option<String>| {
            tag.is_some() && list.iter().any(|o| !std::ptr::eq(o, t) && o.lineage_tag == *tag)
        };
        let renamed_away = b.lineage_tag != t.lineage_tag
            && (another(&model.tables, &b.lineage_tag) || another(&base.tables, &t.lineage_tag));
        if !renamed_away {
            return Some(b);
        }
    }
    let tag = t.lineage_tag.as_deref()?;
    base.tables.iter().find(|b| {
        b.lineage_tag.as_deref() == Some(tag)
            && find(&model.tables, &b.name, |x| &x.name)
                .is_none_or(|o| !std::ptr::eq(o, t) && o.lineage_tag != b.lineage_tag)
    })
}

/// The column of the stored table `b` that `c`, a column of the same table `t` as edited, stands
/// for: the one of its name, unless that one was renamed and another took the name, else the one of
/// its lineage tag. Columns without tags that exchange their names are told by their source columns.
pub fn stored_column<'a>(b: &'a Table, t: &Table, c: &Column) -> Option<&'a Column> {
    if is_row_number(c) {
        return b.columns.iter().find(|o| is_row_number(o));
    }
    let named = |name: &str| find(&t.columns, name, |x| &x.name).filter(|x| !std::ptr::eq(*x, c));
    if let Some(o) = find(&b.columns, &c.name, |x| &x.name) {
        let another = |list: &[Column], tag: &Option<String>| {
            tag.is_some() && list.iter().any(|x| !std::ptr::eq(x, c) && x.lineage_tag == *tag)
        };
        let renamed_away = if o.lineage_tag != c.lineage_tag {
            another(&t.columns, &o.lineage_tag) || another(&b.columns, &c.lineage_tag)
        } else {
            !by_source(o, c)
                && (t.columns.iter().any(|x| by_source(o, x)) || b.columns.iter().any(|x| by_source(x, c)))
        };
        if !renamed_away {
            return Some(o);
        }
    }
    b.columns.iter().find(|o| {
        let same = |x: &Column| match c.lineage_tag {
            Some(_) => o.lineage_tag == x.lineage_tag,
            None => by_source(o, x),
        };
        same(c) && named(&o.name).is_none_or(|x| !same(x))
    })
}

/// Whether the from and the to end of `r` are "one" ends.
fn unique_ends(r: &Relationship) -> (bool, bool) {
    let one = |c: &Option<String>, d: &str| c.as_deref().unwrap_or(d).eq_ignore_ascii_case("one");
    (one(&r.from_cardinality, "many"), one(&r.to_cardinality, "one"))
}

/// Whether two columns without lineage tags are data columns read from the same source column.
fn by_source(o: &Column, c: &Column) -> bool {
    let alike = o.lineage_tag.is_none()
        && c.lineage_tag.is_none()
        && o.source_column.is_some()
        && o.source_column == c.source_column;
    let calculated = o.expression.is_some()
        || c.expression.is_some()
        || c.extra.get("type").and_then(|v| v.as_str()) == Some("calculatedTableColumn");
    alike && !calculated
}

/// Whether the values stored for `o` are not those `c`, the same column in the edited model,
/// defines, or not in the form it asks for. A calculated table's columns come from its expression.
fn redefined(o: &Column, c: &Column) -> bool {
    if is_row_number(c) {
        return false;
    }
    let from_table = c.extra.get("type").and_then(|v| v.as_str()) == Some("calculatedTableColumn");
    o.expression != c.expression
        || o.data_type != c.data_type
        || md::column_available_in_mdx(&o.extra) != md::column_available_in_mdx(&c.extra)
        || (!from_table && o.source_column != c.source_column)
}

/// The table of `base` that `table` of `model` stands for; `None` for a new one.
pub fn stored_table<'a>(base: &'a SemanticModel, model: &SemanticModel, table: &str) -> Option<&'a Table> {
    base_table(base, model, find(&model.tables, table, |t| &t.name)?)
}

/// The names `table` and its `column` of `model` are stored under in `base`; `None` when they are
/// new.
pub fn stored_name(
    base: &SemanticModel,
    model: &SemanticModel,
    table: &str,
    column: &str,
) -> Option<(String, String)> {
    let t = find(&model.tables, table, |t| &t.name)?;
    let b = base_table(base, model, t)?;
    let c = find(&t.columns, column, |c| &c.name)?;
    Some((b.name.clone(), stored_column(b, t, c)?.name.clone()))
}

fn is_row_number(c: &Column) -> bool {
    c.extra.get("type").and_then(|v| v.as_str()) == Some("rowNumber")
}

/// Structural diff (see [`Changes`]) of `model` [`settled`] over `base`.
pub fn diff(base: &SemanticModel, model: &SemanticModel) -> Changes {
    let model = settled(base, model);
    let model = model.as_ref();
    let mut ch = Changes::default();
    let mut kept = HashSet::new();
    for t in &model.tables {
        let Some(b) = base_table(base, model, t) else {
            ch.added_tables.push(t.name.clone());
            for h in md::user_hierarchies(t) {
                ch.added_hierarchies.push((t.name.clone(), h.name));
            }
            continue;
        };
        kept.insert(b.name.to_lowercase());
        if b.name != t.name {
            ch.renamed_tables.push((b.name.clone(), t.name.clone()));
        }
        // A calculation group's rows are its items: other items (names, order) are new data.
        if !same_rows(b, t) || computed_otherwise(b, t) {
            ch.replaced_tables.push(t.name.clone());
            continue;
        }
        let mut kept_cols = HashSet::new();
        for c in &t.columns {
            match stored_column(b, t, c) {
                None => ch.added_columns.push((t.name.clone(), c.name.clone())),
                Some(o) => {
                    kept_cols.insert(o.name.to_lowercase());
                    if redefined(o, c) {
                        ch.redefined_columns.push((t.name.clone(), c.name.clone()));
                    }
                    if o.name != c.name {
                        ch.renamed_columns
                            .push((t.name.clone(), o.name.clone(), c.name.clone()));
                    }
                }
            }
        }
        for o in &b.columns {
            if !kept_cols.contains(&o.name.to_lowercase()) {
                ch.removed_columns.push((t.name.clone(), o.name.clone()));
            }
        }
        hierarchy_changes(b, t, &mut ch);
    }
    for b in &base.tables {
        if !kept.contains(&b.name.to_lowercase()) {
            ch.removed_tables.push(b.name.clone());
        }
    }
    // The ends of the stored relationships by the edited model's names: a rename alone changes none.
    // (`None`: gone, whatever has its name now)
    let listed = |list: &[(String, String)], t: &str, c: &str| list.iter().any(|(x, y)| eq(x, t) && eq(y, c));
    let now = |table: &str, column: &str| -> Option<(&str, &str)> {
        if ch.removed_tables.iter().any(|t| eq(t, table)) {
            return None;
        }
        let renamed = ch.renamed_tables.iter().find(|(old, _)| eq(old, table));
        let t = renamed.map_or(table, |(_, new)| new.as_str());
        if listed(&ch.removed_columns, t, column) {
            return None;
        }
        let renamed = ch
            .renamed_columns
            .iter()
            .find(|(x, old, _)| eq(x, t) && eq(old, column));
        let c = renamed.map_or(column, |(_, _, new)| new.as_str());
        let t = find(&model.tables, t, |x| &x.name)?;
        Some((&t.name, &find(&t.columns, c, |x| &x.name)?.name))
    };
    let same_end =
        |(t, c): (&str, &str), (nt, nc): (&str, &str)| now(t, c).is_some_and(|(t, c)| eq(t, nt) && eq(c, nc));
    // A relationship whose cardinality or ends changed (`relationship.set`) keeps its name; its
    // storage (the `R$` indexes, the hash-encoded "one" ends) is rebuilt: removed, then added.
    let reshaped = |o: &bicraft_model::Relationship, r: &bicraft_model::Relationship| {
        let card = |c: &Option<String>, d: &str| c.as_deref().unwrap_or(d).to_ascii_lowercase();
        card(&o.from_cardinality, "many") != card(&r.from_cardinality, "many")
            || card(&o.to_cardinality, "one") != card(&r.to_cardinality, "one")
            || !same_end((&o.from_table, &o.from_column), (&r.from_table, &r.from_column))
            || !same_end((&o.to_table, &o.to_column), (&r.to_table, &r.to_column))
    };
    // A renamed relationship (`relationship.set {new_name}`) is kept: its row is renamed.
    let renames = model.relationship_renames(base);
    let same = |o: &bicraft_model::Relationship, r: &bicraft_model::Relationship| {
        (o.name == r.name || renames.iter().any(|(a, b)| *a == o.name && *b == r.name)) && !reshaped(o, r)
    };
    for o in &base.relationships {
        if !model.relationships.iter().any(|r| same(o, r)) {
            ch.removed_relationships.push(o.name.clone());
        }
    }
    for r in &model.relationships {
        if !base.relationships.iter().any(|o| same(o, r)) {
            ch.added_relationships.push(r.name.clone());
        }
    }
    ch
}

/// Whether `t`, a calculated table stored as `b`, has a column of another type or source: its columns
/// come from its expression, and are written with it.
fn computed_otherwise(b: &Table, t: &Table) -> bool {
    let calculated = |p: &bicraft_model::Partition| p.source_type.eq_ignore_ascii_case("calculated");
    t.partitions.iter().any(calculated)
        && t.columns.iter().any(|c| {
            c.expression.is_none()
                && stored_column(b, t, c).is_some_and(|o| {
                    let mut o = o.clone();
                    // (available in MDX or not, its values are the same)
                    o.extra.clone_from(&c.extra);
                    redefined(&o, c)
                })
        })
}

/// The rows of a calculation group table: its items' (name, ordinal); empty for other tables.
pub fn calculation_rows(t: &Table) -> Vec<(String, i64)> {
    let mut rows: Vec<(String, i64)> = t
        .extra
        .get("calculationGroup")
        .and_then(|g| g.get("calculationItems"))
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .map(|i| {
            (
                i.get("name")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
                i.get("ordinal").and_then(serde_json::Value::as_i64).unwrap_or(0),
            )
        })
        .collect();
    rows.sort_by(|a, b| a.1.cmp(&b.1).then_with(|| a.0.cmp(&b.0)));
    rows
}

/// Hierarchies of a kept table added, removed or restructured. Stored level columns are named
/// by the edited model (renamed columns follow their lineage tag), so a column rename alone
/// is no structural change.
fn hierarchy_changes(b: &Table, t: &Table, ch: &mut Changes) {
    let current = |stored: &str| -> String {
        t.columns
            .iter()
            .find(|c| stored_column(b, t, c).is_some_and(|o| eq(&o.name, stored)))
            .map_or_else(|| stored.to_string(), |c| c.name.clone())
    };
    let before: Vec<md::UserHierarchyDef> = md::user_hierarchies(b)
        .into_iter()
        .map(|mut h| {
            for l in &mut h.levels {
                l.1 = current(&l.1);
            }
            h
        })
        .collect();
    let after = md::user_hierarchies(t);
    let same = |a: &md::UserHierarchyDef, b: &md::UserHierarchyDef| {
        a.levels.len() == b.levels.len()
            && a.levels
                .iter()
                .zip(&b.levels)
                .all(|((an, ac), (bn, bc))| eq(an, bn) && eq(ac, bc))
    };
    for h in &before {
        if !find(&after, &h.name, |x| &x.name).is_some_and(|n| same(h, n)) {
            ch.removed_hierarchies.push((t.name.clone(), h.name.clone()));
        }
    }
    for h in &after {
        if !find(&before, &h.name, |x| &x.name).is_some_and(|o| same(o, h)) {
            ch.added_hierarchies.push((t.name.clone(), h.name.clone()));
        }
    }
}

impl<'s> DataModelEditor<'s> {
    /// Reads the model of the part `source`, whose backup is not held: what a write needs of it is
    /// read where it is ([`crate::metadata_save`]). An error also for a part that is to be opened
    /// whole ([`open`](Self::open)).
    pub fn open_stored(
        source: &'s dyn bicraft_xpress9::PartSource,
        limits: &DataModelLimits,
    ) -> Result<Self, Error> {
        let stored = StoredModel::open(source, limits)?;
        Ok(Self::of(Stored::Ranged(Box::new(stored))))
    }

    fn of(stored: Stored<'s>) -> Self {
        Self {
            stored,
            segment_rows: DEFAULT_SEGMENT_ROWS,
            encoding_room: ENCODE_AHEAD_BYTES,
            count: None,
            encoded: Vec::new(),
            aside: None,
            part_held: 0,
            restated: None,
            tables: OnceLock::new(),
        }
    }

    /// The files of the columns, once written and read back, then the new part, go to temporary files where
    /// they are large, instead of being held until the part, then the package, is written: past `part_held`
    /// bytes for the part. What is written is the same.
    pub fn with_set_aside(mut self, aside: Arc<SetAside>, part_held: usize) -> Self {
        self.aside = Some(aside);
        self.part_held = part_held;
        self
    }

    /// Counts the stored rows a write holds beside those it is given: the columns written again for a
    /// new relationship ([`Self::encoded_again`]).
    pub fn with_count(mut self, count: Count<'s>) -> Self {
        self.count = Some(count);
        self
    }

    /// Decompresses `part` (within `limits`) and reads its model.
    pub fn open(part: &[u8], limits: &DataModelLimits) -> Result<Self, Error> {
        let info = bicraft_xpress9::inspect_datamodel(part)?;
        let abf = decompress_data_model(part, limits)?;
        let (base, list) = {
            let parsed = bicraft_abf::Abf::parse(&abf)?;
            let sqlitedb = parsed.metadata_sqlitedb().ok_or(Error::NoMetadata)?;
            let base = crate::model_from_sqlitedb(sqlitedb, parsed.compatibility_level())?;
            (base, parsed.list())
        };
        Ok(Self::of(Stored::Whole {
            info,
            abf,
            list,
            base: Box::new(base),
        }))
    }

    /// Rows per segment of the columns this editor writes: 2^20 by default, as Power BI Desktop
    /// writes them. A smaller size lets tests cover segment boundaries without millions of rows;
    /// 0 keeps the default.
    pub fn with_segment_rows(mut self, rows: u64) -> Self {
        if rows > 0 {
            self.segment_rows = rows;
        }
        self
    }

    /// Bytes the columns encoded at once may hold beside the result, about: fewer at once under a
    /// memory limit. The files written are the same.
    pub fn with_encoding_room(mut self, bytes: usize) -> Self {
        self.encoding_room = bytes.min(ENCODE_AHEAD_BYTES);
        self
    }

    /// Takes the calculated tables `texts` names, by their stored names, as stored with these expressions: the
    /// caller knows that they give the rows stored (a rename of what they read). They then keep their rows, their
    /// numbers and their places.
    pub fn with_restated(mut self, texts: Vec<(String, String)>) -> Self {
        if texts.is_empty() {
            return self;
        }
        let mut base = self.base().clone();
        for (table, text) in &texts {
            let found = base.tables.iter_mut().find(|t| t.name == *table);
            for p in found.into_iter().flat_map(|t| &mut t.partitions) {
                p.expression = Some(text.clone());
            }
        }
        self.restated = Some((Box::new(base), texts));
        self
    }

    /// The stored model.
    pub fn base(&self) -> &SemanticModel {
        if let Some((base, _)) = &self.restated {
            return base;
        }
        match &self.stored {
            Stored::Whole { base, .. } => base,
            Stored::Ranged(m) => m.base(),
        }
    }

    /// Structural differences of `model` from the stored model.
    pub fn changes(&self, model: &SemanticModel) -> Changes {
        diff(self.base(), model)
    }

    /// [`changes`](Self::changes) plus a refresh of `refresh` (Desktop's "Refresh data"): each
    /// of those tables that the stored model has and `model` keeps is replaced (new data, same
    /// definition), as a table whose partitions changed is. Unknown names are left out.
    pub fn changes_refreshing(&self, model: &SemanticModel, refresh: &[String]) -> Changes {
        let mut ch = diff(self.base(), model);
        for name in refresh {
            let Some(t) = find(&model.tables, name, |t| &t.name) else {
                continue;
            };
            let kept = base_table(self.base(), model, t).is_some();
            let listed = ch
                .added_tables
                .iter()
                .chain(&ch.replaced_tables)
                .any(|x| eq(x, &t.name));
            if kept && !listed {
                ch.replaced_tables.push(t.name.clone());
                // (written whole: what changed in its columns is not told apart)
                let of = |x: &str| eq(x, &t.name);
                for list in [
                    &mut ch.added_columns,
                    &mut ch.removed_columns,
                    &mut ch.redefined_columns,
                    &mut ch.added_hierarchies,
                    &mut ch.removed_hierarchies,
                ] {
                    list.retain(|(x, _)| !of(x));
                }
                ch.renamed_columns.retain(|(x, _, _)| !of(x));
            }
        }
        ch
    }

    /// Rows of each stored partition of `table`, in storage order (`None` when it has no
    /// stored data).
    pub fn partition_rows(&self, table: &str) -> Result<Option<Vec<u64>>, Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        Ok(Store::new(t, &abf, &HashMap::new()).partition_rows(table))
    }

    /// The name and rows of each stored partition of `table`, in storage order: the order of the
    /// rows [`column_rows`](Self::column_rows) gives.
    pub fn stored_partitions(&self, table: &str) -> Result<Vec<(String, u64)>, Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        Ok(Store::new(t, &abf, &HashMap::new())
            .partitions(table)
            .unwrap_or_default())
    }

    /// Bytes of the decompressed backup.
    pub fn backup_len(&self) -> usize {
        match &self.stored {
            Stored::Whole { abf, .. } => abf.len(),
            Stored::Ranged(m) => m.backup_len(),
        }
    }

    /// Whether the editor holds the backup.
    pub fn holds_backup(&self) -> bool {
        matches!(self.stored, Stored::Whole { .. })
    }

    /// Bytes of the backup's files that a write of new rows for `tables` leaves, about.
    pub fn bytes_beside(&self, tables: &[String]) -> usize {
        let of_tables = |files: &[bicraft_abf::FileEntry]| {
            let theirs = files
                .iter()
                .filter(|f| tables.iter().any(|t| md::is_file_of_table(&f.path, t)));
            theirs.fold(0usize, |n, f| n.saturating_add(f.size))
        };
        let gone = match &self.stored {
            Stored::Whole { abf, list, .. } => of_tables(bicraft_abf::Abf::listed(abf, list).files()),
            Stored::Ranged(m) => of_tables(m.files()),
        };
        self.backup_len().saturating_sub(gone)
    }

    /// The tables of `sqlitedb`, the stored metadata.
    fn tables(&self, sqlitedb: &[u8]) -> Result<&MetadataTables, Error> {
        if let Some(t) = self.tables.get() {
            return Ok(t);
        }
        #[cfg(test)]
        METADATA_READS.with(|n| n.set(n.get() + 1));
        let read = md::tables_from_sqlitedb_all(sqlitedb)?;
        Ok(self.tables.get_or_init(|| read))
    }

    /// Rows stored for `table` (sum of its partitions), `None` when it has no stored data.
    pub fn row_count(&self, table: &str) -> Result<Option<u64>, Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        Ok(Store::new(t, &abf, &HashMap::new()).table_rows(table))
    }

    /// The stored values of a column, one per row (partitions in storage order).
    pub fn column_values(&self, table: &str, column: &str) -> Result<Vec<CellValue>, Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        let overlay = HashMap::new();
        let s = Store::new(t, &abf, &overlay)
            .column(table, column)
            .map_err(structural)?;
        ids_to_values(&s.ids, s.dictionary.as_ref(), s.encoding)
            .map_err(|e| structural(format!("'{table}'[{column}]: {e}")))
    }

    /// [`column_values`](Self::column_values) as distinct values and row codes, without a value per
    /// row.
    pub fn column_coded(&self, table: &str, column: &str) -> Result<CodedColumn, Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        Store::new(t, &abf, &HashMap::new()).coded(table, column)
    }

    /// The rows of a stored column and the bytes of its dictionary, told without reading either; 0 for what it does not
    /// have.
    pub fn stored_size(&self, table: &str, column: &str) -> Result<(u64, usize), Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        let overlay = HashMap::new();
        let store = Store::new(t, &abf, &overlay);
        let (_, dictionary, _) = store.encoding(table, column).map_err(structural)?;
        let path = dictionary.and_then(|id| store.path(id));
        let size = path.and_then(|p| abf.size(&p)).unwrap_or(0);
        Ok((store.table_rows(table).unwrap_or(0), size))
    }

    /// Whether the order of a stored column's members is stored, which a level of a user hierarchy needs.
    pub fn has_hierarchy(&self, table: &str, column: &str) -> Result<bool, Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        let overlay = HashMap::new();
        Ok(Store::new(t, &abf, &overlay)
            .hierarchy_members(table, column)
            .is_ok())
    }

    /// The distinct values of a stored column in the sort order its attribute hierarchy holds
    /// (the `H$` table's `POS_TO_ID`, blank included): the order the engine sorts the column in
    /// until it loads the table itself (docs/formats/export-data.md, "A stored text column's own
    /// sort").
    pub fn column_sort_order(&self, table: &str, column: &str) -> Result<Vec<CellValue>, Error> {
        let abf = self.stored.original();
        let sqlitedb = abf.sqlitedb()?;
        let t = self.tables(sqlitedb)?;
        let overlay = HashMap::new();
        let store = Store::new(t, &abf, &overlay);
        let s = store.column(table, column).map_err(structural)?;
        let members = store.hierarchy_members(table, column).map_err(structural)?;
        ids_to_values(&members, s.dictionary.as_ref(), s.encoding)
            .map_err(|e| structural(format!("'{table}'[{column}]: {e}")))
    }

    /// Writes `model` with `data` into a new `DataModel` part (see the module documentation).
    pub fn write(&self, model: &SemanticModel, data: &StructuralData) -> Result<Vec<u8>, Error> {
        self.write_at(model, data, None)
    }

    /// [`write`](Self::write) with an explicit clock (Windows FILETIME ticks).
    pub fn write_at(
        &self,
        model: &SemanticModel,
        data: &StructuralData,
        now: Option<i64>,
    ) -> Result<Vec<u8>, Error> {
        self.write_partitioned(model, data, &[], now)
    }

    /// [`write_at`](Self::write_at) for new or replaced tables of several partitions: each
    /// partition gets its own segments (one dictionary, `.hidx` and `H$` per column; row
    /// numbers continue across partitions), `partitions` giving each one's rows.
    pub fn write_partitioned(
        &self,
        model: &SemanticModel,
        data: &StructuralData,
        partitions: &[PartitionRows],
        now: Option<i64>,
    ) -> Result<Vec<u8>, Error> {
        self.write_refreshed(model, data, partitions, &[], now)
    }

    /// [`write_partitioned`](Self::write_partitioned) with the tables `refresh` given new data
    /// although their definition did not change ([`changes_refreshing`](Self::changes_refreshing)):
    /// `data` holds every column of each of them. The other tables' storage files are kept as
    /// they are; the relationships that touch a refreshed table get new indexes.
    pub fn write_refreshed(
        &self,
        model: &SemanticModel,
        data: &StructuralData,
        partitions: &[PartitionRows],
        refresh: &[String],
        now: Option<i64>,
    ) -> Result<Vec<u8>, Error> {
        let edits = self.edits(model, Cow::Borrowed(data), Vec::new(), partitions, refresh, now)?;
        match &self.stored {
            Stored::Ranged(m) => ranged_part(m, edits, None)?.into_vec().map_err(unread),
            Stored::Whole { info, abf, .. } => seal(info, backup(abf, edits)?.over(abf.clone())?),
        }
    }

    /// [`write_refreshed`](Self::write_refreshed) that frees what it no longer needs as it goes: the
    /// values once they are encoded, the stored backup, when it is held, written over when most of it
    /// stays.
    pub fn into_refreshed(
        mut self,
        model: &SemanticModel,
        data: StructuralData,
        partitions: &[PartitionRows],
        refresh: &[String],
        now: Option<i64>,
    ) -> Result<FileBytes, Error> {
        let encoded = std::mem::take(&mut self.encoded);
        let edits = self.edits(model, Cow::Owned(data), encoded, partitions, refresh, now)?;
        match self.stored {
            Stored::Ranged(m) => {
                let part = self.aside.map(|a| a.growing(self.part_held));
                ranged_part(&m, edits, part)
            }
            Stored::Whole { info, abf, .. } => {
                let new = backup(&abf, edits)?;
                seal(&info, new.over(abf)?).map(Into::into)
            }
        }
    }

    /// The kept columns that have to be written again with the values they have, beside those of `data`:
    /// one becomes the end of a relationship whose index cannot be built over the ids it is stored with
    /// ([`Store::needs_dictionary`]). Written with the relationship, it gets a dictionary. `texts`: the model takes
    /// another language, whose order and equality every text, and every column sorted by one, follow.
    #[allow(clippy::too_many_arguments)]
    fn encoded_again(
        &self,
        model: &SemanticModel,
        changes: &Changes,
        data: &StructuralData,
        abf: &Original<'_>,
        sqlitedb: &[u8],
        texts: bool,
    ) -> Result<Vec<NewColumnValues>, Error> {
        if !texts
            && changes.added_relationships.is_empty()
            && changes.replaced_tables.is_empty()
            && data.replaced_columns.is_empty()
        {
            return Ok(Vec::new());
        }
        let tables = md::tables_from_sqlitedb_all(sqlitedb)?;
        let overlay = HashMap::new();
        let store = Store::new(&tables, abf, &overlay).with_renames(changes);
        let is = |(a, b): (&str, &str), t: &str, c: &str| eq(a, t) && eq(b, c);
        // (written by this save already)
        let written = |t: &str, c: &str| {
            changes.tables_needing_data().any(|n| eq(n, t))
                || changes.added_columns.iter().any(|(a, b)| is((a, b), t, c))
                || data
                    .replaced_columns
                    .iter()
                    .any(|n| is((&n.table, &n.column), t, c))
        };
        let mut found: Vec<(&String, &String)> = Vec::new();
        for t in model.tables.iter().filter(|_| texts) {
            // (a table without rows, as a DirectQuery one, stores no text)
            if store.table_rows(&t.name).is_none_or(|n| n == 0) {
                continue;
            }
            let is_text = |name: &str| {
                let c = find(&t.columns, name, |c| &c.name);
                c.is_some_and(|c| c.data_type == bicraft_model::DataType::String)
            };
            for c in t.columns.iter().filter(|c| !is_row_number(c)) {
                let follows = is_text(&c.name) || c.sort_by_column.as_deref().is_some_and(is_text);
                if follows && !written(&t.name, &c.name) {
                    found.push((&t.name, &c.name));
                }
            }
        }
        // (a column written again has every index of its relationships built again)
        loop {
            let before = found.len();
            for r in &model.relationships {
                let (from_one, to_one) = unique_ends(r);
                let new = |found: &[(&String, &String)], t: &str, c: &str| {
                    written(t, c) || found.iter().any(|(a, b)| is((a, b), t, c))
                };
                let built = changes.added_relationships.contains(&r.name)
                    || new(&found, &r.from_table, &r.from_column)
                    || new(&found, &r.to_table, &r.to_column);
                if !to_one || !built {
                    continue;
                }
                let ends = [
                    (&r.from_table, &r.from_column, from_one),
                    (&r.to_table, &r.to_column, true),
                ];
                for (table, column, one) in ends {
                    // (an end that does not resolve, or has no stored rows, is refused where it is written)
                    if !new(&found, table, column)
                        && store.needs_dictionary(table, column, one).unwrap_or(false)
                    {
                        found.push((table, column));
                    }
                }
            }
            if found.len() == before {
                break;
            }
        }
        let values = found.into_iter().map(|(table, column)| {
            if let Some(count) = self.count {
                let rows = store.table_rows(table).unwrap_or(0);
                count(table, column, Again::Rows(rows)).map_err(Error::Uncounted)?;
            }
            let values = store.coded(table, column)?;
            if let Some(count) = self.count {
                count(table, column, Again::Read(&values)).map_err(Error::Uncounted)?;
            }
            Ok(NewColumnValues {
                table: table.clone(),
                column: column.clone(),
                values,
            })
        });
        values.collect()
    }

    /// What [`write_refreshed`](Self::write_refreshed) changes in the backup; owned `data` is freed
    /// as it is encoded, before the new one is put together. `encoded`: the columns of tables of `data`
    /// already encoded, whose values it need not hold.
    fn edits(
        &self,
        model: &SemanticModel,
        data: Cow<'_, StructuralData>,
        encoded: Vec<EncodedTable>,
        partitions: &[PartitionRows],
        refresh: &[String],
        now: Option<i64>,
    ) -> Result<Edits, Error> {
        let abf = self.stored.original();
        let stored = abf.sqlitedb()?;
        let sqlitedb = match &self.restated {
            Some((_, texts)) => {
                let now = now.map_or_else(filetime_now, Ok)?;
                Cow::Owned(md::restate_queries_at(stored, texts, now).map_err(metadata_error)?)
            }
            None => Cow::Borrowed(stored),
        };
        let model = settled(self.base(), model);
        let model = model.as_ref();
        // (a language without an identifier is refused with the metadata)
        let language = model
            .culture
            .as_deref()
            .filter(|c| self.base().culture.as_deref() != Some(c))
            .and_then(|c| Some((c, bicraft_locale::lcid(c)?)));
        let sqlitedb = match language {
            Some((culture, lcid)) => {
                let now = now.map_or_else(filetime_now, Ok)?;
                Cow::Owned(md::reculture_at(&sqlitedb, culture, lcid, now).map_err(metadata_error)?)
            }
            None => sqlitedb,
        };
        let sqlitedb = sqlitedb.as_ref();
        let changes = self.changes_refreshing(model, refresh);
        let again = self.encoded_again(model, &changes, &data, &abf, sqlitedb, language.is_some())?;
        let mut data = data;
        if !again.is_empty() {
            data.to_mut().replaced_columns.extend(again);
        }
        let replaced = !data.replaced_columns.is_empty();
        let mut removes: Vec<String> = Vec::new();
        let mut adds: Vec<md::FileToWrite> = Vec::new();
        let new_sqlitedb = if changes.is_empty() && !replaced {
            match now {
                Some(t) => md::write_sqlitedb_at(sqlitedb, model, t),
                None => md::write_sqlitedb(sqlitedb, model),
            }
            .map_err(metadata_error)?
        } else {
            let now = match now {
                Some(t) => t,
                None => filetime_now()?,
            };
            let culture = model.culture.as_deref().unwrap_or("en-US");
            let mut enc = Encoder {
                model,
                given: Given::of(data),
                partitions,
                collation: Collation::for_culture(culture),
                keys: TextStorage::for_culture(culture, false),
                cache: HashMap::new(),
                segment_rows: self.segment_rows,
                room: self.encoding_room,
                aside: self.aside.as_deref(),
            };
            enc.take_encoded(encoded);
            enc.check_data(&changes)?;
            let old_table = |t: &String| {
                let renamed = changes.renamed_tables.iter().find(|(_, n)| n == t);
                renamed.map_or(t, |(o, _)| o).clone()
            };
            let mut renames = md::Renames {
                tables: changes.renamed_tables.clone(),
                columns: changes
                    .renamed_columns
                    .iter()
                    .map(|(t, old, new)| (old_table(t), old.clone(), new.clone()))
                    .collect(),
            };
            // one removed gives its name up to the one that takes it before it goes
            let taken: Vec<&String> = changes
                .removed_tables
                .iter()
                .filter(|t| changes.renamed_tables.iter().any(|(_, n)| eq(n, t)))
                .collect();
            for (i, t) in taken.into_iter().enumerate() {
                renames.tables.push((t.clone(), format!("\u{1}removed {i}")));
            }
            let taken = changes.removed_columns.iter().filter(|(t, c)| {
                let mut renamed = changes.renamed_columns.iter();
                renamed.any(|(x, _, n)| eq(x, t) && eq(n, c))
            });
            for (i, (t, c)) in taken.enumerate() {
                let away = format!("\u{1}removed {i}");
                renames.columns.push((old_table(t), c.clone(), away));
            }
            let mut stages = Vec::new();
            if !changes.replaced_tables.is_empty() {
                stages.push(without_tables(model, &changes.replaced_tables));
            }
            stages.push(model.clone());
            let mut current = sqlitedb.to_vec();
            let mut overlay: HashMap<String, md::FileBytes> = HashMap::new();
            for (i, stage) in stages.iter().enumerate() {
                let tables = md::tables_from_sqlitedb_all(&current)?;
                let stage_base = md::build_model(&tables)?;
                // (a table the first stage added has got its row-number column)
                let stage = settled(&stage_base, stage);
                let stage = stage.as_ref();
                let stage_changes = if i == 0 {
                    diff(self.base(), stage)
                } else {
                    diff(&stage_base, stage)
                };
                let store = Store::new(&tables, &abf, &overlay);
                let store = if i == 0 {
                    store.with_renames(&changes)
                } else {
                    store
                };
                let last = i.saturating_add(1) == stages.len();
                let encoded = enc.encode_stage(&stage_changes, stage, &store, i == 0, last)?;
                let empty = md::Renames::default();
                let w = md::write_structural_sqlitedb_renamed_at(
                    &current,
                    if i == 0 { &renames } else { &empty },
                    stage,
                    &encoded,
                    now,
                )
                .map_err(structural_error)?;
                for r in w.plan.remove {
                    let key = r.replace('\\', "/").to_lowercase();
                    if overlay.remove(&key).is_some() {
                        adds.retain(|a| a.path.replace('\\', "/").to_lowercase() != key);
                    } else {
                        removes.push(r);
                    }
                }
                for a in w.plan.add {
                    // (a later stage reads them)
                    if !last {
                        overlay.insert(a.path.replace('\\', "/").to_lowercase(), a.bytes.clone());
                    }
                    adds.push(a);
                }
                current = w.sqlitedb;
            }
            current
        };
        Ok(Edits {
            sqlitedb: new_sqlitedb,
            removes,
            adds,
            level: model.compatibility_level,
            language: language.map(|(_, lcid)| lcid),
        })
    }
}

/// The stored backup `abf` with `edits`.
pub(crate) fn backup(abf: &[u8], edits: Edits) -> Result<bicraft_abf::Backup, Error> {
    let abf = bicraft_abf::Abf::parse(abf)?;
    let old = abf.metadata_sqlitedb().ok_or(Error::NoMetadata)?;
    let document = abf.database_entry().and_then(|f| Some((f, abf.data(f)?)));
    edits.into_backup(abf.to_writer()?, old, document)
}

/// The part `m` with `edits`.
fn ranged_part(m: &StoredModel<'_>, edits: Edits, part: Option<Growing>) -> Result<FileBytes, Error> {
    match m.rewritten(edits, part)? {
        Some(part) => Ok(part),
        None => m.part().map(Into::into),
    }
}

/// `new_abf` as the `DataModel` part it replaces was stored (`info`), read back.
pub(crate) fn seal(info: &bicraft_xpress9::DataModelInfo, new_abf: Vec<u8>) -> Result<Vec<u8>, Error> {
    if info.layout == bicraft_xpress9::Layout::Uncompressed {
        return Ok(new_abf);
    }
    let out = crate::fresh::compressed(&new_abf, Some(info))?;
    if !bicraft_xpress9::verify_datamodel(&out, &new_abf)? {
        return Err(Error::Verify(
            "the compressed DataModel does not decode to the written backup",
        ));
    }
    Ok(out)
}

/// Windows FILETIME ticks now.
fn filetime_now() -> Result<i64, Error> {
    let since = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| structural("the system clock is before 1970"))?;
    let ticks = i64::try_from(since.as_nanos() / 100).map_err(|_| structural("clock overflow"))?;
    ticks
        .checked_add(116_444_736_000_000_000)
        .ok_or_else(|| structural("clock overflow"))
}

/// `model` without `tables`, the relationships that touch them and the role permissions on them.
fn without_tables(model: &SemanticModel, tables: &[String]) -> SemanticModel {
    let gone = |n: &str| tables.iter().any(|t| eq(t, n));
    let mut m = model.clone();
    m.tables.retain(|t| !gone(&t.name));
    m.relationships
        .retain(|r| !gone(&r.from_table) && !gone(&r.to_table));
    for role in &mut m.roles {
        role.table_permissions.retain(|p| !gone(&p.table));
    }
    // Perspective memberships and translations of the tables (the next stage brings them back).
    let named_gone = |v: &serde_json::Value| v.get("name").and_then(|n| n.as_str()).is_some_and(gone);
    for p in m
        .extra
        .get_mut("perspectives")
        .and_then(|v| v.as_array_mut())
        .into_iter()
        .flatten()
    {
        if let Some(t) = p.get_mut("tables").and_then(|v| v.as_array_mut()) {
            t.retain(|x| !named_gone(x));
        }
    }
    for c in m
        .extra
        .get_mut("cultures")
        .and_then(|v| v.as_array_mut())
        .into_iter()
        .flatten()
    {
        if let Some(t) = c
            .pointer_mut("/translations/model/tables")
            .and_then(|v| v.as_array_mut())
        {
            t.retain(|x| !named_gone(x));
        }
    }
    // What the tables that stay say of them, likewise.
    let of_gone = |v: Option<&serde_json::Value>| {
        let table = v.and_then(|v| v.get("table")?.as_str());
        table.is_some_and(gone)
    };
    let relationships: HashSet<&str> = m.relationships.iter().map(|r| r.name.as_str()).collect();
    for c in m.tables.iter_mut().flat_map(|t| &mut t.columns) {
        let base = c.extra.get("alternateOf");
        let table = base.and_then(|a| a.get("baseTable")?.as_str());
        if table.is_some_and(gone) || of_gone(base.and_then(|a| a.get("baseColumn"))) {
            c.extra.shift_remove("alternateOf");
        }
        if let Some(list) = c.extra.get_mut("variations").and_then(|v| v.as_array_mut()) {
            // (a date variation also goes through the relationship to its date table)
            list.retain(|v| {
                let through = v.get("relationship").and_then(|r| r.as_str());
                through.is_none_or(|r| relationships.contains(r))
                    && !of_gone(v.get("defaultHierarchy"))
                    && !of_gone(v.get("defaultColumn"))
            });
            if list.is_empty() {
                c.extra.shift_remove("variations");
            }
        }
    }
    if of_gone(m.extra.get("defaultMeasure")) {
        m.extra.shift_remove("defaultMeasure");
    }
    for e in &mut m.expressions {
        if of_gone(e.extra.get("parameterValuesColumn")) {
            e.extra.shift_remove("parameterValuesColumn");
        }
    }
    m
}

// ---------------------------------------------------------------------------------------------
// stored columns
// ---------------------------------------------------------------------------------------------

fn int(r: &MetaRow, col: &str) -> Option<i64> {
    match r.get(col)? {
        MetaValue::Integer(i) => Some(*i),
        MetaValue::Real(f) if f.is_finite() && f.fract() == 0.0 && f.abs() < 9.0e15 => Some(*f as i64),
        _ => None,
    }
}

fn real(r: &MetaRow, col: &str) -> Option<f64> {
    match r.get(col)? {
        MetaValue::Integer(i) => Some(*i as f64),
        MetaValue::Real(f) => Some(*f),
        _ => None,
    }
}

fn text<'r>(r: &'r MetaRow, col: &str) -> Option<&'r str> {
    match r.get(col)? {
        MetaValue::Text(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

/// A stored column: data ids per row (partitions in storage order) and how to read them.
struct StoredColumn {
    ids: Vec<u32>,
    encoding: ColumnEncoding,
    dictionary: Option<Dictionary>,
}

/// Reads stored columns: metadata rows of the current stage, files from the original backup or
/// added by an earlier stage.
struct Store<'s> {
    t: &'s MetadataTables,
    abf: &'s Original<'s>,
    overlay: &'s HashMap<String, md::FileBytes>,
    /// Renames not applied to `t` yet: new table name → stored name, (new table, new column) →
    /// stored column name (lower-cased keys).
    tables_renamed: HashMap<String, String>,
    columns_renamed: HashMap<(String, String), String>,
}

impl<'s> Store<'s> {
    fn new(
        t: &'s MetadataTables,
        abf: &'s Original<'s>,
        overlay: &'s HashMap<String, md::FileBytes>,
    ) -> Self {
        Self {
            t,
            abf,
            overlay,
            tables_renamed: HashMap::new(),
            columns_renamed: HashMap::new(),
        }
    }

    /// Names of the edited model resolved through pending renames (see [`Changes`]).
    fn with_renames(mut self, ch: &Changes) -> Self {
        for (old, new) in &ch.renamed_tables {
            self.tables_renamed.insert(new.to_lowercase(), old.clone());
        }
        for (table, old, new) in &ch.renamed_columns {
            self.columns_renamed
                .insert((table.to_lowercase(), new.to_lowercase()), old.clone());
        }
        self
    }

    fn stored_names(&self, table: &str, column: &str) -> (String, String) {
        let t = self
            .tables_renamed
            .get(&table.to_lowercase())
            .cloned()
            .unwrap_or_else(|| table.to_string());
        let c = self
            .columns_renamed
            .get(&(table.to_lowercase(), column.to_lowercase()))
            .cloned()
            .unwrap_or_else(|| column.to_string());
        (t, c)
    }

    fn row(&self, table: &str, id: i64) -> Option<&'s MetaRow> {
        self.t.rows(table).iter().find(|r| int(r, "ID") == Some(id))
    }

    fn table_id(&self, name: &str) -> Option<i64> {
        let name = self
            .tables_renamed
            .get(&name.to_lowercase())
            .map_or(name, String::as_str);
        let users: Vec<&MetaRow> = self
            .t
            .rows("Table")
            .iter()
            .filter(|r| int(r, "SystemFlags").unwrap_or(0) & 1 == 0)
            .collect();
        users
            .iter()
            .find(|r| text(r, "Name") == Some(name))
            .or_else(|| {
                users
                    .iter()
                    .find(|r| text(r, "Name").is_some_and(|n| eq(n, name)))
            })
            .and_then(|r| int(r, "ID"))
    }

    /// Rows of each partition of `table`, in storage order.
    fn partition_rows(&self, table: &str) -> Option<Vec<u64>> {
        Some(self.partitions(table)?.into_iter().map(|(_, n)| n).collect())
    }

    /// Name and rows of each partition of `table`, in storage order.
    fn partitions(&self, table: &str) -> Option<Vec<(String, u64)>> {
        let tid = self.table_id(table)?;
        let mut parts = Vec::new();
        for p in self
            .t
            .rows("Partition")
            .iter()
            .filter(|p| int(p, "TableID") == Some(tid))
        {
            let ps = int(p, "PartitionStorageID").and_then(|ps| self.row("PartitionStorage", ps))?;
            let n = int(ps, "SegmentMapStorageID")
                .and_then(|sm| self.row("SegmentMapStorage", sm))
                .and_then(|sm| int(sm, "RecordCount"))
                .and_then(|n| u64::try_from(n).ok())?;
            parts.push((
                int(ps, "StoragePosition").unwrap_or(0),
                int(ps, "ID").unwrap_or(0),
                text(p, "Name").unwrap_or_default().to_string(),
                n,
            ));
        }
        parts.sort_unstable();
        Some(parts.into_iter().map(|(_, _, name, n)| (name, n)).collect())
    }

    fn table_rows(&self, table: &str) -> Option<u64> {
        let tid = self.table_id(table)?;
        let mut total = 0u64;
        let mut any = false;
        for p in self
            .t
            .rows("Partition")
            .iter()
            .filter(|p| int(p, "TableID") == Some(tid))
        {
            let n = int(p, "PartitionStorageID")
                .and_then(|ps| self.row("PartitionStorage", ps))
                .and_then(|ps| int(ps, "SegmentMapStorageID"))
                .and_then(|sm| self.row("SegmentMapStorage", sm))
                .and_then(|sm| int(sm, "RecordCount"))
                .and_then(|n| u64::try_from(n).ok())?;
            total = total.saturating_add(n);
            any = true;
        }
        any.then_some(total)
    }

    /// Where the file `id` is in the backup.
    fn path(&self, id: i64) -> Option<String> {
        let f = self.row("StorageFile", id)?;
        let name = text(f, "FileName")?;
        let folder = int(f, "StorageFolderID")
            .and_then(|fid| self.row("StorageFolder", fid))
            .and_then(|r| text(r, "Path"))
            .unwrap_or("");
        Some(if folder.is_empty() {
            name.to_string()
        } else {
            format!("{folder}/{name}")
        })
    }

    fn file(&self, id: i64) -> Option<Cow<'s, [u8]>> {
        let path = self.path(id)?;
        let key = path.replace('\\', "/").to_lowercase();
        if let Some(b) = self.overlay.get(&key) {
            return b.read().ok();
        }
        self.abf.read(&path)
    }

    /// The member order of a stored column's attribute hierarchy: the first
    /// `DistinctDataCount` values of its `H$` table's `POS_TO_ID` column.
    fn hierarchy_members(&self, table: &str, column: &str) -> Result<Vec<u32>, String> {
        let object = format!("'{table}'[{column}]");
        let missing = |what: &str| format!("{object}: stored {what} is missing");
        let (_, stored_column) = self.stored_names(table, column);
        let tid = self
            .table_id(table)
            .ok_or_else(|| format!("{object}: the table has no stored data"))?;
        let c = self
            .t
            .rows("Column")
            .iter()
            .filter(|c| int(c, "TableID") == Some(tid))
            .find(|c| {
                text(c, "ExplicitName")
                    .or_else(|| text(c, "InferredName"))
                    .is_some_and(|n| eq(n, &stored_column))
            })
            .ok_or_else(|| format!("{object}: the column has no stored data"))?;
        let ahs = int(c, "AttributeHierarchyID")
            .and_then(|a| self.row("AttributeHierarchy", a))
            .and_then(|a| int(a, "AttributeHierarchyStorageID"))
            .and_then(|a| self.row("AttributeHierarchyStorage", a))
            .ok_or_else(|| missing("attribute hierarchy"))?;
        // a table without rows has no member, and no table of them
        if int(ahs, "SystemTableID").unwrap_or(0) == 0 && self.table_rows(table) == Some(0) {
            return Ok(Vec::new());
        }
        let count = int(ahs, "DistinctDataCount")
            .and_then(|n| usize::try_from(n).ok())
            .ok_or_else(|| format!("{object}: the column has no attribute hierarchy"))?;
        let sys = int(ahs, "SystemTableID")
            .filter(|&s| s != 0)
            .ok_or_else(|| format!("{object}: the column has no attribute hierarchy"))?;
        let pos = self
            .t
            .rows("Column")
            .iter()
            .filter(|c| int(c, "TableID") == Some(sys))
            .find(|c| text(c, "ExplicitName") == Some("POS_TO_ID"))
            .ok_or_else(|| missing("POS_TO_ID column"))?;
        let cs = int(pos, "ColumnStorageID").ok_or_else(|| missing("POS_TO_ID storage"))?;
        let cps = self
            .t
            .rows("ColumnPartitionStorage")
            .iter()
            .find(|r| int(r, "ColumnStorageID") == Some(cs))
            .ok_or_else(|| missing("POS_TO_ID segments"))?;
        let idf = int(cps, "StorageFileID")
            .and_then(|f| self.file(f))
            .ok_or_else(|| missing("POS_TO_ID file"))?;
        let meta = int(cps, "SegmentStorageID")
            .and_then(|s| self.row("SegmentStorage", s))
            .and_then(|s| int(s, "StorageFileID"))
            .and_then(|f| self.file(f))
            .ok_or_else(|| missing("POS_TO_ID statistics"))?;
        let meta = parse_idfmeta(&meta).map_err(|e| format!("{object}: {e}"))?;
        let limits = bicraft_vertipaq::Limits {
            max_rows: MAX_ROWS as u64,
            ..bicraft_vertipaq::Limits::default()
        };
        let mut members = decode_data_ids(&idf, &meta, &limits).map_err(|e| format!("{object}: {e}"))?;
        if members.len() < count {
            return Err(format!("{object}: the stored attribute hierarchy is truncated"));
        }
        members.truncate(count);
        Ok(members)
    }

    /// [`DataModelEditor::column_coded`].
    fn coded(&self, table: &str, column: &str) -> Result<CodedColumn, Error> {
        let s = self.column(table, column).map_err(structural)?;
        coded_ids(s.ids, s.dictionary.as_ref(), s.encoding)
            .map_err(|e| structural(format!("'{table}'[{column}]: {e}")))
    }

    /// Whether the relationship index of the stored column `(table, column)` cannot be built over the ids
    /// it has: those of a unique end (`one`) come from a dictionary, those of a many side are not far
    /// apart ([`far_apart`]).
    fn needs_dictionary(&self, table: &str, column: &str, one: bool) -> Result<bool, Error> {
        // (told before the rows are read: most ends have a dictionary)
        let (_, _, encoding) = self.encoding(table, column).map_err(structural)?;
        if encoding.kind == EncodingKind::Hash || one {
            return Ok(encoding.kind != EncodingKind::Hash);
        }
        let ids = self.column(table, column).map_err(structural)?.ids;
        let last = ids.iter().copied().max().unwrap_or(NULL_DATA_ID);
        if far_apart(last, ids.len() as u64) {
            return Ok(true);
        }
        // (a bit for each number up to the last id, which is not much more than the rows)
        let mut held = vec![0u64; (last as usize / 64).saturating_add(1)];
        for id in ids.iter().filter(|id| **id != NULL_DATA_ID) {
            if let Some(w) = held.get_mut(*id as usize / 64) {
                *w |= 1 << (id % 64);
            }
        }
        let keys = held.iter().map(|w| u64::from(w.count_ones())).sum();
        Ok(far_apart(last, keys))
    }

    /// Where a stored column's rows are and how to read its data ids: its `ColumnStorage`, the file of
    /// its dictionary and its encoding.
    fn encoding(&self, table: &str, column: &str) -> Result<(i64, Option<i64>, ColumnEncoding), String> {
        let object = format!("'{table}'[{column}]");
        let (_, stored_column) = self.stored_names(table, column);
        let column = stored_column.as_str();
        let tid = self
            .table_id(table)
            .ok_or_else(|| format!("{object}: the table has no stored data"))?;
        let c = self
            .t
            .rows("Column")
            .iter()
            .filter(|c| int(c, "TableID") == Some(tid))
            .find(|c| {
                text(c, "ExplicitName")
                    .or_else(|| text(c, "InferredName"))
                    .is_some_and(|n| eq(n, column))
            })
            .ok_or_else(|| format!("{object}: the column has no stored data"))?;
        let missing = |what: &str| format!("{object}: stored {what} is missing");
        let cs_id = int(c, "ColumnStorageID").ok_or_else(|| missing("column storage"))?;
        let cs = self
            .row("ColumnStorage", cs_id)
            .ok_or_else(|| missing("column storage"))?;
        let ds = int(cs, "DictionaryStorageID")
            .and_then(|d| self.row("DictionaryStorage", d))
            .ok_or_else(|| missing("dictionary storage"))?;
        let logical = int(c, "ExplicitDataType")
            .filter(|t| *t != 1)
            .or_else(|| int(c, "InferredDataType"))
            .and_then(LogicalType::from_code);
        let encoding = ColumnEncoding::from_dictionary_storage(
            int(ds, "Type").unwrap_or(-1),
            int(ds, "DataType").unwrap_or(-1),
            int(ds, "BaseId").unwrap_or(0),
            real(ds, "Magnitude").unwrap_or(1.0),
        )
        .map_err(|e| format!("{object}: {e}"))?
        .with_logical_type(logical);
        let dictionary = int(ds, "StorageFileID").filter(|&f| f != 0);
        Ok((cs_id, dictionary, encoding))
    }

    fn column(&self, table: &str, column: &str) -> Result<StoredColumn, String> {
        let object = format!("'{table}'[{column}]");
        let missing = |what: &str| format!("{object}: stored {what} is missing");
        let (cs_id, dictionary, encoding) = self.encoding(table, column)?;
        // A hash-encoded column holding only blanks has no `.dictionary` (`StorageFileID` 0);
        // `ids_to_values` refuses any other id without one.
        let dictionary = match (encoding.kind, dictionary) {
            (EncodingKind::Hash, Some(f)) => {
                let bytes = self.file(f).ok_or_else(|| missing("dictionary"))?;
                Some(parse_dictionary(&bytes).map_err(|e| format!("{object}: {e}"))?)
            }
            _ => None,
        };
        let mut parts: Vec<(i64, i64, i64)> = Vec::new();
        for cps in self
            .t
            .rows("ColumnPartitionStorage")
            .iter()
            .filter(|r| int(r, "ColumnStorageID") == Some(cs_id))
        {
            let idf = int(cps, "StorageFileID").ok_or_else(|| missing("segment file"))?;
            let meta = int(cps, "SegmentStorageID")
                .and_then(|s| self.row("SegmentStorage", s))
                .and_then(|s| int(s, "StorageFileID"))
                .ok_or_else(|| missing("segment statistics"))?;
            let order = int(cps, "PartitionStorageID")
                .and_then(|p| self.row("PartitionStorage", p))
                .and_then(|p| int(p, "StoragePosition"))
                .unwrap_or(0);
            parts.push((order, idf, meta));
        }
        parts.sort_by_key(|p| p.0);
        let limits = bicraft_vertipaq::Limits {
            max_rows: MAX_ROWS as u64,
            ..bicraft_vertipaq::Limits::default()
        };
        let mut ids = Vec::new();
        for (_, idf, meta) in parts {
            let idf = self.file(idf).ok_or_else(|| missing("segment file"))?;
            let meta = self.file(meta).ok_or_else(|| missing("segment statistics"))?;
            let meta = parse_idfmeta(&meta).map_err(|e| format!("{object}: {e}"))?;
            let part = decode_data_ids(&idf, &meta, &limits).map_err(|e| format!("{object}: {e}"))?;
            if ids.len().saturating_add(part.len()) > MAX_ROWS {
                return Err(format!("{object}: more than {MAX_ROWS} rows"));
            }
            ids.extend(part);
        }
        Ok(StoredColumn {
            ids,
            encoding,
            dictionary,
        })
    }
}

// ---------------------------------------------------------------------------------------------
// encoding
// ---------------------------------------------------------------------------------------------

/// A column encoded for a structural write, with what relationships and sort-by columns need.
struct Encoded {
    /// `None` once a stage took it ([`Encoder::take_storage`]).
    storage: Option<md::ColumnStorageData>,
    /// Every distinct data id with its value; none when nothing asks for them (a relationship).
    keys: Keys,
    /// The data id of each distinct value, by its code in the values as stored
    /// ([`Encoder::stored_text`]): until the column is split between partitions, and for a level of a
    /// user hierarchy, which asks for them again.
    ids: Vec<u32>,
    /// For such a level, its attribute-hierarchy members in sort order (`None` without a hierarchy).
    members: Option<Vec<u32>>,
    /// The segments of each partition of a table of several ([`Encoder::split_partitions`]), once
    /// `storage` is that of a column so split.
    split: Option<Vec<md::PartitionSegments>>,
    /// How the data ids stand for the values.
    encoding: ColumnEncoding,
}

/// Keys (from data ids or values) of one relationship end.
struct End<'e> {
    /// Distinct (data id, value) of the column.
    keys: Keys,
    /// Value of each row; none for a many side, which nothing asks them of.
    rows: Option<Values<'e>>,
}

/// The values of a column.
#[derive(Clone)]
enum Values<'e> {
    Borrowed(&'e CodedColumn),
    Owned(Arc<CodedColumn>),
}

impl std::ops::Deref for Values<'_> {
    type Target = CodedColumn;

    fn deref(&self) -> &CodedColumn {
        match self {
            Values::Borrowed(v) => v,
            Values::Owned(v) => v,
        }
    }
}

/// The values a write was given, by lower-cased (table, column): owned ones are let go of once
/// encoded, unless they are asked for again ([`asked_again`]).
struct Given<'e> {
    columns: HashMap<(String, String), Values<'e>>,
    /// The rows of each table given whole.
    tables: HashMap<String, usize>,
    /// (table, column) of the kept columns given new values ([`StructuralData::replaced_columns`]).
    replaced: Vec<(String, String)>,
}

impl<'e> Given<'e> {
    fn of(data: Cow<'e, StructuralData>) -> Self {
        let mut given = Given {
            columns: HashMap::new(),
            tables: HashMap::new(),
            replaced: Vec::new(),
        };
        let kept = data.replaced_columns.iter();
        given.replaced = kept.map(|c| (c.table.clone(), c.column.clone())).collect();
        match data {
            Cow::Borrowed(d) => {
                for t in &d.tables {
                    let columns = t.columns.iter();
                    given.table(&t.name, columns.map(|c| (&c.name, Values::Borrowed(&c.values))));
                }
                for c in d.columns.iter().chain(&d.replaced_columns) {
                    given.column(&c.table, &c.column, Values::Borrowed(&c.values));
                }
            }
            Cow::Owned(d) => {
                for t in d.tables {
                    let columns: Vec<_> = t
                        .columns
                        .into_iter()
                        .map(|c| (c.name, Values::Owned(Arc::new(c.values))))
                        .collect();
                    given.table(&t.name, columns.iter().map(|(n, v)| (n, v.clone())));
                }
                for c in d.columns.into_iter().chain(d.replaced_columns) {
                    given.column(&c.table, &c.column, Values::Owned(Arc::new(c.values)));
                }
            }
        }
        given
    }

    fn table<'n>(&mut self, table: &str, columns: impl Iterator<Item = (&'n String, Values<'e>)>) {
        let table = table.to_lowercase();
        let mut rows = None;
        for (name, values) in columns {
            rows.get_or_insert(values.len());
            let key = (table.clone(), name.to_lowercase());
            self.columns.entry(key).or_insert(values);
        }
        self.tables.entry(table).or_insert(rows.unwrap_or(0));
    }

    /// A new column, or a kept one of new values, of a table that is not given whole.
    fn column(&mut self, table: &str, column: &str, values: Values<'e>) {
        if self.rows(table).is_none() {
            let key = (table.to_lowercase(), column.to_lowercase());
            self.columns.entry(key).or_insert(values);
        }
    }

    /// The rows of `table`, when it was given whole.
    fn rows(&self, table: &str) -> Option<usize> {
        self.tables.get(&table.to_lowercase()).copied()
    }
}

/// Whether a write of new rows for `t` reads the values of its `column` again once it is encoded: as the
/// unique end of a relationship, for its user hierarchies or for the columns sorted by it. The others
/// are let go of one by one ([`DataModelEditor::into_refreshed`]).
pub fn asked_again(model: &SemanticModel, t: &Table, column: &str) -> bool {
    is_one_end(model, &t.name, column)
        || t.columns
            .iter()
            .any(|c| c.sort_by_column.as_deref().is_some_and(|by| eq(by, column)))
        || is_level(t, column)
}

/// Whether `column` is a level of a user hierarchy of `t`.
fn is_level(t: &Table, column: &str) -> bool {
    md::user_hierarchies(t)
        .iter()
        .any(|h| h.levels.iter().any(|(_, c)| eq(c, column)))
}

/// Whether `(table, column)` is the unique "one" end of a relationship of `model`: the to end of a
/// many-to-one one, either end of a one-to-one one.
fn is_one_end(model: &SemanticModel, table: &str, column: &str) -> bool {
    model.relationships.iter().any(|r| {
        let to = eq(&r.to_table, table) && eq(&r.to_column, column);
        let from = eq(&r.from_table, table) && eq(&r.from_column, column);
        let (from_one, to_one) = unique_ends(r);
        to_one && (to || (from_one && from))
    })
}

/// Whether a relationship of `model` has `(table, column)` as an end.
pub fn is_related(model: &SemanticModel, table: &str, column: &str) -> bool {
    model.relationships.iter().any(|r| {
        (eq(&r.from_table, table) && eq(&r.from_column, column))
            || (eq(&r.to_table, table) && eq(&r.to_column, column))
    })
}

/// A file written and read back, set `aside` when it is large.
fn kept(aside: Option<&SetAside>, file: impl Into<FileBytes>) -> FileBytes {
    match aside {
        Some(aside) => aside.keep(file),
        None => file.into(),
    }
}

/// What a stage takes of an encoded column ([`Encoder::take_storage`]).
struct Taken {
    storage: md::ColumnStorageData,
    ids: Vec<u32>,
    partitions: Option<Vec<md::PartitionSegments>>,
}

struct Encoder<'e> {
    model: &'e SemanticModel,
    given: Given<'e>,
    partitions: &'e [PartitionRows],
    collation: Collation,
    /// Relationship key equality: the stored-text identity of the model's culture, applied to
    /// stored values (en-US: `a` = `A` but `à` ≠ `À`).
    keys: TextStorage,
    /// Encoded new columns by lower-cased (table, column), shared between stages.
    cache: HashMap<(String, String), Encoded>,
    /// Rows per segment.
    segment_rows: u64,
    /// [`DataModelEditor::with_encoding_room`].
    room: usize,
    /// [`DataModelEditor::with_set_aside`].
    aside: Option<&'e SetAside>,
}

/// Fewest rows of a table whose columns are encoded several at once.
const ENCODE_AHEAD_ROWS: usize = 1 << 12;

/// Most bytes the columns encoded at once hold beside the result, about.
pub const ENCODE_AHEAD_BYTES: usize = 512 << 20;

/// What a row takes while its column is encoded, about: its packed form, and its id in the segments
/// being written or checked.
pub const ENCODE_ROW_BYTES: usize = 16;

/// What a distinct text takes, beside its bytes, while its column is encoded, about: its handle, its place in
/// the order and what is made of it.
const ENCODE_TEXT_BYTES: usize = 40;

/// The distinct texts held as cells from which they are encoded as those of a [`TextPool`] are: what is read
/// back of the file is then compared where it is, instead of being made into as many cells.
const POOLED_TEXTS: usize = if cfg!(test) { 8 } else { 1 << 12 };

/// The key of a column in [`Encoder::cache`].
fn cache_key(table: &str, c: &Column) -> (String, String) {
    (table.to_lowercase(), c.name.to_lowercase())
}

fn logical_type(t: DataType) -> Option<LogicalType> {
    Some(match t {
        DataType::String => LogicalType::String,
        DataType::Int64 => LogicalType::Int64,
        DataType::Double => LogicalType::Double,
        DataType::Decimal => LogicalType::Decimal,
        DataType::DateTime => LogicalType::DateTime,
        DataType::Boolean => LogicalType::Boolean,
        _ => return None,
    })
}

impl<'e> Encoder<'e> {
    fn model_table(&self, name: &str) -> Option<&'e Table> {
        let model: &'e SemanticModel = self.model;
        find(&model.tables, name, |t| &t.name)
    }

    /// Rows of each partition of a new or replaced table: empty for one partition; for
    /// several, the caller's [`PartitionRows`], which must cover every row.
    fn partition_counts(&self, t: &Table, rows: usize) -> Result<Vec<u64>, Error> {
        if t.partitions.len() <= 1 {
            return Ok(Vec::new());
        }
        let object = format!("table '{}'", t.name);
        let counts = self
            .partitions
            .iter()
            .find(|p| eq(&p.table, &t.name))
            .map(|p| p.rows.clone())
            .ok_or_else(|| {
                structural(format!(
                    "{object}: {} partitions, but the rows of each were not given",
                    t.partitions.len()
                ))
            })?;
        let total = counts.iter().fold(0u64, |a, &n| a.saturating_add(n));
        if counts.len() != t.partitions.len() || total != rows as u64 {
            return Err(structural(format!(
                "{object}: {} partition row counts adding up to {total}, for {} partitions and {rows} rows",
                counts.len(),
                t.partitions.len()
            )));
        }
        Ok(counts)
    }

    /// Every table and column that needs data has it, with consistent row counts.
    fn check_data(&self, ch: &Changes) -> Result<(), Error> {
        let mut problems = Vec::new();
        for name in ch.tables_needing_data() {
            let Some(t) = self.model_table(name) else { continue };
            let Some(rows) = self.given.rows(name) else {
                problems.push(format!("table '{name}': no data was supplied"));
                continue;
            };
            if rows > MAX_ROWS {
                problems.push(format!("table '{name}': more than {MAX_ROWS} rows"));
            }
            for c in t.columns.iter().filter(|c| !is_row_number(c)) {
                match self.values_of(name, &c.name) {
                    None if self.cache.contains_key(&cache_key(name, c)) => {}
                    None => problems.push(format!("column '{name}'[{}]: no data was supplied", c.name)),
                    Some(cv) if cv.len() != rows => problems.push(format!(
                        "column '{name}'[{}]: {} values, the table has {rows} rows",
                        c.name,
                        cv.len()
                    )),
                    Some(_) => {}
                }
                if logical_type(c.data_type).is_none() {
                    problems.push(format!(
                        "column '{name}'[{}]: data type {} cannot be stored",
                        c.name,
                        c.data_type.as_tmsl().unwrap_or("unknown")
                    ));
                }
            }
        }
        for (table, column) in &ch.redefined_columns {
            let mut given = self.given.replaced.iter();
            if !given.any(|(t, c)| eq(t, table) && eq(c, column)) {
                problems.push(format!(
                    "column '{table}'[{column}]: its definition changed and no data was supplied"
                ));
            }
        }
        for (table, column) in &ch.added_columns {
            if self.values_of(table, column).is_none() {
                problems.push(format!("column '{table}'[{column}]: no data was supplied"));
            }
        }
        if problems.is_empty() {
            Ok(())
        } else {
            Err(structural(problems.join("; ")))
        }
    }

    /// How the engine stores the text of column `c` of `table`: per the model's culture, trimmed
    /// when it comes from an import partition (not from DAX).
    fn text_storage(&self, table: &str, c: &Column) -> TextStorage {
        let calculated_table = self.model_table(table).is_some_and(|t| {
            t.partitions
                .iter()
                .any(|p| p.source_type.eq_ignore_ascii_case("calculated"))
        });
        let imported = c.expression.is_none() && !calculated_table;
        TextStorage::for_culture(self.model.culture.as_deref().unwrap_or("en-US"), imported)
    }

    /// Whether `(table, column)` is stored as a unique "one" end of a relationship of the edited
    /// model (hash-encoded).
    fn is_to_end(&self, table: &str, column: &str) -> bool {
        is_one_end(self.model, table, column)
    }

    /// Whether `(table, column)` is the many side of a relationship that has an index: one entry for
    /// each of its data ids.
    fn is_many_end(&self, table: &str, column: &str) -> bool {
        self.model.relationships.iter().any(|r| {
            let (from, to) = unique_ends(r);
            !from && to && eq(&r.from_table, table) && eq(&r.from_column, column)
        })
    }

    /// Whether a relationship of the edited model has `(table, column)` as an end.
    fn is_related(&self, table: &str, column: &str) -> bool {
        is_related(self.model, table, column)
    }

    /// The values of a new or replaced table's column, or of a new column.
    fn values_of(&self, table: &str, column: &str) -> Option<Values<'e>> {
        let key = (table.to_lowercase(), column.to_lowercase());
        self.given.columns.get(&key).cloned()
    }

    /// `values` as the engine stores them: text canonicalized per [`Self::text_storage`] (one
    /// spelling per equivalent value, the first one seen; imported values lose trailing blanks).
    /// `None`: `values` are already so.
    fn stored_text(
        &self,
        table: &str,
        c: &Column,
        values: &CodedColumn,
    ) -> Result<Option<CodedColumn>, bicraft_vertipaq::Error> {
        if logical_type(c.data_type) != Some(LogicalType::String) {
            return Ok(None);
        }
        let storage = self.text_storage(table, c);
        if values.is_canonical(&storage) {
            return Ok(None);
        }
        values.map_distinct(|d| storage.canonicalize(d)).map(Some)
    }

    /// A new column of a table of several partitions (incremental refresh policy ranges, hybrid
    /// tables): the segments of each partition (`counts` rows each, storage order), of the data ids
    /// the whole column was given (`ids`, by the code of each value), so that every partition shares
    /// its dictionary, `.hidx` and `H$`. The `ColumnStorage` RLE statistics become the sums
    /// over every partition's segments, as the engine stores them.
    fn split_partitions(
        &self,
        table: &str,
        c: &Column,
        values: &CodedColumn,
        counts: &[u64],
        storage: md::ColumnStorageData,
        ids: &[u32],
    ) -> Result<(md::ColumnStorageData, Vec<md::PartitionSegments>), Error> {
        let object = format!("column '{table}'[{}]", c.name);
        let fail = |e: &dyn std::fmt::Display| structural(format!("{object}: {e}"));
        let total = counts.iter().fold(0u64, |a, &n| a.saturating_add(n));
        if total != values.len() as u64 {
            return Err(fail(&format!(
                "{} values, the partitions store {total} rows",
                values.len()
            )));
        }
        let canonical = self.stored_text(table, c, values).map_err(|e| fail(&e))?;
        let values = canonical.as_ref().unwrap_or(values);
        if ids.len() != values.distinct_len() {
            return Err(fail(&"internal check failed: its values are not those encoded"));
        }
        let kind = match storage.dictionary.kind {
            1 => EncodingKind::Hash,
            _ => EncodingKind::Value,
        };
        let options = EncodeOptions {
            segment_base_id: if c.expression.is_some() { 0 } else { 1 },
            max_rows: MAX_ROWS as u64,
            segment_rows: self.segment_rows,
            ..EncodeOptions::default()
        };
        let mut at = 0usize;
        let mut ranges = Vec::with_capacity(counts.len());
        for &n in counts {
            let rows = usize::try_from(n).map_err(|_| fail(&"partition too large"))?;
            ranges.push((at, rows));
            at = at.saturating_add(rows);
        }
        let made = bicraft_scan::pool::map(ranges.len(), |i| {
            let range = ranges.get(i).copied().unwrap_or_default();
            encode_rows(values, range, ids, kind, &options)
        });
        let made = made.ok_or_else(|| fail(&"a partition was not encoded"))?;
        let mut parts = Vec::with_capacity(counts.len());
        let (mut rle, mut others) = (0u64, 0u64);
        for (p, &n) in made.into_iter().zip(counts) {
            let p = p
                .map_err(|e| fail(&e))?
                .ok_or_else(|| fail(&"partition rows out of range"))?;
            for s in &p.segments {
                rle = rle.saturating_add(s.rle_runs);
                others = others.saturating_add(s.others_rle_runs);
            }
            parts.push(md::PartitionSegments {
                idf: kept(self.aside, p.idf),
                idfmeta: p.idfmeta.into(),
                segment_count: to_i64(p.segments.len() as u64),
                rows: to_i64(n),
            });
        }
        let mut data = storage;
        data.statistics.rle_runs = to_i64(rle);
        data.statistics.others_rle_runs = to_i64(others);
        if let Some(first) = parts.first() {
            data.idf = first.idf.clone();
            data.idfmeta = first.idfmeta.clone();
            data.segment_count = first.segment_count;
        }
        Ok((data, parts))
    }

    /// The column encoded, in the cache.
    fn encode(
        &mut self,
        table: &str,
        c: &Column,
        values: &CodedColumn,
        store: &Store<'_>,
    ) -> Result<&mut Encoded, Error> {
        let key = cache_key(table, c);
        if !self.cache.contains_key(&key) {
            let out = self.encoded(table, c, values, Some(store), &[])?;
            self.cache.insert(key.clone(), out);
        }
        self.cache
            .get_mut(&key)
            .ok_or_else(|| structural(format!("column '{table}'[{}]: not encoded", c.name)))
    }

    /// The files of a new column, taken from the cache: a stage that asks for them again, which none does
    /// today, has them encoded again. The data ids of its values come with them when the column is still
    /// to be `split` between partitions; when it is split already, the segments of each do.
    fn take_storage(
        &mut self,
        table: &str,
        c: &Column,
        store: &Store<'_>,
        split: bool,
    ) -> Result<Taken, Error> {
        let key = cache_key(table, c);
        if self.cache.get(&key).is_some_and(|e| e.storage.is_none()) {
            self.cache.remove(&key);
        }
        if !self.cache.contains_key(&key) {
            let values = self
                .values_of(table, &c.name)
                .ok_or_else(|| structural(format!("column '{table}'[{}]: no data was supplied", c.name)))?;
            self.encode(table, c, &values, store)?;
        }
        let e = self
            .cache
            .get_mut(&key)
            .ok_or_else(|| structural(format!("column '{table}'[{}]: not encoded", c.name)))?;
        let storage = e
            .storage
            .take()
            .ok_or_else(|| structural(format!("column '{table}'[{}]: not encoded", c.name)))?;
        let partitions = e.split.take();
        let ids = match e.members {
            // (a level's stay for its hierarchy)
            Some(_) if split && partitions.is_none() => e.ids.clone(),
            Some(_) => Vec::new(),
            None => std::mem::take(&mut e.ids),
        };
        Ok(Taken {
            storage,
            ids,
            partitions,
        })
    }

    /// [`Self::encoded`], without the ids that only a later split between partitions asks for.
    fn encoded_in_parts(
        &self,
        table: &str,
        c: &Column,
        values: &CodedColumn,
        counts: &[u64],
        store: Option<&Store<'_>>,
    ) -> Result<Encoded, Error> {
        let mut e = self.encoded(table, c, values, store, counts)?;
        if e.members.is_none() {
            e.ids = Vec::new();
        }
        Ok(e)
    }

    /// Encodes the columns of `t` not encoded yet, as many at once on the scan pool as
    /// [`Encoder::room`] lets, the next one started as soon as one ends, those of the most
    /// distinct values first: [`Self::encode`] then finds them. One that fails is left to it. In
    /// the `last` stage, values nothing asks for again are let go of as each column ends. `counts`: the
    /// rows of each partition of a table of several, whose segments are encoded with the column.
    fn encode_ahead(
        &mut self,
        t: &Table,
        rows: usize,
        counts: &[u64],
        store: Option<&Store<'_>>,
        last: bool,
    ) {
        if rows < ENCODE_AHEAD_ROWS {
            return;
        }
        let mut todo = Vec::new();
        for c in t.columns.iter().filter(|c| !is_row_number(c)) {
            let key = cache_key(&t.name, c);
            if self.cache.contains_key(&key) {
                continue;
            }
            let values = if last && !asked_again(self.model, t, &c.name) {
                self.given.columns.remove(&key)
            } else {
                self.given.columns.get(&key).cloned()
            };
            todo.extend(values.map(|v| (c, v.distinct_len(), Mutex::new(Some(v)))));
        }
        todo.sort_by_key(|(_, distinct, _)| std::cmp::Reverse(*distinct));
        let at_once = (self.room / rows.saturating_mul(ENCODE_ROW_BYTES).max(1)).max(1);
        let this = &*self;
        let one = |(c, _, values): &(&Column, usize, Mutex<Option<Values<'_>>>)| {
            let mut held = values.lock().unwrap_or_else(PoisonError::into_inner);
            let e = this
                .encoded_in_parts(&t.name, c, held.as_deref()?, counts, store)
                .ok()?;
            *held = None;
            Some((cache_key(&t.name, c), e))
        };
        // columns of texts that would take all the room are encoded one after the other, the largest first,
        // each by every thread
        let work = |values: &Mutex<Option<Values<'_>>>| {
            let held = values.lock().unwrap_or_else(PoisonError::into_inner);
            let texts = held.as_deref().and_then(|v| v.pool()).map_or(0, |texts| {
                texts
                    .text_bytes()
                    .saturating_add(texts.len().saturating_mul(ENCODE_TEXT_BYTES))
            });
            Some(texts).filter(|texts| *texts > this.room)
        };
        let mut large: Vec<_> = todo.iter().filter_map(|c| Some((work(&c.2)?, c))).collect();
        large.sort_by_key(|(work, _)| std::cmp::Reverse(*work));
        let apart = large.into_iter().filter_map(|(_, c)| {
            // (what loading the table used, then the texts of the column before, are let go of)
            bicraft_mem::give_back();
            one(c)
        });
        let apart: Vec<_> = apart.collect();
        let next = AtomicUsize::new(0);
        let lane = |_: usize| {
            let mut done = Vec::new();
            while let Some(column) = todo.get(next.fetch_add(1, Ordering::Relaxed)) {
                done.extend(one(column));
            }
            done
        };
        let done = bicraft_scan::pool::map(at_once.min(todo.len()), lane).unwrap_or_default();
        self.cache
            .extend(apart.into_iter().chain(done.into_iter().flatten()));
        for (c, _, values) in todo {
            if let Some(v) = values.into_inner().unwrap_or_else(PoisonError::into_inner) {
                self.given.columns.insert(cache_key(&t.name, c), v);
            }
        }
    }

    /// The column encoded: [`Self::encode`] without the cache. `counts`: the rows of each partition, for a table of several,
    /// each then having segments of its own ([`Encoded::split`]) as [`Self::split_partitions`] makes them.
    fn encoded(
        &self,
        table: &str,
        c: &Column,
        values: &CodedColumn,
        store: Option<&Store<'_>>,
        counts: &[u64],
    ) -> Result<Encoded, Error> {
        let object = format!("column '{table}'[{}]", c.name);
        let fail = |e: &dyn std::fmt::Display| structural(format!("{object}: {e}"));
        let logical = logical_type(c.data_type).ok_or_else(|| fail(&"data type cannot be stored"))?;
        let options = EncodeOptions {
            encoding: if self.is_to_end(table, &c.name) {
                EncodingRequest::Hash
            } else {
                EncodingRequest::Auto
            },
            segment_base_id: if c.expression.is_some() { 0 } else { 1 },
            indexes_ids: self.is_many_end(table, &c.name),
            max_rows: MAX_ROWS as u64,
            segment_rows: self.segment_rows,
            ..EncodeOptions::default()
        };
        // Text as the engine stores it: one dictionary entry per equivalent string (the first one
        // seen), so "a" after "A" reads back as "A"; imported values lose trailing blanks.
        let canonical = self.stored_text(table, c, values).map_err(|e| fail(&e))?;
        let values = canonical.as_ref().unwrap_or(values);
        // (texts left where they were read are compared there, unless their values are asked for)
        let text = c.sort_by_column.is_none() && logical == LogicalType::String;
        // (those of many cells are copied next to one another, less than the file's read back would take)
        let texts = match values.pool() {
            Some(pool) => Some(Arc::clone(pool)),
            None if text && values.distinct_len() > POOLED_TEXTS => TextPool::of_column(values),
            None => None,
        };
        let pooled = texts.filter(|t| text && !t.is_empty());
        let texts = pooled.as_deref();
        let in_mdx = md::column_available_in_mdx(&c.extra);
        // (sorted before their files take memory too)
        let places = texts.filter(|_| in_mdx).map(|t| text_places(t, &self.collation));
        if texts.is_some_and(|t| t.text_bytes() > self.room / 4) {
            bicraft_mem::give_back();
        }
        let parts: Option<Vec<usize>> = counts.iter().map(|n| usize::try_from(*n).ok()).collect();
        let parts = parts.ok_or_else(|| fail(&"partition too large"))?;
        let enc = encode_aside(values, texts, logical, &options, &parts, &on_pool, self.aside);
        let mut enc = enc.map_err(|e| fail(&e))?;
        let ids = std::mem::take(&mut enc.ids);
        let s = &enc.stats;
        // Read the written column back: every row must have the data id of its value.
        let limits = bicraft_vertipaq::Limits {
            max_rows: MAX_ROWS as u64,
            ..bicraft_vertipaq::Limits::default()
        };
        let back = |idf: &[u8], idfmeta: &[u8], rows: std::ops::Range<usize>| {
            let meta = parse_idfmeta(idfmeta).map_err(|e| fail(&e))?;
            rows_read_back(idf, &meta, &limits, (values.codes(), rows), &ids).map_err(|e| fail(&e))
        };
        let (idf, idfmeta) = (std::mem::take(&mut enc.idf), std::mem::take(&mut enc.idfmeta));
        let mut same_ids = counts.len() == enc.partitions.len();
        let first: md::PartitionSegments;
        let mut split = None;
        if counts.is_empty() {
            same_ids = back(&idf, &idfmeta, 0..values.len())?;
            first = md::PartitionSegments {
                idf: kept(self.aside, idf),
                idfmeta: idfmeta.into(),
                segment_count: to_i64(s.segment_count()),
                rows: to_i64(s.rows),
            };
        } else {
            let mut made = Vec::with_capacity(counts.len());
            let mut from = 0usize;
            for (p, rows) in std::mem::take(&mut enc.partitions).into_iter().zip(parts) {
                let to = from.saturating_add(rows);
                same_ids = same_ids && back(&p.idf, &p.idfmeta, from..to)?;
                from = to;
                made.push(md::PartitionSegments {
                    idf: kept(self.aside, p.idf),
                    idfmeta: p.idfmeta.into(),
                    segment_count: to_i64(p.segments.len() as u64),
                    rows: to_i64(rows as u64),
                });
            }
            first = made
                .first()
                .cloned()
                .ok_or_else(|| fail(&"no partition was encoded"))?;
            split = Some(made);
        }
        let encoding = match s.kind {
            EncodingKind::Hash => ColumnEncoding::hash(s.storage_type),
            _ => ColumnEncoding::value(s.base_id, s.magnitude, s.storage_type),
        }
        .with_logical_type(Some(logical));
        // Round trip: the stored values must be the given ones.
        let not_the_same =
            || fail(&"internal check failed: the encoded column does not decode to its values");
        // the ids of numbers in the order of the values, when each value has one of its own
        let numbers = matches!(s.storage_type, StorageType::Long | StorageType::Real)
            && values.distinct_len() as u64 == s.distinct_values.saturating_add(1);
        let alike = match s.kind {
            _ if !numbers || !in_mdx || c.sort_by_column.is_some() => false,
            EncodingKind::Hash => are_numbers_alike(values),
            EncodingKind::Value => true,
            EncodingKind::Raw => false,
        };
        let mut ordered = None;
        let mut ends = [None, None];
        let related = self.is_related(table, &c.name);
        let dictionary_file;
        let entries = if let Some(texts) = texts {
            let file = enc.dictionary.take().ok_or_else(not_the_same)?;
            let file = texts_read_back(file, texts, &ids).map_err(|e| fail(&e))?;
            dictionary_file = Some(file.filter(|_| same_ids).ok_or_else(not_the_same)?);
            Vec::new()
        } else {
            dictionary_file = enc.dictionary.take();
            let mut dictionary = match &dictionary_file {
                Some(d) => {
                    let file = d.read().map_err(|e| fail(&e))?;
                    Some(parse_dictionary(&file).map_err(|e| fail(&e))?)
                }
                None => None,
            };
            let back = match alike {
                true => numbers_read_back(&ids, dictionary.as_ref(), encoding, values)
                    .map(|same| same.then(Vec::new)),
                false => read_back(&ids, dictionary.take(), encoding, values),
            };
            let back = back.map_err(|e| fail(&e))?;
            let entries = back.filter(|_| same_ids).ok_or_else(not_the_same)?;
            // (they are sorted without the values read back beside them)
            drop(dictionary);
            if alike {
                let ids = match s.kind {
                    EncodingKind::Value => std::mem::take(&mut enc.sorted),
                    _ => number_members(values, &ids).ok_or_else(not_the_same)?,
                };
                let two: Vec<u32> = ids.first().into_iter().chain(ids.last()).copied().collect();
                let two = match &dictionary_file {
                    Some(file) => numbers_of(file, &two, logical).ok_or_else(not_the_same)?,
                    None => ids_to_values(&two, None, encoding).map_err(|e| fail(&e))?,
                };
                ends = [two.first().cloned(), two.last().cloned()];
                ordered = Some(ids);
            }
            entries
        };

        let level = self.model_table(table).is_some_and(|t| is_level(t, &c.name));
        let mut members = None;
        let hierarchy = if in_mdx && values.is_empty() {
            // A column without rows: no dictionary file, no `H$` table, nothing materialized,
            // as the engine stores an empty table (`datamodel-fresh.md`, "Tables without rows").
            members = level.then(Vec::new);
            Some(md::AttributeHierarchyData {
                materialization_type: 2,
                distinct_data_count: 0,
                min_value: None,
                max_value: None,
                string_value_max_length: 0,
                hidx: None,
                system_table: None,
            })
        } else if in_mdx {
            let sort_keys = match c.sort_by_column.as_deref() {
                Some(by) => Some(self.sort_keys(table, by, &row_ids(values, &ids), store)?),
                None => None,
            };
            let hash = s.kind == EncodingKind::Hash;
            let h = match (texts.zip(places), ordered) {
                (Some((texts, places)), _) => build_text_hierarchy(texts, places, s.has_nulls),
                (None, Some(ids)) => build_ordered_hierarchy(ids, s.has_nulls, ends, hash),
                (None, None) => build_attribute_hierarchy_with(
                    &entries,
                    &self.collation,
                    &AttributeHierarchyOptions {
                        sort_by: sort_keys.as_deref(),
                        id_to_pos: hash,
                    },
                ),
            };
            let h = h.map_err(|e| fail(&e))?;
            let mut data = md::AttributeHierarchyData {
                materialization_type: h.materialization_type,
                distinct_data_count: to_i64(h.distinct_data_count),
                min_value: h.min_value.as_ref().map(value_text),
                max_value: h.max_value.as_ref().map(value_text),
                string_value_max_length: to_i64(h.string_value_max_length),
                hidx: if hash { None } else { enc.hidx.take() },
                system_table: None,
            };
            members = level.then(|| h.members().to_vec());
            data.system_table = Some(system_table(h.into_written(), self.aside).map_err(|e| fail(&e))?);
            Some(data)
        } else {
            None
        };
        let keys = if !related {
            Keys::none()
        } else if let Some(texts) = &pooled {
            Keys::of_texts(Arc::clone(texts), s.has_nulls)
        } else {
            let number = matches!(s.storage_type, StorageType::Long | StorageType::Real);
            let there = match (s.kind, &dictionary_file) {
                (EncodingKind::Hash, Some(file)) if number => Keys::of_file(file, logical, s.has_nulls),
                (EncodingKind::Value, _) => {
                    let given = ids.iter().copied().skip(1);
                    let blank = s.has_nulls.then_some(NULL_DATA_ID);
                    Some(Keys::of_ids(given.chain(blank), encoding))
                }
                _ => None,
            };
            match there {
                Some(keys) => keys,
                // (the entries were let go of once in order)
                None if alike => return Err(fail(&"its dictionary cannot be read")),
                None => Keys::of_cells(entries),
            }
        };
        let mut dictionary = dictionary_data(s, dictionary_file);
        if values.is_empty() {
            dictionary.file = None;
        }
        let storage = md::ColumnStorageData {
            segment_count: first.segment_count,
            dictionary,
            statistics: statistics(s),
            hierarchy,
            idf: first.idf,
            idfmeta: first.idfmeta,
        };
        Ok(Encoded {
            storage: Some(storage),
            keys,
            ids,
            members,
            split,
            encoding,
        })
    }

    /// Sort key of each data id: the sort-by column's value on the first row carrying it.
    fn sort_keys(
        &self,
        table: &str,
        by: &str,
        ids: &[u32],
        store: Option<&Store<'_>>,
    ) -> Result<Vec<(u32, CellValue)>, Error> {
        let values = match self.values_of(table, by) {
            Some(v) => v,
            None => {
                let store = store.ok_or_else(|| {
                    structural(format!(
                        "column '{table}'[{by}] (sort-by column): no data was supplied"
                    ))
                })?;
                let s = store.column(table, by).map_err(structural)?;
                let rows = coded_rows(&s.ids, s.dictionary.as_ref(), s.encoding)
                    .map_err(|e| structural(format!("'{table}'[{by}]: {e}")))?;
                Values::Owned(Arc::new(rows))
            }
        };
        if values.len() != ids.len() {
            return Err(structural(format!(
                "column '{table}'[{by}] (sort-by column) has {} rows, not {}",
                values.len(),
                ids.len()
            )));
        }
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for (id, v) in ids.iter().zip(values.iter()) {
            if seen.insert(*id) {
                out.push((*id, v.clone()));
            }
        }
        Ok(out)
    }

    /// The keys of a relationship end, as stored: new values when the column is being written
    /// (text deduplicated and trimmed as the engine stores it), else decoded from the backup. `one`: it is
    /// a unique end, whose rows are asked for.
    fn end(&mut self, table: &str, column: &str, one: bool, store: &Store<'_>) -> Result<End<'e>, Error> {
        let key = (table.to_lowercase(), column.to_lowercase());
        if let (false, Some(e)) = (one, self.cache.get(&key)) {
            return Ok(End {
                keys: e.keys.clone(),
                rows: None,
            });
        }
        if let Some(values) = self.values_of(table, column) {
            let c = self
                .model_table(table)
                .and_then(|t| find(&t.columns, column, |x| &x.name))
                .ok_or_else(|| structural(format!("column '{table}'[{column}] not found")))?;
            let keys = self.encode(table, c, &values, store)?.keys.clone();
            let rows = self
                .stored_text(table, c, &values)
                .map_err(|e| structural(format!("'{table}'[{column}]: {e}")))?
                .map_or(values, |rows| Values::Owned(Arc::new(rows)));
            return Ok(End {
                keys,
                rows: Some(rows),
            });
        }
        let s = store.column(table, column).map_err(structural)?;
        let fail = |e: bicraft_vertipaq::Error| structural(format!("'{table}'[{column}]: {e}"));
        let hash = s.encoding.kind == EncodingKind::Hash;
        let blank = s.ids.contains(&NULL_DATA_ID);
        let valued = s.ids.iter().any(|id| *id != NULL_DATA_ID);
        let of_ids = (!hash).then(|| Keys::of_ids(s.ids.iter().copied(), s.encoding));
        let rows = one.then(|| coded_ids(s.ids, s.dictionary.as_ref(), s.encoding));
        let rows = rows.transpose().map_err(fail)?;
        let keys = match (of_ids, s.dictionary) {
            (Some(keys), _) => keys,
            (None, Some(d)) => Keys::of_dictionary(d, s.encoding, blank),
            (None, None) if valued => return Err(fail(bicraft_vertipaq::Error::MissingDictionary)),
            (None, None) => {
                let blank = blank.then_some((NULL_DATA_ID, CellValue::Null));
                Keys::of_cells(blank.into_iter().collect())
            }
        };
        Ok(End {
            keys,
            rows: rows.map(|rows| Values::Owned(Arc::new(rows))),
        })
    }

    /// Options of a table's row-number column.
    fn row_number_options(&self) -> EncodeOptions {
        EncodeOptions {
            max_rows: MAX_ROWS as u64,
            segment_rows: self.segment_rows,
            ..EncodeOptions::default()
        }
    }

    /// The encoded data of one stage; no other follows the `last` one.
    fn encode_stage(
        &mut self,
        ch: &Changes,
        stage: &SemanticModel,
        store: &Store<'_>,
        first: bool,
        last: bool,
    ) -> Result<md::EncodedData, Error> {
        let mut out = md::EncodedData::default();
        for name in &ch.added_tables {
            let Some(t) = find(&stage.tables, name, |x| &x.name) else {
                continue;
            };
            let Some(rows) = self.given.rows(name) else {
                return Err(structural(format!("table '{name}': no data was supplied")));
            };
            let counts = self.partition_counts(t, rows)?;
            let rn_options = self.row_number_options();
            let rn = encode_row_number(rows as u64, &rn_options)
                .map_err(|e| structural(format!("table '{name}': {e}")))?;
            let mut segment_map = md::SegmentMap::partition(
                to_i64(rows as u64),
                to_i64(rn.stats.segment_count()),
                to_i64(rn.stats.records_per_segment),
            );
            let mut row_number = row_number_data(&rn, rows);
            // Several partitions: row numbers continue across them (engine-observed).
            let mut parts: Vec<md::EncodedPartition> = Vec::with_capacity(counts.len());
            let (mut first, mut segments, mut rle) = (0u64, 0u64, 0u64);
            let refreshed = self
                .partitions
                .iter()
                .find(|p| eq(&p.table, &t.name))
                .map(|p| p.refreshed.as_slice())
                .unwrap_or_default();
            for (i, &n) in counts.iter().enumerate() {
                let p = bicraft_vertipaq::encode::encode_row_number_from(first, n, &rn_options)
                    .map_err(|e| structural(format!("table '{name}': {e}")))?;
                first = first.saturating_add(n);
                segments = segments.saturating_add(p.stats.segment_count());
                rle = rle.saturating_add(p.stats.rle_runs());
                parts.push(md::EncodedPartition {
                    refreshed: refreshed.get(i).copied().flatten(),
                    segment_map: md::SegmentMap::partition(
                        to_i64(n),
                        to_i64(p.stats.segment_count()),
                        to_i64(p.stats.records_per_segment),
                    ),
                    row_number: md::PartitionSegments {
                        idf: p.idf.into(),
                        idfmeta: p.idfmeta.into(),
                        segment_count: to_i64(p.stats.segment_count()),
                        rows: to_i64(n),
                    },
                    columns: Vec::new(),
                });
            }
            if !parts.is_empty() {
                segment_map = md::SegmentMap::partition(
                    segment_map.record_count,
                    to_i64(segments),
                    segment_map.records_per_segment,
                );
                row_number.segment_count = to_i64(segments);
                row_number.statistics.rle_runs = to_i64(rle);
            }
            self.encode_ahead(t, rows, &counts, Some(store), last);
            let mut columns = Vec::new();
            for c in t.columns.iter().filter(|c| !is_row_number(c)) {
                let taken = self.take_storage(&t.name, c, store, !parts.is_empty())?;
                if parts.is_empty() {
                    columns.push((c.name.clone(), taken.storage));
                    continue;
                }
                let (data, segs) = match taken.partitions {
                    Some(segs) => (taken.storage, segs),
                    None => {
                        let values = self.values_of(&t.name, &c.name).ok_or_else(|| {
                            structural(format!("column '{name}'[{}]: no data was supplied", c.name))
                        })?;
                        self.split_partitions(&t.name, c, &values, &counts, taken.storage, &taken.ids)?
                    }
                };
                for (p, seg) in parts.iter_mut().zip(segs) {
                    p.columns.push((c.name.clone(), seg));
                }
                columns.push((c.name.clone(), data));
            }
            out.tables.push(md::EncodedTable {
                name: t.name.clone(),
                segment_map,
                row_number,
                columns,
                refreshed: refreshed.first().copied().flatten().filter(|_| parts.is_empty()),
                partitions: parts,
            });
        }
        for (table, column) in &ch.added_columns {
            out.columns.extend(self.new_column(stage, table, column, store)?);
        }
        // the kept columns given new values, by the first stage: a later one has them stored
        let mut rebuilt = Changes::default();
        if first {
            let replaced = self.given.replaced.clone();
            for (table, column) in &replaced {
                out.replaced_columns
                    .extend(self.new_column(stage, table, column, store)?);
            }
            let given = |t: &str, c: &str| replaced.iter().any(|(x, y)| eq(x, t) && eq(y, c));
            for r in &stage.relationships {
                if (given(&r.from_table, &r.from_column) || given(&r.to_table, &r.to_column))
                    && !ch.added_relationships.contains(&r.name)
                {
                    rebuilt.added_relationships.push(r.name.clone());
                }
            }
            for t in &stage.tables {
                for h in md::user_hierarchies(t) {
                    let key = (t.name.clone(), h.name.clone());
                    if h.levels.iter().any(|(_, c)| given(&t.name, c)) && !ch.added_hierarchies.contains(&key)
                    {
                        rebuilt.added_hierarchies.push(key);
                    }
                }
            }
        }
        for name in ch.added_relationships.iter().chain(&rebuilt.added_relationships) {
            let Some(r) = stage.relationships.iter().find(|r| &r.name == name) else {
                continue;
            };
            if let Some(e) = self.relationship(r, store)? {
                out.relationships.push(e);
            }
        }
        for (table, name) in ch.added_hierarchies.iter().chain(&rebuilt.added_hierarchies) {
            let Some(t) = find(&stage.tables, table, |x| &x.name) else {
                continue;
            };
            let Some(def) = find(&md::user_hierarchies(t), name, |h| &h.name).cloned() else {
                continue;
            };
            out.hierarchies.push(self.hierarchy(t, &def, store)?);
        }
        Ok(out)
    }

    /// The values given for `column` of the stored table `table`, encoded for its partitions; `None`
    /// when `stage` does not have it.
    fn new_column(
        &mut self,
        stage: &SemanticModel,
        table: &str,
        column: &str,
        store: &Store<'_>,
    ) -> Result<Option<md::EncodedNewColumn>, Error> {
        let Some(c) =
            find(&stage.tables, table, |x| &x.name).and_then(|t| find(&t.columns, column, |x| &x.name))
        else {
            return Ok(None);
        };
        let values = self
            .values_of(table, column)
            .ok_or_else(|| structural(format!("column '{table}'[{column}]: no data was supplied")))?;
        if let Some(stored) = store.table_rows(table)
            && stored != values.len() as u64
        {
            return Err(structural(format!(
                "column '{table}'[{column}]: {} values, the table stores {stored} rows",
                values.len()
            )));
        }
        let counts = store.partition_rows(table).unwrap_or_default();
        let taken = self.take_storage(table, c, store, counts.len() > 1)?;
        let (data, partitions) = if counts.len() > 1 {
            self.split_partitions(table, c, &values, &counts, taken.storage, &taken.ids)?
        } else {
            (taken.storage, Vec::new())
        };
        Ok(Some(md::EncodedNewColumn {
            table: table.to_string(),
            column: column.to_string(),
            data,
            partitions,
        }))
    }

    /// The `U$` node table of a new user hierarchy: each level's data ids (new values, else the
    /// stored column) and attribute-hierarchy order (the encoder's, else the stored `H$`).
    fn hierarchy(
        &mut self,
        t: &Table,
        def: &md::UserHierarchyDef,
        store: &Store<'_>,
    ) -> Result<md::EncodedHierarchy, Error> {
        let object = format!("hierarchy '{}'[{}]", t.name, def.name);
        let fail = |e: &dyn std::fmt::Display| structural(format!("{object}: {e}"));
        let mut levels = Vec::with_capacity(def.levels.len());
        for (level, column) in &def.levels {
            let c = find(&t.columns, column, |x| &x.name)
                .ok_or_else(|| fail(&format!("level `{level}`: no column `{column}`")))?;
            let (ids, members) = match self.values_of(&t.name, &c.name) {
                Some(values) => {
                    let canonical = self.stored_text(&t.name, c, &values).map_err(|e| fail(&e))?;
                    let e = self.encode(&t.name, c, &values, store)?;
                    let ids = row_ids(canonical.as_ref().unwrap_or(&values), &e.ids);
                    let members = e.members.clone().ok_or_else(|| {
                        fail(&format!(
                            "level `{level}`: column `{column}` has no attribute hierarchy"
                        ))
                    })?;
                    (ids, members)
                }
                None => {
                    let s = store.column(&t.name, &c.name).map_err(structural)?;
                    (
                        s.ids,
                        store.hierarchy_members(&t.name, &c.name).map_err(structural)?,
                    )
                }
            };
            levels.push((
                ids,
                AttributeHierarchy::from_members(members).map_err(|e| fail(&e))?,
            ));
        }
        let refs: Vec<UserHierarchyLevel<'_>> = levels
            .iter()
            .map(|(ids, h)| UserHierarchyLevel {
                data_ids: ids,
                hierarchy: h,
            })
            .collect();
        let u = build_user_hierarchy(&refs).map_err(|e| fail(&e))?;
        Ok(md::EncodedHierarchy {
            table: t.name.clone(),
            name: def.name.clone(),
            nodes: system_table(u.table, self.aside).map_err(|e| fail(&e))?,
            level_starts: u.level_starts,
        })
    }

    /// The stored index(es) of a new relationship: `None` for many-to-many (the engine stores
    /// none), one index for many-to-one, two for one-to-one (`docs/formats/metadata-sqlitedb.md`,
    /// "Rows written for a new relationship").
    fn relationship(
        &mut self,
        r: &Relationship,
        store: &Store<'_>,
    ) -> Result<Option<md::EncodedRelationship>, Error> {
        let object = format!(
            "relationship '{}'[{}] → '{}'[{}]",
            r.from_table, r.from_column, r.to_table, r.to_column
        );
        let from_card = r.from_cardinality.as_deref().unwrap_or("many");
        let to_card = r.to_cardinality.as_deref().unwrap_or("one");
        let one_to_one = match (
            from_card.to_ascii_lowercase().as_str(),
            to_card.to_ascii_lowercase().as_str(),
        ) {
            ("many", "one") => false,
            ("one", "one") => true,
            ("many", "many") => {
                // Resolved at query time: both columns must exist, blanks and duplicates are fine.
                for (t, c) in [(&r.from_table, &r.from_column), (&r.to_table, &r.to_column)] {
                    let found = self
                        .model_table(t)
                        .is_some_and(|x| find(&x.columns, c, |y| &y.name).is_some());
                    if !found {
                        return Err(structural(format!("{object}: column '{t}'[{c}] not found")));
                    }
                }
                return Ok(None);
            }
            _ => {
                return Err(structural(format!(
                    "{object}: {from_card}-to-{to_card} relationships cannot be written (use many-to-one, \
                     one-to-one or many-to-many)"
                )));
            }
        };
        let from = self.end(&r.from_table, &r.from_column, one_to_one, store)?;
        let to = self.end(&r.to_table, &r.to_column, true, store)?;
        let (keys, aside) = (&self.keys, self.aside);
        let unique = |end, t: &str, c: &str, side: &str| {
            unique_end(end, keys).map_err(|e| structural(format!("{object}: the {side} side '{t}'[{c}] {e}")))
        };
        let to_rows = unique(&to, &r.to_table, &r.to_column, "\"one\"")?;
        let index = |a: &End<'_>, b: UniqueRows<'_>, keys: &TextStorage| {
            let index =
                build_index_of(&a.keys, &b, keys).map_err(|e| structural(format!("{object}: {e}")))?;
            let table = system_table(index.table, aside).map_err(|e| structural(format!("{object}: {e}")))?;
            // A blank from value has no match either: Desktop then shows the blank row too.
            let unmatched = index.unmatched > 0 || a.keys.has_blank();
            Ok::<_, Error>((table, unmatched))
        };
        let from_rows = if one_to_one {
            Some(unique(&from, &r.from_table, &r.from_column, "from (one-to-one)")?)
        } else {
            None
        };
        let (forward, unmatched) = index(&from, to_rows, &self.keys)?;
        let mut out = md::EncodedRelationship::new(r.name.clone(), forward, unmatched);
        if let Some(from_rows) = from_rows {
            out.reverse = Some(index(&to, from_rows, &self.keys)?);
        }
        Ok(Some(out))
    }
}

fn to_i64(n: u64) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// The values of the data ids `ids` (one per row): each id's value is read from the dictionary
/// once, not once per row.
fn coded_rows(
    ids: &[u32],
    dictionary: Option<&Dictionary>,
    encoding: ColumnEncoding,
) -> Result<CodedColumn, bicraft_vertipaq::Error> {
    // the place of each id among the distinct ones: a list when the ids are few, as a dictionary's
    // are, else a map
    let most = ids.iter().copied().max().unwrap_or(0) as usize;
    let mut near: Vec<u32> = if most <= ids.len().saturating_mul(4) {
        vec![u32::MAX; most.saturating_add(1)]
    } else {
        Vec::new()
    };
    let mut far: HashMap<u32, u32> = HashMap::new();
    let mut distinct: Vec<u32> = Vec::new();
    let mut codes: Vec<Option<u32>> = Vec::with_capacity(ids.len());
    for &id in ids {
        let slot = match near.get_mut(id as usize) {
            Some(s) => s,
            None => far.entry(id).or_insert(u32::MAX),
        };
        if *slot == u32::MAX {
            *slot = u32::try_from(distinct.len())
                .map_err(|_| bicraft_vertipaq::Error::LimitExceeded("too many distinct values".into()))?;
            distinct.push(id);
        }
        codes.push(Some(*slot));
    }
    let mut rows = CodedColumn::with_capacity(ids.len());
    rows.extend_dictionary(ids_to_values(&distinct, dictionary, encoding)?, codes)?;
    Ok(rows)
}

/// [`coded_rows`], the codes written over the ids.
fn coded_ids(
    mut ids: Vec<u32>,
    dictionary: Option<&Dictionary>,
    encoding: ColumnEncoding,
) -> Result<CodedColumn, bicraft_vertipaq::Error> {
    // each distinct id in the order the rows first have it; its code is one more than its place
    let mut distinct: Vec<u32> = Vec::new();
    let mut new_code = |id: u32| {
        distinct.push(id);
        u32::try_from(distinct.len()).unwrap_or(u32::MAX)
    };
    let most = ids.iter().max().map_or(0, |m| *m as usize);
    if most <= ids.len().saturating_mul(2) {
        let mut code_of = vec![0u32; most.saturating_add(1)];
        for id in &mut ids {
            if let Some(code) = code_of.get_mut(*id as usize) {
                if *code == 0 {
                    *code = new_code(*id);
                }
                *id = *code;
            }
        }
    } else {
        let mut code_of: HashMap<u32, u32> = HashMap::new();
        for id in &mut ids {
            *id = *code_of.entry(*id).or_insert_with(|| new_code(*id));
        }
    }
    CodedColumn::from_codes(ids_to_values(&distinct, dictionary, encoding)?, ids)
}

/// Runs tasks on the scan pool ([`bicraft_vertipaq::encode::Runner`]).
fn on_pool(n: usize, task: &(dyn Fn(usize) + Sync)) -> bool {
    bicraft_scan::pool::run(n, task)
}

/// The data id of each row of `values`, from the id of each distinct value.
fn row_ids(values: &CodedColumn, ids: &[u32]) -> Vec<u32> {
    let id = |c: u32| ids.get(c as usize).copied().unwrap_or(NULL_DATA_ID);
    values.codes().map_range(0, values.len(), id)
}

/// Whether the segments `idf` give each of the rows `rows` of `codes` the data id (`ids`) of its code: the
/// segments are decoded on the scan pool, each one's rows compared and dropped.
fn rows_read_back(
    idf: &[u8],
    meta: &bicraft_vertipaq::ColumnMeta,
    limits: &bicraft_vertipaq::Limits,
    (codes, rows): (&Codes, std::ops::Range<usize>),
    ids: &[u32],
) -> Result<bool, bicraft_vertipaq::Error> {
    if meta.row_count() != Some(rows.len() as u64) {
        return Ok(false);
    }
    let blocks = bicraft_vertipaq::split_idf(idf, meta)?;
    let mut parts = Vec::with_capacity(blocks.len());
    let mut from = rows.start;
    for (seg, block) in meta.segments.iter().zip(&blocks) {
        let n = usize::try_from(seg.records).unwrap_or(usize::MAX);
        parts.push((seg, block, from, n));
        from = from.saturating_add(n);
    }
    let same = bicraft_scan::pool::map(parts.len(), |i| {
        let Some((seg, block, from, n)) = parts.get(i) else {
            return Ok(false);
        };
        let mut back = Vec::new();
        bicraft_vertipaq::idf::decode_segment(seg, block, limits, &mut back)?;
        Ok(back.len() == *n && codes.stand_for(*from, &back, |code| ids.get(code as usize).copied()))
    });
    let Some(same) = same else {
        return Ok(false);
    };
    same.into_iter()
        .try_fold(from == rows.end, |all, one| Ok(all && one?))
}

/// The `.dictionary` file `file` back when it holds `texts`, each at the data id its code has in `ids`; `None`
/// when it does not. Its texts are decoded one after the other on the scan pool, and none is kept.
fn texts_read_back(
    file: FileBytes,
    texts: &TextPool,
    ids: &[u32],
) -> Result<Option<FileBytes>, bicraft_vertipaq::Error> {
    let follow = |(id, want): (&u32, u32)| *id == want;
    if ids.len() != texts.len().saturating_add(1)
        || ids.first() != Some(&NULL_DATA_ID)
        || !ids.iter().skip(1).zip(FIRST_DATA_ID..).all(follow)
    {
        return Ok(None);
    }
    if file.is_aside() {
        return Ok(dictionary_holds(&file, texts)?.then_some(file));
    }
    let file = file.into_vec().unwrap_or_default();
    let Some(stored) = StoredDictionary::open(file)?.filter(|d| d.len() == texts.len()) else {
        return Ok(None);
    };
    let same = bicraft_scan::pool::map(texts.len().div_ceil(READ_BACK), |b| {
        let from = b.saturating_mul(READ_BACK);
        let (mut symbols, mut text) = (Vec::new(), String::new());
        for place in from..from.saturating_add(READ_BACK).min(texts.len()) {
            let given = texts.get(place).unwrap_or_default();
            if !stored.holds(place, given, &mut symbols, &mut text)? {
                return Ok(false);
            }
        }
        Ok(true)
    });
    let same = same.unwrap_or_else(|| vec![Ok(false)]);
    let same = same.into_iter().try_fold(true, |all, one| Ok(all && one?))?;
    Ok(same.then(|| stored.into_bytes().into()))
}

/// The values of the data ids `ids`, blanks apart, in the `.dictionary` file of a column of numbers, read where they are.
fn numbers_of(file: &FileBytes, ids: &[u32], logical: LogicalType) -> Option<Vec<CellValue>> {
    let place = |id: &u32| Some(id.checked_sub(FIRST_DATA_ID)? as usize);
    let places = ids.iter().map(place).collect::<Option<Vec<_>>>()?;
    let read = |range: &std::ops::Range<usize>| Some(file.read_range(range.clone()).ok()?.into_owned());
    let values = some_values(file.len(), &places, &mut |ranges| {
        ranges.iter().map(read).collect()
    })?;
    let values = values.into_iter();
    Some(values.map(|v| convert(v, Some(logical))).collect())
}

/// The distinct values [`read_back`] decodes at once.
const READ_BACK: usize = 1 << 16;

/// Whether the ids of numbers (`ids`, by code), all different, decode to the values as stored: a part at a time, on
/// the scan pool, and none is kept.
fn numbers_read_back(
    ids: &[u32],
    dictionary: Option<&Dictionary>,
    encoding: ColumnEncoding,
    values: &CodedColumn,
) -> Result<bool, bicraft_vertipaq::Error> {
    if ids.len() != values.distinct_len() || ids.first() != Some(&NULL_DATA_ID) {
        return Ok(false);
    }
    let parts = bicraft_scan::pool::map(ids.len().div_ceil(READ_BACK), |b| {
        // (the blank's id has no value to compare)
        let from = b.saturating_mul(READ_BACK).max(1);
        let to = b.saturating_add(1).saturating_mul(READ_BACK).min(ids.len());
        let ids = ids.get(from..to).unwrap_or_default();
        let back = ids_to_values(ids, dictionary, encoding)?;
        let same = |(b, code): (&CellValue, usize)| same_as(b, values, code);
        Ok::<_, bicraft_vertipaq::Error>(back.len() == ids.len() && back.iter().zip(from..).all(same))
    });
    let parts = parts.unwrap_or_else(|| vec![Ok(false)]);
    parts.into_iter().try_fold(true, |all, part| Ok(all && part?))
}

/// Every distinct data id with its value of a column whose rows have the data ids `ids`, one per distinct value of
/// `values`, or `None` when those ids do not decode to the values as stored ([`same_cell`]). The
/// entries are in the order the rows first have them.
fn read_back(
    ids: &[u32],
    dictionary: Option<Dictionary>,
    encoding: ColumnEncoding,
    values: &CodedColumn,
) -> Result<Option<Vec<(u32, CellValue)>>, bicraft_vertipaq::Error> {
    if ids.len() != values.distinct_len() {
        return Ok(None);
    }
    // the codes are numbered in the order the rows first have them, but for the blank's, 0
    let mut order: Vec<u32> = (1..ids.len()).map_while(|c| u32::try_from(c).ok()).collect();
    if let Some(row) = values.first_row(0) {
        let met = values.codes().iter().take(row).max().map_or(0, |c| c as usize);
        order.insert(met.min(order.len()), 0);
    }
    let met: Vec<u32> = order
        .iter()
        .filter_map(|&c| ids.get(c as usize).copied())
        .collect();
    // values stored alike (0 and -0) have one id
    let mut sorted = met.clone();
    sorted.sort_unstable();
    let once = sorted.windows(2).all(|w| w.first() != w.last());
    drop(sorted);
    let right = |code: u32, back: &CellValue| same_as(back, values, code as usize);
    if once && values.text_bytes() == 0 {
        // numbers, a part at a time: a column of millions of them is not held once more
        let mut entries = Vec::with_capacity(met.len());
        for (ids, codes) in met.chunks(READ_BACK).zip(order.chunks(READ_BACK)) {
            let back = ids_to_values(ids, dictionary.as_ref(), encoding)?;
            if back.len() != codes.len() || !codes.iter().zip(&back).all(|(&c, b)| right(c, b)) {
                return Ok(None);
            }
            entries.extend(ids.iter().copied().zip(back));
        }
        return Ok(Some(entries));
    }
    let back = if once {
        distinct_ids_to_values(&met, dictionary, encoding)?
    } else {
        ids_to_values(&met, dictionary.as_ref(), encoding)?
    };
    if !order.iter().zip(&back).all(|(&c, b)| right(c, b)) {
        return Ok(None);
    }
    let entries = met.into_iter().zip(back);
    if once {
        return Ok(Some(entries.collect()));
    }
    let mut seen = HashSet::new();
    Ok(Some(entries.filter(|(id, _)| seen.insert(*id)).collect()))
}

/// [`same_cell`] of `a` and the distinct value of `code` in `values`, a number read where it is.
fn same_as(a: &CellValue, values: &CodedColumn, code: usize) -> bool {
    if let Some(numbers) = values.numbers() {
        let given = match code.checked_sub(1) {
            Some(place) => numbers.get(place).map(CellValue::from),
            None => Some(CellValue::Null),
        };
        return given.is_some_and(|v| same_cell(a, &v));
    }
    values.distinct().get(code).is_some_and(|v| same_cell(a, v))
}

/// Equal as stored: numbers by value (an integer stored in a double column reads back as a
/// double), text exactly.
fn same_cell(a: &CellValue, b: &CellValue) -> bool {
    match (a, b) {
        (CellValue::Null, CellValue::Null) => true,
        (CellValue::Int(x), CellValue::Int(y)) | (CellValue::Decimal(x), CellValue::Decimal(y)) => x == y,
        (CellValue::Text(x), CellValue::Text(y)) => x == y,
        (CellValue::Real(x), CellValue::Real(y)) if x.is_nan() && y.is_nan() => true,
        (CellValue::Real(x), CellValue::Int(n)) | (CellValue::Int(n), CellValue::Real(x)) => *x == *n as f64,
        _ => match (
            key_of(a.into(), &TextStorage::exact()),
            key_of(b.into(), &TextStorage::exact()),
        ) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        },
    }
}

/// Hashable key of a relationship value, text compared under `keys`.
#[derive(Hash, PartialEq, Eq)]
enum KeyOf {
    Num(u64),
    /// A whole number no double holds (some past ±2^53): identifiers of 17 to 19 digits, two of
    /// which can have the same nearest double.
    Whole(i64),
    Text(bicraft_vertipaq::system::EquivalenceKey),
    Bool(bool),
}

fn key_of(v: CellRef<'_>, keys: &TextStorage) -> Option<KeyOf> {
    let num = |x: f64| KeyOf::Num(if x == 0.0 { 0 } else { x.to_bits() });
    Some(match v {
        CellRef::Null => return None,
        CellRef::Int(i) if (i as f64) as i128 != i128::from(i) => KeyOf::Whole(i),
        CellRef::Int(i) => num(i as f64),
        CellRef::Real(x) | CellRef::DateTime(x) => num(x),
        CellRef::Decimal(d) => num(d as f64 / 10_000.0),
        CellRef::Bool(b) => KeyOf::Bool(b),
        CellRef::Text(s) => KeyOf::Text(keys.equivalence_key(s)),
    })
}

/// [`unique_rows`] of a relationship's end.
fn unique_end<'c>(end: &'c End<'_>, keys: &TextStorage) -> Result<UniqueRows<'c>, String> {
    let rows = end.rows.as_ref().ok_or("has no rows here")?;
    unique_rows(rows, keys, end.keys.doubles())
}

/// The values of the "one" side of a relationship, one per row, or why it cannot be that side
/// ([`check_unique`]). Its distinct values answer: as many as the rows, they are the rows, and
/// texts canonical for `keys` are not compared again. Else some row is blank or repeats a value,
/// and the rows say which.
fn unique_rows<'c>(
    rows: &'c CodedColumn,
    keys: &TextStorage,
    doubles: bool,
) -> Result<UniqueRows<'c>, String> {
    // (a column has the blank among its distinct values, on a row or not)
    if rows.distinct_len().saturating_sub(1) != rows.len() {
        let value = |code| rows.value(code).unwrap_or(CellRef::Null);
        check_unique(rows.codes().iter().map(value), keys, false, doubles)?;
        return Err("has duplicate values; the \"one\" side must be unique".into());
    }
    if !numbers_apart(rows.values().skip(1), doubles) {
        check_unique(rows.values().skip(1), keys, rows.is_canonical(keys), doubles)?;
    }
    Ok(UniqueRows(rows))
}

/// Whether `distinct`, values told apart as a [`CodedColumn`] tells them, are numbers of one kind whose keys
/// ([`key_of`]) are then apart too: none has to be looked up among the others.
fn numbers_apart<'v>(mut distinct: impl Iterator<Item = CellRef<'v>>, doubles: bool) -> bool {
    // whole numbers up to 2^53 are doubles, and so far below that two of them divided by 10,000 are not one
    let near = |n: i64, bits: u32| n.unsigned_abs() <= 1 << bits;
    let mut kind = None;
    distinct.all(|v| {
        *kind.get_or_insert(std::mem::discriminant(&v)) == std::mem::discriminant(&v)
            && match v {
                CellRef::Int(n) => !doubles || near(n, 53),
                CellRef::Decimal(d) => near(d, 51),
                // (zero has two forms)
                CellRef::Real(x) | CellRef::DateTime(x) => x.to_bits() != (-0.0f64).to_bits(),
                CellRef::Bool(_) => true,
                CellRef::Null | CellRef::Text(_) => false,
            }
    })
}

/// The "one" side of a relationship (stored values, one per row): no blank, no duplicate under
/// `keys`. `texts_differ`: the texts are known to be apart under `keys`. `doubles`: see
/// [`Keys::doubles`].
fn check_unique<'v>(
    rows: impl Iterator<Item = CellRef<'v>>,
    keys: &TextStorage,
    texts_differ: bool,
    doubles: bool,
) -> Result<(), String> {
    let mut seen = HashSet::with_capacity(if texts_differ { 0 } else { rows.size_hint().0 });
    for (i, v) in rows.enumerate() {
        if texts_differ && matches!(v, CellRef::Text(_)) {
            continue;
        }
        let k = match key_of(v, keys) {
            Some(KeyOf::Whole(n)) if doubles => KeyOf::Num((n as f64).to_bits()),
            Some(k) => k,
            None => return Err(format!("has a blank value (row {})", i.saturating_add(1))),
        };
        if !seen.insert(k) {
            return Err(format!(
                "has duplicate values (row {}: {}); the \"one\" side must be unique",
                i.saturating_add(1),
                value_text(&v.into())
            ));
        }
    }
    Ok(())
}

fn dictionary_data(s: &bicraft_vertipaq::encode::ColumnStats, file: Option<FileBytes>) -> md::DictionaryData {
    let file_len = file.as_ref().map_or(0, |d| d.len() as u64);
    md::DictionaryData {
        file,
        kind: match s.kind {
            EncodingKind::Hash => 1,
            _ => 2,
        },
        data_type: match s.storage_type {
            StorageType::Long => 6,
            StorageType::Real => 8,
            StorageType::String => 2,
            StorageType::None => 19,
        },
        base_id: s.base_id,
        magnitude: s.magnitude,
        last_id: i64::from(s.last_id),
        is_nullable: s.is_nullable,
        is_unique: s.is_unique,
        is_operating_on_32: s.is_operating_on_32,
        flags: s.dictionary_flags,
        size: to_i64(s.dictionary_size.unwrap_or(file_len)),
    }
}

/// `ColumnStorage` statistics; the RLE run counts are sums over all segments, as the engine
/// stores them.
fn statistics(s: &bicraft_vertipaq::encode::ColumnStats) -> md::ColumnStatistics {
    md::ColumnStatistics {
        distinct_states: to_i64(s.distinct_states),
        min_data_id: i64::from(s.min_data_id),
        max_data_id: i64::from(s.max_data_id),
        // a signed 32-bit value in the metadata (0x8000_0000: −2^31, a column of blanks)
        original_min_segment_data_id: i64::from(i32::from_le_bytes(
            s.original_min_segment_data_id.to_le_bytes(),
        )),
        rle_sort_order: -1,
        row_count: to_i64(s.rows),
        has_nulls: s.has_nulls,
        rle_runs: to_i64(s.rle_runs()),
        others_rle_runs: to_i64(s.others_rle_runs()),
        db_type: s.db_type,
        xm_type: s.xm_type,
        compression_type: 0,
        compression_param: 0,
    }
}

fn row_number_data(rn: &bicraft_vertipaq::encode::EncodedColumn, rows: usize) -> md::ColumnStorageData {
    md::ColumnStorageData {
        idf: rn.idf.clone().into(),
        idfmeta: rn.idfmeta.clone().into(),
        segment_count: to_i64(rn.stats.segment_count()),
        dictionary: dictionary_data(&rn.stats, rn.dictionary.clone().map(Into::into)),
        statistics: statistics(&rn.stats),
        hierarchy: Some(md::AttributeHierarchyData {
            // A table without rows: nothing materialized (engine, `datamodel-fresh.md`).
            materialization_type: if rows == 0 { 2 } else { 3 },
            distinct_data_count: to_i64(rows as u64),
            min_value: (rows > 0).then(|| "0".to_string()),
            max_value: rows.checked_sub(1).map(|m| m.to_string()),
            string_value_max_length: 0,
            hidx: None,
            system_table: None,
        }),
    }
}

fn system_table(
    t: bicraft_vertipaq::system::SystemTableData,
    aside: Option<&SetAside>,
) -> Result<md::SystemTableData, bicraft_vertipaq::system::SystemTableError> {
    let segment_map = md::SegmentMap {
        kind: t.kind.segment_map_type(),
        record_count: to_i64(t.record_count()),
        segment_count: to_i64(t.segment_count()),
        records_per_segment: to_i64(t.records_per_segment),
    };
    let mut columns = Vec::with_capacity(t.columns.len());
    // (each column is let go of once it is encoded)
    for c in t.columns {
        let e = bicraft_vertipaq::system::encode_column(&c, t.records_per_segment)?;
        columns.push(md::SystemColumnData {
            name: c.name.to_string(),
            idf: kept(aside, e.idf),
            idfmeta: e.idfmeta.into(),
            segment_count: to_i64(e.meta.segments.len() as u64),
            settings: Some(c.storage_settings),
        });
    }
    Ok(md::SystemTableData { segment_map, columns })
}

/// `AttributeHierarchyStorage.MinValue`/`MaxValue` text (docs/formats/vertipaq-system-tables.md
/// §2): integers plain, decimals as the decimal value, doubles in round-trip form, dates
/// `M/D/YYYY`, booleans `TRUE`/`FALSE`, strings verbatim.
pub(crate) fn value_text(v: &CellValue) -> String {
    match v {
        CellValue::Null => String::new(),
        CellValue::Int(i) => i.to_string(),
        CellValue::Real(x) => real_text(*x),
        CellValue::Decimal(d) => decimal_text(*d),
        CellValue::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        CellValue::Text(s) => s.clone(),
        CellValue::DateTime(x) => date_text(*x),
    }
}

fn real_text(x: f64) -> String {
    if !x.is_finite() {
        return x.to_string();
    }
    let a = x.abs();
    if a != 0.0 && !(1e-5..1e15).contains(&a) {
        // .NET round-trip form: 1E+300, 1.5E-07.
        let s = format!("{x:E}");
        return match s.split_once('E') {
            Some((m, e)) => {
                let (sign, digits) = match e.strip_prefix('-') {
                    Some(d) => ('-', d),
                    None => ('+', e),
                };
                let digits = if digits.len() < 2 {
                    format!("0{digits}")
                } else {
                    digits.to_string()
                };
                format!("{m}E{sign}{digits}")
            }
            None => s,
        };
    }
    format!("{x}")
}

fn decimal_text(d: i64) -> String {
    let neg = d < 0;
    let a = d.unsigned_abs();
    let (int, frac) = (a / 10_000, a % 10_000);
    let mut s = int.to_string();
    if frac != 0 {
        let f = format!("{frac:04}");
        s.push('.');
        s.push_str(f.trim_end_matches('0'));
    }
    if neg { format!("-{s}") } else { s }
}

/// OLE Automation date → `M/D/YYYY` (with `h:mm:ss AM` when it has a time).
fn date_text(x: f64) -> String {
    if !x.is_finite() || x.abs() > 3.0e6 {
        return x.to_string();
    }
    let days = x.floor() as i64;
    let secs = ((x - x.floor()) * 86_400.0).round() as i64;
    let (y, m, d) = bicraft_locale::calendar::civil_from_serial(days);
    let date = format!("{m}/{d}/{y}");
    if secs == 0 || secs >= 86_400 {
        return date;
    }
    let (h, mi, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    let (h12, ampm) = match h {
        0 => (12, "AM"),
        1..=11 => (h, "AM"),
        12 => (12, "PM"),
        _ => (h - 12, "PM"),
    };
    format!("{date} {h12}:{mi:02}:{s:02} {ampm}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use bicraft_vertipaq::{encode_coded, encode_column};

    /// A table of data columns given as (name, source column, lineage tag; empty: none).
    fn table_of(columns: &[(&str, &str, &str)]) -> SemanticModel {
        let columns = columns.iter().map(|(name, source, tag)| Column {
            name: (*name).into(),
            source_column: Some((*source).into()),
            lineage_tag: (!tag.is_empty()).then(|| (*tag).into()),
            ..Column::default()
        });
        SemanticModel {
            tables: vec![Table {
                name: "T".into(),
                columns: columns.collect(),
                ..Table::default()
            }],
            ..SemanticModel::default()
        }
    }

    /// A column is known by its lineage tag, without one by its source column, whoever has its name
    /// now: it is renamed, not one of another definition.
    #[test]
    fn columns_are_told_from_those_that_took_their_names() {
        let renamed = |a: &str, b: &str| ("T".to_string(), a.to_string(), b.to_string());
        for (x, y) in [("1", "2"), ("", "")] {
            let base = table_of(&[("A", "a", x), ("B", "b", y)]);
            // exchanged
            let ch = diff(&base, &table_of(&[("B", "a", x), ("A", "b", y)]));
            assert_eq!(
                ch.renamed_columns,
                [renamed("A", "B"), renamed("B", "A")],
                "tags {x:?}"
            );
            assert!(ch.redefined_columns.is_empty() && ch.added_columns.is_empty());
            // one is gone, the other took its name
            let ch = diff(&base, &table_of(&[("A", "b", y)]));
            assert_eq!(ch.renamed_columns, [renamed("B", "A")], "tags {x:?}");
            assert_eq!(ch.removed_columns, [("T".to_string(), "A".to_string())]);
        }
        // the same name, read from another column of the source
        let base = table_of(&[("A", "a", "1")]);
        let ch = diff(&base, &table_of(&[("A", "c", "1")]));
        assert_eq!(ch.redefined_columns, [("T".to_string(), "A".to_string())]);
    }

    #[test]
    fn hierarchy_value_text() {
        assert_eq!(value_text(&CellValue::Int(-3)), "-3");
        assert_eq!(value_text(&CellValue::Decimal(-45_000)), "-4.5");
        assert_eq!(value_text(&CellValue::Decimal(120_000)), "12");
        assert_eq!(value_text(&CellValue::Real(1e300)), "1E+300");
        assert_eq!(value_text(&CellValue::Real(1.5)), "1.5");
        assert_eq!(value_text(&CellValue::Real(1.5e-7)), "1.5E-07");
        assert_eq!(value_text(&CellValue::Bool(true)), "TRUE");
        assert_eq!(value_text(&CellValue::DateTime(45_658.0)), "1/1/2025");
        assert_eq!(value_text(&CellValue::DateTime(45_658.5)), "1/1/2025 12:00:00 PM");
        assert_eq!(value_text(&CellValue::DateTime(2.0)), "1/1/1900");
    }

    /// A file of many columns read one by one costs its metadata once, not once a column.
    #[test]
    fn the_columns_of_a_file_are_read_with_its_metadata_read_once() {
        let pkg = crate::synthetic::pbix(&crate::synthetic::storage_database().unwrap()).unwrap();
        let part = pkg.get(crate::DATA_MODEL).unwrap();
        let editor = DataModelEditor::open(&part.data, &DataModelLimits::default()).unwrap();
        let before = METADATA_READS.with(std::cell::Cell::get);
        // (this file stores no table: each question reads the metadata to say so)
        for c in ["A", "B", "C"] {
            assert!(editor.column_values("T", c).is_err());
            assert!(editor.row_count("T").is_ok());
        }
        assert_eq!(METADATA_READS.with(std::cell::Cell::get) - before, 1);
    }

    /// The values given for a column are freed once it is encoded, but for those asked for again, and
    /// only when no stage follows; those of a table of two partitions too, which has the segments of each
    /// partition by then.
    #[test]
    fn values_nothing_asks_for_again_are_let_go_of() {
        let pkg = crate::synthetic::pbix(&crate::synthetic::storage_database().unwrap()).unwrap();
        let part = pkg.get(crate::DATA_MODEL).unwrap();
        let editor = DataModelEditor::open(&part.data, &DataModelLimits::default()).unwrap();
        let original = editor.stored.original();
        let tables = md::tables_from_sqlitedb_all(original.sqlitedb().unwrap()).unwrap();
        let overlay = HashMap::new();
        let store = Store::new(&tables, &original, &overlay);
        let mut t = table(
            "T",
            "t",
            &[
                ("Plain", "1"),
                ("Sorted", "2"),
                ("By", "3"),
                ("Key", "4"),
                ("One", "5"),
            ],
        );
        for c in &mut t.columns {
            c.data_type = DataType::Int64;
        }
        t.columns[1].sort_by_column = Some("by".into());
        let part = bicraft_model::Partition::default();
        let two = Table {
            partitions: vec![part.clone(), part],
            ..t.clone()
        };
        let mut model = model(vec![t.clone()]);
        model.relationships.push(Relationship {
            from_table: "t".into(),
            from_column: "KEY".into(),
            to_table: "Other".into(),
            to_column: "Id".into(),
            ..Relationship::default()
        });
        model.relationships.push(Relationship {
            to_table: "t".into(),
            to_column: "ONE".into(),
            ..Relationship::default()
        });
        let rows = ENCODE_AHEAD_ROWS;
        for (last, t) in [(false, &t), (true, &t), (false, &two), (true, &two)] {
            model.tables = vec![t.clone()];
            let counts = match t.partitions.len() {
                2 => vec![1_000, rows as u64 - 1_000],
                _ => Vec::new(),
            };
            let columns = t.columns.iter().map(|c| {
                let values = (0..rows).map(|i| CellValue::Int(i as i64 % 50)).collect();
                ColumnValues::new(c.name.clone(), values).unwrap()
            });
            let data = StructuralData {
                tables: vec![TableValues {
                    name: "T".into(),
                    columns: columns.collect(),
                }],
                ..StructuralData::default()
            };
            let mut encoder = Encoder {
                model: &model,
                given: Given::of(Cow::Owned(data)),
                partitions: &[],
                collation: Collation::for_culture("en-US"),
                keys: TextStorage::for_culture("en-US", false),
                cache: HashMap::new(),
                segment_rows: DEFAULT_SEGMENT_ROWS,
                room: ENCODE_AHEAD_BYTES,
                aside: None,
            };
            encoder.encode_ahead(t, rows, &counts, Some(&store), last);
            assert_eq!(encoder.cache.len(), 5);
            for e in encoder.cache.values() {
                let rows: Vec<i64> = e.split.iter().flatten().map(|p| p.rows).collect();
                assert_eq!(rows, counts.iter().map(|n| *n as i64).collect::<Vec<_>>());
            }
            let held = ["Plain", "Sorted", "Key", "By", "One"].map(|c| encoder.values_of("T", c).is_some());
            assert_eq!(held, [!last, !last, !last, true, true], "{last}");
        }
    }

    /// Distinct data ids of `ids` (first-seen order) with their values.
    fn distinct_entries(
        ids: &[u32],
        dictionary: Option<&Dictionary>,
        encoding: ColumnEncoding,
    ) -> Result<Vec<(u32, CellValue)>, bicraft_vertipaq::Error> {
        let mut seen = HashSet::new();
        let distinct: Vec<u32> = ids.iter().copied().filter(|id| seen.insert(*id)).collect();
        let values = ids_to_values(&distinct, dictionary, encoding)?;
        Ok(distinct.into_iter().zip(values).collect())
    }

    #[test]
    fn one_side_must_be_unique() {
        let c = TextStorage::for_culture("en-US", false);
        let t = |s: &str| CellValue::Text(s.into());
        let unique = |rows: &[CellValue], keys| {
            unique_rows(&CodedColumn::from_slice(rows).unwrap(), keys, false).map(|r| r.rows())
        };
        assert!(unique(&[t("a"), t("b")], &c).is_ok());
        assert!(unique(&[t("a"), t("A")], &c).is_err());
        assert!(unique(&[CellValue::Int(1), CellValue::Null], &c).is_err());
        assert!(unique(&[CellValue::Int(1), CellValue::Real(1.0)], &c).is_err());
        // two identifiers of one double are two keys, the same one twice is not
        let id = 1_152_921_504_606_846_977;
        assert!(unique(&[CellValue::Int(id), CellValue::Int(id + 1)], &c).is_ok());
        assert!(unique(&[CellValue::Int(id), CellValue::Int(id)], &c).is_err());
        // (a column of doubles stores both as one)
        let ids = CodedColumn::from_slice(&[CellValue::Int(id), CellValue::Int(id + 1)]).unwrap();
        assert!(unique_rows(&ids, &c, true).is_err());
        // en-US keeps non-ASCII case variants apart; fr-FR merges them.
        assert!(unique(&[t("À"), t("à"), t("Ω"), t("ω")], &c).is_ok());
        let fr = TextStorage::for_culture("fr-FR", false);
        assert!(unique(&[t("À"), t("à")], &fr).is_err());
        assert!(unique(&[t("a"), t("à")], &fr).is_ok());
    }

    /// Texts written from where they were read are read back and compared: a file of other texts and ids
    /// that do not follow the texts are refused.
    #[test]
    fn a_file_of_other_texts_is_refused() {
        let in_turn = |n: usize, task: &(dyn Fn(usize) + Sync)| {
            (0..n).for_each(task);
            true
        };
        let written = |other: usize| {
            let mut rows = bicraft_vertipaq::TextRows::default();
            for i in 0..40_000usize {
                assert!(rows.push(&format!("text {}", if i == other { 90_000 } else { 10_000 + i })));
            }
            let mut column = bicraft_vertipaq::GrowingColumn::default();
            column
                .append(bicraft_vertipaq::Rows::Texts(rows), &in_turn)
                .unwrap();
            let column = column.finish(&in_turn).unwrap();
            let encoded = encode_coded(&column, LogicalType::String, &EncodeOptions::default()).unwrap();
            (column, encoded.dictionary.unwrap(), encoded.ids)
        };
        let (column, file, ids) = written(usize::MAX);
        let texts = column.pool().unwrap();
        // (held, then set aside: read a page at a time)
        let dir = crate::tempdir::TempDir::new("texts-back");
        let aside = SetAside::new(dir.to_path_buf(), 0);
        let back = |file: &[u8], ids: &[u32]| {
            let kept = aside.keep(file.to_vec());
            assert!(kept.is_aside());
            let there = texts_read_back(kept, texts, ids).unwrap();
            let held = texts_read_back(file.to_vec().into(), texts, ids).unwrap();
            assert_eq!(there, held);
            held.map(|f| f.into_vec().unwrap())
        };
        assert_eq!(back(&file, &ids), Some(file.clone()));
        assert_eq!(back(&written(19_999).1, &ids), None);
        assert_eq!(back(&file, &ids[1..]), None);
        let mut swapped = ids.clone();
        swapped.swap(5, 6);
        assert_eq!(back(&file, &swapped), None);
    }

    /// The entries read back with a column's values are those the ids of all its rows give, values
    /// stored alike included; ids of other values are refused.
    #[test]
    fn entries_read_back_are_those_of_the_rows() {
        let dir = crate::tempdir::TempDir::new("keys-back");
        let t = |s: &str| CellValue::Text(s.into());
        let pools = [
            (
                LogicalType::Int64,
                vec![-5, 0, 7, 1 << 40].into_iter().map(CellValue::Int).collect(),
            ),
            (LogicalType::Decimal, (0..30).map(CellValue::Decimal).collect()),
            (LogicalType::String, vec![t("a"), t("A"), t(""), t("é")]),
            (
                LogicalType::Double,
                vec![
                    CellValue::Real(0.0),
                    CellValue::Real(-0.0),
                    CellValue::Int(0),
                    CellValue::Int(1),
                    CellValue::Real(1.0),
                    CellValue::Real(1.5),
                    CellValue::Real(f64::NAN),
                ],
            ),
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut refused, mut ordered) = (0, 0);
        for round in 0..800 {
            let (logical, pool): &(LogicalType, Vec<CellValue>) = &pools[round % 4];
            let cell = |i: usize| pool.get(i).cloned().unwrap_or(CellValue::Null);
            let rows: Vec<CellValue> = (0..next(40)).map(|_| cell(next(pool.len() + 1))).collect();
            let values = CodedColumn::from_values(rows).unwrap();
            // segments of a few rows, encoded on the pool: the same as in turn
            let options = EncodeOptions {
                segment_rows: 1 + next(12) as u64,
                ..EncodeOptions::default()
            };
            let enc = bicraft_vertipaq::encode_coded_on(&values, *logical, &options, &on_pool).unwrap();
            assert_eq!(
                format!("{enc:?}"),
                format!("{:?}", encode_coded(&values, *logical, &options).unwrap())
            );
            let meta = parse_idfmeta(&enc.idfmeta).unwrap();
            let limits = bicraft_vertipaq::Limits::default();
            let ids = decode_data_ids(&enc.idf, &meta, &limits).unwrap();
            assert_eq!(row_ids(&values, &enc.ids), ids);
            let rows_same = |codes: &Codes, ids: &[u32]| {
                rows_read_back(&enc.idf, &meta, &limits, (codes, 0..codes.len()), ids).unwrap()
            };
            assert!(rows_same(values.codes(), &enc.ids));
            let dictionary = enc.dictionary.as_ref().map(|d| parse_dictionary(d).unwrap());
            let encoding = match enc.stats.kind {
                EncodingKind::Hash => ColumnEncoding::hash(enc.stats.storage_type),
                _ => ColumnEncoding::value(enc.stats.base_id, enc.stats.magnitude, enc.stats.storage_type),
            }
            .with_logical_type(Some(*logical));
            let back = |ids: &[u32]| read_back(ids, dictionary.clone(), encoding, &values).unwrap();
            let want = distinct_entries(&ids, dictionary.as_ref(), encoding).unwrap();
            assert_eq!(
                format!("{:?}", back(&enc.ids)),
                format!("{:?}", Some(want)),
                "{values:?}"
            );
            assert!(back(&enc.ids[1..]).is_none());
            // G974: a relationship reads them where they are
            let blank = enc.stats.has_nulls;
            let mut want = back(&enc.ids).unwrap();
            let mut there = vec![Keys::of_cells(want.clone())];
            there.extend(
                dictionary
                    .clone()
                    .map(|d| Keys::of_dictionary(d, encoding, blank)),
            );
            match (enc.stats.kind, &enc.dictionary) {
                (EncodingKind::Value, _) => there.push(Keys::of_ids(ids.iter().copied(), encoding)),
                (_, Some(file)) if *logical != LogicalType::String => {
                    let aside = SetAside::new(dir.to_path_buf(), 0);
                    let mut large = aside.growing(0);
                    large.put(file).unwrap();
                    for file in [FileBytes::from(file.clone()), large.finish().unwrap()] {
                        there.push(Keys::of_file(&file, *logical, blank).unwrap());
                    }
                }
                _ => {}
            }
            want.sort_by_key(|e| e.0);
            for keys in &there {
                assert_eq!(keys.has_blank(), blank);
                let mut got = Vec::new();
                for part in 0..keys.parts() {
                    keys.read(part, &mut |id, v| got.push((id, CellValue::from(v))))
                        .unwrap();
                }
                // (the blank need not be listed)
                got.extend((blank && !got.iter().any(|e| e.0 == 2)).then_some((2, CellValue::Null)));
                got.sort_by_key(|e| e.0);
                assert_eq!(format!("{got:?}"), format!("{want:?}"), "{keys:?}");
                let last = want.last().map_or(0, |e| e.0);
                assert_eq!(keys.count_and_last().1, last, "{keys:?}");
                let real = want.iter().any(|e| matches!(e.1, CellValue::Real(_)));
                assert_eq!(keys.doubles(), real);
            }
            // G838: numbers, each with an id of its own, are read back and put in order without those entries
            let numbers =
                |ids: &[u32]| numbers_read_back(ids, dictionary.as_ref(), encoding, &values).unwrap();
            let one_each = values.distinct_len() as u64 == enc.stats.distinct_values + 1;
            let members = match enc.stats.kind {
                EncodingKind::Value => Some(enc.sorted.clone()),
                _ => number_members(&values, &enc.ids),
            };
            if let Some(members) = members.filter(|m| one_each && !m.is_empty()) {
                ordered += 1;
                let entries = back(&enc.ids).unwrap();
                let hash = enc.stats.kind == EncodingKind::Hash;
                let options = AttributeHierarchyOptions {
                    sort_by: None,
                    id_to_pos: hash,
                };
                let collation = Collation::for_culture("en-US");
                let want = build_attribute_hierarchy_with(&entries, &collation, &options).unwrap();
                let end = |id: u32| ids_to_values(&[id], dictionary.as_ref(), encoding).unwrap().pop();
                let ends = [end(members[0]), end(members[members.len() - 1])];
                let got = build_ordered_hierarchy(members, blank, ends, hash).unwrap();
                let ends = |h: &AttributeHierarchy| format!("{:?} {:?}", h.min_value, h.max_value);
                assert_eq!(
                    (&got.members(), &got.table),
                    (&want.members(), &want.table),
                    "{values:?}"
                );
                assert_eq!(ends(&got), ends(&want));
                assert_eq!(got.materialization_type, want.materialization_type);
                assert!(numbers(&enc.ids));
                if let [_, a, .., b] = enc.ids[..] {
                    let mut swapped = enc.ids.clone();
                    (swapped[1], swapped[enc.ids.len() - 1]) = (b, a);
                    assert!(!numbers(&swapped));
                }
            }
            if ids.is_empty() {
                continue;
            }
            let codes = values.codes().to_vec();
            assert!(!rows_same(&Codes::from(codes[1..].to_vec()), &enc.ids));
            // a row given the id of another value
            let mut codes = codes;
            let row = next(ids.len());
            codes[row] = codes[next(ids.len())];
            let other = enc.ids[codes[row] as usize];
            assert_eq!(
                rows_same(&Codes::from(codes), &enc.ids),
                other == ids[row],
                "{ids:?} {values:?}"
            );
            // a value given the id of another one
            let mut swapped = enc.ids.clone();
            swapped[values.codes().get(row).unwrap() as usize] = other;
            if swapped != enc.ids {
                assert!(back(&swapped).is_none(), "{ids:?} {swapped:?} {values:?}");
                assert!(!rows_same(values.codes(), &swapped));
                refused += 1;
            }
        }
        assert!(refused > 300 && ordered > 200, "{refused} {ordered}");
    }

    /// G236: the "one" side answered from the distinct values is the one its rows give, with the
    /// same row named; canonical texts, whose keys are not compared again, included.
    #[test]
    fn the_one_side_answers_from_its_distinct_values() {
        let t = |s: &str| CellValue::Text(s.into());
        let pool = [
            CellValue::Null,
            CellValue::Int(1),
            CellValue::Real(1.0),
            CellValue::Decimal(10_000),
            CellValue::Int(9_007_199_254_740_992),
            CellValue::Int(9_007_199_254_740_993),
            CellValue::Real(0.0),
            CellValue::Real(-0.0),
            CellValue::Real(f64::NAN),
            CellValue::Real(f64::INFINITY),
            CellValue::Bool(true),
            t("a"),
            t("A"),
            t("à"),
            t("À"),
            t("b"),
            t("c"),
            t("Ω"),
            t("ω"),
            t(""),
        ];
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut unique, mut refused) = (0, 0);
        for round in 0..3_000 {
            let keys = TextStorage::for_culture(["en-US", "fr-FR", "sv-SE"][round % 3], false);
            let rows: Vec<CellValue> = (0..next(7)).map(|_| pool[next(pool.len())].clone()).collect();
            let coded = CodedColumn::from_values(rows).unwrap();
            for coded in [coded.clone(), coded.canonicalize(&keys).unwrap()] {
                let want = check_unique(coded.iter().map(CellRef::from), &keys, false, false);
                let got = unique_rows(&coded, &keys, false);
                assert_eq!(got.as_ref().map(|_| ()), want.as_ref().map(|_| ()), "{coded:?}");
                assert_eq!(got.as_ref().err(), want.as_ref().err());
                match got {
                    Ok(r) => {
                        let rows: Vec<CellValue> = (0..r.rows()).map(|i| r.value(i).into()).collect();
                        assert_eq!(format!("{rows:?}"), format!("{:?}", coded.to_vec()));
                        unique += 1;
                    }
                    Err(_) => refused += 1,
                }
            }
        }
        assert!(
            unique > 500 && refused > 500,
            "{unique} unique, {refused} refused"
        );
    }

    /// G838: numbers of one kind are not looked up one by one, and those stored alike are still refused.
    #[test]
    fn numbers_of_one_kind_are_unique_as_their_rows_are() {
        let keys = TextStorage::for_culture("en-US", false);
        let far = [
            0,
            1,
            (1 << 53) - 1,
            1 << 53,
            (1 << 53) + 1,
            i64::MAX - 1,
            i64::MAX,
        ];
        let kinds: [Vec<CellValue>; 4] = [
            far.map(CellValue::Int).to_vec(),
            far.map(CellValue::Decimal).to_vec(),
            [0.0, -0.0, 1.0, f64::NAN, 2.5].map(CellValue::Real).to_vec(),
            [0.0, -0.0, 1.0, 45_000.5].map(CellValue::DateTime).to_vec(),
        ];
        let (mut unique, mut refused) = (0, 0);
        for values in &kinds {
            for picked in 1u32..1 << values.len() {
                let bit = |i: &usize| picked >> i & 1 == 1;
                let rows: Vec<CellValue> = (0..values.len()).filter(bit).map(|i| values[i].clone()).collect();
                let coded = CodedColumn::from_slice(&rows).unwrap();
                for doubles in [false, true] {
                    let want = check_unique(rows.iter().map(CellRef::from), &keys, false, doubles);
                    let got = unique_rows(&coded, &keys, doubles).map(|_| ());
                    assert_eq!(got, want, "{rows:?} {doubles}");
                    *if want.is_ok() { &mut unique } else { &mut refused } += 1;
                }
            }
        }
        assert!(unique > 100 && refused > 50, "{unique} unique, {refused} refused");
    }

    #[test]
    fn rle_statistics_sum_all_segments() {
        // 3 segments of 4 rows; every segment is one run of a repeated value.
        let values: Vec<CellValue> = (0..12).map(|i| CellValue::Int(i / 4)).collect();
        let options = EncodeOptions {
            segment_rows: 4,
            ..EncodeOptions::default()
        };
        let enc = encode_column(&values, LogicalType::Int64, &options).unwrap();
        let st = &enc.stats;
        assert_eq!(st.segment_count(), 3);
        let first = st.segments.first().unwrap();
        let s = statistics(st);
        let sum =
            |f: fn(&bicraft_vertipaq::encode::SegmentStatsOut) -> u64| st.segments.iter().map(f).sum::<u64>();
        assert_eq!(s.rle_runs, sum(|g| g.rle_runs) as i64);
        assert_eq!(s.others_rle_runs, sum(|g| g.others_rle_runs) as i64);
        assert!(s.rle_runs + s.others_rle_runs > (first.rle_runs + first.others_rle_runs) as i64);
    }

    fn model(tables: Vec<Table>) -> SemanticModel {
        SemanticModel {
            tables,
            ..Default::default()
        }
    }

    fn table(name: &str, tag: &str, cols: &[(&str, &str)]) -> Table {
        Table {
            name: name.into(),
            lineage_tag: Some(tag.into()),
            columns: cols
                .iter()
                .map(|(n, t)| Column {
                    name: (*n).into(),
                    lineage_tag: Some((*t).into()),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn diff_finds_renames_by_lineage_tag() {
        let base = model(vec![
            table("A", "ta", &[("x", "cx"), ("y", "cy")]),
            table("B", "tb", &[]),
        ]);
        let mut edited = model(vec![
            table("A2", "ta", &[("x2", "cx"), ("z", "cz")]),
            table("C", "tc", &[]),
        ]);
        let ch = diff(&base, &edited);
        assert_eq!(ch.renamed_tables, vec![("A".to_string(), "A2".to_string())]);
        assert_eq!(
            ch.renamed_columns,
            vec![("A2".to_string(), "x".to_string(), "x2".to_string())]
        );
        assert_eq!(ch.added_columns, vec![("A2".to_string(), "z".to_string())]);
        assert_eq!(ch.removed_columns, vec![("A2".to_string(), "y".to_string())]);
        assert_eq!(ch.added_tables, vec!["C".to_string()]);
        assert_eq!(ch.removed_tables, vec!["B".to_string()]);
        // Same name, other partition: replaced.
        edited = base.clone();
        if let Some(t) = edited.tables.get_mut(1) {
            t.partitions.push(bicraft_model::Partition::default());
        }
        let ch = diff(&base, &edited);
        assert_eq!(ch.replaced_tables, vec!["B".to_string()]);
        assert!(diff(&base, &base).is_empty());
    }
}
