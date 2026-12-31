//! The grouped sums of compressed columns, one 64-bit word per group and column
//! (`docs/dev/storage-engine.md`, "Grouped sums: one word per group"). A word holds the sum in its low
//! bits and the rows that had a value above them, so a row costs one addition: what it adds is its
//! data id (value encoding) or its value taken from a table by data id, with a one above. A word is
//! emptied into wider totals before it could overflow. Integer additions give the same result in
//! any order: the rows may be shared by morsels, by copies of the words or by partitions of the
//! groups.
//!
//! - **Few groups**: each worker holds every group's word. A grouping column of a few thousand data
//!   ids is not looked up per row: its ids number the words, and the groups are found at the end.
//! - **Many groups** (one per customer): the workers sort the rows of a few morsels by ranges of
//!   groups ([`PARTITION_BITS`]), then add each range's rows to its words, which stay in cache.
//!
//! Role: group column (fast-path)

use bicraft_env::seams::{Seam, is_drawn};
use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::{
    BLOCK, Col, Key, KeyPart, MORSEL, Packed, Plan, Read, Scratch, Selection, TABLE_LARGE, TABLE_LARGEST,
    TABLE_MIDDLE, TABLE_SMALL, configured_threads, drop_groups, env_rows, list_rows, morsels, pool,
    rows_per_thread, threads_for, too_small, wide::wide,
};
use crate::pool::Once as _;

/// The values summed, by data id of a compressed column.
#[derive(Debug, Clone, Copy)]
pub enum IdValues<'a> {
    /// A value-encoded column: the ids below `first` are blanks, the others hold
    /// `base + step × id`.
    Affine { first: u32, base: i64, step: i64 },
    /// The value of each id, and whether it has one (a blank has none): of a column whose ids do not
    /// lie far apart ([`Packed::is_far`]).
    Table { values: &'a [i64], valid: &'a [bool] },
    /// The same, made ready once and kept with the column.
    Kept(&'a ValueTable),
}

/// Per group, the sum of a column's values and how many there are.
#[derive(Debug, Clone)]
pub struct Sums(Held);

#[derive(Debug, Clone)]
enum Held {
    /// As the scan made them: a word per group, the sum of ids or values in the low `bits` bits,
    /// the values counted above. The sum of the values is `each × values + times × low bits`.
    Words {
        /// (cells the workers wrote side by side, read as plain numbers since)
        words: Arc<Vec<AtomicU64>>,
        bits: u32,
        each: i64,
        times: i64,
    },
    /// Totals that 64 bits hold whatever the group, and counts that 32 bits do.
    Narrow {
        sums: Vec<i64>,
        counts: Vec<u32>,
    },
    Wide {
        sums: Vec<i128>,
        counts: Vec<u64>,
    },
}

impl Sums {
    /// The sums `sums` of `counts` values.
    pub fn new(sums: Vec<i128>, counts: Vec<u64>) -> Sums {
        Sums(Held::Wide { sums, counts })
    }

    /// Groups.
    pub fn len(&self) -> usize {
        match &self.0 {
            Held::Words { words, .. } => words.len(),
            Held::Narrow { sums, counts } => sums.len().min(counts.len()),
            Held::Wide { sums, counts } => sums.len().min(counts.len()),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The sum and the count of group `g` (0 and 0 past the groups).
    #[inline]
    pub fn get(&self, g: usize) -> (i128, u64) {
        match &self.0 {
            Held::Words {
                words,
                bits,
                each,
                times,
            } => {
                let w = words.get(g).map_or(0, |w| w.load(Ordering::Relaxed));
                let (s, n) = (w & ((1 << bits) - 1), w >> bits);
                (sum_of(*each, n, *times, u128::from(s)), n)
            }
            Held::Narrow { sums, counts } => (
                sums.get(g).copied().map_or(0, i128::from),
                counts.get(g).copied().map_or(0, u64::from),
            ),
            Held::Wide { sums, counts } => (
                sums.get(g).copied().unwrap_or(0),
                counts.get(g).copied().unwrap_or(0),
            ),
        }
    }

    /// The sum and the count of the groups `groups` together: a running total adds up those of every
    /// day before, for each day.
    pub fn total(&self, groups: &[usize]) -> (i128, u64) {
        match &self.0 {
            Held::Words {
                words,
                bits,
                each,
                times,
            } => {
                let low = (1u64 << bits) - 1;
                let (mut sum, mut rows) = (0u128, 0u64);
                for w in groups.iter().filter_map(|g| words.get(*g)) {
                    let w = w.load(Ordering::Relaxed);
                    sum += u128::from(w & low);
                    rows = rows.saturating_add(w >> bits);
                }
                (sum_of(*each, rows, *times, sum), rows)
            }
            Held::Narrow { sums, counts } => {
                let (mut sum, mut rows) = (0i128, 0u64);
                for g in groups {
                    if let (Some(s), Some(n)) = (sums.get(*g), counts.get(*g)) {
                        sum += i128::from(*s);
                        rows = rows.saturating_add(u64::from(*n));
                    }
                }
                (sum, rows)
            }
            Held::Wide { sums, counts } => {
                let (mut sum, mut rows) = (0i128, 0u64);
                for g in groups {
                    if let (Some(s), Some(n)) = (sums.get(*g), counts.get(*g)) {
                        sum = sum.saturating_add(*s);
                        rows = rows.saturating_add(*n);
                    }
                }
                (sum, rows)
            }
        }
    }

    /// The sum and the count of each group, in order.
    pub fn iter(&self) -> impl Iterator<Item = (i128, u64)> + '_ {
        (0..self.len()).map(|g| self.get(g))
    }

    pub fn bytes(&self) -> usize {
        match &self.0 {
            Held::Words { words, .. } => words.len().saturating_mul(8),
            Held::Narrow { sums, .. } => sums.len().saturating_mul(12),
            Held::Wide { sums, .. } => sums.len().saturating_mul(24),
        }
    }
}

/// `n` words of 0 the workers can write side by side: from the system as they are, so that each page
/// is first written by the worker that fills it. `None`: no memory for them.
fn zeros(n: usize) -> Option<Vec<AtomicU64>> {
    bytemuck::allocation::try_zeroed_vec(n).ok()
}

/// A group's sum, or its count, as it is held.
trait Total: Copy + Default + Send {
    type Of;
    fn add(&mut self, x: Self::Of);
}

impl Total for i128 {
    type Of = i128;
    #[inline]
    fn add(&mut self, x: i128) {
        *self = self.saturating_add(x);
    }
}

/// (Of a column whose sums it holds: [`SumCol::narrow`].)
impl Total for i64 {
    type Of = i128;
    #[inline]
    fn add(&mut self, x: i128) {
        *self = self.wrapping_add(x as i64);
    }
}

impl Total for u64 {
    type Of = u64;
    #[inline]
    fn add(&mut self, n: u64) {
        *self = self.wrapping_add(n);
    }
}

/// (Of as many rows as it counts: [`SumCol::narrow`].)
impl Total for u32 {
    type Of = u64;
    #[inline]
    fn add(&mut self, n: u64) {
        *self = self.wrapping_add(n as u32);
    }
}

/// `each × n + times × s`.
#[inline]
fn sum_of(each: i64, n: u64, times: i64, s: u128) -> i128 {
    // (a product of two 64-bit numbers never overflows, and is one instruction)
    let product = |by: i64, x: i64| i128::from(by) * i128::from(x);
    match (i64::try_from(s), i64::try_from(n)) {
        (Ok(s), Ok(n)) => product(each, n).saturating_add(product(times, s)),
        _ => i128::from(each)
            .saturating_mul(i128::from(n))
            .saturating_add(i128::from(times).saturating_mul(i128::try_from(s).unwrap_or(i128::MAX))),
    }
}

/// Copies of the words of a scan of few groups: row `i` adds to copy `i % 4`, so rows of one group
/// that follow each other do not wait for one another's addition through memory.
const COPIES: usize = 4;
/// Most words a copy holds for the copies to be kept: with more groups, rows that follow each
/// other seldom share one.
const COPIES_MAX: usize = 64;
/// Words left unused before and after a worker's: small vectors of different workers would
/// otherwise share cache lines, which their additions would pass from core to core.
const PAD: usize = 16;
/// Most data ids of a lone grouping column whose words are numbered by its ids: they stay in the
/// first cache level.
const BY_ID_MAX: Seam = Seam::new("scan::sums::BY_ID_MAX", 1 << 12);
/// Most bytes of words a worker holds for every group; above it the rows are sorted by ranges of
/// groups first.
const EVERY_GROUP_BYTES: Seam = Seam::new("scan::sums::EVERY_GROUP_BYTES", 1 << 19);
/// Groups of a range, as a power of two: its words take 128 KiB.
const PARTITION_BITS: Seam = Seam::new("scan::sums::PARTITION_BITS", 14).among(&[1, 2, 3, 5, 8, 14]);
/// Fewest groups of a range, as a power of two, where larger ones would be too few for the workers.
const PARTITION_BITS_LEAST: Seam = Seam::new("scan::sums::PARTITION_BITS_LEAST", 12).among(&[0, 1, 2, 4, 12]);
/// Ranges for each worker, at least, for two of them to want the same one seldom.
const PARTITIONS_EACH: Seam = Seam::new("scan::sums::PARTITIONS_EACH", 4);
/// Most ranges made for that: the pages the rows are written to stay in the first level of the
/// processor's address cache.
const PARTITIONS_NEAR: Seam = Seam::new("scan::sums::PARTITIONS_NEAR", 64);
/// Most ranges of groups, while they hold few enough groups: the rows are written to as many places
/// at a time.
const PARTITIONS: Seam = Seam::new("scan::sums::PARTITIONS", 128);
/// Rows of a range a worker sorts out before it adds them, at least on average.
const PARTITION_ROWS: Seam = Seam::new("scan::sums::PARTITION_ROWS", 1 << 12);
/// Most morsels a worker sorts at once.
const CHUNK_MAX: Seam = Seam::new("scan::sums::CHUNK_MAX", 16);
/// Most bytes of sorted rows the workers hold together, whatever the memory they may use.
const SORTED_BYTES: Seam = Seam::new("scan::sums::SORTED_BYTES", 128 << 20).of(1 << 14);

/// The part of a block a filter has to leave at most for its rows to be listed and read alone (a
/// numerator and a denominator): a total of value-encoded ids costs less with the others masked, a
/// vector at a time, than a row at a time;
const LISTED_IN_ALL: (usize, usize) = (1, 16);
/// a total of values read from a table by id;
const LISTED_LOOKED: (usize, usize) = (1, 3);
/// and a sum by group, where a dropped row costs as much as another.
const LISTED_BY_GROUP: (usize, usize) = (7, 8);

/// Runs of groups in a block of which some rows are dropped, at most, for the others not to be listed.
const FEW_RUNS: Seam = Seam::new("scan::sums::FEW_RUNS", 8);

/// [`EVERY_GROUP_BYTES`], or `BICRAFT_SCAN_EVERY_GROUP_BYTES` (tuning, and random comparisons through the
/// ranges of groups on small tables).
fn every_group_bytes() -> usize {
    if is_drawn() {
        return EVERY_GROUP_BYTES.get();
    }
    static T: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *T.once(|| env_rows("BICRAFT_SCAN_EVERY_GROUP_BYTES").unwrap_or(EVERY_GROUP_BYTES.get()))
}

/// What a data id adds to its group's word.
#[derive(Debug, Clone)]
enum Adds {
    /// The id from `first` on (nothing below: a blank), with a one above.
    Ids { first: u32 },
    /// Per id, its value less the smallest one, a one to be added above; [`NO_VALUE`] for a blank. In
    /// half the memory of the next: a table of 100,000 amounts stays in the second cache level.
    Narrow(Vec<u32>),
    /// Per id: its value less the smallest one, with a one above; 0 for a blank.
    Table(Vec<u64>),
}

/// Values whose smallest and largest one task finds.
const ENDS_PART: Seam = Seam::new("scan::sums::ENDS_PART", 1 << 15);

/// The smallest and the largest of `values`, a part of them to a task (`None`: all are blanks).
fn ends(values: &[Option<i64>]) -> Option<(i64, i64)> {
    let of = |part: &[Option<i64>]| {
        // (without a branch: one value in two may be a blank)
        let (lo, hi) = part.iter().fold((i64::MAX, i64::MIN), |(lo, hi), v| {
            (lo.min(v.unwrap_or(lo)), hi.max(v.unwrap_or(hi)))
        });
        (lo <= hi).then_some((lo, hi))
    };
    let parts = values.len().div_ceil(ENDS_PART.get());
    let met = (parts > 1 && configured_threads() > 1).then(|| {
        let part = |p: usize| values.chunks(ENDS_PART.get()).nth(p).and_then(of);
        pool::map(parts, part)
    });
    match met.flatten() {
        Some(met) => met
            .into_iter()
            .flatten()
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1))),
        None => of(values),
    }
}

