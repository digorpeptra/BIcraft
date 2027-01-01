//! L0: the kernels of bicraft's storage engine (`docs/dev/engine.md`, "The column store").
//!
//! The DAX evaluator (`bicraft-engine`, the formula engine) turns the "scan, filter, group,
//! aggregate" parts of a query into storage requests, and these kernels run them over the
//! dictionary codes of the decoded VertiPaq columns, without going back to the values:
//!
//! - a [`Selection`] is a conjunction of code predicates (`allowed[code[row]]`, one bitmap per
//!   column over its dictionary) and row masks;
//! - a [`Key`] maps each selected row to a dense group number from the codes of the grouping
//!   columns, through a code lookup table when the column is on a dimension reached by
//!   many-to-one relationships (fact foreign-key code → dimension column code);
//! - a [`Sink`] accumulates one group's state per selected row (counts, exact integer sums,
//!   compensated double sums, min / max ranks, distinct-code bitmaps, code histograms).
//!
//! Execution is morsel-driven (Leis et al., SIGMOD 2014): the rows are cut into morsels that the
//! worker threads take from a shared counter, each worker filters a block of rows at a time into a
//! selection vector (vectorized, Kersten et al., VLDB 2018), then feeds its own sink; the sinks are
//! merged at the end. The workers belong to a persistent pool ([`pool`]); small scans stay on the
//! calling thread.
//!
//! Columns are read either as one code per row in memory or compressed ([`Packed`]: the
//! VertiPaq segments, unpacked a block at a time into the worker's buffers, RLE runs counted per
//! run where an operation allows it).
//!
//! Everything is safe Rust with bounded allocations; a worker that panics makes the scan return
//! `None` instead of propagating the panic.
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::indexing_slicing
)]

use bicraft_env::seams::{Seam, is_drawn};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::pool::Once as _;

mod between;
mod blocks_of;
mod combined;
pub mod count;
mod counts;
mod distinct;
mod ends;
mod every;
pub mod exact;
mod firstmet;
mod firsts;
mod grouped;
mod idset;
mod idtable;
mod keep;
pub mod lazy;
mod members;
pub mod membersets;
mod moments;
mod onepass;
mod ordered;
mod packed;
pub mod placed;
pub mod pool;
mod reals;
mod routed;
mod sums;
mod tells;
mod tuples;
mod wide;

pub use between::{Beside, Even, Summed, rows_between, sums_between};
pub use blocks_of::{RowBlock, row_blocks};
pub use combined::Combined;
pub use counts::{ValueCounts, value_counts};
pub use distinct::{distinct_bits, distinct_bits_bytes, distinct_lists, distinct_own, distinct_own_bytes};
pub use ends::{Compared, END_BYTES, Ends, id_ends, rank_ends};
pub use every::{Ahead, Every, Group, Groups, Made, Together, every, every_bytes};
pub use exact::{CellSums, Grid, RealSum};
pub use firstmet::{Extents, FirstMet, Numbering, extents, first_met, follow, may_follow};
pub use firsts::{Asked, Firsts, Sum, firsts, firsts_bytes, told_apart};
pub use grouped::{GroupedValues, grouped_values, nth};
pub use idset::IdSet;
pub use idtable::IdTable;
pub use keep::{ByValue, Found, RowSet, rows_of_groups};
pub use members::{Alone, MemberValues, Members, NONE as NO_MEMBER_VALUE};
pub use moments::{CellSquares, MOMENTS_BYTES, Moments, moments_bytes, real_moments, variance_of, variances};
pub use onepass::{Added, Cell, Fill, Kept, OnePass, Part, Total};
pub use ordered::{FloatTotals, float_sums, float_sums_bytes};
pub use packed::{Col, Ids, Packed, Run, SegData, SegStats, Segment, ZONE_ROWS};
pub use reals::{REAL_BYTES, RealRange, RealValues, real_sums};
pub use routed::{scan_routed, scan_routed_bytes};
pub use sums::{IdValues, SumScan, Sums, ValueTable};
pub use tells::told;
pub use tuples::{combination_bits, combination_counts, combination_counts_bytes, combinations_fit};
pub use wide::wide;
use wide::wide_or;

/// Rows filtered at a time into a selection vector.
const BLOCK: usize = 2048;
/// Rows a worker takes at a time, and those of a zone of a compressed column.
const MORSEL_ROWS: usize = 1 << 16;
/// [`MORSEL_ROWS`], which the tests draw: never more, a row of a morsel is numbered in 16 bits.
const MORSEL: Seam =
    Seam::new("scan::MORSEL", MORSEL_ROWS).among(&[2048, 4096, 6144, 10_240, 32_768, 65_536]);
/// Fewest rows that make waking one more worker of the pool worth it: one morsel. A machine
/// whose wake-ups are slow gives each worker more ([`rows_per_thread`]). It was 512 Ki rows when
/// each scan started its own threads (~1.5 ms for 20 on Windows).
const ROWS_PER_THREAD: usize = 1 << 16;
/// Most rows per worker however slow the wake-ups.
const ROWS_PER_THREAD_MAX: usize = 1 << 19;
/// Below this many rows a scan stays on one thread (`BICRAFT_SCAN_PARALLEL_MIN_ROWS`): two
/// morsels, the least that two workers can share.
const PARALLEL_MIN_ROWS: usize = 1 << 17;
/// The two, where the tests draw them: a machine measures nothing then.
const ROWS_EACH: Seam = Seam::new("scan::ROWS_PER_THREAD", ROWS_PER_THREAD);
const LEAST_ROWS: Seam = Seam::new("scan::PARALLEL_MIN_ROWS", PARALLEL_MIN_ROWS);

/// A positive number from the environment variable `key`.
fn env_rows(key: &str) -> Option<usize> {
    bicraft_env::var(key)
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|n| *n >= 1)
}

/// Rows per extra worker (`BICRAFT_SCAN_ROWS_PER_THREAD` overrides it, for tuning): at least as
/// many rows as the pool's wake-up round trip lasts in nanoseconds (the cheapest scans read about
/// a row per nanosecond on one thread), as a power of two between one morsel and 512 Ki rows.
/// Measured once, the first time a scan is big enough to ask: a few µs on Windows (one morsel),
/// ~120 µs in a WSL 2 VM (128 Ki rows).
fn rows_per_thread() -> usize {
    if is_drawn() {
        return ROWS_EACH.get();
    }
    static T: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    rows_measured(&T)
}

/// [`rows_per_thread`], measured in `t`; one morsel for a loop started by a task of another, as long as nothing is
/// measured: the pool's workers would wait for the measure, and the measure for them.
fn rows_measured(t: &std::sync::OnceLock<usize>) -> usize {
    if t.get().is_none() && pool::is_inside() {
        return ROWS_PER_THREAD;
    }
    *t.once(|| {
        env_rows("BICRAFT_SCAN_ROWS_PER_THREAD").unwrap_or_else(|| {
            let rt = usize::try_from(pool::wake_round_trip_ns()).unwrap_or(usize::MAX);
            rt.checked_next_power_of_two()
                .unwrap_or(ROWS_PER_THREAD_MAX)
                .clamp(ROWS_PER_THREAD, ROWS_PER_THREAD_MAX)
        })
    })
}

/// Whether a scan of `rows` rows is too small to run in parallel (no pool needed to tell).
fn too_small(rows: usize) -> bool {
    if is_drawn() {
        return rows < LEAST_ROWS.get();
    }
    static T: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    rows < *T.once(|| env_rows("BICRAFT_SCAN_PARALLEL_MIN_ROWS").unwrap_or(PARALLEL_MIN_ROWS))
}

/// Rows per worker of the cheapest loops (`mask`, `rows`: one predicate lookup per row, ~2 G rows
/// per second on one thread), where waking a worker is worth fewer rows' work.
const CHEAP_ROWS_PER_THREAD: Seam = Seam::new("scan::CHEAP_ROWS_PER_THREAD", 1 << 18);

/// The pieces `threads` workers take by turns: a few each, whose rows seldom cost the same.
fn pieces(threads: usize) -> usize {
    if threads <= 1 {
        1
    } else {
        threads.saturating_mul(4)
    }
}

/// Workers for one of the cheapest loops over `rows` rows, at most `threads`.
fn cheap_threads(rows: usize, threads: usize) -> usize {
    if too_small(rows) {
        return 1;
    }
    let per = CHEAP_ROWS_PER_THREAD.get().max(rows_per_thread());
    threads.min(rows / per).max(1)
}

/// Most bytes of sink state all the workers of one scan may hold together.
const SINK_BUDGET: Seam = Seam::new("scan::SINK_BUDGET", 1 << 30).of(1 << 10);
/// Bytes of a worker's sink that take as long to clear and merge as a row to read.
const SINK_BYTES_PER_ROW: Seam = Seam::new("scan::SINK_BYTES_PER_ROW", 8);
/// Most groups of a [`Key`].
pub const MAX_GROUPS: usize = 1 << 26;

/// Rows of a column whose code is allowed (`allowed[code]`; codes past the end are not).
#[derive(Debug, Clone, Copy)]
pub struct Pred<'a> {
    pub codes: Col<'a>,
    pub allowed: &'a [bool],
}

/// Rows of a column whose data ids follow its numbers (a value-encoded one, or [`ByValue`]): those whose id lies between
/// two, both kept, and those without a number. A limit on the numbers of a column of many is judged so, a comparison a
/// row, no table of its values made.
#[derive(Debug, Clone, Copy)]
pub struct Span<'a> {
    pub ids: &'a Packed,
    /// The least and the greatest id kept; none is where the first is past the last.
    pub ends: (u32, u32),
    /// The ids below this one, which hold no number, are kept too.
    pub below: u32,
}

/// The rows a scan visits: `0..rows`, kept by every predicate and every mask.
#[derive(Debug, Clone, Default)]
pub struct Selection<'a> {
    pub rows: usize,
    pub preds: Vec<Pred<'a>>,
    pub spans: Vec<Span<'a>>,
    pub masks: Vec<&'a [bool]>,
    /// Nothing is selected (a predicate that allows no code at all).
    pub none: bool,
    /// The rows the predicates and masks keep, when they are known: read in their place.
    pub kept: Option<&'a RowSet>,
    /// Where the scan notes them otherwise.
    pub found: Option<&'a Found>,
}

/// How a scan reads one column: its codes, or the places of a compressed column's data ids, with the
/// operation's per-code table composed with the column's id → code table once per scan.
#[derive(Clone, Copy)]
enum Read<'a> {
    Codes(&'a [u32]),
    Ids(&'a Packed),
}

impl Read<'_> {
    #[inline]
    fn block<'b>(&'b self, start: usize, len: usize, buf: &'b mut Vec<u32>) -> &'b [u32] {
        match self {
            Read::Codes(c) => match c.get(start..start.saturating_add(len)) {
                Some(s) => {
                    count::block(*c, start, len);
                    s
                }
                None => {
                    buf.clear();
                    buf.extend((start..start.saturating_add(len)).map(|r| c.get(r).copied().unwrap_or(0)));
                    buf
                }
            },
            Read::Ids(p) => {
                buf.resize(len, 0);
                p.fill_places(start, buf);
                buf
            }
        }
    }

    /// [`Read::block`] of the rows `start + r` for each `r` of `rows` (ascending, below `len`).
    #[inline]
    fn gather(&self, start: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        match self {
            Read::Codes(c) => {
                count::block(*c, start, rows.len());
                out.clear();
                out.extend(
                    rows.iter()
                        .map(|r| c.get(start.saturating_add(*r as usize)).copied().unwrap_or(0)),
                );
            }
            Read::Ids(p) => p.gather_places(start, len, rows, out),
        }
    }

    #[inline]
    fn get(&self, row: usize) -> u32 {
        match self {
            Read::Codes(c) => {
                count::value();
                c.get(row).copied().unwrap_or(0)
            }
            Read::Ids(p) => p.get_place(row),
        }
    }
}

/// One grouping column of a [`Plan`]: (column, code or id → group code, codes, stride).
/// (column, its code or id → the part's group number already multiplied by its stride, the
/// number for codes past the table).
type PlanKey<'a> = (Read<'a>, std::borrow::Cow<'a, [u32]>, u32);

/// One predicate of a [`Plan`].
struct PlanPred<'a> {
    col: Read<'a>,
    /// Allowed codes, or ids of a compressed column; none where `range` and `below` say it alone ([`Span`]).
    table: std::borrow::Cow<'a, [bool]>,
    /// How many codes or ids there are.
    len: usize,
    /// The first and the last allowed code or id when every one between them is allowed: a
    /// comparison per row, no lookup.
    range: Option<(u32, u32)>,
    /// The ids of a [`Span`] below this one are allowed beside its range.
    below: u32,
    /// The table as bits ([`in_bits`]), when it is read.
    bits: Vec<u32>,
    /// The range is a small part of the ids: the few rows to keep are looked for in the packed words
    /// first ([`Packed::few_within`]).
    rare: bool,
    /// The ids allowed, two or some more, far from one another in a large column: each is looked for so.
    few: Vec<u32>,
    /// How many codes or ids the table allows.
    count: usize,
    /// Segments of a compressed column where no row can be allowed: their statistics' id range
    /// holds no allowed id.
    dead: Vec<bool>,
    /// Per segment that is not dead, its zones ([`Packed::zones`]) where no row can be allowed.
    dead_zones: Vec<Vec<bool>>,
    /// The grouping drops its rows itself ([`Plan::fold_pred`]): only what needs no unpacking is
    /// judged here (dead segments and zones, runs).
    folded: bool,
}

/// A filter that allows fewer than one id in twice this many of the grouping's own column is not left to
/// the grouping ([`Plan::fold_pred`]): the rows it keeps are listed and read alone.
const FEW: Seam = Seam::new("scan::FEW", 4);

/// A block where a filter drops fewer than one row in this many has its rows tested one by one: the
/// processor foresees most tests, which then cost less than listing the rows kept. Listing them
/// took 1/2 of the tests' time where half of the rows are kept, and as long where 9 in 10 are.
const MOST: Seam = Seam::new("scan::MOST", 10);

/// How many entries of `ok` hold (the rows of a block it keeps, the codes it allows).
fn kept_rows(ok: &[bool]) -> usize {
    // (sums of bytes, a vector at a time: at most 128 to a sum)
    wide(
        #[inline(always)]
        || {
            ok.chunks(128)
                .map(|c| usize::from(c.iter().fold(0u8, |n, x| n.wrapping_add(u8::from(*x)))))
                .sum()
        },
    )
}

/// At most 64 booleans as the bits of a word, the first the lowest.
pub fn word_of(ok: &[bool]) -> u64 {
    let (eights, rest) = ok.as_chunks::<8>();
    let mut bits = 0u64;
    for (i, e) in eights.iter().enumerate() {
        // (the product brings the low bit of each of the eight bytes to the top one)
        let [a, b, c, d, e, f, g, h] = *e;
        let e = [
            a as u8, b as u8, c as u8, d as u8, e as u8, f as u8, g as u8, h as u8,
        ];
        let byte = u64::from_le_bytes(e).wrapping_mul(0x0102_0408_1020_4080) >> 56;
        bits |= byte << (8 * i);
    }
    for (i, x) in (8 * eights.len()..).zip(rest) {
        bits |= u64::from(*x) << i;
    }
    bits
}

/// The places of the bits of each byte, a byte for each, those that are set first.
const PLACES: [u64; 256] = {
    let mut all = [0u64; 256];
    let mut left = all.as_mut_slice();
    let mut byte = 0u64;
    while let Some((places, next)) = left.split_first_mut() {
        let (mut bit, mut at) = (0u64, 0u32);
        while bit < 8 {
            if (byte >> bit) & 1 != 0 {
                *places |= bit << at;
                at += 8;
            }
            bit += 1;
        }
        byte += 1;
        left = next;
    }
    all
};

