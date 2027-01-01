//! Many rows put in the order of one key each (`docs/dev/engine.md`, "One order for every question of place"): dealt
//! out by every thread to ranges of
//! keys that follow one another, each then put in order inside a processor's cache, by the digits of its keys where these are
//! spread and by comparing them where they are not. What is asked of the order, a rank for each row, is written back from there:
//! no row is looked for again.
//!
//! Role: sort row number (fast-path)

use bicraft_env::seams::Seam;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use super::pool;

/// Rows of a range, about: with their keys they stay in the cache next to a processor.
const RANGE: Seam = Seam::new("scan::placed::RANGE", 1 << 13);
/// Most ranges: each has a line of the cache open while rows are dealt.
const RANGES: Seam = Seam::new("scan::placed::RANGES", 1 << 10);
/// Keys looked at to know how they are spread.
const SAMPLE: Seam = Seam::new("scan::placed::SAMPLE", 1 << 13);
/// Rows dealt out by a task, fewest.
const SHARE: Seam = Seam::new("scan::placed::SHARE", 1 << 14);
/// Rows of a range that every thread counts together.
const LARGE: Seam = Seam::new("scan::placed::LARGE", 1 << 17);
/// Rows put in order by comparing them.
const FEW: Seam = Seam::new("scan::placed::FEW", 24);
/// Rows of one digit past which the next ones tell them apart ([`Room::settle`]). Never fewer than three: of four rows, the least key and
/// the greatest are of two digits, so that each time there are fewer; two or three would be told apart by one, for ever.
const HEAP: Seam = Seam::new("scan::placed::HEAP", 48).among(&[3, 4, 5, 8, 48]);
/// Keys there may be, for each row of a range, for its rows to be counted by key rather than put in order.
const KEYS_PER_ROW: Seam = Seam::new("scan::placed::KEYS_PER_ROW", 3);
/// The bits of a row beside its key in one number.
const ROW: u32 = 32;

/// A row and its key.
pub trait Entry: Copy + Default + Ord + Send + Sync {
    fn key(self) -> u64;
    fn row(self) -> u32;
}

impl Entry for (u64, u32) {
    fn key(self) -> u64 {
        self.0
    }
    fn row(self) -> u32 {
        self.1
    }
}

/// The key over the row, where 32 bits tell the keys apart.
impl Entry for u64 {
    fn key(self) -> u64 {
        self >> ROW
    }
    fn row(self) -> u32 {
        self as u32
    }
}

/// How keys are told to be of a range.
enum Cuts {
    /// The leading digits of what is over the least one.
    Digits(u64, u32),
    /// The keys that ranges start at, but the first.
    Keys(Vec<u64>),
}

impl Cuts {
    /// Those of about `ranges` ranges for `n` keys in `least..=most`: by their digits where a sample shows them spread.
    fn of(n: usize, key: &(impl Fn(usize) -> u64 + Sync), (least, most): (u64, u64), ranges: usize) -> Cuts {
        let shift = shift_of(most.saturating_sub(least), ranges);
        let step = (n / SAMPLE.get()).max(1);
        let mut sample: Vec<u64> = (0..n).step_by(step).map(key).collect();
        let mut met = vec![0usize; ranges];
        for k in &sample {
            if let Some(m) = met.get_mut(digit(k.saturating_sub(least), shift)) {
                *m = m.saturating_add(1);
            }
        }
        let fair = (sample.len() / ranges).max(1);
        if met.iter().all(|m| *m <= fair.saturating_mul(6)) {
            return Cuts::Digits(least, shift);
        }
        sample.sort_unstable();
        let marks: Vec<u64> = sample.into_iter().step_by(fair).skip(1).collect();
        let mut cuts = Vec::with_capacity(marks.len());
        for same in marks.chunk_by(|a, b| a == b) {
            let Some(k) = same.first() else { continue };
            cuts.push(*k);
            // (a key of many rows has a range to itself: every thread counts there)
            if same.len() > 1 {
                cuts.extend(k.checked_add(1));
            }
        }
        cuts.dedup();
        Cuts::Keys(cuts)
    }

    /// How many ranges there are, of those `asked`.
    fn ranges(&self, asked: usize) -> usize {
        match self {
            Cuts::Digits(..) => asked,
            Cuts::Keys(cuts) => cuts.len().saturating_add(1),
        }
    }

