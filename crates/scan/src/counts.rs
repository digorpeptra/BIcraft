//! The rows of each value in each group, as lists: what a [`Histogram`](crate::Histogram) counts, for
//! groups and codes too many for one, or more of them than there are rows (`docs/dev/column-store.md`,
//! "Rows per value, medians and percentiles").
//!
//! The workers write each row's place among the (group, code) pairs to the part it falls in, the
//! parts being ranges of places that follow one another ([`Cut`]): one group of ten million values
//! has as many as a million groups of ten. Each part is then counted by one task: in a table of its
//! places when they are few beside its rows, else by sorting them.
//!
//! Role: count value (fast-path)

use bicraft_env::seams::Seam;
use std::sync::Mutex;

use super::distinct::Cut;
use super::{BLOCK, Col, Key, Plan, Scratch, Selection, configured_threads, each_selected, morsels, pool};

/// Places of a part per row it holds up to which they are counted in a table, not sorted.
const TABLE_PLACES: Seam = Seam::new("scan::counts::TABLE_PLACES", 4);

/// The codes each group holds, ascending, with their rows.
#[derive(Debug, Clone)]
pub struct ValueCounts {
    card: usize,
    /// Group `g`'s are `codes[offsets[g]..offsets[g + 1]]`.
    offsets: Vec<usize>,
    codes: Vec<u32>,
    rows: Vec<u32>,
}

impl ValueCounts {
    /// Group `g`'s codes and the rows of each.
    pub fn group(&self, g: usize) -> impl Iterator<Item = (u32, u64)> + Clone + '_ {
        let at = self.offsets.get(g).zip(self.offsets.get(g.saturating_add(1)));
        let (a, b) = at.map_or((0, 0), |(a, b)| (*a, *b));
        let codes = self.codes.get(a..b).unwrap_or(&[]);
        let rows = self.rows.get(a..b).unwrap_or(&[]);
        codes.iter().zip(rows).map(|(c, n)| (*c, u64::from(*n)))
    }

    /// How many codes group `g` holds.
    pub fn held(&self, g: usize) -> usize {
        let at = self.offsets.get(g).zip(self.offsets.get(g.saturating_add(1)));
        at.map_or(0, |(a, b)| b.saturating_sub(*a))
    }

    /// The codes of its column.
    pub fn card(&self) -> usize {
        self.card
    }

    /// The codes held, of every group.
    pub fn len(&self) -> usize {
        self.codes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }

    /// Its groups.
    pub fn groups(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    pub fn bytes(&self) -> usize {
        self.codes
            .len()
            .saturating_mul(8)
            .saturating_add(self.offsets.len().saturating_mul(8))
    }
}

/// A part counted: how many codes each of its groups holds (from its first group), the codes and
/// the rows of each, group after group.
#[derive(Default)]
struct Part {
    first: usize,
    held: Vec<u32>,
    codes: Vec<u32>,
    rows: Vec<u32>,
}

impl Part {
    /// Adds the code of `place`, held by `n` rows. Places come ascending.
    #[inline]
    fn push(&mut self, cut: &Cut, p: usize, place: u64, n: u32) {
        let range = (p << cut.per).wrapping_add((place >> cut.codes) as usize);
        let group = range / cut.ranges.max(1);
        let from = range.wrapping_sub(group.wrapping_mul(cut.ranges));
        let code = ((from as u64) << cut.codes | (place & low(cut.codes))) as u32;
        if self.held.is_empty() {
            self.first = group;
        }
        let at = group.wrapping_sub(self.first);
        if at >= self.held.len() {
            self.held.resize(at.saturating_add(1), 0);
        }
        if let Some(h) = self.held.get_mut(at) {
            *h = h.wrapping_add(1);
        }
        self.codes.push(code);
        self.rows.push(n);
    }
}

/// The `bits` lowest bits.
#[inline]
fn low(bits: u32) -> u64 {
    1u64.checked_shl(bits).unwrap_or(0).wrapping_sub(1)
}

/// A place among the (group, code) pairs of a part, in as few bytes as they need.
trait Place: Copy + Ord + Send + Sync {
    fn of(place: u64) -> Self;
    fn get(self) -> u64;
}

impl Place for u32 {
    #[inline]
    fn of(place: u64) -> u32 {
        place as u32
    }

    #[inline]
    fn get(self) -> u64 {
        u64::from(self)
    }
}

impl Place for u64 {
    #[inline]
    fn of(place: u64) -> u64 {
        place
    }

    #[inline]
    fn get(self) -> u64 {
        self
    }
}