/// The `kept` rows of a block (at most [`BLOCK`] rows) that `ok` keeps, listed in `rows`.
fn list_rows(ok: &[bool], kept: usize, rows: &mut Vec<u32>) {
    rows.clear();
    let mut words = [0u64; BLOCK / 64];
    wide::words_of(ok, &mut words);
    let words = (0u32..).step_by(64).zip(words);
    if kept.saturating_mul(SPARSE.get()) <= ok.len() {
        // bit by bit: one test in 64 rows the processor cannot foresee
        for (first, mut bits) in words {
            while bits != 0 {
                rows.push(first + bits.trailing_zeros());
                bits &= bits - 1;
            }
        }
        return;
    }
    // eight rows at a time, as many written whatever is kept: no test that depends on the rows
    rows.resize(kept.saturating_add(8), 0);
    wide(
        #[inline(always)]
        || list_words(words, rows),
    );
    rows.truncate(kept);
}

#[inline(always)]
fn list_words(words: impl Iterator<Item = (u32, u64)>, rows: &mut [u32]) {
    let mut n = 0usize;
    for (first, bits) in words {
        for (first, byte) in (first..).step_by(8).zip(bits.to_le_bytes()) {
            if let Some(to) = rows.get_mut(n..).and_then(<[u32]>::first_chunk_mut::<8>) {
                let places = PLACES.get(usize::from(byte)).copied().unwrap_or(0);
                // (a loop: `map` of an array is a call here, a value at a time)
                for (to, p) in to.iter_mut().zip(places.to_le_bytes()) {
                    *to = first + u32::from(p);
                }
            }
            n += byte.count_ones() as usize;
        }
    }
}

/// A block with at most one row in this many kept has them listed bit by bit.
const SPARSE: Seam = Seam::new("scan::SPARSE", 16);

/// Drops from `ok` the rows whose code or id `table` does not allow; `bits`: the table as [`in_bits`]
/// gives it.
fn test_each(ok: &mut [bool], codes: &[u32], table: &[bool], bits: &[u32]) {
    match bits.len() {
        // the whole table in a register
        2 => {
            let bits = word_of(table.get(..64).unwrap_or(table));
            wide(
                #[inline(always)]
                || {
                    for (o, c) in ok.iter_mut().zip(codes) {
                        *o &= (*c < 64) & ((bits >> (c % 64)) & 1 != 0);
                    }
                },
            );
        }
        32 => test_bits::<32>(ok, codes, table, bits),
        128 => test_bits::<128>(ok, codes, table, bits),
        2048 => test_bits::<2048>(ok, codes, table, bits),
        FAR_BITS => test_bits::<FAR_BITS>(ok, codes, table, bits),
        FARTHER_BITS => test_bits::<FARTHER_BITS>(ok, codes, table, bits),
        _ => test_table(ok, codes, table),
    }
}

/// Entries from which a table of booleans is past the caches near the processor, and its bits are read sooner on vectors of 256
/// bits too: a third of the time at two millions, where they took as long, or longer, below a few hundred thousand.
const FAR_TABLE: usize = 1 << 19;

/// [`test_each`] through a table of `N` words of 32 bits where the processor reads sixteen of them at
/// once, or where the table itself is far.
fn test_bits<const N: usize>(ok: &mut [bool], codes: &[u32], table: &[bool], bits: &[u32]) {
    let Some(words) = bits.first_chunk::<N>() else {
        return test_table(ok, codes, table);
    };
    wide_or(
        #[inline(always)]
        |vectors| match vectors {
            512 => test_words(ok, codes, words),
            256 if N >= FAR_BITS && table.len() >= FAR_TABLE => test_words(ok, codes, words),
            _ => test_table(ok, codes, table),
        },
    );
}

/// (A function of its own, as what [`wide`] runs is when it writes: the compiler then knows that what it
/// writes is not what it reads.)
#[inline(always)]
fn test_words<const N: usize>(ok: &mut [bool], codes: &[u32], words: &[u32; N]) {
    for (o, c) in ok.iter_mut().zip(codes) {
        let at = (*c >> 5) as usize;
        let word = words.get(at % N).copied().unwrap_or(0);
        *o &= (at < N) & ((word >> (c % 32)) & 1 != 0);
    }
}

#[inline(always)]
fn test_table(ok: &mut [bool], codes: &[u32], table: &[bool]) {
    for (o, c) in ok.iter_mut().zip(codes) {
        *o &= table.get(*c as usize).copied().unwrap_or(false);
    }
}

/// A table of allowed codes or ids as bits, in as many words as [`test_each`] has a loop for (none: it
/// reads the table itself).
fn in_bits(table: &Allowed, len: usize) -> Vec<u32> {
    let words = [2usize, 32, 128, 2048, FAR_BITS, FARTHER_BITS]
        .into_iter()
        .find(|n| len <= n * 32);
    let Some(n) = words else {
        return Vec::new();
    };
    let mut bits = Vec::with_capacity(n);
    for w in &table.words {
        bits.extend([*w as u32, (*w >> 32) as u32]);
    }
    bits.resize(n, 0);
    bits
}

/// Words of the tables of bits of columns of up to two million values, and eight: eight times smaller than
/// the tables they stand for, which no longer fit the caches near the processor.
const FAR_BITS: usize = 1 << 16;
const FARTHER_BITS: usize = 1 << 18;

/// A table of allowed codes or ids as bits, and the allowed ones before each word (a prefix sum):
/// tells in constant time whether a range of them holds one.
struct Allowed {
    words: Vec<u64>,
    before: Vec<u64>,
}

/// Slots added up in the time a word of [`Allowed`] is made.
const WORD_COST: usize = 4;

impl Allowed {
    fn new(t: &[bool]) -> Allowed {
        // (by several threads for a column of millions of values)
        let mut words = vec![0u64; t.len().div_ceil(64)];
        let fill = |from: usize, out: &mut [u64]| {
            let of = t.get(from.saturating_mul(64)..).unwrap_or(&[]);
            for (o, t) in out.iter_mut().zip(of.chunks(64)) {
                *o = word_of(t);
            }
        };
        // (a failed worker: all of them again on this thread)
        if pool::parts(&mut words, WORD_COST, fill).is_none() {
            fill(0, &mut words);
        }
        Allowed::of_words(words)
    }

    /// The table of `len` ids that allows the few `ids`, and what [`Allowed::new`] makes of it.
    fn of_few(ids: &[u32], len: usize) -> (Vec<bool>, Allowed) {
        let mut table = vec![false; len];
        let mut words = vec![0u64; len.div_ceil(64)];
        for id in ids {
            let at = *id as usize;
            if let (Some(t), Some(w)) = (table.get_mut(at), words.get_mut(at / 64)) {
                *t = true;
                *w |= 1 << (at % 64);
            }
        }
        (table, Allowed::of_words(words))
    }

    fn of_words(words: Vec<u64>) -> Allowed {
        let mut before = Vec::with_capacity(words.len().saturating_add(1));
        let mut n = 0u64;
        before.push(0);
        for w in &words {
            n = n.saturating_add(u64::from(w.count_ones()));
            before.push(n);
        }
        Allowed { words, before }
    }

    fn count(&self) -> u64 {
        self.before.last().copied().unwrap_or(0)
    }

    fn has(&self, x: u32) -> bool {
        self.words
            .get(x as usize / 64)
            .is_some_and(|w| (w >> (x % 64)) & 1 != 0)
    }

    /// The first and the last allowed when every one between them is (`None`: gaps, or none is).
    fn range(&self) -> Option<(u32, u32)> {
        let first = self.words.iter().position(|w| *w != 0)?;
        let last = self.words.iter().rposition(|w| *w != 0)?;
        let lo = first * 64 + self.words.get(first)?.trailing_zeros() as usize;
        let hi = last * 64 + 63 - self.words.get(last)?.leading_zeros() as usize;
        (self.count() == (hi - lo + 1) as u64).then_some(())?;
        Some((u32::try_from(lo).ok()?, u32::try_from(hi).ok()?))
    }

    /// Allowed ids below `x`.
    fn below(&self, x: usize) -> u64 {
        let (w, b) = (x / 64, x % 64);
        match self.words.get(w) {
            Some(word) => {
                let low = word & ((1u64 << b) - 1);
                self.before.get(w).copied().unwrap_or(0) + u64::from(low.count_ones())
            }
            None => self.before.last().copied().unwrap_or(0),
        }
    }

    /// Whether an id of `lo..=hi` is allowed.
    fn any(&self, lo: u32, hi: u32) -> bool {
        lo <= hi && self.below((hi as usize).saturating_add(1)) > self.below(lo as usize)
    }
}

/// `f` of the code of each place of a data id of `column` ([`IdTable`]).
fn by_id<T: Copy + Default + Send>(column: &Packed, f: impl Fn(u32) -> T + Sync) -> Vec<T> {
    column.number();
    pool::filled(column.places(), |from, out| {
        for (o, place) in out.iter_mut().zip(from..) {
            *o = f(column.code_at(u32::try_from(place).unwrap_or(u32::MAX)));
        }
    })
}

/// The places of the data ids of `column` whose code is allowed. The codes are tested as a range or as bits, not
/// in the table of `codes`: a column of millions of values has as many entries, met in no order.
fn allowed_ids(column: &Packed, codes: &[bool]) -> Vec<bool> {
    // (ids in the order of the codes: the same table, some places further)
    if let Some(first) = column.in_order()
        && let Some((blank, codes)) = codes.split_first()
    {
        column.number();
        let mut table = vec![*blank; column.places()];
        let after = table.get_mut(first..).unwrap_or(&mut []);
        let (told, others) = after.split_at_mut(codes.len().min(after.len()));
        told.copy_from_slice(codes.get(..told.len()).unwrap_or(&[]));
        // (codes past the table are not allowed)
        others.fill(false);
        return table;
    }
    let codes = Allowed::new(codes);
    match codes.range() {
        Some((lo, hi)) => by_id(column, |c| c.wrapping_sub(lo) <= hi - lo),
        None => by_id(column, |c| codes.has(c)),
    }
}

/// Fewest values of a column for a few of them to be looked for one by one: the tables of a smaller one are
/// made as fast.
const MANY_CODES: Seam = Seam::new("scan::MANY_CODES", if cfg!(test) { 24 } else { 1 << 16 });
/// Most codes looked for so.
const FEW_CODES: Seam = Seam::new("scan::FEW_CODES", 16);
/// Most ids looked for in the packed words one after the other: past them, a block is unpacked once as fast.
const FEW_LOOKED_FOR: Seam = Seam::new("scan::FEW_LOOKED_FOR", 4);

/// The places of the data ids of `column` whose code is allowed, ascending, when they are a few of many: found
/// without a table of every id. `None`: they are not, or the blank is one, which several ids may stand for.
fn few_ids(column: &Packed, codes: &[bool]) -> Option<Vec<u32>> {
    if codes.len() < MANY_CODES.get() || codes.first() == Some(&true) {
        return None;
    }
    let few = positions(codes, |ok| *ok)?;
    let (Some(lo), Some(hi)) = (few.first().copied(), few.last().copied()) else {
        return Some(Vec::new());
    };
    column.number();
    if let Some(first) = column.in_order() {
        // (codes past the ids: none)
        let place = |c: u32| u32::try_from(first).ok()?.checked_add(c.checked_sub(1)?);
        let places: Option<Vec<u32>> = few.into_iter().map(place).collect();
        let held = |p: &u32| (*p as usize) < column.places();
        return Some(places?.into_iter().filter(held).collect());
    }
    let rising: Option<Vec<Option<u32>>> = few.iter().map(|c| column.place_among_rising(*c)).collect();
    if let Some(places) = rising {
        return Some(places.into_iter().flatten().collect());
    }
    let span = hi - lo;
    positions(column.lut(), |c| {
        c.wrapping_sub(lo) <= span && few.binary_search(c).is_ok()
    })
}

/// Where `is` holds in `all`, ascending, when at most [`FEW_CODES`] times.
fn positions<T: Sync>(all: &[T], is: impl Fn(&T) -> bool + Sync) -> Option<Vec<u32>> {
    const PIECE: Seam = Seam::new("scan::PIECE", 1 << 18);
    let piece = |i: usize| {
        let from = i.saturating_mul(PIECE.get());
        let of = all
            .get(from..from.saturating_add(PIECE.get()).min(all.len()))
            .unwrap_or(&[]);
        let mut found = Vec::new();
        for (at, some) in (from..).step_by(64).zip(of.chunks(64)) {
            // (most hold none: tested together)
            if some.iter().fold(false, |any, x| any | is(x)) {
                let held = (at..).zip(some).filter(|(_, x)| is(x));
                found.extend(held.filter_map(|(i, _)| u32::try_from(i).ok()));
            }
            if found.len() > FEW_CODES.get() {
                break;
            }
        }
        found
    };
    let pieces = all.len().div_ceil(PIECE.get());
    let found = match pieces {
        0 | 1 => piece(0),
        _ => pool::map(pieces, piece)?.concat(),
    };
    (found.len() <= FEW_CODES.get()).then_some(found)
}

/// The rows of `start..start + len` that hold one of `ids`, as offsets, ascending, in `rows`, by looking for
/// each ([`Packed::few_within`]); `None`: some is not looked for so.
fn few_among(
    column: &Packed,
    start: usize,
    len: usize,
    ids: &[u32],
    some: &mut Vec<u32>,
    rows: &mut Vec<u32>,
) -> Option<()> {
    rows.clear();
    for id in ids {
        column.few_within(start, len, (*id, *id), some)?;
        rows.extend_from_slice(some);
    }
    rows.sort_unstable();
    Some(())
}

/// Which of `values` lie between `lo` and `hi`, both included, into `out`; `false`: one of them is a NaN, which has no
/// place (`out` is then unspecified).
pub fn within(values: &[f64], (lo, hi): (f64, f64), out: &mut [bool]) -> bool {
    let nans = wide(
        #[inline(always)]
        || {
            let mut nans = 0u8;
            for (o, x) in out.iter_mut().zip(values) {
                *o = (*x >= lo) & (*x <= hi);
                nans |= u8::from(x.is_nan());
            }
            nans
        },
    );
    nans == 0
}

/// `f` of the code of each row of `column`, in parallel.
pub fn mapped<T: Copy + Default + Send + Sync>(column: Col<'_>, f: impl Fn(u32) -> T + Sync) -> Vec<T> {
    mapped_and(column, 0, f)
}

/// [`mapped`], with room for `more` rows after them, such as a table's blank row.
pub fn mapped_and<T: Copy + Default + Send + Sync>(
    column: Col<'_>,
    more: usize,
    f: impl Fn(u32) -> T + Sync,
) -> Vec<T> {
    let pk = match column {
        Col::Plain(codes) => {
            return pool::filled_and(codes.len(), more, |from, out| {
                for (o, c) in out.iter_mut().zip(codes.get(from..).unwrap_or(&[])) {
                    *o = f(*c);
                }
            });
        }
        Col::Packed(pk) => pk,
    };
    let of_id = by_id(pk, f);
    pool::filled_and(pk.rows(), more, |from, out| {
        let mut ids = [0u32; MAPPED_ROWS];
        for (from, out) in (from..).step_by(MAPPED_ROWS).zip(out.chunks_mut(MAPPED_ROWS)) {
            let Some(ids) = ids.get_mut(..out.len()) else {
                return;
            };
            pk.fill_places(from, ids);
            for (o, id) in out.iter_mut().zip(ids) {
                *o = of_id.get(*id as usize).copied().unwrap_or_default();
            }
        }
    })
}

/// Rows [`mapped`] unpacks at a time.
const MAPPED_ROWS: usize = 1024;

/// Entries of the tables [`Plan::pad`] makes: a loop knows them, and masks an id instead of testing it.
const TABLE_SMALL: usize = 1 << 12;
const TABLE_MIDDLE: usize = 1 << 16;
const TABLE_LARGE: usize = 1 << 18;
const TABLE_LARGEST: usize = 1 << 20;
/// Rows for each entry of such a table, but for the shortest: making it costs less than it spares.
const ROWS_PER_ENTRY: usize = 4;

