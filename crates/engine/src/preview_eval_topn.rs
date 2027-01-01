//! `TOPN` selection helpers of the preview evaluator ([`super`]).
//!
//! DAX semantics kept (the reference is the generic selection of `top_n_table`):
//! - the order is DAX's sort order per key (blank first, then numbers and dates, text, booleans),
//!   each key ascending or descending;
//! - every row that ties with the `n`-th on all keys is kept, so the result can have more than
//!   `n` rows;
//! - the kept rows come in that order, ties by position.
//!
//! The first key is read once into a typed array when its values allow it (numbers and dates,
//! Currency, booleans, with blanks): its `n`-th value bounds the rows that can be kept (a row
//! after it on the first key is after the `n`-th row on every key), so only those few candidates
//! are compared on every key.

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap};
use std::rc::Rc;
use std::sync::{Arc, OnceLock};

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::TextOrder;
use bicraft_scan::pool;
use bicraft_scan::pool::Once as _;

use crate::preview::limit;

use super::super::Fail;
use super::super::sort::BLOCK;
use super::super::store::{ColData, Head, Values};
use super::super::{currency, whole};
use super::currentgroup::numbers_held;
use super::leading::Kept;
use super::ranks::{first_codes, first_texts, in_order};
use super::storage::{Quick, VecPlan};
use super::tables::{pairs, sort_cmp};
use super::tuples::{Held, Numbers, NumbersOf};
use super::{Agg, Bind, ColId, Combos, Engine, Env, FCtx, MeasureDef, Scope, TCol, Tab, V, arg, num};
use bicraft_vertipaq::CellValue;

/// One order key of every row, read once.
pub(super) enum TopKey {
    /// (sort rank, exact value): Currency units, or booleans.
    Int(Vec<(u8, i64)>),
    /// (sort rank, value): numbers and dates (and Currency mixed with them, where a double tells
    /// every amount from its neighbours).
    Float(Vec<(u8, f64)>),
}

impl TopKey {
    /// The key of rows `0..len`, `None` when a value is text, NaN, or booleans mix with numbers.
    /// Long keys are read by shares on several threads.
    pub(super) fn read<'v>(len: usize, at: impl Fn(usize) -> &'v V + Sync) -> Option<TopKey> {
        let shares = par_shares(len);
        let chunk = len.div_ceil(shares).max(1);
        let rows = |i: usize| {
            let lo = i.saturating_mul(chunk).min(len);
            lo..lo.saturating_add(chunk).min(len)
        };
        // (Currency, numbers, booleans) of each share, `None` for text or NaN
        let kinds = on_shares(shares, &|s| {
            let (mut cur, mut numeric, mut boolean) = (false, false, false);
            // (some whole number a double may not hold, some value that is not whole)
            let (mut big, mut other) = (false, false);
            // (some amount that shares its double)
            let mut near = false;
            for i in rows(s) {
                match at(i) {
                    V::Blank => {}
                    V::Cur(n) => {
                        cur = true;
                        near |= !currency::is_small(*n);
                    }
                    V::Whole(_) => big = true,
                    V::Num(x) | V::Date(x) => {
                        if x.is_nan() {
                            return None;
                        }
                        other |= whole::of_f64(*x).is_none();
                        numeric = true;
                    }
                    V::Bool(_) => boolean = true,
                    V::Text(_) | V::Large(_) => return None,
                }
            }
            Some((cur, numeric, boolean, big, other, near))
        });
        let (mut cur, mut numeric, mut boolean) = (false, false, false);
        let (mut big, mut other, mut near) = (false, false, false);
        for k in kinds {
            let (c, n, b, w, o, e) = k?;
            (cur, numeric, boolean) = (cur || c, numeric || n, boolean || b);
            (big, other, near) = (big || w, other || o, near || e);
        }
        // (amounts beside other numbers are compared as doubles, which must tell them apart)
        if near && numeric {
            return None;
        }
        if boolean && (cur || numeric || big) || big && (cur || other) {
            return None;
        }
        // whole numbers alone are compared as such
        let numeric = numeric && !big;
        if numeric {
            let parts = on_shares(shares, &|s| {
                rows(s)
                    .map(|i| match at(i) {
                        V::Blank => Some((0, 0.0)),
                        x => Some((1, num(x).ok().flatten()?)),
                    })
                    .collect::<Option<Vec<_>>>()
            });
            let mut v = Vec::with_capacity(len);
            for p in parts {
                v.extend(p?);
            }
            return Some(TopKey::Float(v));
        }
        let parts = on_shares(shares, &|s| {
            rows(s)
                .map(|i| match at(i) {
                    V::Cur(n) | V::Whole(n) => (1, *n),
                    V::Num(x) | V::Date(x) => (1, whole::of_f64(*x).unwrap_or(0)),
                    V::Bool(b) => (3, i64::from(*b)),
                    _ => (0, 0),
                })
                .collect::<Vec<_>>()
        });
        let mut v = Vec::with_capacity(len);
        for p in parts {
            v.extend(p);
        }
        Some(TopKey::Int(v))
    }

    /// Whether it may tell apart two of its values that doubles do not.
    pub(super) fn is_past_doubles(&self) -> bool {
        matches!(self, TopKey::Int(v) if v.iter().any(|(_, n)| !whole::is_small(*n)))
    }

    fn len(&self) -> usize {
        match self {
            TopKey::Int(v) => v.len(),
            TopKey::Float(v) => v.len(),
        }
    }

    /// The key of rows `rows` (positions of this key), in that order.
    fn at(&self, rows: &[usize]) -> TopKey {
        match self {
            TopKey::Int(v) => TopKey::Int(
                rows.iter()
                    .map(|r| v.get(*r).copied().unwrap_or((0, 0)))
                    .collect(),
            ),
            TopKey::Float(v) => TopKey::Float(
                rows.iter()
                    .map(|r| v.get(*r).copied().unwrap_or((0, 0.0)))
                    .collect(),
            ),
        }
    }

    /// Rows `a` and `b` in ascending order of this key.
    pub(super) fn cmp_rows(&self, a: usize, b: usize) -> Ordering {
        match self {
            TopKey::Int(v) => match (v.get(a), v.get(b)) {
                (Some(x), Some(y)) => x.cmp(y),
                _ => Ordering::Equal,
            },
            TopKey::Float(v) => match (v.get(a), v.get(b)) {
                (Some(x), Some(y)) => cmp_f(x, y),
                _ => Ordering::Equal,
            },
        }
    }

    /// The rows not after the `take`-th on this key (in its direction): a superset of `TOPN`'s
    /// rows, in position order. Every row when `take` is 0 or reaches the row count.
    pub(super) fn candidates(&self, take: usize, desc: bool) -> Vec<usize> {
        match self {
            TopKey::Int(v) => bound(v, take, desc, |x, y| x.cmp(y)),
            TopKey::Float(v) => bound(v, take, desc, cmp_f),
        }
        .unwrap_or_else(|| (0..self.len()).collect())
    }
}

/// The place of each of the rows `of` (all of `len` without it) in the order of the column `h`, numbers of one
/// kind, `desc` from its last value on: rows with one place tie, a blank comes before any number. `None`: another
/// column.
fn places_held(h: &Held, of: Option<&[u32]>, len: usize, desc: bool) -> Option<Vec<u64>> {
    let col = numbers_held(h)?;
    let blank = Numbers::blank(col.of);
    let place = |bits: u64| match col.of {
        _ if bits == blank => 0,
        NumbersOf::Cur => bits ^ 1 << 63,
        _ => {
            // (a zero has one place whatever its sign)
            let bits = (f64::from_bits(bits) + 0.0).to_bits();
            if bits >> 63 == 1 { !bits } else { bits | 1 << 63 }
        }
    };
    Some(pool::table(of.map_or(len, <[u32]>::len), |i| {
        let row = of.map_or(i, |of| of.get(i).map_or(usize::MAX, |r| *r as usize));
        let p = place(col.at(row));
        if desc { !p } else { p }
    }))
}

/// The `wanted`-th of `places` in order, when there are as many.
fn place_wanted(places: &[u64], wanted: usize) -> Option<u64> {
    let at = wanted.checked_sub(1)?;
    let shares = finer_shares(places.len());
    let size = places.len().div_ceil(shares).max(1);
    let mut kept: Vec<u64> = on_shares(shares, &|s| {
        let some = places.iter().skip(s.saturating_mul(size)).take(size);
        let (mut kept, mut last) = (Vec::with_capacity(wanted.saturating_mul(2)), u64::MAX);
        for p in some.filter(|p| **p != u64::MAX) {
            if *p >= last {
                continue;
            }
            kept.push(*p);
            if kept.len() >= wanted.saturating_mul(2) {
                last = *kept.select_nth_unstable(at).1;
                kept.truncate(wanted);
            }
        }
        kept
    })
    .into_iter()
    .flatten()
    .collect();
    match kept.len() > at {
        true => Some(*kept.select_nth_unstable(at).1),
        // (those left out have the last place there is)
        false => (places.len() > at).then_some(u64::MAX),
    }
}

/// The rows whose place `is`, `of` naming them, in their order.
fn rows_where(places: &[u64], of: Option<&[u32]>, is: impl Fn(u64) -> bool + Sync) -> Vec<u32> {
    let shares = par_shares(places.len());
    let size = places.len().div_ceil(shares).max(1);
    let lists = on_shares(shares, &|s| {
        let from = s.saturating_mul(size);
        let some = (from..).zip(places.iter().skip(from).take(size));
        some.filter(|(_, p)| is(**p))
            .filter_map(|(i, _)| match of {
                Some(of) => of.get(i).copied(),
                None => u32::try_from(i).ok(),
            })
            .collect::<Vec<u32>>()
    });
    pool::joined(lists)
}

/// Those of `rows` whose text (its code by row in `codes`) is among the first `wanted` ones, from the last on or not,
/// ties with the last of them too. A text is compared with the last one kept as it is where both are plain; its
/// key is made only when that does not leave it out.
fn first_texts_held(
    lang: TextOrder,
    (values, codes): (&Values, &[u32]),
    rows: &[u32],
    wanted: usize,
    desc: bool,
) -> Option<Vec<u32>> {
    type Keyed = (Option<Vec<u8>>, u32);
    let at = wanted.checked_sub(1)?;
    let by = |a: &Option<Vec<u8>>, b: &Option<Vec<u8>>| if desc { b.cmp(a) } else { a.cmp(b) };
    // the first of them, and the rows that tie with the last
    let cut = |kept: &mut Vec<Keyed>| -> Option<Keyed> {
        if kept.len() <= wanted {
            return None;
        }
        kept.select_nth_unstable_by(at, |a, b| by(&a.0, &b.0));
        let last = kept.get(at)?.clone();
        kept.retain(|k| by(&k.0, &last.0) != Ordering::Greater);
        Some(last)
    };
    let code = |row: u32| codes.get(row as usize).copied().unwrap_or(0) as usize;
    let shares = finer_shares(rows.len());
    let size = rows.len().div_ceil(shares).max(1);
    let lists = on_shares(shares, &|s| {
        let mut kept: Vec<Keyed> = Vec::new();
        let mut last: Option<(Keyed, Option<String>)> = None;
        let mut most = wanted.saturating_mul(2).max(64);
        let mut room = Vec::new();
        for row in rows.iter().skip(s.saturating_mul(size)).take(size) {
            let mut read = |t: Option<&str>| {
                let out = if desc { Ordering::Less } else { Ordering::Greater };
                if let (Some(t), Some(((Some(key), _), Some(l)))) = (t, &last) {
                    let told = lang.compare_ascii(t, l);
                    if told.or_else(|| lang.compare_start(t, key, &mut room)) == Some(out) {
                        return None;
                    }
                }
                let key = t.map(|t| lang.sort_key_without_case(t));
                let after = last
                    .as_ref()
                    .is_some_and(|((l, _), _)| by(&key, l) == Ordering::Greater);
                (!after).then_some(key)
            };
            let key = match values.text_in_place(code(*row)) {
                Some(t) => read(Some(t)),
                None => values.with(code(*row), |v| match v {
                    CellValue::Text(t) => read(Some(t)),
                    _ => read(None),
                }),
            };
            let Some(key) = key else {
                continue;
            };
            kept.push((key, *row));
            if kept.len() >= most {
                if let Some(l) = cut(&mut kept) {
                    let text = values.with(code(l.1), |v| match v {
                        CellValue::Text(t) => Some(t.clone()),
                        _ => None,
                    });
                    last = Some((l, text));
                }
                most = most.max(kept.len().saturating_mul(2));
            }
        }
        cut(&mut kept);
        kept
    });
    let mut kept: Vec<Keyed> = lists.into_iter().flatten().collect();
    cut(&mut kept);
    Some(kept.into_iter().map(|(_, row)| row).collect())
}

