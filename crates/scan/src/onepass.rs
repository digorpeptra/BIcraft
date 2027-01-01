//! Rows filtered, dealt out to cells and added up in one pass over their blocks (`docs/dev/engine.md`,
//! "One pass over the rows"). The cell of a row is told by tables from what each column holds to a small number, its
//! numbers by
//! tables or as they follow one another: nothing as long as the rows is written. Each worker has cells of its own,
//! added together at the end; sums are exact, so that they do not depend on who read what.
//!
//! Role: aggregate row (fast-path)

use super::{
    BLOCK, Col, Key, Plan, Pred, RealValues, Selection, by_id, list_rows, morsels, pool, sums::IdValues,
    threads_for,
};
use crate::exact::{CellSums, Cut, RealSum};
use crate::wide::wide;
use bicraft_env::seams::Seam;

/// Rows whose cells and numbers are held at once.
const STEP: usize = BLOCK / 2;

/// Cells up to so many take their rows in [`TURNS`] places in turn: rows that follow each other are often of one
/// cell, and a sum waits for the one before.
const FEW: Seam = Seam::new("scan::onepass::FEW", 256);
const TURNS: usize = 4;

/// Where fewer than so many rows in four of a block are kept, the others are left before a cell or a number is looked up
/// for them: to put the kept ones side by side costs less than a number out of the cache for each of the others.
const RARE: Seam = Seam::new("scan::onepass::RARE", 3).among(&[0, 1, 2, 4]);

/// Where fewer than one row in so many is kept, the kept ones alone are unpacked.
const ALONE: Seam = Seam::new("scan::onepass::ALONE", 8);

/// Where no more than one row in so many is kept, the numbers that are made are made for each of them alone.
const MADE_ALONE: Seam = Seam::new("scan::onepass::MADE_ALONE", 64);

/// Small numbers by the place of a column's data ids, in as few bytes as they need.
#[derive(Debug)]
enum Table {
    Bytes(Vec<u8>),
    Shorts(Vec<u16>),
    Words(Vec<u32>),
}

/// A column that tells something of the cell of each row: a number below `card`.
#[derive(Debug)]
pub struct Part<'a> {
    codes: Reads<'a>,
    table: Table,
    card: usize,
}

impl<'a> Part<'a> {
    /// `of` makes some codes the number of each, below `card`; `codes`: how many there are.
    pub fn new(col: Col<'a>, codes: usize, card: usize, of: impl Fn(&mut [u32]) + Sync) -> Part<'a> {
        let last = u32::try_from(card.saturating_sub(1)).unwrap_or(u32::MAX);
        let table = match card {
            0..=0x100 => Table::Bytes(by_places(col, codes, &of, |k| k.min(last) as u8)),
            0x101..=0x1_0000 => Table::Shorts(by_places(col, codes, &of, |k| k.min(last) as u16)),
            _ => Table::Words(by_places(col, codes, &of, |k| k.min(last))),
        };
        Part {
            codes: Reads::Places(col),
            table,
            card,
        }
    }

    /// The same by row, `of` making some of the `rows` rows the number of each.
    pub fn of_rows(rows: usize, card: usize, of: impl Fn(&mut [u32]) + Sync) -> Part<'a> {
        Part {
            codes: Reads::Rows,
            ..Part::new(Col::Plain(&[]), rows, card, of)
        }
    }
}

/// `f` of the code of each place of `col`, whose codes are below `codes`.
fn by_place<T: Copy + Default + Send>(col: Col<'_>, codes: usize, f: impl Fn(u32) -> T + Sync) -> Vec<T> {
    match col {
        Col::Packed(p) => by_id(p, f),
        Col::Plain(_) => pool::table(codes, |c| f(u32::try_from(c).unwrap_or(u32::MAX))),
    }
}

/// What is read of a column in each row.
#[derive(Debug, Clone, Copy)]
enum Reads<'a> {
    /// The places of its data ids, or its codes.
    Places(Col<'a>),
    /// The data ids themselves, which may be far from one another.
    Ids(&'a super::Packed),
    /// The number of the row.
    Rows,
}

impl Reads<'_> {
    /// Puts what the `len` rows from `from` on hold in `out`.
    fn fill(&self, from: usize, len: usize, out: &mut Vec<u32>) {
        out.resize(len, 0);
        match self {
            Reads::Rows => {
                for (o, row) in out.iter_mut().zip(from..) {
                    *o = u32::try_from(row).unwrap_or(u32::MAX);
                }
            }
            Reads::Ids(p) => p.fill_ids(from, out),
            Reads::Places(Col::Packed(p)) => p.fill_places(from, out),
            Reads::Places(Col::Plain(codes)) => {
                if let Some(own) = codes.get(from..from.saturating_add(len)) {
                    out.copy_from_slice(own);
                }
            }
        }
    }

    /// The same of the rows `from + r` for each `r` of `rows`, ascending, below `len`.
    fn pick(&self, from: usize, len: usize, rows: &[u32], out: &mut Vec<u32>) {
        if let (true, Reads::Ids(p) | Reads::Places(Col::Packed(p))) =
            (rows.len().saturating_mul(ALONE.get()) < len, self)
        {
            return match self {
                Reads::Ids(_) => p.gather_ids(from, len, rows, out),
                _ => p.gather_places(from, len, rows, out),
            };
        }
        self.fill(from, len, out);
        // (each is taken from a place no nearer than its own)
        for (to, i) in rows.iter().enumerate() {
            let own = out.get(*i as usize).copied().unwrap_or(0);
            if let Some(slot) = out.get_mut(to) {
                *slot = own;
            }
        }
        out.truncate(rows.len());
    }
}

