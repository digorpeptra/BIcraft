//! The columns of the plan by blocks (`docs/dev/engine.md`, "Columns and exact sums"): values held once for each
//! different one
//! while they can be, else as arrays, with marks for the rows whose value is an error; functions of them,
//! the numbers of their groups and the places of their order.
//!
//! Role: evaluate dax-expression column

use bicraft_env::seams::Seam;
use std::borrow::Cow;
use std::cmp::Ordering;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher, Hash, Hasher};
use std::sync::{Arc, OnceLock};

use bicraft_locale::collation::TextOrder;
use bicraft_scan::pool::{self, Looking as _, Once as _};
use bicraft_vertipaq::TextPool;
use bicraft_vertipaq::system::TextStorage;

use super::super::super::store::{ColData, Key, Kinds, Values};
use super::super::tables::sort_cmp;
use super::super::{ColId, V, currency, order_vals, whole};
use crate::preview::seam;

/// A code for each row.
pub(super) type Codes = Arc<Vec<u32>>;

#[path = "preview_eval_batch_errors.rs"]
mod errors;

pub(super) use errors::{Errors, Listing, caught, either, joined as joined_errors, of_measure};
pub(in super::super) use errors::{Wrong, carried};

/// The arguments of a function in one row: values, or why there is none. A function that does not read one is not
/// given its error.
pub(super) struct Args<'a>(&'a [Result<Cow<'a, V>, Wrong>]);

impl<'a> Args<'a> {
    pub(super) fn of(all: &'a [Result<Cow<'a, V>, Wrong>]) -> Args<'a> {
        Args(all)
    }

    /// How many there are.
    pub(super) fn count(&self) -> usize {
        self.0.len()
    }

    /// Argument `i`; one that is not given is blank.
    pub(super) fn get(&self, i: usize) -> Result<&V, Wrong> {
        match self.0.get(i) {
            None => Ok(&V::Blank),
            Some(Ok(v)) => Ok(v),
            Some(Err(e)) => Err(Arc::clone(e)),
        }
    }
}

/// `f` of the values `args`.
pub(super) fn called(f: &super::func::Kernel, args: Vec<V>) -> Result<V, Wrong> {
    f(&Args(
        &args.into_iter().map(|v| Ok(Cow::Owned(v))).collect::<Vec<_>>(),
    ))
}

/// What a function gives of the values of one row, or why it gives none.
type Row<'f> = dyn Fn(&Args) -> Result<V, Wrong> + Sync + 'f;

/// Rows of a task.
pub(super) const TASK: Seam = seam("batch::cols::TASK", 1 << 15, 16);
/// Parts the keys of a grouping are dealt out to.
const PARTS: Seam = Seam::new("batch::cols::PARTS", 32);

/// The different values a column holds by code.
#[derive(Clone)]
pub(super) enum Dict {
    /// Those of a model column, and their values once decoded.
    Model(ColId, Arc<ColData>, Arc<OnceLock<Column>>),
    /// `true`: no two of them are one value to a grouping. With their number.
    Own(Arc<Column>, usize, bool),
}

impl Dict {
    pub(super) fn len(&self) -> usize {
        match self {
            Dict::Model(_, d, _) => d.values.len(),
            Dict::Own(_, n, _) => *n,
        }
    }

    /// Whether its values are texts, blanks apart.
    pub(super) fn of_texts(&self) -> bool {
        match self {
            Dict::Model(_, d, _) => d.values.texts(),
            Dict::Own(v, _, texts) => *texts || matches!(v.data, Data::Texts(_)),
        }
    }

    /// Every value, decoded once.
    pub(super) fn all(&self) -> &Column {
        match self {
            Dict::Own(v, ..) => v,
            Dict::Model(_, d, held) => held.once(|| {
                copied(&d.values).unwrap_or_else(|| {
                    built(d.values.len(), |i| {
                        Ok(V::of_code(&d.values, u32::try_from(i).unwrap_or(0)))
                    })
                })
            }),
        }
    }

    /// The bytes of the values decoded from a model column, their texts too; `None`: they are where the store has them.
    pub(super) fn decoded_bytes(&self) -> Option<usize> {
        let Dict::Model(_, _, held) = self else {
            return None;
        };
        let c = held.get()?;
        let texts = match &c.data {
            Data::Vals(v) => {
                // (some of them, for all)
                let step = (v.len() / 1024).max(1);
                let some = v.iter().step_by(step).map(|v| match v {
                    V::Text(t) => t.capacity(),
                    _ => 0,
                });
                some.fold(0usize, usize::saturating_add).saturating_mul(step)
            }
            _ => 0,
        };
        Some(c.bytes().saturating_add(texts))
    }

    /// Every value by code, the texts of a model column staying where they are.
    pub(super) fn by_code(&self) -> Column {
        match self {
            Dict::Model(_, d, held) if d.values.texts() && held.get().is_none() => {
                let all = pool::table(self.len(), |i| i as u32);
                Column::of(Data::Coded(self.clone(), Arc::new(all)))
            }
            _ => self.all().clone(),
        }
    }

    /// The values in the order of their codes.
    pub(super) fn values(&self) -> impl Iterator<Item = Cow<'_, V>> {
        let all = self.all();
        (0..self.len()).map(|i| all.get(i))
    }

    /// Some value that is not blank, without decoding the others.
    pub(super) fn some(&self) -> Option<V> {
        let codes = (0..self.len()).filter_map(|i| u32::try_from(i).ok());
        codes
            .map(|c| self.get(c))
            .find(|v| !v.is_blank())
            .map(Cow::into_owned)
    }

    /// The text of `code`, where it is when it can be; `None`: another value.
    pub(super) fn text(&self, code: u32) -> Option<Cow<'_, str>> {
        let place = match self {
            Dict::Own(v, ..) => return v.text(code as usize),
            Dict::Model(_, d, _) => d.values.text_in_place(code as usize),
        };
        match place {
            Some(t) => Some(Cow::Borrowed(t)),
            None => match self.get(code) {
                Cow::Borrowed(V::Text(t)) => Some(Cow::Borrowed(t)),
                Cow::Owned(V::Text(t)) => Some(Cow::Owned(t)),
                _ => None,
            },
        }
    }

    pub(super) fn get(&self, code: u32) -> Cow<'_, V> {
        match self {
            Dict::Own(v, ..) => v.get(code as usize),
            Dict::Model(_, d, held) => match held.get() {
                Some(v) => v.get(code as usize),
                None => Cow::Owned(V::of_code(&d.values, code)),
            },
        }
    }
}

/// The numbers or the dates of a model column, by code, copied from where they are held; `None`: other values, or a
/// whole number that a double does not hold.
fn copied(values: &Values) -> Option<Column> {
    let n = values.len();
    let kinds = values.kinds();
    if n < TASK.get() || kinds.none() {
        return None;
    }
    let mut blank = vec![false; n];
    for code in values.blank_codes() {
        if let Some(b) = blank.get_mut(code) {
            *b = true;
        }
    }
    let blank = Some(Arc::new(blank));
    let whole = std::sync::atomic::AtomicBool::new(true);
    let read = |ok: bool| {
        if !ok {
            whole.store(false, std::sync::atomic::Ordering::Relaxed);
        }
    };
    let data = if kinds.all(Kinds::CURRENCY) {
        let units = pool::filled(n, |from, out: &mut [i64]| read(values.numbers(from, out)));
        Data::Units(Arc::new(units), blank)
    } else if kinds.all(Kinds::INT) {
        let numbers = pool::filled(n, |from, out: &mut [f64]| {
            let mut some = [0i64; 256];
            for (k, out) in out.chunks_mut(some.len()).enumerate() {
                let some = some.get_mut(..out.len()).unwrap_or_default();
                some.fill(0);
                read(values.numbers(from.saturating_add(k.saturating_mul(256)), some));
                read(some.iter().all(|x| whole::is_small(*x)));
                for (o, x) in out.iter_mut().zip(some) {
                    *o = *x as f64;
                }
            }
        });
        Data::Nums(false, Arc::new(numbers), blank)
    } else if kinds.all(Kinds::REAL) || (!values.texts() && !kinds.any(Kinds::REAL)) {
        // (dates, where they are read as doubles: no other kind is)
        let all = pool::filled(n, |from, out: &mut [f64]| read(values.numbers(from, out)));
        Data::Nums(!kinds.all(Kinds::REAL), Arc::new(all), blank)
    } else {
        return None;
    };
    whole.into_inner().then(|| Column::of(data))
}

/// The values of a column.
#[derive(Clone)]
pub(super) enum Data {
    Const(V),
    Coded(Dict, Arc<Vec<u32>>),
    /// Decimal numbers, or dates (`true`); the rows that are blank.
    Nums(bool, Arc<Vec<f64>>, Option<Arc<Vec<bool>>>),
    /// Currency.
    Units(Arc<Vec<i64>>, Option<Arc<Vec<bool>>>),
    /// Whole numbers, some of which a double may not hold.
    Wholes(Arc<Vec<i64>>, Option<Arc<Vec<bool>>>),
    Flags(Arc<Vec<bool>>),
    Vals(Arc<Vec<V>>),
    /// A blank, then different texts, where they were made: those of a dictionary.
    Texts(Arc<TextPool>),
}

/// A column: a value for each row, and the errors of those that have none.
#[derive(Clone)]
pub(super) struct Column {
    pub(super) data: Data,
    pub(super) err: Option<Errors>,
}

/// `f(0..n)` in order, computed on the pool.
pub(super) fn collected<T: Send>(n: usize, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    if n <= TASK.get() {
        return (0..n).map(f).collect();
    }
    let part = |p: usize| -> Vec<T> {
        let from = p.saturating_mul(TASK.get());
        (from..from.saturating_add(TASK.get()).min(n)).map(&f).collect()
    };
    let parts = n.div_ceil(TASK.get());
    let parts = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
    let mut out = Vec::with_capacity(n);
    parts.into_iter().for_each(|p| out.extend(p));
    out
}

/// `of` at each of `rows`.
pub(super) fn gathered<T: Copy + Default + Send + Sync>(of: &[T], rows: &[u32]) -> Vec<T> {
    pool::table(rows.len(), |i| {
        let r = rows.get(i).copied().unwrap_or(u32::MAX);
        of.get(r as usize).copied().unwrap_or_default()
    })
}

/// What the rows of a task make: arrays while the values are of one kind.
pub(super) enum Made {
    Empty,
    Nums(bool, Vec<f64>, Vec<bool>, bool),
    Units(Vec<i64>, Vec<bool>, bool),
    Wholes(Vec<i64>, Vec<bool>, bool),
    Flags(Vec<bool>),
    Vals(Vec<V>),
}

/// The whole number a double is, when it is that very number: not a zero that has a sign.
pub(super) fn whole_as_is(x: f64) -> Option<i64> {
    whole::of_f64(x).filter(|n| *n != 0 || x.is_sign_positive())
}