/// A blank in [`Adds::Narrow`].
const NO_VALUE: u32 = u32::MAX;

/// What id `id` adds, read from [`Adds::Narrow`].
#[inline(always)]
fn narrow(table: &[u32], id: u32, one: u64) -> u64 {
    match table.get(id as usize) {
        Some(v) if *v != NO_VALUE => u64::from(*v) + one,
        _ => 0,
    }
}

/// One word per group of a column: its whole sum or, for values too wide to be counted beside, one
/// half of it.
#[derive(Debug, Clone)]
struct Part {
    adds: Adds,
    /// Bits of the sum; the rows are counted above them.
    bits: u32,
    /// Most rows a word takes before it has to be emptied.
    most: u64,
    /// Bits of the value below this part's.
    shift: u32,
    /// The largest value a row adds.
    max: u32,
    /// The same when it does not hold in 32 bits.
    widest: u64,
}

impl Part {
    /// A part whose values are at most `max` (under 2^52): the bits are shared so that a word takes
    /// the most rows.
    fn new(max: u64, shift: u32, adds: impl FnOnce(u64) -> Adds) -> Part {
        let max = max.max(1);
        let rows = (max.leading_zeros() / 2).max(1);
        let bits = 64 - rows;
        Part {
            adds: adds(1 << bits),
            bits,
            most: ((1u64 << rows) - 1).min(((1u64 << bits) - 1) / max),
            shift,
            max: u32::try_from(max).unwrap_or(u32::MAX),
            widest: max,
        }
    }

    /// A part read from a table of `ids` data ids: what `above` gives each (at most `max`; `None`: a blank).
    fn of(ids: usize, max: u64, shift: u32, above: impl Fn(usize) -> Option<u64> + Sync) -> Part {
        Part::new(max, shift, |one| {
            if max < u64::from(NO_VALUE) {
                let add = |id| above(id).and_then(|x| u32::try_from(x).ok()).unwrap_or(NO_VALUE);
                return Adds::Narrow(pool::table(ids, add));
            }
            Adds::Table(pool::table(ids, |id| above(id).map_or(0, |x| x + one)))
        })
    }

    /// The two halves of 32 bits of values up to `widest`.
    fn halves(ids: usize, widest: u64, above: impl Fn(usize) -> Option<u64> + Sync) -> Vec<Part> {
        let low = u64::from(u32::MAX);
        vec![
            Part::of(ids, low, 0, |id| above(id).map(|x| x & low)),
            Part::of(ids, widest >> 32, 32, |id| above(id).map(|x| x >> 32)),
        ]
    }

    /// Data ids of its table.
    fn ids(&self) -> usize {
        match &self.adds {
            Adds::Ids { .. } => 0,
            Adds::Narrow(t) => t.len(),
            Adds::Table(t) => t.len(),
        }
    }

    fn bytes(&self) -> usize {
        match &self.adds {
            Adds::Ids { .. } => 0,
            Adds::Narrow(t) => t.len().saturating_mul(4),
            Adds::Table(t) => t.len().saturating_mul(8),
        }
    }

    /// What a row of id `id` adds.
    fn add(&self, id: u32) -> u64 {
        match &self.adds {
            Adds::Ids { first } if id < *first => 0,
            Adds::Ids { .. } => u64::from(id) + (1 << self.bits),
            Adds::Narrow(t) => narrow(t, id, 1 << self.bits),
            Adds::Table(t) => t.get(id as usize).copied().unwrap_or(0),
        }
    }

    /// A word's sum and rows.
    fn split(&self, word: u64) -> (u64, u64) {
        (word & ((1 << self.bits) - 1), word >> self.bits)
    }
}

/// One summed column.
struct SumCol<'a> {
    packed: &'a Packed,
    parts: Cow<'a, [Part]>,
    /// The rows known to hold a value: those of ids from the first number on and below the second
    /// ([`Packed::ids_within`]); `None` when some other id has no value.
    full: Option<(u32, usize)>,
    /// A sum of `s` over `n` values is `each × n + times × s`.
    each: i64,
    times: i64,
    /// No value is farther from zero.
    farthest: u128,
}

/// The values of a compressed column as its sums add them, by data id: each less the smallest one, in one
/// word of a group, or in two halves of 32 bits when a word would take few rows. What they are does not
/// depend on the scan: a column keeps its own ([`IdValues::Kept`]), whose table of a million values takes
/// longer to make than a million rows to add.
#[derive(Debug, Clone)]
pub struct ValueTable {
    least: i64,
    /// [`SumCol::farthest`].
    farthest: u128,
    /// [`SumCol::full`].
    full: Option<(u32, usize)>,
    /// Rows a word takes.
    rows: u64,
    whole: Option<Part>,
    halves: OnceLock<Vec<Part>>,
}

impl ValueTable {
    /// The table of `ids` data ids, `value` giving each its value (`None`: a blank).
    pub fn new(ids: usize, value: impl Fn(usize) -> Option<i64> + Sync) -> ValueTable {
        let values = pool::table(ids, value);
        let (least, most) = ends(&values).unwrap_or((0, 0));
        // (exact: `least` is the smallest)
        let widest = most.wrapping_sub(least) as u64;
        let above = |id: usize| {
            values
                .get(id)
                .copied()
                .flatten()
                .map(|v| v.wrapping_sub(least) as u64)
        };
        let rows = part_rows(widest);
        let whole = (rows >= 2 * BLOCK as u64).then(|| Part::of(ids, widest, 0, above));
        let halves = OnceLock::new();
        if whole.is_none() {
            let _ = halves.set(Part::halves(ids, widest, above));
        }
        let farthest = most.unsigned_abs().max(least.unsigned_abs());
        ValueTable {
            least,
            farthest: u128::from(farthest),
            full: values
                .iter()
                .skip(3)
                .all(Option::is_some)
                .then_some((3, values.len())),
            rows,
            whole,
            halves,
        }
    }

    /// Its parts for words emptied `slots` at a time (a word emptied too often costs more than a second
    /// word).
    fn parts(&self, slots: usize) -> &[Part] {
        match &self.whole {
            Some(whole) if self.rows >= (slots as u64).saturating_mul(4) => std::slice::from_ref(whole),
            Some(whole) => self.halves.once(|| {
                let above = |id: usize| match whole.add(u32::try_from(id).unwrap_or(NO_VALUE)) {
                    0 => None,
                    word => Some(whole.split(word).0),
                };
                Part::halves(whole.ids(), whole.widest, above)
            }),
            None => self.halves.get().map_or(&[], Vec::as_slice),
        }
    }

    pub fn bytes(&self) -> usize {
        let parts = self.whole.iter().chain(self.halves.get().into_iter().flatten());
        parts.map(Part::bytes).fold(0, usize::saturating_add)
    }
}

