//! The distinct numbers of a column of many, eight bytes each: held as cells of 24, those of a column of ten
//! million amounts take 240 MB, which one thread writes one after the other while it numbers the rows. What
//! reads the column (a query, an encoder) shares them.
//!
//! Role: store number column

use bicraft_env::seams::Seam;
use std::sync::{Mutex, PoisonError};

use crate::coded::{CellRef, DATE_TIME, DECIMAL, INT, REAL, room_for_one};
use crate::encode::{Runner, on_threads};
use crate::growing::unfinished;
use crate::{CellValue, Error};

/// Numbers written out by a thread at once.
const BLOCK: Seam = Seam::new("vertipaq::numpool::BLOCK", if cfg!(test) { 32 } else { 1 << 16 }).or(1 << 16);

/// Doubles below this that have no fraction are taken for whole numbers.
pub const WHOLE: f64 = 9.0e15;

/// The kind of the values of a [`NumberPool`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NumberKind {
    Int,
    /// In ten-thousandths.
    Decimal,
    Real,
    /// OLE Automation days.
    DateTime,
}

impl NumberKind {
    /// The kind of `v` and its bytes, the lowest first; `None`: no number.
    #[inline]
    pub(crate) fn of(v: CellRef<'_>) -> Option<(NumberKind, [u8; 8])> {
        Some(match v {
            CellRef::Int(n) => (NumberKind::Int, n.to_le_bytes()),
            CellRef::Decimal(n) => (NumberKind::Decimal, n.to_le_bytes()),
            CellRef::Real(x) => (NumberKind::Real, x.to_le_bytes()),
            CellRef::DateTime(x) => (NumberKind::DateTime, x.to_le_bytes()),
            CellRef::Null | CellRef::Text(_) | CellRef::Bool(_) => return None,
        })
    }

    /// The kind of `rows`; `None`: they are texts.
    pub(crate) fn told_by(rows: &crate::Rows) -> Option<NumberKind> {
        Some(match rows {
            crate::Rows::Int(..) => NumberKind::Int,
            crate::Rows::Decimal(..) => NumberKind::Decimal,
            crate::Rows::Real(..) => NumberKind::Real,
            crate::Rows::DateTime(..) => NumberKind::DateTime,
            crate::Rows::Texts(_) => return None,
        })
    }

    /// The kind that [`crate::coded::number_of`] tells so.
    pub(crate) fn told(kind: u64) -> Option<NumberKind> {
        Some(match kind {
            INT => NumberKind::Int,
            DECIMAL => NumberKind::Decimal,
            REAL => NumberKind::Real,
            DATE_TIME => NumberKind::DateTime,
            _ => return None,
        })
    }

    #[inline]
    fn value(self, bytes: [u8; 8]) -> CellRef<'static> {
        match self {
            NumberKind::Int => CellRef::Int(i64::from_le_bytes(bytes)),
            NumberKind::Decimal => CellRef::Decimal(i64::from_le_bytes(bytes)),
            NumberKind::Real => CellRef::Real(f64::from_le_bytes(bytes)),
            NumberKind::DateTime => CellRef::DateTime(f64::from_le_bytes(bytes)),
        }
    }
}

/// Distinct numbers of one kind by place, in the order the rows first have them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumberPool {
    kind: NumberKind,
    /// Eight bytes each, the lowest first, as a `.dictionary` file has them.
    numbers: Vec<[u8; 8]>,
}

impl NumberPool {
    /// None yet, with room for `room`.
    pub(crate) fn of(kind: NumberKind, room: usize) -> NumberPool {
        NumberPool {
            kind,
            numbers: Vec::with_capacity(room),
        }
    }

    /// The numbers `numbers` of `kind`, as [`NumberPool::numbers`] gave them.
    pub fn of_bytes(kind: NumberKind, numbers: Vec<[u8; 8]>) -> NumberPool {
        NumberPool { kind, numbers }
    }

    /// The distinct values `cells`, the blank's first; `None` when they are not numbers of one kind.
    pub fn of_cells(cells: &[CellValue]) -> Option<NumberPool> {
        let cells = cells.get(1..)?;
        let (kind, _) = NumberKind::of(cells.first()?.into())?;
        let number = |v: &CellValue| NumberKind::of(v.into()).filter(|(k, _)| *k == kind);
        let numbers = cells.iter().map(|v| number(v).map(|(_, bytes)| bytes));
        Some(NumberPool {
            kind,
            numbers: numbers.collect::<Option<_>>()?,
        })
    }

    pub fn kind(&self) -> NumberKind {
        self.kind
    }

    /// How many there are.
    pub fn len(&self) -> usize {
        self.numbers.len()
    }

    pub fn is_empty(&self) -> bool {
        self.numbers.is_empty()
    }

    /// The bytes of each: a whole number (a fixed decimal's ten-thousandths), or a double.
    pub fn numbers(&self) -> &[[u8; 8]] {
        &self.numbers
    }

