//! The rows of a table of values ([`super::Tab::Tuples`]), held by column while nothing reads
//! them as rows (`docs/dev/engine.md`, "Relationships and big dimensions"). `VALUES(Client[ClientKey])`, a
//! `FILTER`, `EXCEPT` or `INTERSECT` of it and the columns `ADDCOLUMNS` gives it are the codes of
//! the model column and one list per added column: counting them, filtering them and turning them
//! into a filter builds no value, hashes none and looks none up. The rows are built once when
//! something reads them all, the same as if they had been from the start.
//! Role: store table row

use std::borrow::Cow;
use std::ops::Deref;
use std::sync::{Arc, OnceLock, Weak};

use super::super::store::ColData;
use super::{ColId, V};
use bicraft_scan::pool::{Looking as _, Once as _};

/// One column of such a table.
#[derive(Debug, Clone)]
pub(super) enum Held {
    /// The values of the codes `codes` of the model column `col`.
    Codes {
        col: ColId,
        data: Arc<ColData>,
        codes: Arc<Vec<u32>>,
    },
    /// Those of a column made of an expression, each value once (`preview_eval_made.rs`).
    Made {
        data: Arc<ColData>,
        codes: Arc<Vec<u32>>,
    },
    Vals(Arc<Vec<V>>),
    Numbers(Arc<Numbers>),
    /// One value on that many rows.
    One(V, usize),
}

/// What the bits of [`Numbers`] are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NumbersOf {
    Num,
    Date,
    Cur,
}

/// Numbers of one kind, 8 bytes each: the bits of a double, or the units of a Currency.
#[derive(Debug, Clone)]
pub(super) struct Numbers {
    pub of: NumbersOf,
    pub bits: Vec<u64>,
}

impl Numbers {
    /// What stands for a blank among doubles: a NaN no computation gives.
    pub const BLANK: u64 = 0x7FF4_B1A2_0000_0001;
    /// The same among units: an amount no column holds.
    pub const BLANK_UNITS: u64 = i64::MIN as u64;

    pub fn blank(of: NumbersOf) -> u64 {
        match of {
            NumbersOf::Cur => Numbers::BLANK_UNITS,
            _ => Numbers::BLANK,
        }
    }

    /// The value of `bits`.
    pub fn value(of: NumbersOf, bits: u64) -> V {
        match of {
            _ if bits == Numbers::blank(of) => V::Blank,
            NumbersOf::Num => V::Num(f64::from_bits(bits)),
            NumbersOf::Date => V::Date(f64::from_bits(bits)),
            NumbersOf::Cur => V::Cur(bits as i64),
        }
    }
}

impl Held {
    fn len(&self) -> usize {
        match self {
            Held::Codes { codes, .. } | Held::Made { codes, .. } => codes.len(),
            Held::Vals(v) => v.len(),
            Held::Numbers(v) => v.bits.len(),
            Held::One(_, n) => *n,
        }
    }

    fn value(&self, row: usize) -> V {
        match self {
            Held::Codes { data, codes, .. } | Held::Made { data, codes } => {
                codes.get(row).map_or(V::Blank, |c| V::of_code(&data.values, *c))
            }
            Held::Vals(v) => v.get(row).cloned().unwrap_or(V::Blank),
            Held::Numbers(v) => v.bits.get(row).map_or(V::Blank, |b| Numbers::value(v.of, *b)),
            Held::One(v, _) => v.clone(),
        }
    }

    /// Bytes it holds; `None`: values one by one, whose texts are not counted here.
    fn bytes(&self) -> Option<usize> {
        match self {
            Held::Codes { codes, .. } | Held::Made { codes, .. } => Some(codes.len().saturating_mul(4)),
            Held::Numbers(v) => Some(v.bits.len().saturating_mul(8)),
            Held::One(..) => Some(0),
            Held::Vals(_) => None,
        }
    }