impl<'a> SumCol<'a> {
    /// A column whose words are emptied `slots` at a time.
    fn new(packed: &'a Packed, vals: IdValues<'a>, slots: usize) -> SumCol<'a> {
        let kept = |parts, table: &ValueTable| SumCol {
            packed,
            parts,
            full: table.full,
            each: table.least,
            times: 1,
            farthest: table.farthest,
        };
        match vals {
            IdValues::Affine { first, base, step } => SumCol {
                packed,
                parts: Cow::Owned(vec![Part::new(u64::from(packed.max_id()), 0, |_| Adds::Ids {
                    first,
                })]),
                full: Some((first, usize::MAX)),
                each: base,
                times: step,
                farthest: u128::from(base.unsigned_abs()).saturating_add(
                    u128::from(step.unsigned_abs()).saturating_mul(u128::from(packed.max_id())),
                ),
            },
            IdValues::Table { values, valid } => {
                let of = |id: usize| values.get(id).copied().filter(|_| valid.get(id) == Some(&true));
                let table = ValueTable::new(values.len().min(valid.len()), of);
                kept(Cow::Owned(table.parts(slots).to_vec()), &table)
            }
            IdValues::Kept(table) => kept(Cow::Borrowed(table.parts(slots)), table),
        }
    }

    /// Whether its values are read from its data ids alone.
    fn reads_ids(&self) -> bool {
        self.parts.iter().all(|p| matches!(p.adds, Adds::Ids { .. }))
    }

    /// Whether 64 bits hold the sum of any of `rows` rows, and 32 bits their count.
    fn narrow(&self, rows: usize) -> bool {
        u32::try_from(rows).is_ok()
            && self.farthest.saturating_mul(rows as u128) <= u128::from(i64::MAX.unsigned_abs())
    }

    /// Whether every row of `start..end` has a value.
    fn is_full(&self, start: usize, end: usize) -> bool {
        self.full
            .is_some_and(|(first, limit)| self.packed.ids_within(start, end, first, limit))
    }

    /// The sum of `n` values whose parts add up to `s`.
    fn value(&self, s: u128, n: u64) -> i128 {
        sum_of(self.each, n, self.times, s)
    }

    /// What the parts' words `at` add up to, and their rows.
    fn total(&self, words: Option<&Vec<Words>>, at: usize) -> (u128, u64) {
        let (mut sum, mut rows) = (0u128, 0u64);
        for (p, words) in self.parts.iter().zip(words.into_iter().flatten()) {
            let (s, n) = words.total(at, p);
            sum += s << p.shift;
            // (every part counts the same rows)
            rows = n;
        }
        (sum, rows)
    }

    /// Adds a total to a group's sum and count.
    fn add_total(
        &self,
        (sum, rows): (u128, u64),
        s: &mut impl Total<Of = i128>,
        n: &mut impl Total<Of = u64>,
    ) {
        // (most groups of a wide grouping: their places are never written)
        if rows == 0 {
            return;
        }
        s.add(self.value(sum, rows));
        n.add(rows);
    }

    /// Bytes per group: the words, and the totals they are emptied into when `rows` rows can fill one.
    fn group_bytes(&self, rows: usize) -> usize {
        let of = |p: &Part| match rows as u64 > p.most {
            true => 40,
            false => 8,
        };
        self.parts.iter().map(of).sum()
    }
}

/// Rows a word takes when its values are at most `max` ([`Part::new`]).
pub(crate) fn part_rows(max: u64) -> u64 {
    match max.leading_zeros() {
        // (no room for the rows: under 2 bits)
        0..12 => 0,
        z => (1u64 << (z / 2)) - 1,
    }
}

/// The words of one part of a column.
#[derive(Default)]
struct Words {
    /// Those added to, then some never read ([`words_for`], [`PAD`]).
    words: Vec<u64>,
    /// The first of them that are read.
    held: usize,
    /// Rows added since the words were last emptied, at most.
    used: u64,
    /// What they were emptied into, once they have been.
    totals: Vec<(u128, u64)>,
}

impl Words {
    /// `held` words, in a room for `len`.
    fn new(held: usize, len: usize) -> Words {
        Words {
            words: vec![0; len.max(held)],
            held,
            ..Words::default()
        }
    }

    fn held(&mut self) -> &mut [u64] {
        self.words.get_mut(..self.held).unwrap_or_default()
    }

    /// Makes room for `rows` more rows (at most `p.most`).
    fn reserve(&mut self, rows: usize, p: &Part) {
        let rows = rows as u64;
        if self.used.saturating_add(rows) > p.most {
            self.totals.resize(self.held, (0, 0));
            for (w, t) in self.words.iter_mut().zip(&mut self.totals) {
                let (s, n) = p.split(std::mem::take(w));
                t.0 += u128::from(s);
                t.1 += n;
            }
            self.used = 0;
        }
        self.used += rows;
    }

    /// The sum and the rows of word `at`.
    fn total(&self, at: usize, p: &Part) -> (u128, u64) {
        let (s, n) = p.split(self.words.get(at).copied().unwrap_or(0));
        let (ts, tn) = self.totals.get(at).copied().unwrap_or((0, 0));
        (ts + u128::from(s), tn + n)
    }
}

/// The word of each row of a block, read four rows at a time.
trait RowWords: Copy {
    type Four: Copy;
    fn fours(&self) -> impl Iterator<Item = Self::Four>;
    /// The word of row `j` (below 4) of four.
    fn word(&self, four: Self::Four, j: usize) -> usize;
    fn rest(&self) -> impl Iterator<Item = usize>;
}

/// Entry `j` of four.
#[inline(always)]
fn nth(four: &[u32; 4], j: usize) -> usize {
    four.get(j).copied().unwrap_or(0) as usize
}

/// Written out, one per row.
#[derive(Clone, Copy)]
struct Written<'b>(&'b [u32]);

impl<'b> RowWords for Written<'b> {
    type Four = &'b [u32; 4];
    #[inline(always)]
    fn fours(&self) -> impl Iterator<Item = Self::Four> {
        self.0.as_chunks::<4>().0.iter()
    }
    #[inline(always)]
    fn word(&self, four: Self::Four, j: usize) -> usize {
        nth(four, j)
    }
    #[inline(always)]
    fn rest(&self) -> impl Iterator<Item = usize> {
        self.0.as_chunks::<4>().1.iter().map(|g| *g as usize)
    }
}

/// Looked up by the data ids of a grouping column: (ids, id → word). The table has `N` entries, a power
/// of two past every id ([`Plan::pad`]): masked, an id needs no test.
#[derive(Clone, Copy)]
struct Looked<'b, const N: usize>(&'b [u32], &'b [u32; N]);

impl<const N: usize> Looked<'_, N> {
    #[inline(always)]
    fn of(&self, id: usize) -> usize {
        self.1.get(id & (N - 1)).copied().unwrap_or(0) as usize
    }
}

impl<'b, const N: usize> RowWords for Looked<'b, N> {
    type Four = &'b [u32; 4];
    #[inline(always)]
    fn fours(&self) -> impl Iterator<Item = Self::Four> {
        self.0.as_chunks::<4>().0.iter()
    }
    #[inline(always)]
    fn word(&self, four: Self::Four, j: usize) -> usize {
        self.of(nth(four, j))
    }
    #[inline(always)]
    fn rest(&self) -> impl Iterator<Item = usize> {
        self.0.as_chunks::<4>().1.iter().map(|id| self.of(*id as usize))
    }
}

/// The same with a table of any length: (ids, id → word, the word of the ids past it).
#[derive(Clone, Copy)]
struct Tested<'b>(&'b [u32], &'b [u32], u32);

impl Tested<'_> {
    #[inline(always)]
    fn of(&self, id: usize) -> usize {
        self.1.get(id).copied().unwrap_or(self.2) as usize
    }
}

impl<'b> RowWords for Tested<'b> {
    type Four = &'b [u32; 4];
    #[inline(always)]
    fn fours(&self) -> impl Iterator<Item = Self::Four> {
        self.0.as_chunks::<4>().0.iter()
    }
    #[inline(always)]
    fn word(&self, four: Self::Four, j: usize) -> usize {
        self.of(nth(four, j))
    }
    #[inline(always)]
    fn rest(&self) -> impl Iterator<Item = usize> {
        self.0.as_chunks::<4>().1.iter().map(|id| self.of(*id as usize))
    }
}

/// Looked up by the data ids of two grouping columns, added.
#[derive(Clone, Copy)]
struct LookedTwo<R>(R, R);

impl<R: RowWords> RowWords for LookedTwo<R> {
    type Four = (R::Four, R::Four);
    #[inline(always)]
    fn fours(&self) -> impl Iterator<Item = Self::Four> {
        self.0.fours().zip(self.1.fours())
    }
    #[inline(always)]
    fn word(&self, (a, b): Self::Four, j: usize) -> usize {
        self.0.word(a, j).wrapping_add(self.1.word(b, j))
    }
    #[inline(always)]
    fn rest(&self) -> impl Iterator<Item = usize> {
        self.0.rest().zip(self.1.rest()).map(|(a, b)| a.wrapping_add(b))
    }
}

