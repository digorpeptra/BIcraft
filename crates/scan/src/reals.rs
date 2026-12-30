//! Sums of a column of doubles by group, without an error ([`exact`](crate::exact)): each value is a whole
//! multiple of the column's [`Grid`], added in 128 bits, so that the workers take the rows in any order and
//! the groups of one scan add up to those of another (`docs/storage-engine.md`, "Sums of doubles"; G772).
//!
//! The values are read from a table by code or, for a column with nearly as many values as rows, whose table
//! no cache holds, as one number a row in the order of the rows ([`RealValues`]).
//!
//! Role: aggregate number (fast-path)

use crate::exact::{Cut, Grid, RealSum};
use crate::wide::wide;
use crate::{
    Added, BLOCK, Col, Histogram, Key, Plan, Ranged, Scratch, Selection, Sink, Sums, configured_threads,
    fold, join, list_rows, morsels, per_worker, pool, scan_groups_range, scan_groups_within, threads_for,
    too_small,
};
use bicraft_env::seams::Seam;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

/// A row without a value: the zero a sum does not see. A value of -0 is held as 0.
const BLANK: f64 = -0.0;

/// The values of a column of doubles, all on one [`Grid`] that holds the sum of its rows.
#[derive(Debug, Clone)]
pub struct RealValues {
    grid: Grid,
    held: Held,
}

#[derive(Debug, Clone)]
enum Held {
    /// By code.
    Codes(Vec<f64>),
    /// By row; `false`: some -0 was made 0.
    Rows(Vec<f64>, bool),
}

impl RealValues {
    /// What a row without a number holds.
    pub const NONE: f64 = BLANK;

    /// The grid of a column of `rows` rows whose values are `by_code` (`None`: a blank), when the sum of all of
    /// them holds on it.
    pub fn grid(by_code: &[Option<f64>], rows: usize) -> Option<Grid> {
        const SHARE: Seam = Seam::new("scan::reals::SHARE", 1 << 14).of(2048);
        let shares = pool::map(by_code.len().div_ceil(SHARE.get()), |i| {
            let from = i.saturating_mul(SHARE.get());
            let of = by_code.get(from..from.saturating_add(SHARE.get()).min(by_code.len()));
            Grid::of(of.unwrap_or(&[]).iter().flatten().copied())
        })?;
        let grid = shares.into_iter().try_fold(Grid::NONE, |a, b| Some(a.with(b?)))?;
        grid.holds(rows).then_some(grid)
    }

    /// Whether a column of `rows` rows and `codes` codes is better read by row: its table by code would be too
    /// large for a core's cache, and not much smaller than a number for each row.
    pub fn by_row(rows: usize, codes: usize) -> bool {
        codes > 1 << 16 && codes >= rows / 32
    }

    /// The values by code.
    pub fn of_codes(grid: Grid, by_code: &[Option<f64>]) -> RealValues {
        RealValues {
            grid,
            held: Held::Codes(pool::table(by_code.len(), |code| held(by_code, code))),
        }
    }

    /// The value of each of the rows of `codes`. `None`: a worker failed.
    pub fn of_rows(grid: Grid, by_code: &[Option<f64>], codes: Col<'_>) -> Option<RealValues> {
        const SHARE: Seam = Seam::new("scan::reals::SHARE", 1 << 16).of(2048);
        let same = !by_code.iter().flatten().any(|x| x.to_bits() == BLANK.to_bits());
        let mut rows = vec![BLANK; codes.len()];
        let done = pool::each(rows.chunks_mut(SHARE.get()).collect(), |i, out: &mut [f64]| {
            let mut unpacked = Vec::new();
            for (k, out) in out.chunks_mut(BLOCK).enumerate() {
                pool::read(BLOCK);
                let from = i
                    .saturating_mul(SHARE.get())
                    .saturating_add(k.saturating_mul(BLOCK));
                let codes = codes.block(from, out.len(), &mut unpacked);
                for (x, code) in out.iter_mut().zip(codes) {
                    *x = held(by_code, *code as usize);
                }
            }
        });
        done.then_some(RealValues {
            grid,
            held: Held::Rows(rows, same),
        })
    }

