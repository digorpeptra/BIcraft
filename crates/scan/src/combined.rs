//! The combinations of several grouping columns that some rows hold, numbered.
//!
//! Role: group row column (fast-path)
//!
//! A [`Key`](crate::Key) has a group for every combination its columns could make: 100,000
//! customers by 2,000 products are 200 million, of which a million sales hold at most a million.
//! [`Combined`] lists those the selected rows hold, in the order of the first rows that hold them, and gives each
//! row the number of its own: a column of numbers like any other, by which every kernel groups.
//!
//! Columns that could make few combinations beside the rows are numbered in the order of their codes instead
//! ([`Combined::numbered`]): a list of a crossing asks for its groups in that order, and finds them one after the other.
//!
//! The rows are dealt by a hash of what they hold to parts that a core's own cache holds, where they are told apart
//! and counted (`firsts.rs`); a combination's number is how many first rows are before its own.

use bicraft_env::seams::Seam;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};

use crate::pool::Once as _;
use crate::{
    BLOCK, Col, FirstRow, Key, KeyPart, MORSEL, MOST, Packed, Plan, Scratch, Selection, configured_threads,
    firsts, list_rows, pool, scan_groups, too_small,
};

/// Combinations the columns could make, for each row kept, up to which a bit for each tells those the rows
/// meet ([`Combined::met`]), and most of them: 32 MB.
const PLACES_PER_ROW: Seam = Seam::new("scan::combined::PLACES_PER_ROW", 8);
const MOST_PLACES: usize = 1 << 28;
/// The same where a core's own cache holds the bits: a filter that leaves few rows.
const NEAR_PER_ROW: Seam = Seam::new("scan::combined::NEAR_PER_ROW", 128);
const NEAR_PLACES: usize = 1 << 22;

/// Most groups 32 bits number.
pub(super) const GROUPS_32: usize = u32::MAX as usize;

/// The combinations of columns' codes that rows hold (see the module's notes).
#[derive(Debug, Clone, Default)]
pub struct Combined {
    /// The number of each row's combination; 0 for a row the selection leaves out.
    ids: Vec<u32>,
    /// The combinations, in the order of the first rows that hold them, or their own (`by_codes`): the sum of each code times
    /// its column's stride.
    keys: Vec<u64>,
    by_codes: bool,
    /// The rows of each, where they were counted: not by codes.
    counts: Vec<u32>,
    /// Codes of each column, and its stride.
    parts: Vec<(usize, u64)>,
    /// The number of each ([`Combined::id`]), made when one is first looked for.
    places: OnceLock<Numbers>,
    /// Rows the selection keeps.
    rows: usize,
}

/// The number of each combination, from 1 on; 0: no row holds it.
#[derive(Debug, Clone)]
enum Numbers {
    /// At the combination itself: a list that asks for them in their order reads the places one after the other.
    Own(Vec<u32>),
    /// At the first place that was free from that of its hash.
    Hashed(Vec<u32>),
}

/// Combinations the columns could make, for each that rows hold, up to which there is a place for each.
const PLACES_EACH: usize = 8;

/// The strides of columns of `cards` codes, the first varying slowest; `None`: more combinations
/// than 64 bits count.
fn strides(cards: &[usize]) -> Option<Vec<(usize, u64)>> {
    let mut stride = 1u64;
    let mut out = Vec::with_capacity(cards.len());
    for c in cards.iter().rev() {
        out.push((*c, stride));
        stride = stride.checked_mul(u64::try_from((*c).max(1)).ok()?)?;
    }
    out.reverse();
    Some(out)
}

/// The columns of a grouping read as two numbers of 32 bits: how many go to the first one.
/// `None`: they do not fit.
pub(super) fn halves(cards: &[usize]) -> Option<usize> {
    let fits = |c: &[usize]| {
        let n = c.iter().try_fold(1u64, |a, c| a.checked_mul((*c).max(1) as u64));
        n.is_some_and(|n| n <= GROUPS_32 as u64)
    };
    (0..=cards.len()).find(|k| {
        let (hi, lo) = cards.split_at_checked(*k).unwrap_or((cards, &[]));
        fits(hi) && fits(lo)
    })
}