/// A key's data ids over a block, and the part of the group of each id.
type Lookup<'b> = (&'b [u32], &'b [u32]);

/// The groups of a block's rows, `K` lookups added, in tables of `N` entries past every id. `false`:
/// some table has fewer.
fn look_up<const K: usize, const N: usize>(keys: [Lookup<'_>; K], out: &mut Vec<u32>) -> bool {
    let tables: Vec<&[u32; N]> = keys.iter().filter_map(|k| k.1.first_chunk()).collect();
    let Ok(tables) = <[&[u32; N]; K]>::try_from(tables) else {
        return false;
    };
    let len = keys.iter().map(|k| k.0.len()).min().unwrap_or(0);
    let ids = keys.map(|k| k.0.get(..len).unwrap_or_default());
    out.clear();
    out.extend((0..len).map(|i| {
        let of = |(ids, table): (&&[u32], &&[u32; N])| {
            let id = ids.get(i).copied().unwrap_or(0) as usize;
            table.get(id & (N - 1)).copied().unwrap_or(0)
        };
        ids.iter().zip(&tables).map(of).fold(0, u32::wrapping_add)
    }));
    true
}

/// [`look_up`] with the tables' length.
fn look_up_keys<const K: usize>(keys: [Lookup<'_>; K], out: &mut Vec<u32>) -> bool {
    match keys.iter().map(|k| k.1.len()).min() {
        Some(TABLE_LARGEST..) => look_up::<K, TABLE_LARGEST>(keys, out),
        Some(TABLE_LARGE..) => look_up::<K, TABLE_LARGE>(keys, out),
        Some(TABLE_MIDDLE..) => look_up::<K, TABLE_MIDDLE>(keys, out),
        _ => look_up::<K, TABLE_SMALL>(keys, out),
    }
}

/// Fewest rows of a table whose filters are ordered by what they keep of some of its rows: reading these
/// costs more than it spares on a small one. (Few in this crate's tests.)
const SAMPLED_FROM: Seam =
    Seam::new("scan::SAMPLED_FROM", if cfg!(test) { 1 << 16 } else { 1 << 20 }).of(1 << 10);
/// The rows read for that: so many places of the table, and rows at each.
const SAMPLES: usize = 16;
const SAMPLE_ROWS: usize = 64;

impl<'a> PlanPred<'a> {
    /// The rows of `span`; `None`: there is none.
    fn of_span(span: &Span<'a>) -> Option<PlanPred<'a>> {
        let pk = span.ids;
        pk.number();
        // (each id is its own place, or they are far from one another and those held are numbered)
        let of = |(lo, hi): (u32, u32)| {
            (lo <= hi)
                .then(|| pk.places_within(lo, hi))
                .filter(|(lo, hi)| lo <= hi)
        };
        let blanks = span.below.checked_sub(1).and_then(|last| of((0, last)));
        let (range, below) = match (of(span.ends), blanks) {
            (Some(range), blanks) => (range, blanks.map_or(0, |b| b.1.saturating_add(1))),
            (None, Some(blanks)) => (blanks, 0),
            (None, None) => return None,
        };
        // (one range where they follow each other)
        let (range, below) = match below >= range.0 {
            true => ((0, range.1), 0),
            false => (range, below),
        };
        let none = |lo: u32, hi: u32| {
            let (lo, hi) = pk.places_within(lo, hi);
            lo > hi || (hi < range.0 || lo > range.1) && lo >= below
        };
        let dead: Vec<bool> = pk.segments().iter().map(|s| none(s.min_id, s.max_id)).collect();
        let zones = |(si, d): (usize, &bool)| match d {
            true => Vec::new(),
            false => pk.zones(si).iter().map(|(lo, hi)| none(*lo, *hi)).collect(),
        };
        let len = pk.places().max((pk.max_id() as usize).saturating_add(1));
        let span = (range.1 - range.0) as usize;
        Some(PlanPred {
            col: Read::Ids(pk),
            table: std::borrow::Cow::Borrowed(&[]),
            len,
            range: Some(range),
            below,
            bits: Vec::new(),
            rare: below == 0 && pk.is_numbered() && span.saturating_mul(packed::ALONE.get()) < len,
            few: Vec::new(),
            count: span.saturating_add(1).saturating_add(below as usize).min(len),
            dead_zones: dead.iter().enumerate().map(zones).collect(),
            dead,
            folded: false,
        })
    }

    /// Whether the code, or the place of an id, `c` is allowed.
    #[inline]
    fn allows(&self, c: u32) -> bool {
        match self.range {
            Some((lo, hi)) if self.table.is_empty() => {
                c.wrapping_sub(lo) <= hi.wrapping_sub(lo) || c < self.below
            }
            _ => self.table.get(c as usize) == Some(&true),
        }
    }

    /// Whether the statistics of its column say that it keeps no row of the part `row` is in.
    fn is_dead(&self, row: usize) -> bool {
        let Read::Ids(pk) = self.col else {
            return false;
        };
        let Some((si, first, _)) = pk.segment_at(row) else {
            return false;
        };
        let z = row.saturating_sub(first) / packed::ZONE_ROWS;
        let zone = self.dead_zones.get(si).and_then(|d| d.get(z));
        self.dead.get(si) == Some(&true) || zone == Some(&true)
    }

    /// How many of some rows it keeps, taken all over a table of `rows` rows. (All of them for a column whose
    /// segments are read when a scan needs them: none is read for this.)
    fn kept_of_some(&self, rows: usize) -> usize {
        if matches!(self.col, Read::Ids(pk) if pk.is_lazy()) {
            return SAMPLES * SAMPLE_ROWS;
        }
        let mut buf = Vec::new();
        let step = rows / SAMPLES;
        let kept = (0..SAMPLES).map(|i| {
            let some = self.col.block(i.saturating_mul(step), SAMPLE_ROWS, &mut buf);
            let kept = some.iter().filter(|c| self.allows(**c));
            kept.count()
        });
        kept.sum()
    }
}

/// A [`Selection`] and a [`Key`] with their tables composed for the columns they read.
struct Plan<'a> {
    none: bool,
    preds: Vec<PlanPred<'a>>,
    masks: Vec<&'a [bool]>,
    keys: Vec<PlanKey<'a>>,
    kept: Option<&'a RowSet>,
    found: Option<&'a Found>,
    /// The keys' tables have one of the lengths the fast loops know, past every id ([`Plan::pad`]).
    padded: bool,
}

impl<'a> Plan<'a> {
    fn new(sel: &Selection<'a>, key: &Key<'a>) -> Plan<'a> {
        count::scan();
        Plan::made(sel, key)
    }

    /// The groups of `key` read beside another plan's, for the rows that one selects: no scan of its own.
    fn beside(rows: usize, key: &Key<'a>) -> Plan<'a> {
        Plan::made(&Selection::all(rows), key)
    }

    fn made(sel: &Selection<'a>, key: &Key<'a>) -> Plan<'a> {
        use std::borrow::Cow;
        let kept = sel.kept.filter(|k| k.rows() == sel.rows);
        let (preds, masks) = match kept {
            Some(_) => (&[][..], Vec::new()),
            None => (sel.preds.as_slice(), sel.masks.clone()),
        };
        let mut preds = preds
            .iter()
            .map(|p| match p.codes {
                Col::Plain(c) => PlanPred {
                    col: Read::Codes(c),
                    table: Cow::Borrowed(p.allowed),
                    len: p.allowed.len(),
                    range: Allowed::new(p.allowed).range(),
                    below: 0,
                    bits: in_bits(&Allowed::new(p.allowed), p.allowed.len()),
                    rare: false,
                    few: Vec::new(),
                    count: kept_rows(p.allowed),
                    dead: Vec::new(),
                    dead_zones: Vec::new(),
                    folded: false,
                },
                Col::Packed(pk) => {
                    let (t, any, few) = match few_ids(pk, p.allowed) {
                        Some(few) => {
                            let (t, any) = Allowed::of_few(&few, pk.places());
                            (t, any, few)
                        }
                        None => {
                            let t = allowed_ids(pk, p.allowed);
                            let any = Allowed::new(&t);
                            (t, any, Vec::new())
                        }
                    };
                    // segment statistics and zone maps: skip what cannot match, whatever the
                    // width of the id range (a min-max skip index)
                    let none = |lo: u32, hi: u32| {
                        let (lo, hi) = pk.places_within(lo, hi);
                        !any.any(lo, hi)
                    };
                    let dead: Vec<bool> = pk.segments().iter().map(|s| none(s.min_id, s.max_id)).collect();
                    let dead_zones = dead
                        .iter()
                        .enumerate()
                        .map(|(si, d)| match d {
                            true => Vec::new(),
                            false => pk.zones(si).iter().map(|(lo, hi)| none(*lo, *hi)).collect(),
                        })
                        .collect();
                    PlanPred {
                        col: Read::Ids(pk),
                        range: any.range(),
                        below: 0,
                        len: t.len(),
                        bits: in_bits(&any, t.len()),
                        rare: pk.is_numbered()
                            && any.range().is_some_and(|(lo, hi)| {
                                ((hi - lo) as usize).saturating_mul(packed::ALONE.get()) < pk.places()
                            }),
                        few: match few.len() {
                            n if n >= 2 && n <= FEW_LOOKED_FOR.get() && pk.is_numbered() => few,
                            _ => Vec::new(),
                        },
                        count: usize::try_from(any.count()).unwrap_or(usize::MAX),
                        table: Cow::Owned(t),
                        dead,
                        dead_zones,
                        folded: false,
                    }
                }
            })
            .collect::<Vec<PlanPred<'a>>>();
        let mut none = sel.none;
        if kept.is_none() {
            for s in &sel.spans {
                match PlanPred::of_span(s) {
                    Some(p) => preds.push(p),
                    None => none = true,
                }
            }
        }
        // the most selective first (PREWHERE-style): the fraction of some rows it keeps, then that of its
        // codes or ids allowed, then the fewest of them (a conjunction gives the same rows in any order)
        let sampled = preds.len() > 1 && sel.rows >= SAMPLED_FROM.get();
        let mut preds: Vec<(usize, f64, usize, PlanPred<'a>)> = preds
            .into_iter()
            .map(|p| {
                let n = p.len;
                let allowed = p.count;
                let some = if sampled { p.kept_of_some(sel.rows) } else { 0 };
                (some, allowed as f64 / n.max(1) as f64, n, p)
            })
            .collect();
        preds.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        let preds: Vec<PlanPred<'a>> = preds.into_iter().map(|(.., p)| p).collect();
        let parts = key
            .parts
            .iter()
            .map(|(p, stride)| {
                let card = p.card.max(1);
                let stride = u32::try_from(*stride).unwrap_or(u32::MAX);
                let last = u32::try_from(card - 1).unwrap_or(u32::MAX).wrapping_mul(stride);
                // the part's group number of a code, clamped to its codes, times its stride
                let of_code = |c: u32| -> u32 {
                    let g = match p.lut {
                        Some(l) => l.get(c as usize).copied().unwrap_or(0),
                        None => c,
                    };
                    g.min(u32::try_from(card - 1).unwrap_or(u32::MAX))
                        .wrapping_mul(stride)
                };
                match p.codes {
                    Col::Plain(c) => {
                        let n = p.lut.map_or(card, <[u32]>::len);
                        let t: Vec<u32> = (0..n).map(|k| of_code(u32::try_from(k).unwrap_or(0))).collect();
                        // codes past a lookup table had group 0 (they do not occur)
                        (
                            Read::Codes(c),
                            Cow::Owned(t),
                            if p.lut.is_some() { 0 } else { last },
                        )
                    }
                    // (a column of about as many values as rows: its own table is as long as the scan)
                    Col::Packed(pk)
                        if p.lut.is_none()
                            && stride == 1
                            && pk.lut().iter().all(|c| (*c as usize) < card) =>
                    {
                        (Read::Ids(pk), Cow::Borrowed(pk.lut()), 0)
                    }
                    Col::Packed(pk) => (Read::Ids(pk), Cow::Owned(by_id(pk, of_code)), 0),
                }
            })
            .collect::<Vec<PlanKey<'a>>>();
        // parts read from one compressed column (a year and a date from a fact's date) are one
        // lookup: their numbers added in one table
        let mut keys: Vec<PlanKey<'a>> = Vec::with_capacity(parts.len());
        for (col, table, last) in parts {
            let same = keys
                .iter_mut()
                .find(|(c, _, _)| matches!((c, &col), (Read::Ids(a), Read::Ids(b)) if std::ptr::eq(*a, *b)));
            match same {
                Some((_, sum, l)) => {
                    for (x, y) in sum.to_mut().iter_mut().zip(table.iter()) {
                        *x = x.wrapping_add(*y);
                    }
                    *l = l.wrapping_add(last);
                }
                None => keys.push((col, table, last)),
            }
        }
        Plan {
            none,
            found: match kept.is_some() || none || (preds.is_empty() && masks.is_empty()) {
                true => None,
                // (a scan of the first rows alone notes nothing)
                false => sel.found.filter(|f| f.rows() == sel.rows),
            },
            preds,
            masks,
            keys,
            kept,
            padded: false,
        }
    }

    fn filtered(&self) -> bool {
        self.none || !self.preds.is_empty() || !self.masks.is_empty() || self.kept.is_some()
    }

    /// A predicate on the only grouping column (a year on an axis of months, both read from the
    /// fact's date): its dropped ids are sent to group `dropped` in the grouping's own table, so
    /// that the column is unpacked and looked up once a row, not twice. The caller must have a
    /// slot `dropped` that it never reads.
    fn fold_pred(&mut self, dropped: u32) {
        let [(Read::Ids(key), table, last)] = self.keys.as_mut_slice() else {
            return;
        };
        for p in &mut self.preds {
            if let Read::Ids(c) = p.col
                && std::ptr::eq(c, *key)
                // (few rows left: better listed by the predicate, then read alone)
                && !p.table.is_empty()
                && p.count.saturating_mul(2 * FEW.get()) >= p.table.len()
            {
                for (g, keep) in table.to_mut().iter_mut().zip(p.table.iter()) {
                    if !*keep {
                        *g = dropped;
                    }
                }
                // (an id past the table is not allowed)
                *last = dropped;
                p.folded = true;
                // (its rows are not marked)
                self.found = None;
            }
        }
    }

    /// Gives the keys' tables one of the lengths the fast loops know, when their columns are
    /// compressed and hold no id past them, and the `rows` to read are worth it.
    fn pad(&mut self, rows: usize) {
        let known = |(col, table, _): &PlanKey<'_>| {
            matches!(col, Read::Ids(c) if c.knows_ids()) && table.len() <= TABLE_LARGEST
        };
        if !self.keys.iter().all(known) {
            return;
        }
        let most = self.keys.iter().map(|k| k.1.len()).max().unwrap_or(0);
        let len = [TABLE_SMALL, TABLE_MIDDLE, TABLE_LARGE, TABLE_LARGEST]
            .into_iter()
            .find(|n| *n >= most)
            .unwrap_or(most);
        // (the tests' tables are small ones of every length: half of them are left as they are)
        let dear = match cfg!(test) {
            true => rows % 2 == 1,
            false => len > TABLE_SMALL && len > rows / ROWS_PER_ENTRY,
        };
        if dear {
            return;
        }
        for (_, table, _) in &mut self.keys {
            // (no row reads the entries added)
            table.to_mut().resize(len, 0);
        }
        self.padded = true;
    }

    /// Marks in `ok` the selected rows of `start..start + ok.len()`, and counts them (those the grouping
    /// drops itself among them, [`Plan::fold_pred`]).
    fn block(&self, start: usize, ok: &mut [bool], bufs: &mut Vec<Vec<u32>>) -> usize {
        if let (Some(kept), false) = (self.kept, self.none) {
            return match kept.fill(start, ok) {
                true => ok.len(),
                false => kept_rows(ok),
            };
        }
        let left = self.tested(start, ok, bufs);
        if let Some(found) = self.found {
            found.note(start, ok, left > 0);
        }
        left
    }

    /// [`Plan::block`] by the predicates and the masks.
    fn tested(&self, start: usize, ok: &mut [bool], bufs: &mut Vec<Vec<u32>>) -> usize {
        ok.fill(!self.none);
        if self.none {
            return 0;
        }
        let len = ok.len();
        let mut kept = len;
        let end = start.saturating_add(len);
        // (one buffer more than the predicates: the rows left, when they are few)
        if bufs.len() <= self.preds.len() {
            bufs.resize_with(self.preds.len().saturating_add(1), Vec::new);
        }
        let Some((left, bufs)) = bufs.split_last_mut() else {
            return 0;
        };
        let mut few = false;
        // first what costs no unpacking, for every predicate: a dead segment or zone, a run of
        // one id (`runs`: the predicates whose block is one run of an allowed id)
        let mut runs = 0u64;
        for (i, p) in self.preds.iter().enumerate() {
            let Read::Ids(pk) = &p.col else {
                continue;
            };
            if let Some((si, first, rows)) = pk.segment_at(start)
                && first.saturating_add(rows) >= end
            {
                // the whole block is in a segment, or a zone of one, that no allowed id reaches
                let z = start.saturating_sub(first) / packed::ZONE_ROWS;
                let zone_end = first.saturating_add(z.saturating_add(1).saturating_mul(packed::ZONE_ROWS));
                let dead_zone = end <= zone_end
                    && p.dead_zones
                        .get(si)
                        .and_then(|d| d.get(z))
                        .copied()
                        .unwrap_or(false);
                if dead_zone || p.dead.get(si).copied().unwrap_or(false) {
                    ok.fill(false);
                    return 0;
                }
            }
            if let Some(id) = pk.place_through(start, end) {
                if !p.allows(id) {
                    ok.fill(false);
                    return 0;
                }
                if i < 64 {
                    runs |= 1 << i;
                }
            }
        }
        let last = self.preds.len().saturating_sub(1);
        for (i, (p, buf)) in self.preds.iter().zip(bufs.iter_mut()).enumerate() {
            let (col, table) = (&p.col, &p.table);
            // its rows are dropped by the grouping
            if p.folded {
                continue;
            }
            // the whole block in one run of an allowed id (seen above)
            if i < 64 {
                if runs & (1 << i) != 0 {
                    continue;
                }
            } else if let Read::Ids(pk) = col
                && pk.place_through(start, end).is_some()
            {
                continue;
            }
            if few {
                col.gather(start, len, left, buf);
                for (r, c) in left.iter().zip(buf.iter()) {
                    if !p.allows(*c)
                        && let Some(o) = ok.get_mut(*r as usize)
                    {
                        *o = false;
                    }
                }
                kept = kept_rows(ok);
                if kept == 0 {
                    return 0;
                }
                continue;
            }
            // the first condition, on few ids: the rows are found in the packed words
            if p.rare
                && kept == len
                && let (Read::Ids(pk), Some(range)) = (col, p.range)
                && pk.few_within(start, len, range, left).is_some()
            {
                ok.fill(false);
                for r in left.iter() {
                    if let Some(o) = ok.get_mut(*r as usize) {
                        *o = true;
                    }
                }
                kept = left.len();
                if kept == 0 {
                    return 0;
                }
                few = true;
                continue;
            }
            if !p.few.is_empty()
                && kept == len
                && let Read::Ids(pk) = col
                && few_among(pk, start, len, &p.few, buf, left).is_some()
            {
                ok.fill(false);
                for r in left.iter() {
                    if let Some(o) = ok.get_mut(*r as usize) {
                        *o = true;
                    }
                }
                kept = left.len();
                if kept == 0 {
                    return 0;
                }
                few = true;
                continue;
            }
            let cs = col.block(start, len, buf);
            match p.range {
                Some((lo, hi)) if p.below > 0 => wide(
                    #[inline(always)]
                    || {
                        let (span, below) = (hi.wrapping_sub(lo), p.below);
                        for (o, c) in ok.iter_mut().zip(cs) {
                            *o &= (c.wrapping_sub(lo) <= span) | (*c < below);
                        }
                    },
                ),
                Some((lo, hi)) => wide(
                    #[inline(always)]
                    || {
                        let span = hi.wrapping_sub(lo);
                        for (o, c) in ok.iter_mut().zip(cs) {
                            *o &= c.wrapping_sub(lo) <= span;
                        }
                    },
                ),
                None => test_each(ok, cs, table, &p.bits),
            }
            kept = kept_rows(ok);
            // no row left: the other predicates and masks are not read
            if kept == 0 {
                return 0;
            }
            few = i < last && kept.saturating_mul(packed::ALONE.get()) <= len;
            if few {
                list_rows(ok, kept, left);
            }
        }
        for m in &self.masks {
            match m.get(start..end) {
                Some(ms) => {
                    for (o, x) in ok.iter_mut().zip(ms) {
                        *o &= *x;
                    }
                }
                None => ok.fill(false),
            }
        }
        match self.masks.is_empty() {
            true => kept,
            false => kept_rows(ok),
        }
    }

    /// The groups of rows `start..start + len` into `out`; `true`: they are all the same (the
    /// block lies in runs of the keys' columns).
    fn groups(&self, start: usize, len: usize, bufs: &mut Vec<Vec<u32>>, out: &mut Vec<u32>) -> bool {
        if bufs.len() < self.keys.len() {
            bufs.resize_with(self.keys.len(), Vec::new);
        }
        if self.groups_looked_up(start, len, bufs, out) {
            return false;
        }
        out.clear();
        // keys whose block is one run: their part of the group, the same on every row
        let end = start.saturating_add(len);
        let mut same = 0u32;
        let mut varying = false;
        for (i, ((col, table, last), buf)) in self.keys.iter().zip(bufs.iter_mut()).enumerate() {
            if let Read::Ids(pk) = col
                && let Some(id) = pk.place_through(start, end)
            {
                same = same.wrapping_add(table.get(id as usize).copied().unwrap_or(*last));
                if i == self.keys.len() - 1 && !varying {
                    out.clear();
                    out.resize(len, same);
                    return true;
                }
                continue;
            }
            if !varying {
                varying = true;
                out.resize(len, 0);
            }
            let cs = col.block(start, len, buf);
            wide(
                #[inline(always)]
                || add_groups(out, cs, table, *last),
            );
        }
        out.resize(len, 0);
        if same != 0 {
            for g in out.iter_mut() {
                *g = g.wrapping_add(same);
            }
        }
        !varying
    }

    /// [`Plan::groups`] of one to four compressed keys whose tables are padded, none of them in one run over
    /// the block: one loop over the rows. `false`: another case.
    fn groups_looked_up(&self, start: usize, len: usize, bufs: &mut [Vec<u32>], out: &mut Vec<u32>) -> bool {
        let end = start.saturating_add(len);
        let ready =
            |(col, ..): &PlanKey<'_>| matches!(col, Read::Ids(pk) if pk.place_through(start, end).is_none());
        if !self.padded || self.keys.len() > 4 || !self.keys.iter().all(ready) {
            return false;
        }
        for ((col, ..), buf) in self.keys.iter().zip(bufs.iter_mut()) {
            col.block(start, len, buf);
        }
        let mut keys = self
            .keys
            .iter()
            .zip(bufs.iter())
            .map(|(k, ids)| (ids.as_slice(), &*k.1));
        let mut next = || keys.next().unwrap_or_default();
        match self.keys.len() {
            1 => look_up_keys([next()], out),
            2 => look_up_keys([next(), next()], out),
            3 => look_up_keys([next(), next(), next()], out),
            4 => look_up_keys([next(), next(), next(), next()], out),
            _ => false,
        }
    }

    /// The groups of the rows `start + r` for each `r` of `rows` (ascending, below `len`) into
    /// `out`.
    fn groups_at(&self, start: usize, len: usize, rows: &[u32], buf: &mut Vec<u32>, out: &mut Vec<u32>) {
        out.clear();
        out.resize(rows.len(), 0);
        for (col, table, last) in &self.keys {
            col.gather(start, len, rows, buf);
            wide(
                #[inline(always)]
                || add_groups(out, buf, table, *last),
            );
        }
    }

    /// For a grouping by one compressed column whose block lies in runs of one id: the runs and
    /// their groups in `out` ((offset, rows, group)); `false` otherwise.
    fn group_runs(&self, start: usize, len: usize, out: &mut Vec<(u32, u32, u32)>) -> bool {
        let [(Read::Ids(pk), table, last)] = self.keys.as_slice() else {
            return false;
        };
        if !pk.runs_in(start, start.saturating_add(len), out) {
            return false;
        }
        for r in out.iter_mut() {
            r.2 = table.get(r.2 as usize).copied().unwrap_or(*last);
        }
        true
    }

    /// The group of the rows `start..end` when each key holds one value over them (rows in the order of their
    /// days): `None`: they may be of several.
    fn one_group(&self, start: usize, end: usize) -> Option<u32> {
        let mut group = 0u32;
        for (col, table, last) in &self.keys {
            let Read::Ids(pk) = col else {
                return None;
            };
            let id = pk.place_through(start, end)?;
            group = group.wrapping_add(table.get(id as usize).copied().unwrap_or(*last));
        }
        Some(group)
    }

    /// The group of row `row`.
    #[inline]
    fn group_of(&self, row: usize) -> usize {
        let mut g = 0u32;
        for (col, table, last) in &self.keys {
            g = g.wrapping_add(table.get(col.get(row) as usize).copied().unwrap_or(*last));
        }
        g as usize
    }
}

/// Adds to each of `groups` the entry of its code or id in `table`, `last` for one past it.
#[inline(always)]
fn add_groups(groups: &mut [u32], codes: &[u32], table: &[u32], last: u32) {
    for (g, c) in groups.iter_mut().zip(codes) {
        *g = g.wrapping_add(table.get(*c as usize).copied().unwrap_or(last));
    }
}

/// Sends the rows `ok` does not keep to the group `dropped`.
fn drop_groups(groups: &mut [u32], ok: &[bool], dropped: u32) {
    #[inline(always)]
    fn each(groups: &mut [u32], ok: &[bool], dropped: u32) {
        for (g, o) in groups.iter_mut().zip(ok) {
            *g = if *o { *g } else { dropped };
        }
    }
    wide(
        #[inline(always)]
        || each(groups, ok, dropped),
    );
}

/// A worker's buffers: the codes of one block per column, the selection, the groups.
#[derive(Default)]
struct Scratch {
    ok: Vec<bool>,
    preds: Vec<Vec<u32>>,
    keys: Vec<Vec<u32>>,
    values: Vec<u32>,
    groups: Vec<u32>,
    /// Runs of one group: (offset in the block, rows, group).
    runs: Vec<(u32, u32, u32)>,
    /// The rows of the block a filter leaves, when they are few.
    rows: Vec<u32>,
}

impl Selection<'_> {
    pub fn all(rows: usize) -> Selection<'static> {
        Selection {
            rows,
            ..Selection::default()
        }
    }

    fn filtered(&self) -> bool {
        !(self.preds.is_empty() && self.spans.is_empty() && self.masks.is_empty()) || self.kept.is_some()
    }

    /// About how many rows a scan of it reads: those of the parts of its compressed columns whose statistics
    /// say that they may hold a value allowed.
    pub fn rows_read(&self) -> usize {
        if self.none {
            return 0;
        }
        let plan = Plan::made(self, &Key::single());
        let alive = |start: &usize| !plan.preds.iter().any(|p| p.is_dead(*start));
        let zones = (0..self.rows).step_by(READ_BY.get()).filter(alive).count();
        zones.saturating_mul(READ_BY.get()).min(self.rows)
    }
}