/// The places of the rows that may be among the first `take` of `len` by `keys`, columns that hold them, each from
/// its last value on or not; in their order. Those before the last one kept by the first key are, and of those
/// that tie with it the first ones by the next key. `None`: the first key is not read so.
pub(super) fn first_held(
    lang: TextOrder,
    len: usize,
    keys: &[(&Held, bool)],
    take: usize,
) -> Option<Vec<usize>> {
    // those surely kept, then those that tie so far (all of them before the first key) and how many are wanted
    let mut sure: Vec<u32> = Vec::new();
    let mut tied: Option<Vec<u32>> = None;
    let mut wanted = take;
    u32::try_from(len).ok()?;
    for (h, desc) in keys {
        let n = tied.as_ref().map_or(len, Vec::len);
        if wanted == 0 || n <= wanted.saturating_mul(4) {
            break;
        }
        if matches!(h, Held::One(..)) {
            continue;
        }
        if let Held::Codes { data, codes, .. } | Held::Made { data, codes } = h
            && data.values.texts()
        {
            if data.values.ready() {
                let rows = tied.take().unwrap_or_else(|| pool::table(len, |i| i as u32));
                tied = Some(first_texts_held(
                    lang,
                    (&data.values, codes),
                    &rows,
                    wanted,
                    *desc,
                )?);
            }
            // (which of them tie is not told)
            break;
        }
        let Some(places) = places_held(h, tied.as_deref(), len, *desc) else {
            break;
        };
        let last = place_wanted(&places, wanted)?;
        let before = rows_where(&places, tied.as_deref(), |p| p < last);
        tied = Some(rows_where(&places, tied.as_deref(), |p| p == last));
        wanted = wanted.saturating_sub(before.len());
        sure.extend(before);
    }
    sure.extend(tied?);
    sure.sort_unstable();
    Some(sure.into_iter().map(|r| r as usize).collect())
}

fn cmp_f(x: &(u8, f64), y: &(u8, f64)) -> Ordering {
    x.0.cmp(&y.0)
        .then(x.1.partial_cmp(&y.1).unwrap_or(Ordering::Equal))
}

/// The fewest rows of a key a thread takes when it is read or bounded on several.
const PAR_ROWS: usize = 1 << 14;

/// The shares a key of `len` rows is read in: one per thread, of at least [`PAR_ROWS`] rows.
fn par_shares(len: usize) -> usize {
    #[cfg(test)]
    let per = TEST_PAR_ROWS.with(std::cell::Cell::get).unwrap_or(PAR_ROWS);
    #[cfg(not(test))]
    let per = PAR_ROWS;
    bicraft_scan::configured_threads().min(len / per.max(1)).max(1)
}

/// The parts the threads take by turns where some take longer than others: a few for each thread, and one
/// for what one thread does alone (more would wake the others for nothing).
pub(super) fn finer_shares(len: usize) -> usize {
    match par_shares(len) {
        1 => 1,
        n => n.saturating_mul(4),
    }
}

/// The positions of `v` not after its `take`-th value in ascending (or descending) order.
fn bound<T: Copy + Send + Sync>(
    v: &[T],
    take: usize,
    desc: bool,
    cmp: impl Fn(&T, &T) -> Ordering + Sync,
) -> Option<Vec<usize>> {
    bound_with(v, take, desc, &cmp, par_shares(v.len()))
}

/// [`bound`] on `threads` threads: each keeps the `take` best values of its share in a buffer of
/// at most `2 * take` whose worst kept value rejects the others with one comparison (a top-k with
/// a threshold), the `take`-th of what they kept is the bound, then each share lists its
/// positions not after it, in position order.
pub(super) fn bound_with<T: Copy + Send + Sync>(
    v: &[T],
    take: usize,
    desc: bool,
    cmp: &(impl Fn(&T, &T) -> Ordering + Sync),
    threads: usize,
) -> Option<Vec<usize>> {
    let at = take.checked_sub(1)?;
    if at >= v.len().saturating_sub(1) {
        return None;
    }
    let ord = |x: &T, y: &T| if desc { cmp(y, x) } else { cmp(x, y) };
    let best = |part: &[T]| -> Vec<T> {
        let cap = take.saturating_mul(2).min(part.len()).max(1);
        let mut buf: Vec<T> = Vec::with_capacity(cap);
        let mut worst: Option<T> = None;
        for x in part {
            if worst.as_ref().is_some_and(|w| ord(x, w) != Ordering::Less) {
                continue;
            }
            buf.push(*x);
            if buf.len() >= cap && buf.len() > take {
                buf.select_nth_unstable_by(at, ord);
                buf.truncate(take);
                worst = buf.get(at).copied();
            }
        }
        if buf.len() > take {
            buf.select_nth_unstable_by(at, ord);
            buf.truncate(take);
        }
        buf
    };
    let chunk = v.len().div_ceil(threads.max(1)).max(1);
    let parts: Vec<&[T]> = v.chunks(chunk).collect();
    let part = |i: usize| parts.get(i).copied().unwrap_or(&[]);
    let mut kept: Vec<T> = on_shares(parts.len(), &|i| best(part(i)))
        .into_iter()
        .flatten()
        .collect();
    if kept.len() <= at {
        return None;
    }
    kept.select_nth_unstable_by(at, ord);
    let thr = *kept.get(at)?;
    drop(kept);
    let out = on_shares(parts.len(), &|i| {
        let base = i.saturating_mul(chunk);
        part(i)
            .iter()
            .enumerate()
            .filter(|(_, x)| ord(x, &thr) != Ordering::Greater)
            .map(|(j, _)| base.saturating_add(j))
            .collect::<Vec<_>>()
    });
    Some(out.into_iter().flatten().collect())
}

/// `f` of every share `0..shares`, one task each on the scans' worker pool when there are
/// several (no thread started); when a task fails, every share is computed again on this thread.
fn on_shares<R: Send>(shares: usize, f: &(dyn Fn(usize) -> R + Sync)) -> Vec<R> {
    if shares < 2 {
        return (0..shares).map(f).collect();
    }
    pool::map(shares, f).unwrap_or_else(|| (0..shares).map(f).collect())
}

/// [`Engine::grouping_top`] when its first key is item `key` (`desc`: descending), read from the
/// items' grouped scans without building their values ([`VecPlan::quick`]): the number of kept
/// combinations (some `counted` item not blank, every one when none is counted), the candidates
/// (the kept combinations not after the `take`-th on that key, in order) and their key. Two
/// passes by shares on several threads, nothing stored per combination: the first counts the
/// kept ones and keeps each share's `take` best keys (a top-k with a threshold), whose `take`-th
/// bounds the candidates; the second lists them, in the blocks whose best key is not after it. `None` when some item's value is not one number
/// read so (another aggregation, an overflow, a NaN): the values are then built, as
/// `SUMMARIZECOLUMNS` builds them.
fn quick_top(
    plans: &[VecPlan],
    combos: &Combos,
    (counted, cond): (&[usize], Option<(&Kept, TextOrder)>),
    key: usize,
    n: f64,
    desc: bool,
) -> Option<(usize, Vec<u32>, TopKey)> {
    let q = Quicks::new(plans, combos, (counted, cond), key);
    // the key's kind: Currency units or whole numbers, else doubles (one kind per item: its scan's)
    if plans.get(key)?.in_units() {
        let read = |v: Quick| match v {
            Quick::Cur(x) | Quick::Whole(x) => Some((1u8, x)),
            Quick::Blank => Some((0, 0)),
            Quick::Num(_) => None,
        };
        let (len, cands, keys) = q.top(n, desc, &read, &|x: &(u8, i64), y: &(u8, i64)| x.cmp(y))?;
        Some((len, cands, TopKey::Int(keys)))
    } else {
        let read = |v: Quick| match v {
            Quick::Num(x) => Some((1u8, x)),
            Quick::Blank => Some((0, 0.0)),
            Quick::Cur(_) | Quick::Whole(_) => None,
        };
        let (len, cands, keys) = q.top(n, desc, &read, &cmp_f)?;
        Some((len, cands, TopKey::Float(keys)))
    }
}

/// Combinations whose best key [`quick_top`] keeps from its first pass to its second.
const TOP_BLOCK: usize = 64;

/// How the group of a combination is found in an item's scan.
enum GroupsOf<'a> {
    /// The groups of the combinations, in turn ([`VecPlan::listed`]).
    Known(&'a [u32]),
    /// The code of one column (its position, its codes).
    Column(usize, usize),
    /// [`VecPlan::group_of`].
    Plan,
}

