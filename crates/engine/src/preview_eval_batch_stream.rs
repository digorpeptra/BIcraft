//! Rows added to the cells that see them as they are read, in the plan by blocks (`docs/dev/batch-evaluation.md`, "Memory,
//! cancellation, roles, caches"): a row belongs to a group of cells, by the columns it leads to one value of and by the class of members it leads to
//! several of; the limits of each of these cells tell which take it. No pair of a row and a cell is written.
//!
//! Role: aggregate row cell (fast-path)

use super::super::super::storage::fan::Fan;
use super::super::super::tuples::Numbers;
use super::finer::Partial;
use super::group::{amounts, real_told, units_told};
use super::*;
use bicraft_env::seams::Seam;

#[path = "preview_eval_batch_ordered.rs"]
mod ordered;

/// Places in the table from a row's group to its cells, for each row of the table read.
const PLACES: Seam = Seam::new("batch::stream::PLACES", 4);

/// The part of a table's rows that the common filters leave, at least, for a value to be computed in each of its rows.
const VISIBLE: Seam = Seam::new("batch::stream::VISIBLE", 4);

/// Places whatever the rows.
const FEW_PLACES: Seam = Seam::new("batch::stream::FEW_PLACES", 1 << 20);

/// Places up to which each row may have [`MORE`] of them.
const MANY_PLACES: Seam = Seam::new("batch::stream::MANY_PLACES", 1 << 24);

/// Places for each row while they are not many: keys of which one tells the others are multiplied all the same.
const MORE: Seam = Seam::new("batch::stream::MORE", 16);

/// Combinations of values of the columns read that are counted rather than read one row after the other, and rows for each.
const COMBINED: Seam = Seam::new("batch::stream::COMBINED", 1 << 22);
const ROWS_A_COMBINATION: Seam = crate::preview::seam("batch::stream::ROWS_A_COMBINATION", 8, 1);

/// Pairs given to the sums together.
const TOGETHER: Seam = Seam::new("batch::stream::TOGETHER", 1 << 10);

/// Fewest cells that a row may be in, on average, from which each row is added once, to the stretch between two limits that it
/// is in, and the cells are made of these; and rows for each such stretch of a group.
const MANY_CELLS: Seam = Seam::new("batch::stream::MANY_CELLS", 3);
const ROWS_A_STRETCH: Seam = crate::preview::seam("batch::stream::ROWS_A_STRETCH", 4, 1);

/// What the numbers a pass adds are read by: the code of a column in each row, or the row itself.
#[derive(Clone, Copy)]
enum ReadBy {
    Codes,
    Rows,
}

/// The numbers of a column by code, or those of each row.
enum By {
    /// Rows are counted, whatever they hold.
    Rows,
    /// ([`Numbers::BLANK`] stands for a blank.)
    Real(Vec<f64>, bool),
    Units(Vec<i64>, Vec<bool>),
}

/// A column compared with the limits of each cell: the numbers of its values, by the code of the column that the rows read for it.
struct Compared {
    col: ColId,
    reads: ColId,
    numbers: Vec<f64>,
    limits: Vec<(f64, f64)>,
}

/// What a worker has added up, by cell.
struct Added {
    n: Vec<u64>,
    reals: Option<scan::CellSums>,
    bounds: Vec<Bounds>,
    units: Vec<i128>,
    ends: Vec<Option<i64>>,
    /// Pairs not given to the sums yet.
    cells: Vec<u32>,
    values: Vec<f64>,
}

/// What a cell has: its rows, their sum, their ends; amounts, in units.
#[derive(Clone)]
struct Cell {
    n: u64,
    sum: scan::RealSum,
    bounds: Bounds,
    units: i128,
    end: Option<i64>,
}

impl Cell {
    const NONE: Cell = Cell {
        n: 0,
        sum: scan::RealSum::NEW,
        bounds: Bounds::NONE,
        units: 0,
        end: None,
    };

    fn merge(&mut self, other: &Cell, least: bool) {
        if other.n == 0 {
            return;
        }
        self.n = self.n.saturating_add(other.n);
        self.sum.merge(&other.sum);
        self.bounds.merge(&other.bounds);
        self.units = self.units.saturating_add(other.units);
        self.end = match (self.end, other.end) {
            (Some(a), Some(b)) => Some(if least { a.min(b) } else { a.max(b) }),
            (a, b) => a.or(b),
        };
    }
}

/// The stretches that the limits of the cells cut the numbers of a column in: a row is in one, a cell is made of those next to one
/// another between its two limits.
struct Stretches {
    /// The stretch of each number, by code ([`NONE`]: no cell takes it).
    of: Vec<u32>,
    count: usize,
    /// The first stretch of each cell, and the one after the last.
    cells: Vec<(u32, u32)>,
}