    #[inline]
    fn range(&self, k: u64) -> usize {
        match self {
            Cuts::Digits(least, shift) => digit(k.saturating_sub(*least), *shift),
            Cuts::Keys(cuts) => cuts.partition_point(|c| *c <= k),
        }
    }
}

/// How far a number up to `wide` is moved for its leading digits to be below `slots`, a power of two.
fn shift_of(wide: u64, slots: usize) -> u32 {
    let bits = u64::BITS.saturating_sub(wide.leading_zeros());
    bits.saturating_sub(slots.trailing_zeros())
}

#[inline]
fn digit(k: u64, shift: u32) -> usize {
    k.checked_shr(shift).unwrap_or(0) as usize
}

/// Rows in the order of their keys, those of one key as they were.
pub struct Placed<E> {
    of: Vec<E>,
    /// Where each range starts, and the end.
    first: Vec<usize>,
}

/// The least and the greatest of `n` keys, and how many of the lowest bits are the same in all of them (those of whole numbers
/// held as doubles). `None`: there is none, or a worker failed.
fn ends(n: usize, key: &(impl Fn(usize) -> u64 + Sync)) -> Option<(u64, u64, u32)> {
    let one = key(0);
    let part = |t: usize| {
        let from = t.saturating_mul(SHARE.get());
        let all = (from..from.saturating_add(SHARE.get()).min(n)).map(key);
        all.fold((u64::MAX, 0u64, 0u64), |(a, b, c), k| {
            (a.min(k), b.max(k), c | (k ^ one))
        })
    };
    let parts = pool::map(n.div_ceil(SHARE.get()), part)?;
    let all = parts
        .into_iter()
        .reduce(|(a, b, c), (d, e, f)| (a.min(d), b.max(e), c | f));
    all.map(|(a, b, c)| (a, b, c.trailing_zeros().min(u64::BITS - 1)))
}

impl<E: Entry> Placed<E> {
    /// The `n` rows by `key`, whose keys are in `least..=most`; `entry` puts a key and a row together. `None`: a worker failed.
    fn of(
        n: usize,
        key: &(impl Fn(usize) -> u64 + Sync),
        ends: (u64, u64),
        entry: impl Fn(u64, u32) -> E + Sync,
    ) -> Option<Placed<E>> {
        let ranges = (n / RANGE.get()).max(1).next_power_of_two().min(RANGES.get());
        let cuts = Cuts::of(n, key, ends, ranges);
        let ranges = cuts.ranges(ranges);
        let share = n
            .div_ceil(super::configured_threads().saturating_mul(4).max(1))
            .max(SHARE.get());
        let tasks = n.div_ceil(share);
        let rows = |t: usize| {
            let from = t.saturating_mul(share).min(n);
            from..from.saturating_add(share).min(n)
        };
        let counts = pool::map(tasks, |t| {
            let mut met = vec![0u32; ranges];
            for i in rows(t) {
                if let Some(m) = met.get_mut(cuts.range(key(i))) {
                    *m = m.wrapping_add(1);
                }
            }
            met
        })?;
        // (each task has a place of its own in each range, in turn: the rows of a range come as they were)
        let mut of = vec![E::default(); n];
        let mut first = Vec::with_capacity(ranges.saturating_add(1));
        let mut own: Vec<Vec<std::slice::IterMut<'_, E>>> = Vec::new();
        own.resize_with(tasks, || Vec::with_capacity(ranges));
        let (mut rest, mut at) = (of.as_mut_slice(), 0usize);
        for r in 0..ranges {
            first.push(at);
            for (met, own) in counts.iter().zip(&mut own) {
                let size = met.get(r).copied().unwrap_or(0) as usize;
                let (here, after) = std::mem::take(&mut rest).split_at_mut_checked(size)?;
                own.push(here.iter_mut());
                rest = after;
                at = at.saturating_add(size);
            }
        }
        first.push(at);
        pool::each(own, |t, mut own| {
            for i in rows(t) {
                let k = key(i);
                if let Some(slot) = own.get_mut(cuts.range(k)).and_then(Iterator::next) {
                    *slot = entry(k, i as u32);
                }
            }
        })
        .then_some(Placed { of, first })
    }

    /// Its ranges, several for each task where they are short.
    fn tasks(&mut self) -> Vec<Vec<&mut [E]>> {
        let mut tasks: Vec<Vec<&mut [E]>> = Vec::new();
        let mut held = usize::MAX;
        for part in self.ranges_mut() {
            if held >= SHARE.get() / 2 {
                tasks.push(Vec::new());
                held = 0;
            }
            held = held.saturating_add(part.len());
            if let Some(t) = tasks.last_mut() {
                t.push(part);
            }
        }
        tasks
    }