/// Where a block's rows add.
#[derive(Clone, Copy)]
enum Rows<'b> {
    /// All to one word.
    One(usize),
    /// By runs of rows: (offset, rows, word).
    Runs(&'b [(u32, u32, u32)]),
    Written(Written<'b>),
    Looked(Tested<'b>),
    LookedTwo([Tested<'b>; 2]),
}

/// `words[word of row i] += add(ids[i])`, with [`COPIES`] copies row `i` to the word after it by
/// `i % 4`. The words are a power of two, so that a masked place needs no test. Never inlined: one call
/// per block, and the loop's registers do not depend on the code around it.
#[inline(never)]
fn add_each<const COPIED: bool, const WORDS: usize>(
    rows: impl RowWords,
    ids: &[u32],
    words: &mut [u64; WORDS],
    add: impl Fn(u32) -> u64,
) {
    let mut one = |at: usize, id: u32| {
        if let Some(w) = words.get_mut(at & (WORDS - 1)) {
            *w = w.wrapping_add(add(id));
        }
    };
    let (fours, rest) = ids.as_chunks::<4>();
    for (four, ids) in rows.fours().zip(fours) {
        for (j, id) in ids.iter().enumerate() {
            let at = rows.word(four, j);
            one(if COPIED { at.wrapping_add(j) } else { at }, *id);
        }
    }
    for (at, id) in rows.rest().zip(rest) {
        one(at, *id);
    }
}

/// Fewest rows added up in 32 bits at a time for that to be worth it.
const NARROW_ROWS: Seam = Seam::new("scan::sums::NARROW_ROWS", 128);

/// What the rows `ok` keeps (every row without it) of value-encoded ids up to `max` add up to, and how
/// many have a value: the ids as 32-bit lanes, a dropped row or a blank masked to zero, and their sums
/// too as long as they fit.
#[inline(never)]
fn add_masked(ids: &[u32], ok: Option<&[bool]>, first: u32, max: u32) -> (u64, u64) {
    // the rows whose ids add up below 2^32
    let rows = (u32::MAX / max.max(1)) as usize;
    wide(
        #[inline(always)]
        || match (ok, rows >= NARROW_ROWS.get()) {
            (Some(ok), true) => {
                let parts = ids.chunks(rows).zip(ok.chunks(rows));
                parts.fold((0, 0), |sum, (ids, ok)| {
                    let kept = ids.iter().zip(ok).map(|(id, o)| (*id, *o & (*id >= first)));
                    plus(sum, narrow_sum(kept))
                })
            }
            // (every row has a value)
            (None, true) if first == 0 => {
                let sum = ids.chunks(rows).map(|ids| {
                    let sum = ids.iter().fold(0u32, |sum, id| sum.wrapping_add(*id));
                    u64::from(sum)
                });
                (sum.sum(), ids.len() as u64)
            }
            (None, false) if first == 0 => (ids.iter().map(|id| u64::from(*id)).sum(), ids.len() as u64),
            (None, true) => ids.chunks(rows).fold((0, 0), |sum, ids| {
                plus(sum, narrow_sum(ids.iter().map(|id| (*id, *id >= first))))
            }),
            (Some(ok), false) => wide_sum(ids.iter().zip(ok).map(|(id, o)| (*id, *o & (*id >= first)))),
            (None, false) => wide_sum(ids.iter().map(|id| (*id, *id >= first))),
        },
    )
}

#[inline(always)]
fn plus(a: (u64, u64), b: (u64, u64)) -> (u64, u64) {
    (a.0 + b.0, a.1 + b.1)
}

/// The sum of the ids kept, below 2^32 together, and how many.
#[inline(always)]
fn narrow_sum(ids: impl Iterator<Item = (u32, bool)>) -> (u64, u64) {
    let (sum, rows) = ids.fold((0u32, 0u32), |(sum, rows), (id, keep)| {
        let keep = u32::from(keep).wrapping_neg();
        (sum.wrapping_add(id & keep), rows.wrapping_sub(keep))
    });
    (u64::from(sum), u64::from(rows))
}

/// [`narrow_sum`] of ids of any size.
#[inline(always)]
fn wide_sum(ids: impl Iterator<Item = (u32, bool)>) -> (u64, u64) {
    let (sum, rows) = ids.fold((0u64, 0u32), |(sum, rows), (id, keep)| {
        let keep = u32::from(keep).wrapping_neg();
        (sum + u64::from(id & keep), rows.wrapping_sub(keep))
    });
    (sum, u64::from(rows))
}

/// What the rows `ok` keeps (every row without it) add up to, `of` read from a table by data id.
#[inline(never)]
fn add_looked(ids: &[u32], ok: Option<&[bool]>, of: impl Fn(u32) -> u64) -> u64 {
    wide(
        #[inline(always)]
        || match ok {
            None => ids
                .iter()
                .map(
                    #[inline(always)]
                    |id| of(*id),
                )
                .sum(),
            Some(ok) => {
                let kept = ids.iter().zip(ok);
                kept.map(
                    #[inline(always)]
                    |(id, o)| of(*id) & u64::from(*o).wrapping_neg(),
                )
                .sum()
            }
        },
    )
}

/// What a block's rows of one word add up to (`ok`: the rows kept, when not all; `full`: they all have a
/// value).
fn add_all(p: &Part, ids: &[u32], ok: Option<&[bool]>, full: bool) -> u64 {
    match &p.adds {
        Adds::Ids { first } => {
            let first = if full { 0 } else { *first };
            let (sum, rows) = add_masked(ids, ok, first, p.max);
            sum + (rows << p.bits)
        }
        Adds::Narrow(t) => add_looked(ids, ok, |id| narrow(t, id, 1 << p.bits)),
        Adds::Table(t) => add_looked(ids, ok, |id| t.get(id as usize).copied().unwrap_or(0)),
    }
}

/// A block of rows as every column adds it.
struct Block<'b> {
    at: usize,
    len: usize,
    rows: Rows<'b>,
    /// The rows a filter keeps, for [`Rows::One`] and [`Rows::Runs`] (the others send the dropped
    /// rows to a word nobody reads).
    ok: Option<&'b [bool]>,
    /// The rows read, when they are listed and read alone.
    few: Option<&'b [u32]>,
    copied: bool,
    /// The tables the rows are looked up in are padded ([`Plan::pad`]).
    padded: bool,
}

impl Block<'_> {
    /// Adds the block's rows of a column that all hold one id (`word`: what it adds) to `words`.
    fn add_same(&self, word: u64, words: &mut [u64]) {
        let kept = |from: usize, to: usize| match self.ok {
            None => to.saturating_sub(from) as u64,
            Some(ok) => ok
                .get(from..to)
                .map_or(0, |o| o.iter().filter(|x| **x).count() as u64),
        };
        match self.rows {
            Rows::One(at) => {
                if let Some(w) = words.get_mut(at) {
                    let rows = self.few.map(|rows| rows.len() as u64);
                    *w += word * rows.unwrap_or_else(|| kept(0, self.len));
                }
            }
            Rows::Runs(runs) => {
                for (off, len, at) in runs {
                    if let Some(w) = words.get_mut(*at as usize) {
                        *w += word * kept(*off as usize, (*off + *len) as usize);
                    }
                }
            }
            Rows::Written(Written(ids))
            | Rows::Looked(Tested(ids, ..))
            | Rows::LookedTwo([Tested(ids, ..), _]) => {
                self.by_words(ids, words, &AddSame(word));
            }
        }
    }

    /// Adds the block's rows, of data ids `ids`, to `words`.
    fn add_ids(&self, p: &Part, ids: &[u32], full: bool, words: &mut [u64]) {
        match self.rows {
            Rows::One(at) => {
                if let Some(w) = words.get_mut(at) {
                    *w += add_all(p, ids, self.ok, full);
                }
            }
            Rows::Runs(runs) => {
                for (off, len, at) in runs {
                    let run = *off as usize..(*off + *len) as usize;
                    let ok = self.ok.map(|ok| ok.get(run.clone()).unwrap_or(&[]));
                    if let (Some(ids), Some(w)) = (ids.get(run), words.get_mut(*at as usize)) {
                        *w += add_all(p, ids, ok, full);
                    }
                }
            }
            Rows::Written(_) | Rows::Looked(_) | Rows::LookedTwo(_) => {
                self.by_words(ids, words, &AddPart(p, full));
            }
        }
    }

    /// Adds what `adds` says of `ids` to the words of the block's rows, which are not of one word or in runs.
    fn by_words(&self, ids: &[u32], words: &mut [u64], adds: &impl AddRows) {
        fn looked<const N: usize>(
            b: &Block<'_>,
            ids: &[u32],
            words: &mut [u64],
            adds: &impl AddRows,
        ) -> bool {
            let of = |Tested(ids, table, _)| Some(Looked::<N>(ids, <[u32]>::first_chunk(table)?));
            match b.rows {
                Rows::Looked(r) => of(r).map(|r| adds.add(r, b.copied, ids, words)),
                Rows::LookedTwo([x, y]) => of(x)
                    .zip(of(y))
                    .map(|(x, y)| adds.add(LookedTwo(x, y), b.copied, ids, words)),
                _ => None,
            }
            .is_some()
        }
        match self.rows {
            Rows::Written(r) => adds.add(r, self.copied, ids, words),
            Rows::Looked(r) if !self.padded => adds.add(r, self.copied, ids, words),
            Rows::LookedTwo([x, y]) if !self.padded => adds.add(LookedTwo(x, y), self.copied, ids, words),
            Rows::Looked(Tested(_, t, _)) | Rows::LookedTwo([Tested(_, t, _), _]) => {
                let _ = match t.len() {
                    TABLE_LARGEST.. => looked::<TABLE_LARGEST>(self, ids, words, adds),
                    TABLE_LARGE.. => looked::<TABLE_LARGE>(self, ids, words, adds),
                    TABLE_MIDDLE.. => looked::<TABLE_MIDDLE>(self, ids, words, adds),
                    _ => looked::<TABLE_SMALL>(self, ids, words, adds),
                };
            }
            Rows::One(_) | Rows::Runs(_) => {}
        }
    }
}

/// What a block's rows add to their words.
trait AddRows {
    fn add(&self, rows: impl RowWords, copied: bool, ids: &[u32], words: &mut [u64]);
}

/// The same for every row.
struct AddSame(u64);

impl AddRows for AddSame {
    fn add(&self, rows: impl RowWords, copied: bool, ids: &[u32], words: &mut [u64]) {
        let word = self.0;
        add_to(rows, copied, ids, words, |_| word);
    }
}

/// What the part adds for their data ids; whether they all have a value.
struct AddPart<'p>(&'p Part, bool);

impl AddRows for AddPart<'_> {
    fn add(&self, rows: impl RowWords, copied: bool, ids: &[u32], words: &mut [u64]) {
        let AddPart(p, full) = self;
        let one = 1u64 << p.bits;
        match &p.adds {
            Adds::Ids { .. } if *full => add_to(rows, copied, ids, words, |id| u64::from(id) + one),
            Adds::Ids { first } => {
                let first = *first;
                add_to(rows, copied, ids, words, |id| match id >= first {
                    true => u64::from(id) + one,
                    false => 0,
                });
            }
            Adds::Narrow(t) => add_to(rows, copied, ids, words, |id| narrow(t, id, one)),
            Adds::Table(t) => add_to(rows, copied, ids, words, |id| {
                t.get(id as usize).copied().unwrap_or(0)
            }),
        }
    }
}

