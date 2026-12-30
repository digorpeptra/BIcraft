//! The codes of a column of numbers whose rows are all there, on every thread at once. One table that they share
//! holds, for each number, the first row that has it: a thread that meets a number at an earlier row says so
//! ([`AtomicU32::fetch_min`]), whatever the others do. The numbers in the order of these rows are the distinct
//! values, as pushing each row would find them. A number has the place in the table that its distance to the least
//! gives ([`by_place`]), or the one its hash does ([`by_hash`]). No row is looked up twice: it keeps the place it
//! found until the code of that is known.
//!
//! Role: map column value (fast-path)

use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::{Mutex, PoisonError};

use crate::coded::{bits_and_kind, mixed};
use crate::encode::Runner;
use crate::growing::{gather, unfinished};
use crate::{CellValue, CodedColumn, Error};

/// The numbers of some rows of one kind.
pub(crate) trait Numbers: Sync {
    fn len(&self) -> usize;
    /// Gives `take` the bits of each row's number, in order, `None` for a blank.
    fn each_bits(&self, take: impl FnMut(Option<u64>));
}

/// What a number of a kind is, by its bits.
pub(crate) type Cell = fn(u64) -> CellValue;

/// A place whose number no row has yet; a blank, among the places of rows.
const FREE: u32 = u32::MAX;
/// Bits that no key of the table has: the number of these bits has a place of its own.
const NO_KEY: u64 = 0x7ff8_dead_beef_0001;
/// The slots of the table of hashes, which stays in the processor's caches, and those looked at for a number
/// before the table is known to be too small.
const SMALL: Seam = Seam::new("vertipaq::firsts::SMALL", if cfg!(test) { 64 } else { 1 << 18 })
    .or(1 << 18)
    .among(&[8, 64, 512, 4096]);
const NEAR: Seam = Seam::new("vertipaq::firsts::NEAR", if cfg!(test) { 8 } else { 64 }).or(64);
/// The rows looked at to tell whether they have few numbers.
const SAMPLE: Seam = Seam::new("vertipaq::firsts::SAMPLE", if cfg!(test) { 64 } else { 1 << 15 }).or(1 << 15);

/// The rows of a chunk while their places are found.
struct Places<'a> {
    firsts: &'a [AtomicU32],
    /// The place of each row.
    out: std::slice::IterMut<'a, u32>,
    row: u32,
    /// The places this chunk may have the first row of, with that row.
    new: Vec<(u32, u32)>,
}

impl Places<'_> {
    /// The next row has the number at `place`, or none.
    #[inline]
    fn add(&mut self, place: u32) {
        if let Some(out) = self.out.next() {
            *out = place;
        }
        // (nearly every row finds one before it, and writes nothing)
        if let Some(first) = self.firsts.get(place as usize)
            && first.load(Relaxed) > self.row
            && first.fetch_min(self.row, Relaxed) > self.row
        {
            self.new.push((place, self.row));
        }
        self.row = self.row.wrapping_add(1);
    }
}