impl Made {
    /// Decimal numbers as whole ones, when each is one.
    fn whole(self) -> Made {
        match self {
            Made::Nums(false, x, b, any) => match x.iter().map(|x| whole_as_is(*x)).collect() {
                Some(n) => Made::Wholes(n, b, any),
                None => Made::Nums(false, x, b, any),
            },
            other => other,
        }
    }

    fn into_vals(self, blanks: usize) -> Vec<V> {
        let or = |b: bool, v: V| if b { V::Blank } else { v };
        match self {
            Made::Empty => vec![V::Blank; blanks],
            Made::Nums(date, v, b, _) => {
                let of = |x: f64| if date { V::Date(x) } else { V::Num(x) };
                v.into_iter().zip(b).map(|(x, b)| or(b, of(x))).collect()
            }
            Made::Units(v, b, _) => v.into_iter().zip(b).map(|(x, b)| or(b, V::Cur(x))).collect(),
            Made::Wholes(v, b, _) => v.into_iter().zip(b).map(|(x, b)| or(b, V::whole(x))).collect(),
            Made::Flags(v) => v.into_iter().map(V::Bool).collect(),
            Made::Vals(v) => v,
        }
    }

    /// Adds the value `v` of the row `i` of the task; those before it are blank while there are none.
    pub(super) fn push(&mut self, i: usize, v: V) {
        match (&mut *self, v) {
            (Made::Nums(false, x, b, _), V::Num(n)) | (Made::Nums(true, x, b, _), V::Date(n)) => {
                x.push(n);
                b.push(false);
            }
            (Made::Nums(_, x, b, any), V::Blank) => {
                x.push(0.0);
                b.push(true);
                *any = true;
            }
            (Made::Units(x, b, _), V::Cur(n)) => {
                x.push(n);
                b.push(false);
            }
            (Made::Wholes(x, b, _), V::Whole(n)) => {
                x.push(n);
                b.push(false);
            }
            (Made::Wholes(x, b, _), V::Num(n)) if whole_as_is(n).is_some() => {
                x.push(n as i64);
                b.push(false);
            }
            (Made::Units(x, b, any) | Made::Wholes(x, b, any), V::Blank) => {
                x.push(0);
                b.push(true);
                *any = true;
            }
            (Made::Flags(x), V::Bool(v)) => x.push(v),
            (Made::Vals(x), v) => x.push(v),
            (Made::Empty, V::Blank) => {}
            (Made::Empty, V::Num(n)) => {
                let mut x = vec![0.0; i];
                x.push(n);
                let mut b = vec![true; i];
                b.push(false);
                *self = Made::Nums(false, x, b, i > 0);
            }
            (Made::Empty, V::Date(n)) => {
                let mut x = vec![0.0; i];
                x.push(n);
                let mut b = vec![true; i];
                b.push(false);
                *self = Made::Nums(true, x, b, i > 0);
            }
            (Made::Empty, V::Cur(n)) => {
                let mut x = vec![0; i];
                x.push(n);
                let mut b = vec![true; i];
                b.push(false);
                *self = Made::Units(x, b, i > 0);
            }
            (Made::Empty, V::Whole(n)) => {
                let mut x = vec![0; i];
                x.push(n);
                let mut b = vec![true; i];
                b.push(false);
                *self = Made::Wholes(x, b, i > 0);
            }
            (Made::Empty, V::Bool(v)) if i == 0 => *self = Made::Flags(vec![v]),
            (Made::Nums(false, ..), V::Whole(n)) => {
                *self = match std::mem::replace(self, Made::Empty).whole() {
                    Made::Wholes(mut x, mut b, any) => {
                        x.push(n);
                        b.push(false);
                        Made::Wholes(x, b, any)
                    }
                    other => {
                        let mut held = other.into_vals(i);
                        held.push(V::Whole(n));
                        Made::Vals(held)
                    }
                };
            }
            (_, v) => {
                let mut held = std::mem::replace(self, Made::Empty).into_vals(i);
                held.push(v);
                *self = Made::Vals(held);
            }
        }
    }
}

/// A column of the values `f` gives, computed on the pool.
pub(super) fn built(n: usize, f: impl Fn(usize) -> Result<V, Wrong> + Sync) -> Column {
    let task = |p: usize| {
        let from = p.saturating_mul(TASK.get());
        let to = from.saturating_add(TASK.get()).min(n);
        let mut made = Made::Empty;
        let (mut err, mut listing): (Vec<u32>, _) = (Vec::new(), Listing::from(from));
        for (i, row) in (from..to).enumerate() {
            let v = f(row).unwrap_or_else(|e| {
                err.resize(to.saturating_sub(from), 0);
                if let Some(m) = err.get_mut(i) {
                    *m = listing.number(&e);
                }
                V::Blank
            });
            made.push(i, v);
        }
        (made, (err, listing, to.saturating_sub(from)))
    };
    let parts = n.div_ceil(TASK.get());
    let parts = match parts {
        0 | 1 => (0..parts).map(task).collect(),
        _ => pool::map(parts, task).unwrap_or_else(|| (0..parts).map(task).collect()),
    };
    joined(n, parts)
}

/// The errors of the rows of a task, by their number in its list, and how many rows it has.
pub(super) type Failing = (Vec<u32>, Listing, usize);

/// The column the tasks' rows make together.
pub(super) fn joined(n: usize, parts: Vec<(Made, Failing)>) -> Column {
    let (mut parts, err): (Vec<_>, Vec<_>) = parts.into_iter().map(|(m, e)| ((m, e.2), e)).unzip();
    let err = errors::joined(n, err);
    // (the whole numbers of one task may all be small)
    if parts.iter().any(|(m, _)| matches!(m, Made::Wholes(..))) {
        parts = parts.into_iter().map(|(m, len)| (m.whole(), len)).collect();
    }
    let kind = |m: &Made| match m {
        Made::Empty => 0,
        Made::Nums(false, ..) => 1,
        Made::Nums(true, ..) => 2,
        Made::Units(..) => 3,
        Made::Flags(..) => 4,
        Made::Vals(..) => 5,
        Made::Wholes(..) => 6,
    };
    let kinds: Vec<u8> = parts.iter().map(|(m, _)| kind(m)).collect();
    let some = kinds.iter().copied().find(|k| *k != 0).unwrap_or(0);
    let one = kinds.iter().all(|k| *k == some || *k == 0 && some != 4);
    let data = match some {
        0 => Data::Const(V::Blank),
        1..=3 | 6 if one => {
            let (mut x, mut u, mut b, mut any) = (Vec::new(), Vec::new(), Vec::with_capacity(n), false);
            // (a list that doubles is copied again, and holds twice what it needs)
            match some {
                3 | 6 => u.reserve_exact(n),
                _ => x.reserve_exact(n),
            }
            for (m, len) in parts {
                pool::look();
                match m {
                    Made::Nums(_, v, k, a) => {
                        x.extend(v);
                        b.extend(k);
                        any |= a;
                    }
                    Made::Units(v, k, a) | Made::Wholes(v, k, a) => {
                        u.extend(v);
                        b.extend(k);
                        any |= a;
                    }
                    _ => {
                        let to = b.len().saturating_add(len);
                        match some {
                            3 | 6 => u.resize(to, 0),
                            _ => x.resize(to, 0.0),
                        }
                        b.resize(to, true);
                        any = true;
                    }
                }
            }
            let b = any.then(|| Arc::new(b));
            match some {
                3 => Data::Units(Arc::new(u), b),
                6 => Data::Wholes(Arc::new(u), b),
                _ => Data::Nums(some == 2, Arc::new(x), b),
            }
        }
        4 if one => {
            let mut all = Vec::with_capacity(n);
            for (m, _) in parts {
                pool::look();
                if let Made::Flags(v) = m {
                    all.extend(v);
                }
            }
            Data::Flags(Arc::new(all))
        }
        _ => {
            let mut all = Vec::with_capacity(n);
            for (m, len) in parts {
                pool::look();
                all.extend(m.into_vals(len));
            }
            Data::Vals(Arc::new(all))
        }
    };
    Column { data, err }
}

impl Column {
    /// Whether it is the column `other`, held at the same place, and no value of it an error.
    pub(super) fn is_same(&self, other: &Column) -> bool {
        fn alike<T>(a: &Option<Arc<T>>, b: &Option<Arc<T>>) -> bool {
            match (a, b) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
        }
        let held = match (&self.data, &other.data) {
            (Data::Coded(x, a), Data::Coded(y, b)) => {
                Arc::ptr_eq(a, b)
                    && match (x, y) {
                        (Dict::Model(x, ..), Dict::Model(y, ..)) => x == y,
                        (Dict::Own(x, ..), Dict::Own(y, ..)) => Arc::ptr_eq(x, y),
                        _ => false,
                    }
            }
            (Data::Nums(x, a, p), Data::Nums(y, b, q)) => x == y && Arc::ptr_eq(a, b) && alike(p, q),
            (Data::Units(a, p), Data::Units(b, q)) | (Data::Wholes(a, p), Data::Wholes(b, q)) => {
                Arc::ptr_eq(a, b) && alike(p, q)
            }
            (Data::Vals(a), Data::Vals(b)) => Arc::ptr_eq(a, b),
            _ => false,
        };
        held && self.err.is_none() && other.err.is_none()
    }

    pub(super) fn constant(v: V) -> Column {
        Column {
            data: Data::Const(v),
            err: None,
        }
    }

    pub(super) fn of(data: Data) -> Column {
        Column { data, err: None }
    }

    /// Why no row of `n` has a value.
    pub(super) fn failed(e: Wrong, n: usize) -> Column {
        Column {
            data: Data::Const(V::Blank),
            err: Some(Errors::everywhere(e, n)),
        }
    }

    /// Its values, blank where there is an error, and the errors.
    pub(super) fn split(self) -> (Column, Option<Errors>) {
        let err = self.err.and_then(Errors::some);
        (Column::of(self.data), err)
    }

