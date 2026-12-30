//! A column a fast path fills one value at a time and keeps packed ([`Values`]): of its declared
//! type, or of the type of the values met so far when it has none; and the parts of a table read so, on their way to the load.
//!
//! Role: store table column (fast-path)
//!
//! The type of a column without one is the one [`cv::infer_from_values`] tells from all its
//! values, so the parts of a table read apart are typed together at the end
//! ([`Parts`]).

use super::csvrows::Column;
use super::fastcsv::CountSink;
use super::fastload::{Conv, table};
use crate::value::{self as cv, Coercion};
use crate::{CellValue, Chunk, ChunkColumn, ColumnData, DataType, Error, TableData, Values};

/// A column being filled.
pub(crate) struct Filled {
    column: Column,
    /// Its type; for one without a declared type, the type of the values so far (`None`: only
    /// blanks, counted in `blanks`).
    kind: Option<DataType>,
    declared: bool,
    blanks: usize,
    /// Without a declared type: values of several kinds, one cell per row.
    mixed: bool,
    /// Texts are kept as distinct values and codes.
    packed: bool,
}

impl Filled {
    pub(super) fn new(declared: Option<DataType>, packed: bool) -> Self {
        Self {
            column: Column::new(declared.unwrap_or(DataType::Unknown), packed),
            kind: declared,
            declared: declared.is_some(),
            blanks: 0,
            mixed: false,
            packed,
        }
    }

    pub(super) fn len(&self) -> usize {
        match self.kind {
            Some(_) => self.column.values.len(),
            None => self.blanks,
        }
    }

    /// Adds a value: of the declared type, or, without one, as `super::cell` loads an untyped one
    /// (a whole number is a [`CellValue::Int`]; a duration is not taken).
    #[inline]
    pub(super) fn push(&mut self, v: CellValue) {
        if self.declared {
            return self.column.push(v);
        }
        let kind = cv::with_value(self.kind, &v);
        if kind != self.kind {
            self.retype(kind);
        }
        match (kind, v) {
            (None, _) => self.blanks += 1,
            (Some(DataType::Double), CellValue::Int(i)) => self.column.push(CellValue::Real(i as f64)),
            (Some(DataType::String), v) => {
                self.mixed |= !matches!(v, CellValue::Text(_) | CellValue::Null);
                self.column.push(v);
            }
            (_, v) => self.column.push(v),
        }
    }

    #[inline]
    pub(super) fn push_text(&mut self, t: &str) {
        if self.kind != Some(DataType::String) {
            return self.push(CellValue::Text(t.to_string()));
        }
        self.column.push_text(t);
    }

    /// The type of the values so far, `None` while all are blank.
    pub(super) fn kind(&self) -> Option<DataType> {
        self.kind
    }

    /// Adds blanks up to `rows` rows.
    pub(super) fn pad(&mut self, rows: usize) {
        for _ in self.len()..rows {
            self.push(CellValue::Null);
        }
    }

    /// The values met now have type `kind`: those before are held as it holds them.
    fn retype(&mut self, kind: Option<DataType>) {
        let before = std::mem::replace(&mut self.kind, kind);
        match (before, kind) {
            (None, Some(t)) => {
                self.column = Column::new(t, self.packed);
                for _ in 0..std::mem::take(&mut self.blanks) {
                    self.column.push(CellValue::Null);
                }
            }
            (Some(DataType::Int64), Some(DataType::Double)) => {
                self.column.finish();
                let held = std::mem::replace(&mut self.column.values, Values::Cells(Vec::new()));
                self.column.values = widened(held);
            }
            _ => {
                self.column.finish();
                let held = std::mem::replace(&mut self.column.values, Values::Cells(Vec::new()));
                self.column.values = Values::Cells(held.into_cells());
                self.mixed = true;
            }
        }
    }

    /// The values, one cell per row: whole numbers among others as doubles, which have the same text.
    pub(super) fn into_cells(mut self) -> Vec<CellValue> {
        self.column.finish();
        match self.kind {
            None => vec![CellValue::Null; self.blanks],
            Some(_) => self.column.values.into_cells(),
        }
    }