/// How many columns each number of 32 bits reads, in order, the fewest that read them all: two where they
/// do ([`halves`]), more for columns of many values each. `None`: their combinations pass 64 bits, or the
/// codes of one column 32.
fn shares(cards: &[usize]) -> Option<Vec<usize>> {
    if let Some(hi) = halves(cards) {
        return Some(vec![hi, cards.len().saturating_sub(hi)]);
    }
    strides(cards)?;
    let mut out = Vec::new();
    let (mut n, mut taken) = (1u64, 0usize);
    for c in cards {
        let c = u64::try_from((*c).max(1))
            .ok()
            .filter(|c| *c <= GROUPS_32 as u64)?;
        // (both within 32 bits)
        n = n.saturating_mul(c);
        if n > GROUPS_32 as u64 {
            out.push(taken);
            (n, taken) = (c, 0);
        }
        taken = taken.saturating_add(1);
    }
    out.push(taken);
    Some(out)
}

/// How the code of a column is read off what a row holds.
enum Told<'a> {
    /// What a division, then another, leave of its lowest bits.
    Digit { below: u64, card: u64, mask: u64 },
    /// By the column's data id: a shift, and the bits it takes.
    Id {
        column: &'a Packed,
        shift: u32,
        mask: u64,
    },
    /// By the column's code itself: the same.
    Code { shift: u32, mask: u64 },
}

/// The codes of several columns, read off what a row holds ([`Reader::with_codes`]).
pub(crate) struct Decoder<'a>(Vec<Told<'a>>);

impl Decoder<'_> {
    /// The code of the column `at` in what `key` holds.
    #[inline]
    pub(crate) fn code(&self, at: usize, key: u64) -> u32 {
        match self.0.get(at) {
            Some(Told::Digit { below, card, mask }) => {
                ((key & mask) / (*below).max(1) % (*card).max(1)) as u32
            }
            Some(Told::Id { column, shift, mask }) => column.code_of((key >> shift & mask) as u32),
            Some(Told::Code { shift, mask }) => (key >> shift & mask) as u32,
            None => 0,
        }
    }

    /// Puts the code of the column `at` in each of `keys` at its place `to` in `out`.
    pub(crate) fn codes(&self, at: usize, keys: &[u64], to: &[u32], out: &mut [u32]) {
        let mut put = |to: &u32, code: u32| {
            if let Some(slot) = out.get_mut(*to as usize) {
                *slot = code;
            }
        };
        match self.0.get(at) {
            Some(Told::Id { column, shift, mask }) if !column.is_far() => {
                let lut = column.lut();
                for (key, to) in keys.iter().zip(to) {
                    put(to, lut.get((key >> shift & mask) as usize).copied().unwrap_or(0));
                }
            }
            Some(Told::Code { shift, mask }) => {
                (keys.iter().zip(to)).for_each(|(key, to)| put(to, (key >> shift & mask) as u32));
            }
            _ => (keys.iter().zip(to)).for_each(|(key, to)| put(to, self.code(at, *key))),
        }
    }
}

impl Combined {
    /// Whether [`Combined::of`] numbers the combinations of columns of `cards` codes.
    pub fn fits(cards: &[usize]) -> bool {
        shares(cards).is_some()
    }

    /// Bytes [`Combined::of`] holds at once for `kept` of `rows` rows.
    pub fn bytes_for(rows: usize, kept: usize) -> usize {
        firsts::numbered_bytes(rows, kept)
    }