    fn ranges_mut(&mut self) -> Vec<&mut [E]> {
        let mut rest = self.of.as_mut_slice();
        let sizes = self.first.iter().zip(self.first.iter().skip(1));
        let mut out = Vec::with_capacity(self.first.len());
        for (a, b) in sizes {
            let (here, after) = std::mem::take(&mut rest)
                .split_at_mut_checked(b.saturating_sub(*a))
                .unwrap_or_default();
            out.push(here);
            rest = after;
        }
        out
    }

    /// What `told` says of each of `n` rows, by its key. `None`: a worker failed.
    fn before(mut self, n: usize, weight: &(impl Fn(usize) -> u32 + Sync), told: Told) -> Option<Vec<u32>> {
        let out: Vec<AtomicU32> = zeros(n);
        let held = |e: &E| weight(e.row() as usize);
        let tasks = self.tasks();
        // (a range of many rows is every thread's, one range at a time; the others are shared out)
        let large = |t: &[&mut [E]]| match t {
            [one] if one.len() >= LARGE.get() => Counted::of_many(one, &held, told),
            _ => None,
        };
        let wholes: Vec<Option<Counted>> = tasks.iter().map(|t| large(t)).collect();
        let slots: Vec<Mutex<Vec<&mut [E]>>> = tasks.into_iter().map(Mutex::new).collect();
        // (a key is in one range alone: what each holds is what those after it have before them)
        let met = pool::map(slots.len(), |t| {
            if let Some(Some(whole)) = wholes.get(t) {
                return Some(vec![(whole.all, None)]);
            }
            let mut parts = slots.get(t)?.lock().ok()?;
            let mut room = Room::default();
            let of = |part: &mut &mut [E]| match Counted::of(part, &held, told) {
                Some(counted) => (counted.all, Some(counted)),
                None => {
                    room.settle(part);
                    let runs = part
                        .chunk_by(|a, b| a.key() == b.key())
                        .map(|run| sum(run, &held));
                    let all = runs.fold(0u32, |k, own| k.wrapping_add(told.counts(own)));
                    (all, None)
                }
            };
            Some(parts.iter_mut().map(of).collect::<Vec<_>>())
        })?;
        let mut sum_before = 0u32;
        let mut before = Vec::with_capacity(met.len());
        for own in met {
            let first = sum_before;
            let own = own?;
            sum_before = own.iter().fold(first, |k, (all, _)| k.wrapping_add(*all));
            before.push((first, own));
        }
        for (t, whole) in wholes.iter().enumerate() {
            let (Some(whole), Some((at, _))) = (whole, before.get(t)) else {
                continue;
            };
            let parts = slots.get(t)?.lock().ok()?;
            let shares: Vec<&[E]> = parts.iter().flat_map(|p| p.chunks(SHARE.get())).collect();
            pool::run(shares.len(), |i| {
                whole.tell(shares.get(i).copied().unwrap_or(&[]), *at, &out)
            })
            .then_some(())?;
        }
        let done = pool::map(slots.len(), |t| {
            if let Some(Some(_)) = wholes.get(t) {
                return Some(());
            }
            let parts = slots.get(t)?.lock().ok()?;
            let (first, own) = before.get(t)?;
            let mut at = *first;
            for (part, (all, counted)) in parts.iter().zip(own) {
                match counted {
                    Some(counted) => counted.tell(part, at, &out),
                    None => {
                        let mut at = at;
                        for run in part.chunk_by(|a, b| a.key() == b.key()) {
                            let own = sum(run, &held);
                            let says = if told == Told::Held && own == 0 {
                                NOT_HELD
                            } else {
                                at
                            };
                            for e in run {
                                if let Some(slot) = out.get(e.row() as usize) {
                                    slot.store(says, Relaxed);
                                }
                            }
                            at = at.wrapping_add(told.counts(own));
                        }
                    }
                }
                at = at.wrapping_add(*all);
            }
            Some(())
        })?;
        drop(slots);
        done.into_iter()
            .all(|d| d.is_some())
            .then(|| out.into_iter().map(AtomicU32::into_inner).collect())
    }