/// The combinations of a grouping and the scans of its items, read by [`quick_top`].
struct Quicks<'a> {
    plans: &'a [VecPlan],
    /// How each plan's groups are found, and whether a value of its keeps the combination.
    groups: Vec<(GroupsOf<'a>, bool)>,
    /// Every combination is kept.
    all: bool,
    /// The condition on the items' values that keeps one.
    cond: Option<(&'a Kept, TextOrder)>,
    codes: &'a [u32],
    width: usize,
    len: usize,
    key: usize,
}

impl<'a> Quicks<'a> {
    fn new(
        plans: &'a [VecPlan],
        combos: &'a Combos,
        (counted, cond): (&[usize], Option<(&'a Kept, TextOrder)>),
        key: usize,
    ) -> Quicks<'a> {
        let group = |(i, p): (usize, &'a VecPlan)| {
            let of = match (p.listed(combos.numbers.as_ref()), p.one_column()) {
                (Some(groups), _) => GroupsOf::Known(groups),
                (None, Some((at, card))) => GroupsOf::Column(at, card),
                (None, None) => GroupsOf::Plan,
            };
            (of, counted.contains(&i))
        };
        Quicks {
            plans,
            groups: plans.iter().enumerate().map(group).collect(),
            all: counted.is_empty(),
            cond,
            codes: &combos.codes,
            width: combos.width,
            len: combos.len(),
            key,
        }
    }

    /// The kept combinations, in order, their values read from the scans and none built; `None` when a
    /// value is not read so.
    fn kept(&self) -> Option<Vec<u32>> {
        let blank = |_: Quick| Some(());
        let shares = par_shares(self.len);
        let chunk = self.len.div_ceil(shares).max(1);
        let lists = on_shares(shares, &|s| {
            let lo = s.saturating_mul(chunk).min(self.len);
            let mut out = Vec::new();
            for ci in lo..lo.saturating_add(chunk).min(self.len) {
                if self.key_of(ci, &blank)?.is_some() {
                    out.push(u32::try_from(ci).ok()?);
                }
            }
            Some(out)
        });
        Some(pool::joined(
            lists.into_iter().collect::<Option<Vec<Vec<u32>>>>()?,
        ))
    }

    /// The first key of combination `ci` as `read` gives it, `Some(None)` when the combination
    /// is not kept, `None` when a value is not read so.
    #[inline]
    fn key_of<T>(&self, ci: usize, read: &impl Fn(Quick) -> Option<T>) -> Option<Option<T>> {
        let at = ci.checked_mul(self.width)?;
        let combo = self.codes.get(at..at.checked_add(self.width)?)?;
        let mut keep = self.all;
        let mut key = None;
        let value = |p: &VecPlan, groups: &GroupsOf<'_>| {
            let g = match groups {
                GroupsOf::Known(groups) => groups.get(ci).map(|g| *g as usize),
                GroupsOf::Column(at, card) => combo.get(*at).map(|c| *c as usize).filter(|c| c < card),
                GroupsOf::Plan => p.group_of(combo),
            };
            p.quick(g)
        };
        for (i, (p, (groups, counted))) in self.plans.iter().zip(&self.groups).enumerate() {
            let v = value(p, groups)?;
            keep |= *counted && !matches!(v, Quick::Blank);
            if i == self.key {
                key = Some(v);
            }
        }
        if !keep {
            return Some(None);
        }
        if let Some((cond, lang)) = self.cond {
            // (an item's value read above is one again)
            let item = |i: usize| match (self.plans.get(i), self.groups.get(i)) {
                (Some(p), Some((groups, _))) => match value(p, groups) {
                    Some(Quick::Cur(x)) => V::Cur(x),
                    Some(Quick::Whole(x)) => V::whole(x),
                    Some(Quick::Num(x)) => V::Num(x),
                    Some(Quick::Blank) | None => V::Blank,
                },
                _ => V::Blank,
            };
            if !cond.holds(lang, &item)? {
                return Some(None);
            }
        }
        read(key.unwrap_or(Quick::Blank)).map(Some)
    }

    /// See [`quick_top`]: `cmp` orders the keys ascending.
    fn top<T: Copy + Send + Sync>(
        &self,
        n: f64,
        desc: bool,
        read: &(impl Fn(Quick) -> Option<T> + Sync),
        cmp: &(impl Fn(&T, &T) -> Ordering + Sync),
    ) -> Option<(usize, Vec<u32>, Vec<T>)> {
        let nc = self.len;
        let ord = |x: &T, y: &T| if desc { cmp(y, x) } else { cmp(x, y) };
        // at most this many rows are taken (`n` capped by the kept combinations, not known yet)
        let most = if n >= nc as f64 { nc } else { n as usize };
        let shares = par_shares(nc);
        let chunk = nc.div_ceil(shares).max(1);
        let rows = |s: usize| {
            let lo = s.saturating_mul(chunk).min(nc);
            (lo..lo.saturating_add(chunk).min(nc))
                .step_by(TOP_BLOCK)
                .map(move |at| at..at.saturating_add(TOP_BLOCK).min(lo.saturating_add(chunk)).min(nc))
        };
        // 1: each share's kept combinations and its `most` best keys
        let firsts = on_shares(shares, &|s| {
            let cap = most.saturating_mul(2).max(1);
            let mut buf: Vec<T> = Vec::with_capacity(cap.min(chunk));
            let mut worst: Option<T> = None;
            let mut kept = 0usize;
            // the best key of each block (`None`: no combination kept)
            let mut bests: Vec<Option<T>> = Vec::with_capacity(chunk.div_ceil(TOP_BLOCK));
            for block in rows(s) {
                let mut best: Option<T> = None;
                for ci in block {
                    let Some(k) = self.key_of(ci, read)? else {
                        continue;
                    };
                    kept = kept.saturating_add(1);
                    if best.as_ref().is_none_or(|b| ord(&k, b) == Ordering::Less) {
                        best = Some(k);
                    }
                    if most == 0 || worst.as_ref().is_some_and(|w| ord(&k, w) != Ordering::Less) {
                        continue;
                    }
                    buf.push(k);
                    if buf.len() >= cap && buf.len() > most {
                        buf.select_nth_unstable_by(most.saturating_sub(1), ord);
                        buf.truncate(most);
                        worst = buf.get(most.saturating_sub(1)).copied();
                    }
                }
                bests.push(best);
            }
            if buf.len() > most {
                buf.select_nth_unstable_by(most.saturating_sub(1), ord);
                buf.truncate(most);
            }
            Some((kept, buf, bests))
        });
        let mut len = 0usize;
        let mut best: Vec<T> = Vec::new();
        let mut bests: Vec<Vec<Option<T>>> = Vec::with_capacity(shares);
        for f in firsts {
            let (k, b, of_blocks) = f?;
            len = len.saturating_add(k);
            best.extend(b);
            bests.push(of_blocks);
        }
        // the bound: the `take`-th best key, unless every kept combination is a candidate
        let take = most.min(len);
        let thr = match take.checked_sub(1) {
            Some(at) if at < len.saturating_sub(1) && at < best.len() => {
                best.select_nth_unstable_by(at, ord);
                best.get(at).copied()
            }
            _ => None,
        };
        drop(best);
        // 2: the candidates of each share, in order
        let lists = on_shares(shares, &|s| {
            let (mut cands, mut keys) = (Vec::new(), Vec::new());
            let within = |k: &T| thr.as_ref().is_none_or(|t| ord(k, t) != Ordering::Greater);
            for (block, best) in rows(s).zip(bests.get(s)?) {
                if !best.as_ref().is_some_and(within) {
                    continue;
                }
                for ci in block {
                    let Some(k) = self.key_of(ci, read)? else {
                        continue;
                    };
                    if within(&k) {
                        cands.push(u32::try_from(ci).ok()?);
                        keys.push(k);
                    }
                }
            }
            Some((cands, keys))
        });
        let (mut cands, mut keys) = (Vec::new(), Vec::new());
        for l in lists {
            let (c, k) = l?;
            cands.extend(c);
            keys.extend(k);
        }
        Some((len, cands, keys))
    }
}

/// `TOPN`'s rows among `cands` (positions, in position order) for the order `cmp`: the `take`
/// first, with every row that ties with the last of them, sorted (ties by position).
pub(super) fn top_rows(
    mut cands: Vec<usize>,
    take: usize,
    cmp: &dyn Fn(usize, usize) -> Ordering,
) -> Vec<usize> {
    let Some(at) = take.checked_sub(1) else {
        return Vec::new();
    };
    if cands.is_empty() {
        return Vec::new();
    }
    let at = at.min(cands.len().saturating_sub(1));
    cands.select_nth_unstable_by(at, |a, b| cmp(*a, *b).then(a.cmp(b)));
    let Some(&last) = cands.get(at) else {
        return Vec::new();
    };
    cands.retain(|i| cmp(*i, last) != Ordering::Greater);
    cands.sort_unstable_by(|a, b| cmp(*a, *b).then(a.cmp(b)));
    cands
}

#[path = "preview_eval_topn_narrow.rs"]
pub(super) mod narrow;
use narrow::{Reads, few_to_order, first_by_groups, top_rows_by};

/// Most collation keys [`top_by`] holds for all the rows at once: past them each row compared makes
/// its own.
pub(super) const SHARED_KEYS: usize = limit(1 << 18, 64);

/// A row [`top_by`] compares: its place among the candidates, and the collation key of each of its
/// texts once made, unless all the rows' are together.
type Compared = (usize, Vec<OnceLock<Vec<u8>>>);

/// [`top_rows`] where some keys may be texts, whose comparison makes the collation key of both each
/// time: `at(row, k)` gives the row's `k`-th key and `descs` its direction, `k0` the first key when it
/// is typed. Each text's key is made once by the tasks that compare it, only where the keys before it
/// tie, and the rows are compared on the pool.
pub(super) fn top_by<'v>(
    lang: TextOrder,
    cands: Vec<usize>,
    take: usize,
    descs: &[bool],
    k0: Option<&TopKey>,
    at: impl Fn(usize, usize) -> &'v V + Sync,
) -> Vec<usize> {
    let typed = |k: usize| k0.filter(|_| k == 0);
    let first = |of: &dyn Fn(usize) -> Ordering| {
        for (k, desc) in descs.iter().enumerate() {
            let o = of(k);
            if o != Ordering::Equal {
                return if *desc { o.reverse() } else { o };
            }
        }
        Ordering::Equal
    };
    let (mut texts, mut nan) = (false, false);
    for k in (0..descs.len()).filter(|k| typed(*k).is_none()) {
        for r in &cands {
            match at(*r, k) {
                V::Text(_) => texts = true,
                // (equal to every number: no place among the others)
                V::Num(x) | V::Date(x) => nan |= x.is_nan(),
                _ => {}
            }
        }
    }
    if !texts || nan || take == 0 {
        return top_rows(cands, take, &|a, b| {
            first(&|k| match typed(k) {
                Some(k0) => k0.cmp_rows(a, b),
                None => sort_cmp(lang, at(a, k), at(b, k)),
            })
        });
    }
    let width = descs.len();
    let keys = cands.len().saturating_mul(width);
    // (one allocation, freed by one thread: the keys' own would have the threads wait for one another)
    let mut shared: Vec<OnceLock<Vec<u8>>> = Vec::new();
    if keys <= SHARED_KEYS {
        shared.resize_with(keys, OnceLock::new);
    }
    let of = |i: usize| -> Compared {
        let own = if shared.is_empty() { width } else { 0 };
        (i, vec![OnceLock::new(); own])
    };
    let text_key = |row: &'_ Compared, k: usize, text: &str, other: &dyn Fn(&[u8]) -> Ordering| {
        let made = row
            .1
            .get(k)
            .or_else(|| shared.get(row.0.checked_mul(width)?.checked_add(k)?));
        made.map_or(Ordering::Equal, |m| {
            other(m.once(|| {
                #[cfg(test)]
                super::ranks::TEXTS_KEYED.with(|n| n.set(n.get().saturating_add(1)));
                lang.sort_key_without_case(text)
            }))
        })
    };
    let row = |c: &Compared| cands.get(c.0).copied().unwrap_or(0);
    let cmp = |a: &Compared, b: &Compared| {
        let (x, y) = (row(a), row(b));
        first(&|k| match (typed(k), at(x, k), at(y, k)) {
            (Some(k0), ..) => k0.cmp_rows(x, y),
            (None, V::Text(s), V::Text(t)) => text_key(a, k, s, &|s| text_key(b, k, t, &|t| s.cmp(t))),
            (None, v, w) => sort_cmp(lang, v, w),
        })
    };
    if !shared.is_empty() && cands.len() <= BLOCK {
        let places = (0..cands.len()).collect();
        let picked = top_rows(places, take, &|a, b| cmp(&(a, Vec::new()), &(b, Vec::new())));
        return picked.into_iter().filter_map(|i| cands.get(i).copied()).collect();
    }
    let kept =
        super::super::sort::first(cands.len(), take, of, cmp).unwrap_or_else(|| (0..cands.len()).collect());
    let of = |i: usize| of(kept.get(i).copied().unwrap_or(0));
    let order = super::super::sort::ordered(kept.len(), of, cmp);
    let ties = super::super::sort::ties(&order, |i, _| of(i), cmp);
    let more = ties.iter().skip(take).take_while(|t| **t).count();
    let len = take.saturating_add(more).min(order.len());
    let sorted = order.into_iter().take(len);
    let place = |i: u32| cands.get(*kept.get(i as usize)?).copied();
    sorted.filter_map(place).collect()
}

