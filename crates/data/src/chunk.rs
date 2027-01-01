//! A chunk of a table's rows as the chunked load hands it to its sink (`m::load_m_chunks`):
//! each column one cell per row, or packed (a text column as its distinct values and one code
//! per row, numbers and dates as one machine number per row), so a large file never needs one
//! [`CellValue`] per cell on its way to the model's coded columns (G136).
//!
//! Role: load table (streaming)

use std::collections::HashSet;

use bicraft_model::Column;
use bicraft_vertipaq::{CodedColumn, GrowingColumn, KeptRows, Numbers, Rows, Runner, TextRows};

use crate::value::{self, Coercion};
use crate::{CellValue, ColumnData, DataType, DateKind, Error, TableData};

/// The rows of one column of a [`Chunk`].
#[derive(Debug, Clone)]
pub enum Values {
    /// One cell per row.
    Cells(Vec<CellValue>),
    /// The distinct values and one code per row.
    Coded(CodedColumn),
    /// Numbers of one kind and the code of each row among them, as a file's own dictionary gives them.
    Indexed(Box<Indexed>),
    /// Texts and blanks, coded by the thread that read them.
    Texts(TextRows),
    /// A `CellValue::Int` per row. `blank` is empty when no row is blank, else one flag per row
    /// (a blank row's number is ignored); so for the other number variants.
    Int { values: Vec<i64>, blank: Vec<bool> },
    /// A `CellValue::Decimal` per row (ten-thousandths).
    Decimal { values: Vec<i64>, blank: Vec<bool> },
    /// A `CellValue::Real` per row.
    Real { values: Vec<f64>, blank: Vec<bool> },
    /// A `CellValue::DateTime` per row.
    DateTime { values: Vec<f64>, blank: Vec<bool> },
    /// Any packed form in few bytes, of a load whose columns may never be read ([`crate::SourceOptions::later`]).
    Kept(Box<Kept>),
}

/// See [`Values::Kept`].
#[derive(Debug, Clone)]
pub struct Kept {
    rows: KeptRows,
    /// That of their values, not all blank.
    data_type: DataType,
}

impl From<Rows> for Values {
    fn from(rows: Rows) -> Self {
        match rows {
            Rows::Int(values, blank) => Values::Int { values, blank },
            Rows::Decimal(values, blank) => Values::Decimal { values, blank },
            Rows::Real(values, blank) => Values::Real { values, blank },
            Rows::DateTime(values, blank) => Values::DateTime { values, blank },
            Rows::Texts(texts) => Values::Texts(texts),
        }
    }
}

/// The rows of a column of numbers by their codes ([`Values::Indexed`]).
#[derive(Debug, Clone)]
pub struct Indexed {
    /// Numbers of a variant of [`Values`], none blank, in the order the rows first have them, then any that no row
    /// has; one may be there twice.
    entries: Values,
    /// Per row: 0 for a blank, else one more than its number's place.
    codes: Vec<u32>,
}

impl Indexed {
    pub(crate) fn new(entries: Values, codes: Vec<u32>) -> Self {
        Indexed { entries, codes }
    }

    fn get(&self, row: usize) -> Option<CellValue> {
        let code = *self.codes.get(row)? as usize;
        match code.checked_sub(1) {
            Some(place) => self.entries.get(place),
            None => Some(CellValue::Null),
        }
    }

    /// The rows with their distinct values told apart.
    pub fn coded(self) -> Result<CodedColumn, Error> {
        let coded = CodedColumn::from_codes(self.entries.into_cells(), self.codes);
        coded.map_err(|e| Error::LimitExceeded(e.to_string()))
    }
}

/// One cell of a number variant: a blank where `blank` says so.
fn number<T: Copy>(values: &[T], blank: &[bool], row: usize, cell: fn(T) -> CellValue) -> Option<CellValue> {
    if blank.get(row).copied().unwrap_or(false) {
        return (row < values.len()).then_some(CellValue::Null);
    }
    values.get(row).map(|v| cell(*v))
}