    /// The values of `rows` rows, those from a row on put in a block by `read`, [`Added::NO_REAL`] for a blank, and whether some
    /// row has none. `None`: one is infinite or no number, their sum holds on no grid, or a worker failed.
    pub fn of_read(rows: usize, read: impl Fn(usize, &mut [f64]) + Sync) -> Option<(RealValues, bool)> {
        const SHARE: Seam = Seam::new("scan::reals::SHARE", 1 << 16).of(2048);
        let mut held = vec![BLANK; rows];
        let mut grids = vec![Some(Grid::NONE); rows.div_ceil(SHARE.get())];
        let (minus, blank) = (AtomicBool::new(false), AtomicBool::new(false));
        let shares: Vec<_> = held.chunks_mut(SHARE.get()).zip(&mut grids).collect();
        let done = pool::each(shares, |i, (out, grid): (&mut [f64], &mut Option<Grid>)| {
            for (k, out) in out.chunks_mut(BLOCK).enumerate() {
                pool::read(BLOCK);
                let from = i
                    .saturating_mul(SHARE.get())
                    .saturating_add(k.saturating_mul(BLOCK));
                read(from, out);
                let (mut none, mut less) = (false, false);
                for x in out.iter_mut() {
                    let bits = x.to_bits();
                    (none, less) = (none | (bits == Added::NO_REAL), less | (bits == BLANK.to_bits()));
                    // (-0 + 0 is 0)
                    *x = if bits == Added::NO_REAL { BLANK } else { *x + 0.0 };
                }
                if none {
                    blank.store(true, Relaxed);
                }
                if less {
                    minus.store(true, Relaxed);
                }
                let own = Grid::of(out.iter().copied());
                *grid = grid.zip(own).map(|(a, b)| a.with(b));
                if grid.is_none() {
                    return;
                }
            }
        });
        let grid = grids
            .into_iter()
            .try_fold(Grid::NONE, |all, own| Some(all.with(own?)))?;
        let same = !minus.into_inner();
        let held = Held::Rows(held, same);
        (done && grid.holds(rows)).then_some((RealValues { grid, held }, blank.into_inner()))
    }

    pub fn grid_of(&self) -> Grid {
        self.grid
    }

    /// The number of each row ([`RealValues::present`]); empty when they are held by code.
    pub fn by_rows(&self) -> &[f64] {
        match &self.held {
            Held::Rows(v, _) => v,
            Held::Codes(_) => &[],
        }
    }

    /// The numbers by code, when they are held so.
    pub fn by_codes(&self) -> Option<&[f64]> {
        match &self.held {
            Held::Codes(v) => Some(v),
            Held::Rows(..) => None,
        }
    }

    /// Whether [`RealValues::by_rows`] has the column's own numbers, the sign of their zeros included.
    pub fn keeps_every_row(&self) -> bool {
        matches!(self.held, Held::Rows(_, true))
    }

    /// Whether a sum of them can be made in words of 64 bits ([`crate::Added::on_grid`]).
    pub fn adds_in_words(&self) -> bool {
        self.grid.cut().is_some()
    }

    /// Whether every value is under 2^`bits`.
    pub fn under(&self, bits: i32) -> bool {
        self.grid.under(bits)
    }

    /// Whether every value is a whole number.
    pub fn wholes(&self) -> bool {
        self.grid.unit() >= 0
    }

    /// A power of two no value's magnitude is past.
    pub fn most(&self) -> f64 {
        self.grid.most()
    }

    /// The number of a row, when it has one.
    #[inline]
    pub fn present(x: f64) -> Option<f64> {
        (x.to_bits() != BLANK.to_bits()).then_some(x)
    }

    pub fn bytes(&self) -> usize {
        match &self.held {
            Held::Codes(v) | Held::Rows(v, _) => v.len().saturating_mul(8),
        }
    }
}

/// The value of a code as it is held.
fn held(by_code: &[Option<f64>], code: usize) -> f64 {
    // (-0 + 0 is 0)
    by_code.get(code).copied().flatten().map_or(BLANK, |x| x + 0.0)
}

/// The sums by group of values read by code.
struct Coded<'a> {
    of: &'a [f64],
    grid: Grid,
    sums: Vec<(i128, u64)>,
}

/// The sums by group of values read by row.
struct ByRow<'a> {
    of: &'a [f64],
    grid: Grid,
    sums: Vec<(i128, u64)>,
}

#[inline(always)]
fn add(sums: &mut [(i128, u64)], group: usize, x: i128) {
    if let Some((s, n)) = sums.get_mut(group) {
        // (the grid holds the sum of every row)
        *s = s.wrapping_add(x);
        *n = n.wrapping_add(1);
    }
}