/// The place of each of `codes` (codes of `d`, repeated or not) in the order [`sort_cmp`] gives their
/// values, equal values having one. `None`: a value has no place among the others (a NaN).
fn turns_by_code(lang: TextOrder, d: &ColData, codes: &[u32]) -> Option<TopKey> {
    let mut met = codes.to_vec();
    pool::sort(&mut met);
    met.dedup();
    d.values.ready();
    let shares = met.len().div_ceil(BLOCK);
    let read = |s: usize| -> Vec<V> {
        let from = s.saturating_mul(BLOCK);
        let of = met
            .get(from..from.saturating_add(BLOCK).min(met.len()))
            .unwrap_or(&[]);
        of.iter()
            .map(|c| d.values.with(*c as usize, V::of_cell))
            .collect()
    };
    let mut vals: Vec<V> = Vec::with_capacity(met.len());
    vals.extend(on_shares(shares, &read).into_iter().flatten());
    if vals
        .iter()
        .any(|v| matches!(v, V::Num(x) | V::Date(x) if x.is_nan()))
    {
        return None;
    }
    let at = |i: usize| vals.get(i).unwrap_or(&V::Blank);
    let key = match TopKey::read(met.len(), at) {
        Some(key) => key,
        None => {
            let all: Vec<usize> = (0..met.len()).collect();
            let mut turns = vec![(0u8, 0i64); met.len()];
            let mut n = 0i64;
            for (i, other) in in_order(lang, &all, false, at) {
                n = n.saturating_add(i64::from(other));
                if let Some(t) = turns.get_mut(i) {
                    t.1 = n;
                }
            }
            TopKey::Int(turns)
        }
    };
    let place = |c: &u32| met.binary_search(c).unwrap_or(usize::MAX);
    Some(key.at(&codes.iter().map(place).collect::<Vec<usize>>()))
}

/// The functions whose groups [`Engine::top_n_grouping`] reads.
fn groups_rows(name: &str) -> bool {
    ["SUMMARIZECOLUMNS", "SUMMARIZE", "ADDCOLUMNS"]
        .iter()
        .any(|f| name.eq_ignore_ascii_case(f))
}

/// The grouping `e` is, or whose rows it filters by their values, with that condition.
fn grouping_of(e: &Expr) -> Option<(&Expr, Option<&Expr>)> {
    let Expr::Call { name, args, .. } = e else {
        return None;
    };
    if groups_rows(name) {
        return Some((e, None));
    }
    match args.as_slice() {
        [Some(of @ Expr::Call { name: of_name, .. }), Some(cond)]
            if name.eq_ignore_ascii_case("FILTER") && of_name.eq_ignore_ascii_case("SUMMARIZECOLUMNS") =>
        {
            Some((of, Some(cond)))
        }
        _ => None,
    }
}

/// Whether a variable of the query defined as `e` is evaluated on first use: a `TOPN` over a grouping
/// builds only the rows it keeps, and a `FILTER` used as a filter can be read from codes without
/// its table.
pub(in crate::preview) fn waits(e: &Expr) -> bool {
    let Expr::Call { name, args, .. } = e else {
        return false;
    };
    let of = |f: &str| name.eq_ignore_ascii_case(f);
    of("FILTER")
        || of("SUMMARIZECOLUMNS")
        || of("SUMMARIZE")
        || (of("ADDCOLUMNS")
            && matches!(arg(args, 0), Some(Expr::Call { name, .. }) if name.eq_ignore_ascii_case("SUMMARIZE")))
        || lists(e)
}

/// Whether `e` is a list of rows of which a page may be all that is read: a `TOPN`, or the columns made of
/// other rows (`preview_eval_rowpage.rs`).
pub(super) fn lists(e: &Expr) -> bool {
    let of = ["TOPN", "SELECTCOLUMNS", "ADDCOLUMNS"];
    matches!(e, Expr::Call { name, .. } if of.iter().any(|f| name.eq_ignore_ascii_case(f)))
}

/// The turn of each code of `head` ([`first_codes`]: the values of a column in order) that some group has,
/// equal values having one, until `take` groups are met (`groups_of`: how many have each code); `None`:
/// the head ends before.
fn turns_of(head: &Head, groups_of: &[u32], take: usize) -> Option<HashMap<u32, i64>> {
    let mut turns = HashMap::new();
    let (mut groups, mut n) = (0usize, 0i64);
    for (code, other) in head.codes.iter() {
        if *other {
            if groups >= take {
                return Some(turns);
            }
            n = n.saturating_add(1);
        }
        let of = groups_of.get(*code as usize).map_or(0, |n| *n as usize);
        if of > 0 {
            groups = groups.saturating_add(of);
            turns.insert(*code, n);
        }
    }
    (groups >= take).then_some(turns)
}

/// No turn: a value none of the first groups has.
const NO_TURN: i64 = i64::MIN;

/// The groups among `kept` that are not after the `take`-th by the value of one of their columns,
/// in order, with that key (for texts, their turn): the column holds `values`, `code` is a group's
/// code there. The values are compared once each, however many groups have them.
fn first_by_code(
    lang: TextOrder,
    kept: &[u32],
    data: Option<&ColData>,
    code: impl Fn(u32) -> Option<u32> + Sync,
    take: usize,
    desc: bool,
) -> (Vec<u32>, Option<TopKey>) {
    let values = data.map(|d| &d.values);
    let given = |i: usize| kept.get(i).and_then(|ci| code(*ci)).unwrap_or(0);
    // (read once and kept where several threads look them up)
    let codes = match finer_shares(kept.len()) {
        1 => Vec::new(),
        _ => pool::table(kept.len(), given),
    };
    let code = |i: usize| codes.get(i).copied().unwrap_or_else(|| given(i)) as usize;
    let mut groups_of = vec![0u32; values.map_or(0, Values::len).max(1)];
    for i in 0..kept.len() {
        if let Some(n) = groups_of.get_mut(code(i)) {
            *n = n.saturating_add(1);
        }
    }
    // the groups `some` gives a key, in order, with it
    let kept_with = |some: &(dyn Fn(usize) -> Option<i64> + Sync)| -> (Vec<u32>, Vec<i64>) {
        let shares = finer_shares(kept.len());
        let chunk = kept.len().div_ceil(shares).max(1);
        let lists = on_shares(kept.len().div_ceil(chunk), &|s| {
            let from = s.saturating_mul(chunk);
            let of = || {
                let of = (from..).zip(kept.iter().skip(from).take(chunk));
                of.filter_map(|(i, ci)| Some((*ci, some(i)?)))
            };
            // (counted first: a list that grows is copied over and over)
            let n = of().count();
            let (mut cands, mut keys) = (Vec::with_capacity(n), Vec::with_capacity(n));
            for (ci, key) in of() {
                cands.push(ci);
                keys.push(key);
            }
            (cands, keys)
        });
        let (cands, keys): (Vec<Vec<u32>>, Vec<Vec<i64>>) = lists.into_iter().unzip();
        (pool::joined(cands), pool::joined(keys))
    };
    // the column's own first texts, which every query finds where the one before left them
    if let Some(d) = data
        && let Some(head) = first_codes(lang, d, take, kept.len(), desc)
        && let Some(turns) = turns_of(&head, &groups_of, take)
    {
        #[cfg(test)]
        super::ranks::read_head();
        let mut turn_of = vec![NO_TURN; groups_of.len()];
        for (c, n) in turns {
            if let Some(t) = turn_of.get_mut(c as usize) {
                *t = if desc { n.saturating_neg() } else { n };
            }
        }
        let turn = |i: usize| turn_of.get(code(i)).copied().filter(|t| *t != NO_TURN);
        let (cands, turns) = kept_with(&turn);
        let keys = pool::table(turns.len(), |i| (0u8, turns.get(i).copied().unwrap_or(0)));
        return (cands, Some(TopKey::Int(keys)));
    }
    let met: Vec<usize> = (0..groups_of.len())
        .filter(|c| groups_of.get(*c).is_some_and(|n| *n > 0))
        .collect();
    // a text of the file is decoded where it is read (the file is read by this thread, which
    // reserves it)
    if let Some(v) = values {
        v.ready();
    }
    let value = |c: &usize| values.map_or(V::Blank, |v| v.with(*c, V::of_cell));
    let parts: Vec<&[usize]> = met.chunks(BLOCK).collect();
    let read = |p: usize| {
        parts
            .get(p)
            .map_or_else(Vec::new, |c| c.iter().map(value).collect())
    };
    let vals: Vec<V> = on_shares(parts.len(), &read).into_iter().flatten().collect();
    // (equal to every number: no place among the others)
    if vals
        .iter()
        .any(|v| matches!(v, V::Num(x) | V::Date(x) if x.is_nan()))
    {
        return (kept.to_vec(), None);
    }
    let at = |i: usize| vals.get(i).unwrap_or(&V::Blank);
    // (each value has a group at least: those of the first `take` groups are among as many values)
    let most = take.min(met.len());
    let (order, key): (Vec<(usize, bool)>, _) = match TopKey::read(met.len(), at) {
        Some(k) => {
            let by = |a: usize, b: usize| {
                let o = k.cmp_rows(a, b);
                if desc { o.reverse() } else { o }
            };
            let mut order = k.candidates(most, desc);
            order.sort_by(|a, b| by(*a, *b));
            let other = |j: usize| match (j.checked_sub(1).and_then(|i| order.get(i)), order.get(j)) {
                (Some(a), Some(b)) => by(*a, *b) != Ordering::Equal,
                _ => true,
            };
            let other: Vec<bool> = (0..order.len()).map(other).collect();
            (order.into_iter().zip(other).collect(), Some(k))
        }
        None => {
            let some =
                first_texts(lang, met.len(), most, desc, at).unwrap_or_else(|| (0..met.len()).collect());
            (in_order(lang, &some, desc, at), None)
        }
    };
    // the place in `met` of each code kept, and in the order of the texts
    let mut place = vec![usize::MAX; groups_of.len()];
    let mut turn = vec![(0u8, 0i64); if key.is_some() { 0 } else { met.len() }];
    let (mut groups, mut n) = (0usize, 0i64);
    for (i, other) in order {
        if other && groups >= take {
            break;
        }
        n = n.saturating_add(i64::from(other));
        if let Some(t) = turn.get_mut(i) {
            t.1 = if desc { n.saturating_neg() } else { n };
        }
        if let Some(c) = met.get(i) {
            groups = groups.saturating_add(groups_of.get(*c).map_or(0, |n| *n as usize));
            if let Some(p) = place.get_mut(*c) {
                *p = i;
            }
        }
    }
    let key = key.unwrap_or(TopKey::Int(turn));
    // (`usize::MAX`: not kept. It fits an `i64` where sizes have 32 bits)
    let kept_place = |i: usize| place.get(code(i)).copied().filter(|p| *p != usize::MAX);
    let (cands, places) = kept_with(&|i| i64::try_from(kept_place(i)?).ok());
    let place = |i: usize| places.get(i).and_then(|p| usize::try_from(*p).ok());
    let k0 = key.at(&pool::table(cands.len(), |i| place(i).unwrap_or(usize::MAX)));
    (cands, Some(k0))
}

impl Engine<'_, '_> {
    /// [`first_by_code`] of the combinations `kept` of `combos` by their column `gi` (`data`: the columns).
    pub(super) fn first_groups(
        &self,
        kept: &[u32],
        combos: &Combos,
        gi: usize,
        data: &[Arc<ColData>],
        take: usize,
        desc: bool,
    ) -> (Vec<u32>, Option<TopKey>) {
        let (codes, width) = (&combos.codes, combos.width);
        let code = |ci: u32| {
            codes
                .get((ci as usize).checked_mul(width)?.checked_add(gi)?)
                .copied()
        };
        first_by_code(self.lang, kept, data.get(gi).map(|d| &**d), code, take, desc)
    }