/// [`by_place`] of what `of` makes of some codes at once.
fn by_places<T: Copy + Default + Send>(
    col: Col<'_>,
    codes: usize,
    of: &(impl Fn(&mut [u32]) + Sync),
    as_t: impl Fn(u32) -> T + Sync,
) -> Vec<T> {
    let lut = match col {
        Col::Packed(p) => {
            p.number();
            Some(p.lut())
        }
        Col::Plain(_) => None,
    };
    pool::filled(lut.map_or(codes, <[u32]>::len), |from, out| {
        let mut some = [0u32; STEP];
        for (from, out) in (from..).step_by(STEP).zip(out.chunks_mut(STEP)) {
            let some = some.get_mut(..out.len()).unwrap_or_default();
            match lut.and_then(|l| l.get(from..from.saturating_add(out.len()))) {
                Some(own) => some.copy_from_slice(own),
                None => {
                    for (s, k) in some.iter_mut().zip(from..) {
                        *s = u32::try_from(k).unwrap_or(u32::MAX);
                    }
                }
            }
            of(some);
            for (o, k) in out.iter_mut().zip(some.iter()) {
                *o = as_t(*k);
            }
        }
    })
}

/// The rows a column's codes keep.
#[derive(Debug)]
pub struct Kept<'a> {
    codes: Col<'a>,
    /// By code.
    table: Vec<bool>,
}

impl<'a> Kept<'a> {
    fn pred(&self) -> Pred<'_> {
        Pred {
            codes: self.codes,
            allowed: &self.table,
        }
    }

    pub fn new(col: Col<'a>, codes: usize, keeps: impl Fn(u32) -> bool + Sync) -> Kept<'a> {
        Kept {
            codes: col,
            table: pool::table(codes, |c| u32::try_from(c).is_ok_and(&keeps)),
        }
    }
}