    /// The combinations of `parts` the rows `sel` selects hold. `None`: they do not fit in 64 bits
    /// ([`Combined::fits`]), or a worker failed.
    pub fn of(sel: &Selection<'_>, parts: &[KeyPart<'_>]) -> Option<Combined> {
        let cards: Vec<usize> = parts.iter().map(|p| p.card).collect();
        let made = firsts::numbered(sel, &Reader::new(sel, parts)?, |_, k| k)?;
        Some(Combined {
            ids: made.ids,
            keys: made.first,
            by_codes: false,
            counts: made.counts,
            parts: strides(&cards)?,
            places: OnceLock::new(),
            rows: made.rows,
        })
    }

    /// [`Combined::of`], in the order of the codes where the columns could make few combinations beside the `kept` rows (about).
    pub fn numbered(sel: &Selection<'_>, parts: &[KeyPart<'_>], kept: usize) -> Option<Combined> {
        let cards: Vec<usize> = parts.iter().map(|p| p.card).collect();
        let every = cards.iter().try_fold(1usize, |a, c| a.checked_mul((*c).max(1)));
        let most = kept.saturating_mul(PLACES_PER_ROW.get()).min(MOST_PLACES);
        let most = most.max(kept.saturating_mul(NEAR_PER_ROW.get()).min(NEAR_PLACES));
        match every.filter(|n| *n <= most) {
            // (a row is told by 32 bits)
            Some(every) if u32::try_from(sel.rows).is_ok() => {
                Combined::met(sel.rows, &Reader::new(sel, parts)?, every, &cards)
            }
            _ => Combined::of(sel, parts),
        }
    }

    /// [`Combined::numbered`] for columns that could make few combinations beside the rows, `every` of them: a bit for each
    /// tells those the rows meet, and how many are met before it gives its number. No row is sorted.
    fn met(rows: usize, read: &Reader<'_>, every: usize, cards: &[usize]) -> Option<Combined> {
        let met: Vec<AtomicU64> = std::iter::repeat_with(AtomicU64::default)
            .take(every.div_ceil(64))
            .collect();
        let blocks = |m: usize| {
            let start = m.saturating_mul(MORSEL.get());
            let end = start.saturating_add(MORSEL.get()).min(rows);
            (start..end)
                .step_by(BLOCK)
                .map(move |at| (at, BLOCK.min(end.saturating_sub(at))))
        };
        let morsels = rows.div_ceil(MORSEL.get());
        let kept = pool_or_one(rows, morsels, |m| {
            let (mut scr, mut kept) = (Scratches::default(), 0usize);
            for (at, len) in blocks(m) {
                read.each(at, len, &mut scr, |_, k| {
                    kept = kept.wrapping_add(1);
                    if let Some(w) = met.get((k / 64) as usize) {
                        let bit = 1u64 << (k % 64);
                        // (most rows meet one met before: nothing is written, and no thread waits for another)
                        if w.load(Ordering::Relaxed) & bit == 0 {
                            w.fetch_or(bit, Ordering::Relaxed);
                        }
                    }
                });
            }
            kept
        })?;
        // each word with how many combinations the words before it have
        let mut count = 0u32;
        let mut keys: Vec<u64> = Vec::new();
        let words: Vec<(u64, u32)> = (0u64..)
            .step_by(64)
            .zip(met)
            .map(|(first, w)| {
                let (w, before) = (w.into_inner(), count);
                count = count.wrapping_add(w.count_ones());
                let mut left = w;
                while left != 0 {
                    keys.push(first.wrapping_add(u64::from(left.trailing_zeros())));
                    left &= left - 1;
                }
                (w, before)
            })
            .collect();
        let ids: Vec<AtomicU32> = (0..rows).map(|_| AtomicU32::new(0)).collect();
        pool_or_one(rows, morsels, |m| {
            let mut scr = Scratches::default();
            for (at, len) in blocks(m) {
                read.each(at, len, &mut scr, |row, k| {
                    if let (Some((w, before)), Some(id)) = (words.get((k / 64) as usize), ids.get(row)) {
                        let lower = w & ((1u64 << (k % 64)) - 1);
                        id.store(before.wrapping_add(lower.count_ones()), Ordering::Relaxed);
                    }
                });
            }
        })?;
        Some(Combined {
            ids: ids.into_iter().map(AtomicU32::into_inner).collect(),
            keys,
            by_codes: true,
            counts: Vec::new(),
            parts: strides(cards)?,
            places: OnceLock::new(),
            rows: kept.iter().sum(),
        })
    }

    /// The first row of each combination among those of `sel`, the rows they were numbered for, with its number, in the order of the
    /// rows; `None`: they are numbered so ([`Combined::of`]), or a worker failed.
    pub fn first_rows(&self, sel: &Selection<'_>) -> Option<Vec<(u32, u32)>> {
        let ids = KeyPart {
            codes: Col::Plain(&self.ids),
            lut: None,
            card: self.len(),
        };
        let key = self.by_codes.then(|| Key::within(vec![ids], GROUPS_32))??;
        let first = scan_groups(sel, &key, None, 4, FirstRow::new)?;
        let mut met: Vec<(u32, u32)> = first
            .0
            .into_iter()
            .zip(0u32..)
            .filter(|(r, _)| *r != u32::MAX)
            .collect();
        pool::sort(&mut met);
        Some(met)
    }

    /// Whether they are numbered in the order of their codes.
    pub fn by_codes(&self) -> bool {
        self.by_codes
    }

    /// How many combinations there are.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// The rows the selection kept.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// The number of each row's combination (0 for a row left out).
    pub fn ids(&self) -> &[u32] {
        &self.ids
    }

    /// The rows of each combination; `None`: they were not counted.
    pub fn counts(&self) -> Option<&[u32]> {
        (!self.by_codes).then_some(self.counts.as_slice())
    }

    /// The combinations alone, without the rows' numbers.
    pub fn without_ids(self) -> Combined {
        Combined {
            ids: Vec::new(),
            ..self
        }
    }

    /// The number of the combination `codes` (one per column, in order); `None`: no row holds it.
    pub fn id(&self, codes: impl IntoIterator<Item = u32>) -> Option<usize> {
        let mut k = 0u64;
        let mut codes = codes.into_iter();
        for (card, stride) in &self.parts {
            let c = codes.next()?;
            if c as usize >= (*card).max(1) {
                return None;
            }
            k = k.checked_add(u64::from(c).checked_mul(*stride)?)?;
        }
        let places = match self.places.once(|| self.placed()) {
            Numbers::Own(places) => {
                let number = places.get(usize::try_from(k).ok()?)?;
                return number.checked_sub(1).map(|i| i as usize);
            }
            Numbers::Hashed(places) => places,
        };
        let mask = places.len().wrapping_sub(1);
        let mut at = (firsts::mixed(k) >> 32) as usize;
        loop {
            // (free places are left: there are twice as many as combinations)
            let i = (*places.get(at & mask)?).checked_sub(1)? as usize;
            if self.keys.get(i) == Some(&k) {
                return Some(i);
            }
            at = at.wrapping_add(1);
        }
    }

    /// How many places there are where each combination has its own.
    fn own_places(&self) -> Option<usize> {
        let mut cards = self.parts.iter().map(|(card, _)| (*card).max(1));
        let every = cards.try_fold(1usize, usize::checked_mul)?;
        (every <= self.keys.len().saturating_mul(PLACES_EACH)).then_some(every)
    }

    /// The number of each combination where it is looked for.
    fn placed(&self) -> Numbers {
        if let Some(every) = self.own_places() {
            let mut places = vec![0u32; every];
            for (k, i) in self.keys.iter().zip(1u32..) {
                if let Some(slot) = places.get_mut(*k as usize) {
                    *slot = i;
                }
            }
            return Numbers::Own(places);
        }
        let len = self.keys.len().saturating_mul(2).next_power_of_two();
        let mask = len.wrapping_sub(1);
        let mut places = vec![0u32; len];
        for (k, i) in self.keys.iter().zip(1u32..) {
            let mut at = (firsts::mixed(*k) >> 32) as usize;
            while let Some(slot) = places.get_mut(at & mask) {
                if *slot == 0 {
                    *slot = i;
                    break;
                }
                at = at.wrapping_add(1);
            }
        }
        Numbers::Hashed(places)
    }

    /// The codes of combination `i`, one per column, into `out`.
    pub fn codes(&self, i: usize, out: &mut Vec<u32>) {
        out.clear();
        out.resize(self.parts.len(), 0);
        self.codes_into(i, out);
    }

    /// [`Combined::codes`] into as many places.
    pub fn codes_into(&self, i: usize, out: &mut [u32]) {
        let mut k = self.keys.get(i).copied().unwrap_or(0);
        for (o, (_, stride)) in out.iter_mut().zip(&self.parts) {
            // (the last column's is what is left: no division)
            let c = if *stride == 1 { k } else { k / (*stride).max(1) };
            k -= c * stride;
            *o = u32::try_from(c).unwrap_or(u32::MAX);
        }
    }

    /// The codes of the last columns of combination `i`, as many as `out` has places, and what the columns
    /// before them make of it: the code of the one column there is, 0 for none.
    pub fn last_codes(&self, i: usize, out: &mut [u32]) -> u32 {
        let mut k = self.keys.get(i).copied().unwrap_or(0);
        let last = self.parts.len().saturating_sub(out.len());
        let mut before = 0;
        for (at, (_, stride)) in self.parts.iter().enumerate() {
            let c = k / (*stride).max(1);
            k -= c * stride;
            let c = u32::try_from(c).unwrap_or(u32::MAX);
            match at.checked_sub(last) {
                None => before = c,
                Some(at) => {
                    if let Some(o) = out.get_mut(at) {
                        *o = c;
                    }
                }
            }
        }
        before
    }

    pub fn bytes(&self) -> usize {
        // (the places are made when a combination is first looked for)
        let places = self.own_places().unwrap_or(self.keys.len().saturating_mul(4));
        let of_rows = self.ids.len().saturating_add(self.counts.len());
        of_rows
            .saturating_add(places)
            .saturating_mul(4)
            .saturating_add(self.keys.len().saturating_mul(8))
    }
}