    /// `TOPN(n, SUMMARIZECOLUMNS(…), keys…)` without building every group's row, when the
    /// grouping has only group-by columns, filter tables and items that are one aggregation each
    /// (computed by grouped scans), and every key is one of its items (`[name]`) or group-by
    /// columns (`T[c]`). The grouping may come through a variable defined by the query and not
    /// evaluated yet (Desktop's `VAR __DS0Core = SUMMARIZECOLUMNS(…)`). Also over `SUMMARIZE(T, D[c],
    /// …)`, the rows of a table by its columns or related ones, with the measures `ADDCOLUMNS` adds.
    /// `None`: another shape, or the grouping is already kept (the generic path reads it).
    pub(super) fn top_n_grouping(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
        exact: bool,
    ) -> Result<Option<(Tab, usize)>, Fail> {
        if self.store.is_none()
            || keys_of.is_empty()
            || n.partial_cmp(&1.0).is_none_or(|o| o == Ordering::Less)
        {
            return Ok(None);
        }
        match source {
            Expr::Call { .. } if grouping_of(source).is_some() => {
                self.grouping_top(n, source, keys_of, s, exact, Reads::Likely)
            }
            Expr::Name { name, .. } => {
                let lower = name.to_lowercase();
                let Some((_, Bind::L(l))) = s.env.iter().rev().find(|(x, _)| *x == lower) else {
                    return Ok(None);
                };
                let l = Rc::clone(l);
                if l.cell.get().is_some() || grouping_of(&l.expr).is_none() {
                    return Ok(None);
                }
                // evaluated where the variable is defined: the query's top level
                let fc = FCtx::default();
                let scope = Scope {
                    fc: &fc,
                    rc: &[],
                    env: &l.env,
                    depth: 0,
                    mdepth: 0,
                };
                let saved = self.take_dynamic();
                let r = self.grouping_top(n, &l.expr, keys_of, &scope, exact, Reads::Likely);
                self.restore_dynamic(saved);
                r
            }
            _ => Ok(None),
        }
    }

