//! The order of a column's or a table's values, for what needs the order of all of them (sort
//! ranks) and for what needs only its ends (`MIN`, `MAX`, `FIRSTNONBLANK`, `LASTNONBLANK`, a
//! `TOPN` whose first key is a text) (`docs/dev/engine.md`, "Sorts and first values"). A text's
//! collation key is dear and large: keys are made by blocks on the scan pool
//! (`preview_sort.rs`), and the ends are found without holding more keys than the values kept.
//! Role: rank value

use std::cell::OnceCell;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use bicraft_env::seams::Seam;
use bicraft_locale::collation::{Bound, TextOrder};
use bicraft_scan::pool::Once as _;
use bicraft_scan::{self as scan, pool};
use bicraft_vertipaq::CellValue;

use super::super::sort::{self, BLOCK};
use super::super::store::{ColData, Head};
use super::super::{SortKey, cell_sort_key_in, compare_keys};
use super::mem::Charge;
use super::tables::sort_cmp;
use super::{Engine, V};
use crate::preview::limit;

/// Values `FIRSTNONBLANK` tries before it sorts all of them (few in tests, so that they go on).
const FIRST_TRIED: usize = limit(64, 4);

/// Keys [`in_order`] holds at once.
const HELD_KEYS: usize = limit(1 << 16, 16);

/// Keys [`TextKeys`] has room for.
const COMPARED_KEYS: usize = limit(1 << 16, 1 << 8);

/// Keys a task makes.
const KEYS: usize = 256;

/// Rows for each group, at least, for the ends of the groups to be found by comparing texts: each group compares its first ones more
/// often.
const ROWS_A_GROUP: Seam = crate::preview::seam("ranks::ROWS_A_GROUP", 64, 2);

#[cfg(test)]
thread_local! {
    /// Groupings whose ends were found by comparing the texts of their rows.
    pub(super) static ENDS_MET: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A value and, for a text, its key in the order of DAX's `<`: ordered by [`compare_ordered`] as
/// [`sort_cmp`] orders the values.
type Ordered<'v> = (std::borrow::Cow<'v, V>, Vec<u8>);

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

/// The sort keys of the texts a selection compares, each made when it is first compared and kept:
/// comparing two texts costs about as much as making a key, and a row is compared many times.
pub(super) struct TextKeys {
    lang: TextOrder,
    /// Order keys of a row.
    width: usize,
    /// The sort key of each order key of each row; none past [`COMPARED_KEYS`] of them.
    made: Vec<OnceCell<Vec<u8>>>,
    _held: Option<Charge>,
}

