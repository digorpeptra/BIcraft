//! A page deep in a list of rows ([`super`]; `docs/dev/storage-engine.md`, "Lists of rows"): rows 5,000,001 to
//! 5,000,100 by the columns of a table, found by their rank without ordering, nor listing, those before them.
//!
//! [`Engine::page_of_rows`] keeps the rows of the page and says how many are before them, one order key after
//! the other:
//!
//! - **The bounds.** The places of some rows taken all over the table, in order, give two places the page is
//!   between, all but surely. One pass counts the rows before the first and lists those between the two; the
//!   count says whether the page is there, and the bounds are drawn wider when it is not.
//! - **The rows between** have their places read again, and the first and the last place of the page are found
//!   among them.
//! - **Ties.** Of the rows at one of these two places, more than the page wants, the next key keeps some. Rows
//!   equal on every key all stay: the selection that runs on what is left has them all, as in the whole list.
//!
//! What writes such a page is told in three functions: `TOPN` of a `TOPN` in the other direction
//! ([`Engine::last_of_first`]), `TOPNSKIP`, and `WINDOW` between two absolute positions
//! ([`Engine::window_page`]).
//!
//! Role: select table row (fast-path)

use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use bicraft_dax::ast::Expr;
use bicraft_locale::collation::Bound;
use bicraft_scan as scan;
use bicraft_vertipaq::CellValue;

use super::super::super::super::store::ColData;
use super::super::super::topn::Lazy;
use super::super::super::{Bind, ColId, Engine, Env, FCtx, Fail, Scope, Tab, TabId, num};
use super::{
    BLOCK, LEFT, MAX_WRAPPERS, OrderBy, OrderKey, Places, ROWS_PER_KEPT, RowPlaces, TASK, arg, hit,
    made_places, off, read_listed, read_rows,
};
use crate::preview::limit;

/// Rows before a page, fewest, for it to be looked for here: the first rows with the page are found as fast,
/// and the selection orders a few thousand in no time.
const DEEP: usize = limit(1 << 12, 3);
/// Rows whose places are all read, rather than those of some of them first.
const FEW_ROWS: usize = limit(1 << 16, 24);
/// Rows whose places say where a page is, about.
const SAMPLED: usize = limit(1 << 15, 16);
/// Rows whose texts are ordered, rather than looked through again.
const FEW_TEXTS: usize = limit(1 << 12, 24);
/// Rows whose texts say where a page is, about: each takes longer to order than a number.
const SAMPLED_TEXTS: usize = limit(1 << 13, 16);
/// How far from the ranks of a page the bounds are first drawn among the rows sampled, in square roots of
/// their number: the rank of one is off by half of one, at most, two times in three.
const WIDE: usize = 2;
/// How much wider they are drawn when the page is not between them.
const WIDER: usize = 4;

/// Which rows of a list are wanted.
pub(super) struct Part {
    /// How many come before those wanted.
    skip: usize,
    take: usize,
    /// Rows of the list, all of them before those wanted, that are not in the table made.
    before: usize,
    /// Where each order key puts the blanks, for an order that is not `TOPN`'s: only columns are its keys then.
    blanks: Option<Vec<BlankPlace>>,
    /// The table whose rows were found.
    table: Option<TabId>,
    /// Rows that tie on every key are wanted in the order of the table, or the other way round (`true`): those of them alone that
    /// the page has, and a few after. `None`: all of them.
    ties: Option<bool>,
    /// Some that tie with the last ones found were left out.
    more: bool,
}

/// Rows after a page that tie with its last one, found with it: whoever asks looks at some of them.
pub(super) const AFTER: usize = limit(64, 2);
/// Rows read, for each one wanted, before the first ones of the least value are looked for in another way.
const ROWS_PER_FOUND: usize = limit(1 << 9, 4);

/// Where an order puts blank values.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(in crate::preview::general) enum BlankPlace {
    /// Before every value, or after them all from the last one down: as `TOPN`.
    First,
    /// Among numbers, between the negative ones and zero.
    BeforeZero,
    /// After every value, or before them all from the last one down.
    Last,
}

impl Part {
    pub(super) fn first(take: usize) -> Part {
        Part {
            skip: 0,
            take,
            before: 0,
            blanks: None,
            table: None,
            ties: None,
            more: false,
        }
    }

    /// The `take` rows after the first `skip`.
    pub(super) fn page(skip: usize, take: usize) -> Part {
        Part {
            skip,
            ..Part::first(take)
        }
    }

    /// The same, rows that tie on every key being wanted in the order of the table, or (`turned`) the other way round.
    pub(super) fn with_ties(self, turned: Option<bool>) -> Part {
        Part { ties: turned, ..self }
    }

    /// Whether rows that tie with the last ones found were left out.
    pub(super) fn leaves_some(&self) -> bool {
        self.more
    }

    /// Notes that its rows were found (tests).
    pub(super) fn found(&self) {
        #[cfg(test)]
        PAGES.with(|c| c.set(c.get().saturating_add(usize::from(self.before > 0))));
    }

    /// Rows of the list before those found.
    pub(super) fn before(&self) -> usize {
        self.before
    }

    /// Whether the order is `TOPN`'s.
    pub(super) fn plain(&self) -> bool {
        self.blanks.is_none()
    }

    /// The rows wanted and those before them.
    pub(super) fn upto(&self) -> usize {
        self.skip.saturating_add(self.take)
    }

    /// Whether the rows before those wanted are many.
    pub(super) fn deep(&self) -> bool {
        self.skip >= DEEP
    }