    /// The value of row `i`; blank, or anything, where it has an error.
    pub(super) fn get(&self, i: usize) -> Cow<'_, V> {
        let blank = |b: &Option<Arc<Vec<bool>>>| b.as_ref().is_some_and(|b| b.get(i) == Some(&true));
        match &self.data {
            Data::Const(v) => Cow::Borrowed(v),
            Data::Coded(d, codes) => d.get(codes.get(i).copied().unwrap_or(0)),
            Data::Nums(date, v, b) => Cow::Owned(match v.get(i) {
                Some(x) if !blank(b) => {
                    if *date {
                        V::Date(*x)
                    } else {
                        V::Num(*x)
                    }
                }
                _ => V::Blank,
            }),
            Data::Units(v, b) => Cow::Owned(match v.get(i) {
                Some(n) if !blank(b) => V::Cur(*n),
                _ => V::Blank,
            }),
            Data::Wholes(v, b) => Cow::Owned(match v.get(i) {
                Some(n) if !blank(b) => V::whole(*n),
                _ => V::Blank,
            }),
            Data::Flags(v) => Cow::Owned(v.get(i).map_or(V::Blank, |b| V::Bool(*b))),
            Data::Vals(v) => v.get(i).map_or(Cow::Owned(V::Blank), Cow::Borrowed),
            Data::Texts(t) => Cow::Owned(match i.checked_sub(1).and_then(|i| t.get(i)) {
                Some(t) => V::Text(t.to_string()),
                None => V::Blank,
            }),
        }
    }

    /// The text of row `i`, where it is when it can be; `None`: another value.
    fn text(&self, i: usize) -> Option<Cow<'_, str>> {
        let place = match &self.data {
            Data::Texts(t) => t.get(i.checked_sub(1)?),
            Data::Coded(Dict::Model(_, d, _), codes) => d
                .values
                .text_in_place(codes.get(i).copied().unwrap_or(0) as usize),
            _ => None,
        };
        match place {
            Some(t) => Some(Cow::Borrowed(t)),
            None => match self.get(i) {
                Cow::Borrowed(V::Text(t)) => Some(Cow::Borrowed(t)),
                Cow::Owned(V::Text(t)) => Some(Cow::Owned(t)),
                _ => None,
            },
        }
    }

    /// The value of row `i`, or its error.
    pub(super) fn read(&self, i: usize) -> Result<Cow<'_, V>, Wrong> {
        match self.err.as_ref().and_then(|e| e.get(i)) {
            None => Ok(self.get(i)),
            Some(e) => Err(Arc::clone(e)),
        }
    }

    /// Whether some of its `n` values is a text.
    pub(super) fn holds_texts(&self, n: usize) -> bool {
        match &self.data {
            Data::Texts(_) => true,
            Data::Const(v) => matches!(v, V::Text(_)),
            Data::Coded(d, _) => d.of_texts() || d.values().any(|v| matches!(*v, V::Text(_))),
            Data::Vals(_) => (0..n).any(|i| matches!(*self.get(i), V::Text(_))),
            _ => false,
        }
    }

    /// Whether its values may be texts, told without reading them.
    pub(super) fn may_hold_texts(&self) -> bool {
        match &self.data {
            Data::Texts(_) | Data::Vals(_) | Data::Const(V::Text(_)) => true,
            Data::Coded(d, _) => d.of_texts(),
            _ => false,
        }
    }

    /// Whether some row has an error.
    pub(super) fn fails(&self) -> bool {
        self.err.as_ref().is_some_and(|e| e.of.iter().any(|k| *k != 0))
    }

    /// Bytes it holds besides texts.
    pub(super) fn bytes(&self) -> usize {
        let own = match &self.data {
            Data::Const(_) => 0,
            Data::Coded(_, c) => c.len().saturating_mul(4),
            Data::Nums(_, v, _) => v.len().saturating_mul(9),
            Data::Units(v, _) | Data::Wholes(v, _) => v.len().saturating_mul(9),
            Data::Flags(v) => v.len(),
            Data::Vals(v) => v.len().saturating_mul(size_of::<V>()),
            Data::Texts(t) => t.heap_bytes(),
        };
        own.saturating_add(self.err.as_ref().map_or(0, Errors::bytes))
    }

    /// Its values at `rows` of its own.
    pub(super) fn at(&self, rows: &[u32]) -> Column {
        let blanks = |b: &Option<Arc<Vec<bool>>>| b.as_ref().map(|b| Arc::new(gathered(b, rows)));
        let data = match &self.data {
            Data::Const(v) => Data::Const(v.clone()),
            Data::Coded(d, c) => Data::Coded(d.clone(), Arc::new(gathered(c, rows))),
            Data::Nums(date, v, b) => Data::Nums(*date, Arc::new(gathered(v, rows)), blanks(b)),
            Data::Units(v, b) => Data::Units(Arc::new(gathered(v, rows)), blanks(b)),
            Data::Wholes(v, b) => Data::Wholes(Arc::new(gathered(v, rows)), blanks(b)),
            Data::Flags(v) => Data::Flags(Arc::new(gathered(v, rows))),
            // (one text for all the cells, such as the names of `ALL(Product[Name])`, is held once: G1114)
            Data::Vals(v) if v.len() < rows.len() && v.iter().any(|v| matches!(v, V::Text(_))) => {
                let own = Column::of(self.data.clone());
                Data::Coded(Dict::Own(Arc::new(own), v.len(), false), Arc::new(rows.to_vec()))
            }
            Data::Vals(v) => Data::Vals(Arc::new(collected(rows.len(), |i| {
                let r = rows.get(i).and_then(|r| v.get(*r as usize));
                r.cloned().unwrap_or(V::Blank)
            }))),
            Data::Texts(t) => Data::Coded(
                Dict::Own(
                    Arc::new(Column::of(self.data.clone())),
                    t.len().saturating_add(1),
                    false,
                ),
                Arc::new(rows.to_vec()),
            ),
        };
        Column {
            data,
            err: self.err.as_ref().and_then(|e| e.at(rows)),
        }
    }

    /// The same as the value of the measure `name`, which its errors tell.
    pub(super) fn of_measure(self, name: &str) -> Column {
        Column {
            err: self.err.map(|e| e.each(|f| of_measure(f, name))),
            ..self
        }
    }

    /// The same where the errors `before` were met first.
    pub(super) fn after(self, before: Option<Errors>) -> Column {
        Column {
            data: self.data,
            err: either(before, self.err),
        }
    }
}

/// The codes the columns `args` share, or those of the different rows of values they have together when these
/// are few beside the `n` rows, constants aside; and the first row of each such code (`None`: the codes are those
/// of the values themselves). An error is one more thing that tells rows apart.
fn shared(args: &[&Column], n: usize) -> Option<(Codes, usize, Option<Vec<u32>>)> {
    let mut found: Vec<(&Arc<Vec<u32>>, usize)> = Vec::new();
    for a in args {
        match &a.data {
            Data::Const(_) => {}
            Data::Coded(d, codes) => {
                if !found.iter().any(|(c, _)| Arc::ptr_eq(c, codes)) {
                    found.push((codes, d.len()));
                }
            }
            _ => return None,
        }
        if let Some(e) = &a.err
            && !found.iter().any(|(c, _)| Arc::ptr_eq(c, &e.of))
        {
            found.push((&e.of, e.list.len().saturating_add(1)));
        }
    }
    let failing = args.iter().any(|a| a.err.is_some());
    match found.as_slice() {
        [] => None,
        [(codes, len)] if !failing => (*len <= n).then(|| (Arc::clone(codes), *len, None)),
        several => {
            let most = several.iter().fold(1usize, |k, (_, len)| k.saturating_mul(*len));
            if most > n {
                return None;
            }
            let parts: Vec<_> = several.iter().map(|(c, len)| (Arc::clone(c), *len)).collect();
            let g = combined(n, &parts);
            Some((Arc::new(g.of), g.first.len(), Some(g.first)))
        }
    }
}

/// The column `a` read by code instead of by row: by the codes of its values, or at the rows `first`.
fn by_code(a: &Column, first: Option<&[u32]>) -> Column {
    match (&a.data, first) {
        (Data::Coded(d, _), None) => d.all().clone(),
        (_, Some(first)) => a.at(first),
        (other, None) => Column::of(other.clone()),
    }
}

/// The column whose values by code are `made`.
fn from_codes(made: Column, codes: &Arc<Vec<u32>>, len: usize) -> Column {
    if let Data::Const(v) = &made.data
        && made.err.is_none()
    {
        return Column::constant(v.clone());
    }
    if let Some((few, of)) = once(&made, len) {
        let n = few_of(&few);
        let codes = Arc::new(gathered(&of, codes));
        return Column::of(Data::Coded(Dict::Own(Arc::new(few), n, false), codes));
    }
    let err = made.err.as_ref().and_then(|e| e.at(codes));
    // (nearly as many numbers as rows are read sooner by row)
    let numbers = matches!(made.data, Data::Nums(..) | Data::Units(..) | Data::Wholes(..));
    let data = match numbers && len.saturating_mul(4) > codes.len() {
        true => made.at(codes).data,
        false => Data::Coded(
            Dict::Own(Arc::new(Column::of(made.data)), len, false),
            Arc::clone(codes),
        ),
    };
    Column { data, err }
}

/// `f` of the columns `args` in each of `n` rows.
pub(super) fn computed(args: &[&Column], n: usize, f: &Row<'_>) -> Column {
    let one = |args: &[&Column], i: usize| -> Result<V, Wrong> {
        match args {
            [a] => f(&Args(&[a.read(i)])),
            [a, b] => f(&Args(&[a.read(i), b.read(i)])),
            [a, b, c] => f(&Args(&[a.read(i), b.read(i), c.read(i)])),
            _ => f(&Args(&args.iter().map(|a| a.read(i)).collect::<Vec<_>>())),
        }
    };
    if args
        .iter()
        .all(|a| matches!(a.data, Data::Const(_)) && a.err.is_none())
    {
        return match one(args, 0) {
            Ok(v) => Column::constant(v),
            Err(e) => Column::failed(e, n),
        };
    }
    // (of one truth there are two answers)
    if let [
        Column {
            data: Data::Flags(v),
            err: None,
        },
    ] = args
    {
        let of = |b: bool| f(&Args(&[Ok(Cow::Owned(V::Bool(b)))]));
        if let (Ok(V::Bool(no)), Ok(V::Bool(yes))) = (of(false), of(true)) {
            return Column::of(Data::Flags(Arc::new(pool::table(n, |i| match v.get(i) {
                Some(true) => yes,
                _ => no,
            }))));
        }
    }
    if let Some((codes, len, first)) = shared(args, n) {
        let read: Vec<Column> = args.iter().map(|a| by_code(a, first.as_deref())).collect();
        let read: Vec<&Column> = read.iter().collect();
        return from_codes(built(len, |i| one(&read, i)), &codes, len);
    }
    built(n, |i| one(args, i))
}

/// How many values a list of them has.
fn few_of(c: &Column) -> usize {
    match &c.data {
        Data::Vals(v) => v.len(),
        _ => 1,
    }
}

/// The values of `c` by code, and the codes of its rows (`None`: every row has the first).
fn coded(c: &Column) -> Option<(Dict, Option<&Arc<Vec<u32>>>)> {
    match &c.data {
        Data::Const(_) => Some((Dict::Own(Arc::new(Column::of(c.data.clone())), 1, false), None)),
        Data::Coded(d, codes) => Some((d.clone(), Some(codes))),
        _ => None,
    }
}

/// Texts of a sample that tell whether many are the same.
const SAMPLE: Seam = Seam::new("batch::cols::SAMPLE", 512);

