//! A table encoded as soon as its rows are loaded, before the other tables of the write are: its
//! rows need not wait for theirs. The files are those the write itself would make; of the values stay
//! those it asks for again ([`asked_again`]), and what an expression reads of the others is decoded
//! from the files.
//!
//! Role: encode table (incremental)

use super::{
    Arc, CodedColumn, Collation, Cow, DataModelEditor, ENCODE_AHEAD_BYTES, ENCODE_AHEAD_ROWS, Encoded,
    Encoder, Error, Given, HashMap, MAX_ROWS, PartitionRows, SemanticModel, StructuralData, TableValues,
    TextStorage, asked_again, cache_key, coded_ids, decode_data_ids, eq, find, is_row_number, md,
    parse_dictionary, parse_idfmeta, structural,
};

/// The columns of a new or replaced table encoded ahead of its write
/// ([`DataModelEditor::encode_table`], [`DataModelEditor::with_encoded`]).
pub struct EncodedTable {
    name: String,
    rows: usize,
    /// By lower-cased (table, column).
    columns: HashMap<(String, String), Encoded>,
}

impl DataModelEditor<'_> {
    /// Encodes the columns of `values`, all the rows of a table of `model` that a write to come gives new
    /// data, `partitions` the rows of each of its partitions when they are several. Gives them with the
    /// values left: those the write asks for again, and the columns not encoded, which are left to it with
    /// their errors (a table of few rows, a column sorted by one not among `values`). `model` must say
    /// of the table, its relationships and the culture what the written one says. `room`: the bytes the
    /// columns encoded at once may use, about.
    pub fn encode_table(
        &self,
        model: &SemanticModel,
        values: TableValues,
        partitions: &[u64],
        room: usize,
    ) -> (EncodedTable, TableValues) {
        let rows = values.columns.first().map_or(0, |c| c.values.len());
        let mut out = EncodedTable {
            name: values.name.clone(),
            rows,
            columns: HashMap::new(),
        };
        let known = find(&model.tables, &values.name, |t| &t.name);
        let Some(t) = known.filter(|_| rows >= ENCODE_AHEAD_ROWS) else {
            return (out, values);
        };
        let names: Vec<String> = values.columns.iter().map(|c| c.name.clone()).collect();
        let given = |c: &str| names.iter().any(|n| eq(n, c));
        // what is encoded here: a column sorted by one that is not here waits for it
        let mut ready = t.clone();
        ready
            .columns
            .retain(|c| !is_row_number(c) && given(&c.name) && c.sort_by_column.as_deref().is_none_or(given));
        let culture = model.culture.as_deref().unwrap_or("en-US");
        let partitions = [PartitionRows {
            table: t.name.clone(),
            rows: partitions.to_vec(),
            refreshed: Vec::new(),
        }];
        let mut enc = Encoder {
            model,
            given: Given::of(Cow::Owned(StructuralData {
                tables: vec![values],
                columns: Vec::new(),
                ..StructuralData::default()
            })),
            partitions: &partitions,
            collation: Collation::for_culture(culture),
            keys: TextStorage::for_culture(culture, false),
            cache: HashMap::new(),
            segment_rows: self.segment_rows,
            room: room.min(ENCODE_AHEAD_BYTES),
            aside: self.aside.as_deref(),
        };
        if let Ok(counts) = enc.partition_counts(t, rows) {
            enc.encode_ahead(&ready, rows, &counts, None, true);
        }
        out.columns = std::mem::take(&mut enc.cache);
        // the order of a column already sorted is in its files
        let sorts = |by: &str| {
            t.columns.iter().any(|c| {
                c.sort_by_column.as_deref().is_some_and(|b| eq(b, by))
                    && !out.columns.contains_key(&cache_key(&t.name, c))
            })
        };
        let mut plain = t.clone();
        plain.columns.iter_mut().for_each(|c| c.sort_by_column = None);
        let mut left = TableValues {
            name: t.name.clone(),
            columns: Vec::new(),
        };
        for name in names {
            let key = (t.name.to_lowercase(), name.to_lowercase());
            let needed = !out.columns.contains_key(&key) || asked_again(model, &plain, &name) || sorts(&name);
            if let Some(values) = enc.given.columns.remove(&key).filter(|_| needed) {
                left.columns.push(super::ColumnValues {
                    name,
                    values: values.into_owned(),
                });
            }
        }
        (out, left)
    }

    /// The tables whose columns [`encode_table`](Self::encode_table) encoded: the data given to
    /// [`into_refreshed`](Self::into_refreshed) need not hold their values.
    pub fn with_encoded(mut self, tables: Vec<EncodedTable>) -> Self {
        self.encoded = tables;
        self
    }
}