fn plus(a: &mut (i128, u64), b: (i128, u64)) {
    a.0 = a.0.wrapping_add(b.0);
    a.1 = a.1.wrapping_add(b.1);
}

impl Sink for Coded<'_> {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        match self.of.get(value as usize) {
            Some(x) if x.to_bits() != BLANK.to_bits() => add(&mut self.sums, group, self.grid.whole(*x)),
            _ => {}
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.sums, others, |o| &o.sums, plus)
    }
}

impl Ranged for Coded<'_> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.sums, &others, |o| &o.sums);
    }
}

impl Sink for ByRow<'_> {
    const NEEDS_ROW: bool = true;

    #[inline]
    fn add(&mut self, group: usize, _value: u32, row: usize) {
        match self.of.get(row) {
            Some(x) if x.to_bits() != BLANK.to_bits() => add(&mut self.sums, group, self.grid.whole(*x)),
            _ => {}
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.sums, others, |o| &o.sums, plus)
    }
}

impl Ranged for ByRow<'_> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.sums, &others, |o| &o.sums);
    }
}

/// Bytes of the state of a group.
pub const REAL_BYTES: usize = 32;

/// The groups a scan keeps ([`scan_groups_range`]): the first, how many, and the most bytes of its states.
pub type RealRange = (usize, usize, usize);

/// The sums of `values` (those of `codes`) by group over the selected rows, in multiples of their grid's unit, and
/// how many rows have a value; `routed`: the most bytes of rows held to be sorted by group. `None`: a worker failed.
pub fn real_sums(
    sel: &Selection<'_>,
    key: &Key<'_>,
    codes: Col<'_>,
    values: &RealValues,
    routed: usize,
    range: Option<RealRange>,
) -> Option<Sums> {
    let bytes = key.groups().saturating_mul(REAL_BYTES);
    // (as [`scan_groups_in`] chooses: many groups are shared between the threads, each with its part of them)
    // (nearly as many groups as rows, mostly without one when they are the combinations of several columns: numbers
    // read by row are added by one worker in half the time their rows take to be shared)
    let scarce = matches!(values.held, Held::Rows(..)) && sel.rows <= key.groups().saturating_mul(2);
    let alone = configured_threads() <= 1 || too_small(sel.rows) || scarce;
    if range.is_none() && (per_worker(sel.rows, bytes, usize::MAX) || alone) {
        let one = key.groups() == 1;
        if let Held::Codes(of) = &values.held {
            let places = key.groups().saturating_mul(of.len());
            let (threads, rows) = match one {
                true => (1, ROWS_A_VALUE.get()),
                false => (configured_threads(), ROWS_A_PLACE.get()),
            };
            if places <= COUNTED.get() && places.saturating_mul(threads) <= sel.rows / rows {
                return by_counts(sel, key, codes, of, values.grid);
            }
        }
        if one {
            return one_sum(sel, codes, values);
        }
        if let Some(cut) = values.grid.cut() {
            return by_blocks(sel, key, codes, values, cut);
        }
    }
    macro_rules! scanned {
        ($codes:expr, $make:expr) => {
            match range {
                None => scan_groups_within(sel, key, $codes, REAL_BYTES, routed, $make)?.sums,
                Some((lo, groups, most)) => {
                    scan_groups_range(
                        sel, key, $codes, REAL_BYTES, routed, lo, groups, most, $make,
                    )?
                    .sums
                }
            }
        };
    }
    let sums = match &values.held {
        Held::Codes(of) => scanned!(Some(codes), |groups| Coded {
            of,
            grid: values.grid,
            sums: vec![(0, 0); groups],
        }),
        Held::Rows(of, _) => scanned!(None, |groups| ByRow {
            of,
            grid: values.grid,
            sums: vec![(0, 0); groups],
        }),
    };
    let (sums, counts) = sums.into_iter().unzip();
    Some(Sums::new(sums, counts))
}

/// The values of a block of rows, those a filter drops as rows without one.
#[derive(Default)]
struct Block {
    codes: Vec<u32>,
    values: Vec<f64>,
}

