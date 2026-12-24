//! A chunk of a table's rows as the chunked load hands it to its sink (`m::load_m_chunks`):
//! each column one cell per row, or packed (a text column as its distinct values and one code
//! per row, numbers and dates as one machine number per row), so a large file never needs one
//! [`CellValue`] per cell on its way to the model's coded columns (G136).
//!
//! Role: load table (streaming)

use bicraft_model::Column;
use bicraft_vertipaq::{CodedColumn, Numbers};

use crate::value::{self, Coercion};
use crate::{CellValue, ColumnData, DataType, DateKind, Error, TableData};

/// The rows of one column of a [`Chunk`].
#[derive(Debug, Clone)]
pub enum Values {
    /// One cell per row.
    Cells(Vec<CellValue>),
    /// The distinct values and one code per row.
    Coded(CodedColumn),
    /// A `CellValue::Int` per row. `blank` is empty when no row is blank, else one flag per row
    /// (a blank row's number is ignored); so for the other number variants.
    Int { values: Vec<i64>, blank: Vec<bool> },
    /// A `CellValue::Decimal` per row (ten-thousandths).
    Decimal { values: Vec<i64>, blank: Vec<bool> },
    /// A `CellValue::Real` per row.
    Real { values: Vec<f64>, blank: Vec<bool> },
    /// A `CellValue::DateTime` per row.
    DateTime { values: Vec<f64>, blank: Vec<bool> },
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
            Values::Int { values, .. } | Values::Decimal { values, .. } => values.len(),
            Values::Real { values, .. } | Values::DateTime { values, .. } => values.len(),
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
            Values::Int { values, blank } => number(values, blank, row, CellValue::Int),
            Values::Decimal { values, blank } => number(values, blank, row, CellValue::Decimal),
            Values::Real { values, blank } => number(values, blank, row, CellValue::Real),
            Values::DateTime { values, blank } => number(values, blank, row, CellValue::DateTime),
        }
    }

    /// One cell per row.
    pub fn into_cells(self) -> Vec<CellValue> {
        match self {
            Values::Cells(v) => v,
            Values::Coded(c) => c.to_vec(),
            Values::Int { values, blank } => numbers(values, &blank, CellValue::Int),
            Values::Decimal { values, blank } => numbers(values, &blank, CellValue::Decimal),
            Values::Real { values, blank } => numbers(values, &blank, CellValue::Real),
            Values::DateTime { values, blank } => numbers(values, &blank, CellValue::DateTime),
        }
    }

    /// Appends the rows to `column` (a coded column is appended code by code, its distinct
    /// values looked up once each).
    pub fn append_to(self, column: &mut CodedColumn) -> Result<(), Error> {
        let pushed = match self {
            Values::Cells(v) => column.extend(v),
            Values::Coded(c) if column.is_empty() => {
                *column = c;
                Ok(())
            }
            Values::Coded(c) => column.append(&c),
            Values::Int { values, blank } => column.extend_numbers(Numbers::Int(&values), &blank),
            Values::Decimal { values, blank } => column.extend_numbers(Numbers::Decimal(&values), &blank),
            Values::Real { values, blank } => column.extend_numbers(Numbers::Real(&values), &blank),
            Values::DateTime { values, blank } => column.extend_numbers(Numbers::DateTime(&values), &blank),
        };
        pushed.map_err(|e| Error::LimitExceeded(e.to_string()))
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
            Values::Int { values, blank } | Values::Decimal { values, blank } => {
                values.truncate(rows);
                blank.truncate(rows);
            }
            Values::Real { values, blank } | Values::DateTime { values, blank } => {
                values.truncate(rows);
                blank.truncate(rows);
            }
        }
    }

    /// Whether every value fits column type `t` (as [`TableData::new`] checks a cell).
    fn fits(&self, t: DataType) -> bool {
        match (self, t) {
            (_, DataType::Unknown | DataType::Variant) => true,
            (Values::Cells(v), t) => v.iter().all(|v| value::fits(v, t)),
            (Values::Coded(c), t) => c.distinct().iter().all(|v| value::fits(v, t)),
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
        }
    }
}

impl Chunk {
    /// Validates and builds a chunk ([`TableData::new`]'s checks).
    pub fn new(columns: Vec<ChunkColumn>) -> Result<Self, Error> {
        let rows = columns.first().map_or(0, |c| c.values.len());
        let mut seen: Vec<String> = Vec::with_capacity(columns.len());
        for c in &columns {
            if c.name.is_empty() {
                return Err(Error::InvalidTable("a column has an empty name".into()));
            }
            let lower = c.name.to_lowercase();
            if seen.contains(&lower) {
                return Err(Error::InvalidTable(format!("duplicate column name `{}`", c.name)));
            }
            seen.push(lower);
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
                    message: format!("{v:?} does not fit column type {:?}", c.data_type),
                });
            }
        }
        Ok(Chunk {
            columns,
            rows,
            date_kinds: Vec::new(),
            left_out: Vec::new(),
        })
    }

    pub(crate) fn set_left_out(&mut self, names: Vec<String>) {
        self.left_out = names;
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
        })
    }
}

/// [`crate::conform`] of a chunk: the same columns, conversions and errors, a packed column
/// kept packed where its values fit the declared type and a coded one converted by its
/// distinct values (an error names the first row that holds the value).
pub fn conform_chunk(data: Chunk, columns: &[Column]) -> Result<Chunk, Error> {
    let mut source = data.columns;
    let mut out = Vec::new();
    for col in columns.iter().filter(|c| c.expression.is_none()) {
        let names: Vec<&str> = source.iter().map(|c| c.name.as_str()).collect();
        let Some((idx, shared)) = crate::source_of(col, columns, &names) else {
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
                    .get_mut(*code as usize)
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