/// Rows of the parts [`Selection::rows_read`] looks at.
const READ_BY: Seam = Seam::new("scan::READ_BY", 1 << 14).of(1 << 8);

/// One grouping column: its code per row, mapped through `lut` when given (a code of the
/// scanned column → the group column's code), with `card` group codes.
#[derive(Debug, Clone, Copy)]
pub struct KeyPart<'a> {
    pub codes: Col<'a>,
    pub lut: Option<&'a [u32]>,
    pub card: usize,
}

/// Dense group numbers: `Σ part code × stride`, the first part varying slowest.
#[derive(Debug, Clone, Default)]
pub struct Key<'a> {
    parts: Vec<(KeyPart<'a>, usize)>,
    groups: usize,
}

impl<'a> Key<'a> {
    /// `None` when the groups would be more than [`MAX_GROUPS`].
    pub fn new(parts: Vec<KeyPart<'a>>) -> Option<Key<'a>> {
        Key::within(parts, MAX_GROUPS)
    }

    /// `None` when the groups would be more than `max` (at most what 32 bits number).
    fn within(parts: Vec<KeyPart<'a>>, max: usize) -> Option<Key<'a>> {
        let mut groups = 1usize;
        for p in &parts {
            groups = groups.checked_mul(p.card.max(1))?;
        }
        if groups > max {
            return None;
        }
        let mut stride = groups;
        let mut out = Vec::with_capacity(parts.len());
        for p in parts {
            stride /= p.card.max(1);
            out.push((p, stride));
        }
        Some(Key { parts: out, groups })
    }

    /// One group (no grouping column).
    pub fn single() -> Key<'static> {
        Key {
            parts: Vec::new(),
            groups: 1,
        }
    }

    pub fn groups(&self) -> usize {
        self.groups
    }

    /// These columns and `part`, which varies fastest: a scan that counts the rows of each group by
    /// code is one over the groups of both, whose state can be shared out however few the groups.
    pub fn and(&self, part: KeyPart<'a>) -> Option<Key<'a>> {
        let own = self.parts.iter().map(|(p, _)| *p);
        Key::new(own.chain(std::iter::once(part)).collect())
    }

    /// The group of a combination of group codes (one per part, in order).
    pub fn id(&self, codes: &[u32]) -> Option<usize> {
        let mut g = 0usize;
        for ((p, stride), c) in self.parts.iter().zip(codes) {
            let c = *c as usize;
            if c >= p.card.max(1) {
                return None;
            }
            g = g.checked_add(c.checked_mul(*stride)?)?;
        }
        Some(g)
    }

    /// The group codes (one per part, in order) of group `g`.
    pub fn codes(&self, g: usize) -> Vec<u32> {
        let mut out = vec![0; self.parts.len()];
        self.codes_into(g, &mut out);
        out
    }

    /// [`Key::codes`], written to `out`.
    pub fn codes_into(&self, g: usize, out: &mut [u32]) {
        for (o, (p, stride)) in out.iter_mut().zip(&self.parts) {
            let c = g.checked_div(*stride).unwrap_or(0) % p.card.max(1);
            *o = u32::try_from(c).unwrap_or(u32::MAX);
        }
    }

    #[inline]
    fn part_code(p: &KeyPart<'_>, c: u32) -> usize {
        let c = match p.lut {
            Some(l) => l.get(c as usize).copied().unwrap_or(0),
            None => c,
        } as usize;
        c.min(p.card.saturating_sub(1))
    }

    /// The group of a row whose grouping columns all hold code `code` (they are one column).
    #[inline]
    fn of_code(&self, code: u32) -> usize {
        self.parts.iter().fold(0usize, |g, (p, stride)| {
            g.wrapping_add(Self::part_code(p, code).wrapping_mul(*stride))
        })
    }

    /// The group of row `row`.
    #[inline]
    pub fn of_row(&self, row: usize) -> usize {
        let mut g = 0usize;
        for (p, stride) in &self.parts {
            g = g.wrapping_add(Self::part_code(p, p.codes.get(row)).wrapping_mul(*stride));
        }
        g
    }
}

/// Where a scan reads each selected row's value: a column's codes ([`Col`]), or a compressed
/// column's data ids ([`DataIds`]).
trait Values: Copy + Send + Sync {
    /// The values of rows `start..start + len`: a slice of the column, or unpacked into `buf`.
    fn values<'b>(&'b self, start: usize, len: usize, buf: &'b mut Vec<u32>) -> &'b [u32];
    /// Those of the rows `start + r` for each `r` of `rows` (ascending, below `len`).
    fn gather(&self, start: usize, len: usize, rows: &[u32], out: &mut Vec<u32>);
    /// Before a scan that reads most of the rows, on the thread that starts it.
    fn ready(&self) {}
    /// The same before a scan that reads some.
    fn ready_when_worn(&self) {}
}

impl Values for Col<'_> {
    /// (ids far apart are looked for once, not by each scan)
    fn ready(&self) {
        if let Col::Packed(p) = self {
            p.number();
        }
    }

    fn ready_when_worn(&self) {
        if let Col::Packed(p) = self {
            p.number_when_worn();
        }
    }

    #[inline]
    fn values<'b>(&'b self, start: usize, len: usize, buf: &'b mut Vec<u32>) -> &'b [u32] {
        self.block(start, len, buf)
    }

    #[inline]
    fn gather(&self, start: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        Col::gather(self, start, len, rows, out);
    }
}

/// A compressed column read by its data ids' places rather than by code ([`distinct_bits`]).
#[derive(Debug, Clone, Copy)]
struct DataIds<'a>(&'a Packed);