/// `task(i)` for `i` in `0..n`: on this thread when `rows` are few.
pub(super) fn pool_or_one<T: Send>(
    rows: usize,
    n: usize,
    task: impl Fn(usize) -> T + Sync,
) -> Option<Vec<T>> {
    if too_small(rows) || configured_threads() <= 1 {
        return Some((0..n).map(task).collect());
    }
    // a few tasks a thread, each of consecutive `i`
    let tasks = configured_threads().saturating_mul(4).min(n).max(1);
    let share = n.div_ceil(tasks).max(1);
    let parts = pool::map(n.div_ceil(share), |t| {
        let from = t.saturating_mul(share);
        (from..from.saturating_add(share).min(n))
            .map(&task)
            .collect::<Vec<T>>()
    })?;
    Some(parts.into_iter().flatten().collect())
}

#[derive(Default)]
pub(super) struct Scratches {
    hi: Scratch,
    lo: Scratch,
    /// The part of each row's combination that [`Reader::own`] gives.
    own: Vec<u64>,
    /// The groups of a plan of [`Reader::between`].
    between: Vec<u32>,
}

/// Reads the combination of each selected row.
pub(super) struct Reader<'a> {
    /// The first columns, and the selection.
    hi: Plan<'a>,
    /// The columns between them and the last ones, each plan with its stride: none where two numbers of 32
    /// bits read them all.
    between: Vec<(Plan<'a>, u64)>,
    /// The last columns.
    lo: Plan<'a>,
    /// Combinations of the columns after the first ones.
    step: u64,
    /// Columns read by their data ids, without a table of their codes.
    own: Vec<Own<'a>>,
}