/// [`add_each`] for the number of words there is room for ([`words_for`]).
fn add_to(rows: impl RowWords, copied: bool, ids: &[u32], words: &mut [u64], add: impl Fn(u32) -> u64) {
    if copied {
        if let Some(words) = words.first_chunk_mut::<WORDS_COPIED>() {
            add_each::<true, WORDS_COPIED>(rows, ids, words, add);
        }
    } else if let Some(words) = words.first_chunk_mut::<WORDS_MOST>() {
        add_each::<false, WORDS_MOST>(rows, ids, words, add);
    } else if let Some(words) = words.first_chunk_mut::<WORDS_FEW>() {
        add_each::<false, WORDS_FEW>(rows, ids, words, add);
    }
}

/// Words a worker makes room for when it holds every group: a power of two past those it adds to. With
/// copies of them, and without.
const WORDS_COPIED: usize = COPIES * COPIES_MAX;
const WORDS_FEW: usize = 1 << 13;
const WORDS_MOST: usize = 1 << 17;

/// The room for `len` words. `None`: they are too many for a worker to hold every group.
fn words_for(len: usize, copied: bool) -> Option<usize> {
    let rooms = match copied {
        true => [WORDS_COPIED; 2],
        false => [WORDS_FEW, WORDS_MOST],
    };
    rooms.into_iter().find(|room| *room >= len)
}

/// Columns lying in one run each over the coming blocks, read from the rows another column counts
/// meanwhile: their value times each word's new rows, once at the end, instead of an addition per
/// row.
struct Stretch {
    /// The row it ends before.
    end: usize,
    /// The column that counts the rows.
    counter: usize,
    /// The columns in one run, and its id.
    held: Vec<(usize, u32)>,
}

/// Whether `held` columns in runs over `rows` rows are better read from the rows counted
/// meanwhile, which reads `words` words before and after, than added row by row.
pub(crate) fn worth_a_stretch(words: usize, rows: usize, held: usize) -> bool {
    words.saturating_mul(held.saturating_add(1)) < rows.saturating_mul(held)
}

/// What a worker holds for every group.
struct Worker {
    /// The data ids of the column being added.
    ids: Vec<u32>,
    /// Per column, its parts' words.
    cols: Vec<Vec<Words>>,
    stretch: Option<Stretch>,
    /// The counter's words when the stretch began.
    before: Vec<u64>,
}

/// How a [`SumScan`] shares its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Share {
    /// Every worker holds every group.
    Every,
    /// The rows are sorted by ranges of 2^`bits` words, `chunk` morsels at a time.
    Ranges { bits: u32, chunk: usize },
}

/// A scan that sums compressed columns of one table by group: the selection and the groups are read
/// once for all of them.
pub struct SumScan<'s, 'a> {
    sel: &'s Selection<'a>,
    key: &'s Key<'a>,
    cols: Vec<SumCol<'a>>,
    rows: usize,
    threads: usize,
    share: Share,
}

impl<'s, 'a> SumScan<'s, 'a> {
    /// The sums of `cols` (columns and how their ids are read) over the rows of `sel` by group of
    /// `key`, on as many threads as the rows are worth and `room` bytes allow (at least one).
    pub fn new(
        sel: &'s Selection<'a>,
        key: &'s Key<'a>,
        cols: &[(&'a Packed, IdValues<'a>)],
        room: usize,
    ) -> SumScan<'s, 'a> {
        let mut scan = SumScan {
            sel,
            key,
            cols: Vec::new(),
            rows: sel.rows,
            threads: 1,
            share: Share::Every,
        };
        let groups = key.groups();
        let words = groups.saturating_mul(8).saturating_mul(cols.len());
        // the words emptied together
        let mut slots = groups;
        // (a word more for the rows a filter drops)
        let past = words_for(groups.saturating_add(1), false).is_none();
        if past || words > every_group_bytes() && !too_small(sel.rows) {
            let (share, range) = Share::ranges(scan.id_words().map_or(groups, Packed::places), cols.len());
            scan.share = share;
            scan.threads = match too_small(sel.rows) {
                true => 1,
                false => configured_threads().min((sel.rows / rows_per_thread()).max(1)),
            };
            slots = slots.min(range);
        } else {
            scan.threads = threads_for(sel.rows, words);
        }
        let col = |(p, v): &(&'a Packed, IdValues<'a>)| SumCol::new(p, *v, slots);
        scan.cols = cols.iter().map(col).collect();
        // fewer rows sorted at a time, then fewer threads, until it fits
        while scan.bytes() > room {
            match &mut scan.share {
                Share::Ranges { chunk, .. } if *chunk > 1 => *chunk /= 2,
                _ if scan.threads > 1 => scan.threads -= 1,
                _ => break,
            }
        }
        scan
    }

    /// The same scan on `threads` threads.
    #[must_use]
    pub fn on(mut self, threads: usize) -> Self {
        self.threads = threads.max(1);
        self
    }

    /// The same scan with its rows sorted by ranges of 2^`bits` words, `chunk` morsels at a time.
    #[cfg(test)]
    pub(crate) fn in_ranges(mut self, bits: u32, chunk: usize) -> Self {
        self.share = Share::Ranges { bits, chunk };
        self
    }

    /// Most bytes the scan holds at once, its result included.
    pub fn bytes(&self) -> usize {
        let groups = self.key.groups();
        let group: usize = self.cols.iter().map(|c| c.group_bytes(self.rows)).sum();
        let result = self.cols.iter().map(|c| match self.share {
            Share::Ranges { .. } if c.narrow(self.rows) => 12,
            _ => 24,
        });
        let result = groups.saturating_mul(result.sum());
        let states = match self.share {
            Share::Every => {
                let slots = groups.max(self.id_groups().map_or(0, Packed::places));
                let copied = slots < COPIES_MAX;
                let len = slots
                    .saturating_add(1)
                    .saturating_mul(if copied { COPIES } else { 1 });
                (words_for(len, copied).unwrap_or(len) + 2 * PAD).saturating_mul(group)
            }
            .saturating_mul(self.threads),
            Share::Ranges { chunk, .. } => self
                .id_words()
                .map_or(groups, Packed::places)
                .saturating_mul(group)
                .saturating_add(
                    chunk
                        .saturating_mul(MORSEL.get() * 8)
                        .saturating_mul(self.cols.len().saturating_add(1))
                        .saturating_mul(self.threads),
                ),
        };
        states.saturating_add(result)
    }