    /// The rows, in order.
    fn rows(mut self) -> Option<Vec<u32>> {
        pool::each(self.tasks(), |_, parts| {
            let mut room = Room::default();
            parts.into_iter().for_each(|p| room.settle(p));
        })
        .then_some(())?;
        Some(pool::filled(self.of.len(), |from, out| {
            let own = self.of.get(from..).unwrap_or(&[]);
            out.iter_mut().zip(own).for_each(|(o, e)| *o = e.row());
        }))
    }
}

fn sum<E>(run: &[E], held: &impl Fn(&E) -> u32) -> u32 {
    run.iter().fold(0u32, |k, e| k.wrapping_add(held(e)))
}

/// The least and the greatest key of some rows.
fn keys_within<E: Entry>(part: &[E]) -> (u64, u64) {
    let all = part.iter().map(|e| e.key());
    all.fold((u64::MAX, 0u64), |(a, b), k| (a.min(k), b.max(k)))
}

/// How many times the rows of each of the `wide` keys from `least` on are counted.
fn counts<E: Entry>(part: &[E], least: u64, wide: usize, held: &impl Fn(&E) -> u32) -> Vec<u32> {
    let mut out = vec![0u32; wide];
    for e in part {
        if let Some(k) = out.get_mut(e.key().wrapping_sub(least) as usize) {
            *k = k.wrapping_add(held(e));
        }
    }
    out
}

/// What is before each key of a range whose keys are about as near one another as its rows are many: counted, no row moved.
struct Counted {
    least: u64,
    /// For each key from the least on; [`NOT_HELD`] where that is asked.
    before: Vec<u32>,
    /// What the range holds in all.
    all: u32,
}

impl Counted {
    /// `None`: keys far from one another.
    fn of<E: Entry>(part: &[E], held: &impl Fn(&E) -> u32, told: Told) -> Option<Counted> {
        let (least, most) = keys_within(part);
        let wide = usize::try_from(most.saturating_sub(least)).ok()?.checked_add(1)?;
        if wide > part.len().saturating_mul(KEYS_PER_ROW.get()).max(FEW.get()) {
            return None;
        }
        Some(Counted::told(least, counts(part, least, wide, held), told))
    }

    /// [`Counted::of`] by every thread; `None`: too many keys for each to count them all, or a worker failed.
    fn of_many<E: Entry>(part: &[E], held: &(impl Fn(&E) -> u32 + Sync), told: Told) -> Option<Counted> {
        let shares: Vec<&[E]> = part.chunks(part.len().div_ceil(16).max(1)).collect();
        let share = |i: usize| shares.get(i).copied().unwrap_or(&[]);
        let ends = pool::map(shares.len(), |i| keys_within(share(i)))?;
        let (least, most) = ends.into_iter().reduce(|(a, b), (c, d)| (a.min(c), b.max(d)))?;
        let wide = usize::try_from(most.saturating_sub(least)).ok()?.checked_add(1)?;
        if wide > part.len() / 64 {
            return None;
        }
        let mut met = pool::map(shares.len(), |i| counts(share(i), least, wide, held))?.into_iter();
        let mut own = met.next()?;
        for more in met {
            own.iter_mut().zip(more).for_each(|(a, b)| *a = a.wrapping_add(b));
        }
        Some(Counted::told(least, own, told))
    }

    /// Of the rows `before` of each key from `least` on.
    fn told(least: u64, mut before: Vec<u32>, told: Told) -> Counted {
        let mut all = 0u32;
        for k in &mut before {
            let own = *k;
            *k = if told == Told::Held && own == 0 {
                NOT_HELD
            } else {
                all
            };
            all = all.wrapping_add(told.counts(own));
        }
        Counted { least, before, all }
    }

    /// Writes what is before each row of `part`, `at` being before all of them.
    fn tell<E: Entry>(&self, part: &[E], at: u32, out: &[AtomicU32]) {
        for e in part {
            let own = self.before.get(e.key().wrapping_sub(self.least) as usize);
            if let (Some(own), Some(slot)) = (own, out.get(e.row() as usize)) {
                let says = if *own == NOT_HELD {
                    NOT_HELD
                } else {
                    own.wrapping_add(at)
                };
                slot.store(says, Relaxed);
            }
        }
    }
}

fn zeros(n: usize) -> Vec<AtomicU32> {
    bytemuck::allocation::zeroed_vec(n)
}

/// What puts a range in order, kept from one to the next.
struct Room<E> {
    spare: Vec<E>,
    from: Vec<u32>,
}

impl<E> Default for Room<E> {
    fn default() -> Self {
        Room {
            spare: Vec::new(),
            from: Vec::new(),
        }
    }
}