impl Values for DataIds<'_> {
    fn ready(&self) {
        self.0.number();
    }

    fn ready_when_worn(&self) {
        self.0.number_when_worn();
    }

    #[inline]
    fn values<'b>(&'b self, start: usize, len: usize, buf: &'b mut Vec<u32>) -> &'b [u32] {
        buf.resize(len, 0);
        self.0.fill_places(start, buf);
        buf
    }

    #[inline]
    fn gather(&self, start: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        self.0.gather_places(start, len, rows, out);
    }
}

/// Calls `f(row, group, value)` for every selected row of `start..start + len` (at most
/// [`BLOCK`] rows).
#[inline]
fn each_selected<W: Values>(
    sel: &Plan<'_>,
    values: Option<W>,
    start: usize,
    len: usize,
    scr: &mut Scratch,
    mut f: impl FnMut(usize, usize, u32),
) {
    if sel.none {
        return;
    }
    // whether each row is tested: the filters drop some
    let mut tested = false;
    if sel.filtered() {
        match each_listed(sel, &values, start, len, scr, &mut f) {
            Some(some) => tested = some,
            None => return,
        }
    }
    let Scratch {
        ok,
        keys,
        values: vbuf,
        groups,
        ..
    } = scr;
    let vs: &[u32] = match &values {
        Some(v) => v.values(start, len, vbuf),
        None => &[],
    };
    if sel.keys.is_empty() {
        // one group: no group numbers to compute
        match (tested, values.is_some()) {
            (false, true) => {
                for (i, v) in vs.iter().enumerate() {
                    f(start.wrapping_add(i), 0, *v);
                }
            }
            (false, false) => (0..len).for_each(|i| f(start.wrapping_add(i), 0, 0)),
            (true, _) => {
                for (i, keep) in ok.iter().enumerate() {
                    if *keep {
                        f(start.wrapping_add(i), 0, vs.get(i).copied().unwrap_or(0));
                    }
                }
            }
        }
        return;
    }
    sel.groups(start, len, keys, groups);
    for (i, g) in groups.iter().enumerate() {
        if tested && !ok.get(i).copied().unwrap_or(false) {
            continue;
        }
        f(
            start.wrapping_add(i),
            *g as usize,
            vs.get(i).copied().unwrap_or(0),
        );
    }
}

/// [`each_selected`] in a block where the filters drop many rows ([`MOST`]): the others are visited from
/// their list. `None`: they were, or none is left; else whether some row is dropped, for the caller to
/// visit the others, tested one by one into `scr.ok`. Never inlined: with these loops among its own,
/// the loop of a scan without filters lost a tenth of its speed.
#[inline(never)]
fn each_listed<W: Values>(
    sel: &Plan<'_>,
    values: &Option<W>,
    start: usize,
    len: usize,
    scr: &mut Scratch,
    f: &mut impl FnMut(usize, usize, u32),
) -> Option<bool> {
    let Scratch {
        ok,
        preds,
        keys,
        values: vbuf,
        groups,
        rows,
        ..
    } = scr;
    ok.resize(len, false);
    let kept = sel.block(start, ok, preds);
    if kept == 0 {
        return None;
    }
    if (len - kept).saturating_mul(MOST.get()) < len {
        return Some(kept < len);
    }
    list_rows(ok, kept, rows);
    match values {
        Some(v) => v.gather(start, len, rows, vbuf),
        None => {
            vbuf.clear();
            vbuf.resize(kept, 0);
        }
    }
    keys.resize_with(keys.len().max(1), Vec::new);
    if let Some(buf) = keys.first_mut() {
        sel.groups_at(start, len, rows, buf, groups);
    }
    for ((r, g), v) in rows.iter().zip(groups.iter()).zip(vbuf.iter()) {
        f(start.wrapping_add(*r as usize), *g as usize, *v);
    }
    None
}

/// Where one row in so many of a block is kept, or more, rows are counted without a list of those kept.
const MARKED: Seam = Seam::new("scan::MARKED", 4);

/// Counts the rows of a block that the filters keep, by group.
#[inline(never)]
fn counted<S: Sink>(sel: &Plan<'_>, sink: &mut S, (start, len): (usize, usize), scr: &mut Scratch) {
    let Scratch {
        ok,
        preds,
        keys,
        groups,
        rows,
        ..
    } = scr;
    ok.resize(len, false);
    let kept = sel.block(start, ok, preds);
    if kept == 0 {
        return;
    }
    if kept.saturating_mul(MARKED.get()) >= len {
        sel.groups(start, len, keys, groups);
        return sink.add_marked(groups, ok);
    }
    list_rows(ok, kept, rows);
    keys.resize_with(keys.len().max(1), Vec::new);
    if let Some(buf) = keys.first_mut() {
        sel.groups_at(start, len, rows, buf, groups);
    }
    groups.iter().for_each(|g| sink.add_rows(*g as usize, 1));
}

/// Per-group state of one scan.
pub trait Sink: Send + Sized {
    /// The selected row `row` of group `group`, whose aggregated code is `value` (0 without one).
    fn add(&mut self, group: usize, value: u32, row: usize);
    /// Folds the states of the other workers in, in their order, on the pool when they are large.
    /// `None`: a worker failed.
    fn merge(&mut self, others: &[Self]) -> Option<()>;
    /// Whether [`Sink::add`] reads the row rather than the value (a radix-partitioned scan then
    /// routes the row).
    const NEEDS_ROW: bool = false;
    /// Whether it counts rows, whatever their values: [`Sink::add_rows`] then takes several at once.
    const COUNTS_ROWS: bool = false;
    /// So many rows of group `group`, for a sink that counts them.
    fn add_rows(&mut self, _group: usize, _rows: usize) {}
    /// The rows of a block that `ok` keeps, each of the group `groups` gives it, for a sink that counts them.
    fn add_marked(&mut self, _groups: &[u32], _ok: &[bool]) {}
    /// Whether it takes the values of a block of one group together: [`Sink::add_values`].
    const TAKES_BLOCKS: bool = false;
    /// The values of a block of rows, all of group `group`.
    fn add_values(&mut self, _group: usize, _values: &[u32]) {}
}

/// A sink whose groups can be split in ranges: one worker per range of groups, the ranges joined
/// in order ([`scan_groups`]).
pub trait Ranged: Sink {
    /// Appends the groups of `others`, in turn, after this sink's.
    fn append(&mut self, others: Vec<Self>);
}

/// The slots `of` each of `others` after those of `into`.
fn join<S, T: Copy + Default + Send + Sync>(into: &mut Vec<T>, others: &[S], of: impl Fn(&S) -> &Vec<T>) {
    let all: Vec<&[T]> = std::iter::once(into.as_slice())
        .chain(others.iter().map(|o| of(o).as_slice()))
        .collect();
    *into = pool::concat(&all);
}

/// Sinks of more groups than this (per worker) are radix-partitioned by group.
const RANGED_MIN_BYTES: Seam = Seam::new("scan::RANGED_MIN_BYTES", 8 << 20);
/// One worker's rows of a radix-partitioned scan: per partition, (group in the partition,
/// value or row).
type Routed = Vec<Vec<(u32, u32)>>;
/// `parts` lists for the rows of `rows` a task deals out, each with room for an even share and a quarter
/// more: grown from nothing, they would take twice their pages from the system and be copied on the way.
fn routes<T>(parts: usize, rows: usize) -> Vec<Vec<T>> {
    let each = rows.div_ceil(parts.max(1)).saturating_mul(5) / 4;
    (0..parts).map(|_| Vec::with_capacity(each)).collect()
}

/// State of one partition of a radix-partitioned scan.
const PARTITION_BYTES: Seam = Seam::new("scan::PARTITION_BYTES", 256 << 10);

/// The states of the workers as one, folded in their order; `Some(None)`: there is none.
fn merged<S: Sink>(mut states: Vec<S>) -> Option<Option<S>> {
    if states.is_empty() {
        return Some(None);
    }
    let others = states.split_off(1);
    let mut all = states.pop()?;
    all.merge(&others)?;
    Some(Some(all))
}

/// Folds the slots `of` each of `others` into `into`, the others in their order: `f(slot, other)`.
fn fold<S, T: Copy + Send + Sync>(
    into: &mut [T],
    others: &[S],
    of: impl Fn(&S) -> &[T],
    f: impl Fn(&mut T, T) + Sync,
) -> Option<()> {
    let others: Vec<&[T]> = others.iter().map(of).collect();
    pool::parts(into, others.len(), |from, part| {
        for o in &others {
            for (a, b) in part.iter_mut().zip(o.get(from..).unwrap_or(&[])) {
                f(a, *b);
            }
        }
    })
}

/// Most partitions of a radix-partitioned scan, about.
const PARTITIONS: Seam = Seam::new("scan::PARTITIONS", 1 << 11);

/// Runs `work(start, end)` over morsels of `0..rows` on `threads` workers, each with its own
/// state made by `make`; returns the states (`None`: a worker failed).
fn morsels<S: Send>(
    rows: usize,
    threads: usize,
    make: impl Fn() -> S + Sync,
    work: impl Fn(&mut S, usize, usize) + Sync,
) -> Option<Vec<S>> {
    if threads <= 1 || too_small(rows) {
        let mut s = make();
        let mut at = 0usize;
        while at < rows {
            let end = at.saturating_add(MORSEL.get()).min(rows);
            work(&mut s, at, end);
            at = end;
        }
        return Some(vec![s]);
    }
    // no more workers than morsels
    let threads = threads.min(rows.div_ceil(MORSEL.get()));
    let next = AtomicUsize::new(0);
    pool::map(threads, |_| {
        let mut s = make();
        loop {
            let m = next.fetch_add(1, Ordering::Relaxed);
            let start = m.saturating_mul(MORSEL.get());
            if start >= rows {
                break;
            }
            work(&mut s, start, start.saturating_add(MORSEL.get()).min(rows));
        }
        s
    })
}

/// Most bytes [`scan_groups_within`] holds at once over `rows` rows into `groups` groups of
/// `group_bytes` each, its routed rows held to `max_routed` bytes: the workers' states;
/// radix-partitioned, the routed (group, payload) pairs of one window of rows (8 bytes per
/// selected row, twice that while a partition's vector grows) and the partitions' states, joined.
pub fn scan_groups_bytes(rows: usize, groups: usize, group_bytes: usize, max_routed: usize) -> usize {
    scan_groups_range_bytes(rows, groups, group_bytes, max_routed, usize::MAX)
}

/// [`scan_groups_bytes`] of a [`scan_groups_range`] keeping `len` groups whose workers' states
/// hold at most about `max_states` bytes together (fewer workers otherwise, at least one).
pub fn scan_groups_range_bytes(
    rows: usize,
    len: usize,
    group_bytes: usize,
    max_routed: usize,
    max_states: usize,
) -> usize {
    let bytes = len.saturating_mul(group_bytes);
    let threads = configured_threads();
    if per_worker(rows, bytes, max_states) || threads <= 1 || too_small(rows) || len < threads {
        return bytes.saturating_mul(range_threads(rows, bytes, max_states));
    }
    let window = routed_window(rows, max_routed);
    window
        .saturating_mul(ROUTED_ROW_BYTES)
        .saturating_add(bytes.saturating_mul(2))
}

/// Bytes a routed row may take: a (group, payload) pair, twice while its vector grows.
const ROUTED_ROW_BYTES: usize = 16;

/// Most bytes of routed rows a radix-partitioned scan holds at once whatever its cap: the rows go
/// by windows of about 8 Mi rows, whose buffers are reused from one window to the next (an
/// arena: allocated and faulted in once per scan instead of growing for all the rows).
const ROUTED_DEFAULT_BYTES: Seam = Seam::new("scan::ROUTED_DEFAULT_BYTES", 128 << 20).of(1 << 10);

/// Rows routed at once so that they hold at most `max_routed` bytes (and at most
/// [`ROUTED_DEFAULT_BYTES`]): whole morsels, at least one.
fn routed_window(rows: usize, max_routed: usize) -> usize {
    let w = (max_routed.min(ROUTED_DEFAULT_BYTES.get()) / ROUTED_ROW_BYTES).max(MORSEL.get());
    let w = w.div_ceil(MORSEL.get()).saturating_mul(MORSEL.get());
    w.min(rows.max(1))
}

/// [`scan`] for a sink of `groups` groups of `group_bytes` each, made by `make(groups)`. With few
/// groups the workers split the rows. With many (a high-cardinality grouping, whose state per
/// worker would not fit in cache or in memory), the scan is radix-partitioned by group: the
/// workers first route each selected row's (group, value or row) to one of a few hundred
/// partitions of consecutive groups, then each partition is aggregated by one worker in a state
/// small enough to stay in cache, and the partitions' states are joined in order.
pub fn scan_groups<S: Ranged>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    group_bytes: usize,
    make: impl Fn(usize) -> S + Sync,
) -> Option<S> {
    scan_groups_within(sel, key, values, group_bytes, usize::MAX, make)
}

/// [`scan_groups`] whose radix-partitioned path holds at most about `max_routed` bytes of routed
/// rows (`docs/dev/memory-and-files.md`, "One query's memory"): the rows go by windows of whole morsels, each
/// routed then
/// added to the partitions' states, which carry from one window to the next. The sinks are
/// order-insensitive (the workers already route their morsels in any order), so the result is
/// the same whatever the window.
pub fn scan_groups_within<S: Ranged>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    group_bytes: usize,
    max_routed: usize,
    make: impl Fn(usize) -> S + Sync,
) -> Option<S> {
    let groups = key.groups();
    scan_groups_in::<S, false, _>(
        sel,
        key,
        values,
        group_bytes,
        max_routed,
        0,
        groups,
        usize::MAX,
        make,
    )
}

/// [`scan_groups_within`] keeping only the groups `lo..lo + len` of `key` (clamped to its
/// groups), numbered from 0 in the sink made by `make(len)`; the rows of other groups are skipped
/// (`docs/dev/memory-and-files.md`, "Groupings by ranges"). The workers' states hold at most about
/// `max_states` bytes together (fewer workers, at least one). Each group's state is the one
/// [`scan_groups_within`] gives it: a group's state only depends on its own rows, and every sink
/// is order-insensitive.
#[allow(clippy::too_many_arguments)]
pub fn scan_groups_range<S: Ranged>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    group_bytes: usize,
    max_routed: usize,
    lo: usize,
    len: usize,
    max_states: usize,
    make: impl Fn(usize) -> S + Sync,
) -> Option<S> {
    let len = len.min(key.groups().saturating_sub(lo));
    scan_groups_in::<S, true, _>(
        sel,
        key,
        values,
        group_bytes,
        max_routed,
        lo,
        len,
        max_states,
        make,
    )
}