/// A column whose distinct data ids are its distinct values: a table of its codes, as long as its values
/// are many, would only number them again.
#[derive(Clone, Copy)]
struct Own<'a> {
    column: Col<'a>,
    /// The largest id that holds no value: such ids are the blank, and below the others.
    blank: u32,
    /// Bits below the column's in a combination.
    shift: u32,
}

impl<'a> Own<'a> {
    /// The column of `p` read so, and the bits it takes.
    fn of(p: &KeyPart<'a>, shift: u32) -> Option<(Own<'a>, u32)> {
        let column = match (p.codes, p.lut) {
            (Col::Packed(column), None) => column,
            // (codes as they are: a table would give each itself)
            (Col::Plain(codes), None) if p.card >= OWN_PLACES.get() => {
                let most = u32::try_from(p.card.saturating_sub(1)).ok()?;
                let column = Col::Plain(codes);
                let bits = u32::BITS - most.leading_zeros();
                return Some((
                    Own {
                        column,
                        blank: 0,
                        shift,
                    },
                    bits,
                ));
            }
            _ => return None,
        };
        let places = column.places();
        if places < OWN_PLACES.get() || !column.knows_ids() {
            return None;
        }
        let held = column.value_ids()?;
        let first = held.iter().position(|w| *w != 0)?;
        let first = first * 64 + held.get(first)?.trailing_zeros() as usize;
        let values: usize = held.iter().map(|w| w.count_ones() as usize).sum();
        if values != places - first {
            return None;
        }
        // (ids far apart are told apart as they are: their places would be looked up row by row)
        let blank = column.last_blank_id();
        let bits = u32::BITS - column.max_id().max(blank).leading_zeros();
        let column = Col::Packed(column);
        Some((Own { column, blank, shift }, bits))
    }

