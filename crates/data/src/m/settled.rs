//! The pieces of a table evaluated so (`eval::pieces`) on their way to the load (G1074).
//!
//! Role: load table (streaming)
//!
//! A piece whose columns all have a type is coded and handed to the sink as it comes. The type of a column without
//! one is told by all its values: the pieces are then kept, coded, and handed over once the last one is read, those
//! of another type converted. Past what a step may hold, those that follow wait in a temporary file, their types known,
//! and are coded again on their way out (G50).

use std::rc::Rc;

use super::eval::Interp;
use super::eval::pieces::same_columns;
use super::eval::pieces::shelf::Shelf;
use super::fastcsv::CountSink;
use super::value::Table;
use super::{column_type, error_counts, to_chunk, unloaded, without_rows};
use crate::value::{self as cv, Coercion};
use crate::{CellValue, Chunk, ChunkColumn, DataType, Error, TableData, Values};

/// A piece coded, and the errors of its columns.
type Coded = (Chunk, Vec<usize>);

/// See the module.
pub(super) struct Settling<'s> {
    sink: CountSink<'s>,
    errors_as_null: bool,
    /// Whether the columns may be packed.
    packed: bool,
    first: Option<Rc<Table>>,
    /// The columns without a type, among those loaded.
    untyped: Vec<usize>,
    kept: Vec<Coded>,
    /// The bytes the rows kept take, about.
    bytes: usize,
    /// The pieces after those, and the types of their untyped columns, that of a column all blank left out.
    aside: Option<Shelf>,
    types: Vec<Option<DataType>>,
    /// The columns, without rows, as the first piece has them.
    columns: Option<TableData>,
    rows: usize,
}

/// Why a piece is not taken.
pub(super) enum Refused {
    /// The evaluator is to load the table whole, or to say why it cannot.
    Back,
    Error(Error),
}

fn is_blank(v: &Values) -> bool {
    match v {
        Values::Cells(c) => c.iter().all(|v| matches!(v, CellValue::Null)),
        Values::Coded(c) => c.values().all(|v| matches!(v, bicraft_vertipaq::CellRef::Null)),
        _ => false,
    }
}

impl<'s> Settling<'s> {
    pub(super) fn new(sink: CountSink<'s>, errors_as_null: bool, packed: bool) -> Self {
        Self {
            sink,
            errors_as_null,
            packed,
            first: None,
            untyped: Vec::new(),
            kept: Vec::new(),
            bytes: 0,
            aside: None,
            types: Vec::new(),
            columns: None,
            rows: 0,
        }
    }

    pub(super) fn rows(&self) -> usize {
        self.rows
    }

    /// Takes the next rows of the table.
    pub(super) fn take(&mut self, interp: &Interp, t: &Rc<Table>) -> Result<(), Refused> {
        let first = self.first.get_or_insert_with(|| {
            let loaded = t.columns.iter().filter(|c| !unloaded(c)).enumerate();
            let untyped = loaded.filter(|(_, c)| matches!(column_type(&c.ty), Ok(None)));
            self.untyped = untyped.map(|(i, _)| i).collect();
            self.types = vec![None; self.untyped.len()];
            Rc::new(super::lib::table::with_rows(t, t.rows.range(0..0)))
        });
        if !same_columns(&first.columns, &t.columns) {
            return Err(Refused::Back);
        }
        if self.columns.is_none() {
            // (an error here is one of the types, whatever the rows)
            let none = to_chunk(first, self.errors_as_null, false).map_err(|_| Refused::Back)?;
            let none = none.into_table().map_err(|_| Refused::Back)?;
            self.columns = Some(without_rows(&none).map_err(|_| Refused::Back)?);
        }
        if t.rows.is_empty() {
            return Ok(());
        }
        // (a value that does not load is named by its row in the table)
        let chunk = to_chunk(t, self.errors_as_null, self.packed).map_err(|_| Refused::Back)?;
        let errors = error_counts(t);
        self.rows = self.rows.saturating_add(t.rows.len());
        if self.untyped.is_empty() {
            return (self.sink)(chunk, &errors).map_err(Refused::Error);
        }
        for (&c, ty) in self.untyped.iter().zip(&mut self.types) {
            if let Some(c) = chunk.columns().get(c)
                && !is_blank(&c.values)
            {
                *ty = cv::with_kind(*ty, c.data_type);
            }
        }
        if self.bytes >= interp.limits.held_bytes {
            let shelf = self
                .aside
                .get_or_insert_with(|| Shelf::new(t, interp.limits.held_bytes));
            return shelf.push(interp, t).map_err(|_| Refused::Back);
        }
        self.bytes = self.bytes.saturating_add(t.rows.held_bytes());
        self.kept.push((chunk, errors));
        Ok(())
    }

    /// The table's columns without rows, once every piece kept is handed over, and how many rows there were.
    pub(super) fn finish(mut self, interp: &Interp) -> Result<(TableData, usize), Refused> {
        let told = self.types.iter().map(|t| t.unwrap_or(DataType::String));
        let types: Vec<(usize, DataType)> = self.untyped.iter().copied().zip(told).collect();
        for coded in std::mem::take(&mut self.kept) {
            self.hand(coded, &types)?;
        }
        if let Some(mut shelf) = self.aside.take() {
            shelf.flush(interp).map_err(|_| Refused::Back)?;
            for b in 0..shelf.blocks() {
                let t = shelf.read(interp, b).map_err(|h| match h {
                    super::eval::pieces::Halt::Fail(e) => Refused::Error(e),
                    _ => Refused::Back,
                })?;
                let chunk = to_chunk(&t, self.errors_as_null, self.packed).map_err(|_| Refused::Back)?;
                self.hand((chunk, error_counts(&t)), &types)?;
            }
        }
        let mut columns = self.columns.ok_or(Refused::Back)?;
        columns.retype(&types);
        Ok((columns, self.rows))
    }

    /// Hands a piece over, its untyped columns of the types `types`.
    fn hand(&mut self, (chunk, errors): Coded, types: &[(usize, DataType)]) -> Result<(), Refused> {
        let same = |(c, t): &(usize, DataType)| chunk.columns().get(*c).is_some_and(|c| c.data_type == *t);
        let chunk = match types.iter().all(same) {
            true => chunk,
            false => retyped(chunk, types).ok_or(Refused::Back)?,
        };
        (self.sink)(chunk, &errors).map_err(Refused::Error)
    }
}

/// `chunk` with these types for some of its columns, as their values make them together with others.
fn retyped(chunk: Chunk, types: &[(usize, DataType)]) -> Option<Chunk> {
    let mode = Coercion {
        parse_text: false,
        format_text: true,
    };
    let to = |i: usize| types.iter().find(|(c, _)| *c == i).map(|(_, t)| *t);
    chunk.map_columns(|i, c| {
        let Some(to) = to(i).filter(|t| *t != c.data_type) else {
            return Some(c);
        };
        let values = match c.values {
            Values::Int { values, blank } if to == DataType::Double => Values::Real {
                values: values.into_iter().map(|n| n as f64).collect(),
                blank,
            },
            values => {
                let cells = values.into_cells().into_iter();
                Values::Cells(
                    cells
                        .map(|v| cv::coerce(v, to, mode).ok())
                        .collect::<Option<_>>()?,
                )
            }
        };
        Some(ChunkColumn {
            name: c.name,
            data_type: to,
            values,
        })
    })
}