impl Stretches {
    fn of(c: &Compared) -> Stretches {
        // (each limit is kept: a number is before the first one it is under, or on it)
        let mut from: Vec<f64> = Vec::with_capacity(c.limits.len().saturating_mul(2));
        for (a, b) in c.limits.iter().filter(|(a, b)| a <= b) {
            from.push(*a);
            from.extend((*b < f64::INFINITY).then(|| b.next_up()));
        }
        from.sort_unstable_by(f64::total_cmp);
        from.dedup();
        let before = |x: f64| from.partition_point(|y| *y <= x);
        let of = |x: &f64| match x.is_nan() {
            true => NONE,
            false => before(*x).checked_sub(1).map_or(NONE, row_number),
        };
        let cell = |(a, b): &(f64, f64)| match a <= b {
            false => (0, 0),
            true => (
                row_number(before(*a).saturating_sub(1)),
                match *b < f64::INFINITY {
                    true => row_number(before(b.next_up()).saturating_sub(1)),
                    false => row_number(from.len()),
                },
            ),
        };
        Stretches {
            of: c.numbers.iter().map(of).collect(),
            count: from.len(),
            cells: c.limits.iter().map(cell).collect(),
        }
    }
}

/// Bytes of a cell in [`Added`], at most.
const CELL: usize = 80;

impl Added {
    fn new(by: &By, agg: Agg, cells: usize) -> Added {
        let real = matches!(by, By::Real(..));
        let sums = matches!(agg, Agg::Sum | Agg::Avg);
        let ends = matches!(agg, Agg::Min | Agg::Max);
        let units = matches!(by, By::Units(..));
        let of = |b: bool| if b { cells } else { 0 };
        Added {
            n: vec![0; cells],
            reals: (real && sums).then(|| scan::CellSums::new(cells)),
            bounds: vec![Bounds::NONE; of(real && ends)],
            units: vec![0; of(units && sums)],
            ends: vec![None; of(units && matches!(agg, Agg::Min | Agg::Max))],
            cells: Vec::with_capacity(TOGETHER.get()),
            values: Vec::with_capacity(TOGETHER.get()),
        }
    }

    /// Counts `times` rows in `cell`.
    #[inline]
    fn count(&mut self, cell: u32, times: u32) {
        if let Some(n) = self.n.get_mut(cell as usize) {
            *n = n.wrapping_add(times.into());
        }
    }

    #[inline]
    fn real(&mut self, cell: u32, x: f64) {
        self.count(cell, 1);
        if let Some(b) = self.bounds.get_mut(cell as usize) {
            b.add(x);
        }
        if self.reals.is_some() {
            self.cells.push(cell);
            self.values.push(x);
            if self.cells.len() == TOGETHER.get() {
                self.given();
            }
        }
    }

    #[inline]
    fn unit(&mut self, cell: u32, x: i64, least: bool, times: u32) {
        self.count(cell, times);
        if let Some(s) = self.units.get_mut(cell as usize) {
            *s = s.wrapping_add(i128::from(x).wrapping_mul(times.into()));
        }
        if let Some(e) = self.ends.get_mut(cell as usize) {
            *e = Some(e.map_or(x, |e| if least { e.min(x) } else { e.max(x) }));
        }
    }

    /// `x` as many times as `times` says: the same exact sum by the powers of two that it is made of.
    fn real_times(&mut self, cell: u32, x: f64, times: u32) {
        self.count(cell, times);
        if let Some(b) = self.bounds.get_mut(cell as usize) {
            b.add(x);
        }
        let mut left = if self.reals.is_some() { times } else { 0 };
        while left != 0 {
            self.cells.push(cell);
            self.values.push(x * f64::from(1u32 << left.trailing_zeros()));
            left &= left.wrapping_sub(1);
        }
        if self.cells.len() >= TOGETHER.get() {
            self.given();
        }
    }

    fn given(&mut self) {
        if let Some(s) = &mut self.reals {
            s.add(&self.cells, &self.values);
        }
        self.cells.clear();
        self.values.clear();
    }

    /// What the cell `i` has.
    fn cell(&self, i: usize) -> Cell {
        let sum = |s: &scan::CellSums| s.sum(i).0;
        Cell {
            n: self.n.get(i).copied().unwrap_or(0),
            sum: self.reals.as_ref().map_or(scan::RealSum::NEW, sum),
            bounds: self.bounds.get(i).copied().unwrap_or(Bounds::NONE),
            units: self.units.get(i).copied().unwrap_or(0),
            end: self.ends.get(i).copied().flatten(),
        }
    }

    fn merge(&mut self, mut other: Added, least: bool) {
        self.given();
        other.given();
        self.n
            .iter_mut()
            .zip(&other.n)
            .for_each(|(a, b)| *a = a.saturating_add(*b));
        if let (Some(a), Some(b)) = (&mut self.reals, &mut other.reals) {
            a.merge(b);
        }
        self.bounds
            .iter_mut()
            .zip(&other.bounds)
            .for_each(|(a, b)| a.merge(b));
        self.units
            .iter_mut()
            .zip(&other.units)
            .for_each(|(a, b)| *a = a.saturating_add(*b));
        for (a, b) in self.ends.iter_mut().zip(&other.ends) {
            *a = match (*a, *b) {
                (Some(a), Some(b)) => Some(if least { a.min(b) } else { a.max(b) }),
                (a, b) => a.or(b),
            };
        }
    }
}