    fn grouping_top(
        &mut self,
        n: f64,
        source: &Expr,
        keys_of: &[(&Expr, bool)],
        s: &Scope,
        exact: bool,
        reads: Reads,
    ) -> Result<Option<(Tab, usize)>, Fail> {
        // (with its condition: what is asked again when the first values are not enough)
        let whole = source;
        let Some((source, cond)) = grouping_of(source) else {
            return Ok(None);
        };
        let Expr::Call { name, args, .. } = source else {
            return Ok(None);
        };
        if exact && cond.is_some() {
            return Ok(None);
        }
        let up = name.to_ascii_uppercase();
        let f = up.as_str();
        if let Some(k) = self.table_cache_key(f, args, s)?
            && self.cached_table(&k)?.is_some()
        {
            return Ok(None);
        }
        // the shape: group-by columns, filter tables, then names and aggregations
        let mut groups: Vec<ColId> = Vec::new();
        let mut filters: Vec<Option<Expr>> = vec![None];
        let mut i = 0usize;
        // or a table and columns its rows give, and the measures `ADDCOLUMNS` adds to them
        let mut rows_of = None;
        let added = f == "ADDCOLUMNS";
        if added || f == "SUMMARIZE" {
            let rows = if added { arg(args, 0) } else { Some(source) };
            let found = match rows {
                Some(rows) if s.rc.is_empty() => self.summarized(rows, s)?,
                _ => None,
            };
            let Some((t, cols)) = found else {
                return Ok(None);
            };
            (rows_of, groups) = (Some(t), cols);
            i = if added { 1 } else { args.len() };
        }
        while let Some(a) = arg(args, i) {
            match a {
                Expr::Str { .. } => break,
                Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_none() => {
                    let Ok(c) = self.col_arg(a, &[], f) else {
                        return Ok(None);
                    };
                    if groups.contains(&c) {
                        return Ok(None);
                    }
                    groups.push(c);
                }
                other if !is_grouping_modifier(other) && self.is_table_expr(other, s.env) => {
                    filters.push(Some(other.clone()));
                }
                _ => return Ok(None),
            }
            i = i.saturating_add(1);
        }
        let Ok(items) = pairs(args, i, f) else {
            return Ok(None);
        };
        if groups.is_empty() {
            return Ok(None);
        }
        // (another expression than a measure reads the row, without a context of its own)
        if added && !items.iter().all(|(_, e)| matches!(e, Expr::Column { .. })) {
            return Ok(None);
        }
        let names: Vec<&str> = items.iter().map(|(n, _)| n.as_str()).collect();
        let cond = match cond.map(|c| Kept::of(c, &names, 0)) {
            Some(None) => return Ok(None),
            Some(k) => k,
            None => None,
        };
        // every item one aggregation (`IGNORE` noted: it does not decide which rows stay)
        let mut direct = Vec::with_capacity(items.len());
        let mut ignored = Vec::with_capacity(items.len());
        for (_, e) in &items {
            let (e, ig) = match e {
                Expr::Call { name, args: ia, .. } if name.eq_ignore_ascii_case("IGNORE") => {
                    match arg(ia, 0) {
                        Some(x) => (x, true),
                        None => return Ok(None),
                    }
                }
                // (`ADDCOLUMNS` keeps the rows without a value)
                other => (*other, added),
            };
            let Some(d) = self.direct_agg(e, s.env, 0) else {
                return Ok(None);
            };
            direct.push(d);
            ignored.push(ig);
        }
        let mut cols: Vec<TCol> = groups.iter().map(|c| TCol::of(*c)).collect();
        for (nm, e) in &items {
            cols.push(TCol::named(nm.clone(), self.static_type(e, 0)));
        }
        if self.check_names(&cols, f).is_err() {
            return Ok(None);
        }
        // the keys: items by name, or group-by columns
        let mut keys: Vec<(KeyAt, bool)> = Vec::with_capacity(keys_of.len());
        for (e, desc) in keys_of {
            let Expr::Column {
                table,
                name,
                variation: None,
                ..
            } = e
            else {
                return Ok(None);
            };
            let at = match table {
                None => {
                    // `[name]` reads the first column of that name; group-by columns come first
                    let pos = cols
                        .iter()
                        .position(|c| self.tcol_name(c).eq_ignore_ascii_case(name));
                    match pos.and_then(|p| p.checked_sub(groups.len())) {
                        Some(ii) => KeyAt::Item(ii),
                        None => return Ok(None),
                    }
                }
                Some(tn) => {
                    if self.measure_def(Some(tn), name).is_some() {
                        return Ok(None);
                    }
                    let Some(c) = self.col_id(tn, name) else {
                        return Ok(None);
                    };
                    match groups.iter().position(|g| *g == c) {
                        Some(gi) => KeyAt::Group(gi),
                        None => return Ok(None),
                    }
                }
            };
            keys.push((at, *desc));
        }
        let scope = Scope { rc: &[], ..*s };
        let fc = if filters.len() > 1 {
            self.calc_ctx(&filters, &scope)?
        } else {
            s.fc.child()
        };
        // the groups SUMMARIZECOLUMNS keeps: some item not under IGNORE is not blank (all, when
        // every item is under IGNORE)
        let counted: Vec<usize> = (0..direct.len())
            .filter(|ii| !ignored.get(*ii).copied().unwrap_or(false))
            .collect();
        // the first values of the first key alone, when there are many groups
        let narrowed = match exact || rows_of.is_some() || groups.len() < 2 || self.led.is_some() {
            true => None,
            false => {
                let items: Vec<(Agg, ColId)> =
                    counted.iter().filter_map(|ii| direct.get(*ii).copied()).collect();
                self.narrowed_groups(n, &fc, &groups, &items, &keys, reads)?
            }
        };
        let (narrowed, values_read) = narrowed.unzip();
        let back = self.shadow.then(|| std::rc::Rc::new(self.back_of(&fc)));
        let mut fc = narrowed.unwrap_or(fc);
        if back.is_some() {
            fc.back = back;
        }
        // the groups and one value per group and item, as SUMMARIZECOLUMNS computes them
        let saved = std::mem::replace(&mut self.group_cols, groups.clone());
        let computed = (|| -> Result<Option<Computed>, Fail> {
            let values = counted.iter().filter_map(|ii| direct.get(*ii));
            let values = values.map(|(agg, c)| super::storage::cells::CellItem::Agg(*agg, *c));
            let behind = match counted.is_empty() {
                true => None,
                false => self.rows_behind(values, s.env, &fc, &groups),
            };
            let combos = match rows_of {
                Some(t) => match self.rows_combos(t, &fc, &groups)? {
                    Some(c) => c,
                    None => return Ok(None),
                },
                None => self.listing(!direct.is_empty(), |eng| {
                    eng.combos(&fc, &groups, super::Narrowed::Own, behind.as_deref())
                })?,
            };
            // the context of a value: a row's own replaces the filters on its columns
            let mut values_fc = fc.child();
            if added {
                self.remove_cols(&mut values_fc.filters, &groups.iter().copied().collect())?;
            }
            self.prefetch_sums(&direct, &values_fc, &groups)?;
            let nc = combos.len();
            // the values, the kept positions and the first key of every group
            let per = std::mem::size_of::<V>()
                .saturating_mul(direct.len())
                .saturating_add(4 + 16);
            let pick = Pick {
                n,
                direct: &direct,
                counted: &counted,
                groups: &groups,
                keys: &keys,
                width: cols.len(),
                exact,
            };
            let blocks = rows_of.is_none() && cond.is_none();
            // an exact cut keeps only its rows: block by block under a cap, whatever the room
            if blocks && self.mem.on() && (exact || nc.saturating_mul(per) > self.mem.room()) {
                // over what the query's cap leaves: block by block, keeping only candidates
                return Ok(self.grouping_top_blocks(&pick, &combos, &fc)?.map(Computed::Done));
            }
            let nv = direct.len();
            let refused = self.mem.refused;
            let whole = (|| -> Result<Option<Charged>, Fail> {
                let charge = self.charge_bytes(
                    &move || {
                        format!("the {nv} value columns of a grouping of {nc} combinations under TOPN()")
                    },
                    nc.saturating_mul(per),
                )?;
                let mut plans = Vec::with_capacity(direct.len());
                self.scan_sums_first(&direct, &values_fc, &groups);
                for (agg, c) in &direct {
                    match self.vector_plan(*agg, *c, &values_fc, &groups)? {
                        Some(p) => plans.push(p),
                        None => return Ok(None),
                    }
                }
                Ok(Some((plans, charge)))
            })();
            match whole {
                Ok(Some((plans, charge))) => Ok(Some(Computed::Whole(combos, plans, charge))),
                Ok(None) => Ok(None),
                // the values fit, not with the grouped scans that compute them: block by block
                Err(_) if self.mem.refused > refused && blocks => {
                    self.mem.refused = refused;
                    Ok(self.grouping_top_blocks(&pick, &combos, &fc)?.map(Computed::Done))
                }
                Err(e) => Err(e),
            }
        })();
        self.group_cols = saved;
        let (combos, plans, _charge) = match computed? {
            None => return Ok(None),
            Some(Computed::Done((rows, len))) => {
                #[cfg(test)]
                GROUPING_TOPS.with(|c| c.set(c.get().saturating_add(1)));
                return Ok(Some((Tab::tuples(cols, rows), len)));
            }
            Some(Computed::Whole(c, p, ch)) => (c, p, ch),
        };
        let first = keys.first().copied();
        let asked = (counted.as_slice(), cond.as_ref().map(|k| (k, self.lang)));
        let gdata = groups
            .iter()
            .map(|c| self.col(*c))
            .collect::<Result<Vec<_>, _>>()?;
        let group_value = |gi: usize, ci: usize| -> V {
            match (gdata.get(gi), combos.get(ci).and_then(|cb| cb.get(gi))) {
                (Some(d), Some(code)) => V::of_code(&d.values, *code),
                _ => V::Blank,
            }
        };
        // the kept groups' count, the candidates (combinations not after the `take`-th on the
        // first key, in order) and their first key: when that key is an item, in two passes that
        // read the items' values from their scans without building them
        let quick = match first {
            Some((KeyAt::Item(ii), desc)) => {
                for _ in &plans {
                    self.tick(combos.len())?;
                }
                quick_top(&plans, &combos, asked, ii, n, desc).map(|(len, cands, k0)| (len, cands, Some(k0)))
            }
            _ => None,
        };
        // by a grouping column: the kept groups are listed without building the values, and the
        // candidates found by the values of the keys
        let by_groups = match first {
            Some((KeyAt::Group(_), _)) => {
                self.tick(combos.len())?;
                let kept = Quicks::new(&plans, &combos, asked, usize::MAX).kept();
                kept.map(|kept| {
                    let len = kept.len();
                    let take = if n >= len as f64 { len } else { n as usize };
                    (
                        len,
                        first_by_groups(self.lang, kept, &combos, &gdata, &keys, take),
                    )
                })
            }
            _ => None,
        };
        let mut turns = None;
        let (len, cands, k0, vectors) = match quick {
            Some((len, cands, k0)) => {
                #[cfg(test)]
                QUICK_TOPS.with(|c| c.set(c.get().saturating_add(1)));
                (len, cands, k0, None)
            }
            None if let Some((len, (cands, own))) = by_groups => {
                #[cfg(test)]
                QUICK_TOPS.with(|c| c.set(c.get().saturating_add(1)));
                turns = own;
                (len, cands, None, None)
            }
            None => {
                // every group's values, as SUMMARIZECOLUMNS builds them
                let mut vectors = Vec::with_capacity(plans.len());
                for plan in &plans {
                    vectors.push(self.plan_values(plan, &combos)?);
                }
                let item = |ii: usize, ci: usize| -> &V {
                    vectors
                        .get(ii)
                        .and_then(|v: &Vec<V>| v.get(ci))
                        .unwrap_or(&V::Blank)
                };
                let lang = self.lang;
                let holds = |k: &Kept, ci: usize| k.holds(lang, &|ii: usize| item(ii, ci).clone());
                // (a value that compares with no number: the rows are built, and the condition says why)
                if let Some(k) = &cond
                    && (0..combos.len()).any(|ci| holds(k, ci).is_none())
                {
                    return Ok(None);
                }
                let kept: Vec<u32> = (0..combos.len())
                    .filter(|ci| counted.is_empty() || counted.iter().any(|ii| !item(*ii, *ci).is_blank()))
                    .filter(|ci| cond.as_ref().is_none_or(|k| holds(k, *ci) == Some(true)))
                    .filter_map(|ci| u32::try_from(ci).ok())
                    .collect();
                let len = kept.len();
                let take = if n >= len as f64 { len } else { n as usize };
                let kept_at = |p: usize| kept.get(p).map_or(usize::MAX, |ci| *ci as usize);
                // the first key once for every kept group: its `take`-th value bounds the
                // candidates
                let (cands, k0) = match first {
                    Some((KeyAt::Item(ii), desc)) => {
                        let key = TopKey::read(len, |p| item(ii, kept_at(p)));
                        let at = match &key {
                            Some(k) => k.candidates(take, desc),
                            None => (0..len).collect(),
                        };
                        let cands = at.iter().filter_map(|p| kept.get(*p).copied()).collect();
                        (cands, key.map(|k| k.at(&at)))
                    }
                    Some((KeyAt::Group(gi), desc)) => {
                        self.first_groups(&kept, &combos, gi, &gdata, take, desc)
                    }
                    None => (kept, None),
                };
                (len, cands, k0, Some(vectors))
            }
        };
        // the first values of the first key have fewer groups than thought
        if let Some(values) = values_read
            && n > len as f64
        {
            return self.grouping_top(n, whole, keys_of, s, exact, reads.more(values, len, n));
        }
        let take = if n >= len as f64 { len } else { n as usize };
        let cand = |j: usize| cands.get(j).map_or(usize::MAX, |ci| *ci as usize);
        // the items' values of the candidates, read from their scans when none was built
        let nk = cands.len();
        let read = if vectors.is_some() { 0 } else { plans.len() };
        let _mini_charge = self.charge_bytes(
            &move || format!("the sort keys of {nk} TOPN() candidates"),
            nk.saturating_mul(super::mem::row_bytes(keys.len().saturating_add(read))),
        )?;
        let mut vals: Vec<Vec<V>> = Vec::with_capacity(if read > 0 { nk } else { 0 });
        if read > 0 {
            for j in 0..nk {
                let mut r = Vec::with_capacity(plans.len());
                for plan in &plans {
                    let g = plan.group_at(&combos, cand(j));
                    r.push(self.plan_value(plan, g)?);
                }
                vals.push(r);
            }
        }
        // item `ii` of candidate `j`
        let item_value = |ii: usize, j: usize| -> &V {
            match &vectors {
                Some(v) => v.get(ii).and_then(|v| v.get(cand(j))).unwrap_or(&V::Blank),
                None => vals.get(j).and_then(|r| r.get(ii)).unwrap_or(&V::Blank),
            }
        };
        // every key of the candidates, then the exact selection among them: a grouping column's by the
        // order of its values, each compared once however many candidates have it
        let lang = self.lang;
        // (the numbers the first key's texts were given sort as they do)
        let by_turns = turns.is_some();
        let k0 = k0.or_else(|| Some(TopKey::Int(turns.take()?.into_iter().map(|t| (0, t)).collect())));
        let texts = self.texts_compared(nk, keys.len());
        // (made when two candidates tie on the keys before it)
        let made: Vec<OnceCell<(Option<TopKey>, Vec<V>)>> = keys.iter().map(|_| OnceCell::new()).collect();
        let make = |at: &KeyAt| -> (Option<TopKey>, Vec<V>) {
            match at {
                KeyAt::Item(ii) => match TopKey::read(nk, |j| item_value(*ii, j)) {
                    Some(key) => (Some(key), Vec::new()),
                    None => (None, (0..nk).map(|j| item_value(*ii, j).clone()).collect()),
                },
                KeyAt::Group(gi) => {
                    let code = |ci: &u32| combos.get(*ci as usize).and_then(|c| c.get(*gi)).copied();
                    let codes: Vec<u32> = cands.iter().map(|ci| code(ci).unwrap_or(0)).collect();
                    let many = gdata.get(*gi).filter(|_| nk > BLOCK);
                    match many.and_then(|d| turns_by_code(lang, d, &codes)) {
                        Some(key) => (Some(key), Vec::new()),
                        None => (None, (0..nk).map(|j| group_value(*gi, cand(j))).collect()),
                    }
                }
            }
        };
        let blank = V::Blank;
        let cmp = |a: usize, b: usize| -> Ordering {
            for (k, (at, desc)) in keys.iter().enumerate() {
                let o = match (&k0, k) {
                    (Some(k0), 0) => k0.cmp_rows(a, b),
                    _ => match made.get(k).map(|m| m.get_or_init(|| make(at))) {
                        Some((Some(key), _)) => key.cmp_rows(a, b),
                        Some((None, v)) => texts.compare(
                            k,
                            (a, v.get(a).unwrap_or(&blank)),
                            (b, v.get(b).unwrap_or(&blank)),
                        ),
                        None => Ordering::Equal,
                    },
                };
                let o = if *desc { o.reverse() } else { o };
                if o != Ordering::Equal {
                    return o;
                }
            }
            Ordering::Equal
        };
        let desc: Vec<bool> = keys.iter().map(|(_, desc)| *desc).collect();
        let picked = if few_to_order(nk, take) {
            let first = match &k0 {
                Some(TopKey::Int(t)) if by_turns => Some(t),
                _ => None,
            };
            let mini: Vec<Vec<V>> = (0..nk)
                .map(|j| {
                    let value = |(k, (at, _)): (usize, &(KeyAt, bool))| match (first, at) {
                        (Some(t), _) if k == 0 => t.get(j).map_or(V::Blank, |(_, t)| V::Num(*t as f64)),
                        (_, KeyAt::Item(ii)) => item_value(*ii, j).clone(),
                        (_, KeyAt::Group(gi)) => group_value(*gi, cand(j)),
                    };
                    keys.iter().enumerate().map(value).collect()
                })
                .collect();
            let at = |j: usize, k: usize| mini.get(j).and_then(|r| r.get(k)).unwrap_or(&blank);
            top_rows_by(lang, (0..nk).collect(), take, &desc, &at, &cmp)
        } else {
            top_rows((0..nk).collect(), take, &cmp)
        };
        // only the kept rows are built
        let mut rows = Vec::with_capacity(picked.len());
        for j in picked {
            let ci = cand(j);
            let mut row = Vec::with_capacity(cols.len());
            for gi in 0..groups.len() {
                row.push(group_value(gi, ci));
            }
            for ii in 0..direct.len() {
                row.push(item_value(ii, j).clone());
            }
            rows.push(row);
        }
        #[cfg(test)]
        GROUPING_TOPS.with(|c| c.set(c.get().saturating_add(1)));
        Ok(Some((Tab::tuples(cols, rows), len)))
    }

    /// Makes the scans of the sums that count the rows another of `direct` counts, which are then found again in
    /// their turn, as is an error ([`Engine::items_first`]).
    fn scan_sums_first(&mut self, direct: &[(Agg, ColId)], fc: &FCtx, groups: &[ColId]) {
        let items: Vec<_> = direct
            .iter()
            .map(|(agg, c)| Some(super::storage::cells::CellItem::Agg(*agg, *c)))
            .collect();
        for i in self.items_first(&items) {
            if let Some((agg, c)) = direct.get(i) {
                let refused = self.mem.refused;
                let _ = self.vector_plan(*agg, *c, fc, groups);
                self.mem.refused = refused;
            }
        }
    }

