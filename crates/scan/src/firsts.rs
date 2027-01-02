//! The first groups of several columns together by what their rows count or add up to, counted while the groups are
//! told apart (`docs/dev/column-store.md`, "Groups told apart by their hash").
//!
//! An id and a number make nearly as many groups as there are rows. To list them all, number the rows by them and add
//! up by these numbers is to go through the rows four times and through memory in no order each time, for a hundred
//! groups shown. Here the rows are dealt once, by a hash of what they hold together, into parts whose groups a
//! nearest cache holds; a part is added up as its groups are met, and gives only those that may be among the first: the
//! place of the last one wanted, among the parts done, says which.
//!
//! Role: group row (fast-path)

use bicraft_env::seams::Seam;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::combined::{Reader, Scratches, pool_or_one};
use crate::exact::CellSums;
use crate::{Added, BLOCK, KeyPart, MORSEL, MORSEL_ROWS, Selection, pool};

/// Rows a part has, about: its groups and what they add up to then stay in a core's own cache.
const PART_ROWS: Seam = Seam::new(
    "scan::firsts::PART_ROWS",
    if cfg!(test) { 1 << 4 } else { 1 << 14 },
)
.or(1 << 14);
/// Most parts: a thread writes to all of them by turns.
const MOST_PARTS: Seam = Seam::new("scan::firsts::MOST_PARTS", 1 << 10).among(&[1, 2, 4, 64]);

/// Codes put in order for each row kept, at most, to tell ties apart: a row that ties costs as much further on.
const ROWS_TO_ORDER: Seam = Seam::new("scan::firsts::ROWS_TO_ORDER", 16);

/// Groups of a part that tie from which a column that takes long to put in order is ([`Then::dear`]).
const TIES: Seam = Seam::new("scan::firsts::TIES", if cfg!(test) { 2 } else { 1 << 8 }).or(1 << 8);

/// Groups kept from which those of several parts are looked at together.
const CUT_AT: Seam = Seam::new("scan::firsts::CUT_AT", if cfg!(test) { 1 << 4 } else { 1 << 12 }).or(1 << 12);

/// Doubles whose sum, made as doubles are added, is the double nearest to it.
pub(crate) const EXACT_ROWS: u32 = 2;

/// What is asked of the groups.
pub struct Asked<'a> {
    /// What each row brings to its group; `None`: the rows are counted.
    pub brings: Option<&'a Added<'a>>,
    /// How many groups are wanted.
    pub take: usize,
    /// What tells apart those that tie: a column, by its place, and what makes a place for each of its codes, the least
    /// first. It is made where the rows kept are not few beside these codes.
    pub then: Option<Then<'a>>,
    /// The groups there are, by the codes of each, one per column; empty: every one.
    pub among: &'a [u32],
}

/// What tells apart the groups that tie ([`Asked::then`]).
#[derive(Clone, Copy)]
pub struct Then<'a> {
    /// The column, by its place.
    pub column: usize,
    /// Makes the place of each of its codes.
    pub places: &'a dyn Fn() -> Vec<u64>,
    /// Whether that takes long: the places are then made where many groups tie in the first part that is added up, and nowhere else.
    pub dear: bool,
}

/// What a group adds up to: how many of its rows bring something, and the sum of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Sum {
    Rows(u32),
    Whole(u32, i64),
    Real(u32, f64),
}

/// The groups found, in the order of their first rows.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Firsts {
    /// The codes of each, one per column.
    pub codes: Vec<u32>,
    pub sums: Vec<Sum>,
    /// How many groups the rows make.
    pub groups: usize,
}

/// The place of a group: by what it adds up to, then by [`Asked::then`].
type Place = (u64, u64);

/// A group that may be among the first.
#[derive(Clone, Copy)]
struct Found {
    place: Place,
    row: u32,
    key: u64,
    sum: Sum,
}

/// The selected rows of a morsel, part after part, each in their order.
#[derive(Default, Clone)]
pub(crate) struct Dealt {
    pub(crate) keys: Vec<u64>,
    /// The bits of what each brings, a column for each number brought.
    pub(crate) brought: Vec<Vec<u64>>,
    /// Each one's place in the morsel.
    pub(crate) rows: Vec<u16>,
    /// Where each part ends.
    pub(crate) ends: Vec<u32>,
}