/// The cells of each place: one, or a list.
enum Seen {
    One(Vec<u32>),
    Lists(Lists),
}

impl Seen {
    #[inline]
    fn at(&self, k: usize) -> &[u32] {
        match self {
            Seen::One(v) => match v.get(k..k.saturating_add(1)) {
                Some([c]) if *c == NONE => &[],
                Some(one) => one,
                None => &[],
            },
            Seen::Lists(l) => list(l, k),
        }
    }
}

/// The combinations of a row's group and of its codes in the columns read, numbered.
struct Combined {
    /// The different columns read, by the place of the first of each, and their codes.
    own: Vec<(usize, usize)>,
    /// Which of these each column read is.
    of: Vec<usize>,
    all: usize,
}

impl Combined {
    /// `None`: too many.
    fn of(ids: &[ColId], read: &[Arc<super::super::super::ColData>], groups: usize) -> Option<Combined> {
        let (mut own, mut of) = (Vec::<(usize, usize)>::new(), Vec::with_capacity(ids.len()));
        let mut all = groups.max(1);
        for (i, id) in ids.iter().enumerate().looking() {
            let had = own.iter().position(|(k, _)| ids.get(*k) == Some(id));
            of.push(had.unwrap_or(own.len()));
            if had.is_none() {
                let card = read.get(i)?.values.len().max(1);
                own.push((i, card));
                all = all.checked_mul(card).filter(|n| *n <= COMBINED.get())?;
            }
        }
        Some(Combined { own, of, all })
    }

    /// Whether `n` rows are many beside the combinations.
    fn fits(&self, n: usize) -> bool {
        u32::try_from(n).is_ok() && self.all.saturating_mul(ROWS_A_COMBINATION.get()) <= n
    }

    /// The rows of each combination.
    fn counted(
        &self,
        sel: &scan::Selection<'_>,
        key: &scan::Key<'_>,
        cols: &[scan::Col<'_>],
    ) -> Option<Vec<u32>> {
        let own: Vec<scan::Col<'_>> = (self.own.iter())
            .filter_map(|(i, _)| cols.get(*i).copied())
            .collect();
        let add = |(counts, at): &mut (Vec<u32>, Vec<u32>), b: &scan::RowBlock<'_>| {
            at.clear();
            at.extend_from_slice(b.groups);
            for (codes, (_, card)) in b.codes.iter().zip(&self.own) {
                let card = u32::try_from(*card).unwrap_or(1);
                for (a, k) in at.iter_mut().zip(codes) {
                    *a = a.wrapping_mul(card).wrapping_add(*k);
                }
            }
            for r in b.kept {
                let slot = at.get(*r as usize).and_then(|k| counts.get_mut(*k as usize));
                if let Some(n) = slot {
                    *n = n.wrapping_add(1);
                }
            }
        };
        let make = || (vec![0u32; self.all], Vec::new());
        let made = scan::row_blocks(sel, key, &own, scan::configured_threads(), make, add)?;
        let mut made = made.into_iter().map(|(counts, _)| counts);
        let mut all = made.next()?;
        for m in made {
            all.iter_mut().zip(m).for_each(|(a, b)| *a = a.wrapping_add(b));
        }
        Some(all)
    }

    /// The code that the combination `i` has in the column read `c`.
    #[inline]
    fn code(&self, i: usize, c: usize) -> Option<u32> {
        let at = *self.of.get(c)?;
        let below =
            (self.own.iter().skip(at.saturating_add(1))).fold(1usize, |n, (_, card)| n.saturating_mul(*card));
        let card = self.own.get(at)?.1;
        u32::try_from(i.checked_div(below)?.checked_rem(card)?).ok()
    }

    fn group(&self, i: usize) -> u32 {
        let below = self
            .own
            .iter()
            .fold(1usize, |n, (_, card)| n.saturating_mul(*card));
        i.checked_div(below).map_or(0, row_number)
    }
}

/// The `len` values of `c`, decimal numbers and blanks ([`Numbers::BLANK`]), of `n` rows; `None`: others, or (`whole`) whole numbers whose sum may be
/// more than a double holds.
fn real_numbers(c: &Column, len: usize, (whole, n): (bool, usize)) -> Option<Vec<f64>> {
    let numbers = |d: &Data| matches!(d, Data::Const(V::Num(_)) | Data::Nums(false, ..));
    let plain = numbers(&c.data) || matches!(&c.data, Data::Coded(d, _) if numbers(&d.all().data));
    let (mut xs, blank) = doubles(c, len).filter(|_| plain && !c.fails())?;
    let most = xs.iter().fold(0f64, |m, x| m.max(x.abs()));
    if !most.is_finite() || whole && whole::is_past(most * n as f64) {
        return None;
    }
    let of_blank = blank.iter().flat_map(|b| b.iter());
    for (x, _) in xs.iter_mut().zip(of_blank).filter(|(_, b)| **b) {
        *x = f64::from_bits(Numbers::BLANK);
    }
    Some(xs)
}