/// The numbers of the rows; a row without one is not counted among theirs.
pub enum Added<'a> {
    /// Whole ones, by the place of the column's data ids, and the least and the largest ([`Added::whole`]).
    Whole(Col<'a>, Vec<i64>, (i64, i64)),
    /// Whole ones that follow the data ids: `base + step × id`, none below `first`. Where some are negative, the size
    /// of a total is no less than that of its numbers, not theirs.
    Even {
        ids: &'a super::Packed,
        first: u32,
        base: i64,
        step: i64,
    },
    /// Decimal ones, by the place of the column's data ids.
    Real(Col<'a>, Vec<f64>),
    /// Decimal ones where a file holds them, those of its data ids from `first` on; none below.
    Stored {
        ids: &'a super::Packed,
        first: u32,
        values: &'a [[u8; 8]],
    },
    /// Decimal ones, one a row.
    Rows(&'a [f64]),
    /// Decimal ones as the sums of their column have them, on one grid.
    OnGrid(OnGrid<'a>),
    /// Decimal ones that are made: those of the rows from one on, put where they are asked for.
    Made(&'a Fill<'a>),
    /// Whole ones that are made so, [`Added::NO_WHOLE`] for none, and two that none is below or above.
    MadeWhole(&'a FillWhole<'a>, (i64, i64)),
}

/// See [`Added::OnGrid`].
pub struct OnGrid<'a> {
    /// The column the numbers are read by, by place; `None`: they are one a row.
    of: Option<(Col<'a>, Vec<f64>)>,
    values: &'a RealValues,
    cut: Cut,
    /// The least and the largest are asked for too.
    ends: bool,
}

/// See [`Added::Made`].
pub type Fill<'a> = dyn Fn(usize, &mut [f64]) + Sync + 'a;

/// See [`Added::MadeWhole`].
pub type FillWhole<'a> = dyn Fn(usize, &mut [i64]) + Sync + 'a;

impl<'a> Added<'a> {
    /// What stands for no number among whole ones, and among decimal ones: a NaN that no computation gives.
    pub const NO_WHOLE: i64 = i64::MIN;
    pub const NO_REAL: u64 = 0x7FF4_B1A2_0000_0001;

    pub fn whole(col: Col<'a>, codes: usize, of: impl Fn(u32) -> i64 + Sync) -> Added<'a> {
        let all = by_place(col, codes, of);
        let some = || all.iter().copied().filter(|x| *x != Added::NO_WHOLE);
        let ends = (some().min().unwrap_or(0), some().max().unwrap_or(0));
        Added::Whole(col, all, ends)
    }

    pub fn real(col: Col<'a>, codes: usize, of: impl Fn(u32) -> f64 + Sync) -> Added<'a> {
        Added::Real(col, by_place(col, codes, of))
    }

    /// The numbers a column of ids is read as, when they are even.
    pub fn even((ids, of): (&'a super::Packed, IdValues<'a>)) -> Option<Added<'a>> {
        match of {
            IdValues::Affine { first, base, step } => Some(Added::Even {
                ids,
                first,
                base,
                step,
            }),
            _ => None,
        }
    }

    /// The numbers `values` of the column `col` as its sums have them, and the ends of the cells' if `ends`: without them, those
    /// of [`Total::Real`] are no numbers. `None`: they are too far apart to be cut in whole numbers of 64 bits.
    pub fn on_grid(col: Col<'a>, values: &'a RealValues, ends: bool) -> Option<Added<'a>> {
        let cut = values.grid_of().cut()?;
        let of = values.by_codes().map(|all| {
            let one = |c: u32| all.get(c as usize).copied().unwrap_or(RealValues::NONE);
            (col, by_place(col, all.len(), one))
        });
        Some(Added::OnGrid(OnGrid {
            of,
            values,
            cut,
            ends,
        }))
    }

    /// Whether they are whole numbers.
    pub(crate) fn is_whole(&self) -> bool {
        matches!(self, Added::Whole(..) | Added::MadeWhole(..) | Added::Even { .. })
    }

    /// Whether [`Added::bits`] reads them, and 64 bits hold the sum of any of `rows` rows.
    pub(crate) fn read_by_blocks(&self, rows: usize) -> bool {
        match self {
            Added::Whole(_, _, (least, most)) | Added::MadeWhole(_, (least, most)) => {
                let size = i128::from(*least).abs().max(i128::from(*most).abs());
                size.saturating_mul(rows as i128) < i128::from(i64::MAX)
            }
            Added::Real(..) | Added::Rows(_) | Added::Made(_) => true,
            Added::Even { .. } | Added::Stored { .. } | Added::OnGrid(_) => false,
        }
    }

    /// Adds to `out` the bits of the numbers of the rows `from + r` for each `r` of `rows`, ascending, below `len`.
    pub(crate) fn bits(
        &self,
        from: usize,
        len: usize,
        rows: &[u32],
        places: &mut Vec<u32>,
        out: &mut Vec<u64>,
    ) {
        match self {
            Added::Whole(col, table, _) => {
                Reads::Places(*col).pick(from, len, rows, places);
                let of = |p: &u32| table.get(*p as usize).copied().unwrap_or(Added::NO_WHOLE) as u64;
                out.extend(places.iter().map(of));
            }
            Added::Real(col, table) => {
                Reads::Places(*col).pick(from, len, rows, places);
                let of = |p: &u32| table.get(*p as usize).map_or(Added::NO_REAL, |x| x.to_bits());
                out.extend(places.iter().map(of));
            }
            Added::Rows(v) => {
                let own = v.get(from..).unwrap_or(&[]);
                out.extend(
                    rows.iter()
                        .map(|r| own.get(*r as usize).map_or(Added::NO_REAL, |x| x.to_bits())),
                );
            }
            Added::MadeWhole(fill, _) if rows.len().saturating_mul(MADE_ALONE.get()) <= len => {
                out.extend(rows.iter().map(|r| {
                    let mut one = [Added::NO_WHOLE];
                    fill(from.saturating_add(*r as usize), &mut one);
                    one[0] as u64
                }));
            }
            Added::Made(fill) if rows.len().saturating_mul(MADE_ALONE.get()) <= len => {
                out.extend(rows.iter().map(|r| {
                    let mut one = [0f64];
                    fill(from.saturating_add(*r as usize), &mut one);
                    one[0].to_bits()
                }));
            }
            Added::MadeWhole(fill, _) => {
                let mut some = [Added::NO_WHOLE; BLOCK];
                fill(from, some.get_mut(..len).unwrap_or(&mut []));
                out.extend(
                    rows.iter()
                        .map(|r| some.get(*r as usize).copied().unwrap_or(Added::NO_WHOLE) as u64),
                );
            }
            Added::Made(fill) => {
                let mut some = [0f64; BLOCK];
                fill(from, some.get_mut(..len).unwrap_or(&mut []));
                out.extend(
                    rows.iter()
                        .map(|r| some.get(*r as usize).map_or(Added::NO_REAL, |x| x.to_bits())),
                );
            }
            // ([`Added::read_by_blocks`])
            Added::Even { .. } | Added::Stored { .. } | Added::OnGrid(_) => {
                out.extend(rows.iter().map(|_| Added::NO_REAL));
            }
        }
    }

    fn reads(&self) -> Option<Reads<'a>> {
        match self {
            Added::OnGrid(g) => g.of.as_ref().map(|(c, _)| Reads::Places(*c)),
            Added::Whole(c, ..) | Added::Real(c, _) => Some(Reads::Places(*c)),
            Added::Even { ids, .. } | Added::Stored { ids, .. } => Some(Reads::Ids(ids)),
            Added::Rows(_) | Added::Made(_) | Added::MadeWhole(..) => None,
        }
    }
}

/// What the rows of a cell add up to.
#[derive(Debug, Clone, Default)]
pub enum Total {
    /// No number.
    #[default]
    None,
    Whole {
        sum: i128,
        /// The sum of the sizes of the numbers.
        size: u128,
        ends: (i64, i64),
        rows: u64,
    },
    Real {
        sum: RealSum,
        /// The least and the largest; no numbers where they were not asked for.
        ends: (f64, f64),
        rows: u64,
    },
}

impl Total {
    /// Both together.
    pub fn merge(&mut self, other: &Total) {
        match (&mut *self, other) {
            (_, Total::None) => {}
            (Total::None, o) => *self = o.clone(),
            (
                Total::Whole {
                    sum,
                    size,
                    ends,
                    rows,
                },
                Total::Whole {
                    sum: s,
                    size: z,
                    ends: e,
                    rows: r,
                },
            ) => {
                *sum = sum.saturating_add(*s);
                *size = size.saturating_add(*z);
                *ends = (ends.0.min(e.0), ends.1.max(e.1));
                *rows = rows.saturating_add(*r);
            }
            (
                Total::Real { sum, ends, rows },
                Total::Real {
                    sum: s,
                    ends: e,
                    rows: r,
                },
            ) => {
                sum.merge(s);
                *ends = (ends.0.min(e.0), ends.1.max(e.1));
                *rows = rows.saturating_add(*r);
            }
            // (the numbers of one sum are of one kind)
            _ => {}
        }
    }
}

/// A cell that has rows.
#[derive(Debug, Clone)]
pub struct Cell {
    /// Its number: those of the parts as digits, the first one highest.
    pub cell: usize,
    pub first: u32,
    pub rows: u64,
    /// What each of the numbers adds up to, in turn.
    pub totals: Vec<Total>,
}

/// A pass over the rows of a table.
#[derive(Default)]
pub struct OnePass<'a> {
    pub rows: usize,
    pub parts: Vec<Part<'a>>,
    pub kept: Vec<Kept<'a>>,
    pub spans: Vec<super::Span<'a>>,
    pub masks: Vec<&'a [bool]>,
    pub added: Vec<Added<'a>>,
    /// Whether nobody asks for the ends of a cell's numbers, nor for how large they are together: those of whole numbers are then
    /// the column's, and a size no less than theirs, wherever all the rows together stay below 2^53.
    pub sums_alone: bool,
}

/// The sums of one worker, by cell.
enum Sums {
    /// Of each cell the sum, how many numbers, the least and the largest: in 64 bits, emptied in `wide` before a sum
    /// could be past them.
    Whole {
        words: Vec<[i64; 4]>,
        /// The sums of the sizes, where some number is negative.
        sizes: Option<Vec<u64>>,
        /// Rows a sum holds, and those it may have.
        most: usize,
        used: usize,
        wide: Vec<(i128, u128)>,
    },
    /// The sum and how many numbers alone, which all the rows together leave below [`Sums::EXACT`]; the ends of the column's,
    /// and the largest size of one.
    Small {
        words: Vec<[i64; 2]>,
        ends: (i64, i64),
        size: u64,
    },
    /// The same of numbers so large that 64 bits hold no sum of a block.
    Large(Vec<Total>),
    Real {
        sums: Box<CellSums>,
        ends: Vec<(f64, f64)>,
        odd: bool,
        cells: Vec<u32>,
        vals: Vec<f64>,
    },
    /// Of numbers on a grid: the two parts of each sum and how many numbers, emptied in `wide` before one could be full.
    OnGrid {
        words: Vec<[i64; 3]>,
        ends: Vec<(f64, f64)>,
        used: usize,
        cut: Cut,
        wide: Vec<(i128, u64)>,
        vals: Vec<f64>,
    },
}

/// What one worker holds.
struct Worker {
    /// The rows of each cell, in turn.
    rows: Vec<u32>,
    first: Vec<u32>,
    sums: Vec<Sums>,
    cells: Vec<u32>,
    places: Vec<Vec<u32>>,
    /// Which rows of a block are kept, and those that are.
    some: Vec<bool>,
    picked: Vec<u32>,
    /// What the conditions read of a block.
    read: Vec<Vec<u32>>,
}

impl OnePass<'_> {
    /// How many cells there may be; `None`: more than are counted.
    pub fn cells(&self) -> Option<usize> {
        self.parts
            .iter()
            .try_fold(1usize, |n, p| n.checked_mul(p.card.max(1)))
    }

    /// Bytes a worker holds for each cell.
    pub fn cell_bytes(&self) -> usize {
        let of = |a: &Added<'_>| match a {
            Added::Whole(..) | Added::Even { .. } | Added::OnGrid(_) | Added::MadeWhole(..) => 72,
            Added::Real(..) | Added::Stored { .. } | Added::Rows(_) | Added::Made(_) => {
                16 + CellSums::CELL_MOST
            }
        };
        self.added.iter().map(of).sum::<usize>().saturating_add(20)
    }

    /// The cells that have rows, by their first one. `None`: a number is infinite or none, or a worker failed.
    pub fn run(&self) -> Option<Vec<Cell>> {
        let cells = self.cells()?;
        if u32::try_from(self.rows).is_err()
            || u32::try_from(cells.checked_add(1)?.checked_mul(TURNS)?).is_err()
        {
            return None;
        }
        // the columns read, each once
        let mut cols: Vec<Reads<'_>> = Vec::new();
        let mut at = |c| same_or_new(&mut cols, c);
        let parts: Vec<(usize, &Table, u32)> = self
            .parts
            .iter()
            .map(|p| (at(p.codes), &p.table, u32::try_from(p.card.max(1)).unwrap_or(1)))
            .collect();
        let added: Vec<Option<usize>> = self.added.iter().map(|a| a.reads().map(&mut at)).collect();
        for c in &cols {
            if let Reads::Places(Col::Packed(p)) = c {
                p.number();
            }
        }
        let turns = if cells <= FEW.get() { TURNS } else { 1 };
        let dropped = u32::try_from(cells).ok()?;
        // (what a segment's least and greatest id leave out is not read)
        let sel = Selection {
            rows: self.rows,
            preds: self.kept.iter().map(Kept::pred).collect(),
            spans: self.spans.clone(),
            masks: self.masks.clone(),
            ..Selection::default()
        };
        let plan = Plan::made(&sel, &Key::single());
        let filtered = plan.filtered();
        let make = || self.worker(cells, turns, cols.len());
        let work = |w: &mut Worker, start: usize, end: usize| {
            let Worker {
                rows,
                first,
                sums,
                cells,
                places,
                some,
                picked,
                read,
            } = w;
            for from in (start..end).step_by(STEP) {
                pool::read(STEP);
                let len = STEP.min(end.saturating_sub(from));
                let mut left = len;
                if filtered {
                    some.resize(len, false);
                    left = plan.block(from, some, read);
                    if left == 0 {
                        continue;
                    }
                }
                // (the rows kept alone when they are few)
                let rare = left.saturating_mul(4) < len.saturating_mul(RARE.get());
                if rare {
                    list_rows(some, left, picked);
                }
                let own = rare.then_some(picked.as_slice());
                for (c, out) in cols.iter().zip(places.iter_mut()) {
                    match own {
                        Some(rows) => c.pick(from, len, rows, out),
                        None => c.fill(from, len, out),
                    }
                }
                let of = |at: usize| places.get(at).map_or(&[][..], Vec::as_slice);
                cells.clear();
                cells.resize(if rare { left } else { len }, 0);
                for (at, table, card) in &parts {
                    match table {
                        Table::Bytes(t) => dealt(cells, of(*at), t, *card),
                        Table::Shorts(t) => dealt(cells, of(*at), t, *card),
                        Table::Words(t) => dealt(cells, of(*at), t, *card),
                    }
                }
                if left < len && !rare {
                    for (c, k) in cells.iter_mut().zip(some.iter()) {
                        *c = if *k { *c } else { dropped };
                    }
                }
                if turns > 1 {
                    for (i, c) in cells.iter_mut().enumerate() {
                        *c = c.wrapping_mul(TURNS as u32).wrapping_add((i % TURNS) as u32);
                    }
                }
                let mut new = false;
                for c in cells.iter() {
                    if let Some(n) = rows.get_mut(*c as usize) {
                        new |= *n == 0;
                        *n = n.wrapping_add(1);
                    }
                }
                if new {
                    for (i, c) in cells.iter().enumerate() {
                        if let Some(f) = first.get_mut(*c as usize) {
                            let i = if rare {
                                picked.get(i).map_or(0, |i| *i as usize)
                            } else {
                                i
                            };
                            *f = (*f).min(u32::try_from(from.wrapping_add(i)).unwrap_or(u32::MAX));
                        }
                    }
                }
                for ((a, at), sums) in self.added.iter().zip(&added).zip(sums.iter_mut()) {
                    let places = at.map_or(&[][..], of);
                    sums.add(a, places, cells, (from, len, own));
                }
            }
        };
        let states = cells.saturating_mul(turns).saturating_mul(self.cell_bytes());
        let mut workers = morsels(self.rows, threads_for(self.rows, states), make, work)?;
        // (a worker's places of a cell are one before the workers' are)
        let made: Vec<Vec<Option<Cell>>> = workers
            .iter_mut()
            .map(|w| w.told(cells, turns, &self.added))
            .collect::<Option<_>>()?;
        let mut all: Vec<Option<Cell>> = vec![None; cells];
        for own in made {
            for (slot, cell) in all.iter_mut().zip(own) {
                match (slot.as_mut(), cell) {
                    (_, None) => {}
                    (None, cell) => *slot = cell,
                    (Some(a), Some(b)) => a.merge(&b),
                }
            }
        }
        let mut all: Vec<Cell> = all.into_iter().flatten().collect();
        all.sort_unstable_by_key(|c| c.first);
        Some(all)
    }

    fn sums(&self, of: &Added<'_>, slots: usize) -> Sums {
        let ends = match of {
            Added::Whole(_, _, ends) => Some(*ends),
            Added::Even {
                ids,
                first,
                base,
                step,
            } => {
                let value = |id: u32| step.checked_mul(i64::from(id)).and_then(|x| x.checked_add(*base));
                let most = ids.max_id().max(*first);
                let within = u64::from(most).checked_mul(u64::try_from(self.rows).unwrap_or(u64::MAX));
                let ends = (value(*first).zip(value(most))).filter(|_| within.is_some_and(|w| w < 1 << 63));
                ends.map(|(a, b)| (a.min(b), a.max(b)))
            }
            _ => None,
        };
        let small = ends.filter(|_| self.sums_alone).and_then(|ends| {
            let size = ends.0.unsigned_abs().max(ends.1.unsigned_abs());
            let all = size.checked_mul(u64::try_from(self.rows).ok()?)?;
            (all < Sums::EXACT).then_some((ends, size))
        });
        match small {
            Some((ends, size)) => Sums::Small {
                words: vec![[0; 2]; slots],
                ends,
                size,
            },
            None => Sums::new(of, slots),
        }
    }

    fn worker(&self, cells: usize, turns: usize, cols: usize) -> Worker {
        // (one more for the rows that are left out)
        let slots = cells.saturating_add(1).saturating_mul(turns);
        Worker {
            rows: vec![0; slots],
            first: vec![u32::MAX; slots],
            sums: self.added.iter().map(|a| self.sums(a, slots)).collect(),
            cells: Vec::with_capacity(STEP),
            places: vec![Vec::with_capacity(STEP); cols],
            some: Vec::with_capacity(STEP),
            picked: Vec::with_capacity(STEP),
            read: Vec::new(),
        }
    }
}