// (a row's place in its morsel fits)
const _: () = assert!(MORSEL_ROWS <= 1 << 16);

/// Spreads what a row holds over the parts, by its highest bits, and over the places of a part, by the next ones.
#[inline(always)]
pub(crate) fn mixed(k: u64) -> u64 {
    // (the odd number nearest 2^64 over the golden ratio: Knuth, TAOCP 3, 6.4)
    (k ^ (k >> 32)).wrapping_mul(0x9E37_79B9_7F4A_7C15)
}

/// The part of the numbers of `bits` highest bits.
#[inline(always)]
fn high(h: u64, bits: u32) -> usize {
    // (none: 0, where a shift by 64 has no meaning)
    (h >> 1 >> (63 - bits.min(63))) as usize
}

impl Dealt {
    /// These rows, still as they were read, dealt to 2^`bits` parts.
    fn to_parts(&self, bits: u32) -> Dealt {
        let mut ends = vec![0u32; 1 << bits];
        if bits == 0 {
            ends = vec![self.keys.len() as u32];
            return Dealt { ends, ..self.clone() };
        }
        let parts: Vec<u16> = self.keys.iter().map(|k| high(mixed(*k), bits) as u16).collect();
        for p in &parts {
            if let Some(n) = ends.get_mut(usize::from(*p)) {
                *n = n.wrapping_add(1);
            }
        }
        let mut before = 0u32;
        for n in &mut ends {
            before = before.wrapping_add(std::mem::replace(n, before));
        }
        // (each part starts where its rows are written; once they are, it is where the next one starts)
        let mut out = Dealt {
            keys: vec![0; self.keys.len()],
            brought: self.brought.iter().map(|b| vec![0; b.len()]).collect(),
            rows: vec![0; self.rows.len()],
            ends: Vec::new(),
        };
        // (a column after the other: each row goes where it is told once)
        let several = self.brought.len() > 1;
        let mut placed: Vec<u32> = Vec::with_capacity(if several { parts.len() } else { 0 });
        let mut alone = self
            .brought
            .first()
            .filter(|_| !several)
            .map_or(&[][..], Vec::as_slice)
            .iter();
        for ((k, row), p) in self.keys.iter().zip(&self.rows).zip(&parts) {
            let Some(at) = ends.get_mut(usize::from(*p)) else {
                continue;
            };
            let to = *at as usize;
            *at = at.wrapping_add(1);
            if let (Some(key), Some(slot)) = (out.keys.get_mut(to), out.rows.get_mut(to)) {
                (*key, *slot) = (*k, *row);
            }
            if several {
                placed.push(to as u32);
            } else if let (Some(x), Some(slot)) =
                (alone.next(), out.brought.first_mut().and_then(|b| b.get_mut(to)))
            {
                *slot = *x;
            }
        }
        for (from, into) in self.brought.iter().zip(&mut out.brought).filter(|_| several) {
            for (x, to) in from.iter().zip(&placed) {
                if let Some(slot) = into.get_mut(*to as usize) {
                    *slot = *x;
                }
            }
        }
        out.ends = ends;
        out
    }

    fn clear(&mut self) {
        self.keys.clear();
        self.brought.iter_mut().for_each(Vec::clear);
        self.rows.clear();
    }

    /// Where the rows of part `p` are.
    pub(crate) fn at(&self, p: usize) -> std::ops::Range<usize> {
        let end = |p: usize| self.ends.get(p).map_or(0, |e| *e as usize);
        p.checked_sub(1).map_or(0, end)..end(p)
    }
}

/// What a thread adds a part up in.
#[derive(Default)]
pub(crate) struct Room {
    /// What is held at each place, and the number of its group; [`FREE`] where nothing is.
    held: Vec<(u64, u32)>,
    pub(crate) keys: Vec<u64>,
    pub(crate) rows: Vec<u32>,
    pub(crate) counts: Vec<u32>,
    wholes: Vec<i64>,
    /// Decimal numbers added as doubles are, and each one with its group.
    sums: Vec<f64>,
    of: Vec<u32>,
    reals: Vec<f64>,
}