    /// [`Engine::grouping_top`] when the values of every group would not fit in what the query's
    /// memory cap leaves: the groups go by blocks, each block's values read from the grouped
    /// scans (computed once, held for the whole loop), and only the candidates are kept: the
    /// groups not after the worst of the best `take` seen so far on every key (a bounded heap;
    /// with `exact`, the position breaks ties, so exactly `take` rows come out). That bound only
    /// gets stricter, so a group it rules out is never in the result; the candidates are pruned as
    /// they grow. The final selection is the whole path's (every key, ties by position), so the
    /// rows are the same. Returns the rows and the number of kept groups.
    ///
    /// When the grouped scans' states for every group do not fit either, the groups are scanned a
    /// range at a time ([`Engine::grouping_top_ranges`]) and offered to the same heap.
    fn grouping_top_blocks(
        &mut self,
        pick: &Pick<'_>,
        combos: &Combos,
        fc: &FCtx,
    ) -> Result<Option<Picked>, Fail> {
        let nc = combos.len();
        let ng = pick.groups.len();
        if pick.keys.is_empty() {
            return Ok(None);
        }
        let refused = self.mem.refused;
        let mut plans = Vec::with_capacity(pick.direct.len());
        let mut over: Option<Fail> = None;
        // tests: by ranges whatever the room
        #[cfg(test)]
        if TEST_RANGE_LEN.with(std::cell::Cell::get).is_some() {
            over = Some(Fail::Unsupported("ranges forced by a test".into()));
        }
        if over.is_none() {
            self.scan_sums_first(pick.direct, fc, pick.groups);
        }
        for (agg, c) in pick
            .direct
            .iter()
            .take(if over.is_some() { 0 } else { usize::MAX })
        {
            match self.vector_plan(*agg, *c, fc, pick.groups) {
                Ok(Some(p)) => plans.push(p),
                Ok(None) => return Ok(None),
                // the states of every group do not fit: by ranges of groups
                Err(e) if self.mem.on() && self.mem.refused > refused => {
                    over = Some(e);
                    break;
                }
                Err(e) => return Err(e),
            }
        }
        let gdata = pick
            .groups
            .iter()
            .map(|c| self.col(*c))
            .collect::<Result<Vec<_>, _>>()?;
        let take = if pick.n >= nc as f64 { nc } else { pick.n as usize };
        let mut sel = TopSel::new(self, pick, take)?;
        if let Some(e) = over {
            drop(plans);
            let counted = self.mem.refused;
            self.mem.refused = refused;
            if !self.grouping_top_ranges(pick, combos, fc, &gdata, &mut sel)? {
                self.mem.refused = counted;
                return Err(e);
            }
            return Ok(Some(sel.finish()));
        }
        let per_group = std::mem::size_of::<V>().saturating_mul(plans.len().max(1));
        let room = self.mem.room();
        let block = (room / 4 / per_group.max(1)).clamp(1024, 1 << 20);
        let mut start = 0usize;
        while start < nc {
            let count = block.min(nc.saturating_sub(start));
            let _block_charge = self.charge_bytes(
                &move || format!("a block of {count} groups of TOPN() over a grouping"),
                count.saturating_mul(per_group),
            )?;
            let mut vectors: Vec<Vec<V>> = Vec::with_capacity(plans.len());
            for plan in &plans {
                vectors.push(self.vector_fill(plan, count, |i, pos, out| {
                    let Some(combo) = combos.get(start.saturating_add(i)) else {
                        return false;
                    };
                    for (o, p) in out.iter_mut().zip(pos) {
                        match combo.get(*p) {
                            Some(x) => *o = *x,
                            None => return false,
                        }
                    }
                    true
                })?);
            }
            for i in 0..count {
                let keep = pick.counted.is_empty()
                    || pick.counted.iter().any(|ii| {
                        vectors
                            .get(*ii)
                            .and_then(|v| v.get(i))
                            .is_some_and(|v| !v.is_blank())
                    });
                if !keep {
                    continue;
                }
                let ci = start.saturating_add(i);
                let value_at = |col: usize| -> V {
                    if col < ng {
                        group_value(&gdata, combos, col, ci)
                    } else {
                        vectors
                            .get(col.saturating_sub(ng))
                            .and_then(|v| v.get(i))
                            .cloned()
                            .unwrap_or(V::Blank)
                    }
                };
                sel.offer(self, ci, &value_at)?;
            }
            start = start.saturating_add(count);
        }
        Ok(Some(sel.finish()))
    }

    /// [`Engine::grouping_top_blocks`] when the grouped scans' states for every group do not fit
    /// in what the query may use (`docs/dev/memory-and-files.md`, "Groupings by ranges"): the group numbers
    /// are cut into ranges whose states (every item's, plus one scan's working memory) fit in half
    /// of it; per range, one grouped scan per item restricted to the range's groups, then every
    /// combination whose group falls in the range is offered to the heap, by its position. Each
    /// group's value is the one the whole scan gives (`Engine::scan_entry_in`), every group is in
    /// exactly one range, and the selection does not depend on the order of the offers, so the rows
    /// are the same. `false`: the items are not keyed alike (or a scan would take the reference
    /// path): the caller reports the refusal.
    fn grouping_top_ranges(
        &mut self,
        pick: &Pick<'_>,
        combos: &Combos,
        fc: &FCtx,
        gdata: &[Arc<ColData>],
        sel: &mut TopSel,
    ) -> Result<bool, Fail> {
        let ng = pick.groups.len();
        let mut plans = Vec::with_capacity(pick.direct.len());
        for (agg, c) in pick.direct {
            match self.range_plan(*agg, *c, fc, pick.groups)? {
                Some(p) => plans.push(p),
                None => return Ok(false),
            }
        }
        let Some(first) = plans.first() else {
            return Ok(false);
        };
        if plans.iter().any(|p| p.pos != first.pos || p.cards != first.cards) {
            return Ok(false);
        }
        let groups = first.groups();
        // per group of a range: every item's state, and one scan's (twice, while it is joined)
        let widest = plans.iter().map(|p| p.group_bytes).max().unwrap_or(0);
        let per = plans
            .iter()
            .fold(0usize, |a, p| a.saturating_add(p.group_bytes))
            .saturating_add(widest.saturating_mul(2));
        // (the candidates the heap may keep are left their room)
        let room = self.mem.room().saturating_sub(sel.cand_room());
        let len = range_len(room, per, groups);
        #[cfg(test)]
        let len = TEST_RANGE_LEN
            .with(std::cell::Cell::get)
            .map_or(len, |l| l.clamp(1, groups.max(1)));
        let nc = combos.len();
        let mut lo = 0usize;
        let mut len = len;
        while lo < groups {
            // the range's states; a range that does not fit is halved, down to one group
            let mut held = Vec::with_capacity(plans.len());
            let refused = self.mem.refused;
            for p in &plans {
                match self.range_entry(p, lo, len) {
                    Ok(Some(e)) => held.push(e),
                    Ok(None) => return Ok(false),
                    Err(_) if len > 1 && self.mem.refused > refused => break,
                    Err(e) => return Err(e),
                }
            }
            if held.len() < plans.len() {
                drop(held);
                self.mem.refused = refused;
                len = len.div_ceil(2);
                continue;
            }
            #[cfg(test)]
            GROUPING_RANGES.with(|c| c.set(c.get().saturating_add(1)));
            self.tick(nc)?;
            for ci in 0..nc {
                let Some(combo) = combos.get(ci) else {
                    break;
                };
                // a combination of codes no column holds: every value blank, in the first range
                let g = first.group(combo);
                let inside = match g {
                    Some(g) => g.checked_sub(lo).is_some_and(|x| x < len),
                    None => lo == 0,
                };
                if !inside {
                    continue;
                }
                let mut items = Vec::with_capacity(plans.len());
                for (p, e) in plans.iter().zip(&held) {
                    items.push(match g {
                        Some(g) => self.range_value(p, e, g)?,
                        None => V::Blank,
                    });
                }
                let keep = pick.counted.is_empty()
                    || pick
                        .counted
                        .iter()
                        .any(|ii| items.get(*ii).is_some_and(|v| !v.is_blank()));
                if !keep {
                    continue;
                }
                let value_at = |col: usize| -> V {
                    if col < ng {
                        group_value(gdata, combos, col, ci)
                    } else {
                        items.get(col.saturating_sub(ng)).cloned().unwrap_or(V::Blank)
                    }
                };
                sel.offer(self, ci, &value_at)?;
            }
            lo = lo.saturating_add(len);
        }
        Ok(true)
    }

    /// The evaluator's state that depends on where an expression is evaluated, reset to the
    /// query's top level (where its variables are defined).
    pub(super) fn take_dynamic(&mut self) -> Dynamic {
        Dynamic {
            group_cols: std::mem::take(&mut self.group_cols),
            rolled: std::mem::take(&mut self.rolled),
            type_scope: std::mem::take(&mut self.type_scope),
            outer: std::mem::take(&mut self.outer),
            selected: std::mem::take(&mut self.selected),
            show_hidden_blank: std::mem::take(&mut self.show_hidden_blank),
        }
    }

    /// Whether [`Engine::take_dynamic`] has nothing to take.
    pub(super) fn no_dynamic(&self) -> bool {
        self.group_cols.is_empty()
            && self.rolled.is_empty()
            && self.type_scope.is_empty()
            && !self.outer.visual
            && self.outer.filters.is_empty()
            && self.outer.rels.is_empty()
            && self.selected.is_empty()
            && !self.show_hidden_blank
    }

    pub(super) fn restore_dynamic(&mut self, d: Dynamic) {
        self.group_cols = d.group_cols;
        self.rolled = d.rolled;
        self.type_scope = d.type_scope;
        self.outer = d.outer;
        self.selected = d.selected;
        self.show_hidden_blank = d.show_hidden_blank;
    }

    /// The table of a variable evaluated on first use ([`Bind::L`]).
    #[track_caller]
    pub(super) fn force_lazy(&mut self, l: &Lazy) -> Result<Tab, Fail> {
        let door = self.enter();
        let r = self.force_lazy_inside(l);
        self.leave(door);
        r
    }

    /// The table of a variable of the query as a filter argument reads it ([`Engine::listed_in_a_filter`]).
    pub(super) fn lazy_in_a_filter(&mut self, l: &Lazy) -> Result<Tab, Fail> {
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &l.env,
            depth: 0,
            mdepth: 0,
        };
        let saved = self.take_dynamic();
        self.show_hidden_blank = true;
        let r = self.table(&l.expr, &scope);
        self.restore_dynamic(saved);
        r
    }

    fn force_lazy_inside(&mut self, l: &Lazy) -> Result<Tab, Fail> {
        if let Some(t) = l.cell.get() {
            return Ok(t.clone());
        }
        if let Some(f) = &l.fact {
            let t = self.fact_var_rows(f)?;
            let _ = l.cell.set(t.clone());
            return Ok(t);
        }
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &l.env,
            depth: 0,
            mdepth: 0,
        };
        let saved = self.take_dynamic();
        let r = self.table(&l.expr, &scope);
        self.restore_dynamic(saved);
        let t = r?;
        let _ = l.cell.set(t.clone());
        Ok(t)
    }
}