/// The texts `made` of a dictionary each once, and the new code of each, when a sample says that few are
/// different: the first letter of a million names is one of a few.
fn once(made: &Column, len: usize) -> Option<(Column, Vec<u32>)> {
    let Data::Vals(v) = &made.data else {
        return None;
    };
    if len < SAMPLE.get() * 4 || made.err.is_some() {
        return None;
    }
    let text = |i: usize| match v.get(i) {
        Some(V::Text(t)) => Some(t.as_str()),
        _ => None,
    };
    let step = len.checked_div(SAMPLE.get())?.max(1);
    let sample: std::collections::HashSet<Option<&str>> =
        (0..SAMPLE.get()).map(|i| text(i.saturating_mul(step))).collect();
    if sample.len() > SAMPLE.get() / 4 || !v.iter().all(|v| matches!(v, V::Text(_) | V::Blank)) {
        return None;
    }
    let g = grouped::<_, DefaultHasher>(len, text);
    Some((made.at(&g.first), g.of))
}

/// Whether the condition `c` holds in each of the `n` rows (`Some(true)`) or in none: the side no row takes needs no
/// value. `None`: in some of them, or its errors tell. Looking goes on to the end only where a side is spared.
pub(super) fn one_sided(c: &Column, n: usize) -> Option<bool> {
    if c.err.is_some() {
        return None;
    }
    let first = super::super::truth(&c.get(0)).ok()?;
    let as_first = |i: usize| super::super::truth(&c.get(i)).is_ok_and(|t| t == first);
    let constant = matches!(c.data, Data::Const(_));
    (constant || (1..n).all(as_first)).then_some(first)
}

/// `a` where the condition `c` holds, else `b`; an error of the side not taken is dropped.
pub(super) fn chosen(c: &Column, a: &Column, b: &Column, n: usize) -> Column {
    let truth = |v: &V| super::super::truth(v).map_err(Wrong::from);
    if let (Data::Const(v), None) = (&c.data, &c.err) {
        return match truth(v) {
            Ok(true) => a.clone(),
            Ok(false) => b.clone(),
            Err(e) => Column::failed(e, n),
        };
    }
    let plain = [c, a, b].iter().all(|x| x.err.is_none());
    if let Some((codes, len, first)) = shared(&[c, a, b], n) {
        let read = |x: &Column| by_code(x, first.as_deref());
        let (c, a, b) = (read(c), read(a), read(b));
        let of = |i: usize| {
            let side = if truth(c.read(i)?.as_ref())? { &a } else { &b };
            side.read(i).map(Cow::into_owned)
        };
        return from_codes(built(len, of), &codes, len);
    }
    // (values held by code stay so: the result has the codes of both sides)
    if plain && let (Some((da, ca)), Some((db, cb))) = (coded(a), coded(b)) {
        let from = da.len();
        let len = from.saturating_add(db.len());
        let code = |of: Option<&Arc<Vec<u32>>>, i: usize| of.map_or(0, |c| c.get(i).copied().unwrap_or(0));
        if len.saturating_mul(4) <= n {
            let failed = std::sync::atomic::AtomicBool::new(false);
            let codes = pool::table(n, |i| match truth(&c.get(i)) {
                Ok(true) => code(ca, i),
                Ok(false) => u32::try_from(from).unwrap_or(0).saturating_add(code(cb, i)),
                Err(_) => {
                    failed.store(true, std::sync::atomic::Ordering::Relaxed);
                    0
                }
            });
            if !failed.into_inner() {
                let of = |i: usize| match i.checked_sub(from) {
                    None => da.get(u32::try_from(i).unwrap_or(0)),
                    Some(i) => db.get(u32::try_from(i).unwrap_or(0)),
                };
                let values = Arc::new(built(len, |i| Ok(of(i).into_owned())));
                return Column::of(Data::Coded(Dict::Own(values, len, false), Arc::new(codes)));
            }
        }
    }
    built(n, |i| {
        let side = if truth(c.read(i)?.as_ref())? { a } else { b };
        side.read(i).map(Cow::into_owned)
    })
}

/// A quick hash of whole numbers.
#[derive(Default)]
pub(super) struct Mixed(u64);

impl Hasher for Mixed {
    fn finish(&self) -> u64 {
        self.0
    }

    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }

    fn write_u64(&mut self, n: u64) {
        // (twice: the bits of a double end with zeros, and those of one product of them that a table places its keys by take few values)
        let once = |x: u64| {
            let x = x.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            x ^ (x >> 32)
        };
        self.0 = once(once(self.0 ^ n));
    }

    fn write_u32(&mut self, n: u32) {
        self.write_u64(u64::from(n));
    }
}

/// The groups of some rows.
pub(super) struct Groups {
    /// The group of each row; groups are numbered by the first row of each.
    pub(super) of: Vec<u32>,
    /// The first row of each group.
    pub(super) first: Vec<u32>,
}

/// The part of [`PARTS`] that takes the keys of a hash. By bits that the table of a part neither places its keys by nor tells
/// them by: the lower ones, the same in a whole part, left it one place in 32 once it held more than 2^17 keys, and each key
/// was looked for among those met before.
fn part_of(hash: u64) -> usize {
    (hash >> 48) as usize % PARTS.get()
}

/// Bytes that [`numbers`] takes meanwhile for the `n` rows of `c`: none where they are told by codes there are.
pub(super) fn numbering_bytes(c: &Column, n: usize) -> usize {
    match &c.data {
        Data::Coded(Dict::Own(v, len, false), _) => numbering_bytes(v, *len),
        Data::Const(_) | Data::Coded(..) | Data::Flags(_) => 0,
        Data::Nums(..) | Data::Wholes(..) | Data::Units(..) | Data::Vals(_) | Data::Texts(_) => {
            grouped_bytes(n, c.may_hold_texts())
        }
    }
}

/// Bytes that [`grouped`] takes meanwhile for `n` rows whose keys are values, `texts` among them: the keys dealt out, in lists that
/// double as they grow, and the tables they are met in.
pub(super) fn grouped_bytes(n: usize, texts: bool) -> usize {
    // (a key is read where it was dealt; a table has room for up to twice what it holds)
    const MET: usize = 2 * (size_of::<(usize, u32)>() + 1);
    const PLACES: usize = 24;
    let dealt = size_of::<(u32, Option<Key>)>() / 2 * 3;
    let text = if texts { 32 } else { 0 };
    n.saturating_mul(dealt + MET + PLACES + text)
}

/// The groups of `n` rows by the key each has.
pub(super) fn grouped<K, H>(n: usize, key: impl Fn(usize) -> K + Sync) -> Groups
where
    K: Hash + Eq + Send + Sync,
    H: Hasher + Default + Send + Sync,
{
    if n <= TASK.get() {
        let mut met: HashMap<K, u32, BuildHasherDefault<H>> = HashMap::default();
        let (mut of, mut first) = (Vec::with_capacity(n), Vec::new());
        for i in (0..n).looking() {
            let next = u32::try_from(first.len()).unwrap_or(u32::MAX);
            let g = *met.entry(key(i)).or_insert(next);
            if g == next {
                first.push(u32::try_from(i).unwrap_or(u32::MAX));
            }
            of.push(g);
        }
        return Groups { of, first };
    }
    let tasks = n.div_ceil(TASK.get());
    // the rows of each task dealt out by the hash of their key
    let deal = |t: usize| {
        let mut lists: Vec<Vec<(u32, K)>> = Vec::new();
        lists.resize_with(PARTS.get(), Vec::new);
        let from = t.saturating_mul(TASK.get());
        for i in from..from.saturating_add(TASK.get()).min(n) {
            let k = key(i);
            let mut h = H::default();
            k.hash(&mut h);
            let p = part_of(h.finish());
            if let (Some(l), Ok(i)) = (lists.get_mut(p), u32::try_from(i)) {
                l.push((i, k));
            }
        }
        lists
    };
    let dealt = pool::map(tasks, deal).unwrap_or_else(|| (0..tasks).map(deal).collect());
    // each part's groups, by the first row of each, and the group of each of its rows in turn
    let part = |p: usize| {
        let mut met: HashMap<&K, u32, BuildHasherDefault<H>> = HashMap::default();
        let mut first: Vec<u32> = Vec::new();
        let of: Vec<Vec<u32>> = dealt
            .iter()
            .map(|lists| {
                let rows = lists.get(p).map_or(&[][..], Vec::as_slice);
                // (a table of its keys grows with the rows: they cost more than those of a scan)
                pool::read(rows.len().saturating_mul(16));
                let mut of = Vec::with_capacity(rows.len());
                for (i, k) in rows {
                    of.push(match met.entry(k) {
                        Entry::Occupied(e) => *e.get(),
                        Entry::Vacant(e) => {
                            let g = u32::try_from(first.len()).unwrap_or(u32::MAX);
                            first.push(*i);
                            *e.insert(g)
                        }
                    });
                }
                of
            })
            .collect();
        (first, of)
    };
    let parts = pool::map(PARTS.get(), part).unwrap_or_else(|| (0..PARTS.get()).map(part).collect());
    // the groups of every part in the order of their first rows
    let mut order: Vec<(u32, u32, u32)> = Vec::new();
    for (p, (first, _)) in parts.iter().enumerate() {
        for (g, row) in first.iter().enumerate().looking() {
            order.push((*row, p as u32, u32::try_from(g).unwrap_or(u32::MAX)));
        }
    }
    pool::sort(&mut order);
    let mut place: Vec<Vec<u32>> = parts.iter().map(|(f, _)| vec![0; f.len()]).collect();
    for (at, (_, p, g)) in order.iter().enumerate().looking() {
        if let Some(slot) = place.get_mut(*p as usize).and_then(|x| x.get_mut(*g as usize)) {
            *slot = u32::try_from(at).unwrap_or(u32::MAX);
        }
    }
    let mut of = vec![0u32; n];
    pool::each(of.chunks_mut(TASK.get()).collect(), |t, out: &mut [u32]| {
        let from = t.saturating_mul(TASK.get());
        for (p, ((_, groups), place)) in parts.iter().zip(&place).enumerate() {
            let rows = dealt.get(t).and_then(|l| l.get(p));
            let groups = groups.get(t);
            let (Some(rows), Some(groups)) = (rows, groups) else {
                continue;
            };
            for ((i, _), g) in rows.iter().zip(groups) {
                if let Some(o) = out.get_mut((*i as usize).saturating_sub(from)) {
                    *o = place.get(*g as usize).copied().unwrap_or(0);
                }
            }
        }
    });
    Groups {
        of,
        first: order.into_iter().map(|(row, ..)| row).collect(),
    }
}