    /// Whether its rows are cut out of `n` by `keys`, rather than found with those before them: where they are many, or where many
    /// rows have the value of the last one wanted, of which the page has a few.
    pub(super) fn is_cut_out(&self, keys: &[OrderBy], n: usize) -> bool {
        let many = |k: &OrderBy| match k {
            OrderBy::Column(k) => {
                let values = k.values.values.len_at_most();
                !k.values.values.texts() && values.saturating_mul(self.upto().max(LEFT)) <= n
            }
            OrderBy::Made(..) | OrderBy::Unread(..) => false,
        };
        self.deep() || self.ties.is_some() && matches!(keys, [k] if many(k))
    }

    /// Whether a list of `n` rows has many for each one kept.
    pub(super) fn worth(&self, n: usize) -> bool {
        let kept = if self.deep() { self.take } else { self.upto() };
        n / ROWS_PER_KEPT > kept
    }
}

/// Rows that hold those of a page.
pub(in crate::preview::general) struct Page {
    pub(in crate::preview::general) first: Tab,
    /// Rows of the list before all of these.
    pub(in crate::preview::general) before: usize,
    /// The table they are rows of.
    pub(in crate::preview::general) table: Option<TabId>,
}

/// The rows an order key is read in: these, or those of the whole table.
type Rows<'r> = Option<&'r [u32]>;

/// The codes of the values `k` has in the rows from the `from`-th on, into `out`.
fn codes_of(k: &OrderKey, rows: Rows<'_>, from: usize, out: &mut [u32]) {
    match rows {
        Some(rows) => read_rows(&k.own, rows, from, out, |c| c),
        None => {
            let mut read = Vec::new();
            let col = k.own.codes.col();
            let codes = col.block(from, out.len(), &mut read);
            out.iter_mut().zip(codes).for_each(|(o, c)| *o = *c);
        }
    }
    k.lut.grouped(out);
}

