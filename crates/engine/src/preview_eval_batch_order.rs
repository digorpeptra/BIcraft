//! The order in which the evaluator reads the rows of a table that a plan by blocks holds in another
//! (`docs/dev/batch-evaluation.md`): asked only where several rows are errors, to tell the first one's.
//!
//! Role: sort dax-expression row

use std::sync::{Arc, OnceLock};

use bicraft_locale::collation::TextOrder;
use bicraft_scan::pool::{self, Looking as _, Once as _};

use super::super::cols::{BlankAt, Column, Errors, places};
use super::pages::few_values;
use super::{Map, place};

/// What tells the place of each row of a table among those the evaluator makes.
#[derive(Clone, Default)]
pub(super) enum Order {
    /// The rows are in its order.
    #[default]
    Same,
    /// The values of a column: by code.
    Codes(Arc<Vec<u32>>),
    /// By keys, then in the order there was.
    Keys(Arc<Vec<Vec<u64>>>, Arc<Order>),
    /// By values, from the largest where `true`, then in the order there was: their places are made when asked.
    Values(Arc<Sorted>, Arc<Order>),
    /// Rows of another table, by where each is there.
    At(Map, Arc<Order>),
    /// Rows of tables one after the other: which table, and the place of each there.
    After(Arc<Vec<u32>>, Arc<Vec<Vec<u64>>>),
    /// Rows of two tables put side by side: the first's order, then the second's.
    Both(Arc<Order>, Arc<Order>),
}

/// The values rows are ordered by, those of `TOPN`, and the places of these once made.
pub(super) struct Sorted {
    of: Vec<(Column, bool)>,
    n: usize,
    lang: TextOrder,
    places: OnceLock<Vec<Vec<u64>>>,
}

impl Sorted {
    fn places(&self) -> &[Vec<u64>] {
        self.places.once(|| {
            let of = |(c, desc): &(Column, bool)| {
                let mut k = places(&few_values(c, self.n), self.n, self.lang, BlankAt::First);
                if *desc {
                    k.iter_mut().for_each(|k| *k = !*k);
                }
                k
            };
            self.of.iter().map(of).collect()
        })
    }
}

impl Order {
    /// That of `n` rows by the values `of`, then `then`.
    pub(super) fn by_values(of: Vec<(Column, bool)>, n: usize, lang: TextOrder, then: &Order) -> Order {
        let places = OnceLock::new();
        Order::Values(Arc::new(Sorted { of, n, lang, places }), Arc::new(then.clone()))
    }

    /// That of the rows `picked`, in turn.
    pub(super) fn at(&self, picked: &Map) -> Order {
        match (self, picked) {
            (_, None) => self.clone(),
            _ => Order::At(picked.clone(), Arc::new(self.clone())),
        }
    }

    pub(super) fn keys(&self, i: usize, out: &mut Vec<u64>) {
        match self {
            Order::Same => out.push(i as u64),
            Order::Codes(c) => out.push(c.get(i).copied().unwrap_or(0).into()),
            Order::Keys(keys, then) => {
                out.extend(keys.iter().map(|k| k.get(i).copied().unwrap_or(0)));
                then.keys(i, out);
            }
            Order::Values(of, then) => {
                out.extend(of.places().iter().map(|k| k.get(i).copied().unwrap_or(0)));
                then.keys(i, out);
            }
            Order::At(rows, of) => of.keys(place(rows, i), out),
            Order::After(which, each) => {
                out.push(which.get(i).copied().unwrap_or(0).into());
                out.extend(each.get(i).into_iter().flatten());
            }
            Order::Both(a, b) => {
                a.keys(i, out);
                b.keys(i, out);
            }
        }
    }

    /// What tells the place of row `i`.
    pub(super) fn place(&self, i: usize) -> Vec<u64> {
        // (asked of each row to sort them, on one thread)
        pool::read(1);
        let mut out = Vec::new();
        self.keys(i, &mut out);
        out
    }