/// The group of a scan over the groups `lo..lo + len` (`RANGE`), numbered from 0; `None` when
/// outside. Without a range, the group itself (no work).
#[inline(always)]
fn in_range<const RANGE: bool>(g: usize, lo: usize, len: usize) -> Option<usize> {
    if RANGE {
        let x = g.wrapping_sub(lo);
        (x < len).then_some(x)
    } else {
        Some(g)
    }
}

/// Whether a grouped scan whose sink holds `bytes` gives each worker a sink of every group (else
/// it is radix-partitioned): sinks small beside the rows, unless their copies on the workers would not fit in
/// `max_states` (a range of groups under a memory cap: partitioned states shared by every
/// thread rather than one worker's sink).
fn per_worker(rows: usize, bytes: usize, max_states: usize) -> bool {
    let threads = threads_for(rows, bytes);
    bytes < RANGED_MIN_BYTES.get()
        && threads >= threads_for(rows, 0)
        && bytes.saturating_mul(threads) <= max_states
}

/// The threads of a scan of `sel` that gives each worker a sink of every group, of `bytes`; `None`: it is
/// partitioned. As [`per_worker`] says, and under a filter with sinks large beside the rows too: the rows
/// it keeps may be few, and partitions made for all of them then cost more than a scan by one or two
/// threads, whose sinks take no more than what the partitions reserve ([`scan_groups_range_bytes`]).
fn whole_states(sel: &Selection<'_>, bytes: usize, max_states: usize) -> Option<usize> {
    let threads = range_threads(sel.rows, bytes, max_states);
    if per_worker(sel.rows, bytes, max_states) {
        return Some(threads);
    }
    let filtered = !(sel.preds.is_empty() && sel.spans.is_empty() && sel.masks.is_empty());
    (filtered && bytes < RANGED_MIN_BYTES.get() && bytes <= max_states).then_some(threads.min(2))
}

/// Threads of a scan whose workers each hold `bytes`, held to `max_states` bytes together.
fn range_threads(rows: usize, bytes: usize, max_states: usize) -> usize {
    threads_for(rows, bytes).min(max_states.checked_div(bytes).unwrap_or(usize::MAX).max(1))
}

#[allow(clippy::too_many_arguments)]
fn scan_groups_in<S: Ranged, const RANGE: bool, W: Values>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<W>,
    group_bytes: usize,
    max_routed: usize,
    lo: usize,
    groups: usize,
    max_states: usize,
    make: impl Fn(usize) -> S + Sync,
) -> Option<S> {
    let bytes = groups.saturating_mul(group_bytes);
    let threads = configured_threads();
    let alone = threads <= 1 || too_small(sel.rows) || groups < threads;
    let whole = match alone {
        true => Some(range_threads(sel.rows, bytes, max_states)),
        false => whole_states(sel, bytes, max_states),
    };
    if let Some(t) = whole {
        return scan_in::<S, RANGE, _>(sel, key, values, t, lo, groups, || make(groups));
    }
    // partitions of about 256 KiB of state each, a power of two of groups
    let per = (PARTITION_BYTES.get() / group_bytes.max(1))
        .max(groups / PARTITIONS.get())
        .max(1)
        .next_power_of_two();
    let shift = per.trailing_zeros();
    let parts = groups.div_ceil(per);
    let payload_is_row = S::NEEDS_ROW;
    let plan = Plan::new(sel, key);
    let window = routed_window(sel.rows, max_routed);
    // the partitions' states, made when a window first reaches them
    let sinks: Vec<std::sync::Mutex<Option<S>>> = (0..parts).map(|_| std::sync::Mutex::new(None)).collect();
    // the routed buffers, reused from one window to the next; each partition's vector is first
    // sized for an even share of a worker's rows (a quarter more), so it seldom grows
    let reserve = window
        .div_ceil(threads.min(window.div_ceil(MORSEL.get())).max(1))
        .div_ceil(parts.max(1))
        .saturating_mul(5)
        / 4;
    let spare: std::sync::Mutex<Vec<Routed>> = std::sync::Mutex::new(Vec::new());
    let routed_buffers = || -> Routed {
        let reused = spare.lock().ok().and_then(|mut s| s.pop());
        reused.unwrap_or_else(|| (0..parts).map(|_| Vec::with_capacity(reserve)).collect())
    };
    let mut lo_row = 0usize;
    while lo_row < sel.rows {
        let hi_row = lo_row.saturating_add(window).min(sel.rows);
        // phase 1: each worker routes its morsels' rows to partitions
        let routed: Vec<(Routed, Scratch)> = morsels(
            hi_row.saturating_sub(lo_row),
            threads,
            || (routed_buffers(), Scratch::default()),
            |(out, scr): &mut (Routed, Scratch), start, end| {
                let mut at = lo_row.saturating_add(start);
                let end = lo_row.saturating_add(end);
                while at < end {
                    pool::read(BLOCK);
                    let len = (end - at).min(BLOCK);
                    each_selected(&plan, values, at, len, scr, |row, g, v| {
                        let Some(g) = in_range::<RANGE>(g, lo, groups) else {
                            return;
                        };
                        let payload = if payload_is_row {
                            u32::try_from(row).unwrap_or(u32::MAX)
                        } else {
                            v
                        };
                        if let Some(p) = out.get_mut(g >> shift) {
                            p.push((u32::try_from(g & (per - 1)).unwrap_or(0), payload));
                        }
                    });
                    at = at.saturating_add(len);
                }
            },
        )?;
        let routed: Vec<Routed> = routed.into_iter().map(|(r, _)| r).collect();
        // phase 2: one partition at a time per worker
        let next = AtomicUsize::new(0);
        let ok: Vec<bool> = pool::map(threads.min(parts), |_| {
            loop {
                let p = next.fetch_add(1, Ordering::Relaxed);
                if p >= parts {
                    return true;
                }
                let Some(Ok(mut slot)) = sinks.get(p).map(|m| m.lock()) else {
                    return false;
                };
                let sink = slot.get_or_insert_with(|| {
                    let lo = p.saturating_mul(per);
                    make(per.min(groups.saturating_sub(lo)))
                });
                for w in &routed {
                    for (g, payload) in w.get(p).map_or(&[][..], Vec::as_slice) {
                        if payload_is_row {
                            sink.add(*g as usize, 0, *payload as usize);
                        } else {
                            sink.add(*g as usize, *payload, 0);
                        }
                    }
                }
            }
        })?;
        if ok.iter().any(|o| !o) {
            return None;
        }
        lo_row = hi_row;
        if lo_row < sel.rows
            && let Ok(mut s) = spare.lock()
        {
            for mut r in routed {
                r.iter_mut().for_each(Vec::clear);
                s.push(r);
            }
        }
    }
    let mut all = Vec::with_capacity(parts);
    for (p, m) in sinks.into_iter().enumerate() {
        all.push(m.into_inner().ok()?.unwrap_or_else(|| {
            let lo = p.saturating_mul(per);
            make(per.min(groups.saturating_sub(lo)))
        }));
    }
    if all.is_empty() {
        return Some(make(0));
    }
    let others = all.split_off(1);
    let mut out = all.pop()?;
    out.append(others);
    Some(out)
}

/// Threads a scan of `rows` rows may use when each worker's sink holds `sink_bytes`:
/// `BICRAFT_SCAN_THREADS` when set, else the machine's parallelism, fewer when the sinks would
/// not fit in the budget, one for small scans.
pub fn threads_for(rows: usize, sink_bytes: usize) -> usize {
    if too_small(rows) {
        return 1;
    }
    let max = configured_threads();
    let by_memory = SINK_BUDGET
        .get()
        .checked_div(sink_bytes.max(1))
        .unwrap_or(1)
        .max(1);
    // a worker is worth waking for `rows_per_thread()` rows, and when its rows outweigh the cost of
    // clearing its sink and merging it (a row takes as long as some 8 bytes of sink: new memory is
    // most of it, and the sinks are merged by all the workers)
    let by_rows = (rows / rows_per_thread()).max(1);
    let by_merge = rows
        .saturating_mul(SINK_BYTES_PER_ROW.get())
        .checked_div(sink_bytes)
        .unwrap_or(usize::MAX)
        .max(1);
    max.min(by_memory).min(by_rows).min(by_merge).max(1)
}

thread_local! {
    /// Threads the scans started from this thread use, overriding the configuration (tests).
    static THREADS: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// Sets (or clears) the threads the scans started from this thread may use.
pub fn set_threads(n: Option<usize>) {
    THREADS.with(|t| t.set(n.map(|n| n.clamp(1, 256))));
}

/// [`set_threads`] for this thread, else `BICRAFT_SCAN_THREADS`, else the available
/// parallelism; one where the loops stay on this thread ([`pool::alone`]).
pub fn configured_threads() -> usize {
    if pool::is_alone() {
        return 1;
    }
    if let Some(n) = THREADS.with(std::cell::Cell::get) {
        return n;
    }
    pool::process_threads()
}

/// Runs `sel` grouped by `key`, feeding each selected row's group and `values` code to a sink
/// made by `make` per worker. `None`: a worker failed.
pub fn scan<S: Sink>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    threads: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    scan_in::<S, false, _>(sel, key, values, threads, 0, usize::MAX, make)
}

/// [`scan`] feeding only the groups `lo..lo + groups` (numbered from 0) when `RANGE`.
fn scan_in<S: Sink, const RANGE: bool, W: Values>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<W>,
    threads: usize,
    lo: usize,
    groups: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    match values {
        Some(v) if distinct::reads_most(sel) => v.ready(),
        Some(v) => v.ready_when_worn(),
        None => {}
    }
    let plan = Plan::new(sel, key);
    let states = morsels(
        sel.rows,
        threads,
        || (make(), Scratch::default()),
        |(sink, scr): &mut (S, Scratch), start, end| {
            let mut at = start;
            while at < end {
                pool::read(BLOCK);
                let len = (end - at).min(BLOCK);
                // (the rows of one group are counted together)
                if S::COUNTS_ROWS
                    && !plan.none
                    && let Some(g) = plan.one_group(at, at.saturating_add(len))
                {
                    let kept = match plan.filtered() {
                        true => {
                            scr.ok.resize(len, false);
                            plan.block(at, &mut scr.ok, &mut scr.preds)
                        }
                        false => len,
                    };
                    if let Some(g) = in_range::<RANGE>(g as usize, lo, groups) {
                        sink.add_rows(g, kept);
                    }
                    at = at.saturating_add(len);
                    continue;
                }
                if S::COUNTS_ROWS && !RANGE && !plan.none && plan.filtered() && !plan.keys.is_empty() {
                    counted(&plan, sink, (at, len), scr);
                    at = at.saturating_add(len);
                    continue;
                }
                if S::TAKES_BLOCKS
                    && !plan.none
                    && !plan.filtered()
                    && let Some(values) = &values
                    && let Some(g) = plan.one_group(at, at.saturating_add(len))
                {
                    if let Some(g) = in_range::<RANGE>(g as usize, lo, groups) {
                        sink.add_values(g, values.values(at, len, &mut scr.values));
                    }
                    at = at.saturating_add(len);
                    continue;
                }
                each_selected(&plan, values, at, len, scr, |row, g, v| {
                    if let Some(g) = in_range::<RANGE>(g, lo, groups) {
                        sink.add(g, v, row);
                    }
                });
                at = at.saturating_add(len);
            }
        },
    )?;
    merged(states.into_iter().map(|(s, _)| s).collect())?
}

/// [`scan`] whose result does not depend on how the rows are split among threads: each morsel
/// of [`MORSEL`] rows (always the same, whatever the threads) fills its own sink, and the sinks
/// are merged in row order. For sinks whose merge is not associative (sums of doubles): the
/// result is the same bits on 1 or 20 threads. `None`: a worker failed.
pub fn scan_ordered<S: Sink>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    threads: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    scan_ordered_in::<S, false>(sel, key, values, threads, 0, usize::MAX, make)
}

/// [`scan_ordered`] keeping only the groups `lo..lo + len` of `key`, numbered from 0 in the
/// sinks `make` gives (`docs/dev/memory-and-files.md`, "Groupings by ranges"). The morsels are the same
/// and merged in the same order, and a group's state in a morsel only depends on its own rows,
/// so each group's result is the same bits as [`scan_ordered`]'s.
pub fn scan_ordered_range<S: Sink>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    threads: usize,
    lo: usize,
    len: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    let len = len.min(key.groups().saturating_sub(lo));
    scan_ordered_in::<S, true>(sel, key, values, threads, lo, len, make)
}

fn scan_ordered_in<S: Sink, const RANGE: bool>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    values: Option<Col<'_>>,
    threads: usize,
    lo: usize,
    groups: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    let plan = Plan::new(sel, key);
    let states = morsels(
        sel.rows,
        threads,
        || (Vec::new(), Scratch::default()),
        |(done, scr): &mut (Vec<(usize, S)>, Scratch), start, end| {
            let mut sink = make();
            let mut at = start;
            while at < end {
                pool::read(BLOCK);
                let len = (end - at).min(BLOCK);
                each_selected(&plan, values, at, len, scr, |row, g, v| {
                    if let Some(g) = in_range::<RANGE>(g, lo, groups) {
                        sink.add(g, v, row);
                    }
                });
                at = at.saturating_add(len);
            }
            done.push((start, sink));
        },
    )?;
    let mut all: Vec<(usize, S)> = states.into_iter().flat_map(|(d, _)| d).collect();
    all.sort_by_key(|(start, _)| *start);
    merged(all.into_iter().map(|(_, s)| s).collect())?.or_else(|| Some(make()))
}

/// Morsels of a scan of `rows` rows (what [`scan_ordered`] keeps one sink for).
pub fn morsel_count(rows: usize) -> usize {
    rows.div_ceil(MORSEL.get()).max(1)
}

/// [`scan`] over a list of rows (`rows`, in order) instead of a selection: each listed row is fed
/// to the sink with its group and `values` code. Close rows are read a block at a time.
/// `None`: a worker failed.
pub fn scan_list<S: Sink>(
    rows: &[u32],
    key: &Key<'_>,
    values: Option<Col<'_>>,
    threads: usize,
    make: impl Fn() -> S + Sync,
) -> Option<S> {
    let all = Selection::all(usize::MAX);
    let plan = Plan::new(&all, key);
    let states = morsels(
        rows.len(),
        threads,
        || (make(), Scratch::default()),
        |(sink, scr): &mut (S, Scratch), start, end| {
            let Some(part) = rows.get(start..end) else {
                return;
            };
            for chunk in part.chunks(BLOCK) {
                pool::read(BLOCK);
                let (Some(first), Some(last)) = (chunk.iter().min(), chunk.iter().max()) else {
                    continue;
                };
                let (first, last) = (*first as usize, *last as usize);
                let window = last.saturating_sub(first).saturating_add(1);
                if last >= first && window <= BLOCK.saturating_mul(4) {
                    // ascending rows close together: decode their window once
                    let mut by_row: Vec<(usize, u32)> = Vec::with_capacity(window);
                    let mut at = first;
                    while at <= last {
                        let len = (last + 1 - at).min(BLOCK);
                        each_selected(&plan, values, at, len, scr, |_, g, v| by_row.push((g, v)));
                        at = at.saturating_add(len);
                    }
                    for r in chunk {
                        let i = (*r as usize).wrapping_sub(first);
                        let (g, v) = by_row.get(i).copied().unwrap_or((0, 0));
                        sink.add(g, v, *r as usize);
                    }
                } else {
                    for r in chunk {
                        let row = *r as usize;
                        let v = values.map_or(0, |v| v.get(row));
                        sink.add(plan.group_of(row), v, row);
                    }
                }
            }
        },
    )?;
    merged(states.into_iter().map(|(s, _)| s).collect())?
}

