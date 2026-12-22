//! A query's columns loaded into a model as codes (G248): each block of rows coded on the scan pool
//! from the cells the steps hold (`cols.rs`), the blocks put together in row order, so a refresh
//! makes no [`CellValue`] per cell and copies each distinct text once.
//!
//! Role: load table column
//!
//! The values are those [`super::column_data`] gives, which stays the reference: a column with a
//! value that does not load into its type (an error, a text among numbers) is left to it, which
//! makes the same value or names the row.

use bicraft_scan::pool;
use bicraft_vertipaq::{CellRef, CodedBlock, CodedColumn};

use super::cols::{Cell, View};
use super::eval::blocks::BLOCK;
use super::value::{Table, Value};
use crate::value::{self as cv, Coercion};
use crate::{CellValue, DataType};

/// Fewest rows worth waking the pool for.
const MANY: usize = if cfg!(test) { 20 } else { 1 << 12 };

/// A column's cells as the workers read them.
struct Source<'a> {
    view: View<'a>,
    rows: usize,
    /// The values only the evaluator holds, as loaded; `None` for one that does not load.
    odd: Vec<Option<CellValue>>,
    declared: Option<DataType>,
}

/// The columns of `t`, each with its type and its rows as codes; `None` for a column
/// [`super::column_data`] loads: `declared` gives none for it, its rows are not held as cells, or
/// some value does not load straight.
pub(super) fn columns(
    t: &Table,
    declared: &[Option<Option<DataType>>],
    errors_as_null: bool,
) -> Vec<Option<(DataType, CodedColumn)>> {
    let held = t.rows.held_cols().map(|c| c.as_slice()).unwrap_or_default();
    let cells: Vec<_> = declared
        .iter()
        .enumerate()
        .map(|(i, d)| Some(((*d)?, held.get(i)?.cells()?)))
        .collect();
    let sources: Vec<Option<Source<'_>>> = cells
        .iter()
        .map(|c| {
            let (declared, cells) = c.as_ref()?;
            let load = |v: &Value| super::cell(v, *declared, errors_as_null).ok();
            Some(Source {
                view: cells.view(),
                rows: cells.len(),
                odd: cells.odd().iter().map(load).collect(),
                declared: *declared,
            })
        })
        .collect();
    let one = |i: usize| sources.get(i).and_then(Option::as_ref).and_then(Source::coded);
    let all = || (0..sources.len()).map(one).collect();
    if t.rows.len() < MANY {
        return all();
    }
    pool::map(sources.len(), one).unwrap_or_else(all)
}

/// `one` of every block of `rows` rows, on the pool; `None` when it gives none for a block.
fn by_blocks<T: Send>(
    rows: usize,
    one: impl Fn(std::ops::Range<usize>) -> Option<T> + Sync,
) -> Option<Vec<T>> {
    let block = |b: usize| {
        let from = b.saturating_mul(BLOCK);
        one(from..from.saturating_add(BLOCK).min(rows))
    };
    pool::map(rows.div_ceil(BLOCK), block)?.into_iter().collect()
}

impl Source<'_> {
    fn coded(&self) -> Option<(DataType, CodedColumn)> {
        let data_type = match self.declared {
            Some(t) => t,
            None => self.inferred()?,
        };
        let mode = Coercion {
            parse_text: false,
            format_text: false,
        };
        let blocks = by_blocks(self.rows, |rows| {
            let mut out = CodedBlock::with_capacity(rows.len());
            for row in rows {
                out.push(match self.view.cell(row) {
                    Some(Cell::Null) => CellRef::Null,
                    Some(Cell::Text(std::borrow::Cow::Borrowed(t))) if data_type == DataType::String => {
                        CellRef::Text(t)
                    }
                    Some(c) => {
                        let v = super::cell(&c.value(), self.declared, false).ok()?;
                        scalar(cv::coerce(v, data_type, mode).ok()?)?
                    }
                    None => CellRef::from(self.odd_at(row).filter(|v| cv::fits(v, data_type))?),
                });
            }
            Some(out)
        })?;
        let mut out = CodedColumn::with_capacity(self.rows);
        for b in &blocks {
            out.append_block(b).ok()?;
        }
        Some((data_type, out))
    }

    fn odd_at(&self, row: usize) -> Option<&CellValue> {
        let i = usize::try_from(self.view.bits(row)).ok()?;
        self.odd.get(i)?.as_ref()
    }

    /// The type of an untyped column, as [`cv::infer_from_values`] tells it from every value.
    fn inferred(&self) -> Option<DataType> {
        let kinds = by_blocks(self.rows, |rows| {
            let mut kind = None;
            for row in rows {
                kind = match self.view.cell(row) {
                    Some(Cell::Text(_)) => cv::with_kind(kind, DataType::String),
                    Some(c) => cv::with_value(kind, &super::cell(&c.value(), None, false).ok()?),
                    None => cv::with_value(kind, self.odd_at(row)?),
                };
            }
            Some(kind)
        })?;
        let kind = kinds.into_iter().flatten().fold(None, cv::with_kind);
        Some(kind.unwrap_or(DataType::String))
    }
}

/// A value that is no text, borrowing nothing.
fn scalar(v: CellValue) -> Option<CellRef<'static>> {
    Some(match v {
        CellValue::Null => CellRef::Null,
        CellValue::Int(n) => CellRef::Int(n),
        CellValue::Real(x) => CellRef::Real(x),
        CellValue::Bool(b) => CellRef::Bool(b),
        CellValue::DateTime(x) => CellRef::DateTime(x),
        CellValue::Decimal(n) => CellRef::Decimal(n),
        CellValue::Text(_) => return None,
    })
}