/// The place of `c` among the columns read, added when it is not there.
fn same_or_new<'a>(cols: &mut Vec<Reads<'a>>, c: Reads<'a>) -> usize {
    let same = |o: &Reads<'a>| match (o, &c) {
        (Reads::Ids(a), Reads::Ids(b)) | (Reads::Places(Col::Packed(a)), Reads::Places(Col::Packed(b))) => {
            std::ptr::eq(*a, *b)
        }
        (Reads::Places(Col::Plain(a)), Reads::Places(Col::Plain(b))) => std::ptr::eq(*a, *b),
        (Reads::Rows, Reads::Rows) => true,
        _ => false,
    };
    cols.iter().position(same).unwrap_or_else(|| {
        cols.push(c);
        cols.len().saturating_sub(1)
    })
}

/// Adds the digit that `table` has at each of `places` to the number of each cell.
#[inline]
fn dealt<T: Copy + Default + Into<u32>>(cells: &mut [u32], places: &[u32], table: &[T], card: u32) {
    for (c, p) in cells.iter_mut().zip(places) {
        let own: u32 = table.get(*p as usize).copied().unwrap_or_default().into();
        *c = c.wrapping_mul(card).wrapping_add(own);
    }
}

impl Worker {
    /// The cells that have rows, by their number.
    fn told(&mut self, cells: usize, turns: usize, added: &[Added<'_>]) -> Option<Vec<Option<Cell>>> {
        for s in &mut self.sums {
            s.empty();
            if matches!(s, Sums::Real { odd: true, .. }) {
                return None;
            }
        }
        let one = |cell: usize| {
            let slots = cell.saturating_mul(turns)..cell.saturating_add(1).saturating_mul(turns);
            let rows: u64 = self.rows.get(slots.clone())?.iter().map(|n| u64::from(*n)).sum();
            if rows == 0 {
                return None;
            }
            Some(Cell {
                cell,
                first: self.first.get(slots.clone())?.iter().copied().min()?,
                rows,
                totals: self
                    .sums
                    .iter()
                    .zip(added)
                    .map(|(s, a)| {
                        let mut all = Total::None;
                        slots.clone().for_each(|k| all.merge(&s.total(k, a)));
                        all
                    })
                    .collect(),
            })
        };
        Some((0..cells).map(one).collect())
    }
}

impl Cell {
    fn merge(&mut self, other: &Cell) {
        self.first = self.first.min(other.first);
        self.rows = self.rows.saturating_add(other.rows);
        self.totals
            .iter_mut()
            .zip(&other.totals)
            .for_each(|(a, b)| a.merge(b));
    }
}

impl Sums {
    /// Whole numbers below it are each a double.
    const EXACT: u64 = 1 << 53;