impl Block {
    /// The values of the rows `from..from + len`; `ok`: the rows kept, when some are not.
    fn read<'b>(
        &'b mut self,
        of: &'b RealValues,
        codes: &Col<'_>,
        (from, len): (usize, usize),
        ok: Option<&[bool]>,
    ) -> &'b [f64] {
        let rows = match &of.held {
            Held::Rows(rows, _) => rows.get(from..from.saturating_add(len)).unwrap_or(&[]),
            Held::Codes(table) => {
                let codes = codes.block(from, len, &mut self.codes);
                self.values.clear();
                let of = |c: &u32| table.get(*c as usize).copied().unwrap_or(BLANK);
                self.values.extend(codes.iter().map(of));
                &[]
            }
        };
        let Some(ok) = ok else {
            return if rows.is_empty() { &self.values } else { rows };
        };
        let kept = |x: f64, ok: bool| if ok { x } else { BLANK };
        wide(
            #[inline(always)]
            || match rows.is_empty() {
                true => {
                    for (x, ok) in self.values.iter_mut().zip(ok) {
                        *x = kept(*x, *ok);
                    }
                }
                false => {
                    self.values.clear();
                    self.values
                        .extend(rows.iter().zip(ok).map(|(x, ok)| kept(*x, *ok)));
                }
            },
        );
        &self.values
    }

    /// The values of the rows `from + r` for each `r` of `rows` (ascending, below `len`).
    fn gather(
        &mut self,
        of: &RealValues,
        codes: &Col<'_>,
        (from, len): (usize, usize),
        rows: &[u32],
    ) -> &[f64] {
        self.values.clear();
        match &of.held {
            Held::Rows(all, _) => {
                let block = all.get(from..from.saturating_add(len)).unwrap_or(&[]);
                let of = |r: &u32| block.get(*r as usize).copied().unwrap_or(BLANK);
                self.values.extend(rows.iter().map(of));
            }
            Held::Codes(table) => {
                codes.gather(from, len, rows, &mut self.codes);
                let of = |c: &u32| table.get(*c as usize).copied().unwrap_or(BLANK);
                self.values.extend(self.codes.iter().map(of));
            }
        }
        &self.values
    }
}

/// The part of a block a filter has to leave at most for its rows to be listed and read alone; with more, the
/// others are read too, as rows without a value.
const LISTED: Seam = Seam::new("scan::reals::LISTED", 3);

/// Runs `each` over the blocks of the selected rows on the pool, with a state of `bytes` bytes for each worker:
/// the block's values and, when there are several, the group of each.
fn blocks<S: Send>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    (codes, values): (Col<'_>, &RealValues),
    bytes: usize,
    make: impl Fn() -> S + Sync,
    each: impl Fn(&mut S, &[f64], &[u32]) + Sync,
) -> Option<Vec<S>> {
    let plan = Plan::new(sel, key);
    let grouped = key.groups() > 1;
    if plan.none {
        return Some(vec![make()]);
    }
    let states = morsels(
        sel.rows,
        threads_for(sel.rows, bytes),
        || (make(), Scratch::default(), Block::default()),
        |(state, scr, block), start, end| {
            for from in (start..end).step_by(BLOCK) {
                pool::read(BLOCK);
                let len = BLOCK.min(end - from);
                let mut some = false;
                if plan.filtered() {
                    scr.ok.resize(len, false);
                    let kept = plan.block(from, &mut scr.ok, &mut scr.preds);
                    if kept == 0 {
                        continue;
                    }
                    some = kept < len;
                    if kept.saturating_mul(LISTED.get()) <= len {
                        list_rows(&scr.ok, kept, &mut scr.rows);
                        if grouped {
                            scr.keys.resize_with(scr.keys.len().max(1), Vec::new);
                            if let Some(buf) = scr.keys.first_mut() {
                                plan.groups_at(from, len, &scr.rows, buf, &mut scr.groups);
                            }
                        }
                        let values = block.gather(values, &codes, (from, len), &scr.rows);
                        each(state, values, &scr.groups);
                        continue;
                    }
                }
                let values = block.read(values, &codes, (from, len), some.then_some(scr.ok.as_slice()));
                if grouped {
                    plan.groups(from, len, &mut scr.keys, &mut scr.groups);
                }
                each(state, values, &scr.groups);
            }
        },
    )?;
    Some(states.into_iter().map(|(s, ..)| s).collect())
}

/// Places of a table of the rows of each value in every group up to which the rows are counted first: it stays
/// in a core's second cache, and a row adds one number.
const COUNTED: Seam = Seam::new("scan::reals::COUNTED", 1 << 18);
/// Rows for each of those places on each thread, which are read once more at the end (1 M rows of 9,000 values:
/// 2.0 ms in 12 groups on a thread, and 2.7 by blocks; on 4 threads 1.7, and 0.9).
const ROWS_A_PLACE: Seam = Seam::new("scan::reals::ROWS_A_PLACE", 6);
/// Rows for each value of a column added in one group, whose blocks cost less.
const ROWS_A_VALUE: Seam = Seam::new("scan::reals::ROWS_A_VALUE", 64);