    /// Puts `rows` in this order, those that tie as they are: it looks at what stops the question as it goes.
    pub(super) fn sort(&self, rows: &mut [u32]) {
        if rows.len() < 2 {
            return;
        }
        // (the keys one after the other, and where each row's end: a list for each of millions of rows takes long to give back)
        let (mut keys, mut ends) = (Vec::new(), Vec::with_capacity(rows.len()));
        for r in rows.iter().looking() {
            self.keys(*r as usize, &mut keys);
            ends.push(keys.len());
        }
        let key = |i: u32| {
            let i = i as usize;
            let from = i.checked_sub(1).and_then(|b| ends.get(b)).copied().unwrap_or(0);
            keys.get(from..ends.get(i).copied().unwrap_or(from))
                .unwrap_or(&[])
        };
        let mut turns: Vec<u32> = (0..rows.len()).map(super::row_number).collect();
        let looks = pool::Looks::default();
        turns.sort_by(|a, b| {
            looks.step();
            key(*a).cmp(key(*b))
        });
        let sorted: Vec<u32> = (turns.iter())
            .filter_map(|t| rows.get(*t as usize).copied())
            .collect();
        rows.iter_mut().zip(sorted).for_each(|(r, s)| *r = s);
    }

    /// The error of each of `count` tables: that of the first of its rows, in this order, that has one; `cell`: the
    /// table each row is in.
    pub(super) fn firsts(&self, e: &Errors, count: usize, cell: impl Fn(usize) -> usize) -> Option<Errors> {
        let mut ids = e.of.iter().filter(|k| **k != 0);
        let one = ids.next().is_none_or(|first| ids.all(|k| k == first));
        // (of one error, or in this very order, the first met is it)
        let plain = one || matches!(self, Order::Same);
        let mut held: Vec<(u32, Vec<u64>)> = vec![(0, Vec::new()); count];
        for (i, k) in e.of.iter().enumerate().filter(|(_, k)| **k != 0) {
            let Some(slot) = held.get_mut(cell(i)) else {
                continue;
            };
            if plain {
                if slot.0 == 0 {
                    slot.0 = *k;
                }
                continue;
            }
            let own = self.place(i);
            if slot.0 == 0 || own < slot.1 {
                *slot = (*k, own);
            }
        }
        Errors {
            of: Arc::new(held.into_iter().map(|(k, _)| k).collect()),
            list: Arc::clone(&e.list),
        }
        .some()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    /// Rows are put in the order of their keys, those that tie as they were, and a question that stops while they are sorted does
    /// not wait for the end.
    #[test]
    fn a_sort_of_rows_stops_with_the_question() {
        let n = 200_000usize;
        let keys: Vec<u64> = (0..n as u64)
            .map(|i| i.wrapping_mul(0x9E37_79B9) % 1_000)
            .collect();
        let order = Order::Keys(Arc::new(vec![keys.clone()]), Arc::new(Order::Same));
        let mut want: Vec<u32> = (0..n as u32).rev().collect();
        let given = want.clone();
        let mut rows = want.clone();
        want.sort_by_key(|r| (keys[*r as usize], *r));
        // (the looks of the keys are told apart from those of the sort by how many there are)
        let looks = Arc::new(AtomicUsize::new(0));
        let of = Arc::clone(&looks);
        let never = pool::Stop::when(move || {
            of.fetch_add(1, Ordering::Relaxed);
            false
        });
        assert!(pool::stoppable(never, || order.sort(&mut rows)).is_ok());
        assert!(rows == want);
        let whole = looks.load(Ordering::Relaxed);
        assert!(whole > 4 * n / (1 << 13), "{whole} looks");
        let met = AtomicUsize::new(0);
        let halfway = pool::Stop::when(move || met.fetch_add(1, Ordering::Relaxed) >= whole / 2);
        let mut rows = given;
        assert!(pool::stoppable(halfway, || order.sort(&mut rows)).is_err());
    }
}