/// The rows of `rows` (in order) whose group `keep` marks: [`scan_list`]'s reading, in parallel
/// by chunks.
pub fn filter_list(rows: &[u32], key: &Key<'_>, keep: &[bool], threads: usize) -> Vec<u32> {
    let all_rows = Selection::all(usize::MAX);
    let plan = Plan::new(&all_rows, key);
    let plan = &plan;
    let threads = if too_small(rows.len()) { 1 } else { threads.max(1) };
    let chunk = rows.len().div_ceil(pieces(threads)).max(1);
    let one = |part: &[u32]| {
        let mut out = Vec::new();
        let mut scr = Scratch::default();
        for chunk in part.chunks(BLOCK) {
            pool::read(BLOCK);
            let (Some(first), Some(last)) = (chunk.iter().min(), chunk.iter().max()) else {
                continue;
            };
            let (first, last) = (*first as usize, *last as usize);
            let window = last.saturating_sub(first).saturating_add(1);
            if window <= BLOCK.saturating_mul(4) {
                let mut by_row: Vec<usize> = Vec::with_capacity(window);
                let mut at = first;
                while at <= last {
                    let len = (last + 1 - at).min(BLOCK);
                    each_selected(plan, None::<Col<'_>>, at, len, &mut scr, |_, g, _| by_row.push(g));
                    at = at.saturating_add(len);
                }
                for r in chunk {
                    let g = by_row
                        .get((*r as usize).wrapping_sub(first))
                        .copied()
                        .unwrap_or(usize::MAX);
                    if keep.get(g).copied().unwrap_or(false) {
                        out.push(*r);
                    }
                }
            } else {
                for r in chunk {
                    if keep.get(plan.group_of(*r as usize)).copied().unwrap_or(false) {
                        out.push(*r);
                    }
                }
            }
        }
        out
    };
    if threads == 1 {
        return one(rows);
    }
    let chunks: Vec<&[u32]> = rows.chunks(chunk).collect();
    // a failed worker: the whole list again on this thread (never a partial answer)
    pool::map(chunks.len(), |i| chunks.get(i).map_or_else(Vec::new, |p| one(p)))
        .map_or_else(|| one(rows), |parts| pool::concat(&parts))
}

/// Rows per group and the first row of each (`u32::MAX`: none).
#[derive(Debug, Clone)]
pub struct Tally {
    pub counts: Vec<u64>,
    pub first: Vec<u32>,
}

impl Tally {
    pub fn new(groups: usize) -> Self {
        Tally {
            counts: vec![0; groups],
            first: vec![u32::MAX; groups],
        }
    }
}

impl Sink for Tally {
    const NEEDS_ROW: bool = true;

    #[inline]
    fn add(&mut self, group: usize, _value: u32, row: usize) {
        if let (Some(n), Some(f)) = (self.counts.get_mut(group), self.first.get_mut(group)) {
            *n = n.wrapping_add(1);
            *f = (*f).min(u32::try_from(row).unwrap_or(u32::MAX));
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(
            &mut self.counts,
            others,
            |o| &o.counts,
            |a, b| *a = a.wrapping_add(b),
        )?;
        fold(&mut self.first, others, |o| &o.first, |a, b| *a = (*a).min(b))
    }
}

/// The selected rows as a mask (`rows` slots), filled in parallel.
pub fn mask(sel: &Selection<'_>, threads: usize) -> Vec<bool> {
    let n = sel.rows;
    let mut out = vec![false; n];
    if sel.none {
        return out;
    }
    if !sel.filtered() {
        out.fill(true);
        return out;
    }
    let threads = cheap_threads(n, threads);
    let chunk = n.div_ceil(pieces(threads)).max(1).next_multiple_of(BLOCK);
    let plan = Plan::new(sel, &Key::single());
    let sel = &plan;
    let work = |i: usize, part: &mut [bool]| {
        let start = i.saturating_mul(chunk);
        let mut bufs = Vec::new();
        for (j, b) in part.chunks_mut(BLOCK).enumerate() {
            pool::read(BLOCK);
            sel.block(start.saturating_add(j.saturating_mul(BLOCK)), b, &mut bufs);
        }
    };
    if threads == 1 {
        work(0, &mut out);
    } else if !pool::each(out.chunks_mut(chunk).collect(), work) {
        // a failed worker: the whole mask again on this thread (never a partial answer)
        work(0, &mut out);
    }
    out
}

/// Calls `f` with the codes of `cols` in each selected row, in the order of the rows.
pub fn each_tuple(sel: &Selection<'_>, cols: &[Col<'_>], mut f: impl FnMut(&[u32])) {
    let plan = Plan::new(sel, &Key::single());
    if plan.none {
        return;
    }
    let mut scr = Scratch::default();
    let mut read: Vec<Vec<u32>> = vec![Vec::new(); cols.len()];
    let mut tuple = vec![0u32; cols.len()];
    for start in (0..sel.rows).step_by(BLOCK) {
        pool::read(BLOCK);
        let len = BLOCK.min(sel.rows.saturating_sub(start));
        scr.ok.resize(len, false);
        let kept = match plan.filtered() {
            true => plan.block(start, &mut scr.ok, &mut scr.preds),
            false => len,
        };
        if kept == len {
            scr.rows.clear();
            scr.rows.extend((0u32..).take(len));
        } else {
            list_rows(&scr.ok, kept, &mut scr.rows);
        }
        if scr.rows.is_empty() {
            continue;
        }
        for (c, buf) in cols.iter().zip(&mut read) {
            c.gather(start, len, &scr.rows, buf);
        }
        for i in 0..scr.rows.len() {
            for (o, buf) in tuple.iter_mut().zip(&read) {
                *o = buf.get(i).copied().unwrap_or(0);
            }
            f(&tuple);
        }
    }
}

/// The selected rows, in order, filled in parallel.
pub fn rows(sel: &Selection<'_>, threads: usize) -> Vec<u32> {
    let n = sel.rows;
    if sel.none {
        return Vec::new();
    }
    if !sel.filtered() {
        return (0..n).filter_map(|r| u32::try_from(r).ok()).collect();
    }
    let threads = cheap_threads(n, threads);
    let chunk = n.div_ceil(pieces(threads)).max(1).next_multiple_of(BLOCK);
    let starts: Vec<usize> = (0..n).step_by(chunk).collect();
    let plan = Plan::new(sel, &Key::single());
    let sel = &plan;
    let one = |start: usize| {
        let end = start.saturating_add(chunk).min(n);
        let mut out = Vec::new();
        let mut ok = vec![false; BLOCK];
        let (mut bufs, mut listed) = (Vec::new(), Vec::new());
        let mut at = start;
        while at < end {
            pool::read(BLOCK);
            let len = (end - at).min(BLOCK);
            ok.resize(len, false);
            let kept = sel.block(at, &mut ok, &mut bufs);
            if kept > 0 {
                list_rows(&ok, kept, &mut listed);
                // (the numbers of the rows fit in 32 bits, as the list's do)
                let from = u32::try_from(at).unwrap_or(u32::MAX);
                out.extend(listed.iter().map(|r| from.saturating_add(*r)));
            }
            at = at.saturating_add(len);
        }
        out
    };
    let serial = || starts.iter().flat_map(|s| one(*s)).collect::<Vec<u32>>();
    if threads == 1 {
        return serial();
    }
    // a failed worker: every chunk again on this thread (never a partial answer)
    pool::map(starts.len(), |i| starts.get(i).map_or_else(Vec::new, |s| one(*s)))
        .map_or_else(serial, |parts| pool::concat(&parts))
}

/// `block(state, first row, rows, len)` of each block of `len` rows that keeps some: the rows it keeps, as
/// offsets from the first one, ascending. One state for each piece of the table a thread takes; they are
/// returned in the order of the rows. `None`: a worker failed.
pub fn kept_blocks<T: Default + Send>(
    sel: &Selection<'_>,
    threads: usize,
    block: impl Fn(&mut T, usize, &[u32], usize) + Sync,
) -> Option<Vec<T>> {
    let n = sel.rows;
    if sel.none {
        return Some(Vec::new());
    }
    let threads = cheap_threads(n, threads);
    let chunk = n.div_ceil(pieces(threads)).max(1).next_multiple_of(BLOCK);
    let plan = Plan::new(sel, &Key::single());
    let one = |i: usize| {
        let start = i.saturating_mul(chunk);
        let end = start.saturating_add(chunk).min(n);
        let mut state = T::default();
        let mut ok = vec![false; BLOCK];
        let (mut bufs, mut listed) = (Vec::new(), Vec::new());
        for at in (start..end).step_by(BLOCK) {
            pool::read(BLOCK);
            let len = (end - at).min(BLOCK);
            ok.resize(len, false);
            let kept = plan.block(at, &mut ok, &mut bufs);
            if kept > 0 {
                list_rows(&ok, kept, &mut listed);
                block(&mut state, at, &listed, len);
            }
        }
        state
    };
    let pieces = n.div_ceil(chunk);
    match threads {
        1 => Some((0..pieces).map(one).collect()),
        _ => pool::map(pieces, one),
    }
}

/// The first selected row of each group (`u32::MAX`: none), to list the groups in the order
/// their rows come (first seen first).
#[derive(Debug, Clone)]
pub struct FirstRow(pub Vec<u32>);

impl FirstRow {
    pub fn new(groups: usize) -> Self {
        FirstRow(vec![u32::MAX; groups])
    }
}

impl Sink for FirstRow {
    const NEEDS_ROW: bool = true;

    #[inline]
    fn add(&mut self, group: usize, _value: u32, row: usize) {
        if let Some(f) = self.0.get_mut(group) {
            *f = (*f).min(u32::try_from(row).unwrap_or(u32::MAX));
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.0, others, |o| &o.0, |a, b| *a = (*a).min(b))
    }
}

impl Ranged for FirstRow {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.0, &others, |o| &o.0);
    }
}

impl Ranged for Tally {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.counts, &others, |o| &o.counts);
        join(&mut self.first, &others, |o| &o.first);
    }
}

impl Ranged for Counts {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.0, &others, |o| &o.0);
    }
}

impl Ranged for BlankCounts {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.nonblank, &others, |o| &o.nonblank);
        join(&mut self.blank, &others, |o| &o.blank);
    }
}

impl Ranged for Histogram {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.counts, &others, |o| &o.counts);
    }
}

impl Ranged for IntSums<'_> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.sums, &others, |o| &o.sums);
        join(&mut self.counts, &others, |o| &o.counts);
    }
}

impl Ranged for FloatSums<'_> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.sums, &others, |o| &o.sums);
        join(&mut self.comp, &others, |o| &o.comp);
        join(&mut self.counts, &others, |o| &o.counts);
    }
}

impl Ranged for Ranks<'_> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.min, &others, |o| &o.min);
        join(&mut self.max, &others, |o| &o.max);
        join(&mut self.seen, &others, |o| &o.seen);
    }
}

impl Ranged for Distinct {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.bits, &others, |o| &o.bits);
    }
}

/// Row counts per group.
#[derive(Debug, Clone)]
pub struct Counts(pub Vec<u64>);

impl Counts {
    pub fn new(groups: usize) -> Self {
        Counts(vec![0; groups])
    }
}

impl Sink for Counts {
    const COUNTS_ROWS: bool = true;

    fn add_rows(&mut self, group: usize, rows: usize) {
        if let Some(c) = self.0.get_mut(group) {
            *c = c.wrapping_add(rows as u64);
        }
    }

    fn add_marked(&mut self, groups: &[u32], ok: &[bool]) {
        // (rows that follow each other are often of one group, whose count waits for the one before: four in turn)
        const TURNS: usize = 4;
        const FEW: usize = 64;
        if self.0.len() > FEW {
            for (g, k) in groups.iter().zip(ok) {
                if let Some(n) = self.0.get_mut(*g as usize) {
                    *n = n.wrapping_add(u64::from(*k));
                }
            }
            return;
        }
        let mut few = [[0u32; TURNS]; FEW];
        for (g, k) in groups.chunks(TURNS).zip(ok.chunks(TURNS)) {
            for (turn, (g, k)) in g.iter().zip(k).enumerate() {
                if let Some(n) = few.get_mut(*g as usize).and_then(|n| n.get_mut(turn)) {
                    *n = n.wrapping_add(u32::from(*k));
                }
            }
        }
        for (n, few) in self.0.iter_mut().zip(&few) {
            *n = n.wrapping_add(few.iter().map(|k| u64::from(*k)).sum());
        }
    }

    #[inline]
    fn add(&mut self, group: usize, _value: u32, _row: usize) {
        if let Some(n) = self.0.get_mut(group) {
            *n = n.wrapping_add(1);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.0, others, |o| &o.0, |a, b| *a = a.wrapping_add(b))
    }
}

/// Rows per group with a non-blank code (`nonblank`) and with the blank code 0 (`blank`).
#[derive(Debug, Clone)]
pub struct BlankCounts {
    pub nonblank: Vec<u64>,
    pub blank: Vec<u64>,
}

impl BlankCounts {
    pub fn new(groups: usize) -> Self {
        BlankCounts {
            nonblank: vec![0; groups],
            blank: vec![0; groups],
        }
    }
}

impl Sink for BlankCounts {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        let v = if value == 0 {
            &mut self.blank
        } else {
            &mut self.nonblank
        };
        if let Some(n) = v.get_mut(group) {
            *n = n.wrapping_add(1);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(
            &mut self.nonblank,
            others,
            |o| &o.nonblank,
            |a, b| *a = a.wrapping_add(b),
        )?;
        fold(
            &mut self.blank,
            others,
            |o| &o.blank,
            |a, b| *a = a.wrapping_add(b),
        )
    }
}

/// Rows per (group, code): `counts[group × card + code]`.
#[derive(Debug, Clone)]
pub struct Histogram {
    pub card: usize,
    pub counts: Vec<u64>,
}

impl Histogram {
    /// `None` when `groups × card` is over `max` slots.
    pub fn new(groups: usize, card: usize, max: usize) -> Option<Self> {
        let slots = groups.checked_mul(card.max(1)).filter(|s| *s <= max)?;
        Some(Histogram {
            card: card.max(1),
            counts: vec![0; slots],
        })
    }

    /// No group (the start of a range-split scan's result).
    pub fn empty(card: usize) -> Self {
        Histogram {
            card: card.max(1),
            counts: Vec::new(),
        }
    }

    /// The counts of one group, by code.
    pub fn group(&self, g: usize) -> &[u64] {
        let start = g.saturating_mul(self.card);
        self.counts
            .get(start..start.saturating_add(self.card))
            .unwrap_or(&[])
    }
}

impl Sink for Histogram {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        let at = group
            .wrapping_mul(self.card)
            .wrapping_add((value as usize).min(self.card.saturating_sub(1)));
        if let Some(n) = self.counts.get_mut(at) {
            *n = n.wrapping_add(1);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(
            &mut self.counts,
            others,
            |o| &o.counts,
            |a, b| *a = a.wrapping_add(b),
        )
    }
}

/// Exact sums of integer values (`per_code[code]`, `None`: blank) and their counts per group.
#[derive(Debug, Clone)]
pub struct IntSums<'a> {
    pub per_code: &'a [Option<i64>],
    pub sums: Vec<i128>,
    pub counts: Vec<u64>,
}

impl<'a> IntSums<'a> {
    pub fn new(groups: usize, per_code: &'a [Option<i64>]) -> Self {
        IntSums {
            per_code,
            sums: vec![0; groups],
            counts: vec![0; groups],
        }
    }
}