/// The part `p` of `cut`, from the places the workers wrote to it.
fn counted<P: Place>(written: &[Vec<P>], cut: &Cut, p: usize) -> Part {
    let n: usize = written.iter().map(Vec::len).sum();
    let mut out = Part::default();
    if n == 0 {
        return out;
    }
    let places = 1usize.checked_shl(cut.per.saturating_add(cut.codes));
    if let Some(places) = places.filter(|k| *k <= n.saturating_mul(TABLE_PLACES.get())) {
        let mut table = vec![0u32; places];
        for at in written.iter().flatten() {
            if let Some(k) = table.get_mut(at.get() as usize) {
                *k = k.saturating_add(1);
            }
        }
        for (at, k) in (0u64..).zip(&table) {
            if *k > 0 {
                out.push(cut, p, at, *k);
            }
        }
        return out;
    }
    let mut all = Vec::with_capacity(n);
    for w in written {
        all.extend_from_slice(w);
    }
    all.sort_unstable();
    for same in all.chunk_by(|a, b| a == b) {
        if let Some(at) = same.first() {
            out.push(cut, p, at.get(), u32::try_from(same.len()).unwrap_or(u32::MAX));
        }
    }
    out
}

/// The rows of each code of `values`, of `card` codes, in each group of `key`, among the rows of
/// `sel` (fewer than 2^32). Holds 4 bytes per selected row meanwhile (8 when a part has more pairs
/// than 32 bits number), up to twice that while the parts grow, then 8 per code a group holds.
/// `None`: a worker failed, or too many rows.
pub fn value_counts(sel: &Selection<'_>, key: &Key<'_>, values: Col<'_>, card: usize) -> Option<ValueCounts> {
    u32::try_from(sel.rows).ok()?;
    let cut = Cut::new(key.groups(), card.max(1));
    if cut.per.saturating_add(cut.codes) > 32 {
        counts_of::<u64>(sel, key, values, card.max(1), &cut)
    } else {
        counts_of::<u32>(sel, key, values, card.max(1), &cut)
    }
}

/// [`value_counts`] by places `P`.
fn counts_of<P: Place>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Col<'_>,
    card: usize,
    cut: &Cut,
) -> Option<ValueCounts> {
    let last = u32::try_from(card - 1).unwrap_or(u32::MAX);
    let mask = low(cut.per);
    let plan = Plan::new(sel, key);
    let mut parts: Vec<Vec<Vec<P>>> = Vec::new();
    parts.resize_with(cut.parts, Vec::new);
    for (written, _) in morsels(
        sel.rows,
        configured_threads(),
        || (vec![Vec::new(); cut.parts], Scratch::default()),
        |(out, scr): &mut (Vec<Vec<P>>, Scratch), start, end| {
            for at in (start..end).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(end.saturating_sub(at));
                each_selected(&plan, Some(values), at, len, scr, |_, g, v| {
                    let v = v.min(last);
                    let range = g.wrapping_mul(cut.ranges).wrapping_add((v as usize) >> cut.codes);
                    if let Some(p) = out.get_mut(range >> cut.per) {
                        let place = ((range as u64 & mask) << cut.codes) | (u64::from(v) & low(cut.codes));
                        p.push(P::of(place));
                    }
                });
            }
        },
    )? {
        for (p, w) in parts.iter_mut().zip(written) {
            p.push(w);
        }
    }
    let parts: Vec<Mutex<Vec<Vec<P>>>> = parts.into_iter().map(Mutex::new).collect();
    let done = pool::map(cut.parts, |p| {
        // (freed as soon as it is counted)
        let written = std::mem::take(&mut *parts.get(p)?.lock().ok()?);
        Some(counted(&written, cut, p))
    })?;
    join(
        done.into_iter().collect::<Option<Vec<Part>>>()?,
        (key.groups(), card),
    )
}

/// The parts one after the other, each copied by one task.
fn join(parts: Vec<Part>, (groups, card): (usize, usize)) -> Option<ValueCounts> {
    let mut offsets = vec![0usize; groups.saturating_add(1)];
    for p in &parts {
        // (a group cut in several parts is in each)
        let ends = offsets.get_mut(p.first.saturating_add(1)..).unwrap_or(&mut []);
        for (o, n) in ends.iter_mut().zip(&p.held) {
            *o = o.saturating_add(*n as usize);
        }
    }
    let mut sum = 0usize;
    for o in &mut offsets {
        sum = sum.saturating_add(*o);
        *o = sum;
    }
    let (mut codes, mut rows) = (vec![0u32; sum], vec![0u32; sum]);
    let mut work = Vec::with_capacity(parts.len());
    let (mut c, mut r) = (codes.as_mut_slice(), rows.as_mut_slice());
    for p in parts {
        let n = p.codes.len();
        let (into_c, rest_c) = std::mem::take(&mut c).split_at_mut_checked(n)?;
        let (into_r, rest_r) = std::mem::take(&mut r).split_at_mut_checked(n)?;
        (c, r) = (rest_c, rest_r);
        work.push((p, into_c, into_r));
    }
    pool::each(work, |_, (p, c, r)| {
        c.copy_from_slice(&p.codes);
        r.copy_from_slice(&p.rows);
    })
    .then_some(ValueCounts {
        card,
        offsets,
        codes,
        rows,
    })
}

#[cfg(test)]
#[path = "counts_tests.rs"]
mod tests;