    fn subset(&self, picked: &[usize]) -> Held {
        match self {
            Held::Codes { col, data, codes } => Held::Codes {
                col: *col,
                data: Arc::clone(data),
                codes: Arc::new(picked.iter().filter_map(|i| codes.get(*i).copied()).collect()),
            },
            Held::Made { data, codes } => Held::Made {
                data: Arc::clone(data),
                codes: Arc::new(picked.iter().filter_map(|i| codes.get(*i).copied()).collect()),
            },
            Held::Vals(v) => Held::Vals(Arc::new(
                picked.iter().filter_map(|i| v.get(*i).cloned()).collect(),
            )),
            Held::Numbers(v) => Held::Numbers(Arc::new(Numbers {
                of: v.of,
                bits: picked.iter().filter_map(|i| v.bits.get(*i).copied()).collect(),
            })),
            Held::One(v, n) => Held::One(v.clone(), picked.iter().filter(|i| *i < n).count()),
        }
    }
}

/// The rows, shared: a clone is the same rows ([`Tuples::address`]).
#[derive(Debug, Clone, Default)]
pub(super) struct Tuples(Arc<Inner>);

#[derive(Debug, Default)]
pub(super) struct Inner {
    /// Its columns, each as long as the table, when it was made of them; at least one.
    cols: Vec<Held>,
    /// Its rows, built from `cols` when first read.
    rows: OnceLock<Vec<Vec<V>>>,
    /// The values of its codes are read from their file.
    read: OnceLock<()>,
}

impl Inner {
    /// Reads the values of its codes together before the first of them: those of a short table without the rest of
    /// their dictionary.
    fn ready(&self) {
        self.read.once(|| {
            for c in &self.cols {
                if let Held::Codes { data, codes, .. } = c {
                    data.values.ready_for(codes.iter().map(|c| *c as usize));
                }
            }
        });
    }
}

impl From<Vec<Vec<V>>> for Tuples {
    fn from(rows: Vec<Vec<V>>) -> Tuples {
        Tuples(Arc::new(Inner {
            cols: Vec::new(),
            rows: OnceLock::from(rows),
            read: OnceLock::new(),
        }))
    }
}

impl Deref for Tuples {
    type Target = Vec<Vec<V>>;

    fn deref(&self) -> &Vec<Vec<V>> {
        self.0.rows.once(|| {
            self.0.ready();
            (0..self.len())
                .map(|i| self.0.cols.iter().map(|c| c.value(i)).collect())
                .collect()
        })
    }
}

impl Tuples {
    /// The values of the codes `codes` of the model column `col`, whose data is `data`.
    pub(super) fn of_codes(col: ColId, data: Arc<ColData>, codes: Vec<u32>) -> Tuples {
        let codes = Arc::new(codes);
        Tuples::of_cols(vec![Held::Codes { col, data, codes }])
    }

    /// The table of the columns `cols`, all as long.
    pub(super) fn of_cols(cols: Vec<Held>) -> Tuples {
        Tuples(Arc::new(Inner {
            cols,
            rows: OnceLock::new(),
            read: OnceLock::new(),
        }))
    }