    fn new(of: &Added<'_>, slots: usize) -> Sums {
        let (least, size) = match of {
            Added::Real(..) | Added::Stored { .. } | Added::Rows(_) | Added::Made(_) => {
                return Sums::Real {
                    sums: Box::new(CellSums::new(slots)),
                    ends: vec![(f64::INFINITY, f64::NEG_INFINITY); slots],
                    odd: false,
                    cells: Vec::with_capacity(STEP),
                    vals: Vec::with_capacity(STEP),
                };
            }
            Added::OnGrid(g) => {
                return Sums::OnGrid {
                    words: vec![[0; 3]; slots],
                    ends: vec![(f64::INFINITY, f64::NEG_INFINITY); if g.ends { slots } else { 0 }],
                    used: 0,
                    cut: g.cut,
                    wide: Vec::new(),
                    vals: Vec::with_capacity(STEP),
                };
            }
            // (the ids are added, and what they stand for told at the end)
            Added::Even { .. } => (0, u64::from(u32::MAX)),
            Added::Whole(_, _, ends) | Added::MadeWhole(_, ends) => {
                (ends.0, ends.0.unsigned_abs().max(ends.1.unsigned_abs()))
            }
        };
        let most = usize::try_from(i64::MAX.unsigned_abs() / size.max(1)).unwrap_or(usize::MAX);
        if most < STEP {
            return Sums::Large(vec![Total::None; slots]);
        }
        Sums::Whole {
            words: vec![[0, 0, i64::MAX, i64::MIN]; slots],
            sizes: (least < 0).then(|| vec![0; slots]),
            most,
            used: 0,
            wide: Vec::new(),
        }
    }