/// The sums by group from the rows of each value.
fn by_counts(sel: &Selection<'_>, key: &Key<'_>, codes: Col<'_>, of: &[f64], grid: Grid) -> Option<Sums> {
    let groups = key.groups();
    let bytes = of.len().saturating_mul(8);
    let make = |len| Histogram::new(len, of.len(), usize::MAX).unwrap_or_else(|| Histogram::empty(of.len()));
    let counts = scan_groups_within(sel, key, Some(codes), bytes, usize::MAX, make)?;
    let wholes: Vec<Option<i128>> = of
        .iter()
        .map(|x| RealValues::present(*x).map(|x| grid.whole(x)))
        .collect();
    let sums = (0..groups).map(|g| {
        let held = counts.group(g).iter().zip(&wholes);
        held.filter_map(|(n, x)| Some((*n, (*x)?)))
            .fold((0i128, 0u64), |(sum, rows), (n, x)| {
                (
                    sum.wrapping_add(x.wrapping_mul(i128::from(n))),
                    rows.wrapping_add(n),
                )
            })
    });
    let (sums, counts) = sums.unzip();
    Some(Sums::new(sums, counts))
}

/// The sum of the selected rows.
fn one_sum(sel: &Selection<'_>, codes: Col<'_>, values: &RealValues) -> Option<Sums> {
    let (grid, way) = (values.grid, values.grid.way());
    let states = blocks(
        sel,
        &Key::single(),
        (codes, values),
        0,
        || (0i128, 0u64),
        |(sum, count), values, _| {
            let (s, n) = grid.block_sum(way, values);
            *sum = sum.wrapping_add(s);
            *count = count.wrapping_add(n);
        },
    )?;
    let all = states.into_iter().fold((0i128, 0u64), |(s, n), (s2, n2)| {
        (s.wrapping_add(s2), n.wrapping_add(n2))
    });
    Some(Sums::new(vec![all.0], vec![all.1]))
}

/// The sums of a worker: words of 64 bits by group (the two parts of the values and how many they are),
/// emptied into those of 128 before they can be full. When the rows of the whole scan do not fill them, none
/// are held of 128: a group takes 24 bytes and not 56.
struct Words {
    /// [`TURNS`] places in turn for each group when these are few.
    words: Vec<[i64; 3]>,
    /// Rows added since they were emptied, at most.
    used: usize,
    totals: Vec<(i128, u64)>,
}

impl Words {
    /// Adds those of `other`, whose rows with these do not fill them.
    fn merge(&mut self, other: &Words) {
        for (a, b) in self.words.iter_mut().zip(&other.words) {
            for (a, b) in a.iter_mut().zip(b) {
                *a = a.wrapping_add(*b);
            }
        }
    }

    fn empty(&mut self, cut: Cut) {
        self.used = 0;
        let turns = self
            .words
            .len()
            .checked_div(self.totals.len())
            .unwrap_or(1)
            .max(1);
        for (words, total) in self.words.chunks_mut(turns).zip(&mut self.totals) {
            for [high, low, n] in words {
                plus(total, (cut.whole(*high, *low), *n as u64));
                (*high, *low, *n) = (0, 0, 0);
            }
        }
    }
}

/// Groups up to which each takes its rows in [`TURNS`] places in turn: rows that follow each other are often of one group, and
/// a sum waits for the one before.
const FEW_GROUPS: Seam = Seam::new("scan::reals::FEW_GROUPS", 256);
const TURNS: usize = 4;

/// Adds the values of a block, cut, to the words of their groups, each of which has `N` places.
#[inline(always)]
fn add_cut<const N: usize>(words: &mut [[i64; 3]], cut: Cut, values: &[f64], of: &[u32]) {
    for (i, (x, g)) in values.iter().zip(of).enumerate() {
        let [high, low, n] = cut.cut(*x);
        let at = (*g as usize).wrapping_mul(N).wrapping_add(i % N);
        if let Some([a, b, c]) = words.get_mut(at) {
            *a = a.wrapping_add(high);
            *b = b.wrapping_add(low);
            *c = c.wrapping_add(n);
        }
    }
}

