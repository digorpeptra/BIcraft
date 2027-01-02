//! The distinct values of a column being loaded: one cell each while they are few or of several kinds, and
//! eight bytes each ([`NumberPool`]) once they are many numbers of one kind.
//!
//! Role: store column value

use bicraft_env::seams::Seam;
use std::sync::OnceLock;

use crate::CellValue;
use crate::coded::{CellRef, room_for_one};
use crate::numpool::{NumberKind, NumberPool};

/// The distinct values from which numbers are held as numbers (few in tests).
const MANY: Seam = Seam::new("vertipaq::distinct::MANY", if cfg!(test) { 40 } else { 1 << 16 }).or(1 << 16);

/// Distinct values by code, the blank's first.
#[derive(Debug, Clone)]
pub(crate) enum Distinct {
    Cells(Vec<CellValue>),
    /// That of code `c` at place `c - 1`.
    Numbers(Box<Pooled>),
}

/// Numbers, with the cells made for what reads them so ([`Distinct::cells`]).
#[derive(Debug, Clone)]
pub(crate) struct Pooled {
    pub numbers: NumberPool,
    cells: OnceLock<Vec<CellValue>>,
}

impl From<NumberPool> for Distinct {
    fn from(numbers: NumberPool) -> Self {
        let cells = OnceLock::new();
        Distinct::Numbers(Box::new(Pooled { numbers, cells }))
    }
}

impl Distinct {
    pub fn len(&self) -> usize {
        match self {
            Distinct::Cells(v) => v.len(),
            Distinct::Numbers(p) => p.numbers.len().saturating_add(1),
        }
    }