/// The first row of each group of `n` rows by the key each has, in order, or in any where they are only counted: what
/// [`grouped`] tells without the group of each row, for a fourth of its memory. The rows are read `passes` times, each for its share of the keys.
pub(super) fn first_rows<K>(
    n: usize,
    passes: usize,
    counted: bool,
    key: impl Fn(usize) -> K + Sync,
) -> Vec<u32>
where
    K: Hash + Eq + Copy + Send + Sync,
{
    let hash: BuildHasherDefault<Mixed> = BuildHasherDefault::default();
    // (the place of a row in its task is told in 16 bits)
    let (task, parts) = (TASK.get().clamp(1, 1 << 16), PARTS.get().max(1));
    if n <= task {
        let mut met = HashSet::with_hasher(hash);
        let rows = (0..n).looking().filter(|i| met.insert(key(*i)));
        return rows.map(|i| u32::try_from(i).unwrap_or(u32::MAX)).collect();
    }
    let tasks = n.div_ceil(task);
    let passes = passes.clamp(1, parts);
    let mut out: Vec<u32> = Vec::new();
    for pass in 0..passes {
        let share = |k: usize| k.saturating_mul(parts) / passes;
        let (low, high) = (share(pass), share(pass.saturating_add(1)));
        let count = high.saturating_sub(low);
        // the keys of each task that are of this pass, dealt out by their hash, each with the place of its row in the task
        let deal = |t: usize| {
            let room = task / parts + task / parts / 8;
            let mut lists: Vec<(Vec<u16>, Vec<K>)> = Vec::new();
            lists.resize_with(count, || (Vec::with_capacity(room), Vec::with_capacity(room)));
            let from = t.saturating_mul(task);
            for (at, i) in (0u16..=u16::MAX).zip(from..from.saturating_add(task).min(n)) {
                let k = key(i);
                let part = part_of(hash.hash_one(k)).checked_sub(low);
                if let Some((places, keys)) = part.and_then(|p| lists.get_mut(p)) {
                    places.push(at);
                    keys.push(k);
                }
            }
            lists
        };
        let dealt = pool::map(tasks, deal).unwrap_or_else(|| (0..tasks).map(deal).collect());
        let part = |p: usize| {
            let mut met: HashSet<K, BuildHasherDefault<Mixed>> = HashSet::default();
            let mut first: Vec<u32> = Vec::new();
            for (t, lists) in dealt.iter().enumerate() {
                let Some((places, keys)) = lists.get(p) else {
                    continue;
                };
                pool::read(keys.len().saturating_mul(16));
                let from = t.saturating_mul(task);
                for (at, k) in places.iter().zip(keys) {
                    if met.insert(*k) {
                        first.push(u32::try_from(from.saturating_add(usize::from(*at))).unwrap_or(u32::MAX));
                    }
                }
            }
            first
        };
        for first in pool::map(count, part).unwrap_or_else(|| (0..count).map(part).collect()) {
            out.extend(first);
        }
    }
    if !counted {
        pool::sort(&mut out);
    }
    out
}

/// Bytes that [`first_rows`] takes for each row and pass, then for each row whose key is its own.
pub(super) const FIRST_ROWS: (usize, usize) = (15, 8);

/// The text of a row, compared where it is; its hash stands for it in a table.
#[derive(Clone, Copy)]
struct TextAt<'c> {
    of: (&'c Column, &'c TextStorage),
    row: usize,
    hash: u64,
}

impl<'c> TextAt<'c> {
    /// `None`: neither its bytes nor its letters tell which texts it is one with.
    fn new(c: &'c Column, row: usize, keys: &'c TextStorage) -> Option<TextAt<'c>> {
        let hash: BuildHasherDefault<Mixed> = BuildHasherDefault::default();
        let hash = match (keys.by_bytes(), c.text(row)) {
            (Some(_), _) => hash.hash_one(Spelled::of(c, row, keys)),
            (None, Some(text)) => keys.letters_hash(&text)?,
            (None, None) => u64::MAX,
        };
        Some(TextAt {
            of: (c, keys),
            row,
            hash,
        })
    }
}

impl PartialEq for TextAt<'_> {
    fn eq(&self, other: &TextAt<'_>) -> bool {
        if self.hash != other.hash {
            return false;
        }
        let ((a, keys), (b, _)) = (self.of, other.of);
        match (a.text(self.row), b.text(other.row)) {
            (Some(a), Some(b)) => keys.equivalent(&a, &b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
}

impl Eq for TextAt<'_> {}

impl Hash for TextAt<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        state.write_u64(self.hash);
    }
}

/// The first row of each of the numbers `codes`, all below `card`, in order, or in any where they are only counted.
pub(super) fn first_codes(codes: &[u32], card: usize, counted: bool) -> Vec<u32> {
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
    let task = TASK.get().max(1);
    // (numbers that rise from row to row: each row's is its own)
    let rising = |t: usize| {
        let from = t.saturating_mul(task).saturating_sub(1);
        let to = t.saturating_add(1).saturating_mul(task).min(codes.len());
        codes.get(from..to).unwrap_or(&[]).is_sorted_by(|a, b| a < b)
    };
    if rising(0)
        && pool::map(codes.len().div_ceil(task), rising).is_some_and(|all| all.into_iter().all(|one| one))
    {
        return pool::table(codes.len(), |i| u32::try_from(i).unwrap_or(u32::MAX));
    }
    let mut first: Vec<AtomicU32> = Vec::new();
    first.resize_with(card, || AtomicU32::new(u32::MAX));
    let one = |t: usize| {
        let from = t.saturating_mul(task);
        for (i, k) in (from..).zip(codes.get(from..).unwrap_or(&[]).iter().take(task)) {
            let i = u32::try_from(i).unwrap_or(u32::MAX);
            // (read first: most are met already, and a write takes the line from the other threads)
            if let Some(f) = first.get(*k as usize)
                && f.load(Relaxed) > i
            {
                f.fetch_min(i, Relaxed);
            }
        }
    };
    let tasks = codes.len().div_ceil(task);
    if pool::map(tasks, one).is_none() {
        (0..tasks).for_each(one);
    }
    let rows = first.into_iter().map(AtomicU32::into_inner);
    let mut rows: Vec<u32> = rows.filter(|r| *r != u32::MAX).collect();
    if !counted {
        pool::sort(&mut rows);
    }
    rows
}