#[cfg(test)]
thread_local! {
    /// The sort keys [`TextKeys`] made on this thread (tests).
    pub(super) static TEXTS_KEYED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Bytes a kept sort key takes, about.
const KEY_BYTES: usize = 128;

impl TextKeys {
    /// The order [`sort_cmp`] gives `x` and `y`, the `k`-th order keys of rows `a` and `b`.
    pub(super) fn compare(&self, k: usize, (a, x): (usize, &V), (b, y): (usize, &V)) -> Ordering {
        let slot = |row: usize| self.made.get(row.saturating_mul(self.width).saturating_add(k));
        match (x, y, slot(a), slot(b)) {
            (V::Text(x), V::Text(y), Some(a), Some(b)) => {
                let key = |of: &str| {
                    #[cfg(test)]
                    TEXTS_KEYED.with(|n| n.set(n.get().saturating_add(1)));
                    self.lang.sort_key_without_case(of)
                };
                a.get_or_init(|| key(x)).cmp(b.get_or_init(|| key(y)))
            }
            _ => sort_cmp(self.lang, x, y),
        }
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

/// Most codes a [`Head`] holds, but for values equal to its last, and how many it starts from.
const MOST_FIRST: usize = 1 << 16;
const SOME_FIRST: usize = limit(1 << 12, 16);

/// Values of a column that are all ordered at once: a category, a town, a product of a small model.
const ALL_ORDERED: usize = limit(1 << 14, 24);

/// The first codes of the texts of `d` in the order [`sort_cmp`] gives its values (`desc`: from the last
/// one), more of them than `take`, or all of them when they are few ([`ALL_ORDERED`]), kept with the column:
/// what they are does not depend on the rows a query reads. `None`: other values than texts, or few groups
/// (`met`) beside them, whose own values cost less to order, until what was ordered so costs as much.
pub(super) fn first_codes(
    lang: TextOrder,
    d: &ColData,
    take: usize,
    met: usize,
    desc: bool,
) -> Option<Arc<Head>> {
    let card = d.values.len();
    let dv = d.derived.get();
    let kept = if desc { dv.heads.1.get() } else { dv.heads.0.get() };
    if let Some(h) = kept
        && h.lang == lang
        && (h.asked >= take.min(card) || h.asked >= MOST_FIRST)
    {
        return Some(Arc::clone(h));
    }
    let all = card <= ALL_ORDERED;
    let asked = match all {
        true => card,
        false => take
            .saturating_mul(8)
            .clamp(SOME_FIRST, MOST_FIRST)
            .min(card / 4)
            .max(take),
    };
    if asked > MOST_FIRST || !d.values.texts() {
        return None;
    }
    let ordered = dv.headless.fetch_add(met, Relaxed).saturating_add(met);
    if ordered < card && met < card / 4 || !d.values.ready() {
        return None;
    }
    // (a blank comes before any text)
    let others = AtomicBool::new(false);
    let key = |code: usize| {
        d.values.with(code, |v| match v {
            CellValue::Text(t) => Some(lang.sort_key_without_case(t)),
            CellValue::Null => None,
            _ => {
                others.store(true, Relaxed);
                None
            }
        })
    };
    let by = |a: &Option<Vec<u8>>, b: &Option<Vec<u8>>| match desc {
        true => b.cmp(a),
        false => a.cmp(b),
    };
    let first = match all {
        true => (0..card).collect(),
        // (made once: worth the threads there are, though each keeps most of what it reads)
        false => {
            // (most texts are told to come after the last of the first ones by their characters, without a key)
            let bound = |code: usize| {
                let of = |v: &CellValue| match v {
                    CellValue::Text(t) => Some(Bound::new(lang, t)),
                    _ => None,
                };
                d.values.with(code, of)
            };
            let beyond = |code: usize, last: &Option<Bound>| {
                let after = |v: &CellValue| match (v, last) {
                    (CellValue::Text(t), Some(last)) if desc => last.place_of(t).is_lt(),
                    (CellValue::Text(t), Some(last)) => last.place_of(t).is_gt(),
                    _ => false,
                };
                d.values.with(code, after)
            };
            sort::first_by(card, asked, asked, (key, by), (bound, beyond))?
        }
    };
    let mut keyed: Vec<(Option<Vec<u8>>, usize)> = first.into_iter().map(|c| (key(c), c)).collect();
    if others.load(Relaxed) {
        return None;
    }
    keyed.sort_by(|a, b| by(&a.0, &b.0));
    let mut codes = Vec::with_capacity(keyed.len());
    let mut before = None;
    for (k, c) in &keyed {
        codes.push((u32::try_from(*c).ok()?, before != Some(k)));
        before = Some(k);
    }
    let head = Arc::new(Head { lang, asked, codes });
    d.derived.set_head(desc, Arc::clone(&head));
    Some(head)
}

#[cfg(test)]
thread_local! {
    /// Columns' first codes read (tests).
    static HEADS_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(super) fn read_head() {
    HEADS_READ.with(|n| n.set(n.get().saturating_add(1)));
}

#[cfg(test)]
pub(super) fn heads_read() -> usize {
    HEADS_READ.with(std::cell::Cell::get)
}

/// The positions `of` in the order [`sort_cmp`] gives the values `at` them (`desc`: that order
/// backwards), ties by place in `of`, each with whether its value is another than the one before
/// it. A text's key is made once, on the scan pool, or twice when they are too many to be held.
pub(super) fn in_order<'v>(
    lang: TextOrder,
    of: &[usize],
    desc: bool,
    at: impl Fn(usize) -> &'v V + Sync,
) -> Vec<(usize, bool)> {
    let place = |i: usize| of.get(i).copied().unwrap_or(0);
    let key = |i: usize| ordered(lang, std::borrow::Cow::Borrowed(at(place(i))));
    let by = |a: &Ordered<'_>, b: &Ordered<'_>| {
        let o = compare_ordered(lang, a, b);
        if desc { o.reverse() } else { o }
    };
    if of.len() > HELD_KEYS {
        let order = sort::ordered(of.len(), key, by);
        let ties = sort::ties(&order, |i, _| key(i), by);
        let places = order.iter().map(|i| place(*i as usize));
        return places.zip(ties.iter().map(|t| !t)).collect();
    }
    let part = |b: usize| {
        let from = b.saturating_mul(KEYS);
        let to = from.saturating_add(KEYS).min(of.len());
        (from..to).map(|i| (key(i), i)).collect::<Vec<_>>()
    };
    let parts = of.len().div_ceil(KEYS);
    let made = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
    let mut keyed = Vec::with_capacity(of.len());
    keyed.extend(made.into_iter().flatten());
    // (ties by position: a stable sort would take as much memory again)
    keyed.sort_unstable_by(|a, b| by(&a.0, &b.0).then(a.1.cmp(&b.1)));
    let mut before: Option<&Ordered<'_>> = None;
    let mut out = Vec::with_capacity(keyed.len());
    for (k, i) in &keyed {
        out.push((place(*i), before.is_none_or(|x| by(x, k) != Ordering::Equal)));
        before = Some(k);
    }
    out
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
    /// Room for `keys` sort keys of texts of `rows` rows; `None`: the query's memory leaves none.
    pub(super) fn sort_keys_room(&mut self, rows: usize, keys: usize) -> Option<Charge> {
        let refused = self.mem.refused;
        let what = move || format!("the sort keys of {rows} rows");
        let held = self.charge_bytes(&what, keys.saturating_mul(KEY_BYTES)).ok();
        self.mem.refused = refused;
        held
    }

    /// Room for the sort keys of the texts among the `width` order keys of `rows` rows; when they
    /// are too many, or the query's memory leaves none, texts are compared as they are.
    pub(super) fn texts_compared(&mut self, rows: usize, width: usize) -> TextKeys {
        let keys = rows.saturating_mul(width);
        let held = match keys <= COMPARED_KEYS {
            true => self.sort_keys_room(rows, keys),
            false => None,
        };
        let mut made = Vec::new();
        made.resize_with(if held.is_some() { keys } else { 0 }, OnceCell::new);
        TextKeys {
            lang: self.lang,
            width,
            made,
            _held: held,
        }
    }

    /// (rank per code, code per rank) of a column, computed once per decoded column: `compare`'s
    /// order (blank, numbers, text in a stored column's own order,
    /// [`TextOrder::sort_key`], which `MIN`, `MAX` and `TOPN` of the column follow
    /// in Desktop 2.161.732.0, docs/formats/export-data.md; booleans), ties by code.
    pub(super) fn rank_table(&self, d: &ColData) -> Arc<(Vec<u32>, Vec<u32>)> {
        super::super::column_places(self.lang, d).0
    }

    /// [`Self::rank_table`] as `MIN` and `MAX` read it: NaN is the greatest number (Power BI Desktop 2.161.851.0,
    /// 2026-12-29: of NaN, 0.5, 1 and 2, `MAX` is NaN and `MIN` 0.5), where a sort has it before them all.
    pub(super) fn end_table(&self, d: &ColData) -> Arc<(Vec<u32>, Vec<u32>)> {
        let sorted = self.rank_table(d);
        let made = || {
            let nan = |code: &u32| d.values.with(*code as usize, not_a_number);
            let blanks = (sorted.1).partition_point(|code| d.values.is_blank(*code as usize));
            let (blank, rest) = sorted.1.split_at_checked(blanks)?;
            let (nans, numbers) = rest.split_at_checked(rest.partition_point(nan))?;
            if nans.is_empty() {
                return None;
            }
            let codes = [blank, numbers, nans].concat();
            let mut ranks = vec![0u32; sorted.0.len()];
            for (rank, code) in (0u32..).zip(&codes) {
                if let Some(slot) = ranks.get_mut(*code as usize) {
                    *slot = rank;
                }
            }
            Some(Arc::new((ranks, codes)))
        };
        d.derived.get().ends_ranks.once(made).clone().unwrap_or(sorted)
    }

    /// The code of the first value (`last`: the last) of a column in the order of [`Self::end_table`],
    /// blanks aside; `None` without any. Found without ranking the column, and kept with it.
    pub(super) fn end_code(&self, d: &ColData, last: bool) -> Option<u32> {
        let dv = d.derived.get();
        let end = if last { &dv.ends.1 } else { &dv.ends.0 };
        let lang = self.lang;
        let find = || end_among(lang, d, last, |_| true);
        match *end.once(|| (lang, find())) {
            (of, code) if of == lang => code,
            _ => {
                let code = find();
                d.derived.set_end(last, (lang, code));
                code
            }
        }
    }

    /// Whether the first or last value of some rows of a column is found by comparing the values
    /// they hold: its ranks are not made yet, and what was compared so far costs less than they
    /// would. Many small groups of rows of one column end up ranking it, once.
    pub(super) fn ends_by_comparing(&self, d: &ColData) -> bool {
        let dv = d.derived.get();
        let n = d.values.len();
        n > BLOCK
            && dv.ranks.get().is_none_or(|r| r.0 != self.lang)
            && dv.compared.load(Relaxed) < n.saturating_mul(2)
    }

    /// Whether the first and the last value of each of `groups` groups of `n` rows are found by comparing the texts of the rows with
    /// those met so far ([`scan::Compared`]): the groups are few, and nobody put the column in order yet.
    pub(super) fn ends_met(&self, d: &ColData, n: usize, groups: usize) -> bool {
        let held = d.values.texts()
            && (d.values.in_place() || d.values.texts_kept())
            && d.values.blank_codes() == [0];
        let met = held && groups <= n / ROWS_A_GROUP.get() && self.ends_by_comparing(d);
        if met {
            // (a row is beside two texts, where its key would be made then sorted)
            d.derived.get().compared.fetch_add(n / 4, Relaxed);
            #[cfg(test)]
            ENDS_MET.with(|k| k.set(k.get().saturating_add(1)));
        }
        met
    }

    /// Whether the text of one code of `d` is before that of another in the order of the ranks, codes telling those of one place.
    pub(super) fn is_before<'d>(&self, d: &'d ColData) -> impl Fn(u32, u32) -> bool + Sync + use<'d> {
        let lang = self.lang;
        move |a, b| {
            let text = |code: u32| d.values.text_in_place(code as usize).unwrap_or_default();
            lang.compare_without_case(text(a), text(b))
                .then(a.cmp(&b))
                .is_lt()
        }
    }

    /// The ends `found` as places in the order of their values.
    pub(super) fn ends_in_order(&self, d: &ColData, found: &scan::Compared<'_>) -> scan::Ends {
        let mut held = [found.least.as_slice(), found.most.as_slice()].concat();
        held.sort_unstable();
        held.dedup();
        held.retain(|code| *code != 0);
        let order = self.codes_in_order(d, &held);
        let places: HashMap<u32, u32> = order.iter().copied().zip(0u32..).collect();
        let of = |none: u32| move |code: &u32| (*code, none);
        let place = |(code, none): (u32, u32)| places.get(&code).copied().unwrap_or(none);
        scan::Ends {
            min: found.least.iter().map(of(u32::MAX)).map(place).collect(),
            max: found.most.iter().map(of(0)).map(place).collect(),
            seen: found.least.iter().map(|code| *code != 0).collect(),
            codes: order,
        }
    }

    /// The codes `held` (ascending) in the order of [`Self::end_table`], as if every value had been
    /// ranked.
    pub(super) fn codes_in_order(&self, d: &ColData, held: &[u32]) -> Vec<u32> {
        d.derived.get().compared.fetch_add(held.len(), Relaxed);
        let lang = self.lang;
        let code = |i: usize| held.get(i).copied().unwrap_or(0);
        let key = |i: usize, spare| {
            let read = |v: &CellValue| cell_sort_key_in(lang, v, spare);
            d.values.with(code(i) as usize, read)
        };
        let number = |i: usize| d.values.with(code(i) as usize, super::super::a_number);
        let order = match sort::numbers(held.len(), number) {
            Some((order, _)) => order,
            None => sort::ordered_reusing(held.len(), key, compare_keys),
        };
        let nan = |code: &u32| d.values.with(*code as usize, not_a_number);
        let (nans, mut codes): (Vec<u32>, Vec<u32>) =
            order.into_iter().map(|i| code(i as usize)).partition(nan);
        codes.extend(nans);
        codes
    }

    /// The code of the first value (`last`: the last) in the order of the ranks, blanks aside,
    /// among the `count` codes `held` tells ([`Engine::ends_by_comparing`]); `read`: the rows or
    /// codes read to know them.
    pub(super) fn end_code_among(
        &self,
        d: &ColData,
        last: bool,
        (count, read): (usize, usize),
        held: impl Fn(u32) -> bool + Sync,
    ) -> Option<u32> {
        // (reading a row costs far less than making a value's key)
        let cost = count.saturating_add(read / 64);
        d.derived.get().compared.fetch_add(cost, Relaxed);
        end_among(self.lang, d, last, held)
    }
}

fn not_a_number(v: &CellValue) -> bool {
    matches!(v, CellValue::Real(x) | CellValue::DateTime(x) if x.is_nan())
}

/// The key of a value in the order of [`Engine::end_table`].
fn end_key(lang: TextOrder, v: &CellValue, spare: sort::Spare<SortKey>) -> SortKey {
    match not_a_number(v) {
        // (after an infinity, whose place is the same)
        true => (1, (f64::INFINITY, i64::MAX), vec![1]),
        false => cell_sort_key_in(lang, v, spare),
    }
}

/// The code of the first value (`last`: the last) of the codes `held` in the order of
/// [`Engine::end_table`], blanks aside; `None` without any. Each value's key is made once.
fn end_among(lang: TextOrder, d: &ColData, last: bool, held: impl Fn(u32) -> bool + Sync) -> Option<u32> {
    if !d.values.ready() {
        return None;
    }
    // (code 0 is the blank's)
    let held = |code: &u32| *code != 0 && held(*code) && !d.values.is_blank(*code as usize);
    // ties go by code, as in the ranks
    let better = |a: &(SortKey, u32), b: &(SortKey, u32)| {
        let o = compare_keys(&a.0, &b.0).then(a.1.cmp(&b.1));
        o == if last { Ordering::Greater } else { Ordering::Less }
    };
    let block = |b: usize| {
        let from = b.saturating_mul(BLOCK);
        let (mut best, mut spare): (Option<(SortKey, u32)>, sort::Spare<SortKey>) = (None, None);
        for code in from..from.saturating_add(BLOCK).min(d.values.len()) {
            let Some(code) = u32::try_from(code).ok().filter(held) else {
                continue;
            };
            let key = |v: &CellValue| end_key(lang, v, spare.take());
            let one = (d.values.with(code as usize, key), code);
            spare = match &best {
                Some(b) if !better(&one, b) => Some(one.0),
                _ => best.replace(one).map(|(k, _)| k),
            };
        }
        best
    };
    let blocks = d.values.len().div_ceil(BLOCK);
    let ends = pool::map(blocks, block).unwrap_or_else(|| (0..blocks).map(block).collect());
    let best = ends.into_iter().flatten();
    best.reduce(|a, b| if better(&b, &a) { b } else { a })
        .map(|(_, code)| code)
}