    /// The lone grouping column whose data ids can number the words of a worker that holds every
    /// group ([`BY_ID_MAX`]).
    fn id_groups(&self) -> Option<&'a Packed> {
        let ids = self.lone_ids()?;
        (ids.places() >= COPIES_MAX && ids.places() <= BY_ID_MAX.get()).then_some(ids)
    }

    /// The lone grouping column whose data ids can number the words of the ranges: not many more
    /// than the groups.
    fn id_words(&self) -> Option<&'a Packed> {
        let ids = self.lone_ids()?;
        (ids.places() / 2 <= self.key.groups()).then_some(ids)
    }

    /// The lone column the grouping reads (once, or a year and a month of one date) when it is
    /// compressed and holds no id past its table.
    fn lone_ids(&self) -> Option<&'a Packed> {
        let (first, others) = self.key.parts.split_first()?;
        let Col::Packed(ids) = first.0.codes else {
            return None;
        };
        let same = |p: &KeyPart<'_>| matches!(p.codes, Col::Packed(c) if std::ptr::eq(c, ids));
        (others.iter().all(|(p, _)| same(p)) && ids.knows_ids()).then_some(ids)
    }

    /// Per column, each group's sum and count. `None`: a worker failed.
    pub fn run(self) -> Option<Vec<Sums>> {
        if self.sel.none {
            let words = Arc::new(zeros(self.key.groups())?);
            let none = |_| {
                Sums(Held::Words {
                    words: Arc::clone(&words),
                    bits: 32,
                    each: 0,
                    times: 0,
                })
            };
            return Some(self.cols.iter().map(none).collect());
        }
        if let Some(whole) = self.read_in_statistics() {
            return Some(whole);
        }
        match self.share {
            Share::Every => self.every_group(),
            Share::Ranges { bits, chunk } => self.by_ranges(bits, chunk),
        }
    }

    /// The sums of value-encoded columns over every row, from their segments' statistics.
    fn read_in_statistics(&self) -> Option<Vec<Sums>> {
        if self.sel.filtered() || !self.key.parts.is_empty() {
            return None;
        }
        self.cols
            .iter()
            .map(|c| match &*c.parts {
                [
                    Part {
                        adds: Adds::Ids { first },
                        ..
                    },
                ] => {
                    // (the statistics add up in 64 bits)
                    u64::from(c.packed.max_id()).checked_mul(self.rows as u64)?;
                    let (s, n) = c.packed.id_sum(0, self.rows, *first)?;
                    Some(Sums::new(vec![c.value(u128::from(s), n)], vec![n]))
                }
                _ => None,
            })
            .collect()
    }

    /// Each worker adds its morsels to words of its own for every group.
    fn every_group(&self) -> Option<Vec<Sums>> {
        let groups = self.key.groups();
        let mut plan = Plan::new(self.sel, self.key);
        // the word of the rows a filter drops follows the groups'
        plan.fold_pred(u32::try_from(groups).ok()?);
        // words numbered by the data ids: the groups' table is read at the end
        let mut groups_of: Option<std::borrow::Cow<'_, [u32]>> = None;
        let mut slots = groups;
        if self.id_groups().is_some()
            && let [(_, table, _)] = plan.keys.as_mut_slice()
        {
            slots = table.len();
            groups_of = Some(std::mem::take(table));
            *table = (0..u32::try_from(slots).ok()?).collect::<Vec<u32>>().into();
        }
        let copies = if slots < COPIES_MAX { COPIES } else { 1 };
        for (_, table, last) in plan.keys.iter_mut().filter(|_| copies > 1) {
            let copies = copies as u32;
            table
                .to_mut()
                .iter_mut()
                .for_each(|g| *g = g.wrapping_mul(copies));
            *last = last.wrapping_mul(copies);
        }
        let copied = copies > 1;
        let len = slots.checked_add(1)?.checked_mul(copies)?;
        plan.pad(self.rows);
        let words = Every {
            cols: &self.cols,
            plan,
            by_id: groups_of.is_some(),
            copied,
            dropped: u32::try_from(slots.checked_mul(copies)?).ok()?,
            len,
            listed: match self.cols.iter().all(SumCol::reads_ids) {
                true => LISTED_IN_ALL,
                false => LISTED_LOOKED,
            },
            room: words_for(len, copied)?,
        };
        let workers = morsels(
            self.rows,
            self.threads,
            || (words.worker(), Scratch::default(), Vec::new()),
            |(w, scr, second), start, end| words.morsel(w, scr, second, start, end),
        )?;
        let sums = self.cols.iter().enumerate().map(|(c, col)| {
            // the words of a slot, over the workers and the copies
            let total = |slot: usize| {
                let (mut sum, mut rows) = (0u128, 0u64);
                for (w, ..) in &workers {
                    for j in 0..copies {
                        let (s, n) = col.total(w.cols.get(c), PAD + slot * copies + j);
                        sum += s;
                        rows += n;
                    }
                }
                (sum, rows)
            };
            let (mut sums, mut counts) = (vec![0i128; groups], vec![0u64; groups]);
            match &groups_of {
                Some(groups_of) => {
                    for (slot, g) in groups_of.iter().enumerate() {
                        if let (Some(s), Some(n)) = (sums.get_mut(*g as usize), counts.get_mut(*g as usize)) {
                            col.add_total(total(slot), s, n);
                        }
                    }
                }
                None => fill(
                    &mut sums,
                    &mut counts,
                    self.threads,
                    MORSEL.get() >> 2,
                    |lo, sums, counts| {
                        for (slot, (s, n)) in (lo..).zip(sums.iter_mut().zip(counts)) {
                            col.add_total(total(slot), s, n);
                        }
                    },
                )?,
            }
            Some(Sums::new(sums, counts))
        });
        sums.collect()
    }

    /// Each worker sorts the rows of a few morsels by ranges of groups, then adds each range's rows
    /// to its words, shared by the workers.
    fn by_ranges(&self, bits: u32, chunk: usize) -> Option<Vec<Sums>> {
        let ids = self.id_words();
        let slots = ids.map_or(self.key.groups(), Packed::places);
        let ranges = slots.div_ceil(1 << bits).max(1);
        let single = Key::single();
        let sorter = Sorter {
            plan: Plan::new(self.sel, if ids.is_some() { &single } else { self.key }),
            ids,
            cols: &self.cols,
            bits,
        };
        let full: Vec<bool> = self.cols.iter().map(|c| c.is_full(0, self.rows)).collect();
        let states: Vec<Mutex<Vec<Vec<Words>>>> = (0..ranges).map(|_| Mutex::new(Vec::new())).collect();
        let next = AtomicUsize::new(0);
        let morsels = self.rows.div_ceil(MORSEL.get());
        let done = pool::map(self.threads.min(morsels), |w| {
            let mut sorted = Sorted::new(self.cols.len(), ranges, chunk);
            loop {
                let first = next.fetch_add(chunk, Ordering::Relaxed);
                if first >= morsels {
                    return true;
                }
                let held = first..first.saturating_add(chunk).min(morsels);
                for (k, m) in held.clone().enumerate() {
                    let start = m.saturating_mul(MORSEL.get());
                    sorter.morsel(
                        start,
                        MORSEL.get().min(self.rows.saturating_sub(start)),
                        k,
                        &mut sorted,
                    );
                }
                // each worker begins with another range, and leaves those held by another for later
                let mut left: Vec<usize> = (0..ranges)
                    .map(|r| (r + w * ranges / self.threads.max(1)) % ranges)
                    .collect();
                let mut wait = false;
                let mut turns = 0u32;
                while !left.is_empty() {
                    let before = left.len();
                    let mut failed = false;
                    left.retain(|r| {
                        let Some(state) = states.get(*r) else {
                            return false;
                        };
                        let guard = match wait {
                            true => state.lock().ok(),
                            false => match state.try_lock() {
                                Ok(g) => Some(g),
                                Err(std::sync::TryLockError::WouldBlock) => return true,
                                Err(std::sync::TryLockError::Poisoned(_)) => None,
                            },
                        };
                        match guard {
                            Some(mut state) => {
                                if state.is_empty() {
                                    let len = (1usize << bits).min(slots.saturating_sub(*r << bits));
                                    let words = |c: &SumCol<'_>| {
                                        c.parts.iter().map(|_| Words::new(len, len)).collect()
                                    };
                                    *state = self.cols.iter().map(words).collect();
                                }
                                self.add_range(&sorted, *r, held.len(), &full, &mut state);
                            }
                            None => failed = true,
                        }
                        false
                    });
                    if failed {
                        return false;
                    }
                    wait = left.len() == before && {
                        // (a range is held for some microseconds, less than being woken takes)
                        turns += 1;
                        std::thread::yield_now();
                        turns > 100
                    };
                }
            }
        })?;
        if done.iter().any(|ok| !ok) {
            return None;
        }
        let states: Vec<Vec<Vec<Words>>> = states
            .into_iter()
            .map(|s| s.into_inner().ok())
            .collect::<Option<_>>()?;
        let sums = self.cols.iter().enumerate().map(|(c, col)| {
            let words: Vec<&Vec<Words>> = states.iter().filter_map(|s| s.get(c)).collect();
            if let Some(sums) = self.as_words(col, &words, ids, bits) {
                return Some(sums);
            }
            if col.narrow(self.rows) {
                let (sums, counts) = self.totals(col, &words, ids, bits)?;
                return Some(Sums(Held::Narrow { sums, counts }));
            }
            let (sums, counts) = self.totals(col, &words, ids, bits)?;
            Some(Sums::new(sums, counts))
        });
        sums.collect()
    }

    /// Each group's sum and count of a column, from the ranges' words. `None`: a worker failed.
    fn totals<S: Total<Of = i128>, N: Total<Of = u64>>(
        &self,
        col: &SumCol<'_>,
        words: &[&Vec<Words>],
        ids: Option<&Packed>,
        bits: u32,
    ) -> Option<(Vec<S>, Vec<N>)> {
        let total = |slot: usize| col.total(words.get(slot >> bits).copied(), slot & ((1 << bits) - 1));
        let groups = self.key.groups();
        let (mut sums, mut counts) = (vec![S::default(); groups], vec![N::default(); groups]);
        let Some(ids) = ids else {
            fill(
                &mut sums,
                &mut counts,
                self.threads,
                1 << bits,
                |lo, sums, counts| {
                    for (slot, (s, n)) in (lo..).zip(sums.iter_mut().zip(counts)) {
                        col.add_total(total(slot), s, n);
                    }
                },
            )?;
            return Some((sums, counts));
        };
        // the data ids' words to their groups: the ids are dealt out by ranges of groups, so
        // that each is read by the task of its group alone
        let per = groups
            .div_ceil(self.threads.saturating_mul(4).max(1))
            .max(1 << 12);
        let lut = ids.lut();
        let of = |id: usize| lut.get(id).map(|code| self.key.of_code(*code));
        if self.threads <= 1 || groups <= per {
            for id in 0..lut.len() {
                let g = of(id).unwrap_or(usize::MAX);
                if let (Some(s), Some(n)) = (sums.get_mut(g), counts.get_mut(g)) {
                    col.add_total(total(id), s, n);
                }
            }
            return Some((sums, counts));
        }
        let dealt = pool::map(lut.len().div_ceil(MORSEL.get()), |i| {
            let mut out: Vec<Vec<(u32, u32)>> = vec![Vec::new(); groups.div_ceil(per)];
            let first = i.saturating_mul(MORSEL.get());
            for id in first..first.saturating_add(MORSEL.get()).min(lut.len()) {
                let g = of(id).unwrap_or(usize::MAX);
                if let Some(o) = out.get_mut(g / per) {
                    o.push(((g % per) as u32, id as u32));
                }
            }
            out
        })?;
        fill(&mut sums, &mut counts, self.threads, per, |lo, sums, counts| {
            for (g, id) in dealt.iter().filter_map(|d| d.get(lo / per)).flatten() {
                let g = *g as usize;
                if let (Some(s), Some(n)) = (sums.get_mut(g), counts.get_mut(g)) {
                    col.add_total(total(*id as usize), s, n);
                }
            }
        })?;
        Some((sums, counts))
    }

    /// A column's sums as the ranges' words themselves, put in the groups' order. `None`: a word had
    /// to be emptied, several words make one group, or a worker failed.
    fn as_words(
        &self,
        col: &SumCol<'_>,
        ranges: &[&Vec<Words>],
        ids: Option<&Packed>,
        bits: u32,
    ) -> Option<Sums> {
        let [part] = &*col.parts else {
            return None;
        };
        let ranges: Vec<&Words> = ranges.iter().filter_map(|r| r.first()).collect();
        if ranges.iter().any(|r| !r.totals.is_empty()) {
            return None;
        }
        let out = zeros(self.key.groups())?;
        let next = AtomicUsize::new(0);
        let placed = pool::map(self.threads.min(ranges.len()), |_| {
            loop {
                let r = next.fetch_add(1, Ordering::Relaxed);
                let Some(range) = ranges.get(r) else {
                    return true;
                };
                let first = r << bits;
                let codes = ids.and_then(|ids| ids.lut().get(first..));
                for (i, w) in range.words.iter().enumerate().filter(|(_, w)| **w != 0) {
                    let g = match codes {
                        Some(codes) => self.key.of_code(codes.get(i).copied().unwrap_or(0)),
                        None => first + i,
                    };
                    match out.get(g) {
                        // (alone in its place, unless several ids make one group)
                        Some(o) if codes.is_none() => o.store(*w, Ordering::Relaxed),
                        Some(o) if o.swap(*w, Ordering::Relaxed) != 0 => return false,
                        _ => {}
                    }
                }
            }
        })?;
        // two words of one group: only one of them is there
        placed.iter().all(|alone| *alone).then_some(Sums(Held::Words {
            words: Arc::new(out),
            bits: part.bits,
            each: col.each,
            times: col.times,
        }))
    }

    /// Adds the sorted rows of range `r` to its words.
    fn add_range(&self, sorted: &Sorted, r: usize, morsels: usize, full: &[bool], state: &mut [Vec<Words>]) {
        for (((col, full), rows), words) in self.cols.iter().zip(full).zip(&sorted.rows).zip(state) {
            for (p, words) in col.parts.iter().zip(words) {
                let ends = sorted.ends.chunks(sorted.ranges).take(morsels);
                for (rows, ends) in rows.chunks(MORSEL.get()).zip(ends) {
                    pool::read(MORSEL.get());
                    let from = r.checked_sub(1).and_then(|r| ends.get(r)).copied().unwrap_or(0) as usize;
                    let to = ends.get(r).copied().unwrap_or(0) as usize;
                    for rows in rows.get(from..to).unwrap_or(&[]).chunks(BLOCK) {
                        pool::read(BLOCK);
                        words.reserve(rows.len(), p);
                        add_sorted(rows, p, *full, &mut words.words);
                    }
                }
            }
        }
    }
}