    /// The column in the table's type `t` for it: its declared type, or the one its values and those
    /// read apart from them have together. The row (0-based) of a value that does not convert, and
    /// why.
    pub(super) fn into_values(mut self, t: DataType) -> Result<Values, (usize, String)> {
        self.column.finish();
        match self.kind {
            Some(kind) if self.declared || (kind == t && !self.mixed) => Ok(self.column.values),
            Some(DataType::Int64) if t == DataType::Double => Ok(widened(self.column.values)),
            _ => {
                let mode = Coercion {
                    parse_text: false,
                    format_text: true,
                };
                let cells = self.into_cells().into_iter().enumerate();
                cells
                    .map(|(row, v)| cv::coerce(v, t, mode).map_err(|m| (row, m)))
                    .collect::<Result<_, _>>()
                    .map(Values::Cells)
            }
        }
    }
}

/// Whole numbers as doubles.
fn widened(values: Values) -> Values {
    match values {
        Values::Int { values, blank } => Values::Real {
            values: values.into_iter().map(|i| i as f64).collect(),
            blank,
        },
        other => other,
    }
}

/// Consecutive rows of a table.
pub(super) struct Part {
    pub(super) rows: usize,
    pub(super) cols: Vec<Filled>,
    /// Error values per column, loaded as blanks.
    pub(super) errors: Vec<usize>,
}

/// The rows of a table read a [`Part`] at a time: handed to the load's sink as they come when every
/// column has its type; an untyped column's type is inferred from all its values, so the parts are
/// kept until the last one.
pub(super) struct Parts<'s> {
    sink: Option<CountSink<'s>>,
    held: Vec<Part>,
    /// Rows handed over.
    sent: usize,
    rows: usize,
}

impl<'s> Parts<'s> {
    pub(super) fn new(sink: Option<CountSink<'s>>) -> Self {
        Self {
            sink,
            held: Vec::new(),
            sent: 0,
            rows: 0,
        }
    }

    pub(super) fn has_sink(&self) -> bool {
        self.sink.is_some()
    }

    /// The parts kept.
    pub(super) fn held(&mut self) -> &mut [Part] {
        &mut self.held
    }

    /// Whether rows went to the sink.
    pub(super) fn is_sunk(&self) -> bool {
        self.sent > 0
    }

    /// Adds the next rows of the columns `cols`.
    pub(super) fn add(&mut self, cols: &[Conv], part: Part) -> Result<(), Error> {
        self.rows = self.rows.saturating_add(part.rows);
        self.held.push(part);
        if self.sink.is_some() && cols.iter().all(|c| c.declared.is_some()) {
            self.send(cols, &self.types(cols))?;
        }
        Ok(())
    }

    /// The table's types for `cols`.
    fn types(&self, cols: &[Conv]) -> Vec<DataType> {
        let of = |i: usize| self.held.iter().filter_map(move |p| p.cols.get(i)?.kind);
        cols.iter()
            .enumerate()
            .map(|(i, c)| match c.declared {
                Some(t) => t,
                None => of(i).fold(None, cv::with_kind).unwrap_or(DataType::String),
            })
            .collect()
    }

    fn send(&mut self, cols: &[Conv], types: &[DataType]) -> Result<(), Error> {
        let Some(sink) = self.sink.as_mut() else {
            return Ok(());
        };
        for part in self.held.drain(..).filter(|p| p.rows > 0) {
            let chunk = chunk(cols, types, part.cols, self.sent)?;
            self.sent = self.sent.saturating_add(part.rows);
            sink(chunk, &part.errors)?;
        }
        Ok(())
    }

    /// The table (with a sink, its columns without rows) and its row count.
    pub(super) fn finish(mut self, cols: &[Conv]) -> Result<(TableData, usize), Error> {
        if self.sink.is_some() {
            let types = self.types(cols);
            self.send(cols, &types)?;
            return Ok((columns(cols, &types)?, self.rows));
        }
        let mut cells: Vec<Vec<CellValue>> = cols.iter().map(|_| Vec::with_capacity(self.rows)).collect();
        let mut errors = Vec::new();
        for part in self.held {
            crate::tally(&mut errors, &part.errors);
            for (all, col) in cells.iter_mut().zip(part.cols) {
                all.append(&mut col.into_cells());
            }
        }
        let mut data = table(cols, cells)?;
        data.set_errors(errors);
        Ok((data, self.rows))
    }
}