impl Run<'_, '_, '_> {
    /// `agg(c)` in each row of `f`, whose conditions compare numbers with values of the row, by one pass over the rows of
    /// the table: each is given to the cells of its group whose limits it is within. `None`: another aggregation or comparison,
    /// or groups of too many.
    pub(super) fn aggregated_in_a_pass(&mut self, agg: Agg, c: ColId, f: &Rc<Frame>) -> Out<Option<Column>> {
        let of = match agg {
            Agg::Sum => "SUMX",
            Agg::Avg => "AVERAGEX",
            Agg::Min => "MINX",
            Agg::Max => "MAXX",
            Agg::Count | Agg::CountRows => "COUNTX",
            _ => return Ok(None),
        };
        let ctx = Rc::clone(&f.ctx);
        if !(ctx.among.is_empty() && ctx.rowed.is_empty()) || bridge::way_is_asked() {
            return Ok(None);
        }
        let n = self.eng.rows(self.eng.col_table(c)?)?;
        match self.numbers_added(agg, c, n)? {
            Some(by) => self.in_a_pass((agg, of), (c, by, ReadBy::Codes), f),
            None => Ok(None),
        }
    }

    /// The iterator `of` over the rows of a table that lead to several members, or that conditions compare with a value of the cell, in
    /// each row of `f`: `body` is computed once for each value of the one column it reads, or for each row, and the rows are added up as
    /// those of a column are.
    pub(super) fn expressed_in_a_pass(
        &mut self,
        (of, whole): (&'static str, bool),
        t: &T,
        (rows, body): (Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let agg = match of {
            "SUMX" => Agg::Sum,
            "AVERAGEX" => Agg::Avg,
            "MINX" => Agg::Min,
            "MAXX" => Agg::Max,
            "COUNTX" => Agg::Count,
            _ => return Ok(None),
        };
        let T::Model(home, false) = t else {
            return Ok(None);
        };
        let ctx = Rc::clone(&f.ctx);
        if !(ctx.among.is_empty() && ctx.rowed.is_empty()) || bridge::way_is_asked() {
            return Ok(None);
        }
        let several = !self.several(f, *home)?.is_empty();
        if !several && self.tests_on(f, *home)?.is_empty() {
            return Ok(None);
        }
        let n = self.eng.rows(*home)?;
        let Some((c, made)) = self.by_code(*home, rows, body, f)? else {
            // (what half of a question told, the other half would)
            if several || self.no_pass == Some(rows) {
                return Ok(None);
            }
            let made = match self.numbers_by_row(*home, (rows, body), whole, f)? {
                Some((c, by)) => self.in_a_pass((agg, of), (c, by, ReadBy::Rows), f)?,
                None => None,
            };
            if made.is_none() {
                self.no_pass = Some(rows);
            }
            return Ok(made);
        };
        let len = self.dict(c)?.len();
        match real_numbers(&made, len, (whole, n)) {
            Some(xs) => self.in_a_pass((agg, of), (c, By::Real(xs, false), ReadBy::Codes), f),
            None => Ok(None),
        }
    }

    /// The numbers that `body` is in the rows of the table `t`, and a column of the table; `None`: it depends on the row of `f`, is no
    /// number, or the common filters leave few rows, whose values alone are to be computed.
    fn numbers_by_row(
        &mut self,
        t: TabId,
        (rows, body): (Rows, &X),
        whole: bool,
        f: &Rc<Frame>,
    ) -> Out<Option<(ColId, By)>> {
        let needs = self.outer(rows, |r, n| r.needs_x(body, &HashSet::new(), n));
        let Some(c) = self.eng.value_cols(t).first().copied().filter(|_| needs.none()) else {
            return Ok(None);
        };
        let n = self.eng.rows(t)?;
        if n == 0 || self.visible(f, t)?.0.saturating_mul(VISIBLE.get()) < n {
            return Ok(None);
        }
        let one = Frame::new(
            1,
            Some((Rc::clone(f), Some(Arc::new(vec![0])))),
            Rc::clone(&f.ctx),
        );
        let all = Tables::one(Rel {
            n,
            cols: Vec::new(),
            model: Some((t, None)),
        });
        let (inner, _) = self.opened(all, rows, &one, &needs)?;
        let made = self.scalar(body, &inner)?;
        // (a row that no cell sees may be the one that fails)
        if made.fails() {
            return Ok(None);
        }
        self.step(n, n.saturating_mul(9))?;
        let by = match amounts(&made) {
            Some((xs, blank)) => Some(By::Units(xs, blank.unwrap_or_else(|| vec![false; n]))),
            None => real_numbers(&made, n, (whole, n)).map(|xs| By::Real(xs, false)),
        };
        Ok(by.map(|by| (c, by)))
    }

    /// `agg` of the numbers `by` has for the codes of `c`, or for the rows of its table.
    fn in_a_pass(
        &mut self,
        (agg, of): (Agg, &'static str),
        (c, by, from): (ColId, By, ReadBy),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let ctx = Rc::clone(&f.ctx);
        let t = self.eng.col_table(c)?;
        let n = self.eng.rows(t)?;
        let several = self.several(f, t)?;
        let fans = match several.is_empty() {
            true => None,
            false => match self.members(&ctx.base, t, &several, f.n)? {
                Some(fans) => Some(fans),
                None => return Ok(None),
            },
        };
        let fans: &[Fan] = fans.as_ref().map_or(&[], |f| f.as_slice());
        // the group of a row, and the place of a cell
        let reaching = self.reaching(f, t)?;
        let (mut luts, mut codes, mut fanned) = (Vec::new(), Vec::new(), Vec::new());
        for (col, own) in &reaching {
            match self.led(&ctx.base, t, *col)?.filter(|_| !several.contains(col)) {
                Some(lut) => {
                    luts.push(lut);
                    codes.push(Arc::clone(own));
                }
                None => fanned.push((*col, Arc::clone(own))),
            }
        }
        let on = self.tests_on(f, t)?;
        let tests: Vec<&When> = on.iter().filter_map(|i| ctx.when.get(*i)).collect();
        let (of_members, own): (Vec<&When>, Vec<&When>) =
            tests.into_iter().partition(|w| several.contains(&w.col));
        // (the limits of each cell, column by column; the numbers compared by the code read in the rows)
        let mut compared: Vec<Compared> = Vec::new();
        for w in &own {
            if compared.iter().any(|c| c.col == w.col) {
                continue;
            }
            let of_col: Vec<&When> = own.iter().copied().filter(|x| x.col == w.col).collect();
            let Some(limits) = self.limits(&of_col, f)? else {
                return Ok(None);
            };
            let (Some(xs), Some(lut)) = (self.numbers_of_codes(w.col)?, self.led(&ctx.base, t, w.col)?)
            else {
                return Ok(None);
            };
            // (by the code that a row of the table read holds)
            let mut to: Vec<u32> = (0..self.eng.col(lut.reads())?.values.len())
                .map(row_number)
                .collect();
            self.step(to.len(), to.len().saturating_mul(8))?;
            lut.make();
            lut.grouped(&mut to);
            let x = |k: &u32| xs.get(*k as usize).copied().unwrap_or(f64::NAN);
            compared.push(Compared {
                col: w.col,
                reads: lut.reads(),
                numbers: to.iter().map(x).collect(),
                limits,
            });
        }
        let groups = luts.iter().fold(1usize, |g, l| g.saturating_mul(l.card.max(1)));
        let more = n.saturating_mul(MORE.get()).min(MANY_PLACES.get());
        let most = n.saturating_mul(PLACES.get()).max(FEW_PLACES.get()).max(more);
        // what is asked of the classes of members: which of them each class lets in
        let (asked, count, of_class) = match fans {
            [] if of_members.is_empty() => (None, 1, None),
            [fan] => {
                let Some((asked, lists)) =
                    self.asked_of(fan, &fanned, &of_members, n.max(FEW_PLACES.get()), f)?
                else {
                    return Ok(None);
                };
                let count = lists.0.len().saturating_sub(1);
                // by class, the things asked it meets
                let (mut thing, mut class) = (Vec::new(), Vec::new());
                for k in 0..count {
                    let own = list(&lists, k);
                    class.extend_from_slice(own);
                    thing.resize(class.len(), row_number(k));
                }
                let met = super::lists(&Some(Arc::new(class.clone())), class.len(), fan.classes());
                let things = gathered(&thing, &met.1);
                (Some(asked), count, Some((fan, (met.0, things))))
            }
            _ => return Ok(None),
        };
        let places = groups.saturating_mul(count.max(1));
        if places > most {
            return Ok(None);
        }
        let at = pool::table(f.n, |i| {
            let digits = luts.iter().zip(&codes);
            let g = digits.fold(0usize, |g, (l, k)| {
                let code = k.get(i).map_or(0, |k| *k as usize);
                g.wrapping_mul(l.card.max(1))
                    .wrapping_add(code.min(l.card.saturating_sub(1)))
            });
            let k = asked.as_ref().and_then(|a| a.get(i)).map_or(0, |k| *k as usize);
            row_number(g.wrapping_mul(count.max(1)).wrapping_add(k))
        });
        let at = Arc::new(at);
        self.step(
            f.n,
            places.saturating_mul(4).saturating_add(f.n.saturating_mul(4)),
        )?;
        let mut one = vec![NONE; places];
        let mut alone = true;
        for (i, k) in at.iter().enumerate().looking() {
            if let Some(slot) = one.get_mut(*k as usize) {
                alone &= *slot == NONE;
                *slot = row_number(i);
            }
        }
        let seen = match alone {
            true => Seen::One(one),
            false => {
                drop(one);
                Seen::Lists(super::lists(&Some(Arc::clone(&at)), f.n, places))
            }
        };
        // (rows that many cells take are added once, by the stretch between two limits, and the cells made of these)
        let stretches = match (compared.as_slice(), alone) {
            ([only], false)
                if f.n >= places.min(n).saturating_mul(MANY_CELLS.get())
                    && places.saturating_mul(ROWS_A_STRETCH.get()) <= n =>
            {
                let s = Stretches::of(only);
                let made = places.saturating_mul(s.count);
                (made.saturating_mul(ROWS_A_STRETCH.get()) <= n).then_some(s)
            }
            _ => None,
        };
        // (those of cells that begin with one another are gone through once for all of them)
        let stretches = stretches.filter(|s| {
            let each = |(a, b): &(u32, u32)| b.saturating_sub(*a) as usize;
            let mut from = s.cells.iter().filter(|(a, b)| a < b).map(|(a, _)| *a);
            let first = from.next();
            from.all(|a| Some(a) == first) || s.cells.iter().map(each).sum::<usize>() <= n
        });
        let cells = stretches.as_ref().map_or(f.n, |s| places.saturating_mul(s.count));
        let mask = self.eng.mask(&ctx.base, t)?;
        // the columns the pass reads
        let mut datas = Vec::with_capacity(luts.len());
        for l in &luts {
            datas.push(self.eng.col(l.reads())?);
        }
        let parts = luts.iter().zip(&datas).map(|(l, d)| l.part(d)).collect();
        let Some(key) = scan::Key::new(parts) else {
            return Ok(None);
        };
        let mut read = vec![self.eng.col(c)?];
        for c in &compared {
            read.push(self.eng.col(c.reads)?);
        }
        if let Some((fan, _)) = &of_class {
            read.push(self.eng.col(fan.reads())?);
        }
        let cols: Vec<scan::Col<'_>> = read.iter().map(|d| d.codes.col()).collect();
        let sel = scan::Selection {
            masks: mask.iter().filter_map(|m| m.get(..n)).collect(),
            ..scan::Selection::all(n)
        };
        // (or put in order, where many cells see the rows of a place)
        let ordered = match (&seen, compared.as_slice(), &of_class, &stretches) {
            (Seen::Lists(seen), [only], None, None) if ordered::pays(seen, places, n) => {
                self.step(
                    n,
                    n.saturating_mul(ordered::ROW)
                        .saturating_add(places.saturating_mul(8)),
                )?;
                ordered::Ordered::of((&sel, &key, &cols), (seen, places), only, (agg, c, &by, from), n)
            }
            _ => None,
        };
        if let (Some(rows), [only]) = (&ordered, compared.as_slice()) {
            filters::took(filters::Taken::Ordered);
            let cell = |i: usize| {
                let limits = only.limits.get(i).copied().unwrap_or((1.0, 0.0));
                rows.cell(at.get(i).map_or(usize::MAX, |k| *k as usize), limits)
            };
            return self.cells_told((of, &by), &cell, (f, t));
        }
        // (a worker has every cell: fewer of them where the cells are many beside the rows)
        let few = n.checked_div(cells.saturating_mul(4)).unwrap_or(usize::MAX);
        let threads = scan::configured_threads().min(few).max(1);
        self.step(n, threads.saturating_mul(cells).saturating_mul(CELL))?;
        let least = agg == Agg::Min;
        let classes = of_class.as_ref().map(|(fan, l)| (fan.classes_of_codes(), l));
        // (`times` rows of the group `g`, whose code in each of the columns read `at` tells)
        let row = |state: &mut Added, g: u32, at: &dyn Fn(usize) -> Option<u32>, times: u32| {
            let within = |cell: u32| {
                compared.iter().zip(1..).all(|(c, k)| {
                    let x = at(k).and_then(|k| c.numbers.get(k as usize));
                    match (x, c.limits.get(cell as usize)) {
                        (Some(x), Some((a, b))) => (x >= a) & (x <= b),
                        _ => false,
                    }
                })
            };
            let code = at(0).map_or(0, |k| k as usize);
            let to_cell = |state: &mut Added, cell: u32| match &by {
                By::Rows => state.count(cell, times),
                By::Real(xs, _) => match xs.get(code) {
                    Some(x) if x.to_bits() != Numbers::BLANK => match times {
                        1 => state.real(cell, *x),
                        _ => state.real_times(cell, *x, times),
                    },
                    _ => {}
                },
                By::Units(xs, blank) => {
                    if let (Some(x), Some(false)) = (xs.get(code), blank.get(code)) {
                        state.unit(cell, *x, least, times);
                    }
                }
            };
            let stretch = stretches.as_ref().map(|s| {
                let own = at(1).and_then(|k| s.of.get(k as usize)).copied();
                (own.filter(|own| *own != NONE), s.count)
            });
            let mut give = |k: usize| match stretch {
                Some((None, _)) => {}
                Some((Some(own), count)) => {
                    let place = k.wrapping_mul(count).wrapping_add(own as usize);
                    to_cell(state, row_number(place));
                }
                None => {
                    for cell in seen.at(k).iter().copied().filter(|c| within(*c)) {
                        to_cell(state, cell);
                    }
                }
            };
            match &classes {
                None => give(g as usize),
                Some((map, lists)) => {
                    let k = at(compared.len().saturating_add(1)).unwrap_or(0);
                    let class = map.map_or(k, |m| m.get(k as usize).copied().unwrap_or(0));
                    for q in list(lists, class as usize) {
                        give((g as usize).wrapping_mul(count).wrapping_add(*q as usize));
                    }
                }
            }
        };
        let add = |state: &mut Added, b: &scan::RowBlock<'_>| {
            let Some((values, more)) = b.codes.split_first() else {
                return;
            };
            let own: Vec<u32>;
            let values = match from {
                ReadBy::Codes => values,
                ReadBy::Rows => {
                    own = (0..values.len())
                        .map(|i| row_number(b.from.saturating_add(i)))
                        .collect();
                    &own
                }
            };
            let class_of = more.get(compared.len());
            // (one cell for each place, and one column compared: what nearly every question asks)
            if let (Seen::One(cells), [only], By::Real(xs, _), [on, ..]) =
                (&seen, compared.as_slice(), &by, more)
            {
                for r in b.kept {
                    let r = *r as usize;
                    let x = values.get(r).and_then(|k| xs.get(*k as usize)).copied();
                    let y = on.get(r).and_then(|k| only.numbers.get(*k as usize)).copied();
                    let (Some(x), Some(y)) = (x.filter(|x| x.to_bits() != Numbers::BLANK), y) else {
                        continue;
                    };
                    let g = b.groups.get(r).map_or(0, |g| *g as usize);
                    let mut give = |k: usize| {
                        let cell = cells.get(k).copied().unwrap_or(NONE);
                        // (no cell has no limits)
                        if let Some((least, most)) = only.limits.get(cell as usize)
                            && (y >= *least) & (y <= *most)
                        {
                            state.real(cell, x);
                        }
                    };
                    match &classes {
                        None => give(g),
                        Some((map, lists)) => {
                            let k = class_of.and_then(|c| c.get(r)).copied().unwrap_or(0);
                            let class = map.map_or(k, |m| m.get(k as usize).copied().unwrap_or(0));
                            let from = g.wrapping_mul(count);
                            for q in list(lists, class as usize) {
                                give(from.wrapping_add(*q as usize));
                            }
                        }
                    }
                }
                return;
            }
            for r in b.kept {
                let r = *r as usize;
                let at = |c: usize| match c {
                    0 => values.get(r).copied(),
                    c => b.codes.get(c).and_then(|k| k.get(r)).copied(),
                };
                row(state, b.groups.get(r).copied().unwrap_or(0), &at, 1);
            }
        };
        // (values that come together in many rows are counted first: a row is then one count, and the cells are given each
        // combination once)
        let small = match &by {
            By::Real(xs, _) => (xs.iter()).all(|x| x.is_nan() || (x * f64::from(u32::MAX)).is_finite()),
            _ => true,
        };
        let mut ids = vec![c];
        ids.extend(compared.iter().map(|c| c.reads));
        ids.extend(of_class.iter().map(|(fan, _)| fan.reads()));
        let combined =
            Combined::of(&ids, &read, groups).filter(|k| small && matches!(from, ReadBy::Codes) && k.fits(n));
        let made = match &combined {
            Some(k) => {
                self.step(
                    n,
                    scan::configured_threads().saturating_mul(k.all).saturating_mul(4),
                )?;
                let mut state = Added::new(&by, agg, cells);
                let Some(counted) = k.counted(&sel, &key, &cols) else {
                    return Ok(None);
                };
                self.step(k.all, 0)?;
                filters::took(filters::Taken::Counted);
                for (i, times) in counted.iter().enumerate().filter(|(_, times)| **times > 0) {
                    let at = |c: usize| k.code(i, c);
                    row(&mut state, k.group(i), &at, *times);
                }
                Some(vec![state])
            }
            None => scan::row_blocks(&sel, &key, &cols, threads, || Added::new(&by, agg, cells), add),
        };
        let Some(mut made) = made.map(Vec::into_iter) else {
            return Ok(None);
        };
        let Some(mut all) = made.next() else {
            return Ok(None);
        };
        made.for_each(|m| all.merge(m, least));
        all.given();
        filters::took(filters::Taken::Pass);
        let got = match &stretches {
            None => None,
            Some(s) => Some(self.of_stretches(&all, s, (&seen, places), least)?),
        };
        let cell = |i: usize| match &got {
            None => all.cell(i),
            Some(got) => got.get(i).cloned().unwrap_or(Cell::NONE),
        };
        self.cells_told((of, &by), &cell, (f, t))
    }

    /// What `of` gives in each row of `f`, whose cell of the table `t` is told by `cell`.
    fn cells_told(
        &mut self,
        (of, by): (&'static str, &By),
        cell: &(dyn Fn(usize) -> Cell + Sync),
        (f, t): (&Rc<Frame>, TabId),
    ) -> Out<Option<Column>> {
        let blind = self.blind(f, t)?;
        let hidden = |i: usize| blind.as_ref().is_some_and(|b| b.get(i) == Some(&true));
        let cell = |i: usize| if hidden(i) { Cell::NONE } else { cell(i) };
        if self.keeps_partial(f.n) {
            let own = (0..f.n).map(cell);
            self.partial = Some(match by {
                By::Units(..) => Partial::Units(own.map(|c| (c.units, c.n, c.end)).collect()),
                By::Rows => Partial::Real(false, own.map(|c| (c.sum, c.n, c.bounds)).collect()),
                By::Real(_, dates) => Partial::Real(*dates, own.map(|c| (c.sum, c.n, c.bounds)).collect()),
            });
        }
        Ok(Some(built(f.n, |i| {
            let c = cell(i);
            match by {
                _ if c.n == 0 => Ok(V::Blank),
                _ if of == "COUNTX" => Ok(V::Num(c.n as f64)),
                By::Rows => Ok(V::Num(c.n as f64)),
                By::Real(_, dates) => Ok(real_told(of, *dates, (c.bounds, c.n), || c.sum.value())),
                By::Units(..) => units_told(of, c.units, c.n, c.end),
            }
        })))
    }

    /// The cells of each of the `places`, made of what each stretch of it has: those that begin together by going
    /// through the stretches once.
    fn of_stretches(
        &mut self,
        all: &Added,
        s: &Stretches,
        (seen, places): (&Seen, usize),
        least: bool,
    ) -> Out<Vec<Cell>> {
        let own = |place: usize, i: usize| all.cell(place.saturating_mul(s.count).saturating_add(i));
        let mut out = vec![Cell::NONE; s.cells.len()];
        self.step(
            places.saturating_mul(s.count),
            out.len().saturating_mul(std::mem::size_of::<Cell>()),
        )?;
        for place in 0..places {
            let mut cells: Vec<u32> = seen.at(place).to_vec();
            let limits = |c: &u32| s.cells.get(*c as usize).copied().unwrap_or((0, 0));
            // (by where they begin, then by where they end: each goes on from the one before it where that begins with it)
            cells.sort_unstable_by_key(limits);
            let (mut from, mut upto, mut sum) = (0u32, 0u32, Cell::NONE);
            for c in cells {
                let (a, b) = limits(&c);
                if a != from || b < upto {
                    (from, upto, sum) = (a, a, Cell::NONE);
                }
                for i in upto.max(a)..b {
                    sum.merge(&own(place, i as usize), least);
                }
                upto = b.max(upto);
                if let Some(slot) = out.get_mut(c as usize).filter(|_| b > a) {
                    *slot = sum.clone();
                }
            }
        }
        Ok(out)
    }

    /// The numbers `agg(c)` adds, by code. `None`: values of another kind, or whose sum over `n` rows depends on their type.
    fn numbers_added(&mut self, agg: Agg, c: ColId, n: usize) -> Out<Option<By>> {
        if agg == Agg::CountRows {
            return Ok(Some(By::Rows));
        }
        let d = self.dict(c)?;
        let len = d.len();
        self.step(len, len.saturating_mul(9))?;
        let all = d.all();
        Ok(match &all.data {
            Data::Units(v, blank) => {
                let blank = blank.as_ref().map_or_else(|| vec![false; len], |b| b.to_vec());
                Some(By::Units(v.to_vec(), blank))
            }
            Data::Nums(dates, ..) => {
                let Some((mut xs, blank)) = doubles(all, len) else {
                    return Ok(None);
                };
                let most = xs.iter().fold(0f64, |m, x| m.max(x.abs()));
                let whole = self.eng.col_type(c) == Some(bicraft_model::DataType::Int64);
                if !most.is_finite() || whole && whole::is_past(most * n as f64) {
                    return Ok(None);
                }
                let of_blank = blank.iter().flat_map(|b| b.iter());
                for (x, _) in xs.iter_mut().zip(of_blank).filter(|(_, b)| **b) {
                    *x = f64::from_bits(Numbers::BLANK);
                }
                Some(By::Real(xs, *dates))
            }
            _ => None,
        })
    }
}