    /// Whether it is the column of `p`.
    fn is(&self, p: &KeyPart<'_>) -> bool {
        match (self.column, p.codes) {
            (Col::Packed(a), Col::Packed(b)) => std::ptr::eq(a, b),
            (Col::Plain(a), Col::Plain(b)) => std::ptr::eq(a, b),
            _ => false,
        }
    }

    /// Adds the column's part to the combinations of the rows `rows` of `start..start + len` (every one
    /// when `None`).
    fn add(&self, (start, len): (usize, usize), rows: Option<&[u32]>, buf: &mut Vec<u32>, to: &mut [u64]) {
        let column = match self.column {
            Col::Packed(column) => column,
            Col::Plain(codes) => {
                let codes = codes.get(start..).unwrap_or(&[]);
                let add = |k: &mut u64, code: u32| *k |= u64::from(code) << self.shift;
                match rows {
                    Some(rows) => {
                        for (k, r) in to.iter_mut().zip(rows) {
                            add(k, codes.get(*r as usize).copied().unwrap_or(0));
                        }
                    }
                    None => to.iter_mut().zip(codes).for_each(|(k, code)| add(k, *code)),
                }
                return;
            }
        };
        match rows {
            Some(rows) => column.gather_ids(start, len, rows, buf),
            None => {
                buf.resize(len, 0);
                column.fill_ids(start, buf);
            }
        }
        for (k, id) in to.iter_mut().zip(buf.iter()) {
            *k |= u64::from((*id).max(self.blank)) << self.shift;
        }
    }
}

/// Adds `groups`, each times `stride`, to the combinations `to`.
fn add_strides(to: &mut [u64], groups: &[u32], stride: u64) {
    for (k, g) in to.iter_mut().zip(groups) {
        *k = k.wrapping_add(u64::from(*g).wrapping_mul(stride));
    }
}

/// Places of a column from which it is read by its ids: a shorter table costs nothing to make.
const OWN_PLACES: Seam = Seam::new("scan::combined::OWN_PLACES", 1 << 12);