impl<E: Entry> Room<E> {
    /// Puts `v`, whose equal keys are in the order of their rows, in order.
    fn settle(&mut self, v: &mut [E]) {
        if v.len() <= FEW.get() {
            return v.sort_unstable();
        }
        let ends = v
            .iter()
            .fold((u64::MAX, 0u64), |(a, b), e| (a.min(e.key()), b.max(e.key())));
        let (least, most) = ends;
        if least == most {
            return;
        }
        let slots = (v.len() / 2).next_power_of_two();
        let shift = shift_of(most.saturating_sub(least), slots);
        let slot = |e: &E| digit(e.key().saturating_sub(least), shift);
        self.from.clear();
        self.from.resize(slots.saturating_add(1), 0);
        for e in v.iter() {
            if let Some(m) = self.from.get_mut(slot(e).saturating_add(1)) {
                *m = m.wrapping_add(1);
            }
        }
        let (mut sum, mut most) = (0u32, 0u32);
        for m in &mut self.from {
            most = most.max(*m);
            sum = sum.wrapping_add(*m);
            *m = sum;
        }
        // (keys of one digit, as those of a few values, or far from the others, are told apart by the next ones)
        let heaped = most as usize > HEAP.get() && shift > 0;
        let ends = if heaped { self.from.clone() } else { Vec::new() };
        self.spare.clear();
        self.spare.extend_from_slice(v);
        for e in &self.spare {
            if let Some(at) = self.from.get_mut(slot(e)) {
                if let Some(to) = v.get_mut(*at as usize) {
                    *to = *e;
                }
                *at = at.wrapping_add(1);
            }
        }
        if heaped {
            let mut left = v;
            for (a, b) in ends.iter().zip(ends.iter().skip(1)) {
                let size = b.saturating_sub(*a) as usize;
                let Some((own, rest)) = std::mem::take(&mut left).split_at_mut_checked(size) else {
                    return;
                };
                self.settle(own);
                left = rest;
            }
        } else if shift > 0 {
            // (each is a few places from its own)
            for i in 1..v.len() {
                let Some((before, [e, ..])) = v.split_at_mut_checked(i) else {
                    return;
                };
                let own = *e;
                let mut hole = e;
                for x in before.iter_mut().rev() {
                    if *x <= own {
                        break;
                    }
                    *hole = *x;
                    hole = x;
                }
                *hole = own;
            }
        }
    }
}

/// What is told of the key of a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Told {
    /// How many rows are before it.
    Rows,
    /// How many different keys are.
    Values,
    /// As `Rows`; [`NOT_HELD`] where no row counted has it.
    Held,
}

impl Told {
    /// What a key adds to what is before those after it, that rows counted `own` times have.
    fn counts(self, own: u32) -> u32 {
        match self {
            Told::Values => u32::from(own > 0),
            Told::Rows | Told::Held => own,
        }
    }
}

/// What [`Told::Held`] says of a key that no row has.
pub const NOT_HELD: u32 = u32::MAX;

/// Bytes held for each row while many are put in order, beside what is given back.
pub const BYTES: usize = std::mem::size_of::<(u64, u32)>();

/// Puts `n` rows in the order of `key`, `most` at most where that is known, and gives them to `narrow`, or to `wide` where 32 bits do not tell their keys apart.
fn placed<R>(
    n: usize,
    key: &(impl Fn(usize) -> u64 + Sync),
    most: Option<u64>,
    narrow: impl FnOnce(Placed<u64>) -> Option<R>,
    wide: impl FnOnce(Placed<(u64, u32)>) -> Option<R>,
) -> Option<R> {
    u32::try_from(n).ok()?;
    let (least, most, low) = match most {
        Some(most) => (0, most, 0),
        None => ends(n, key)?,
    };
    let key = |i: usize| key(i).saturating_sub(least) >> low;
    let ends = (0, most.saturating_sub(least) >> low);
    match u32::try_from(ends.1) {
        Ok(_) => narrow(Placed::of(n, &key, ends, |k, r| k << ROW | u64::from(r))?),
        Err(_) => wide(Placed::of(n, &key, ends, |k, r| (k, r))?),
    }
}

/// The first of `n` rows for which `of` does not hold, those for which it does coming first.
fn first_not(n: usize, of: impl Fn(usize) -> bool) -> usize {
    let (mut from, mut to) = (0usize, n);
    while from < to {
        let half = from.midpoint(to);
        match of(half) {
            true => from = half.saturating_add(1),
            false => to = half,
        }
    }
    from
}