impl Sink for IntSums<'_> {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        if let Some(Some(x)) = self.per_code.get(value as usize)
            && let (Some(s), Some(n)) = (self.sums.get_mut(group), self.counts.get_mut(group))
        {
            *s = s.saturating_add(i128::from(*x));
            *n = n.wrapping_add(1);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(
            &mut self.sums,
            others,
            |o| &o.sums,
            |a, b| *a = a.saturating_add(b),
        )?;
        fold(
            &mut self.counts,
            others,
            |o| &o.counts,
            |a, b| *a = a.wrapping_add(b),
        )
    }
}

/// Compensated (Neumaier) sums of double values and their counts per group.
#[derive(Debug, Clone)]
pub struct FloatSums<'a> {
    pub per_code: &'a [Option<f64>],
    pub sums: Vec<f64>,
    pub comp: Vec<f64>,
    pub counts: Vec<u64>,
}

impl<'a> FloatSums<'a> {
    pub fn new(groups: usize, per_code: &'a [Option<f64>]) -> Self {
        FloatSums {
            per_code,
            sums: vec![0.0; groups],
            comp: vec![0.0; groups],
            counts: vec![0; groups],
        }
    }

    /// The sum of one group.
    pub fn total(&self, g: usize) -> f64 {
        let at = |v: &[f64]| v.get(g).copied().unwrap_or(0.0);
        compensated(at(&self.sums), at(&self.comp))
    }
}

/// One step of Neumaier's compensated summation: `sum + comp` is the running total.
pub fn neumaier(sum: &mut f64, comp: &mut f64, x: f64) {
    let t = *sum + x;
    if sum.abs() >= x.abs() {
        *comp += (*sum - t) + x;
    } else {
        *comp += (x - t) + *sum;
    }
    *sum = t;
}

/// The total [`neumaier`]'s steps gave: past the largest double it is the infinity (or NaN) that
/// adding the values gives, which has no error to correct (`comp` is then infinity minus itself).
pub fn compensated(sum: f64, comp: f64) -> f64 {
    if sum.is_finite() { sum + comp } else { sum }
}

impl Sink for FloatSums<'_> {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        if let Some(Some(x)) = self.per_code.get(value as usize)
            && let (Some(s), Some(c), Some(n)) = (
                self.sums.get_mut(group),
                self.comp.get_mut(group),
                self.counts.get_mut(group),
            )
        {
            neumaier(s, c, *x);
            *n = n.wrapping_add(1);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        let part = |from: usize, (sums, comp): (&mut [f64], &mut [f64])| {
            for o in others {
                let of = o.sums.iter().zip(&o.comp).skip(from);
                for ((s, c), (os, oc)) in sums.iter_mut().zip(comp.iter_mut()).zip(of) {
                    neumaier(s, c, *os);
                    *c += oc;
                }
            }
        };
        pool::parts_of_two(&mut self.sums, &mut self.comp, others.len(), part)?;
        fold(
            &mut self.counts,
            others,
            |o| &o.counts,
            |a, b| *a = a.wrapping_add(b),
        )
    }
}

/// Lowest and highest rank (`rank[code]`) of the non-blank codes per group; `u32::MAX` / 0
/// with `seen` false when the group has none.
#[derive(Debug, Clone)]
pub struct Ranks<'a> {
    pub rank: &'a [u32],
    pub min: Vec<u32>,
    pub max: Vec<u32>,
    pub seen: Vec<bool>,
}

impl<'a> Ranks<'a> {
    pub fn new(groups: usize, rank: &'a [u32]) -> Self {
        Ranks {
            rank,
            min: vec![u32::MAX; groups],
            max: vec![0; groups],
            seen: vec![false; groups],
        }
    }
}

impl Sink for Ranks<'_> {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        if value == 0 {
            return;
        }
        let r = self.rank.get(value as usize).copied().unwrap_or(0);
        if let (Some(lo), Some(hi), Some(s)) = (
            self.min.get_mut(group),
            self.max.get_mut(group),
            self.seen.get_mut(group),
        ) {
            *lo = (*lo).min(r);
            *hi = (*hi).max(r);
            *s = true;
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.min, others, |o| &o.min, |a, b| *a = (*a).min(b))?;
        fold(&mut self.max, others, |o| &o.max, |a, b| *a = (*a).max(b))?;
        fold(&mut self.seen, others, |o| &o.seen, |a, b| *a |= b)
    }
}

/// [`SparseDistinct::count_union`] marks a bitmap from one code per this many of the column's: the
/// bitmap took 1/2 to 1/5 of the sort's time there, over columns of 20,000 to 100,000,000 codes in
/// 2 and 30 groups, and as long as the sort at one code per 256 to 512 (docs/history/benchmarks-log.md).
const BITMAP_UNION: Seam = Seam::new("scan::BITMAP_UNION", 128);

/// Distinct codes per group, sorted: group `g`'s are `codes[offsets[g]..offsets[g + 1]]`. The state of
/// a distinct count whose groups are too many for a bitmap each ([`distinct_lists`]): its size
/// follows the codes met, not groups × codes.
#[derive(Debug, Clone)]
pub struct SparseDistinct {
    pub card: usize,
    pub offsets: Vec<usize>,
    pub codes: Vec<u32>,
    /// Whether they are a compressed column's data ids ([`distinct_lists`]) and not its codes: 0 is the
    /// blank all the same.
    pub ids: bool,
}

impl SparseDistinct {
    /// Lists of data ids: those out of `held` (no id of a value) become the blank, 0, once in a group.
    fn blank_first(&mut self, held: &[u64]) {
        self.ids = true;
        let is_held = |id: u32| {
            let word = held.get((id / 64) as usize);
            word.is_some_and(|w| (w >> (id % 64)) & 1 != 0)
        };
        let parts: Vec<&[u32]> = self.codes.chunks(MORSEL.get()).collect();
        let all = pool::map(parts.len(), |i| {
            parts.get(i).is_some_and(|ids| ids.iter().all(|id| is_held(*id)))
        });
        if all.is_some_and(|all| all.into_iter().all(|x| x)) {
            return;
        }
        let mut codes = Vec::with_capacity(self.codes.len());
        let mut from = 0usize;
        for end in self.offsets.iter_mut().skip(1) {
            let ids = self.codes.get(from..*end).unwrap_or(&[]);
            from = *end;
            // (id 0 is not held)
            if ids.iter().any(|id| !is_held(*id)) {
                codes.push(0);
            }
            codes.extend(ids.iter().copied().filter(|id| is_held(*id)));
            *end = codes.len();
        }
        self.codes = codes;
    }

    /// Group `g`'s codes, ascending; `lut`: the code of each data id.
    pub fn codes_of(&self, g: usize, lut: Option<&[u32]>) -> Vec<u32> {
        let mut codes = self.group(g).to_vec();
        if self.ids {
            let lut = lut.unwrap_or(&[]);
            for c in &mut codes {
                *c = lut.get(*c as usize).copied().unwrap_or(0);
            }
            codes.sort_unstable();
        }
        codes
    }

    pub fn groups(&self) -> usize {
        self.offsets.len().saturating_sub(1)
    }

    /// Group `g`'s codes (sorted).
    pub fn group(&self, g: usize) -> &[u32] {
        let (Some(a), Some(b)) = (self.offsets.get(g), self.offsets.get(g.saturating_add(1))) else {
            return &[];
        };
        self.codes.get(*a..*b).unwrap_or(&[])
    }

    /// (distinct codes, whether the blank code 0 is among them) of one group, as
    /// [`Distinct::count`].
    pub fn count(&self, g: usize) -> (u64, bool) {
        let c = self.group(g);
        (c.len() as u64, c.first() == Some(&0))
    }

    /// [`SparseDistinct::count`] of the union of several groups: the groups' codes marked in a
    /// bitmap of `card` bits when they are many enough for it to win ([`BITMAP_UNION`]) and it is
    /// within `max_bytes`, else sorted together.
    pub fn count_union(&self, groups: &[usize], max_bytes: usize) -> (u64, bool) {
        let codes = groups
            .iter()
            .map(|g| self.group(*g).len())
            .fold(0, usize::saturating_add);
        let words = self.card.div_ceil(64);
        if codes.saturating_mul(BITMAP_UNION.get()) >= self.card
            && words.saturating_mul(8) <= max_bytes
            && let Some(n) = self.count_marked(groups, words)
        {
            return n;
        }
        self.count_sorted(groups)
    }

    /// [`SparseDistinct::count_union`] by a bitmap of `words` words; `None`: a code past it.
    fn count_marked(&self, groups: &[usize], words: usize) -> Option<(u64, bool)> {
        let mut bits = vec![0u64; words];
        for g in groups {
            for c in self.group(*g) {
                *bits.get_mut((*c / 64) as usize)? |= 1u64 << (*c % 64);
            }
        }
        let n = bits.iter().map(|w| u64::from(w.count_ones())).sum();
        Some((n, bits.first().is_some_and(|w| w & 1 == 1)))
    }

    /// [`SparseDistinct::count_union`] by sorting the groups' codes together.
    fn count_sorted(&self, groups: &[usize]) -> (u64, bool) {
        let mut all: Vec<u32> = groups
            .iter()
            .flat_map(|g| self.group(*g).iter().copied())
            .collect();
        all.sort_unstable();
        all.dedup();
        (all.len() as u64, all.first() == Some(&0))
    }

    /// The groups merged by `map` (fine group → coarse group) into `coarse` groups.
    pub fn coarsen(&self, map: &[usize], coarse: usize) -> Option<SparseDistinct> {
        let mut pairs = Vec::with_capacity(self.codes.len());
        for f in 0..self.groups() {
            let g = *map.get(f)?;
            if g >= coarse {
                return None;
            }
            let g = u32::try_from(g).ok()?;
            pairs.extend(self.group(f).iter().map(|c| (g, *c)));
        }
        let mut out = distinct::lists_from(pairs, coarse, self.card);
        out.ids = self.ids;
        Some(out)
    }

    pub fn bytes(&self) -> usize {
        self.codes
            .len()
            .saturating_mul(4)
            .saturating_add(self.offsets.len().saturating_mul(8))
    }
}

/// The distinct codes of each group, as a bitmap of `card` bits per group.
#[derive(Debug, Clone)]
pub struct Distinct {
    pub card: usize,
    words: usize,
    pub bits: Vec<u64>,
    /// Whether the bits are a compressed column's data ids ([`distinct_bits`]) and not its codes: bit
    /// 0 is the blank all the same.
    pub ids: bool,
    /// The count of each group, once several were asked for ([`Distinct::count`]).
    counted: distinct::Counted,
}

impl Distinct {
    /// `None` when the bitmaps would be over `max_bytes`.
    pub fn new(groups: usize, card: usize, max_bytes: usize) -> Option<Self> {
        let words = card.max(1).div_ceil(64);
        let total = groups.checked_mul(words)?;
        if total.checked_mul(8)? > max_bytes {
            return None;
        }
        Some(Distinct {
            card: card.max(1),
            words,
            bits: vec![0; total],
            ids: false,
            counted: Default::default(),
        })
    }

    /// No group (the start of a range-split scan's result).
    pub fn empty(card: usize) -> Self {
        Distinct {
            card: card.max(1),
            words: card.max(1).div_ceil(64),
            bits: Vec::new(),
            ids: false,
            counted: Default::default(),
        }
    }

    /// Words of one group's bitmap.
    pub fn words(&self) -> usize {
        self.words
    }

    /// Bitmaps of data ids: those out of `held` (no id of a value) become the blank, bit 0.
    fn blank_first(&mut self, held: &[u64]) {
        // (the first word and the last, when the ids follow one another)
        let some: Vec<(usize, u64)> = (0..self.words)
            .map(|at| (at, held.get(at).copied().unwrap_or(0)))
            .filter(|(_, h)| *h != u64::MAX)
            .collect();
        for group in self.bits.chunks_mut(self.words.max(1)) {
            let mut blank = 0u64;
            for (at, h) in &some {
                if let Some(w) = group.get_mut(*at) {
                    blank |= *w & !h;
                    *w &= h;
                }
            }
            if blank != 0
                && let Some(w) = group.first_mut()
            {
                *w |= 1;
            }
        }
        self.ids = true;
    }

    /// The same values as bitmaps of codes, of which the column has `card`; `lut`: the code of each
    /// data id.
    pub fn by_code(self, lut: &[u32], card: usize) -> Distinct {
        if !self.ids {
            return self;
        }
        let mut out = Distinct::empty(card);
        for group in self.bits.chunks(self.words.max(1)) {
            let first = out.bits.len();
            out.bits.resize(first.saturating_add(out.words), 0);
            let codes = out.bits.get_mut(first..).unwrap_or(&mut []);
            for (at, w) in group.iter().enumerate() {
                let mut w = *w;
                while w != 0 {
                    let id = at * 64 + w.trailing_zeros() as usize;
                    let code = lut.get(id).copied().unwrap_or(0);
                    if let Some(c) = codes.get_mut((code / 64) as usize) {
                        *c |= 1 << (code % 64);
                    }
                    w &= w - 1;
                }
            }
        }
        out
    }

    /// The groups that hold each code, as bits: the bitmaps read across. `None`: more than 64 groups.
    pub fn groups_of_codes(&self) -> Option<Vec<u64>> {
        if self.bits.len() > self.words.saturating_mul(64) {
            return None;
        }
        Some(pool::filled(self.card, |from, out| {
            // (the parts of a table start at whole words)
            for (at, out) in (from / 64..).zip(out.chunks_mut(64)) {
                let mut square = [0u64; 64];
                for (row, group) in square.iter_mut().zip(self.bits.chunks(self.words.max(1))) {
                    *row = group.get(at).copied().unwrap_or(0);
                }
                flip(&mut square);
                out.iter_mut().zip(square).for_each(|(o, x)| *o = x);
            }
        }))
    }

    /// (distinct codes, whether the blank code 0 is among them) of one group. Its bits are not to
    /// change afterwards: past a few groups, all are counted at once.
    pub fn count(&self, g: usize) -> (u64, bool) {
        let w = self.group(g);
        let n = match self.counted.all(self) {
            Some(all) => u64::from(all.get(g).copied().unwrap_or(0)),
            None => distinct::ones(w),
        };
        (n, w.first().is_some_and(|x| x & 1 == 1))
    }

    /// The bitmap of group `g`.
    fn group(&self, g: usize) -> &[u64] {
        let start = g.saturating_mul(self.words);
        let end = start.saturating_add(self.words);
        self.bits.get(start..end).unwrap_or(&[])
    }

    /// [`Distinct::count`] of the union of several groups.
    pub fn count_union(&self, groups: &[usize]) -> (u64, bool) {
        let mut acc = vec![0u64; self.words];
        for g in groups {
            distinct::add_bits(&mut acc, self.group(*g));
        }
        (distinct::ones(&acc), acc.first().is_some_and(|x| x & 1 == 1))
    }
}

/// Bit `j` of word `i` goes to bit `i` of word `j`: halves of squares of 64, 32, … 2 bits exchanged.
fn flip(square: &mut [u64; 64]) {
    let (mut half, mut low) = (32usize, u64::MAX >> 32);
    while half > 0 {
        for pair in square.chunks_mut(2 * half) {
            let (a, b) = pair.split_at_mut(half);
            for (x, y) in a.iter_mut().zip(b) {
                let t = ((*x >> half) ^ *y) & low;
                *x ^= t << half;
                *y ^= t;
            }
        }
        half /= 2;
        low ^= low << half;
    }
}

impl Sink for Distinct {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        let v = (value as usize).min(self.card.saturating_sub(1));
        let at = group.wrapping_mul(self.words).wrapping_add(v / 64);
        if let Some(w) = self.bits.get_mut(at) {
            *w |= 1u64 << (v % 64);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.bits, others, |o| &o.bits, |a, b| *a |= b)
    }
}

#[cfg(test)]
mod filters_micro;
#[cfg(test)]
mod groups_tests;
#[cfg(test)]
mod kernel_tests;
#[cfg(test)]
mod seams_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod widths_tests;