impl<'a> Reader<'a> {
    /// `None`: the combinations of `parts` do not fit in 64 bits.
    pub(super) fn new(sel: &Selection<'a>, parts: &[KeyPart<'a>]) -> Option<Reader<'a>> {
        let cards: Vec<usize> = parts.iter().map(|p| p.card).collect();
        let shares = shares(&cards)?;
        let (first, others) = shares.split_first()?;
        let (hi, mut rest) = parts.split_at_checked(*first)?;
        let made = |p: &[KeyPart<'a>]| p.iter().fold(1u64, |a, p| a.saturating_mul(p.card.max(1) as u64));
        let step = made(rest);
        let (_, others) = others.split_last()?;
        let mut between = Vec::with_capacity(others.len());
        for n in others {
            let (own, after) = rest.split_at_checked(*n)?;
            let plan = Plan::beside(sel.rows, &Key::within(own.to_vec(), GROUPS_32)?);
            between.push((plan, made(after)));
            rest = after;
        }
        Some(Reader {
            hi: Plan::new(sel, &Key::within(hi.to_vec(), GROUPS_32)?),
            between,
            lo: Plan::beside(sel.rows, &Key::within(rest.to_vec(), GROUPS_32)?),
            step,
            own: Vec::new(),
        })
    }

    /// A reader of `parts`, and how their codes are read off what it gives. A column of many values is read by its data ids
    /// where each is a value of its own: no table of their codes is made, nor looked up for each row. `None`: 64 bits do not
    /// number them.
    pub(super) fn with_codes(
        sel: &Selection<'a>,
        parts: &[KeyPart<'a>],
    ) -> Option<(Reader<'a>, Decoder<'a>)> {
        match Reader::with_ids(sel, parts) {
            Some(made) => Some(made),
            None => Reader::with_strides(sel, parts),
        }
    }

    /// [`Reader::with_codes`], each column's codes read by a table.
    pub(super) fn with_strides(
        sel: &Selection<'a>,
        parts: &[KeyPart<'a>],
    ) -> Option<(Reader<'a>, Decoder<'a>)> {
        let mut below = 1u64;
        let mut told = Vec::with_capacity(parts.len());
        for p in parts.iter().rev() {
            let card = p.card.max(1) as u64;
            told.push(Told::Digit {
                below,
                card,
                mask: u64::MAX,
            });
            below = below.saturating_mul(card);
        }
        told.reverse();
        Some((Reader::new(sel, parts)?, Decoder(told)))
    }

    /// [`Reader::with_codes`] where some column is read by its data ids and all fit 63 bits so.
    fn with_ids(sel: &Selection<'a>, parts: &[KeyPart<'a>]) -> Option<(Reader<'a>, Decoder<'a>)> {
        let (read, _) = Reader::by_groups(sel, &[], parts)?;
        let mut own = read.own.iter();
        let mut next = own.next();
        let mut told = Vec::with_capacity(parts.len());
        let mut below = 1u64;
        // (the columns read by a table keep their order, the last one varying fastest)
        for p in parts {
            let here = next.filter(|o| p.lut.is_none() && o.is(p));
            told.push(match (here, p.codes) {
                (Some(o), Col::Plain(_)) => {
                    next = own.next();
                    let bits = usize::BITS - p.card.saturating_sub(1).leading_zeros();
                    Told::Code {
                        shift: o.shift,
                        mask: (1u64 << bits) - 1,
                    }
                }
                (Some(o), Col::Packed(c)) => {
                    next = own.next();
                    let bits = u32::BITS - c.max_id().max(o.blank).leading_zeros();
                    Told::Id {
                        column: c,
                        shift: o.shift,
                        mask: (1u64 << bits) - 1,
                    }
                }
                _ => Told::Digit {
                    below: 0,
                    card: p.card.max(1) as u64,
                    mask: 0,
                },
            });
        }
        if read.own.is_empty() || next.is_some() {
            return None;
        }
        // (what lies above the table's digits is the ids')
        let lowest = read.own.iter().map(|o| o.shift).min().unwrap_or(0);
        for t in told.iter_mut().rev() {
            if let Told::Digit {
                below: own,
                card,
                mask,
            } = t
            {
                *own = below;
                *mask = (1u64 << lowest) - 1;
                below = below.saturating_mul(*card);
            }
        }
        Some((read, Decoder(told)))
    }

    /// The combinations of `values` in the groups of `by`: the group above the lowest bits, whose number
    /// is returned. `None`: they need more than 63.
    pub(super) fn by_groups(
        sel: &Selection<'a>,
        by: &[KeyPart<'a>],
        values: &[KeyPart<'a>],
    ) -> Option<(Reader<'a>, u32)> {
        let by_group = Key::within(by.to_vec(), GROUPS_32)?;
        let bits = |n: usize| usize::BITS - n.leading_zeros();
        let mut own = Vec::new();
        let mut lo: Vec<KeyPart<'a>> = Vec::new();
        let mut shift = 0u32;
        for p in values {
            match Own::of(p, shift) {
                Some((o, more)) => {
                    own.push(o);
                    shift = shift.saturating_add(more);
                }
                None => lo.push(*p),
            }
        }
        let lo = Key::within(lo, GROUPS_32)?;
        // (the columns read by a table lie below those read by their ids)
        let below = bits(lo.groups());
        for o in &mut own {
            o.shift = o.shift.saturating_add(below);
        }
        let shift = shift.saturating_add(below);
        if shift.saturating_add(bits(by_group.groups())) > 63 {
            return None;
        }
        let read = Reader {
            hi: Plan::new(sel, &by_group),
            between: Vec::new(),
            lo: Plan::beside(sel.rows, &lo),
            step: 1u64 << shift,
            own,
        };
        Some((read, shift))
    }

    /// Calls `f(row, combination)` for each selected row of `start..start + len`.
    pub(super) fn each(&self, start: usize, len: usize, scr: &mut Scratches, mut f: impl FnMut(usize, u64)) {
        let hi = &mut scr.hi;
        if self.hi.none {
            return;
        }
        hi.ok.resize(len, false);
        let kept = self.hi.block(start, &mut hi.ok, &mut hi.preds);
        if kept == 0 {
            return;
        }
        let of = |a: &u32, b: &u32| u64::from(*a).wrapping_mul(self.step).wrapping_add(u64::from(*b));
        if (len - kept).saturating_mul(MOST.get()) >= len {
            // the filters drop many rows: the others alone are read
            let Scratch {
                ok,
                rows,
                groups,
                keys,
                values,
                ..
            } = hi;
            list_rows(ok, kept, rows);
            keys.resize_with(keys.len().max(1), Vec::new);
            if let Some(buf) = keys.first_mut() {
                self.hi.groups_at(start, len, rows, buf, groups);
            }
            self.lo.groups_at(start, len, rows, values, &mut scr.lo.groups);
            let each = rows.iter().zip(groups.iter()).zip(&scr.lo.groups);
            if self.own.is_empty() && self.between.is_empty() {
                each.for_each(|((r, a), b)| f(start.wrapping_add(*r as usize), of(a, b)));
                return;
            }
            scr.own.clear();
            scr.own.resize(kept, 0);
            for o in &self.own {
                o.add((start, len), Some(rows), values, &mut scr.own);
            }
            for (plan, stride) in &self.between {
                plan.groups_at(start, len, rows, values, &mut scr.between);
                add_strides(&mut scr.own, &scr.between, *stride);
            }
            for (((r, a), b), own) in each.zip(&scr.own) {
                f(start.wrapping_add(*r as usize), of(a, b).wrapping_add(*own));
            }
            return;
        }
        self.hi.groups(start, len, &mut hi.keys, &mut hi.groups);
        self.lo.groups(start, len, &mut scr.lo.keys, &mut scr.lo.groups);
        let each = hi.ok.iter().zip(&hi.groups).zip(&scr.lo.groups).enumerate();
        if self.own.is_empty() && self.between.is_empty() {
            for (i, ((ok, a), b)) in each {
                if *ok {
                    f(start.wrapping_add(i), of(a, b));
                }
            }
            return;
        }
        scr.own.clear();
        scr.own.resize(len, 0);
        for o in &self.own {
            o.add((start, len), None, &mut scr.lo.values, &mut scr.own);
        }
        for (plan, stride) in &self.between {
            plan.groups(start, len, &mut scr.lo.keys, &mut scr.between);
            add_strides(&mut scr.own, &scr.between, *stride);
        }
        for ((i, ((ok, a), b)), own) in each.zip(&scr.own) {
            if *ok {
                f(start.wrapping_add(i), of(a, b).wrapping_add(*own));
            }
        }
    }
}