/// The column of chunks of `lens` rows, the numbers of chunk `i` having the places that `place(i, ..)` finds among
/// `places` (`false`: there is no room), and the number at a place the bits `bits` gives. `loose`: with
/// [`CodedColumn::hold_loose`].
fn number(
    lens: &[usize],
    places: usize,
    place: impl Fn(usize, &mut Places<'_>) -> bool + Sync,
    (bits, cell): (impl Fn(u32) -> u64 + Sync, Cell),
    loose: bool,
    run: Runner<'_>,
) -> Result<Option<CodedColumn>, Error> {
    let rows = lens.iter().sum();
    let firsts: Vec<AtomicU32> = (0..places).map(|_| AtomicU32::new(FREE)).collect();
    // (memory the system gives zeroed: the threads that fill it are the first to touch it)
    let mut codes = vec![0u32; rows];
    let mut parts: Vec<Mutex<(u32, &mut [u32])>> = Vec::with_capacity(lens.len());
    let (mut rest, mut row) = (codes.as_mut_slice(), 0usize);
    for len in lens {
        let (now, after) = rest.split_at_mut((*len).min(rest.len()));
        parts.push(Mutex::new((row as u32, now)));
        (rest, row) = (after, row.saturating_add(*len));
    }
    let new = gather(parts.len(), run, |i| {
        let mut part = parts.get(i)?.lock().unwrap_or_else(PoisonError::into_inner);
        let row = part.0;
        let mut places = Places {
            firsts: &firsts,
            out: part.1.iter_mut(),
            row,
            new: Vec::new(),
        };
        place(i, &mut places).then_some(places.new)
    })?;
    let Some(new) = new.into_iter().collect::<Option<Vec<_>>>() else {
        return Ok(None);
    };
    // those no other thread found before
    let new = gather(new.len(), run, |i| {
        let new = new.get(i).into_iter().flatten();
        let first = |(place, row): &(u32, u32)| {
            let first = firsts.get(*place as usize)?.load(Relaxed);
            (first == *row).then_some(*place)
        };
        new.filter_map(first).collect::<Vec<u32>>()
    })?;
    let counts: Vec<usize> = new.iter().map(Vec::len).collect();
    let mut next = 1u32;
    let mut starts = Vec::with_capacity(counts.len());
    for n in &counts {
        starts.push(next);
        next = next.saturating_add(*n as u32);
    }
    let coded = run(new.len(), &|i| {
        let start = starts.get(i).copied().unwrap_or(0);
        for (code, place) in (start..).zip(new.get(i).into_iter().flatten()) {
            if let Some(first) = firsts.get(*place as usize) {
                first.store(code, Relaxed);
            }
        }
    });
    let placed = coded
        && run(parts.len(), &|i| {
            let Some(part) = parts.get(i) else { return };
            let mut part = part.lock().unwrap_or_else(PoisonError::into_inner);
            for code in part.1.iter_mut() {
                // (a blank's place is none)
                *code = firsts.get(*code as usize).map_or(0, |code| code.load(Relaxed));
            }
        });
    if !placed {
        return Err(unfinished());
    }
    drop((parts, firsts));
    let mut column = CodedColumn::default();
    let kind = bits_and_kind(&cell(0)).map_or(0, |(kind, _)| kind);
    match column.renumbered(kind, counts.iter().sum())? {
        Some(pool) => pool.extend_by_parts(&counts, run, |i, out| {
            for (slot, place) in out.iter_mut().zip(new.get(i).into_iter().flatten()) {
                *slot = bits(*place).to_le_bytes();
            }
        })?,
        None => new
            .iter()
            .flatten()
            .for_each(|place| column.add_numbered(cell(bits(*place)))),
    }
    column.set_codes(codes, loose, run)?;
    Ok(Some(column))
}

/// The column of `all`, each row given as its distance to the least number, below `places`, in the order of the
/// rows ([`FREE`] for a blank); `bits`: the number at a distance.
pub(crate) fn by_place(
    lens: &[usize],
    places: usize,
    each: impl Fn(usize, &mut dyn FnMut(&[u32])) + Sync,
    of: (impl Fn(u32) -> u64 + Sync, Cell),
    loose: bool,
    run: Runner<'_>,
) -> Result<Option<CodedColumn>, Error> {
    let place = |i: usize, places: &mut Places<'_>| {
        each(i, &mut |some| some.iter().for_each(|place| places.add(*place)));
        true
    };
    number(lens, places, place, of, loose, run)
}

/// The column of `all`, numbers of one kind; `None`: they are not few. (The rows of many numbers would wait for
/// the memory at each step: sharing them out by hash first, as [`crate::growing`] does, takes half the time.)
pub(crate) fn by_hash<N: Numbers>(
    all: &[N],
    cell: Cell,
    loose: bool,
    run: Runner<'_>,
) -> Result<Option<CodedColumn>, Error> {
    let lens: Vec<usize> = all.iter().map(Numbers::len).collect();
    let rows = lens.iter().fold(0usize, |n, len| n.saturating_add(*len));
    if u32::try_from(rows.saturating_add(1)).is_err() || !has_few(all) {
        return Ok(None);
    }
    let keys: Vec<AtomicU64> = (0..SMALL.get()).map(|_| AtomicU64::new(NO_KEY)).collect();
    let slot_of = |bits: u64| -> Option<u32> {
        if bits == NO_KEY {
            return Some(SMALL.get() as u32);
        }
        let mut at = mixed(bits) as usize & (SMALL.get() - 1);
        for _ in 0..NEAR.get() {
            let key = keys.get(at)?;
            let mut held = key.load(Relaxed);
            if held == NO_KEY {
                held = match key.compare_exchange(NO_KEY, bits, Relaxed, Relaxed) {
                    Ok(_) => bits,
                    Err(other) => other,
                };
            }
            if held == bits {
                return Some(at as u32);
            }
            at = (at + 1) & (SMALL.get() - 1);
        }
        None
    };
    let place = |i: usize, places: &mut Places<'_>| {
        let mut found = true;
        let Some(rows) = all.get(i) else { return false };
        rows.each_bits(|bits| {
            if !found {
                return;
            }
            match bits.map(slot_of) {
                None => places.add(FREE),
                Some(Some(slot)) => places.add(slot),
                Some(None) => found = false,
            }
        });
        found
    };
    let bits = |place: u32| keys.get(place as usize).map_or(NO_KEY, |key| key.load(Relaxed));
    number(&lens, SMALL.get() + 1, place, (bits, cell), loose, run)
}

/// Whether some rows, taken from everywhere among `all`, have half as many numbers or less.
fn has_few<N: Numbers>(all: &[N]) -> bool {
    let each = (SAMPLE.get() / all.len().max(1)).max(1);
    let mut some: Vec<u64> = Vec::with_capacity(SAMPLE.get().saturating_mul(2));
    // (a chunk is read whole: its numbers have no place of their own)
    for rows in all.iter().step_by((all.len() / 8).max(1)) {
        let step = (rows.len() / each.saturating_mul(8)).max(1);
        let mut at = 0usize;
        rows.each_bits(|bits| {
            if at.is_multiple_of(step)
                && let Some(bits) = bits
            {
                some.push(bits);
            }
            at += 1;
        });
    }
    let read = some.len();
    some.sort_unstable();
    some.dedup();
    some.len() <= read / 2
}