    /// Adds the numbers of the `len` rows from `from` on, or of those of them that `rows` lists, whose cells are `cells` and whose
    /// places in the column `places`.
    fn add(
        &mut self,
        of: &Added<'_>,
        places: &[u32],
        cells: &[u32],
        (from, len, rows): (usize, usize, Option<&[u32]>),
    ) {
        let full = match self {
            Sums::Whole { most, used, .. } => used.saturating_add(cells.len()) > *most,
            Sums::OnGrid { cut, used, .. } => used.saturating_add(cells.len()) > cut.rows,
            _ => false,
        };
        if full {
            self.empty();
        }
        match (self, of) {
            (
                Sums::Whole {
                    words, sizes, used, ..
                },
                of,
            ) => {
                *used = used.saturating_add(cells.len());
                let mut one = |c: u32, x: i64| {
                    if let Some([sum, rows, least, most]) = words.get_mut(c as usize) {
                        *sum = sum.wrapping_add(x);
                        *rows = rows.wrapping_add(1);
                        *least = (*least).min(x);
                        *most = (*most).max(x);
                    }
                };
                match (of, sizes) {
                    (Added::Even { first, .. }, _) => {
                        for (c, id) in cells.iter().zip(places).filter(|(_, id)| **id >= *first) {
                            one(*c, i64::from(*id));
                        }
                    }
                    (Added::Whole(_, table, _), None) => each_whole(cells, places, table, one),
                    (Added::Whole(_, table, _), Some(sizes)) => each_whole(cells, places, table, |c, x| {
                        one(c, x);
                        if let Some(size) = sizes.get_mut(c as usize) {
                            *size = size.wrapping_add(x.unsigned_abs());
                        }
                    }),
                    (Added::MadeWhole(fill, _), sizes) => {
                        let mut own = [0; STEP];
                        let own = filled(*fill, (from, len, rows), &mut own);
                        match sizes {
                            None => each_made(cells, own, one),
                            Some(sizes) => each_made(cells, own, |c, x| {
                                one(c, x);
                                if let Some(size) = sizes.get_mut(c as usize) {
                                    *size = size.wrapping_add(x.unsigned_abs());
                                }
                            }),
                        }
                    }
                    (_, _) => {}
                }
            }
            (Sums::Small { words, .. }, Added::Whole(_, table, _)) => {
                for (c, p) in cells.iter().zip(places) {
                    let x = table.get(*p as usize).copied().unwrap_or(Added::NO_WHOLE);
                    if let Some([sum, rows]) = words.get_mut(*c as usize) {
                        let some = x != Added::NO_WHOLE;
                        *sum = sum.wrapping_add(if some { x } else { 0 });
                        *rows = rows.wrapping_add(i64::from(some));
                    }
                }
            }
            // (the ids are added, as above)
            (Sums::Small { words, .. }, Added::Even { first, .. }) => {
                for (c, id) in cells.iter().zip(places) {
                    if let Some([sum, rows]) = words.get_mut(*c as usize) {
                        let some = *id >= *first;
                        *sum = sum.wrapping_add(if some { i64::from(*id) } else { 0 });
                        *rows = rows.wrapping_add(i64::from(some));
                    }
                }
            }
            (Sums::Large(totals), of) => {
                let one = |c: u32, x: i64| {
                    if let Some(t) = totals.get_mut(c as usize) {
                        t.merge(&Total::Whole {
                            sum: x.into(),
                            size: x.unsigned_abs().into(),
                            ends: (x, x),
                            rows: 1,
                        });
                    }
                };
                match of {
                    Added::Whole(_, table, _) => each_whole(cells, places, table, one),
                    Added::MadeWhole(fill, _) => {
                        let mut own = [0; STEP];
                        each_made(cells, filled(*fill, (from, len, rows), &mut own), one);
                    }
                    _ => {}
                }
            }
            (
                Sums::Real {
                    sums,
                    ends,
                    odd,
                    cells: some,
                    vals,
                },
                of,
            ) => {
                some.clear();
                vals.clear();
                let mut keep = |c: u32, x: f64| {
                    if x.to_bits() != Added::NO_REAL {
                        some.push(c);
                        vals.push(x);
                        *odd |= !x.is_finite();
                        if let Some(e) = ends.get_mut(c as usize) {
                            *e = (e.0.min(x), e.1.max(x));
                        }
                    }
                };
                match of {
                    Added::Real(_, table) => {
                        for (c, p) in cells.iter().zip(places) {
                            keep(
                                *c,
                                table
                                    .get(*p as usize)
                                    .copied()
                                    .unwrap_or(f64::from_bits(Added::NO_REAL)),
                            );
                        }
                    }
                    Added::Stored { first, values, .. } => {
                        for (c, id) in cells.iter().zip(places) {
                            let x = id.checked_sub(*first).and_then(|k| values.get(k as usize));
                            if let Some(x) = x {
                                keep(*c, f64::from_le_bytes(*x));
                            }
                        }
                    }
                    Added::Rows(all) => {
                        let own = all.get(from..from.saturating_add(len)).unwrap_or(&[]);
                        match rows {
                            None => cells.iter().zip(own).for_each(|(c, x)| keep(*c, *x)),
                            Some(rows) => {
                                let own = rows.iter().filter_map(|r| own.get(*r as usize));
                                cells.iter().zip(own).for_each(|(c, x)| keep(*c, *x));
                            }
                        }
                    }
                    Added::Made(fill) => {
                        let mut own = [0.0; STEP];
                        let own = own.get_mut(..len).unwrap_or_default();
                        fill(from, own);
                        match rows {
                            None => cells.iter().zip(own).for_each(|(c, x)| keep(*c, *x)),
                            Some(rows) => {
                                let own = rows.iter().filter_map(|r| own.get(*r as usize));
                                cells.iter().zip(own).for_each(|(c, x)| keep(*c, *x));
                            }
                        }
                    }
                    Added::Whole(..) | Added::Even { .. } | Added::OnGrid(_) | Added::MadeWhole(..) => {}
                }
                sums.add(some, vals);
            }
            (
                Sums::OnGrid {
                    words,
                    ends,
                    used,
                    cut,
                    vals,
                    ..
                },
                Added::OnGrid(g),
            ) => {
                *used = used.saturating_add(cells.len());
                let own = match (&g.of, rows) {
                    (None, None) => g.values.rows_at(from, len, vals),
                    (None, Some(rows)) => {
                        g.values.gather_rows(from, len, rows, vals);
                        vals.as_slice()
                    }
                    (Some((_, table)), _) => {
                        vals.clear();
                        vals.extend(
                            places
                                .iter()
                                .map(|p| table.get(*p as usize).copied().unwrap_or(RealValues::NONE)),
                        );
                        vals.as_slice()
                    }
                };
                let (words, cut) = (words.as_mut_slice(), *cut);
                wide(
                    #[inline(always)]
                    || {
                        for (x, c) in own.iter().zip(cells) {
                            let [high, low, n] = cut.cut(*x);
                            if let Some([a, b, k]) = words.get_mut(*c as usize) {
                                *a = a.wrapping_add(high);
                                *b = b.wrapping_add(low);
                                *k = k.wrapping_add(n);
                            }
                        }
                    },
                );
                if !ends.is_empty() {
                    let some = own
                        .iter()
                        .zip(cells)
                        .filter(|(x, _)| RealValues::present(**x).is_some());
                    for (x, c) in some {
                        if let Some(e) = ends.get_mut(*c as usize) {
                            *e = (e.0.min(*x), e.1.max(*x));
                        }
                    }
                }
            }
            (Sums::Small { .. } | Sums::OnGrid { .. }, _) => {}
        }
    }