/// Numbers for the `n` texts of `few` and the `m` ones of `many`, far more, the same for those that are one: a number that no text
/// of `few` has is that of all the others. `None`: other values, or a text that the key of its language alone tells apart.
pub(super) fn numbered_among(
    (few, n): (&Column, usize),
    (many, m): (&Column, usize),
    keys: &TextStorage,
) -> Option<(Vec<u32>, Vec<u32>)> {
    if !only_texts(few, n) || !only_texts(many, m) {
        return None;
    }
    let groups = grouped_by_letters(n, keys, |i| (few, i))?;
    // (the first row of each group, by its hash: several have one seldom)
    let mut met: HashMap<u64, Vec<(u32, TextAt<'_>)>, BuildHasherDefault<Mixed>> = HashMap::default();
    for (group, row) in (0u32..).zip(&groups.first) {
        let text = TextAt::new(few, *row as usize, keys)?;
        met.entry(text.hash).or_default().push((group, text));
    }
    let other = u32::try_from(groups.first.len()).ok()?;
    let untold = std::sync::atomic::AtomicBool::new(false);
    let found = pool::table(m, |i| match TextAt::new(many, i, keys) {
        Some(t) => {
            let alike = met.get(&t.hash).map_or(&[][..], Vec::as_slice);
            alike
                .iter()
                .find(|(_, of)| *of == t)
                .map_or(other, |(group, _)| *group)
        }
        None => {
            untold.store(true, std::sync::atomic::Ordering::Relaxed);
            other
        }
    });
    (!untold.into_inner()).then_some((groups.of, found))
}

/// Whether the `n` rows of `c` are texts that an expression made, or blanks.
pub(super) fn made_texts(c: &Column, n: usize) -> bool {
    matches!(c.data, Data::Vals(_) | Data::Texts(_)) && only_texts(c, n)
}

/// The groups of `n` texts by what the letters of each tell ([`TextAt`]), `of` giving the column and the row of each. `None`: the key
/// of its language alone tells one of them.
fn grouped_by_letters<'c>(
    n: usize,
    keys: &'c TextStorage,
    of: impl Fn(usize) -> (&'c Column, usize) + Sync,
) -> Option<Groups> {
    let untold = std::sync::atomic::AtomicBool::new(false);
    let groups = grouped::<_, Mixed>(n, |i| {
        // (past the first one that is not told, nothing is read of the others any more)
        if untold.load(std::sync::atomic::Ordering::Relaxed) {
            return None;
        }
        let (c, row) = of(i);
        let told = TextAt::new(c, row, keys);
        if told.is_none() {
            untold.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        told
    });
    (!untold.into_inner()).then_some(groups)
}

/// The first row of each different value of `c`, a column of numbers, among `n` rows ([`first_rows`]); `None`: another column.
pub(super) fn first_numbers(c: &Column, n: usize, passes: usize, counted: bool) -> Option<Vec<u32>> {
    let blank = |b: &Option<Arc<Vec<bool>>>, i: usize| b.as_ref().is_some_and(|b| b.get(i) == Some(&true));
    match &c.data {
        Data::Nums(_, v, b) => Some(first_rows(n, passes, counted, |i| match v.get(i) {
            Some(x) if !blank(b, i) => (*x + 0.0).to_bits(),
            _ => u64::MAX,
        })),
        Data::Wholes(v, b) => Some(first_rows(n, passes, counted, |i| match v.get(i) {
            Some(x) if !blank(b, i) => (*x as u64, 1u32),
            _ => (0, 0),
        })),
        _ => None,
    }
}

/// A number for each row, the same for the rows whose values are one to a grouping, and one more than the
/// largest; `None`: every row has the same value.
pub(super) fn numbers(c: &Column, n: usize, keys: &TextStorage) -> Option<(Arc<Vec<u32>>, usize)> {
    if keys.by_bytes().is_none()
        && made_texts(c, n)
        && !matches!(&c.data, Data::Texts(t) if keys.tells_apart(t))
        && let Some(g) = grouped_by_letters(n, keys, |i| (c, i))
    {
        return Some((Arc::new(g.of), g.first.len()));
    }
    match &c.data {
        Data::Const(_) => None,
        Data::Coded(Dict::Own(_, len, true), codes) => Some((Arc::clone(codes), *len)),
        Data::Coded(Dict::Model(_, d, _), codes) => {
            let blanks = d.values.blank_codes();
            // (the file's blank has a code of its own)
            if blanks.iter().all(|b| *b == 0) {
                return Some((Arc::clone(codes), d.values.len()));
            }
            let mut to: Vec<u32> = (0..d.values.len()).map(|i| i as u32).collect();
            for b in blanks {
                if let Some(slot) = to.get_mut(b) {
                    *slot = 0;
                }
            }
            Some((Arc::new(gathered(&to, codes)), d.values.len()))
        }
        Data::Coded(Dict::Own(v, len, false), codes) => {
            let (of, card) = numbers(v, *len, keys)?;
            Some((Arc::new(gathered(&of, codes)), card))
        }
        Data::Flags(v) => {
            let of = |i: usize| u32::from(v.get(i) == Some(&true));
            Some((Arc::new(pool::table(n, of)), 2))
        }
        Data::Nums(_, v, b) => {
            let of = |i: usize| match (v.get(i), b.as_ref().and_then(|b| b.get(i))) {
                (_, Some(true)) | (None, _) => u64::MAX,
                (Some(x), _) => (*x + 0.0).to_bits(),
            };
            let g = grouped::<_, Mixed>(n, of);
            Some((Arc::new(g.of), g.first.len()))
        }
        Data::Wholes(v, b) => {
            let of = |i: usize| match (v.get(i), b.as_ref().and_then(|b| b.get(i))) {
                (_, Some(true)) | (None, _) => (0, 0u32),
                (Some(x), _) => (*x as u64, 1),
            };
            let g = grouped::<_, Mixed>(n, of);
            Some((Arc::new(g.of), g.first.len()))
        }
        Data::Texts(t) if keys.tells_apart(t) => {
            Some((Arc::new(pool::table(n, |i| i as u32)), t.len().saturating_add(1)))
        }
        Data::Vals(_) | Data::Texts(_) if keys.by_bytes().is_some() && only_texts(c, n) => {
            let g = grouped::<_, Mixed>(n, |i| Spelled::of(c, i, keys));
            Some((Arc::new(g.of), g.first.len()))
        }
        Data::Units(..) | Data::Vals(_) | Data::Texts(_) => {
            let g = grouped::<_, DefaultHasher>(n, |i| c.get(i).stored_key(keys));
            Some((Arc::new(g.of), g.first.len()))
        }
    }
}

/// Bytes that [`combined`] takes for the same arguments while it runs, but for a few rows: the rows dealt out by their key
/// (24 a row with the lists' slack), the group of each in its list and in the end, then what orders the groups and numbers them.
pub(super) fn combined_bytes(n: usize, parts: &[(Arc<Vec<u32>>, usize)]) -> usize {
    let card = parts.iter().try_fold(1usize, |all, (_, known)| match known {
        0 => None,
        k => all.checked_mul(*k),
    });
    let groups = card.map_or(n, |c| c.min(n));
    let each = match card {
        Some(c) if c <= room_for(n) => c.saturating_mul(4).saturating_add(n.saturating_mul(4)),
        _ => n.saturating_mul(32),
    };
    each.saturating_add(groups.saturating_mul(36))
}

/// Most numbers there may be for a table of them all beside `n` rows.
fn room_for(n: usize) -> usize {
    n.saturating_mul(8).max(1 << 12)
}

/// The groups of `n` rows by several numbers each, with one more than the largest of each (0: not known).
pub(super) fn combined(n: usize, parts: &[(Arc<Vec<u32>>, usize)]) -> Groups {
    let least = |v: &Arc<Vec<u32>>| {
        let task = |t: usize| {
            let from = t.saturating_mul(TASK.get());
            let part = v
                .get(from..from.saturating_add(TASK.get()).min(v.len()))
                .unwrap_or(&[]);
            part.iter().copied().max().unwrap_or(0)
        };
        let tasks = v.len().div_ceil(TASK.get());
        let most = pool::map(tasks, task).unwrap_or_else(|| (0..tasks).map(task).collect());
        most.into_iter().max().unwrap_or(0) as usize
    };
    // (the numbers of several as the digits of one, while 64 bits hold them)
    let mut digits: Vec<(Arc<Vec<u32>>, u64)> = Vec::new();
    let mut card = 1u64;
    for (v, known) in parts {
        let own = match known {
            0 => least(v).saturating_add(1),
            k => *k,
        };
        let own = u64::try_from(own).unwrap_or(u64::MAX).max(1);
        card = match card.checked_mul(own) {
            Some(c) => c,
            None => {
                let g = numbered_by(n, &digits, u64::MAX);
                let made = u64::try_from(g.first.len()).unwrap_or(u64::MAX).max(1);
                digits = vec![(Arc::new(g.of), made)];
                made.saturating_mul(own)
            }
        };
        digits.push((Arc::clone(v), own));
    }
    numbered_by(n, &digits, card)
}

/// The groups of `n` rows by the number whose digits are `parts`, below `card`.
fn numbered_by(n: usize, parts: &[(Arc<Vec<u32>>, u64)], card: u64) -> Groups {
    let digit = |v: &Arc<Vec<u32>>, i: usize| u64::from(v.get(i).copied().unwrap_or(0));
    let key = |i: usize| match parts {
        [] => 0,
        [(a, _)] => digit(a, i),
        [(a, _), (b, cb)] => digit(a, i).wrapping_mul(*cb).wrapping_add(digit(b, i)),
        all => all
            .iter()
            .fold(0u64, |k, (v, c)| k.wrapping_mul(*c).wrapping_add(digit(v, i))),
    };
    // (numbers that rise from row to row: each is a group of its own, as a column of a value a row has them)
    let rising = |t: usize| {
        let from = t.saturating_mul(TASK.get());
        let to = from.saturating_add(TASK.get()).min(n);
        (from.max(1)..to).all(|i| key(i.saturating_sub(1)) < key(i))
    };
    if n > 1
        && rising(0)
        && pool::map(n.div_ceil(TASK.get()), rising).is_some_and(|all| all.into_iter().all(|one| one))
    {
        let each = || pool::table(n, |i| u32::try_from(i).unwrap_or(u32::MAX));
        return Groups {
            of: each(),
            first: each(),
        };
    }
    let room = u64::try_from(room_for(n)).unwrap_or(u64::MAX);
    match usize::try_from(card) {
        Ok(size) if card <= room => counted_out(n, size, key),
        _ if n > TASK.get() => match bicraft_scan::told_apart(n, key) {
            Some((of, first)) => Groups { of, first },
            None => grouped::<_, Mixed>(n, key),
        },
        _ => grouped::<_, Mixed>(n, key),
    }
}

/// Keys for which each task has a table of its own.
const OWN_TABLE: Seam = Seam::new("batch::cols::OWN_TABLE", 1 << 16);

/// [`grouped`] by numbers below `card`, few enough for a table of them all.
fn counted_out(n: usize, card: usize, key: impl Fn(usize) -> u64 + Sync) -> Groups {
    let met = |from: usize, to: usize| {
        // (some of these tables are longer than the rows are many)
        let mut first = pool::table(card, |_| u32::MAX);
        for i in (from..to).looking() {
            if let Some(f) = first.get_mut(key(i) as usize)
                && *f == u32::MAX
            {
                *f = u32::try_from(i).unwrap_or(u32::MAX);
            }
        }
        first
    };
    let tasks = match card <= OWN_TABLE.get() {
        true => n.div_ceil(TASK.get()).clamp(1, 16),
        false => 1,
    };
    let each = n.div_ceil(tasks).max(1);
    let task = |t: usize| {
        let from = t.saturating_mul(each).min(n);
        met(from, from.saturating_add(each).min(n))
    };
    let mut parts = pool::map(tasks, task)
        .unwrap_or_else(|| (0..tasks).map(task).collect())
        .into_iter();
    let mut first = parts.next().unwrap_or_default();
    for p in parts {
        for (a, b) in first.iter_mut().zip(p) {
            *a = (*a).min(b);
        }
    }
    let mut order: Vec<(u32, u32)> = first
        .iter()
        .enumerate()
        .looking()
        .filter(|(_, f)| **f != u32::MAX)
        .filter_map(|(k, f)| Some((*f, u32::try_from(k).ok()?)))
        .collect();
    pool::sort(&mut order);
    for (g, (_, k)) in order.iter().enumerate().looking() {
        if let Some(slot) = first.get_mut(*k as usize) {
            *slot = u32::try_from(g).unwrap_or(u32::MAX);
        }
    }
    let of = pool::table(n, |i| first.get(key(i) as usize).copied().unwrap_or(0));
    Groups {
        of,
        first: order.into_iter().map(|(f, _)| f).collect(),
    }
}

/// Where a blank goes among the others in an order from the least.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BlankAt {
    /// Before every value.
    First,
    /// Before zero, after the negative numbers; before every text.
    Zero,
    /// As a comparison has it: zero, the empty text or FALSE.
    Same,
}

/// Whether `v` are whole numbers that a double tells from their neighbours, and from half of them.
pub(super) fn all_whole(v: &[f64]) -> bool {
    const FAR: f64 = (1u64 << 51) as f64;
    v.iter()
        .fold(true, |all, x| all & (x.trunc() == *x) & (x.abs() < FAR))
}

/// A whole number for each row that grows as the values do and is the same for those that tie.
pub(super) fn places(c: &Column, n: usize, lang: TextOrder, blank: BlankAt) -> Vec<u64> {
    // (as doubles are ordered; a negative zero, made one with zero, leaves its place to the blank)
    let number = |x: f64| -> u64 {
        let bits = (x + 0.0).to_bits();
        if bits >> 63 == 1 { !bits } else { bits | 1 << 63 }
    };
    let before_zero = number(0.0).saturating_sub(1);
    let exact = |x: f64| x.is_finite() && !whole::is_past(x);
    let of_blank = match blank {
        BlankAt::First => 0,
        BlankAt::Zero => before_zero,
        BlankAt::Same => number(0.0),
    };
    match &c.data {
        Data::Const(_) => vec![0; n],
        Data::Flags(v) => pool::table(n, |i| u64::from(v.get(i) == Some(&true))),
        Data::Nums(_, v, b) => {
            let told = pool::map(n.div_ceil(TASK.get()), |t| {
                let from = t.saturating_mul(TASK.get());
                let part = v.get(from..from.saturating_add(TASK.get()).min(n)).unwrap_or(&[]);
                (part.iter().all(|x| exact(*x)), all_whole(part))
            });
            // (whole numbers are near one another as such, which puts them in order for less)
            if told.as_ref().is_some_and(|t| t.iter().all(|(_, whole)| *whole)) {
                let of_blank = match blank {
                    BlankAt::First => 0,
                    BlankAt::Zero => (1 << 63) - 1,
                    BlankAt::Same => 1 << 63,
                };
                return pool::table(n, |i| match (v.get(i), b.as_ref().and_then(|b| b.get(i))) {
                    (_, Some(true)) | (None, _) => of_blank,
                    (Some(x), _) => (1u64 << 63).wrapping_add_signed((*x as i64).wrapping_mul(2)),
                });
            }
            if told.is_some_and(|t| t.iter().all(|(fine, _)| *fine)) {
                return pool::table(n, |i| match (v.get(i), b.as_ref().and_then(|b| b.get(i))) {
                    (_, Some(true)) | (None, _) => of_blank,
                    (Some(x), _) => number(*x),
                });
            }
            ranked(c, n, lang, blank)
        }
        // (the two least whole numbers, or amounts, would tie with their neighbours)
        Data::Units(v, _) | Data::Wholes(v, _) if v.iter().any(|n| *n <= i64::MIN + 1) => {
            ranked(c, n, lang, blank)
        }
        Data::Units(v, b) | Data::Wholes(v, b) => pool::table(n, |i| {
            let of = |n: i64| ((n as u64) ^ 1 << 63).max(1);
            match (v.get(i), b.as_ref().and_then(|b| b.get(i))) {
                (_, Some(true)) | (None, _) if blank == BlankAt::First => 0,
                (_, Some(true)) | (None, _) if blank == BlankAt::Same => of(0),
                (_, Some(true)) | (None, _) => (1 << 63) - 1,
                // (one unit below zero would tie with the blank)
                (Some(n), _) if *n < 0 => of(n.saturating_sub(1)),
                (Some(n), _) => of(*n),
            }
        }),
        Data::Coded(d, codes) => {
            let by = places(d.all(), d.len(), lang, blank);
            gathered(&by, codes)
        }
        Data::Vals(_) | Data::Texts(_) => ranked(c, n, lang, blank),
    }
}

/// [`places`] by sorting the values.
fn ranked(c: &Column, n: usize, lang: TextOrder, blank: BlankAt) -> Vec<u64> {
    let zero = |a: &V, b: &V| match (a.is_blank(), b.is_blank()) {
        (true, true) => Ordering::Equal,
        (false, false) => sort_cmp(lang, a, b),
        (first, _) => {
            let other = if first { b } else { a };
            let before = match other {
                // (NaN goes before every number)
                V::Num(x) | V::Date(x) => *x >= 0.0,
                V::Cur(n) | V::Whole(n) => *n >= 0,
                V::Large(n) => **n >= 0,
                _ => true,
            };
            if before == first {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        }
    };
    // (equal to a zero and to an empty text, a blank leaves no order to values of two types, and a sort may then panic: what is
    // before a blank comes first, by type, then what equals it, then the rest)
    let same = |a: &V, b: &V| {
        let side = |v: &V| order_vals(lang, v, &V::Blank).unwrap_or(Ordering::Equal);
        match (side(a), side(b)) {
            (Ordering::Equal, Ordering::Equal) => Ordering::Equal,
            (x, y) => x.cmp(&y).then_with(|| sort_cmp(lang, a, b)),
        }
    };
    let cmp = |a: &V, b: &V| match blank {
        BlankAt::First => sort_cmp(lang, a, b),
        BlankAt::Zero => zero(a, b),
        BlankAt::Same => same(a, b),
    };
    let mut rows: Vec<u32> = (0..n).filter_map(|i| u32::try_from(i).ok()).collect();
    let at = |r: u32| c.get(r as usize);
    let looks = pool::Looks::default();
    if (0..n)
        .looking()
        .all(|i| matches!(*c.get(i), V::Text(_) | V::Blank))
        && n > 1
    {
        // (a text's place is told by its key, made once)
        let keys = SortKeys::of(n, |i| match &*c.get(i) {
            V::Text(t) => Some(lang.sort_key_without_case(t)),
            _ if blank == BlankAt::Same => Some(lang.sort_key_without_case("")),
            _ => None,
        });
        let key = |r: u32| keys.get(r as usize);
        rows.sort_by(|a, b| {
            looks.step();
            key(*a).cmp(&key(*b))
        });
        return numbered(n, &rows, |a, b| key(a) == key(b));
    }
    rows.sort_by(|a, b| {
        looks.step();
        cmp(&at(*a), &at(*b))
    });
    numbered(n, &rows, |a, b| cmp(&at(a), &at(b)) == Ordering::Equal)
}

/// The bytes that each of many rows is sorted by, or none: those of a task one after the other, in one allocation. Millions
/// of allocations would take as long to give back as a question that was stopped has to end.
struct SortKeys(Vec<KeysOfTask>);

/// The bytes of a task's keys, and where each of its rows' ends. A key begins with a byte of its own, so that a row of none
/// differs from one of an empty text, and comes before.
type KeysOfTask = (Vec<u8>, Vec<usize>);

impl SortKeys {
    fn of(n: usize, key: impl Fn(usize) -> Option<Vec<u8>> + Sync) -> SortKeys {
        let part = |p: usize| {
            let from = p.saturating_mul(TASK.get());
            let rows = from..from.saturating_add(TASK.get()).min(n);
            let (mut bytes, mut ends) = (Vec::new(), Vec::with_capacity(rows.len()));
            for i in rows.clone() {
                if let Some(k) = key(i) {
                    if bytes.capacity().saturating_sub(bytes.len()) <= k.len() {
                        // (as long as those before for the rows left: a list that doubles is copied again)
                        let (made, all) = (ends.len().saturating_add(1), bytes.len().saturating_add(k.len()));
                        let left = rows.len().saturating_sub(ends.len());
                        let each = (all / made).saturating_add(2).min(1 << 10);
                        bytes.reserve(k.len().saturating_add(1).max(each.saturating_mul(left)));
                    }
                    bytes.push(1);
                    bytes.extend_from_slice(&k);
                }
                ends.push(bytes.len());
            }
            (bytes, ends)
        };
        let parts = n.div_ceil(TASK.get());
        SortKeys(pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect()))
    }

    fn get(&self, i: usize) -> Option<&[u8]> {
        let (bytes, ends) = self.0.get(i / TASK.get())?;
        let at = i % TASK.get();
        let from = match at.checked_sub(1) {
            Some(before) => *ends.get(before)?,
            None => 0,
        };
        bytes.get(from..*ends.get(at)?)
    }
}

/// The place of each row among `rows` in order, those that `tie` sharing one.
fn numbered(n: usize, rows: &[u32], tie: impl Fn(u32, u32) -> bool) -> Vec<u64> {
    let mut out = vec![0u64; n];
    let (mut place, mut last) = (0u64, None);
    for r in rows.iter().looking() {
        if last.is_some_and(|l| !tie(l, *r)) {
            place = place.saturating_add(1);
        }
        last = Some(*r);
        if let Some(slot) = out.get_mut(*r as usize) {
            *slot = place;
        }
    }
    out
}

/// The numbers of a column as doubles, blanks apart; `None`: some value is not a number a double holds.
pub(super) fn doubles(c: &Column, n: usize) -> Option<(Vec<f64>, Option<Vec<bool>>)> {
    let of = |v: &V| match v {
        V::Blank => Some((0.0, true)),
        V::Num(x) | V::Date(x) => Some((*x, false)),
        V::Cur(n) if currency::is_small(*n) => Some((currency::to_f64(*n), false)),
        _ => None,
    };
    let split = |v: Vec<(f64, bool)>| {
        let blank = v
            .iter()
            .any(|(_, b)| *b)
            .then(|| v.iter().map(|(_, b)| *b).collect());
        (v.into_iter().map(|(x, _)| x).collect(), blank)
    };
    match &c.data {
        Data::Const(v) => {
            let (x, b) = of(v)?;
            Some((vec![x; n], b.then(|| vec![true; n])))
        }
        Data::Nums(_, v, b) => Some((v.to_vec(), b.as_ref().map(|b| b.to_vec()))),
        Data::Units(v, b) => {
            if !small_amounts(v) {
                return None;
            }
            let v = pool::table(n, |i| currency::to_f64(v.get(i).copied().unwrap_or(0)));
            Some((v, b.as_ref().map(|b| b.to_vec())))
        }
        Data::Coded(d, codes) => {
            let (x, b) = doubles(d.all(), d.len())?;
            Some((gathered(&x, codes), b.map(|b| gathered(&b, codes))))
        }
        Data::Vals(v) => Some(split(v.iter().map(of).collect::<Option<_>>()?)),
        Data::Flags(_) | Data::Wholes(..) | Data::Texts(_) => None,
    }
}

/// Numbers, and which of them are blank.
type Doubles<'c> = (Cow<'c, [f64]>, Option<Vec<bool>>);