/// A free place: no combination is past the product of the columns' codes, which 64 bits hold.
const FREE: u32 = u32::MAX;

impl Room {
    /// The number of `key`'s group, a new one when it is met for the first time, at `row`.
    #[inline(always)]
    pub(crate) fn group(&mut self, key: u64, row: u32, (bits, mask): (u32, usize)) -> usize {
        // (the highest bits chose the part)
        let mut at = high(mixed(key) << bits, mask.count_ones());
        loop {
            // (never full: it has twice as many places as there are rows)
            let Some((held, group)) = self.held.get_mut(at & mask) else {
                return usize::MAX;
            };
            if *group == FREE {
                (*held, *group) = (key, self.keys.len() as u32);
                self.keys.push(key);
                self.rows.push(row);
                self.counts.push(0);
                return self.keys.len().wrapping_sub(1);
            }
            if *held == key {
                return *group as usize;
            }
            at = at.wrapping_add(1);
        }
    }

    pub(crate) fn count(&mut self, g: usize) {
        if let Some(n) = self.counts.get_mut(g) {
            *n = n.wrapping_add(1);
        }
    }

    /// Makes room for the rows of part `p`; the places there are, less one.
    fn empty(&mut self, dealt: &[Dealt], p: usize) -> usize {
        self.empty_for(dealt.iter().map(|d| d.at(p).len()).sum())
    }

    /// The same for `rows` rows.
    pub(crate) fn empty_for(&mut self, rows: usize) -> usize {
        let mask = rows.saturating_mul(2).next_power_of_two().wrapping_sub(1);
        self.held.clear();
        self.held.resize(mask.wrapping_add(1), (0, FREE));
        self.keys.clear();
        self.rows.clear();
        self.counts.clear();
        self.wholes.clear();
        self.sums.clear();
        self.of.clear();
        self.reals.clear();
        mask
    }

    /// Counts the rows of part `p`, and puts the first row of its group, from 1 on, at each row's place in `own`.
    fn number(&mut self, dealt: &[Dealt], p: usize, bits: u32, own: &[AtomicU32]) {
        let mask = self.empty(dealt, p);
        for (m, d) in dealt.iter().enumerate() {
            let at = d.at(p);
            let from = m.wrapping_mul(MORSEL.get()) as u32;
            let keys = d.keys.get(at.clone()).unwrap_or(&[]);
            for (k, r) in keys.iter().zip(d.rows.get(at).unwrap_or(&[])) {
                let row = from.wrapping_add(u32::from(*r));
                let g = self.group(*k, row, (bits, mask));
                self.count(g);
                if let (Some(slot), Some(first)) = (own.get(row as usize), self.rows.get(g)) {
                    slot.store(first.wrapping_add(1), Ordering::Relaxed);
                }
            }
        }
    }