impl Share {
    /// Ranges of the words `0..slots`, with the morsels of `cols` columns a worker sorts at a time, and
    /// the words of one.
    fn ranges(slots: usize, cols: usize) -> (Share, usize) {
        let mut bits = PARTITION_BITS.get() as u32;
        while slots >> bits > PARTITIONS.get() {
            bits += 1;
        }
        let few = PARTITIONS_EACH.get().saturating_mul(configured_threads());
        while bits > (PARTITION_BITS_LEAST.get() as u32)
            && slots >> bits < few
            && slots >> (bits - 1) <= PARTITIONS_NEAR.get()
        {
            bits -= 1;
        }
        let ranges = slots.div_ceil(1 << bits);
        let morsels = |r: usize| r.saturating_mul(PARTITION_ROWS.get()).div_ceil(MORSEL.get());
        let held = configured_threads().saturating_mul(cols).max(1);
        let most = SORTED_BYTES.get() / (MORSEL.get() * 8) / held;
        let chunk = morsels(ranges).clamp(1, CHUNK_MAX.get()).min(most.max(1));
        (Share::Ranges { bits, chunk }, 1 << bits)
    }
}

/// Fills `sums` and `counts` by pieces of `per` groups, `f(first group, sums, counts)`, on the
/// pool when they are several. `None`: a worker failed.
fn fill<S: Send, N: Send>(
    sums: &mut [S],
    counts: &mut [N],
    threads: usize,
    per: usize,
    f: impl Fn(usize, &mut [S], &mut [N]) + Sync,
) -> Option<()> {
    if threads <= 1 || sums.len() <= per {
        f(0, sums, counts);
        return Some(());
    }
    let pieces: Vec<Mutex<(&mut [S], &mut [N])>> = sums
        .chunks_mut(per)
        .zip(counts.chunks_mut(per))
        .map(Mutex::new)
        .collect();
    let next = AtomicUsize::new(0);
    pool::run(threads.min(pieces.len()), |_| {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(piece) = pieces.get(i) else {
                return;
            };
            if let Ok(mut piece) = piece.lock() {
                let (sums, counts) = &mut *piece;
                f(i.saturating_mul(per), sums, counts);
            }
        }
    })
    .then_some(())
}

/// Adds sorted rows (the word above, the data id below) to a range's words.
fn add_sorted(rows: &[u64], p: &Part, full: bool, words: &mut [u64]) {
    #[inline(never)]
    fn each(rows: &[u64], words: &mut [u64], add: impl Fn(u32) -> u64) {
        for r in rows {
            if let Some(w) = words.get_mut((r >> 32) as usize) {
                *w += add(*r as u32);
            }
        }
    }
    let one = 1u64 << p.bits;
    match &p.adds {
        Adds::Ids { .. } if full => each(rows, words, |id| u64::from(id) + one),
        Adds::Ids { first } => each(rows, words, |id| match id >= *first {
            true => u64::from(id) + one,
            false => 0,
        }),
        Adds::Narrow(t) => each(rows, words, |id| narrow(t, id, one)),
        Adds::Table(t) => each(rows, words, |id| t.get(id as usize).copied().unwrap_or(0)),
    }
}

/// A worker's sorted rows: some morsels, each sorted by range of groups.
struct Sorted {
    /// Per column, each morsel's rows: the word in its range above, the data id below.
    rows: Vec<Vec<u64>>,
    /// Per morsel, the row each range ends before.
    ends: Vec<u32>,
    ranges: usize,
    /// The words of a morsel's rows, those a filter drops left out.
    words: Vec<u32>,
    /// Under a filter, per column, the data ids of the same rows.
    ids: Vec<Vec<u32>>,
    scr: Scratch,
    buf: Vec<u32>,
}

impl Sorted {
    fn new(cols: usize, ranges: usize, chunk: usize) -> Sorted {
        Sorted {
            rows: vec![vec![0; chunk.saturating_mul(MORSEL.get())]; cols],
            ends: vec![0; chunk.saturating_mul(ranges)],
            ranges,
            words: Vec::with_capacity(MORSEL.get()),
            ids: vec![Vec::new(); cols],
            scr: Scratch::default(),
            buf: Vec::new(),
        }
    }
}

/// How the rows are sorted by ranges of groups.
struct Sorter<'p, 'a> {
    /// The selection, and the grouping unless its column's data ids number the words.
    plan: Plan<'p>,
    ids: Option<&'a Packed>,
    cols: &'p [SumCol<'a>],
    bits: u32,
}

impl Sorter<'_, '_> {
    /// Sorts the rows `start..start + len` into place `k` of `out`.
    fn morsel(&self, start: usize, len: usize, k: usize, out: &mut Sorted) {
        let Sorted {
            rows,
            ends,
            ranges,
            words,
            ids,
            scr,
            buf,
        } = out;
        let filtered = self.plan.filtered();
        words.clear();
        ids.iter_mut().for_each(Vec::clear);
        let mut end = start.saturating_add(len);
        if let (false, Some(ids)) = (filtered, self.ids) {
            words.resize(len, 0);
            ids.fill_places(start, words);
            end = start;
        }
        for at in (start..end).step_by(BLOCK) {
            pool::read(BLOCK);
            let n = BLOCK.min(end.saturating_sub(at));
            let mut some = false;
            if filtered {
                scr.ok.resize(n, false);
                let kept = self.plan.block(at, &mut scr.ok, &mut scr.preds);
                if kept == 0 {
                    continue;
                }
                some = kept < n;
            }
            match self.ids {
                Some(ids) => {
                    scr.groups.resize(n, 0);
                    ids.fill_places(at, &mut scr.groups);
                }
                None => {
                    self.plan.groups(at, n, &mut scr.keys, &mut scr.groups);
                }
            }
            if !filtered {
                words.extend_from_slice(&scr.groups);
                continue;
            }
            keep(&scr.groups, some.then_some(&scr.ok), words);
            for (col, ids) in self.cols.iter().zip(ids.iter_mut()) {
                buf.resize(n, 0);
                col.packed.fill_ids(at, buf);
                keep(buf, some.then_some(&scr.ok), ids);
            }
        }
        // where each range begins, then the rows in their places
        let Some(ends) = ends.chunks_mut(*ranges).nth(k) else {
            return;
        };
        ends.fill(0);
        for w in words.iter() {
            if let Some(n) = ends.get_mut((w >> self.bits) as usize) {
                *n += 1;
            }
        }
        let mut at = 0u32;
        for n in ends.iter_mut() {
            at += std::mem::replace(n, at);
        }
        let first: Vec<u32> = ends.to_vec();
        for ((col, ids), rows) in self.cols.iter().zip(ids.iter()).zip(rows.iter_mut()) {
            let Some(rows) = rows.chunks_mut(MORSEL.get()).nth(k) else {
                return;
            };
            ends.copy_from_slice(&first);
            if filtered {
                self.place(words, ids, ends, rows);
                continue;
            }
            for (at, words) in (start..).step_by(BLOCK).zip(words.chunks(BLOCK)) {
                pool::read(BLOCK);
                buf.resize(words.len(), 0);
                col.packed.fill_ids(at, buf);
                self.place(words, buf, ends, rows);
            }
        }
    }

    /// Writes rows at the next place of their range.
    #[inline(never)]
    fn place(&self, words: &[u32], ids: &[u32], next: &mut [u32], rows: &mut [u64]) {
        let low = (1u32 << self.bits) - 1;
        for (w, id) in words.iter().zip(ids) {
            if let Some(n) = next.get_mut((w >> self.bits) as usize) {
                if let Some(r) = rows.get_mut(*n as usize) {
                    *r = (u64::from(w & low) << 32) | u64::from(*id);
                }
                *n += 1;
            }
        }
    }
}

/// Appends the values whose row `ok` keeps (all without it), without a branch per row.
fn keep(from: &[u32], ok: Option<&Vec<bool>>, to: &mut Vec<u32>) {
    let Some(ok) = ok else {
        to.extend_from_slice(from);
        return;
    };
    let mut n = to.len();
    to.resize(n + from.len(), 0);
    for (x, o) in from.iter().zip(ok) {
        if let Some(t) = to.get_mut(n) {
            *t = *x;
        }
        n += usize::from(*o);
    }
    to.truncate(n);
}

/// The scan of a worker that holds every group.
struct Every<'p, 'a> {
    cols: &'p [SumCol<'a>],
    plan: Plan<'p>,
    /// The words are numbered by the data ids of the only grouping column.
    by_id: bool,
    copied: bool,
    /// The word of the rows a filter drops.
    dropped: u32,
    /// Words per part: every copy of the groups', and the dropped rows'.
    len: usize,
    /// The rows a filter leaves of a block of one group are listed and read alone where they are at most this
    /// part of it, a numerator and a denominator; those of several groups, [`LISTED_BY_GROUP`].
    listed: (usize, usize),
    /// The words made room for ([`words_for`]).
    room: usize,
}