fn numbers<T: Copy>(values: Vec<T>, blank: &[bool], cell: fn(T) -> CellValue) -> Vec<CellValue> {
    values
        .into_iter()
        .enumerate()
        .map(|(row, v)| {
            if blank.get(row).copied().unwrap_or(false) {
                CellValue::Null
            } else {
                cell(v)
            }
        })
        .collect()
}

impl Values {
    /// Rows.
    pub fn len(&self) -> usize {
        match self {
            Values::Cells(v) => v.len(),
            Values::Coded(c) => c.len(),
            Values::Indexed(i) => i.codes.len(),
            Values::Texts(t) => t.len(),
            Values::Int { values, .. } | Values::Decimal { values, .. } => values.len(),
            Values::Real { values, .. } | Values::DateTime { values, .. } => values.len(),
            Values::Kept(k) => k.rows.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The cell of row `row`.
    pub fn get(&self, row: usize) -> Option<CellValue> {
        match self {
            Values::Cells(v) => v.get(row).cloned(),
            Values::Coded(c) => c.get(row).cloned(),
            Values::Indexed(i) => i.get(row),
            Values::Texts(t) => t.get(row),
            Values::Int { values, blank } => number(values, blank, row, CellValue::Int),
            Values::Decimal { values, blank } => number(values, blank, row, CellValue::Decimal),
            Values::Real { values, blank } => number(values, blank, row, CellValue::Real),
            Values::DateTime { values, blank } => number(values, blank, row, CellValue::DateTime),
            Values::Kept(k) => k.rows.get(row),
        }
    }

    /// One cell per row.
    pub fn into_cells(self) -> Vec<CellValue> {
        match self {
            Values::Cells(v) => v,
            Values::Coded(c) => c.to_vec(),
            Values::Indexed(i) => {
                let rows = 0..i.codes.len();
                rows.map(|row| i.get(row).unwrap_or(CellValue::Null)).collect()
            }
            Values::Texts(t) => t.to_vec(),
            Values::Int { values, blank } => numbers(values, &blank, CellValue::Int),
            Values::Decimal { values, blank } => numbers(values, &blank, CellValue::Decimal),
            Values::Real { values, blank } => numbers(values, &blank, CellValue::Real),
            Values::DateTime { values, blank } => numbers(values, &blank, CellValue::DateTime),
            Values::Kept(k) => {
                let rows = 0..k.rows.len();
                rows.map(|row| k.rows.get(row).unwrap_or(CellValue::Null))
                    .collect()
            }
        }
    }

    /// The rows of a column of `data_type` in few bytes, when nobody may ever read it; as they are when they would take
    /// as many, are few or have cells.
    pub(crate) fn kept(self, data_type: DataType) -> Values {
        // (blanks alone fit every type: they stay what says so)
        let blanks = self.fits(DataType::Int64) && self.fits(DataType::String);
        if blanks || !self.fits(data_type) {
            return self;
        }
        let rows = match self {
            Values::Indexed(i) => {
                let Indexed { entries, codes } = *i;
                match entries.into_rows() {
                    Ok(entries) => match KeptRows::of_indexed(entries, codes) {
                        Ok(rows) => rows,
                        Err(back) => {
                            let (entries, codes) = *back;
                            return Values::Indexed(Box::new(Indexed::new(entries.into(), codes)));
                        }
                    },
                    Err(entries) => return Values::Indexed(Box::new(Indexed::new(*entries, codes))),
                }
            }
            other => match other.into_rows().map(KeptRows::of) {
                Ok(Ok(rows)) => rows,
                Ok(Err(rows)) => return (*rows).into(),
                Err(other) => return *other,
            },
        };
        Values::Kept(Box::new(Kept { rows, data_type }))
    }

    /// [`Values::Kept`] of values of `data_type`, one of which is no blank.
    pub(crate) fn of_kept(rows: KeptRows, data_type: DataType) -> Values {
        Values::Kept(Box::new(Kept { rows, data_type }))
    }

    /// Appends the rows to `column` (a coded column is appended code by code, its distinct
    /// values looked up once each).
    pub fn append_to(self, column: &mut CodedColumn) -> Result<(), Error> {
        let pushed = match self {
            Values::Cells(v) => column.extend(v),
            Values::Coded(c) => column.append_owned(c),
            Values::Indexed(i) => column.append_owned(i.coded()?),
            Values::Texts(t) => column.append_texts(&t),
            Values::Int { values, blank } => column.extend_numbers(Numbers::Int(&values), &blank),
            Values::Decimal { values, blank } => column.extend_numbers(Numbers::Decimal(&values), &blank),
            Values::Real { values, blank } => column.extend_numbers(Numbers::Real(&values), &blank),
            Values::DateTime { values, blank } => column.extend_numbers(Numbers::DateTime(&values), &blank),
            Values::Kept(k) => k.rows.append_to(column),
        };
        pushed.map_err(|e| Error::LimitExceeded(e.to_string()))
    }

    /// Appends the rows to a column being read, where they may wait to be numbered with those that follow
    /// ([`GrowingColumn`]), on the threads of `run`; `later`: until the column is read, which it may never be.
    pub fn grow(self, column: &mut GrowingColumn, later: bool, run: Runner<'_>) -> Result<(), Error> {
        let refused = |e: bicraft_vertipaq::Error| Error::LimitExceeded(e.to_string());
        let rows = match self {
            Values::Indexed(i) if later => {
                let Indexed { entries, codes } = *i;
                return match entries.into_rows() {
                    Ok(entries) => column.append_indexed_later(entries, codes, run).map_err(refused),
                    // (its entries are numbers)
                    Err(entries) => {
                        let coded = Indexed::new(*entries, codes).coded()?;
                        Values::Coded(coded).grow(column, later, run)
                    }
                };
            }
            Values::Indexed(i) => return Values::Coded(i.coded()?).grow(column, later, run),
            Values::Kept(k) if later => return column.append_kept(k.rows, run).map_err(refused),
            Values::Kept(k) => {
                let mut coded = CodedColumn::default();
                k.rows.append_to(&mut coded).map_err(refused)?;
                return Values::Coded(coded).grow(column, later, run);
            }
            Values::Coded(coded) if later => return column.append_coded_later(coded, run).map_err(refused),
            other => match other.into_rows() {
                Ok(rows) => rows,
                Err(other) => {
                    let appended = column.append_with(run, |column| (*other).append_to(column));
                    return appended.map_err(refused)?;
                }
            },
        };
        match later {
            true => column.append_later(rows, run),
            false => column.append(rows, run),
        }
        .map_err(refused)
    }

    /// The rows as a column being read takes them; back when they are cells or have codes.
    pub(crate) fn into_rows(self) -> Result<Rows, Box<Values>> {
        Ok(match self {
            Values::Texts(t) => Rows::Texts(t),
            Values::Int { values, blank } => Rows::Int(values, blank),
            Values::Decimal { values, blank } => Rows::Decimal(values, blank),
            Values::Real { values, blank } => Rows::Real(values, blank),
            Values::DateTime { values, blank } => Rows::DateTime(values, blank),
            other @ (Values::Cells(_) | Values::Coded(_) | Values::Indexed(_) | Values::Kept(_)) => {
                return Err(Box::new(other));
            }
        })
    }

    /// Keeps the first `rows` rows.
    pub(crate) fn truncate(&mut self, rows: usize) {
        match self {
            Values::Cells(v) => v.truncate(rows),
            Values::Coded(c) => {
                if rows < c.len() {
                    *c = c.range(0, rows).unwrap_or_default();
                }
            }
            Values::Indexed(i) => i.codes.truncate(rows),
            Values::Texts(t) => t.truncate(rows),
            Values::Int { values, blank } | Values::Decimal { values, blank } => {
                values.truncate(rows);
                blank.truncate(rows);
            }
            Values::Real { values, blank } | Values::DateTime { values, blank } => {
                values.truncate(rows);
                blank.truncate(rows);
            }
            Values::Kept(k) => {
                if rows < k.rows.len() {
                    let cells = (0..rows).map(|row| k.rows.get(row).unwrap_or(CellValue::Null));
                    *self = Values::Cells(cells.collect());
                }
            }
        }
    }

    /// Whether every value fits column type `t` (as [`TableData::new`] checks a cell).
    fn fits(&self, t: DataType) -> bool {
        match (self, t) {
            (_, DataType::Unknown | DataType::Variant) => true,
            (Values::Cells(v), t) => v.iter().all(|v| value::fits(v, t)),
            (Values::Coded(c), t) => match (c.pool(), c.numbers()) {
                (Some(_), _) => t == DataType::String,
                // (they are all of one kind)
                (_, Some(_)) => c.value(1).is_none_or(|v| value::fits(&v.into(), t)),
                _ => c.distinct().iter().all(|v| value::fits(v, t)),
            },
            (Values::Indexed(i), t) => i.entries.fits(t),
            (Values::Kept(k), t) => k.data_type == t,
            (Values::Texts(rows), t) => t == DataType::String || rows.texts().len() == 0,
            (Values::Int { .. }, DataType::Int64)
            | (Values::Decimal { .. }, DataType::Decimal)
            | (Values::Real { .. }, DataType::Double)
            | (Values::DateTime { .. }, DataType::DateTime) => true,
            // a column of blanks only fits every type
            (Values::Int { values, blank } | Values::Decimal { values, blank }, _) => {
                values.is_empty() || (blank.len() == values.len() && blank.iter().all(|b| *b))
            }
            (Values::Real { values, blank } | Values::DateTime { values, blank }, _) => {
                values.is_empty() || (blank.len() == values.len() && blank.iter().all(|b| *b))
            }
        }
    }
}

/// One column of a [`Chunk`].
#[derive(Debug, Clone)]
pub struct ChunkColumn {
    pub name: String,
    pub data_type: DataType,
    pub values: Values,
}

/// Typed, row-aligned columns of consecutive rows of a table, as [`TableData`] holds them
/// (the same invariants: as many rows in each column, names non-empty and unique, each value
/// of its column's type) but a column may be packed ([`Values`]).
#[derive(Debug, Clone, Default)]
pub struct Chunk {
    columns: Vec<ChunkColumn>,
    rows: usize,
    date_kinds: Vec<Option<DateKind>>,
    /// [`TableData::left_out`].
    left_out: Vec<String>,
    /// [`Chunk::read`].
    read: Option<(u64, u64)>,
}

impl From<TableData> for Chunk {
    fn from(t: TableData) -> Self {
        let rows = t.row_count();
        let left_out = t.left_out().to_vec();
        let date_kinds = (0..t.columns().len()).map(|i| t.date_kind(i)).collect();
        let columns = t
            .into_columns()
            .into_iter()
            .map(|c| ChunkColumn {
                name: c.name,
                data_type: c.data_type,
                values: Values::Cells(c.values),
            })
            .collect();
        Chunk {
            columns,
            rows,
            date_kinds,
            left_out,
            read: None,
        }
    }
}

impl Chunk {
    /// Validates and builds a chunk ([`TableData::new`]'s checks).
    pub fn new(columns: Vec<ChunkColumn>) -> Result<Self, Error> {
        let rows = columns.first().map_or(0, |c| c.values.len());
        let mut seen: HashSet<String> = HashSet::with_capacity(columns.len());
        for c in &columns {
            if c.name.is_empty() {
                return Err(Error::InvalidTable("a column has an empty name".into()));
            }
            if !seen.insert(c.name.to_lowercase()) {
                return Err(Error::InvalidTable(format!("duplicate column name `{}`", c.name)));
            }
            if c.values.len() != rows {
                return Err(Error::InvalidTable(format!(
                    "column `{}` has {} values, expected {rows}",
                    c.name,
                    c.values.len()
                )));
            }
            if !c.values.fits(c.data_type) {
                // the first row that does not fit, as `TableData::new` names it
                let bad = (0..rows).find_map(|i| {
                    c.values
                        .get(i)
                        .filter(|v| !value::fits(v, c.data_type))
                        .map(|v| (i, v))
                });
                let (row, v) = bad.unwrap_or((0, CellValue::Null));
                return Err(Error::Value {
                    row: row.saturating_add(1),
                    column: c.name.clone(),
                    message: value::misfit(&v, c.data_type),
                });
            }
        }
        Ok(Chunk {
            columns,
            rows,
            date_kinds: Vec::new(),
            left_out: Vec::new(),
            read: None,
        })
    }

    pub(crate) fn set_left_out(&mut self, names: Vec<String>) {
        self.left_out = names;
    }

    /// The chunk with each column, and its place, as `f` makes it, of the same rows; `None` when `f` does not make
    /// one.
    pub(crate) fn map_columns(
        mut self,
        f: impl Fn(usize, ChunkColumn) -> Option<ChunkColumn>,
    ) -> Option<Self> {
        let columns = std::mem::take(&mut self.columns).into_iter().enumerate();
        self.columns = columns.map(|(i, c)| f(i, c)).collect::<Option<_>>()?;
        Some(self)
    }

    /// How much of the source was read up to this chunk's last row, and how much there is, in the
    /// source's own unit; `None` when the source does not say.
    pub fn read(&self) -> Option<(u64, u64)> {
        self.read
    }

    pub(crate) fn set_read(&mut self, done: u64, total: u64) {
        self.read = Some((done, total));
    }

    pub(crate) fn set_date_kinds(&mut self, kinds: Vec<Option<DateKind>>) {
        self.date_kinds = kinds;
    }

    /// The M type column `i` was declared with ([`TableData::date_kind`]).
    pub fn date_kind(&self, i: usize) -> Option<DateKind> {
        self.date_kinds.get(i).copied().flatten()
    }

    /// The columns, in order.
    pub fn columns(&self) -> &[ChunkColumn] {
        &self.columns
    }

    /// Number of rows.
    pub fn row_count(&self) -> usize {
        self.rows
    }

    /// Takes the columns out.
    pub fn into_columns(self) -> Vec<ChunkColumn> {
        self.columns
    }

    /// The columns as a table without a row, as a load whose rows went to a sink gives them.
    pub fn without_rows(&self) -> Result<TableData, Error> {
        let columns = self.columns.iter().map(|c| ColumnData {
            name: c.name.clone(),
            data_type: c.data_type,
            values: Vec::new(),
        });
        let mut table = TableData::new(columns.collect())?;
        table.set_date_kinds(self.date_kinds.clone());
        table.set_left_out(self.left_out.clone());
        Ok(table)
    }

    /// The same rows as a [`TableData`], one cell per row.
    pub fn into_table(self) -> Result<TableData, Error> {
        let columns: Vec<ColumnData> = self
            .columns
            .into_iter()
            .map(|c| ColumnData {
                name: c.name,
                data_type: c.data_type,
                values: c.values.into_cells(),
            })
            .collect();
        if columns.iter().any(|c| c.values.len() != self.rows) {
            return Err(Error::InvalidTable(
                "a chunk's columns have other row counts".into(),
            ));
        }
        // the chunk's checks are the table's (names, rows, each value of its column's type), and
        // a packed column's cells are of its type: they are not made again for every cell
        Ok(TableData {
            columns,
            rows: self.rows,
            date_kinds: self.date_kinds,
            left_out: self.left_out,
            errors: Vec::new(),
            moments: None,
        })
    }
}

/// [`crate::conform`] of a chunk: the same columns, conversions and errors, a packed column
/// kept packed where its values fit the declared type and a coded one converted by its
/// distinct values (an error names the first row that holds the value).
pub fn conform_chunk(data: Chunk, columns: &[Column]) -> Result<Chunk, Error> {
    let mut source = data.columns;
    let mut sources = crate::Sources::new(columns, source.iter().map(|c| c.name.as_str()));
    let mut out = Vec::new();
    for col in columns.iter().filter(|c| crate::loaded(c)) {
        let Some((idx, shared)) = sources.of(col) else {
            if crate::blank_binary(col, &data.left_out) {
                out.push(ChunkColumn {
                    name: col.name.clone(),
                    data_type: col.data_type,
                    values: Values::Cells(vec![CellValue::Null; data.rows]),
                });
                continue;
            }
            return Err(Error::MissingColumn {
                column: col.name.clone(),
                source_column: crate::source_name(col).to_string(),
            });
        };
        let src = match source.get_mut(idx) {
            Some(s) if shared => s.clone(),
            Some(s) => std::mem::replace(
                s,
                ChunkColumn {
                    name: String::new(),
                    data_type: s.data_type,
                    values: Values::Cells(Vec::new()),
                },
            ),
            None => continue,
        };
        let target = if col.data_type == DataType::Unknown {
            src.data_type
        } else {
            col.data_type
        };
        let values = conform_values(src.values, target, &col.name)?;
        out.push(ChunkColumn {
            name: col.name.clone(),
            data_type: target,
            values,
        });
    }
    // Keep the row count when no data column is declared.
    if out.is_empty() {
        return Ok(Chunk::default());
    }
    Chunk::new(out)
}

/// One column's values converted to `target` as [`crate::conform`] converts them.
fn conform_values(values: Values, target: DataType, column: &str) -> Result<Values, Error> {
    let mode = Coercion {
        parse_text: true,
        format_text: true,
    };
    if values.fits(target) {
        return Ok(values);
    }
    let err = |row: usize, message: String| Error::Value {
        row: row.saturating_add(1),
        column: column.to_string(),
        message,
    };
    match values {
        Values::Texts(t) => {
            let mut coded = CodedColumn::default();
            let done = coded.append_texts(&t);
            done.map_err(|e| Error::LimitExceeded(e.to_string()))?;
            conform_values(Values::Coded(coded), target, column)
        }
        Values::Indexed(i) => conform_values(Values::Coded(i.coded()?), target, column),
        Values::Kept(k) => {
            let mut coded = CodedColumn::default();
            let done = k.rows.append_to(&mut coded);
            done.map_err(|e| Error::LimitExceeded(e.to_string()))?;
            conform_values(Values::Coded(coded), target, column)
        }
        Values::Coded(c) => {
            // by distinct value: a failing one is reported at the first row holding a failing one
            let mut failed: Vec<Option<String>> = Vec::new();
            let mapped = c
                .map_distinct(|d| {
                    d.iter()
                        .map(|v| match value::coerce(v.clone(), target, mode) {
                            Ok(v) => {
                                failed.push(None);
                                v
                            }
                            Err(message) => {
                                failed.push(Some(message));
                                CellValue::Null
                            }
                        })
                        .collect()
                })
                .map_err(|e| Error::LimitExceeded(e.to_string()))?;
            if failed.iter().all(Option::is_none) {
                return Ok(Values::Coded(mapped));
            }
            let first = c.codes().iter().enumerate().find_map(|(row, code)| {
                failed
                    .get_mut(code as usize)
                    .and_then(Option::take)
                    .map(|message| (row, message))
            });
            match first {
                Some((row, message)) => Err(err(row, message)),
                // a failing value no row holds: none of the rows fails
                None => Ok(Values::Coded(mapped)),
            }
        }
        other => {
            // In place: a large column is never held twice.
            let mut values = other.into_cells();
            for (i, slot) in values.iter_mut().enumerate() {
                if value::fits(slot, target) {
                    continue;
                }
                let v = std::mem::replace(slot, CellValue::Null);
                *slot = value::coerce(v, target, mode).map_err(|message| err(i, message))?;
            }
            Ok(Values::Cells(values))
        }
    }
}