/// [`doubles`], read where they are held when they are held so: an array as long as the rows is not copied to be read once.
pub(super) fn doubles_held(c: &Column, n: usize) -> Option<Doubles<'_>> {
    match &c.data {
        Data::Nums(_, v, blank) => Some((Cow::Borrowed(v.as_slice()), blank.as_ref().map(|b| b.to_vec()))),
        _ => doubles(c, n).map(|(v, blank)| (Cow::Owned(v), blank)),
    }
}

/// Whether a double tells each of the amounts `v` from its neighbours.
pub(super) fn small_amounts(v: &[i64]) -> bool {
    let small = |t: usize| {
        let from = t.saturating_mul(TASK.get());
        let part = v
            .get(from..from.saturating_add(TASK.get()).min(v.len()))
            .unwrap_or(&[]);
        part.iter().fold(true, |s, n| s & currency::is_small(*n))
    };
    let tasks = v.len().div_ceil(TASK.get());
    pool::map(tasks, small).map_or_else(|| (0..tasks).all(small), |s| s.into_iter().all(|s| s))
}

/// The numbers of a column as whole ones (a blank: 0), and its blanks; `None`: some value is not a whole number.
pub(super) fn wholes(c: &Column, n: usize) -> Option<(Vec<i64>, Option<Vec<bool>>)> {
    let of = |v: &V| match v {
        V::Whole(n) => Some(*n),
        V::Num(x) => whole_as_is(*x),
        _ => None,
    };
    match &c.data {
        Data::Const(V::Blank) => Some((vec![0; n], Some(vec![true; n]))),
        Data::Const(v) => Some((vec![of(v)?; n], None)),
        Data::Nums(false, v, b) => {
            let blank = |i: usize| b.as_ref().is_some_and(|b| b.get(i) == Some(&true));
            let at = |i: usize| match v.get(i) {
                Some(x) if !blank(i) => whole_as_is(*x),
                _ => Some(0),
            };
            let len = v.len();
            let all = pool::map(len.div_ceil(TASK.get()), |t| {
                let from = t.saturating_mul(TASK.get());
                (from..from.saturating_add(TASK.get()).min(len)).all(|i| at(i).is_some())
            });
            if !all?.into_iter().all(|x| x) {
                return None;
            }
            let v = pool::table(len, |i| at(i).unwrap_or(0));
            Some((v, b.as_ref().map(|b| b.to_vec())))
        }
        Data::Wholes(v, b) => Some((v.to_vec(), b.as_ref().map(|b| b.to_vec()))),
        Data::Coded(d, codes) => {
            let (x, b) = wholes(d.all(), d.len())?;
            Some((gathered(&x, codes), b.map(|b| gathered(&b, codes))))
        }
        _ => None,
    }
}