    #[inline]
    pub fn get(&self, code: usize) -> Option<CellRef<'_>> {
        match self {
            Distinct::Cells(v) => v.get(code).map(CellRef::from),
            Distinct::Numbers(p) => match code.checked_sub(1) {
                Some(place) => p.numbers.get(place),
                None => Some(CellRef::Null),
            },
        }
    }

    pub fn last(&self) -> Option<CellRef<'_>> {
        self.get(self.len().checked_sub(1)?)
    }

    /// The values from that of code `from` on.
    pub fn iter_from(&self, from: usize) -> impl Iterator<Item = CellRef<'_>> + '_ {
        (from..self.len()).filter_map(|code| self.get(code))
    }

    /// Adds a value: in the form there is, or that its number or its kind asks for.
    #[inline]
    pub fn push(&mut self, v: CellValue) {
        if let Distinct::Numbers(p) = self {
            if p.numbers.push((&v).into()) {
                p.cells.take();
                return;
            }
            self.write_out();
        }
        if let Distinct::Cells(cells) = self {
            room_for_one(cells);
            cells.push(v);
            // (looked at again each time they double)
            if cells.len() >= MANY.get() && cells.len().is_power_of_two() {
                self.pack(None);
            }
        }
    }

    /// Makes the numbers of a pool those of `kind` ([`NumberPool::turn_into`]); `false`: they are as they were.
    pub fn turn_into(&mut self, kind: NumberKind) -> bool {
        let Distinct::Numbers(p) = self else {
            return false;
        };
        let done = p.numbers.turn_into(kind);
        if done {
            p.cells.take();
        }
        done
    }

    /// Makes the numbers of a pool cells.
    fn write_out(&mut self) {
        if let Distinct::Numbers(p) = self {
            *self = Distinct::Cells(p.cells.take().unwrap_or_else(|| p.numbers.cells()));
        }
    }

    /// Makes room for `more` numbers of `kind`: the pool to add them to; `None` when there are values of other
    /// kinds too, or few: they are then added one by one.
    pub fn numbers_for(&mut self, kind: NumberKind, more: usize) -> Option<&mut NumberPool> {
        if matches!(self, Distinct::Numbers(p) if p.numbers.kind() != kind) {
            self.write_out();
        }
        if self.len().saturating_add(more) >= MANY.get() {
            match self.len() {
                // (nothing but the blank yet)
                1 => *self = NumberPool::of(kind, 0).into(),
                _ => self.pack(Some(kind)),
            }
        }
        match self {
            Distinct::Cells(v) => {
                v.reserve_exact(more);
                None
            }
            Distinct::Numbers(p) => {
                p.cells.take();
                Some(&mut p.numbers)
            }
        }
    }

    /// Holds numbers of one kind, of `kind` when one is named, as numbers.
    fn pack(&mut self, kind: Option<NumberKind>) {
        let Distinct::Cells(cells) = self else { return };
        let mut values = cells.iter().skip(1).map(CellRef::from);
        let first = cells.get(1).and_then(|v| NumberKind::of(v.into()));
        let Some((first, _)) = first.filter(|(first, _)| kind.is_none_or(|kind| kind == *first)) else {
            return;
        };
        let mut numbers = NumberPool::of(first, cells.len());
        if values.all(|v| numbers.push(v)) {
            *self = numbers.into();
        }
    }

    /// Every value as a cell; those of numbers are made, and kept.
    pub fn cells(&self) -> &[CellValue] {
        match self {
            Distinct::Cells(v) => v,
            Distinct::Numbers(p) => p.cells.get_or_init(|| p.numbers.cells()),
        }
    }

    pub fn shrink_to_fit(&mut self) {
        match self {
            Distinct::Cells(v) => v.shrink_to_fit(),
            Distinct::Numbers(p) => p.numbers.shrink_to_fit(),
        }
    }

    /// Bytes held, but for the letters of texts.
    pub fn heap_bytes(&self) -> usize {
        let of_cells = |v: &Vec<CellValue>| v.capacity().saturating_mul(size_of::<CellValue>());
        match self {
            Distinct::Cells(v) => of_cells(v),
            Distinct::Numbers(p) => {
                let cells = p.cells.get().map_or(0, of_cells);
                p.numbers.heap_bytes().saturating_add(cells)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CodedColumn, Numbers};

    fn next(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    /// G844: a column of many numbers holds them in eight bytes each, and is, value by value and row by row, the
    /// one its rows make: numbers that grow or not, blanks among them, then a value of another kind.
    #[test]
    fn many_numbers_take_eight_bytes_each_and_are_the_same_values() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for round in 0..200usize {
            let rows = 1 + next(&mut seed) as usize % 400;
            let spread = [10, 300, 1 << 40][round % 3];
            let numbers: Vec<i64> = (0..rows as i64)
                .map(|i| match round % 2 {
                    0 => i * 3 - 100,
                    _ => (next(&mut seed) % spread) as i64 - 5,
                })
                .collect();
            let blank: Vec<bool> = (0..rows)
                .map(|_| round % 5 == 0 && next(&mut seed).is_multiple_of(4))
                .collect();
            let reals: Vec<f64> = numbers.iter().map(|n| *n as f64 / 4.0).collect();
            let (given, cell): (Numbers<'_>, &dyn Fn(usize) -> CellValue) = match round % 4 {
                0 => (Numbers::Int(&numbers), &|i| CellValue::Int(numbers[i])),
                1 => (Numbers::Decimal(&numbers), &|i| CellValue::Decimal(numbers[i])),
                2 => (Numbers::Real(&reals), &|i| CellValue::Real(reals[i])),
                _ => (Numbers::DateTime(&reals), &|i| CellValue::DateTime(reals[i])),
            };
            let mut column = CodedColumn::default();
            column.extend_numbers(given, &blank).unwrap();
            let mut want: Vec<CellValue> = (0..rows)
                .map(|i| if blank[i] { CellValue::Null } else { cell(i) })
                .collect();
            let values = column.distinct_len();
            if values > 2 * MANY.get() {
                let pool = column.numbers().unwrap();
                assert_eq!(pool.len() + 1, values);
                let mut held = column.clone();
                held.shrink_to_fit();
                let codes = held.codes().bytes();
                assert_eq!(held.heap_bytes() - codes, pool.len() * 8);
            }
            let mut firsts = vec![CellValue::Null];
            for v in &want {
                if !firsts.contains(v) {
                    firsts.push(v.clone());
                }
            }
            assert!(column.values().map(CellValue::from).eq(firsts.iter().cloned()));
            assert_eq!(column.distinct(), firsts);
            assert_eq!(column.to_vec(), want);
            // numbers met again, then values of other kinds, one of which has the bits of a number
            for v in [
                cell(rows / 2),
                CellValue::Text("a".into()),
                CellValue::Bool(true),
                cell(0),
            ] {
                column.push(v.clone()).unwrap();
                want.push(v);
            }
            assert_eq!(column.to_vec(), want, "round {round}");
            assert_eq!(column, CodedColumn::from_values(want).unwrap());
        }
    }
}
