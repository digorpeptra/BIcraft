//! A column of computed values, held as those of a loaded table are: each value is given once it is made, and only its code
//! and the different ones are kept (`docs/dev/memory-and-files.md`, "Columns computed in the session"). A list of them would
//! take 24 bytes a row, and the letters of each text.
//!
//! Role: create column

use bicraft_data::Values;
use bicraft_scan::pool::Looks;
use bicraft_vertipaq::{CellRef, CellValue, CodedColumn, Rows, TextRows};

use crate::pbix_struct::{GrowingCols, append_values, finished};

/// Rows gathered before they are numbered together.
const GATHERED: usize = if cfg!(test) { 64 } else { 1 << 16 };

/// Rows not numbered yet.
enum Gathered {
    Blanks(usize),
    /// Of one kind.
    Rows(Rows),
    /// Of several kinds, or true and false.
    Cells(Vec<CellValue>),
}

/// See the module.
pub(crate) struct ComputedRows {
    numbered: GrowingCols,
    rows: Gathered,
    pool: &'static bicraft_mem::Pool,
    looks: Looks,
}

impl ComputedRows {
    /// No row yet; what numbering them takes is counted in `pool`.
    pub(crate) fn new(pool: &'static bicraft_mem::Pool) -> ComputedRows {
        ComputedRows {
            numbered: GrowingCols::new(),
            rows: Gathered::Blanks(0),
            pool,
            looks: Looks::default(),
        }
    }

    /// Bytes held, about, with what numbering the rows that wait takes.
    pub(crate) fn heap_bytes(&self) -> usize {
        let of = |c: &bicraft_vertipaq::GrowingColumn| c.heap_bytes().saturating_add(c.numbering_bytes());
        self.numbered.iter().fold(0, |n, (_, c)| n.saturating_add(of(c)))
    }

    /// Appends a row.
    pub(crate) fn push(&mut self, v: CellRef<'_>) -> Result<(), String> {
        self.looks.step();
        if !self.rows.push(v) {
            // (values of another kind, or too many letters)
            let mut cells = std::mem::replace(&mut self.rows, Gathered::Blanks(0)).into_cells();
            cells.push(v.into());
            self.rows = Gathered::Cells(cells);
        }
        if self.rows.len() >= GATHERED {
            self.number()?;
        }
        Ok(())
    }

    /// Numbers the rows gathered, or has them wait for more.
    fn number(&mut self) -> Result<(), String> {
        let values = match std::mem::replace(&mut self.rows, Gathered::Blanks(0)) {
            Gathered::Blanks(0) => return Ok(()),
            Gathered::Rows(rows) => Values::from(rows),
            other => Values::Cells(other.into_cells()),
        };
        append_values(&mut self.numbered, vec![(String::new(), values)], self.pool)
    }

    /// The column: the one that pushing each of the values into a [`CodedColumn`] makes.
    pub(crate) fn finish(mut self) -> Result<CodedColumn, String> {
        self.number()?;
        let made = finished(self.numbered, self.pool)?.into_iter().next();
        let mut column = made.map(|(_, c)| c).unwrap_or_default();
        column.shrink_to_fit();
        Ok(column)
    }
}

impl Gathered {
    fn len(&self) -> usize {
        match self {
            Gathered::Blanks(n) => *n,
            Gathered::Rows(rows) => rows.len(),
            Gathered::Cells(cells) => cells.len(),
        }
    }