/// `a op b` of numbers read as arrays, as `compare_vals` compares them; `None`: other values, an error among them,
/// `==`, or so few different ones that they are compared by value.
pub(super) fn compared(op: &str, a: &Column, b: &Column, n: usize) -> Option<Column> {
    // (nothing holds with a NaN but that they differ, as `compare_vals` says)
    let holds: fn(f64, f64) -> bool = match op {
        "=" => |x, y| x == y,
        "<>" => |x, y| x != y,
        "<" => |x, y| x < y,
        "<=" => |x, y| x <= y,
        ">" => |x, y| x > y,
        ">=" => |x, y| x >= y,
        _ => return None,
    };
    let different = |c: &Column| match &c.data {
        Data::Const(_) => 1,
        Data::Coded(d, _) => d.len(),
        _ => usize::MAX,
    };
    // (as many values as rows, each once: the arrays are read faster than the values are compared)
    if n <= TASK.get() || different(a).saturating_mul(different(b)) < n || a.err.is_some() || b.err.is_some()
    {
        return None;
    }
    // the numbers, by code where the column has codes; a blank is zero
    type Read<'c> = (Cow<'c, [f64]>, Option<&'c Arc<Vec<u32>>>);
    fn read(c: &Column, n: usize) -> Option<Cow<'_, [f64]>> {
        let (mut v, blank) = doubles_held(c, if let Data::Const(_) = c.data { 1 } else { n })?;
        if let Some(b) = blank {
            v.to_mut()
                .iter_mut()
                .zip(b)
                .filter(|(_, b)| *b)
                .for_each(|(x, _)| *x = 0.0);
        }
        Some(v)
    }
    fn side(c: &Column, n: usize) -> Option<Read<'_>> {
        match &c.data {
            Data::Coded(Dict::Model(_, d, _), codes) => Some((Cow::Owned(model_numbers(d)?), Some(codes))),
            Data::Coded(d, codes) if d.len() <= n => Some((read(d.all(), n)?, Some(codes))),
            _ => Some((read(c, n)?, None)),
        }
    }
    let ((x, xs), (y, ys)) = (side(a, n)?, side(b, n)?);
    let one = |v: &[f64], codes: Option<&Arc<Vec<u32>>>, i: usize| {
        let at = match codes {
            Some(codes) => codes.get(i).map_or(0, |c| *c as usize),
            None if v.len() == 1 => 0,
            None => i,
        };
        v.get(at).copied().unwrap_or(0.0)
    };
    let of = |i: usize| holds(one(&x, xs, i), one(&y, ys, i));
    Some(Column::of(Data::Flags(Arc::new(pool::table(n, of)))))
}

/// Whether NaN is one of the numbers of `c`.
pub(super) fn holds_nan(c: &Column) -> bool {
    match &c.data {
        Data::Const(V::Num(x) | V::Date(x)) => x.is_nan(),
        Data::Nums(_, x, _) => {
            let part = |t: usize| {
                x.chunks(TASK.get())
                    .nth(t)
                    .is_some_and(|x| x.iter().any(|x| x.is_nan()))
            };
            let tasks = x.len().div_ceil(TASK.get());
            match pool::map(tasks, part) {
                Some(parts) => parts.contains(&true),
                None => x.iter().any(|x| x.is_nan()),
            }
        }
        Data::Coded(Dict::Model(_, d, _), _) => d.holds_nan(),
        Data::Coded(d, _) => holds_nan(d.all()),
        Data::Vals(v) => v
            .iter()
            .any(|v| matches!(v, V::Num(x) | V::Date(x) if x.is_nan())),
        _ => false,
    }
}

/// The numbers of a column of the model by code, a blank as zero, read many at once; `None`: other values, or whole
/// numbers or amounts a double may not hold.
fn model_numbers(d: &ColData) -> Option<Vec<f64>> {
    const BLOCK: usize = 1 << 10;
    if d.values.texts() {
        return None;
    }
    d.values.ready();
    let (_, amounts, whole) = d.kinds();
    let odd = std::sync::atomic::AtomicBool::new(amounts && whole);
    let fill = |from: usize, out: &mut [f64]| {
        for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
            let told = if amounts || whole {
                let mut read = [0i64; BLOCK];
                let read = read.get_mut(..out.len()).unwrap_or(&mut []);
                let told = d.values.numbers(at, read);
                let mut fits = true;
                for (o, x) in out.iter_mut().zip(read.iter()) {
                    *o = if amounts { currency::to_f64(*x) } else { *x as f64 };
                    fits &= if amounts {
                        currency::is_small(*x)
                    } else {
                        whole::is_small(*x)
                    };
                }
                told && fits
            } else {
                d.values.numbers(at, out)
            };
            if !told {
                odd.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    };
    let made = pool::filled(d.values.len(), fill);
    (!odd.into_inner()).then_some(made)
}

/// Whether some of `values` is not blank in each of `n` rows; `None`: in all of them.
pub(super) fn some_value(values: &[&Column], n: usize) -> Option<Column> {
    let full = |c: &Column| match &c.data {
        Data::Const(v) => !v.is_blank(),
        Data::Nums(_, _, None) | Data::Units(_, None) | Data::Wholes(_, None) | Data::Flags(_) => true,
        _ => false,
    };
    if values.iter().any(|c| full(c)) {
        return None;
    }
    let blank = |c: &Column, i: usize| match &c.data {
        Data::Nums(_, _, Some(b)) | Data::Units(_, Some(b)) | Data::Wholes(_, Some(b)) => {
            b.get(i) != Some(&false)
        }
        _ => c.get(i).is_blank(),
    };
    let some = |i: usize| values.iter().any(|c| !blank(c, i));
    Some(Column::of(Data::Flags(Arc::new(pool::table(n, some)))))
}

/// What a value is told by where a column holds texts under one spelling each: other values are left as they
/// are, an amount of 0 beside the number 0.
pub(super) fn spelling(v: &V, keys: &TextStorage) -> (u8, Option<Key>) {
    let kind = match v {
        V::Text(_) => 0,
        V::Blank => 1,
        V::Num(_) => 2,
        V::Whole(_) => 3,
        V::Cur(_) => 4,
        V::Date(_) => 5,
        V::Bool(_) => 6,
        V::Large(_) => 7,
    };
    (kind, v.stored_key(keys))
}

/// A text as a column stores it where the bytes say which are one ([`TextStorage::by_bytes`]): compared and hashed
/// where it is. `None`: a blank.
struct Spelled<'t>(Option<Cow<'t, str>>, bool);

impl<'t> Spelled<'t> {
    fn of(c: &'t Column, i: usize, keys: &TextStorage) -> Spelled<'t> {
        Spelled(c.text(i), keys.by_bytes() == Some(true))
    }
}

impl PartialEq for Spelled<'_> {
    fn eq(&self, other: &Spelled<'_>) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) if self.1 => a.eq_ignore_ascii_case(b),
            (a, b) => a == b,
        }
    }
}

impl Eq for Spelled<'_> {}

impl Hash for Spelled<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        let Some(t) = &self.0 else {
            return state.write_u64(u64::MAX);
        };
        for part in t.as_bytes().chunks(8) {
            let mut word = [0u8; 8];
            for (o, b) in word.iter_mut().zip(part) {
                *o = if self.1 { b.to_ascii_lowercase() } else { *b };
            }
            state.write_u64(u64::from_le_bytes(word));
        }
        state.write_u64(t.len() as u64);
    }
}

/// The groups of the `n` values of `a` followed by the `m` ones of `b`, those that a column stores as one together.
pub(super) fn numbered_together(
    (a, n): (&Column, usize),
    (b, m): (&Column, usize),
    keys: &TextStorage,
) -> Groups {
    let all = n.saturating_add(m);
    if keys.by_bytes().is_some() && only_texts(a, n) && only_texts(b, m) {
        return grouped::<_, Mixed>(all, |i| match i.checked_sub(n) {
            None => Spelled::of(a, i, keys),
            Some(i) => Spelled::of(b, i, keys),
        });
    }
    if only_texts(a, n)
        && only_texts(b, m)
        && let Some(g) = grouped_by_letters(all, keys, |i| match i.checked_sub(n) {
            None => (a, i),
            Some(i) => (b, i),
        })
    {
        return g;
    }
    grouped::<_, DefaultHasher>(all, |i| match i.checked_sub(n) {
        None => a.get(i).stored_key(keys),
        Some(i) => b.get(i).stored_key(keys),
    })
}

/// Whether the `n` values of `c` are texts, or blanks.
pub(super) fn only_texts(c: &Column, n: usize) -> bool {
    match &c.data {
        Data::Texts(_) => return true,
        Data::Coded(Dict::Model(_, d, _), _) if d.values.texts() => return true,
        _ => {}
    }
    (0..n).all(|i| matches!(*c.get(i), V::Text(_) | V::Blank))
}

/// The `len` texts `v` of a dictionary, each of those that are one value once, as the first row of `codes` that
/// holds it spells it; and the new codes of the rows. `None`: no two of them are one.
pub(super) fn spelled(
    v: &Column,
    len: usize,
    codes: &[u32],
    keys: &TextStorage,
) -> Option<(Column, usize, Vec<u32>)> {
    let g = match keys.by_bytes().is_some() && only_texts(v, len) {
        true => grouped::<_, Mixed>(len, |i| Spelled::of(v, i, keys)),
        false => grouped::<_, DefaultHasher>(len, |i| spelling(&v.get(i), keys)),
    };
    // (each its own already)
    if g.first.len() == len {
        return None;
    }
    let mut first: Vec<Option<u32>> = vec![None; g.first.len()];
    for c in codes {
        if let Some(slot) = g.of.get(*c as usize).and_then(|k| first.get_mut(*k as usize))
            && slot.is_none()
        {
            *slot = Some(*c);
        }
    }
    let of: Vec<u32> = first
        .iter()
        .zip(&g.first)
        .map(|(met, any)| met.unwrap_or(*any))
        .collect();
    Some((v.at(&of), of.len(), gathered(&g.of, codes)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A table places its keys by the lowest bits of their hash: those of the keys of one part are nearly as many as the keys, whether
    /// these are whole numbers or doubles.
    #[test]
    fn the_keys_of_a_part_have_places_of_their_own() {
        let hash = |k: u64| {
            let mut h = Mixed::default();
            k.hash(&mut h);
            h.finish()
        };
        let kinds: [fn(u64) -> u64; 4] = [
            |i| i,
            |i| (i as f64).to_bits(),
            |i| (i as f64 * 97.5).to_bits(),
            |i| (i as f64 / 100.0).to_bits(),
        ];
        for (kind, key) in kinds.iter().enumerate() {
            let hashes = (0..1u64 << 22).map(|i| hash(key(i)));
            let own: Vec<u64> = hashes.filter(|h| part_of(*h) == 3).collect();
            let mut places: Vec<u64> = own.iter().map(|h| h % (1 << 22)).collect();
            places.sort_unstable();
            places.dedup();
            assert!(
                places.len() > own.len() / 10 * 9,
                "{kind}: {} of {}",
                places.len(),
                own.len()
            );
        }
    }
}