    /// Empties the sums of 64 bits.
    fn empty(&mut self) {
        if let Sums::OnGrid {
            words,
            used,
            cut,
            wide,
            ..
        } = self
        {
            *used = 0;
            wide.resize(words.len(), (0, 0));
            for ((sum, rows), [high, low, n]) in wide.iter_mut().zip(words.iter_mut()) {
                *sum = sum.wrapping_add(cut.whole(*high, *low));
                *rows = rows.wrapping_add(n.unsigned_abs());
                (*high, *low, *n) = (0, 0, 0);
            }
            return;
        }
        let Sums::Whole {
            words,
            sizes,
            used,
            wide,
            ..
        } = self
        else {
            return;
        };
        *used = 0;
        wide.resize(words.len(), (0, 0));
        for ((sum, size), [own, ..]) in wide.iter_mut().zip(words.iter_mut()) {
            *sum = sum.saturating_add(i128::from(*own));
            // (none is negative)
            if sizes.is_none() {
                *size = size.saturating_add(u128::from(own.unsigned_abs()));
            }
            *own = 0;
        }
        for ((_, size), own) in wide.iter_mut().zip(sizes.iter_mut().flatten()) {
            *size = size.saturating_add(u128::from(*own));
            *own = 0;
        }
    }

    /// What the slot `at` adds up to, once emptied.
    fn total(&self, at: usize, of: &Added<'_>) -> Total {
        match self {
            Sums::Large(all) => all.get(at).cloned().unwrap_or_default(),
            Sums::Small { words, ends, size } => {
                let Some([sum, rows @ 1..=i64::MAX]) = words.get(at).copied() else {
                    return Total::None;
                };
                let (sum, rows) = (i128::from(sum), rows.unsigned_abs());
                let sum = match of {
                    Added::Even { base, step, .. } => (i128::from(*base).saturating_mul(i128::from(rows)))
                        .saturating_add(i128::from(*step).saturating_mul(sum)),
                    _ => sum,
                };
                Total::Whole {
                    sum,
                    size: u128::from(*size).saturating_mul(u128::from(rows)),
                    ends: *ends,
                    rows,
                }
            }
            Sums::Whole { words, wide, .. } => {
                let Some([_, rows @ 1..=i64::MAX, least, most]) = words.get(at).copied() else {
                    return Total::None;
                };
                let (sum, size) = wide.get(at).copied().unwrap_or((0, 0));
                let rows = rows.unsigned_abs();
                let Added::Even { base, step, .. } = of else {
                    return Total::Whole {
                        sum,
                        size,
                        ends: (least, most),
                        rows,
                    };
                };
                let value = |id: i64| base.saturating_add(step.saturating_mul(id));
                let (a, b) = (value(least), value(most));
                let sum = i128::from(*base)
                    .saturating_mul(i128::from(rows))
                    .saturating_add(i128::from(*step).saturating_mul(sum));
                let farthest = a.unsigned_abs().max(b.unsigned_abs());
                Total::Whole {
                    sum,
                    size: match a.min(b) < 0 {
                        true => u128::from(farthest).saturating_mul(u128::from(rows)),
                        false => sum.unsigned_abs(),
                    },
                    ends: (a.min(b), a.max(b)),
                    rows,
                }
            }
            Sums::OnGrid { wide, ends, .. } => match (wide.get(at), of) {
                (Some((sum, rows @ 1..)), Added::OnGrid(g)) => {
                    let mut all = RealSum::NEW;
                    all.add_whole(*sum, g.values.grid_of().unit());
                    Total::Real {
                        sum: all,
                        ends: ends.get(at).copied().unwrap_or((f64::NAN, f64::NAN)),
                        rows: *rows,
                    }
                }
                _ => Total::None,
            },
            Sums::Real { sums, ends, .. } => match (sums.sum(at), ends.get(at)) {
                ((_, 0), _) | (_, None) => Total::None,
                ((sum, rows), Some(ends)) => Total::Real {
                    sum,
                    ends: *ends,
                    rows,
                },
            },
        }
    }
}

/// `f` of the cell and the number of each row that has one.
#[inline]
fn each_whole(cells: &[u32], places: &[u32], table: &[i64], mut f: impl FnMut(u32, i64)) {
    for (c, p) in cells.iter().zip(places) {
        match table.get(*p as usize) {
            Some(x) if *x != Added::NO_WHOLE => f(*c, *x),
            _ => {}
        }
    }
}

/// The numbers that `fill` makes of the `len` rows from `from` on, those of the rows `rows` of them first where they are listed.
fn filled<'o>(
    fill: &FillWhole<'_>,
    (from, len, rows): (usize, usize, Option<&[u32]>),
    out: &'o mut [i64; STEP],
) -> &'o [i64] {
    let own = out.get_mut(..len).unwrap_or_default();
    fill(from, own);
    let Some(rows) = rows else { return own };
    // (each is taken from a place no nearer than its own)
    for (to, i) in rows.iter().enumerate() {
        let x = own.get(*i as usize).copied().unwrap_or(Added::NO_WHOLE);
        if let Some(slot) = own.get_mut(to) {
            *slot = x;
        }
    }
    own.get(..rows.len()).unwrap_or_default()
}

/// `f` of the cell of each row that has a number, and that number.
#[inline]
fn each_made(cells: &[u32], own: &[i64], mut f: impl FnMut(u32, i64)) {
    for (c, x) in cells.iter().zip(own) {
        if *x != Added::NO_WHOLE {
            f(*c, *x);
        }
    }
}

#[cfg(test)]
#[path = "onepass_tests.rs"]
mod tests;