    /// Adds up the rows of part `p`.
    fn add(&mut self, dealt: &[Dealt], p: usize, bits: u32, brings: Option<&Added<'_>>) -> Option<CellSums> {
        let mask = self.empty(dealt, p);
        for (m, d) in dealt.iter().enumerate() {
            let at = d.at(p);
            let from = m.wrapping_mul(MORSEL.get()) as u32;
            let keys = d.keys.get(at.clone()).unwrap_or(&[]);
            let each = keys.iter().zip(d.rows.get(at.clone()).unwrap_or(&[]));
            let brought = d.brought.first().and_then(|b| b.get(at)).unwrap_or(&[]);
            match brings.map(Added::is_whole) {
                None => {
                    for (k, r) in each {
                        let g = self.group(*k, from.wrapping_add(u32::from(*r)), (bits, mask));
                        self.count(g);
                    }
                }
                Some(true) => {
                    for ((k, r), x) in each.zip(brought) {
                        let g = self.group(*k, from.wrapping_add(u32::from(*r)), (bits, mask));
                        self.wholes.resize(self.keys.len(), 0);
                        if *x as i64 != Added::NO_WHOLE {
                            self.count(g);
                            if let Some(s) = self.wholes.get_mut(g) {
                                *s = s.wrapping_add(*x as i64);
                            }
                        }
                    }
                }
                Some(false) => {
                    for ((k, r), x) in each.zip(brought) {
                        let g = self.group(*k, from.wrapping_add(u32::from(*r)), (bits, mask));
                        self.sums.resize(self.keys.len(), 0.0);
                        if *x != Added::NO_REAL {
                            self.count(g);
                            let x = f64::from_bits(*x);
                            if let Some(s) = self.sums.get_mut(g) {
                                *s += x;
                            }
                            self.of.push(g as u32);
                            self.reals.push(x);
                        }
                    }
                }
            }
        }
        if brings.is_none_or(Added::is_whole) {
            return None;
        }
        // (one number is its sum, and a double added to another is what is nearest to theirs: longer groups are added
        // without an error)
        let long = |g: &u32| self.counts.get(*g as usize).is_some_and(|n| *n > EXACT_ROWS);
        if !self.of.iter().any(long) {
            return None;
        }
        let rows = self.of.iter().zip(&self.reals).filter(|(g, _)| long(g));
        let (of, reals): (Vec<u32>, Vec<f64>) = rows.map(|(g, x)| (*g, *x)).unzip();
        let mut sums = CellSums::new(self.keys.len());
        sums.add(&of, &reals);
        Some(sums)
    }
}

/// Who tells what the selected rows of a block hold together.
pub(crate) trait Holds: Sync {
    /// Calls `f(row, what it holds)` for each selected row of `start..start + len`.
    fn each(&self, start: usize, len: usize, scr: &mut Scratches, f: impl FnMut(usize, u64));
}

impl Holds for Reader<'_> {
    fn each(&self, start: usize, len: usize, scr: &mut Scratches, f: impl FnMut(usize, u64)) {
        Reader::each(self, start, len, scr, f);
    }
}

/// A number for each row, all of them selected.
struct ByRow<F>(F);

impl<F: Fn(usize) -> u64 + Sync> Holds for ByRow<F> {
    fn each(&self, start: usize, len: usize, _: &mut Scratches, mut f: impl FnMut(usize, u64)) {
        (start..start.saturating_add(len)).for_each(|row| f(row, (self.0)(row)));
    }
}

/// The groups of `n` rows by `key`, numbered in the order of their first rows: that of each row, and the first row of
/// each. `None`: more rows than 32 bits tell, or a worker failed.
pub fn told_apart(n: usize, key: impl Fn(usize) -> u64 + Sync) -> Option<(Vec<u32>, Vec<u32>)> {
    let made = numbered(&Selection::all(n), &ByRow(key), |row, _| u64::from(row))?;
    Some((made.ids, made.first.into_iter().map(|row| row as u32).collect()))
}