    /// (building no row, unlike the rows' own `len`)
    pub(super) fn len(&self) -> usize {
        match (self.0.cols.first(), self.0.rows.get()) {
            (Some(c), _) => c.len(),
            (None, rows) => rows.map_or(0, Vec::len),
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What tells these rows from others while they live.
    pub(super) fn address(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    pub(super) fn downgrade(&self) -> Weak<Inner> {
        Arc::downgrade(&self.0)
    }

    /// Row `i`, building no other.
    pub(super) fn row(&self, i: usize) -> Option<Vec<V>> {
        match self.0.rows.get() {
            Some(rows) => rows.get(i).cloned(),
            None => (i < self.len()).then(|| {
                self.0.ready();
                self.0.cols.iter().map(|c| c.value(i)).collect()
            }),
        }
    }

    /// The value of row `i` in column `at`, building no row.
    pub(super) fn cell(&self, i: usize, at: usize) -> Option<Cow<'_, V>> {
        match (self.0.rows.get(), self.0.cols.get(at)) {
            (Some(rows), _) => rows.get(i)?.get(at).map(Cow::Borrowed),
            (None, Some(Held::Vals(v))) => v.get(i).map(Cow::Borrowed),
            (None, Some(c)) => (i < c.len()).then(|| Cow::Owned(c.value(i))),
            (None, None) => None,
        }
    }

    /// Bytes of text row `i` holds, building no row.
    pub(super) fn text_bytes(&self, i: usize) -> usize {
        let of = super::mem::text_bytes;
        match self.0.rows.get() {
            Some(rows) => rows.get(i).map_or(0, |r| r.iter().map(of).sum()),
            None => self.0.cols.iter().map(|c| of(&c.value(i))).sum(),
        }
    }

    /// The codes of column `at` when it is held as those of the model column `c` (`TREATAS` reads
    /// a table's values as another column's).
    pub(super) fn codes_of(&self, at: usize, c: ColId) -> Option<&Arc<Vec<u32>>> {
        match self.0.cols.get(at) {
            Some(Held::Codes { col, codes, .. }) if *col == c => Some(codes),
            _ => None,
        }
    }

    /// The column whose codes column `at` is held as, and the codes.
    pub(super) fn held_codes(&self, at: usize) -> Option<(&Arc<ColData>, &Arc<Vec<u32>>)> {
        match self.0.cols.get(at) {
            Some(Held::Codes { data, codes, .. }) => Some((data, codes)),
            _ => None,
        }
    }

    /// Column `at`, when the rows are held by column.
    pub(super) fn held(&self, at: usize) -> Option<&Held> {
        match self.0.rows.get() {
            Some(_) if self.0.cols.is_empty() => None,
            _ => self.0.cols.get(at),
        }
    }

    /// Whether nothing read them as rows yet.
    pub(super) fn by_column(&self) -> bool {
        !self.0.cols.is_empty() && self.0.rows.get().is_none()
    }

    /// Bytes of its columns when some hold a number a row or less, made to be read by column; `None`: they are
    /// counted as the rows they may become.
    pub(super) fn column_bytes(&self) -> Option<usize> {
        let made = |c: &Held| matches!(c, Held::Made { .. } | Held::Numbers(_) | Held::One(..));
        if !self.by_column() || !self.0.cols.iter().any(made) {
            return None;
        }
        self.0
            .cols
            .iter()
            .map(Held::bytes)
            .try_fold(0usize, |n, b| Some(n.saturating_add(b?)))
    }

    /// These rows with the columns `added` at their end.
    pub(super) fn with_held(&self, added: Vec<Held>) -> Tuples {
        let mut cols = match self.0.cols.is_empty() {
            true => {
                let width = self.first().map_or(0, Vec::len);
                (0..width).map(|at| Held::Vals(self.vals(at))).collect()
            }
            false => self.0.cols.clone(),
        };
        cols.extend(added);
        Tuples::of_cols(cols)
    }

    /// The values of column `at`.
    pub(super) fn vals(&self, at: usize) -> Arc<Vec<V>> {
        match self.0.cols.get(at) {
            Some(Held::Vals(v)) => Arc::clone(v),
            _ => Arc::new(
                (0..self.len())
                    .looking()
                    .map(|i| self.cell(i, at).map_or(V::Blank, Cow::into_owned))
                    .collect(),
            ),
        }
    }

    /// The rows `picked`, in that order.
    pub(super) fn subset(&self, picked: &[usize]) -> Tuples {
        if self.0.cols.is_empty() {
            let rows: Vec<Vec<V>> = picked.iter().filter_map(|i| self.get(*i).cloned()).collect();
            return rows.into();
        }
        Tuples::of_cols(self.0.cols.iter().map(|c| c.subset(picked)).collect())
    }

    /// These rows with the columns `added` at their end, one value per row each.
    pub(super) fn with(&self, added: Vec<Vec<V>>) -> Tuples {
        if self.0.cols.is_empty() {
            let mut rows: Vec<Vec<V>> = self.to_vec();
            for col in added {
                for (r, v) in rows.iter_mut().zip(col) {
                    r.push(v);
                }
            }
            return rows.into();
        }
        let mut cols = self.0.cols.clone();
        cols.extend(added.into_iter().map(|v| Held::Vals(Arc::new(v))));
        Tuples::of_cols(cols)
    }

    /// The rows on their own, moved when nothing else holds them.
    pub(super) fn into_rows(self) -> Vec<Vec<V>> {
        let _ = self.deref();
        match Arc::try_unwrap(self.0) {
            Ok(inner) => inner.rows.into_inner().unwrap_or_default(),
            Err(shared) => shared.rows.get().cloned().unwrap_or_default(),
        }
    }
}