    /// Adds a row; `false` when it does not go with the others: nothing is added.
    fn push(&mut self, v: CellRef<'_>) -> bool {
        /// A number beside the others; the blanks are told once there is one.
        fn add<T>(rows: &mut Vec<T>, blank: &mut Vec<bool>, v: T) {
            rows.push(v);
            if !blank.is_empty() {
                blank.push(false);
            }
        }
        fn skip<T: Default>(rows: &mut Vec<T>, blank: &mut Vec<bool>) {
            blank.resize(rows.len(), false);
            rows.push(T::default());
            blank.push(true);
        }
        if let Gathered::Blanks(n) = self {
            let Some(mut rows) = started(v, *n) else {
                let blank = matches!(v, CellRef::Null);
                *n = n.saturating_add(usize::from(blank));
                return blank;
            };
            if let Rows::Texts(t) = &mut rows {
                (0..*n).for_each(|_| t.push_blank());
            }
            *self = Gathered::Rows(rows);
        }
        match (self, v) {
            (Gathered::Cells(cells), v) => cells.push(v.into()),
            (Gathered::Rows(Rows::Int(rows, blank)), CellRef::Int(v))
            | (Gathered::Rows(Rows::Decimal(rows, blank)), CellRef::Decimal(v)) => add(rows, blank, v),
            (Gathered::Rows(Rows::Real(rows, blank)), CellRef::Real(v))
            | (Gathered::Rows(Rows::DateTime(rows, blank)), CellRef::DateTime(v)) => add(rows, blank, v),
            (Gathered::Rows(Rows::Int(rows, blank) | Rows::Decimal(rows, blank)), CellRef::Null) => {
                skip(rows, blank);
            }
            (Gathered::Rows(Rows::Real(rows, blank) | Rows::DateTime(rows, blank)), CellRef::Null) => {
                skip(rows, blank);
            }
            (Gathered::Rows(Rows::Texts(rows)), CellRef::Text(v)) => return rows.push(v),
            (Gathered::Rows(Rows::Texts(rows)), CellRef::Null) => rows.push_blank(),
            _ => return false,
        }
        true
    }

    fn into_cells(self) -> Vec<CellValue> {
        match self {
            Gathered::Blanks(n) => vec![CellValue::Null; n],
            Gathered::Rows(rows) => Values::from(rows).into_cells(),
            Gathered::Cells(cells) => cells,
        }
    }
}

/// The rows that start with `blanks` of them, then `v`, which is not there yet; `None`: it is held as a cell, or blank.
fn started(v: CellRef<'_>, blanks: usize) -> Option<Rows> {
    let flags = || vec![true; blanks];
    Some(match v {
        CellRef::Int(_) => Rows::Int(vec![0; blanks], flags()),
        CellRef::Decimal(_) => Rows::Decimal(vec![0; blanks], flags()),
        CellRef::Real(_) => Rows::Real(vec![0.0; blanks], flags()),
        CellRef::DateTime(_) => Rows::DateTime(vec![0.0; blanks], flags()),
        CellRef::Text(_) => Rows::Texts(TextRows::default()),
        CellRef::Null | CellRef::Bool(_) => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the kinds and the order of the values, the column is the one that pushing each of them makes.
    #[test]
    fn computed_rows_make_the_column_of_their_values() {
        let mut seed = 7u64;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        for case in 0..240u64 {
            let (rows, spread) = (next(700), [3, 50, 1 << 40][next(3) as usize]);
            let (blanks, mixed, lead) = (next(3), next(4) == 0, next(150));
            let values: Vec<CellValue> = (0..rows)
                .map(|row| {
                    if row < lead && case % 3 == 0 || blanks > 0 && next(7) == 0 {
                        return CellValue::Null;
                    }
                    let n = next(spread) as i64;
                    match if mixed { next(6) } else { case % 6 } {
                        0 => CellValue::Int(n),
                        1 => CellValue::Decimal(n),
                        2 => CellValue::Real(n as f64 / 8.0),
                        3 => CellValue::DateTime(n as f64 / 24.0),
                        4 => CellValue::Text(format!("t{n}")),
                        _ => CellValue::Bool(n % 2 == 0),
                    }
                })
                .collect();
            let mut made = ComputedRows::new(bicraft_mem::global());
            for v in &values {
                made.push(v.into()).unwrap();
            }
            let made = made.finish().unwrap();
            let want = CodedColumn::from_slice(&values).unwrap();
            assert_eq!(made, want, "case {case}");
            assert_eq!(made.distinct(), want.distinct(), "case {case}");
        }
    }
}