#[cfg(test)]
thread_local! {
    /// How many `TOPN`s the grouping path answered on this thread (tests check it runs).
    pub(super) static GROUPING_TOPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many `SUMMARIZECOLUMNS` of composed measures made only their first rows.
    pub(super) static FIRST_ROWS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many of them read their items' values from the scans without building them.
    pub(super) static QUICK_TOPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: the fewest rows of a share (instead of [`PAR_ROWS`]), so small data goes by shares.
    pub(super) static TEST_PAR_ROWS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    /// How many of them went block by block under a memory cap.
    pub(super) static GROUPING_BLOCKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// How many ranges of groups were scanned by [`Engine::grouping_top_ranges`].
    pub(super) static GROUPING_RANGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Tests: the groups of one range (instead of what the room allows).
    pub(super) static TEST_RANGE_LEN: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

#[cfg(test)]
pub(super) fn first_rows_hit() {
    FIRST_ROWS.with(|c| c.set(c.get().saturating_add(1)));
}

/// Groups of one range of [`Engine::grouping_top_ranges`] to start with: as many as fit in half
/// of `room` at `per` bytes per group, at least one, at most every group (a range whose scan is
/// then refused is halved).
fn range_len(room: usize, per: usize, groups: usize) -> usize {
    ((room / 2) / per.max(1)).clamp(1, groups.max(1))
}

/// The value of grouping column `col` of combination `ci`.
fn group_value(gdata: &[Arc<ColData>], combos: &Combos, col: usize, ci: usize) -> V {
    match (gdata.get(col), combos.get(ci).and_then(|cb| cb.get(col))) {
        (Some(d), Some(code)) => V::of_code(&d.values, *code),
        _ => V::Blank,
    }
}

/// The bounded selection of [`Engine::grouping_top_blocks`]: the best `take` keys so far (a
/// max-heap whose top is the worst kept) and the candidates' rows.
struct TopSel {
    order: Rc<KeyOrder>,
    take: usize,
    width: usize,
    heap: BinaryHeap<HeapKey>,
    /// (position, row) of the candidates.
    cands: Vec<(usize, Vec<V>)>,
    cand_charges: Vec<super::mem::Charge>,
    cand_bytes: usize,
    /// Groups kept (offered).
    len: usize,
    _heap_charge: super::mem::Charge,
}

impl TopSel {
    fn new(eng: &mut Engine<'_, '_>, pick: &Pick<'_>, take: usize) -> Result<TopSel, Fail> {
        let ng = pick.groups.len();
        let order = Rc::new(KeyOrder {
            cols: pick.keys.iter().map(|(at, d)| (key_col(*at, ng), *d)).collect(),
            exact: pick.exact,
            lang: eng.lang,
        });
        let nk = pick.keys.len();
        let heap_bytes = take.saturating_mul(super::mem::row_bytes(nk).saturating_add(16));
        let heap_charge = eng.charge_bytes(
            &move || format!("the {take} best keys of TOPN() over a grouping"),
            heap_bytes,
        )?;
        Ok(TopSel {
            order,
            take,
            width: pick.width,
            heap: BinaryHeap::new(),
            cands: Vec::new(),
            cand_charges: Vec::new(),
            cand_bytes: super::mem::row_bytes(pick.width).saturating_add(8),
            len: 0,
            _heap_charge: heap_charge,
        })
    }

    /// Most bytes the candidates take before they are pruned (about twice `take` rows, plus 1,040).
    fn cand_room(&self) -> usize {
        self.take
            .saturating_mul(2)
            .saturating_add(1024 + 16)
            .saturating_mul(self.cand_bytes)
    }

    /// A kept group at position `pos` (positions only order the groups), its row's columns read
    /// by `value_at`: a candidate unless it comes after the worst of the best `take` so far.
    fn offer(
        &mut self,
        eng: &mut Engine<'_, '_>,
        pos: usize,
        value_at: &dyn Fn(usize) -> V,
    ) -> Result<(), Fail> {
        self.len = self.len.saturating_add(1);
        let take = self.take;
        if take == 0 {
            return Ok(());
        }
        let key = HeapKey {
            keys: self.order.cols.iter().map(|(col, _)| value_at(*col)).collect(),
            pos,
            order: Rc::clone(&self.order),
        };
        let full = self.heap.len() >= take;
        if full
            && self
                .heap
                .peek()
                .is_some_and(|top| key.cmp(top) == Ordering::Greater)
        {
            return Ok(());
        }
        // a candidate: its whole row
        if self.cands.len().is_multiple_of(16) && eng.mem.on() {
            let at = self.cands.len();
            self.cand_charges.push(eng.charge_bytes(
                &move || format!("the candidates of TOPN() over a grouping (over {at})"),
                self.cand_bytes.saturating_mul(16),
            )?);
        }
        self.cands.push((pos, (0..self.width).map(value_at).collect()));
        if !full {
            self.heap.push(key);
        } else if self.heap.peek().is_some_and(|top| key.cmp(top) == Ordering::Less) {
            self.heap.pop();
            self.heap.push(key);
        }
        // the candidates the bound now rules out go
        if self.cands.len() > take.saturating_mul(2).saturating_add(1024)
            && self.heap.len() >= take
            && let Some(top) = self.heap.peek()
        {
            let order = &self.order;
            self.cands
                .retain(|(p, r)| order.row_cmp(r, *p, &top.keys, top.pos) != Ordering::Greater);
            self.cand_charges.truncate(self.cands.len().div_ceil(16));
        }
        Ok(())
    }

    /// The exact selection among the candidates: every key, ties by position. Returns the rows
    /// and the number of kept groups.
    fn finish(mut self) -> Picked {
        if self.heap.len() >= self.take
            && let Some(top) = self.heap.peek()
        {
            let order = &self.order;
            self.cands
                .retain(|(p, r)| order.row_cmp(r, *p, &top.keys, top.pos) != Ordering::Greater);
        }
        self.heap.clear();
        // in position order (offers by ranges come out of it)
        self.cands.sort_by_key(|(p, _)| *p);
        let take = self.take.min(self.len);
        let order = &self.order;
        let cands = &self.cands;
        let cmp = |a: usize, b: usize| -> Ordering {
            match (cands.get(a), cands.get(b)) {
                (Some(x), Some(y)) => order.rows_cmp(&x.1, x.0, &y.1, y.0),
                _ => Ordering::Equal,
            }
        };
        let picked = top_rows((0..cands.len()).collect(), take, &cmp);
        #[cfg(test)]
        GROUPING_BLOCKS.with(|c| c.set(c.get().saturating_add(1)));
        let mut slots: Vec<Option<Vec<V>>> = std::mem::take(&mut self.cands)
            .into_iter()
            .map(|(_, r)| Some(r))
            .collect();
        let mut rows = Vec::with_capacity(picked.len());
        for j in picked {
            if let Some(r) = slots.get_mut(j).and_then(Option::take) {
                rows.push(r);
            }
        }
        (rows, self.len)
    }
}

/// Rows a block selection picked, and the number of groups kept.
type Picked = (Vec<Vec<V>>, usize);

/// The grouped scans every group's values are read from, and the reservation of those values.
type Charged = (Vec<VecPlan>, super::mem::Charge);

/// What [`Engine::grouping_top`] computed: the grouped scans of every group's values (with the
/// values' reservation), or the rows the block path already selected and the number of kept
/// groups.
enum Computed {
    Whole(Combos, Vec<VecPlan>, super::mem::Charge),
    Done(Picked),
}

/// The selection [`Engine::grouping_top_blocks`] makes.
struct Pick<'p> {
    n: f64,
    direct: &'p [(super::Agg, ColId)],
    /// Items that decide whether a group is kept (not under `IGNORE`).
    counted: &'p [usize],
    groups: &'p [ColId],
    keys: &'p [(KeyAt, bool)],
    /// Columns of a row: the group-by columns, then the items.
    width: usize,
    /// Ties broken by position: exactly `n` rows (an `ORDER BY` cut by `max_rows`), not
    /// `TOPN`'s rows tying with the last.
    exact: bool,
}

/// The column of a row a key reads.
fn key_col(at: KeyAt, groups: usize) -> usize {
    match at {
        KeyAt::Group(gi) => gi,
        KeyAt::Item(ii) => groups.saturating_add(ii),
    }
}

/// The order of the first `TOPN` key (ascending): DAX's sort order, Currency values compared
/// exactly (as [`TopKey`] compares them).
fn first_key_cmp(lang: TextOrder, a: &V, b: &V) -> Ordering {
    match (a, b) {
        (V::Cur(x), V::Cur(y)) => x.cmp(y),
        _ => sort_cmp(lang, a, b),
    }
}

static BLANK: V = V::Blank;

/// The order of the rows of [`Engine::grouping_top_blocks`]: each key in its direction (the
/// first as [`first_key_cmp`], the others as [`sort_cmp`]), then the position when `exact`.
struct KeyOrder {
    /// (column of the row, descending) per key.
    cols: Vec<(usize, bool)>,
    exact: bool,
    lang: TextOrder,
}

impl KeyOrder {
    fn at(&self, k: usize, x: &V, y: &V) -> Ordering {
        let o = if k == 0 {
            first_key_cmp(self.lang, x, y)
        } else {
            sort_cmp(self.lang, x, y)
        };
        if self.cols.get(k).is_some_and(|c| c.1) {
            o.reverse()
        } else {
            o
        }
    }

    fn tail(&self, pa: usize, pb: usize) -> Ordering {
        if self.exact { pa.cmp(&pb) } else { Ordering::Equal }
    }

    /// A row (every column) against key values.
    fn row_cmp(&self, row: &[V], pos: usize, keys: &[V], kpos: usize) -> Ordering {
        for (k, (col, _)) in self.cols.iter().enumerate() {
            let o = self.at(k, row.get(*col).unwrap_or(&BLANK), keys.get(k).unwrap_or(&BLANK));
            if o != Ordering::Equal {
                return o;
            }
        }
        self.tail(pos, kpos)
    }

    /// Two rows (every column).
    fn rows_cmp(&self, a: &[V], pa: usize, b: &[V], pb: usize) -> Ordering {
        for (k, (col, _)) in self.cols.iter().enumerate() {
            let o = self.at(k, a.get(*col).unwrap_or(&BLANK), b.get(*col).unwrap_or(&BLANK));
            if o != Ordering::Equal {
                return o;
            }
        }
        self.tail(pa, pb)
    }

    /// Two rows' key values.
    fn keys_cmp(&self, a: &[V], pa: usize, b: &[V], pb: usize) -> Ordering {
        for k in 0..self.cols.len() {
            let o = self.at(k, a.get(k).unwrap_or(&BLANK), b.get(k).unwrap_or(&BLANK));
            if o != Ordering::Equal {
                return o;
            }
        }
        self.tail(pa, pb)
    }
}

/// A row's keys in the bounded heap of [`Engine::grouping_top_blocks`] (the heap's top is the
/// worst row kept).
struct HeapKey {
    keys: Vec<V>,
    pos: usize,
    order: Rc<KeyOrder>,
}

impl PartialEq for HeapKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == Ordering::Equal
    }
}

impl Eq for HeapKey {}

impl PartialOrd for HeapKey {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for HeapKey {
    fn cmp(&self, other: &Self) -> Ordering {
        self.order.keys_cmp(&self.keys, self.pos, &other.keys, other.pos)
    }
}

/// Where a `TOPN` key of a grouping is read.
#[derive(Clone, Copy)]
enum KeyAt {
    Item(usize),
    Group(usize),
}

/// `ROLLUPADDISSUBTOTAL` and the other grouping modifiers (not filter tables).
fn is_grouping_modifier(e: &Expr) -> bool {
    matches!(e, Expr::Call { name, .. } if is_grouping_modifier_name(name))
}

pub(super) fn is_grouping_modifier_name(name: &str) -> bool {
    matches!(
        name.to_ascii_uppercase().as_str(),
        "ROLLUPADDISSUBTOTAL" | "ROLLUPGROUP" | "NONVISUAL" | "ROLLUP"
    )
}

/// State saved by [`Engine::take_dynamic`].
pub(super) struct Dynamic {
    group_cols: Vec<ColId>,
    rolled: Vec<(super::Cols, Vec<ColId>)>,
    type_scope: Vec<TCol>,
    outer: FCtx,
    selected: Vec<Rc<MeasureDef>>,
    show_hidden_blank: bool,
}

/// A query variable holding a table, evaluated on first use: `VAR __DS0Core =
/// SUMMARIZECOLUMNS(…)` read only by `TOPN` never builds its rows.
#[derive(Debug)]
pub(super) struct Lazy {
    pub(super) expr: Expr,
    /// The variables defined before it.
    pub(super) env: Env,
    pub(super) cell: OnceCell<Tab>,
    /// A fact table's rows held as what selects them, already evaluated (`preview_eval_factrows.rs`).
    pub(super) fact: Option<super::factrows::FactVar>,
    /// The relationships turned on or off where it is defined: its rows are a filter by these (Power BI Desktop 2.161.851.0, G942).
    pub(super) rels: Vec<super::RelOverride>,
}