/// What reads the places of rows by one order key.
enum Reader<'a> {
    Ids(RowPlaces<'a>),
    /// By the code of the value: its place, from a table of them all where the values are few beside the rows.
    Codes(&'a OrderKey, Places<'a>, Vec<u64>),
    /// The numbers of a loaded column whose codes are not compressed, by the code of the value.
    Numbers(&'a OrderKey, super::NumberPlaces<'a>),
    Made(&'a super::Program, bool, AtomicBool),
    /// Many texts: whether each is before two of them, between, or after (0, 1, 2).
    Between(&'a OrderKey, Vec<u64>),
}

impl<'a> Reader<'a> {
    /// The places of the rows from the `from`-th on, into `out` ([`BLOCK`] at most).
    fn fill(&self, rows: Rows<'_>, from: usize, out: &mut [u64]) {
        let of_codes = |k: &OrderKey, out: &mut [u64], place: &dyn Fn(u32) -> u64| {
            let mut codes = [0u32; BLOCK];
            let codes = codes.get_mut(..out.len()).unwrap_or(&mut []);
            codes_of(k, rows, from, codes);
            out.iter_mut().zip(codes).for_each(|(o, c)| *o = place(*c));
        };
        let by_table = |t: &[u64], c: u32| t.get(c as usize).copied().unwrap_or(0);
        match self {
            Reader::Ids(p) => match rows {
                None => p.fill(from, out),
                Some(rows) => {
                    let mut ids = [0u32; BLOCK];
                    let ids = ids.get_mut(..out.len()).unwrap_or(&mut []);
                    read_listed(
                        rows,
                        from,
                        ids,
                        p.ids,
                        |p, at, out| p.fill_ids(at, out),
                        |p, r| p.get_id(r),
                    );
                    p.of.of_ids(ids, out);
                }
            },
            Reader::Numbers(k, of) => {
                let mut codes = [0u32; BLOCK];
                let codes = codes.get_mut(..out.len()).unwrap_or(&mut []);
                codes_of(k, rows, from, codes);
                of.of_codes(codes, out);
            }
            Reader::Codes(k, places, table) if table.is_empty() => of_codes(k, out, &|c| places.at(c)),
            Reader::Codes(k, _, table) | Reader::Between(k, table) => {
                of_codes(k, out, &|c| by_table(table, c));
            }
            Reader::Made(p, desc, odd) => {
                let listed: Vec<u32>;
                let to = from.saturating_add(out.len());
                let some = match rows {
                    Some(rows) => rows.get(from..to).unwrap_or(&[]),
                    None => {
                        listed = (from..to).filter_map(|r| u32::try_from(r).ok()).collect();
                        &listed
                    }
                };
                if !made_places(p, *desc, some, out) {
                    odd.store(true, Relaxed);
                }
            }
        }
    }

    /// Whether some place read is not one.
    fn odd(&self) -> bool {
        match self {
            Reader::Ids(p) => p.of.odd.load(Relaxed),
            Reader::Numbers(_, p) => p.odd.load(Relaxed),
            Reader::Codes(_, p, _) => p.odd.load(Relaxed),
            Reader::Made(.., odd) => odd.load(Relaxed),
            Reader::Between(..) => false,
        }
    }
}

/// The positions, among `n`, of `some` rows or a few more spread over them: one in each stretch, not at the same distance, which
/// rows in a cycle would answer all alike.
fn sampled(n: usize, some: usize) -> Vec<usize> {
    let every = (n / some.max(1)).max(1);
    let mut turn = 0x9E37_79B9_7F4A_7C15u64;
    (0..n)
        .step_by(every)
        .map(|from| {
            turn ^= turn << 13;
            turn ^= turn >> 7;
            turn ^= turn << 17;
            let within = usize::try_from(turn % every as u64).unwrap_or(0);
            from.saturating_add(within).min(n.saturating_sub(1))
        })
        .collect()
}

/// The positions in `len` rows sampled of `n`, in order, that the rows `lo..hi` are between; `None`: no row
/// sampled is before them, or after.
fn bounds(len: usize, n: usize, lo: usize, hi: usize, wide: usize) -> (Option<usize>, Option<usize>) {
    let at = |rank: usize| {
        let at = (rank as u128).saturating_mul(len as u128) / (n.max(1) as u128);
        usize::try_from(at).unwrap_or(len)
    };
    let margin = len.isqrt().saturating_mul(wide).saturating_add(1);
    let last = at(hi).saturating_add(margin);
    (at(lo).checked_sub(margin), (last < len).then_some(last))
}

/// The rows of `n` whose place is in `from..=to`, by their positions in order, and how many are before them. `spans` gives the
/// least and the greatest place of the rows of a task, where that is known without reading them.
/// `None`: a worker failed.
fn between(
    (n, spans): (usize, impl Fn(usize, usize) -> Option<(u64, u64)> + Sync),
    from: u64,
    to: u64,
    fill: impl Fn(usize, &mut [u64]) + Sync,
) -> Option<(usize, Vec<u32>)> {
    let task = |i: usize| {
        let start = i.saturating_mul(TASK);
        let end = start.saturating_add(TASK).min(n);
        let (mut before, mut kept) = (0usize, Vec::new());
        match spans(start, end) {
            Some((_, most)) if most < from => return (end.saturating_sub(start), kept),
            Some((least, _)) if least > to => return (0, kept),
            _ => {}
        }
        let mut places = [0u64; BLOCK];
        for at in (start..end).step_by(BLOCK) {
            let places = places.get_mut(..BLOCK.min(end - at)).unwrap_or(&mut []);
            fill(at, places);
            // (counted without a branch: a place is before or not as often as the page is deep)
            before = before.saturating_add(places.iter().map(|p| usize::from(*p < from)).sum());
            let found = places.iter().zip(at..).filter(|(p, _)| (from..=to).contains(*p));
            kept.extend(found.filter_map(|(_, r)| u32::try_from(r).ok()));
        }
        (before, kept)
    };
    let tasks = n.div_ceil(TASK);
    let parts: Vec<(usize, Vec<u32>)> = match scan::threads_for(n, 0) {
        0 | 1 => (0..tasks).map(task).collect(),
        _ => scan::pool::map(tasks, task)?,
    };
    let before = parts.iter().map(|(b, _)| *b).fold(0, usize::saturating_add);
    let kept = parts.into_iter().map(|(_, k)| k).collect();
    Some((before, scan::pool::joined(kept)))
}

/// Rows, by their positions, of which those from `lo` to `hi` in the order of the keys to come are wanted.
struct Tied {
    /// `None`: every row.
    of: Option<Vec<u32>>,
    lo: usize,
    hi: usize,
}

/// Of `of` rows that tie, in the order of the table, those from the `lo`-th to the `hi`-th in the order wanted (`turned`: the other
/// way round), by where they are among them.
fn of_ties(of: usize, (lo, hi): (usize, usize), turned: bool) -> std::ops::Range<usize> {
    let (lo, hi) = (lo.min(of), hi.min(of).max(lo.min(of)));
    match turned {
        false => lo..hi,
        true => of.saturating_sub(hi)..of.saturating_sub(lo),
    }
}

/// Rows that tie on the last key, in the order of the table: those wanted, and [`AFTER`] more.
struct Equal {
    /// How many rows are before them in the order wanted.
    before: usize,
    rows: Vec<u32>,
    /// There may be others after them.
    more: bool,
}

/// The rows of `n` whose place is `at`, from the `lo`-th to the `hi`-th of all, and a few after, where these are at that place:
/// counted, then listed where they are. `None`: these are not, or a worker failed.
fn equal_rows(
    n: usize,
    at: u64,
    (lo, hi, turned): (usize, usize, bool),
    fill: impl Fn(usize, &mut [u64]) + Sync,
) -> Option<Equal> {
    let tasks = n.div_ceil(TASK);
    let task = |t: usize| {
        let from = t.saturating_mul(TASK);
        let mut places = [0u64; BLOCK];
        let (mut before, mut equal) = (0usize, 0usize);
        for start in (from..from.saturating_add(TASK).min(n)).step_by(BLOCK) {
            let places = places.get_mut(..BLOCK.min(n - start)).unwrap_or(&mut []);
            fill(start, places);
            before = before.saturating_add(places.iter().map(|p| usize::from(*p < at)).sum());
            equal = equal.saturating_add(places.iter().map(|p| usize::from(*p == at)).sum());
        }
        (before, equal)
    };
    let met: Vec<(usize, usize)> = match scan::threads_for(n, 0) {
        0 | 1 => (0..tasks).map(task).collect(),
        _ => scan::pool::map(tasks, task)?,
    };
    let before = met.iter().map(|(b, _)| *b).fold(0, usize::saturating_add);
    let equal = met.iter().map(|(_, e)| *e).fold(0, usize::saturating_add);
    let (lo, hi) = (lo.checked_sub(before)?, hi.checked_sub(before)?);
    if hi > equal {
        return None;
    }
    let upto = hi.saturating_add(AFTER).min(equal);
    let wanted = of_ties(equal, (lo, upto), turned);
    let (mut rows, mut met_before) = (Vec::with_capacity(wanted.len()), 0usize);
    for (t, (_, own)) in met.iter().enumerate() {
        let first = met_before;
        met_before = met_before.saturating_add(*own);
        if met_before <= wanted.start || first >= wanted.end {
            continue;
        }
        let from = t.saturating_mul(TASK);
        let own = rows_at(at, (from, from.saturating_add(TASK).min(n)), &fill);
        let own = (first..).zip(own).filter(|(i, _)| wanted.contains(i));
        rows.extend(own.map(|(_, r)| r));
    }
    Some(Equal {
        before: before.saturating_add(lo),
        rows,
        more: upto < equal,
    })
}

/// The rows of `from..to` at the place `at`.
fn rows_at(at: u64, (from, to): (usize, usize), fill: &impl Fn(usize, &mut [u64])) -> Vec<u32> {
    let (mut out, mut places) = (Vec::new(), [0u64; BLOCK]);
    for start in (from..to).step_by(BLOCK) {
        let places = places.get_mut(..BLOCK.min(to - start)).unwrap_or(&mut []);
        fill(start, places);
        let own = places.iter().zip(start..).filter(|(p, _)| **p == at);
        out.extend(own.filter_map(|(_, r)| u32::try_from(r).ok()));
    }
    out
}

/// [`equal_rows`] at the place `at` that no row is before: read from the side they come from until there are enough. `None`: there
/// are few of them there.
fn first_equal(
    n: usize,
    at: u64,
    (lo, hi, turned): (usize, usize, bool),
    fill: impl Fn(usize, &mut [u64]) + Sync,
) -> Option<Equal> {
    let wanted = hi.saturating_add(AFTER);
    let most = wanted.saturating_mul(ROWS_PER_FOUND).min(n);
    let step = wanted.saturating_mul(4).clamp(BLOCK, TASK);
    let (mut found, mut read): (Vec<Vec<u32>>, usize) = (Vec::new(), 0);
    let mut met = 0usize;
    while met < wanted {
        if read >= most {
            return None;
        }
        let to = read.saturating_add(step).min(n);
        let some = if turned { (n - to, n - read) } else { (read, to) };
        let own = rows_at(at, some, &fill);
        met = met.saturating_add(own.len());
        found.push(own);
        read = to;
    }
    if turned {
        found.reverse();
    }
    let found = found.concat();
    let rows = found.get(of_ties(found.len(), (lo, wanted), turned))?.to_vec();
    Some(Equal {
        before: lo,
        rows,
        more: true,
    })
}

/// The rows, or positions, at the positions `at` of `rows`.
fn listed(at: &[u32], rows: &[u32]) -> Vec<u32> {
    let row = |i: usize| at.get(i).and_then(|p| rows.get(*p as usize)).copied();
    scan::pool::table(at.len(), |i| row(i).unwrap_or(0))
}

/// What one order key says of [`Tied`] rows.
struct Cut {
    /// Rows before those kept.
    before: usize,
    /// Rows that are wanted, whatever the next keys say.
    kept: Vec<u32>,
    /// Those at the first place wanted, and at the last one.
    tied: Vec<Tied>,
}

/// The rows of `found`, positions with their places, from the `lo`-th to the `hi`-th (`before` rows are before
/// all of them): those between the first place wanted and the last are kept, those at one of the two tie.
fn cut(found: Vec<u32>, places: &[u64], before: usize, lo: usize, hi: usize) -> Option<Cut> {
    let (first, last) = (lo.checked_sub(before)?, hi.checked_sub(before)?.checked_sub(1)?);
    if last >= places.len() || found.len() != places.len() {
        return None;
    }
    let one = places.first().copied()?;
    // (the blanks of a column of comments: millions of rows, all of them at one place)
    if places.iter().fold(true, |all, p| all & (*p == one)) {
        let mut cut = Cut {
            before,
            kept: Vec::new(),
            tied: Vec::new(),
        };
        cut.add(found, first, last.saturating_add(1));
        return Some(cut);
    }
    let mut order = places.to_vec();
    let (_, to, _) = order.select_nth_unstable(last);
    let to = *to;
    // (those not after the last one)
    let order = order.get_mut(..=last)?;
    let (_, from, _) = order.select_nth_unstable(first);
    let from = *from;
    let task = |i: usize| {
        let start = i.saturating_mul(TASK);
        let end = start.saturating_add(TASK).min(found.len());
        let some = found.get(start..end).unwrap_or(&[]).iter();
        // before the first place, at it, between the two, at the last one
        let mut less = 0usize;
        let (mut at_first, mut kept, mut at_last) = (Vec::new(), Vec::new(), Vec::new());
        for (r, p) in some.zip(places.get(start..end).unwrap_or(&[])) {
            if *p < from {
                less = less.saturating_add(1);
            } else if *p == from {
                at_first.push(*r);
            } else if *p < to {
                kept.push(*r);
            } else if *p == to {
                at_last.push(*r);
            }
        }
        (less, at_first, kept, at_last)
    };
    let parts = scan::pool::map(found.len().div_ceil(TASK), task)?;
    let (mut less, mut at_first, mut kept, mut at_last) = (0usize, Vec::new(), Vec::new(), Vec::new());
    for (n, a, b, c) in parts {
        less = less.saturating_add(n);
        at_first.push(a);
        kept.push(b);
        at_last.push(c);
    }
    let [at_first, kept, at_last] = [at_first, kept, at_last].map(scan::pool::joined);
    let before = before.saturating_add(less);
    let (lo, hi) = (lo.checked_sub(before)?, hi.checked_sub(before)?);
    let rest = hi.saturating_sub(at_first.len()).saturating_sub(kept.len());
    let mut cut = Cut {
        before,
        kept,
        tied: Vec::with_capacity(2),
    };
    cut.add(at_first, lo, hi);
    cut.add(at_last, 0, rest);
    Some(cut)
}

impl Cut {
    /// The rows `of` one place, of which those from the `lo`-th to the `hi`-th are wanted.
    fn add(&mut self, of: Vec<u32>, lo: usize, hi: usize) {
        let hi = hi.min(of.len());
        // (few more than those wanted: the selection leaves them out as fast)
        if of.len() <= hi.saturating_sub(lo).saturating_add(LEFT) {
            self.kept.extend(of);
        } else {
            self.tied.push(Tied { of: Some(of), lo, hi });
        }
    }
}

impl Engine<'_, '_> {
    /// The rows of `rows` (none: the `n` rows of the table) that hold those `part` wants in the order of `keys`,
    /// with every row that ties with one of them, in the order `rows` has them; `part` is told how many are
    /// before them. `None`: not told so.
    pub(super) fn page_of_rows(
        &mut self,
        n: usize,
        rows: Rows<'_>,
        keys: &[OrderBy],
        part: &mut Part,
    ) -> Result<Option<Vec<u32>>, Fail> {
        if n == 0 {
            return Ok(Some(Vec::new()));
        }
        // (past the last row: the last ones, which say there is none)
        let hi = part.upto().min(n);
        let lo = hi.saturating_sub(part.take);
        let (mut before, mut out) = (0usize, Vec::new());
        let mut tied = vec![Tied { of: None, lo, hi }];
        for (i, k) in keys.iter().enumerate() {
            let last = part.ties.filter(|_| i.saturating_add(1) == keys.len());
            for t in std::mem::take(&mut tied) {
                let of_rows = match (&t.of, rows) {
                    (Some(of), Some(rows)) => Some(listed(of, rows)),
                    _ => None,
                };
                let some = match (&t.of, rows) {
                    (Some(of), None) => Some(of.as_slice()),
                    (Some(_), Some(_)) => of_rows.as_deref(),
                    (None, rows) => rows,
                };
                let count = some.map_or(n, <[u32]>::len);
                let Some((cut, more)) = self.cut_by((k, last, !part.deep()), count, some, t.lo, t.hi)? else {
                    match t.of {
                        None => return Ok(None),
                        // (rows that tie so far all stay)
                        Some(of) => out.extend(of),
                    }
                    continue;
                };
                before = before.saturating_add(cut.before);
                part.more |= more;
                let positions = |found: Vec<u32>| match &t.of {
                    Some(of) => listed(&found, of),
                    None => found,
                };
                out.extend(positions(cut.kept));
                for c in cut.tied {
                    let of = c.of.map(positions);
                    match k {
                        // (two values an expression makes may share a place: the next keys do not follow)
                        OrderBy::Made(..) | OrderBy::Unread(..) => out.extend(of.unwrap_or_default()),
                        OrderBy::Column(_) => tied.push(Tied { of, ..c }),
                    }
                }
            }
            if tied.is_empty() {
                break;
            }
        }
        for t in tied {
            let Some(of) = t.of else { continue };
            match part.ties {
                None => out.extend(of),
                Some(turned) => {
                    let upto = t.hi.saturating_add(AFTER).min(of.len());
                    part.more |= upto < of.len();
                    before = before.saturating_add(t.lo.min(of.len()));
                    out.extend(of.get(of_ties(of.len(), (t.lo, upto), turned)).unwrap_or(&[]));
                }
            }
        }
        scan::pool::sort(&mut out);
        part.before = before;
        Ok(Some(match rows {
            Some(rows) => out
                .into_iter()
                .filter_map(|i| rows.get(i as usize).copied())
                .collect(),
            None => out,
        }))
    }

    /// The rows from the `lo`-th to the `hi`-th of `n` rows by `k`, by their positions, and whether others that tie with the last
    /// were left out; `None`: not told so. `near`: they are few with those before them, and are looked for among the rows of the least
    /// value alone. `ties`: no other key follows, and rows that tie come in the order of the table, or the
    /// other way round (`true`).
    fn cut_by(
        &mut self,
        (k, ties, near): (&OrderBy, Option<bool>, bool),
        n: usize,
        rows: Rows<'_>,
        lo: usize,
        hi: usize,
    ) -> Result<Option<(Cut, bool)>, Fail> {
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let _held = self.charge_bytes(
            &move || format!("a page of a list of {n} rows"),
            n.saturating_mul(4),
        )?;
        let reader = match k {
            // (it is made for the first rows of a list alone)
            OrderBy::Unread(..) => return Ok(None),
            OrderBy::Made(p, desc) => Some(Reader::Made(p, *desc, AtomicBool::new(false))),
            OrderBy::Column(k) => match RowPlaces::of(k) {
                Some(p) => Some(Reader::Ids(p)),
                None => Places::of(k, self).map(|places| Reader::Codes(k, places, Vec::new())),
            },
        };
        let (reader, _table) = match reader {
            // (read off the values once each, where the rows are many more)
            Some(Reader::Codes(k, places, _)) if k.values.values.len() <= n / ROWS_PER_KEPT => {
                let card = k.values.values.len();
                let held = self.charge_bytes(
                    &move || format!("the order of {card} values"),
                    card.saturating_mul(8),
                )?;
                let table = scan::pool::filled(card, |from, out: &mut [u64]| {
                    for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
                        places.fill(at, out);
                    }
                });
                (Some(Reader::Codes(k, places, table)), Some(held))
            }
            Some(Reader::Codes(k, places, table)) => {
                let of = super::NumberPlaces::loaded(k);
                let numbers = of.map(|of| Reader::Numbers(k, of));
                (Some(numbers.unwrap_or(Reader::Codes(k, places, table))), None)
            }
            r => (r, None),
        };
        let alone = |e: Equal| {
            let cut = Cut {
                before: e.before,
                kept: e.rows,
                tied: Vec::new(),
            };
            (cut, e.more)
        };
        // (many rows to a value, and the page among those of the least one: the rest is not read)
        if let (Some(turned), Some(Reader::Codes(k, _, table))) = (ties, &reader)
            && !table.is_empty()
            && lo < DEEP
            && let Some(r) = &reader
        {
            // (a blank that no row holds is no value)
            let bare = k.lut.reads_itself() && !self.blank_code_kept(&k.own)?;
            let blanks = if bare {
                k.values.values.blank_codes()
            } else {
                Vec::new()
            };
            let own = table.iter().enumerate().filter(|(c, _)| !blanks.contains(c));
            if let Some(least) = own.map(|(_, p)| *p).min()
                && let Some(found) = first_equal(n, least, (lo, hi, turned), |at, out| r.fill(rows, at, out))
                && !r.odd()
            {
                return Ok(Some(alone(found)));
            }
        }
        // (elsewhere the rows of each value are counted once, which says how many tie; a sample would only guess)
        if near {
            return Ok(None);
        }
        for wide in [WIDE, WIDE.saturating_mul(WIDER)] {
            let found = match (&reader, k) {
                (Some(r), _) => {
                    let (from, to) = match n <= FEW_ROWS {
                        true => (0, u64::MAX),
                        false => {
                            let at = sampled(n, SAMPLED);
                            let mut some = scan::pool::table(at.len(), |i| {
                                let mut one = [0u64];
                                r.fill(rows, at.get(i).copied().unwrap_or(0), &mut one);
                                let [one] = one;
                                one
                            });
                            some.sort_unstable();
                            let (a, b) = bounds(some.len(), n, lo, hi, wide);
                            let place =
                                |i: Option<usize>, or| i.and_then(|i| some.get(i).copied()).unwrap_or(or);
                            (place(a, 0), place(b, u64::MAX))
                        }
                    };
                    // (the page is all of one value, but for bad luck)
                    if let Some(turned) = ties.filter(|_| from == to)
                        && let Some(found) =
                            equal_rows(n, from, (lo, hi, turned), |at, out| r.fill(rows, at, out))
                        && !r.odd()
                    {
                        return Ok(Some(alone(found)));
                    }
                    let spans = |from: usize, to: usize| match (r, rows) {
                        (Reader::Ids(p), None) => p.ends(from, to),
                        _ => None,
                    };
                    between((n, spans), from, to, |at, out| r.fill(rows, at, out))
                }
                (None, OrderBy::Column(k)) => self.few_texts(k, n, rows, (lo, hi), wide),
                (None, OrderBy::Made(..) | OrderBy::Unread(..)) => None,
            };
            let Some((before, found)) = found.filter(|_| !reader.as_ref().is_some_and(Reader::odd)) else {
                return Ok(None);
            };
            if before > lo || before.saturating_add(found.len()) < hi {
                continue;
            }
            let _places = self.charge_bytes(
                &|| format!("the places of {} rows", found.len()),
                found.len().saturating_mul(16),
            )?;
            let of_rows = rows.map(|rows| listed(&found, rows));
            let some = of_rows.as_ref().unwrap_or(&found);
            let read = |r: &Reader<'_>| {
                scan::pool::filled(some.len(), |from, out: &mut [u64]| {
                    for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
                        r.fill(Some(some), at, out);
                    }
                })
            };
            let (places, odd) = match (&reader, k) {
                (Some(r), _) => (read(r), r.odd()),
                (None, OrderBy::Column(k)) => {
                    let codes = scan::pool::filled(some.len(), |from, out: &mut [u32]| {
                        for (at, out) in (from..).step_by(BLOCK).zip(out.chunks_mut(BLOCK)) {
                            read_rows(&k.own, some, at, out, |c| c);
                            k.lut.grouped(out);
                        }
                    });
                    let r = Reader::Codes(k, Places::of_texts(k, self, codes), Vec::new());
                    (read(&r), r.odd())
                }
                (None, OrderBy::Made(..) | OrderBy::Unread(..)) => return Ok(None),
            };
            return Ok(match odd {
                true => None,
                false => cut(found, &places, before, lo, hi).map(|cut| (cut, false)),
            });
        }
        Ok(None)
    }

    /// The rows from `lo` to `hi` by `k`, a column of many texts, among others as [`between`] gives them: looked for
    /// again among those found, until the texts to order are few.
    fn few_texts(
        &self,
        k: &OrderKey,
        n: usize,
        rows: Rows<'_>,
        (lo, hi): (usize, usize),
        wide: usize,
    ) -> Option<(usize, Vec<u32>)> {
        let (mut before, mut found) = self.texts_between(k, n, rows, (lo, hi), wide)?;
        while found.len() > FEW_TEXTS && before <= lo && before.saturating_add(found.len()) >= hi {
            let of_rows = rows.map(|rows| listed(&found, rows));
            let some = of_rows.as_ref().unwrap_or(&found);
            let (less, among) =
                self.texts_between(k, some.len(), Some(some), (lo - before, hi - before), wide)?;
            // (many equal texts: they all stay)
            if among.len() > found.len() / 2 {
                break;
            }
            before = before.saturating_add(less);
            found = listed(&among, &found);
        }
        Some((before, found))
    }

    /// [`between`] of a column of many texts, two of which the rows from `lo` to `hi` are between: each text is
    /// compared with the two.
    fn texts_between(
        &self,
        k: &OrderKey,
        n: usize,
        rows: Rows<'_>,
        (lo, hi): (usize, usize),
        wide: usize,
    ) -> Option<(usize, Vec<u32>)> {
        let (lang, d) = (self.lang, k.values.as_ref());
        d.values.ready();
        let odd = AtomicBool::new(false);
        let read = |code: u32, f: &mut dyn FnMut(Option<&str>)| {
            if let Some(t) = d.values.text_in_place(code as usize) {
                return f(Some(t));
            }
            d.values.with(code as usize, |v| match v {
                CellValue::Text(t) => f(Some(t)),
                CellValue::Null => f(None),
                _ => odd.store(true, Relaxed),
            });
        };
        let own = k.own.codes.col();
        let code = |i: usize| {
            let row = rows.map_or(i, |rows| rows.get(i).map_or(0, |r| *r as usize));
            k.value_code(own.get(row))
        };
        let (from, to) = match n <= FEW_TEXTS {
            true => (None, None),
            false => {
                let at = sampled(n, SAMPLED_TEXTS);
                let one = |i: usize| {
                    let mut text = None;
                    read(code(at.get(i).copied().unwrap_or(0)), &mut |t| {
                        text = t.map(|t| (lang.sort_key_without_case(t), t.to_string()));
                    });
                    text
                };
                let mut some = scan::pool::map(at.len(), one)?;
                some.sort_unstable();
                if k.desc {
                    some.reverse();
                }
                let (a, b) = bounds(some.len(), n, lo, hi, wide);
                // (`Some(None)`: a blank)
                let bound = |t: &Option<(Vec<u8>, String)>| t.as_ref().map(|(_, t)| Bound::new(lang, t));
                let of = |i: Option<usize>| i.and_then(|i| some.get(i)).map(bound);
                (of(a), of(b))
            }
        };
        // the place of a text beside a bound (compared where it is: a key made of each takes several times longer)
        let beside = |t: Option<&str>, bound: &Option<Bound>| {
            let o = match (t, bound) {
                (Some(t), Some(b)) => b.place_of(t),
                (t, b) => t.is_some().cmp(&b.is_some()),
            };
            if k.desc { o.reverse() } else { o }
        };
        let class = |code: u32| -> u64 {
            let mut class = 1;
            read(code, &mut |t| {
                if from.as_ref().is_some_and(|f| beside(t, f).is_lt()) {
                    class = 0;
                } else if to.as_ref().is_some_and(|l| beside(t, l).is_gt()) {
                    class = 2;
                }
            });
            class
        };
        let found = if n < d.values.len() {
            // (fewer rows than texts: those of the rows)
            between((n, |_, _| None), 1, 1, |from, out| {
                let mut codes = [0u32; BLOCK];
                let codes = codes.get_mut(..out.len()).unwrap_or(&mut []);
                codes_of(k, rows, from, codes);
                out.iter_mut().zip(codes).for_each(|(o, c)| *o = class(*c));
            })
        } else {
            let table = scan::pool::table(d.values.len(), |c| class(u32::try_from(c).unwrap_or(0)));
            let r = Reader::Between(k, table);
            between((n, |_, _| None), 1, 1, |at, out| r.fill(rows, at, out))
        };
        found.filter(|_| !odd.load(Relaxed))
    }

    /// The rows of `source` that hold the `take` ones after the first `skip` in the order of `keys`, with every
    /// row that ties with one of them, in the order `source` lists them. `None`: another source or order, or a page
    /// that is not deep.
    pub(in crate::preview::general) fn listed_page(
        &mut self,
        skip: usize,
        take: usize,
        source: &Expr,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Page>, Fail> {
        let part = Part {
            skip,
            ..Part::first(take)
        };
        match part.deep() {
            true => self.rows_of_part(part, source, keys, s),
            false => Ok(None),
        }
    }

    /// [`Engine::listed_page`], deep or not, in the order of `WINDOW`, which puts the blanks of each key where
    /// `blanks` says.
    pub(in crate::preview::general) fn window_rows(
        &mut self,
        skip: usize,
        take: usize,
        source: &Expr,
        keys: &[(&Expr, bool)],
        blanks: Vec<BlankPlace>,
        s: &Scope,
    ) -> Result<Option<Page>, Fail> {
        let part = Part {
            skip,
            blanks: Some(blanks),
            ..Part::first(take)
        };
        self.rows_of_part(part, source, keys, s)
    }

    fn rows_of_part(
        &mut self,
        mut part: Part,
        source: &Expr,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Page>, Fail> {
        if off() || self.store.is_none() || keys.is_empty() || part.take == 0 {
            return Ok(None);
        }
        let keys: Vec<(Expr, bool)> = keys.iter().map(|(e, d)| ((*e).clone(), *d)).collect();
        let first = self.fewer_rows(&mut part, source, &keys, Vec::new(), s, 0)?;
        Ok(first.map(|first| {
            hit();
            #[cfg(test)]
            PAGES.with(|c| c.set(c.get().saturating_add(usize::from(part.before > 0))));
            Page {
                first,
                before: part.before,
                table: part.table,
            }
        }))
    }

    /// Whether the order `part` asks for by `keys`, of rows of `t`, is `TOPN`'s: where the blanks would be
    /// elsewhere, there is none.
    pub(super) fn ordered_as_first(
        &mut self,
        part: &mut Part,
        keys: &[OrderBy],
        t: TabId,
    ) -> Result<bool, Fail> {
        part.table = Some(t);
        for (k, blank) in keys.iter().zip(part.blanks.iter().flatten()) {
            let OrderBy::Column(k) = k else {
                return Ok(false);
            };
            if *blank == BlankPlace::First || (k.lut.reads_itself() && !self.blank_code_kept(&k.own)?) {
                continue;
            }
            // (a blank text is before the others, a blank number before zero)
            if *blank == BlankPlace::Last || !none_negative(&k.values) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Whether no two rows of the table `t` have the same value in its column `c`.
    pub(in crate::preview::general) fn once_each(
        &mut self,
        c: ColId,
        t: Option<TabId>,
    ) -> Result<bool, Fail> {
        let Some(t) = t else {
            return Ok(false);
        };
        if self.col_table(c)? != t {
            return Ok(false);
        }
        let (n, d) = (self.rows(t)?, self.col(c)?);
        Ok(d.values.len() == n.saturating_add(1) && !self.blank_code_kept(&d)?)
    }

    /// `f` of what the variable `source` names, where it is defined, when it is one of the query not evaluated
    /// yet; else of `source` itself.
    pub(super) fn where_defined<T>(
        &mut self,
        source: &Expr,
        s: &Scope,
        f: impl FnOnce(&mut Self, &Expr, &Scope) -> Result<T, Fail>,
    ) -> Result<T, Fail> {
        let Some(l) = waiting(source, s) else {
            return f(self, source, s);
        };
        let fc = FCtx::default();
        let scope = Scope {
            fc: &fc,
            rc: &[],
            env: &l.env,
            depth: 0,
            mdepth: 0,
        };
        let saved = self.take_dynamic();
        let r = f(self, &l.expr, &scope);
        self.restore_dynamic(saved);
        r
    }

    /// What `source`, a `TOPN` in the order opposite to `keys`, keeps, without rows that are not among its last
    /// `n`: `TOPN(100, TOPN(10100, list, [amount], DESC), [amount], ASC)`, a page of the list. `None`: another
    /// source.
    pub(in crate::preview::general) fn last_of_first(
        &mut self,
        n: f64,
        source: &Expr,
        keys: &[(&Expr, bool)],
        s: &Scope,
    ) -> Result<Option<Tab>, Fail> {
        if off() || self.store.is_none() || !(1.0..f64::from(u32::MAX)).contains(&n) {
            return Ok(None);
        }
        // (a key that reads a variable may read another where the source is defined)
        if keys.is_empty() || !keys.iter().all(|(e, _)| matches!(e, Expr::Column { .. })) {
            return Ok(None);
        }
        self.where_defined(source, s, |eng, source, s| {
            let Expr::Call { name, args, .. } = source else {
                return Ok(None);
            };
            let (true, Some(count), Some(of)) =
                (name.eq_ignore_ascii_case("TOPN"), arg(args, 0), arg(args, 1))
            else {
                return Ok(None);
            };
            let inner = Self::order_args(args, 2, true);
            let opposite = |((a, x), (b, y)): (&(&Expr, bool), &(&Expr, bool))| x != y && same_column(a, b);
            let Some(leading) = inner.get(..keys.len()) else {
                return Ok(None);
            };
            if !leading.iter().zip(keys).all(opposite) {
                return Ok(None);
            }
            let upto = num(&eng.scalar(count, s)?)?.unwrap_or(0.0);
            if !(1.0..f64::from(u32::MAX)).contains(&upto) {
                return Ok(None);
            }
            let (upto, take) = (upto as usize, n as usize);
            // (ordered by its first keys alone: rows that tie on them may all be the page's)
            let page = eng.listed_page(upto.saturating_sub(take), take, of, leading, s)?;
            let Some(page) = page else {
                return Ok(None);
            };
            let left = upto.saturating_sub(page.before);
            eng.top_n_kept(left as f64, page.first, &inner, s).map(Some)
        })
    }
}

#[cfg(test)]
thread_local! {
    static PAGES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// How many pages were found without the rows before them on this thread (tests).
#[cfg(test)]
pub(in crate::preview::general) fn page_hits() -> usize {
    PAGES.with(std::cell::Cell::get)
}

/// Whether no value of `d` is under zero.
fn none_negative(d: &ColData) -> bool {
    if d.values.texts() {
        return true;
    }
    d.values.ready();
    let n = d.values.len();
    let negative = |c: usize| {
        d.values.with(c, |v| match v {
            CellValue::Int(n) | CellValue::Decimal(n) => *n < 0,
            CellValue::Real(x) | CellValue::DateTime(x) => *x < 0.0 || x.is_nan(),
            CellValue::Null | CellValue::Bool(_) | CellValue::Text(_) => false,
        })
    };
    let task = |i: usize| {
        let from = i.saturating_mul(TASK);
        !(from..from.saturating_add(TASK).min(n)).any(negative)
    };
    scan::pool::map(n.div_ceil(TASK), task).is_some_and(|all| all.into_iter().all(|none| none))
}

/// The variable of the query `source` names, not evaluated yet.
fn waiting(source: &Expr, s: &Scope) -> Option<Rc<Lazy>> {
    let named = |e: &Expr, env: &Env| {
        let Expr::Name { name, .. } = e else {
            return None;
        };
        let lower = name.to_lowercase();
        match env.iter().rev().find(|(x, _)| *x == lower) {
            Some((_, Bind::L(l))) if l.cell.get().is_none() && l.fact.is_none() => Some(Rc::clone(l)),
            _ => None,
        }
    };
    let mut l = named(source, s.env)?;
    // (`VAR a = b`)
    for _ in 0..MAX_WRAPPERS {
        match named(&l.expr, &l.env) {
            Some(next) => l = next,
            None => break,
        }
    }
    Some(l)
}

/// Whether two order keys are one column, as they are written.
fn same_column(a: &Expr, b: &Expr) -> bool {
    match (a, b) {
        (
            Expr::Column {
                table: ta,
                name: a,
                variation: None,
                ..
            },
            Expr::Column {
                table: tb,
                name: b,
                variation: None,
                ..
            },
        ) => {
            let table = match (ta, tb) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                (None, None) => true,
                _ => false,
            };
            table && a.eq_ignore_ascii_case(b)
        }
        _ => false,
    }
}