impl EncodedTable {
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Rows of the table.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Whether no column was encoded.
    pub fn is_empty(&self) -> bool {
        self.columns.is_empty()
    }

    /// Takes the columns of `more`, others of the same table.
    pub fn join(&mut self, more: EncodedTable) {
        self.columns.extend(more.columns);
    }

    pub fn has(&self, column: &str) -> bool {
        self.get(column).is_some()
    }

    fn get(&self, column: &str) -> Option<&Encoded> {
        self.columns
            .get(&(self.name.to_lowercase(), column.to_lowercase()))
    }

    /// The rows of `column` as stored, decoded from its files; `None` when it was not encoded.
    pub fn column(&self, column: &str) -> Option<Result<CodedColumn, Error>> {
        let e = self.get(column)?;
        let storage = e.storage.as_ref()?;
        Some(decoded(e, storage).map_err(|error| structural(format!("'{}'[{column}]: {error}", self.name))))
    }

    /// Bytes of memory the files and what is kept beside them take, about.
    pub fn heap_bytes(&self) -> usize {
        self.columns
            .values()
            .fold(0, |n, e| n.saturating_add(column_bytes(e)))
    }

    /// Bytes of each of its files, with those it takes in memory.
    pub fn file_sizes(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.columns.values().flat_map(files).map(|f| (f.len(), f.held()))
    }
}

/// Why the files of an encoded column are not decoded.
#[derive(Debug, thiserror::Error)]
enum Unreadable {
    #[error(transparent)]
    Set(#[from] std::io::Error),
    #[error(transparent)]
    File(#[from] bicraft_vertipaq::Error),
}

fn decoded(e: &Encoded, storage: &md::ColumnStorageData) -> Result<CodedColumn, Unreadable> {
    let limits = bicraft_vertipaq::Limits {
        max_rows: MAX_ROWS as u64,
        ..bicraft_vertipaq::Limits::default()
    };
    let read = |idf: &md::FileBytes, meta: &md::FileBytes| {
        let ids = decode_data_ids(&idf.read()?, &parse_idfmeta(&meta.read()?)?, &limits)?;
        Ok::<_, Unreadable>(ids)
    };
    let ids = match &e.split {
        None => read(&storage.idf, &storage.idfmeta)?,
        Some(parts) => {
            let mut ids = Vec::new();
            for p in parts {
                ids.append(&mut read(&p.idf, &p.idfmeta)?);
            }
            ids
        }
    };
    let file = storage.dictionary.file.as_ref();
    let dictionary = file
        .map(|f| Ok::<_, Unreadable>(parse_dictionary(&f.read()?)?))
        .transpose()?;
    Ok(coded_ids(ids, dictionary.as_ref(), e.encoding)?)
}

/// The files of an encoded column.
fn files(e: &Encoded) -> impl Iterator<Item = &md::FileBytes> {
    let storage = e.storage.iter().flat_map(|s| {
        let hierarchy = s.hierarchy.iter().flat_map(|h| {
            let columns = h.system_table.iter().flat_map(|t| &t.columns);
            h.hidx.iter().chain(columns.flat_map(|c| [&c.idf, &c.idfmeta]))
        });
        [&s.idf, &s.idfmeta]
            .into_iter()
            .chain(&s.dictionary.file)
            .chain(hierarchy)
    });
    // (the first partition's are those of `storage`)
    let parts = e.split.iter().flatten().skip(1);
    storage.chain(parts.flat_map(|p| [&p.idf, &p.idfmeta]))
}

fn column_bytes(e: &Encoded) -> usize {
    let mut bytes = files(e).fold(0usize, |n, f| n.saturating_add(f.held()));
    let mut add = |n: usize| bytes = bytes.saturating_add(n);
    add(e.ids.len().saturating_mul(4));
    add(e.members.as_ref().map_or(0, Vec::len).saturating_mul(4));
    add(e.keys.heap_bytes());
    bytes
}

impl super::Values<'_> {
    /// The values, copied when they are held elsewhere too.
    fn into_owned(self) -> CodedColumn {
        match self {
            super::Values::Borrowed(v) => v.clone(),
            super::Values::Owned(v) => Arc::unwrap_or_clone(v),
        }
    }
}

impl Encoder<'_> {
    /// Takes the columns of `tables`, encoded before.
    pub(super) fn take_encoded(&mut self, tables: Vec<EncodedTable>) {
        for t in tables {
            if !t.columns.is_empty() {
                self.given.tables.insert(t.name.to_lowercase(), t.rows);
                self.cache.extend(t.columns);
            }
        }
    }
}