/// The columns `cols` of consecutive rows as a chunk whose first row is the table's row `first`
/// (0-based).
fn chunk(cols: &[Conv], types: &[DataType], values: Vec<Filled>, first: usize) -> Result<Chunk, Error> {
    let mut columns = Vec::with_capacity(cols.len());
    for ((c, data_type), values) in cols.iter().zip(types).zip(values) {
        columns.push(ChunkColumn {
            name: c.name.clone(),
            data_type: *data_type,
            values: values
                .into_values(*data_type)
                .map_err(|(row, message)| Error::Value {
                    row: first.saturating_add(row).saturating_add(1),
                    column: c.name.clone(),
                    message,
                })?,
        });
    }
    let mut data = Chunk::new(columns)?;
    data.set_date_kinds(cols.iter().map(|c| c.kind).collect());
    Ok(data)
}

/// The columns `cols` of types `types`, without rows.
fn columns(cols: &[Conv], types: &[DataType]) -> Result<TableData, Error> {
    let columns = cols.iter().zip(types).map(|(c, t)| ColumnData {
        name: c.name.clone(),
        data_type: *t,
        values: Vec::new(),
    });
    let mut data = TableData::new(columns.collect())?;
    data.set_date_kinds(cols.iter().map(|c| c.kind).collect());
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m::tests_fastexcel::Rng;

    /// An untyped column filled packed, in parts typed together, is the one cells give.
    #[test]
    fn untyped_columns_are_typed_as_their_cells() {
        let mut rng = Rng(0x1357_9bdf_0246_8ace);
        for _ in 0..3_000 {
            let some: Vec<usize> = (0..1 + rng.below(3)).map(|_| rng.below(6)).collect();
            let rows: Vec<CellValue> = (0..rng.below(30))
                .map(|_| match some[rng.below(some.len())] {
                    0 => CellValue::Null,
                    1 => CellValue::Int(rng.below(9) as i64 - 4),
                    2 => CellValue::Real(rng.below(9) as f64 + 0.25),
                    3 => CellValue::Text(["", "a", "1", "TRUE"][rng.below(4)].into()),
                    4 => CellValue::Bool(rng.below(2) == 0),
                    _ => CellValue::DateTime(rng.below(9) as f64 + 0.5),
                })
                .collect();
            let conv = Conv {
                name: "c".into(),
                declared: None,
                to: None,
                kind: None,
                losing: None,
            };
            let conv = std::slice::from_ref(&conv);
            let want = table(conv, vec![rows.clone()]).unwrap();
            for packed in [true, false] {
                let mut got = Vec::new();
                let mut sink = |c: Chunk, _: &[usize]| {
                    let c = c.into_table()?.into_columns().remove(0);
                    assert_eq!(c.data_type, want.columns()[0].data_type);
                    got.extend(c.values);
                    Ok(())
                };
                let mut parts = Parts::new(packed.then_some(&mut sink));
                for part in rows.chunks(1 + rng.below(12)) {
                    let mut f = Filled::new(None, packed);
                    for v in part {
                        match v {
                            CellValue::Text(t) => f.push_text(t),
                            v => f.push(v.clone()),
                        }
                    }
                    assert_eq!(f.len(), part.len());
                    let part = Part {
                        rows: part.len(),
                        cols: vec![f],
                        errors: vec![0],
                    };
                    parts.add(conv, part).unwrap();
                }
                let (table, count) = parts.finish(conv).unwrap();
                assert_eq!(count, rows.len());
                let column = table.into_columns().remove(0);
                assert_eq!(column.data_type, want.columns()[0].data_type, "{rows:?}");
                if !packed {
                    got = column.values;
                }
                assert_eq!(got, want.columns()[0].values, "{rows:?}");
            }
        }
    }
}