impl Every<'_, '_> {
    fn worker(&self) -> Worker {
        let part = |_: &Part| Words::new(PAD + self.len, PAD + self.room + PAD);
        let words = |c: &SumCol<'_>| c.parts.iter().map(part).collect();
        Worker {
            ids: Vec::new(),
            cols: self.cols.iter().map(words).collect(),
            stretch: None,
            before: Vec::new(),
        }
    }

    fn morsel(&self, w: &mut Worker, scr: &mut Scratch, second: &mut Vec<u32>, start: usize, end: usize) {
        let filtered = self.plan.filtered();
        let grouped = !self.plan.keys.is_empty();
        for at in (start..end).step_by(BLOCK) {
            pool::read(BLOCK);
            let len = BLOCK.min(end - at);
            if w.stretch.as_ref().is_some_and(|s| at >= s.end) {
                self.close(w);
            }
            // (a block in runs of allowed ids is not filtered)
            let mut kept = len;
            if filtered {
                scr.ok.resize(len, false);
                kept = self.plan.block(at, &mut scr.ok, &mut scr.preds);
                if kept == 0 {
                    continue;
                }
            }
            let part = kept < len;
            let at_most = |(n, of): (usize, usize)| part && kept.saturating_mul(of) <= len.saturating_mul(n);
            // the rows of one group, or of a few in turn (the days of sales sorted by date), are added a vector at
            // a time, those dropped masked: where the filter leaves enough of them
            let in_runs = grouped && part && self.runs(at, len, &mut scr.runs);
            let lone = !grouped || in_runs && scr.runs.len() == 1;
            let few = match lone || in_runs && !at_most(self.listed) {
                true => lone && at_most(self.listed),
                false => at_most(LISTED_BY_GROUP),
            };
            if few {
                list_rows(&scr.ok, kept, &mut scr.rows);
            }
            let of_runs = in_runs && (lone || !few);
            let rows = if few && !grouped {
                Rows::One(0)
            } else if of_runs {
                match scr.runs.as_slice() {
                    [(_, _, g)] => Rows::One(*g as usize),
                    runs => Rows::Runs(runs),
                }
            } else if few {
                // few rows left: their words and values are read alone
                self.plan
                    .groups_at(at, len, &scr.rows, &mut scr.values, &mut scr.groups);
                Rows::Written(Written(&scr.groups))
            } else if !grouped {
                Rows::One(0)
            } else if self.plan.group_runs(at, len, &mut scr.runs) {
                match scr.runs.as_slice() {
                    [(_, _, g)] => Rows::One(*g as usize),
                    runs => Rows::Runs(runs),
                }
            } else {
                // several columns are added by words looked up once and written
                let alone = !part && self.cols.len() == 1;
                let varies = |k: &Packed| k.run_until(at).is_none_or(|(_, e)| e < at + len);
                match self.plan.keys.as_slice() {
                    [(Read::Ids(k), table, _)] if !part && self.by_id => {
                        scr.groups.resize(len, 0);
                        k.fill_places(at, &mut scr.groups);
                        Rows::Written(Written(&scr.groups))
                    }
                    [(Read::Ids(k), table, last)] if alone => {
                        scr.groups.resize(len, 0);
                        k.fill_places(at, &mut scr.groups);
                        Rows::Looked(Tested(&scr.groups, table, *last))
                    }
                    [(Read::Ids(a), ta, la), (Read::Ids(b), tb, lb)] if alone && varies(a) && varies(b) => {
                        scr.groups.resize(len, 0);
                        a.fill_places(at, &mut scr.groups);
                        second.resize(len, 0);
                        b.fill_places(at, second);
                        Rows::LookedTwo([Tested(&scr.groups, ta, *la), Tested(second, tb, *lb)])
                    }
                    _ => match self.plan.groups(at, len, &mut scr.keys, &mut scr.groups) {
                        true => Rows::One(scr.groups.first().copied().unwrap_or(0) as usize),
                        false => {
                            if part {
                                drop_groups(&mut scr.groups, &scr.ok, self.dropped);
                            }
                            Rows::Written(Written(&scr.groups))
                        }
                    },
                }
            };
            let each = !matches!(rows, Rows::One(_) | Rows::Runs(_));
            let block = Block {
                at,
                len,
                rows,
                ok: (part && !each && !few).then_some(scr.ok.as_slice()),
                few: few.then_some(scr.rows.as_slice()),
                copied: self.copied,
                padded: self.plan.padded,
            };
            if each && !few && w.stretch.is_none() {
                self.open(w, at, end);
            }
            self.add(w, &block);
        }
        if w.stretch.is_some() {
            self.close(w);
        }
    }

    /// The runs of the rows of a block that are of one group each, into `out`; `false`: they are not in runs, or
    /// in many.
    fn runs(&self, at: usize, len: usize, out: &mut Vec<(u32, u32, u32)>) -> bool {
        if let [_] = self.plan.keys.as_slice() {
            return self.plan.group_runs(at, len, out) && out.len() <= FEW_RUNS.get();
        }
        let Some(group) = self.plan.one_group(at, at + len) else {
            return false;
        };
        out.clear();
        out.push((0, u32::try_from(len).unwrap_or(u32::MAX), group));
        true
    }

    /// Adds a block's rows to every column's words.
    fn add(&self, w: &mut Worker, b: &Block<'_>) {
        let end = b.at + b.len;
        for (c, (col, parts)) in self.cols.iter().zip(&mut w.cols).enumerate() {
            let mut counted = false;
            if let Some(s) = &w.stretch {
                if s.held.iter().any(|(h, _)| *h == c) {
                    continue;
                }
                counted = s.counter == c;
            }
            if !counted {
                for (p, words) in col.parts.iter().zip(parts.iter_mut()) {
                    words.reserve(b.len, p);
                }
            }
            let run = col.packed.run_until(b.at).filter(|(_, e)| *e >= end);
            if run.is_none() {
                match b.few {
                    Some(rows) => col.packed.gather_ids(b.at, b.len, rows, &mut w.ids),
                    None => {
                        w.ids.resize(b.len, 0);
                        col.packed.fill_ids(b.at, &mut w.ids);
                    }
                }
            }
            let full = run.is_none() && col.is_full(b.at, end);
            for (p, words) in col.parts.iter().zip(parts) {
                let Some(words) = words.words.get_mut(PAD..PAD + self.room) else {
                    continue;
                };
                match run {
                    Some((id, _)) => match p.add(id) {
                        0 => {}
                        word => b.add_same(word, words),
                    },
                    None => b.add_ids(p, &w.ids, full, words),
                }
            }
        }
    }

    /// Begins a [`Stretch`] at `at` when columns lie in runs for long enough: an addition per row
    /// and column costs more than reading every word before and after.
    fn open(&self, w: &mut Worker, at: usize, morsel_end: usize) {
        let next = (at + BLOCK).min(morsel_end);
        let mut end = morsel_end;
        let mut held: Vec<(usize, u32)> = Vec::new();
        for (c, col) in self.cols.iter().enumerate() {
            if let Some((id, run_end)) = col.packed.run_until(at)
                && run_end >= next
                && col.parts.first().is_some_and(|p| p.add(id) != 0)
            {
                end = end.min(run_end);
                held.push((c, id));
            }
        }
        if held.is_empty() || held.len() == self.cols.len() {
            return;
        }
        let is_held = |c: usize| held.iter().any(|(h, _)| *h == c);
        // whole blocks, and no more rows than a word takes
        let most = |c: usize| {
            self.cols
                .get(c)
                .into_iter()
                .flat_map(|c| c.parts.iter())
                .map(|p| p.most)
        };
        let blocks = |rows: usize| at + rows / BLOCK * BLOCK;
        if end < morsel_end {
            end = blocks(end - at);
        }
        let most = (0..self.cols.len()).flat_map(most).min().unwrap_or(0);
        if (end - at) as u64 > most {
            end = blocks(usize::try_from(most).unwrap_or(usize::MAX));
        }
        let counter = self
            .cols
            .iter()
            .enumerate()
            .find(|(c, col)| !is_held(*c) && col.is_full(at, end))
            .map(|(c, _)| c);
        let Some(counter) = counter else {
            return;
        };
        if !worth_a_stretch(self.len, end - at, held.len()) {
            return;
        }
        for (c, (col, parts)) in self.cols.iter().zip(&mut w.cols).enumerate() {
            if c == counter || is_held(c) {
                for (p, words) in col.parts.iter().zip(parts) {
                    words.reserve(end - at, p);
                }
            }
        }
        w.before.clear();
        if let Some(words) = w.cols.get_mut(counter).and_then(|p| p.first_mut()) {
            w.before.extend_from_slice(words.held());
        }
        w.stretch = Some(Stretch { end, counter, held });
    }

    /// Ends the stretch: each of its columns' value times the rows counted since it began.
    fn close(&self, w: &mut Worker) {
        let Some(s) = w.stretch.take() else {
            return;
        };
        let bits = self
            .cols
            .get(s.counter)
            .and_then(|c| c.parts.first())
            .map_or(0, |p| p.bits);
        let Some(counter) = w.cols.get_mut(s.counter).and_then(|p| p.first_mut()) else {
            return;
        };
        let now = std::mem::take(&mut counter.words);
        for (c, id) in &s.held {
            let (Some(col), Some(parts)) = (self.cols.get(*c), w.cols.get_mut(*c)) else {
                continue;
            };
            for (p, words) in col.parts.iter().zip(parts) {
                let word = p.add(*id);
                // (`before` is as long as the words held)
                for (w, (now, before)) in words.words.iter_mut().zip(now.iter().zip(&w.before)) {
                    *w += word * ((now >> bits) - (before >> bits));
                }
            }
        }
        if let Some(counter) = w.cols.get_mut(s.counter).and_then(|p| p.first_mut()) {
            counter.words = now;
        }
    }
}
