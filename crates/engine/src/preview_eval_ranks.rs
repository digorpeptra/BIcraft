//! The order of a column's or a table's values, for what needs the order of all of them (sort
//! ranks) and for what needs only its ends (`MIN`, `MAX`, `FIRSTNONBLANK`, `LASTNONBLANK`, a
//! `TOPN` whose first key is a text) (`docs/storage-engine.md`, "Sorting many rows"). A text's
//! collation key is dear and large: keys are made by blocks on the scan pool
//! (`preview_sort.rs`), and the ends are found without holding more keys than the values kept.
//! Role: rank value

use std::cmp::Ordering;
use std::sync::Arc;

use bicraft_locale::collation::TextOrder;
use bicraft_scan::pool;
use bicraft_vertipaq::CellValue;

use super::super::sort::{self, BLOCK};
use super::super::store::ColData;
use super::super::{SortKey, cell_sort_key, compare_keys};
use super::tables::sort_cmp;
use super::{Engine, V};

/// Values `FIRSTNONBLANK` tries before it sorts all of them (few in tests, so that they go on).
#[cfg(not(test))]
const FIRST_TRIED: usize = 64;
#[cfg(test)]
const FIRST_TRIED: usize = 4;

/// A value and, for a text, its key in the order of DAX's `<`: ordered by [`compare_ordered`] as
/// [`sort_cmp`] orders the values.
type Ordered<'v> = (std::borrow::Cow<'v, V>, Vec<u32>);

fn ordered(lang: TextOrder, v: std::borrow::Cow<'_, V>) -> Ordered<'_> {
    let key = match v.as_ref() {
        V::Text(s) => lang.sort_key_without_case(s),
        _ => Vec::new(),
    };
    (v, key)
}

fn compare_ordered(lang: TextOrder, a: &Ordered<'_>, b: &Ordered<'_>) -> Ordering {
    match (a.0.as_ref(), b.0.as_ref()) {
        (V::Text(_), V::Text(_)) => a.1.cmp(&b.1),
        (x, y) => sort_cmp(lang, x, y),
    }
}

/// The rows of `0..len` whose key `at` is not after the `take`-th in its order (`desc`: from the
/// last), by position, when that key is a text somewhere and `take` is small: all the rows
/// `TOPN` can keep. `None`: every row is to be compared.
pub(super) fn first_texts<'v>(
    lang: TextOrder,
    len: usize,
    take: usize,
    desc: bool,
    at: impl Fn(usize) -> &'v V + Sync,
) -> Option<Vec<usize>> {
    if !(0..len).any(|i| matches!(at(i), V::Text(_))) {
        return None;
    }
    sort::first(
        len,
        take,
        |i| ordered(lang, std::borrow::Cow::Borrowed(at(i))),
        |a, b| {
            let o = compare_ordered(lang, a, b);
            if desc { o.reverse() } else { o }
        },
    )
}

/// The values `at(0..n)` by turns in the order [`sort_cmp`] gives them, ties by position (`last`:
/// that order backwards), as positions: `next(from)` gives the values from the `from`-th on, a
/// few at first, then all the others.
pub(super) struct InOrder<F> {
    lang: TextOrder,
    n: usize,
    last: bool,
    at: F,
}

impl<F: Fn(usize) -> V + Sync> InOrder<F> {
    pub(super) fn new(lang: TextOrder, n: usize, last: bool, at: F) -> Self {
        InOrder { lang, n, last, at }
    }

    pub(super) fn next(&self, from: usize) -> Vec<usize> {
        if from >= self.n {
            return Vec::new();
        }
        let lang = self.lang;
        let key = |i: usize| ordered(lang, std::borrow::Cow::Owned((self.at)(i)));
        let by = |a: &Ordered<'_>, b: &Ordered<'_>| compare_ordered(lang, a, b);
        let some = match from {
            0 => sort::first(self.n, FIRST_TRIED, key, |a, b| {
                let o = compare_ordered(lang, a, b);
                if self.last { o.reverse() } else { o }
            }),
            _ => None,
        };
        // the first ones hold every value tied with their last: they are the order's beginning
        let mut out: Vec<usize> = match some {
            Some(set) => sort::ordered(set.len(), |j| key(set.get(j).copied().unwrap_or(0)), by)
                .into_iter()
                .filter_map(|j| set.get(j as usize).copied())
                .collect(),
            None => sort::ordered(self.n, key, by)
                .into_iter()
                .map(|i| i as usize)
                .collect(),
        };
        if self.last {
            out.reverse();
        }
        out.drain(..from.min(out.len()));
        out
    }
}

impl Engine<'_, '_> {
    /// (rank per code, code per rank) of a column, computed once per decoded column: `compare`'s
    /// order (blank, numbers, text in a stored column's own order,
    /// [`TextOrder::sort_key`], which `MIN`, `MAX` and `TOPN` of the column follow
    /// in Desktop 2.161.732.0, docs/formats/export-data.md; booleans), ties by code.
    pub(super) fn rank_table(&self, d: &ColData) -> Arc<(Vec<u32>, Vec<u32>)> {
        super::super::column_places(self.lang, d).0
    }

    /// The code of the first value (`last`: the last) of a column in the order of its ranks,
    /// blanks aside; `None` without any. Found without ranking the column, and kept with it.
    pub(super) fn end_code(&self, d: &ColData, last: bool) -> Option<u32> {
        let dv = d.derived.get();
        let end = if last { &dv.ends.1 } else { &dv.ends.0 };
        let lang = self.lang;
        let find = || {
            // (code 0 is the blank's)
            let held = |code: &u32| {
                *code != 0
                    && d.values
                        .get(*code as usize)
                        .is_some_and(|v| !matches!(v, CellValue::Null))
            };
            // ties go by code, as in the ranks
            let better = |a: &(SortKey, u32), b: &(SortKey, u32)| {
                let o = compare_keys(&a.0, &b.0).then(a.1.cmp(&b.1));
                o == if last { Ordering::Greater } else { Ordering::Less }
            };
            let best = |all: &mut dyn Iterator<Item = (SortKey, u32)>| {
                all.reduce(|a, b| if better(&b, &a) { b } else { a })
            };
            let block = |b: usize| {
                let from = b.saturating_mul(BLOCK);
                best(
                    &mut (from..from.saturating_add(BLOCK).min(d.values.len()))
                        .filter_map(|i| u32::try_from(i).ok().filter(held))
                        .map(|code| (key_of(lang, d, code as usize), code)),
                )
            };
            let blocks = d.values.len().div_ceil(BLOCK);
            let ends = pool::map(blocks, block).unwrap_or_else(|| (0..blocks).map(block).collect());
            best(&mut ends.into_iter().flatten()).map(|(_, code)| code)
        };
        match *end.get_or_init(|| (lang, find())) {
            (of, code) if of == lang => code,
            _ => {
                let code = find();
                d.derived.set_end(last, (lang, code));
                code
            }
        }
    }
}

/// The sort key of code `i`'s value.
fn key_of(lang: TextOrder, d: &ColData, i: usize) -> SortKey {
    cell_sort_key(lang, d.values.get(i).unwrap_or(&CellValue::Null))
}