/// [`before`] of rows that stand in the order of their keys, as those of a day after another do, or in the opposite one: read off
/// them. `None`: they do not, or a worker failed.
fn as_they_stand(n: usize, key: &(impl Fn(usize) -> u64 + Sync), told: Told) -> Option<Vec<u32>> {
    // (a few rows say so sooner of most others)
    let some = || (0..n).step_by((n / 64).max(1)).map(key);
    let up = some().is_sorted();
    if !up && !some().is_sorted_by(|a, b| a >= b) {
        return None;
    }
    let share = |t: usize| {
        (
            t.saturating_mul(SHARE.get()),
            t.saturating_add(1).saturating_mul(SHARE.get()).min(n),
        )
    };
    // the keys that begin in each share, and before it
    let begin = pool::map(n.div_ceil(SHARE.get()), |t| {
        let (from, to) = share(t);
        let mut last = key(from.saturating_sub(1));
        let (mut begin, mut fine) = (u32::from(from == 0), true);
        for i in from..to {
            let k = key(i);
            fine &= if up { last <= k } else { last >= k };
            begin = begin.wrapping_add(u32::from(k != last));
            last = k;
        }
        fine.then_some(begin)
    })?;
    let mut keys = 0u32;
    let mut first = Vec::with_capacity(begin.len());
    for b in begin {
        first.push(keys);
        keys = keys.wrapping_add(b?);
    }
    let mut out = vec![0u32; n];
    let done = pool::each(out.chunks_mut(SHARE.get()).collect(), |t, out: &mut [u32]| {
        let (from, to) = share(t);
        let mut number = first.get(t).copied().unwrap_or(0);
        let mut i = from;
        while i < to {
            let k = key(i);
            let same = (i..to).take_while(|j| key(*j) == k).count();
            let past = i.saturating_add(same);
            // (the rows of the key that are in other shares)
            let began = i == from && i > 0 && key(i.saturating_sub(1)) == k;
            let start = match began {
                true => first_not(i, |j| key(j) != k),
                false => i,
            };
            let end = match past == to {
                true => past.saturating_add(first_not(n.saturating_sub(past), |j| {
                    key(past.saturating_add(j)) == k
                })),
                false => past,
            };
            let own = if began { number.wrapping_sub(1) } else { number };
            let says = match (told, up) {
                (Told::Values, true) => own,
                (Told::Values, false) => keys.wrapping_sub(own).wrapping_sub(1),
                (Told::Rows | Told::Held, true) => start as u32,
                (Told::Rows | Told::Held, false) => n.saturating_sub(end) as u32,
            };
            let all = i.saturating_sub(from)..past.saturating_sub(from);
            out.get_mut(all).unwrap_or(&mut []).fill(says);
            number = own.wrapping_add(1);
            i = past;
        }
    });
    done.then_some(out)
}

/// For each of `n` rows, `u32::MAX` of them at most, what `told` says of its `key` among those of all, each counted once. `most`:
/// no key is larger. `None`: too many rows, or a worker failed.
pub fn before(
    n: usize,
    key: impl Fn(usize) -> u64 + Sync,
    most: Option<u64>,
    told: Told,
) -> Option<Vec<u32>> {
    match n {
        0 => Some(Vec::new()),
        _ => as_they_stand(n, &key, told).or_else(|| before_weighed(n, (key, most), |_| 1, told)),
    }
}

/// [`before`], a row being counted as many times as `weight` says, 0 where it only asks.
pub fn before_weighed(
    n: usize,
    (key, most): (impl Fn(usize) -> u64 + Sync, Option<u64>),
    weight: impl Fn(usize) -> u32 + Sync,
    told: Told,
) -> Option<Vec<u32>> {
    if n == 0 {
        return Some(Vec::new());
    }
    placed(
        n,
        &key,
        most,
        |p| p.before(n, &weight, told),
        |p| p.before(n, &weight, told),
    )
}

/// The `n` rows in the order of their `key`, those of one key as they were. `None`: too many rows, or a worker failed.
pub fn in_order(n: usize, key: impl Fn(usize) -> u64 + Sync) -> Option<Vec<u32>> {
    if n == 0 {
        return Some(Vec::new());
    }
    placed(n, &key, None, Placed::rows, Placed::rows)
}

#[cfg(test)]
#[path = "placed_tests.rs"]
mod tests;