/// The sums of few enough groups for each worker to hold them all, a block of rows at a time: a value is cut in
/// whole numbers as it is added (cutting a block of them first, then adding, takes half as long again).
fn by_blocks(
    sel: &Selection<'_>,
    key: &Key<'_>,
    codes: Col<'_>,
    values: &RealValues,
    cut: Cut,
) -> Option<Sums> {
    let groups = key.groups();
    let fit = sel.rows <= cut.rows;
    let turns = if groups <= FEW_GROUPS.get() { TURNS } else { 1 };
    let bytes = REAL_BYTES.saturating_mul(if fit { turns } else { turns.saturating_add(1) });
    let states = blocks(
        sel,
        key,
        (codes, values),
        groups.saturating_mul(bytes),
        || Words {
            words: vec![[0; 3]; groups.saturating_mul(turns)],
            used: 0,
            totals: vec![(0, 0); if fit { 0 } else { groups }],
        },
        |state, values, of| {
            if !fit && state.used.saturating_add(values.len()) > cut.rows {
                state.empty(cut);
            }
            state.used = state.used.saturating_add(values.len());
            let words = state.words.as_mut_slice();
            wide(
                #[inline(always)]
                || match turns {
                    1 => add_cut::<1>(words, cut, values, of),
                    _ => add_cut::<TURNS>(words, cut, values, of),
                },
            );
        },
    )?;
    if fit {
        let mut states = states.into_iter();
        let mut all = states.next()?;
        states.for_each(|s| all.merge(&s));
        let sums = all.words.chunks(turns).map(|words| {
            words.iter().fold((0i128, 0u64), |mut all, [high, low, n]| {
                plus(&mut all, (cut.whole(*high, *low), *n as u64));
                all
            })
        });
        let (sums, counts) = sums.unzip();
        return Some(Sums::new(sums, counts));
    }
    let mut all = vec![(0i128, 0u64); groups];
    for mut s in states {
        s.empty(cut);
        all.iter_mut().zip(s.totals).for_each(|(a, b)| plus(a, b));
    }
    let (sums, counts) = all.into_iter().unzip();
    Some(Sums::new(sums, counts))
}

/// Bytes [`real_squares`] holds.
pub fn squares_bytes(sel: &Selection<'_>, key: &Key<'_>) -> usize {
    let bytes = key.groups().saturating_mul(std::mem::size_of::<RealSum>());
    bytes.saturating_mul(threads_for(sel.rows, bytes))
}

/// Whether each worker of [`real_squares`] can hold a sum for every group.
pub fn squares_fit(sel: &Selection<'_>, key: &Key<'_>) -> bool {
    let bytes = key.groups().saturating_mul(std::mem::size_of::<RealSum>());
    per_worker(sel.rows, bytes, usize::MAX)
}

/// For each group, the sum of the squares of what the values of the selected rows are from its number of
/// `means`. `None`: a worker failed.
pub fn real_squares(
    sel: &Selection<'_>,
    key: &Key<'_>,
    codes: Col<'_>,
    values: &RealValues,
    means: &[f64],
) -> Option<Vec<f64>> {
    let groups = key.groups();
    let square = |x: f64, mean: f64| (x - mean) * (x - mean);
    let states = blocks(
        sel,
        key,
        (codes, values),
        groups.saturating_mul(std::mem::size_of::<RealSum>()),
        || (vec![RealSum::NEW; groups], Vec::with_capacity(BLOCK)),
        |(sums, squares), values, of| {
            let held = |x: &f64| x.to_bits() != BLANK.to_bits();
            if let ([sum], [mean]) = (sums.as_mut_slice(), means) {
                squares.clear();
                squares.extend(values.iter().filter(|x| held(x)).map(|x| square(*x, *mean)));
                sum.add_all(squares);
                return;
            }
            for (x, g) in values.iter().zip(of).filter(|(x, _)| held(x)) {
                if let (Some(sum), Some(mean)) = (sums.get_mut(*g as usize), means.get(*g as usize)) {
                    sum.add(square(*x, *mean));
                }
            }
        },
    )?;
    let mut all = vec![RealSum::NEW; groups];
    for (sums, _) in &states {
        all.iter_mut().zip(sums).for_each(|(a, b)| a.merge(b));
    }
    Some(all.iter().map(RealSum::value).collect())
}

#[cfg(test)]
#[path = "reals_tests.rs"]
mod tests;