    /// Bytes held.
    pub fn heap_bytes(&self) -> usize {
        self.numbers.capacity().saturating_mul(8)
    }

    /// The number at `place`.
    #[inline]
    pub fn get(&self, place: usize) -> Option<CellRef<'static>> {
        self.numbers.get(place).map(|bytes| self.kind.value(*bytes))
    }

    /// A blank, then each number as a cell, made on several threads.
    pub fn cells(&self) -> Vec<CellValue> {
        let made = on_threads(self.len().div_ceil(BLOCK.get()), |b| {
            let numbers = self.numbers.chunks(BLOCK.get()).nth(b).unwrap_or_default();
            let cell = |bytes: &[u8; 8]| CellValue::from(self.kind.value(*bytes));
            numbers.iter().map(cell).collect::<Vec<_>>()
        });
        let mut cells = Vec::with_capacity(self.len().saturating_add(1));
        cells.push(CellValue::Null);
        cells.extend(made.into_iter().flatten());
        cells
    }

    /// Whether two of them may be one number all the same: a zero and its negative, or amounts so large that
    /// their doubles, by which a query tells numbers apart, may be the same.
    pub fn may_be_alike(&self) -> bool {
        let mut all = self.numbers.iter();
        match self.kind {
            NumberKind::Int => false,
            NumberKind::Decimal => all.any(|n| i64::from_le_bytes(*n).unsigned_abs() >= 1 << 45),
            NumberKind::Real | NumberKind::DateTime => {
                all.filter(|x| f64::from_le_bytes(**x) == 0.0).count() > 1
            }
        }
    }

    /// Makes them numbers of `kind`, each where it is; `false`, and they stay as they are, where one of them is no such
    /// number or two of them would be one.
    pub(crate) fn turn_into(&mut self, kind: NumberKind) -> bool {
        /// The whole numbers a double holds one by one.
        const EXACT: u64 = 1 << 53;
        type Turn = fn([u8; 8]) -> [u8; 8];
        let doubles = || self.numbers.iter().map(|n| f64::from_le_bytes(*n));
        let wholes = || self.numbers.iter().map(|n| i64::from_le_bytes(*n));
        let (apart, turn): (bool, Turn) = match (self.kind, kind) {
            (from, to) if from == to => return true,
            (NumberKind::Real, NumberKind::Int) => (
                doubles().all(|x| x.fract() == 0.0 && x.abs() < WHOLE) && !self.may_be_alike(),
                |n| (f64::from_le_bytes(n) as i64).to_le_bytes(),
            ),
            (NumberKind::Int, NumberKind::Real) => (wholes().all(|n| n.unsigned_abs() <= EXACT), |n| {
                (i64::from_le_bytes(n) as f64).to_le_bytes()
            }),
            (NumberKind::Real, NumberKind::DateTime) => (true, |n| n),
            _ => return false,
        };
        if apart {
            self.numbers.iter_mut().for_each(|n| *n = turn(*n));
            self.kind = kind;
        }
        apart
    }

    /// Adds a number; `false` for a value of another kind.
    #[inline]
    pub(crate) fn push(&mut self, v: CellRef<'_>) -> bool {
        match NumberKind::of(v) {
            Some((kind, bytes)) if kind == self.kind => {
                room_for_one(&mut self.numbers);
                self.numbers.push(bytes);
                true
            }
            _ => false,
        }
    }

    pub(crate) fn shrink_to_fit(&mut self) {
        self.numbers.shrink_to_fit();
    }

    /// Adds as many numbers as the lengths of `parts` tell, those of a part written by `fill`: every part on
    /// whatever thread of `run` is free.
    pub(crate) fn extend_by_parts(
        &mut self,
        parts: &[usize],
        run: Runner<'_>,
        fill: impl Fn(usize, &mut [[u8; 8]]) + Sync,
    ) -> Result<(), Error> {
        let all = &mut self.numbers;
        let known = all.len();
        let len = parts.iter().fold(known, |n, part| n.saturating_add(*part));
        if known <= len / 4 {
            // (memory the system gives zeroed: the threads that fill it are the first to touch it)
            let mut whole = vec![[0; 8]; len];
            if let Some(held) = whole.get_mut(..known) {
                held.copy_from_slice(all);
            }
            *all = whole;
        } else {
            all.reserve_exact(len.saturating_sub(known));
            all.resize(len, [0; 8]);
        }
        let mut rest = all.get_mut(known..).unwrap_or_default();
        let mut slices = Vec::with_capacity(parts.len());
        for part in parts {
            let (now, after) = rest.split_at_mut((*part).min(rest.len()));
            slices.push(Mutex::new(now));
            rest = after;
        }
        let done = run(slices.len(), &|p| {
            if let Some(slice) = slices.get(p) {
                fill(p, &mut slice.lock().unwrap_or_else(PoisonError::into_inner));
            }
        });
        if done { Ok(()) } else { Err(unfinished()) }
    }
}

#[cfg(test)]
#[path = "numpool_tests.rs"]
mod tests;