/// The rows of `sel` that hold one of `among`, by morsels, each dealt to the same 2^k parts; k, and how many they are.
/// `None`: more rows than 32 bits tell, or a worker failed.
pub(crate) fn deal(
    sel: &Selection<'_>,
    read: &impl Holds,
    among: Option<&Among>,
    brings: &[&Added<'_>],
) -> Option<(Vec<Dealt>, u32, usize)> {
    // (a row is told by 32 bits)
    u32::try_from(sel.rows).ok()?;
    let bits_for = |rows: usize| {
        let parts = (rows / PART_ROWS.get().max(1))
            .max(1)
            .next_power_of_two()
            .min(MOST_PARTS.get());
        parts.trailing_zeros()
    };
    // (rows a filter leaves are counted before they are dealt: a few make one part)
    let now = (!sel.filtered() && among.is_none()).then(|| bits_for(sel.rows));
    let morsels = sel.rows.div_ceil(MORSEL.get());
    // (what a thread reads a morsel in is kept for its next one: fresh memory costs as much as the reading)
    let made = crate::morsels(
        sel.rows,
        crate::configured_threads(),
        || (Dealt::default(), Vec::new()),
        |(room, out): &mut (Dealt, Vec<(usize, Dealt)>), start, end| {
            room.clear();
            read_morsel((read, among), start, end, brings, room);
            let own = match now {
                Some(bits) => room.to_parts(bits),
                None => room.clone(),
            };
            out.push((start / MORSEL.get(), own));
        },
    )?;
    let mut dealt: Vec<Dealt> = Vec::new();
    dealt.resize_with(morsels, Dealt::default);
    for (m, own) in made.into_iter().flat_map(|(_, own)| own) {
        if let Some(slot) = dealt.get_mut(m) {
            *slot = own;
        }
    }
    let kept: usize = dealt.iter().map(|d| d.keys.len()).sum();
    let bits = now.unwrap_or_else(|| bits_for(kept));
    if now.is_none() {
        dealt = pool_or_one(kept, morsels, |m| dealt.get(m).map(|d| d.to_parts(bits)))?
            .into_iter()
            .collect::<Option<_>>()?;
    }
    Some((dealt, bits, kept))
}

/// The bytes [`firsts`] holds at once for `kept` rows.
pub fn firsts_bytes(kept: usize) -> usize {
    // (dealt: what a row holds, what it brings, its place; a morsel for each thread twice)
    kept.saturating_mul(8 + 8 + 2).saturating_add(1 << 22)
}

/// The groups that the rows of `sel` make by `parts` and that are among the first `take` by `place`, the least first, with
/// those that tie with the last one; `place` gives none for a group that is none. `None`: the columns make more
/// combinations than 64 bits count, a sum may pass 64 bits, or a worker failed.
pub fn firsts(
    sel: &Selection<'_>,
    parts: &[KeyPart<'_>],
    asked: &Asked<'_>,
    place: impl Fn(&Sum) -> Option<u64> + Sync,
) -> Option<Firsts> {
    let (brings, take) = (asked.brings, asked.take);
    if !brings.is_none_or(|b| b.read_by_blocks(sel.rows)) {
        return None;
    }
    let whole = brings.map(Added::is_whole);
    let cards: Vec<usize> = parts.iter().map(|p| p.card).collect();
    let among = (!asked.among.is_empty()).then(|| Among::new(&cards, asked.among));
    // (those of `among` are told by their codes)
    let (read, told) = match among {
        None => Reader::with_codes(sel, parts)?,
        Some(_) => Reader::with_strides(sel, parts)?,
    };
    let (dealt, bits, kept) = deal(sel, &read, among.as_ref(), brings.as_slice())?;
    // the place past which no group is wanted, from the parts done
    let last = Mutex::new((u64::MAX, u64::MAX));
    let best: Mutex<Vec<Place>> = Mutex::default();
    let wanted = || last.lock().map_or((u64::MAX, u64::MAX), |l| *l);
    let count = 1usize << bits;
    // what the group `g` of a part adds up to, `sums` made of its rows
    let summed = |room: &Room, sums: &Option<CellSums>, g: usize, n: u32| match whole {
        None => Sum::Rows(n),
        Some(true) => Sum::Whole(n, room.wholes.get(g).copied().unwrap_or(0)),
        Some(false) => Sum::Real(
            n,
            match sums {
                Some(exact) if n > EXACT_ROWS => exact.sum(g).0.value(),
                _ => room.sums.get(g).copied().unwrap_or(0.0),
            },
        ),
    };
    // whether many groups of the first part tie with the last one wanted
    let many_tie = || {
        let mut room = Room::default();
        let sums = room.add(&dealt, 0, bits, brings);
        let each = room.counts.iter().enumerate();
        let mut places: Vec<u64> = each
            .filter_map(|(g, n)| place(&summed(&room, &sums, g, *n)))
            .collect();
        let Some(at) = take.checked_sub(1).filter(|at| *at < places.len()) else {
            return false;
        };
        let last = *places.select_nth_unstable(at).1;
        places.iter().filter(|p| **p == last).count() > take.max(TIES.get())
    };
    let places = asked.then.filter(|then| {
        let codes = cards.get(then.column).copied().unwrap_or(0);
        codes <= kept.saturating_mul(ROWS_TO_ORDER.get()) && (!then.dear || count > 1 && many_tie())
    });
    let places = places.map(|then| (then.column, (then.places)()));
    let then = |key: u64| {
        places.as_ref().map_or(0, |(c, places)| {
            places
                .get(told.code(*c, key) as usize)
                .copied()
                .unwrap_or(u64::MAX)
        })
    };
    // (a few tasks a thread: each keeps its room from a part to the next)
    let tasks = count.min(crate::pieces(crate::configured_threads()));
    let share = count.div_ceil(tasks.max(1)).max(1);
    let found = pool_or_one(kept, count.div_ceil(share), |t| {
        let mut room = Room::default();
        let (mut out, mut own, mut groups) = (Vec::new(), Vec::new(), 0usize);
        let mut looked = CUT_AT.get();
        for p in (t.saturating_mul(share)..count).take(share) {
            let sums = room.add(&dealt, p, bits, brings);
            groups = groups.saturating_add(room.keys.len());
            own.clear();
            let most = wanted();
            for (g, ((key, row), n)) in room.keys.iter().zip(&room.rows).zip(&room.counts).enumerate() {
                let sum = summed(&room, &sums, g, *n);
                let (row, key) = (*row, *key);
                let place = place(&sum).filter(|p| *p <= most.0).map(|p| (p, then(key)));
                if let Some(place) = place.filter(|p| *p <= most) {
                    own.push(Found { place, row, key, sum });
                }
            }
            cut(&mut own, take);
            let least = best.lock().ok().and_then(|mut b| lowest(&mut b, &own, take));
            if let (Some(least), Ok(mut last)) = (least, last.lock()) {
                *last = least.min(*last);
                own.retain(|f: &Found| f.place <= least);
            }
            out.extend_from_slice(&own);
            // (of many that tie in the first parts, few do among all: looked at again each time they are twice as many)
            if out.len() > looked {
                let most = wanted();
                out.retain(|f| f.place <= most);
                looked = out.len().saturating_mul(2).max(CUT_AT.get());
            }
        }
        (out, groups)
    })?;
    let groups = found.iter().map(|(_, n)| n).sum();
    let most = wanted();
    let mut all: Vec<Found> = Vec::new();
    for (of, _) in found {
        all.extend(of.into_iter().filter(|f| f.place <= most));
    }
    cut(&mut all, take);
    let mut order: Vec<(u32, u32)> = (0u32..).zip(&all).map(|(i, f)| (f.row, i)).collect();
    pool::sort(&mut order);
    let at = |i: usize| order.get(i).and_then(|(_, i)| all.get(*i as usize));
    let mut codes = vec![0u32; all.len().saturating_mul(parts.len())];
    pool::fill_rows(&mut codes, parts.len(), |i, out| {
        let key = at(i).map_or(0, |f| f.key);
        for (c, o) in out.iter_mut().enumerate() {
            *o = told.code(c, key);
        }
    });
    Some(Firsts {
        codes,
        sums: (0..all.len()).filter_map(|i| at(i).map(|f| f.sum)).collect(),
        groups,
    })
}

/// Leaves in `out` those among the first `take` and those that tie with the last of them, whose place is returned;
/// `None`: there are not as many.
fn cut(out: &mut Vec<Found>, take: usize) -> Option<Place> {
    if out.len() < take || take == 0 {
        return None;
    }
    let mut places: Vec<Place> = out.iter().map(|f| f.place).collect();
    let last = *places.select_nth_unstable(take.saturating_sub(1)).1;
    out.retain(|f| f.place <= last);
    Some(last)
}

/// Adds the places of `own` to `best`, the first `take` met so far, and gives the last of these once they are as many.
fn lowest(best: &mut Vec<Place>, own: &[Found], take: usize) -> Option<Place> {
    let last = (best.len() >= take).then(|| best.iter().max().copied()).flatten();
    best.extend(
        own.iter()
            .map(|f| f.place)
            .filter(|p| last.is_none_or(|l| *p < l)),
    );
    if best.len() > take && take > 0 {
        best.select_nth_unstable(take.saturating_sub(1));
        best.truncate(take);
    }
    (best.len() >= take).then(|| best.iter().max().copied()).flatten()
}

/// Combinations, to tell whether a row holds one of them.
pub(crate) struct Among {
    /// A bit for some of what they hash to: most rows that hold none are told by it.
    near: Vec<u64>,
    /// The combinations, each at the first free place from its own; as many again are free.
    held: Vec<Option<u64>>,
}

/// Words of [`Among::near`].
const NEAR: usize = 1 << 10;

impl Among {
    /// The combinations `codes` of columns of `cards` codes.
    fn new(cards: &[usize], codes: &[u32]) -> Among {
        let each = codes.chunks_exact(cards.len().max(1));
        let places = each.len().saturating_mul(2).next_power_of_two();
        let mut out = Among {
            near: vec![0; NEAR],
            held: vec![None; places],
        };
        for codes in each {
            let k = codes.iter().zip(cards).fold(0u64, |k, (c, card)| {
                k.wrapping_mul((*card).max(1) as u64).wrapping_add(u64::from(*c))
            });
            let h = mixed(k);
            if let Some(w) = out.near.get_mut(high(h, NEAR.trailing_zeros())) {
                *w |= 1 << (h & 63);
            }
            let mut at = high(h, places.trailing_zeros());
            while let Some(slot) = out.held.get_mut(at & places.wrapping_sub(1)) {
                if slot.is_none_or(|own| own == k) {
                    *slot = Some(k);
                    break;
                }
                at = at.wrapping_add(1);
            }
        }
        out
    }

    #[inline(always)]
    fn has(&self, k: u64) -> bool {
        let h = mixed(k);
        let near = self.near.get(high(h, NEAR.trailing_zeros()));
        near.is_some_and(|w| w >> (h & 63) & 1 != 0) && self.finds(k, h)
    }

    fn finds(&self, k: u64, h: u64) -> bool {
        let places = self.held.len();
        let mut at = high(h, places.trailing_zeros());
        while let Some(Some(own)) = self.held.get(at & places.wrapping_sub(1)) {
            if *own == k {
                return true;
            }
            at = at.wrapping_add(1);
        }
        false
    }
}

/// The selected rows of `start..end`, a morsel's, in their order, that hold one of `among`.
fn read_morsel(
    (read, among): (&impl Holds, Option<&Among>),
    start: usize,
    end: usize,
    brings: &[&Added<'_>],
    out: &mut Dealt,
) {
    out.brought.resize_with(brings.len(), Vec::new);
    let mut scr = Scratches::default();
    let (mut some, mut places) = (Vec::new(), Vec::new());
    for at in (start..end).step_by(BLOCK) {
        pool::read(BLOCK);
        let from = out.rows.len();
        let len = BLOCK.min(end.saturating_sub(at));
        let Dealt { keys, rows, .. } = out;
        let mut push = |row: usize, k: u64| {
            keys.push(k);
            rows.push(row.wrapping_sub(start) as u16);
        };
        match among {
            None => read.each(at, len, &mut scr, push),
            Some(among) => read.each(at, len, &mut scr, |row, k| {
                if among.has(k) {
                    push(row, k);
                }
            }),
        }
        let own = out.rows.get(from..).unwrap_or(&[]);
        if !brings.is_empty() && !own.is_empty() {
            let first = at.wrapping_sub(start) as u32;
            some.clear();
            some.extend(own.iter().map(|r| u32::from(*r).wrapping_sub(first)));
            for (brings, out) in brings.iter().zip(&mut out.brought) {
                brings.bits(at, len, &some, &mut places, out);
            }
        }
    }
}

/// Every group of some rows, numbered in the order of their first rows.
pub(crate) struct Numbered {
    /// The number of each row's group; 0 for a row left out.
    pub ids: Vec<u32>,
    /// What was asked of the first row of each group, and how many rows it has.
    pub first: Vec<u64>,
    pub counts: Vec<u32>,
    /// Rows kept.
    pub rows: usize,
}

/// What [`numbered`] holds at once for `kept` of `rows` rows, what it gives included.
pub(crate) fn numbered_bytes(rows: usize, kept: usize) -> usize {
    // (what is dealt; what is told of each group, twice while it is put in order)
    let given = 16 + 16;
    rows.saturating_mul(4)
        .saturating_add(kept.saturating_mul(8 + 2 + given))
        .saturating_add(1 << 16)
}

/// Every group that the rows of `sel` make by what `read` reads, with what `of` gives of the first row of each and what it
/// holds. `None`: more rows than 32 bits tell, or a worker failed.
pub(crate) fn numbered(
    sel: &Selection<'_>,
    read: &impl Holds,
    of: impl Fn(u32, u64) -> u64 + Sync,
) -> Option<Numbered> {
    let n = sel.rows;
    let (dealt, bits, kept) = deal(sel, read, None, &[])?;
    // the first row of each row's group, from 1 on, and a bit for each of these
    let ids: Vec<AtomicU32> = pool::filled(n, |_, out| out.fill(0u32))
        .into_iter()
        .map(AtomicU32::new)
        .collect();
    let first: Vec<AtomicU64> = std::iter::repeat_with(AtomicU64::default)
        .take(n.div_ceil(64))
        .collect();
    let count = 1usize << bits;
    let share = count
        .div_ceil(crate::pieces(crate::configured_threads()).min(count))
        .max(1);
    let met = pool_or_one(kept, count.div_ceil(share), |t| {
        let mut room = Room::default();
        let mut parts: Vec<Vec<(u32, u32, u64)>> = Vec::with_capacity(share);
        for p in (t.saturating_mul(share)..count).take(share) {
            room.number(&dealt, p, bits, &ids);
            let each = room.rows.iter().zip(&room.counts).zip(&room.keys);
            parts.push(each.map(|((row, n), k)| (*row, *n, of(*row, *k))).collect());
            for row in &room.rows {
                if let Some(w) = first.get(*row as usize / 64) {
                    w.fetch_or(1 << (row % 64), Ordering::Relaxed);
                }
            }
        }
        parts
    })?;
    drop(dealt);
    // how many first rows are before each word
    let mut before = 0u32;
    let first: Vec<(u64, u32)> = first
        .into_iter()
        .map(|w| {
            let w = w.into_inner();
            let own = before;
            before = before.wrapping_add(w.count_ones());
            (w, own)
        })
        .collect();
    let number = |row: u32| {
        let (w, before) = first.get(row as usize / 64).copied().unwrap_or((0, 0));
        before.wrapping_add((w & ((1u64 << (row % 64)) - 1)).count_ones())
    };
    let groups = before as usize;
    let firsts: Vec<AtomicU64> = pool::filled(groups, |_, out| out.fill(0u64))
        .into_iter()
        .map(AtomicU64::new)
        .collect();
    let counts: Vec<AtomicU32> = pool::filled(groups, |_, out| out.fill(0u32))
        .into_iter()
        .map(AtomicU32::new)
        .collect();
    pool_or_one(kept, met.len(), |t| {
        for (row, n, x) in met.get(t).into_iter().flatten().flatten() {
            let at = number(*row) as usize;
            if let (Some(held), Some(rows)) = (firsts.get(at), counts.get(at)) {
                held.store(*x, Ordering::Relaxed);
                rows.store(*n, Ordering::Relaxed);
            }
        }
    })?;
    drop(met);
    let mut ids: Vec<u32> = ids.into_iter().map(AtomicU32::into_inner).collect();
    pool::parts(&mut ids, 1, |_, part| {
        for id in part {
            // (0: left out)
            *id = id.checked_sub(1).map_or(0, number);
        }
    })?;
    Some(Numbered {
        ids,
        first: firsts.into_iter().map(AtomicU64::into_inner).collect(),
        counts: counts.into_iter().map(AtomicU32::into_inner).collect(),
        rows: kept,
    })
}

#[cfg(test)]
#[path = "firsts_tests.rs"]
mod tests;
