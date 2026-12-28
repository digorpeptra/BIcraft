//! Rows added to the cells that see them as they are read, in the plan by blocks (`docs/batch-evaluation.md`, "Memory,
//! cancellation, roles, caches"): a row belongs to a group of cells, by the columns it leads to one value of and by the class of members it leads to
//! several of; the limits of each of these cells tell which take it. No pair of a row and a cell is written.
//!
//! Role: aggregate row cell (fast-path)

use super::super::super::storage::fan::Fan;
use super::super::super::tuples::Numbers;
use super::group::{real_told, units_told};
use super::*;

/// Places in the table from a row's group to its cells, for each row of the table read.
const PLACES: usize = 4;

/// Places whatever the rows.
const FEW_PLACES: usize = 1 << 20;

/// Places up to which each row may have [`MORE`] of them.
const MANY_PLACES: usize = 1 << 24;

/// Places for each row while they are not many: keys of which one tells the others are multiplied all the same.
const MORE: usize = 16;

/// Pairs given to the sums together.
const TOGETHER: usize = 1 << 10;

/// The numbers of a column by code.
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

/// Bytes of a cell in [`Added`], at most.
const CELL: usize = 80;

impl Added {
    fn new(by: &By, agg: Agg, cells: usize) -> Added {
        let real = matches!(by, By::Real(..));
        let sums = matches!(agg, Agg::Sum | Agg::Avg);
        let ends = matches!(agg, Agg::Min | Agg::Max | Agg::Avg);
        let units = matches!(by, By::Units(..));
        let of = |b: bool| if b { cells } else { 0 };
        Added {
            n: vec![0; cells],
            reals: (real && sums).then(|| scan::CellSums::new(cells)),
            bounds: vec![Bounds::NONE; of(real && ends)],
            units: vec![0; of(units && sums)],
            ends: vec![None; of(units && matches!(agg, Agg::Min | Agg::Max))],
            cells: Vec::with_capacity(TOGETHER),
            values: Vec::with_capacity(TOGETHER),
        }
    }

    /// Counts a row in `cell`.
    #[inline]
    fn count(&mut self, cell: u32) {
        if let Some(n) = self.n.get_mut(cell as usize) {
            *n = n.wrapping_add(1);
        }
    }

    #[inline]
    fn real(&mut self, cell: u32, x: f64) {
        self.count(cell);
        if let Some(b) = self.bounds.get_mut(cell as usize) {
            b.add(x);
        }
        if self.reals.is_some() {
            self.cells.push(cell);
            self.values.push(x);
            if self.cells.len() == TOGETHER {
                self.given();
            }
        }
    }

    #[inline]
    fn unit(&mut self, cell: u32, x: i64, least: bool) {
        self.count(cell);
        if let Some(s) = self.units.get_mut(cell as usize) {
            *s = s.wrapping_add(i128::from(x));
        }
        if let Some(e) = self.ends.get_mut(cell as usize) {
            *e = Some(e.map_or(x, |e| if least { e.min(x) } else { e.max(x) }));
        }
    }

    fn given(&mut self) {
        if let Some(s) = &mut self.reals {
            s.add(&self.cells, &self.values);
        }
        self.cells.clear();
        self.values.clear();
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
            Some(by) => self.in_a_pass((agg, of), (c, by), f),
            None => Ok(None),
        }
    }

    /// The iterator `of` over the rows of a table that lead to several members, in each row of `f`: `body` is computed once for
    /// each value of the one column it reads, and the rows are added up as those of a column are.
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
        let held = !(ctx.among.is_empty() && ctx.rowed.is_empty()) || bridge::way_is_asked();
        if held || self.several(f, *home)?.is_empty() {
            return Ok(None);
        }
        let Some((c, made)) = self.by_code(*home, rows, body, f)? else {
            return Ok(None);
        };
        let (n, len) = (self.eng.rows(*home)?, self.dict(c)?.len());
        let plain = matches!(&made.data, Data::Const(V::Num(_)) | Data::Nums(false, ..));
        let Some((mut xs, blank)) = doubles(&made, len).filter(|_| plain && !made.fails()) else {
            return Ok(None);
        };
        let most = xs.iter().fold(0f64, |m, x| m.max(x.abs()));
        if !most.is_finite() || whole && whole::is_past(most * n as f64) {
            return Ok(None);
        }
        let of_blank = blank.iter().flat_map(|b| b.iter());
        for (x, _) in xs.iter_mut().zip(of_blank).filter(|(_, b)| **b) {
            *x = f64::from_bits(Numbers::BLANK);
        }
        self.in_a_pass((agg, of), (c, By::Real(xs, false)), f)
    }

    /// `agg` of the numbers `by` has for the codes of `c`.
    fn in_a_pass(
        &mut self,
        (agg, of): (Agg, &'static str),
        (c, by): (ColId, By),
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
        let more = n.saturating_mul(MORE).min(MANY_PLACES);
        let most = n.saturating_mul(PLACES).max(FEW_PLACES).max(more);
        // what is asked of the classes of members: which of them each class lets in
        let (asked, count, of_class) = match fans {
            [] if of_members.is_empty() => (None, 1, None),
            [fan] => {
                let Some((asked, lists)) = self.asked_of(fan, &fanned, &of_members, n.max(FEW_PLACES), f)?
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
        self.step(
            f.n,
            places.saturating_mul(4).saturating_add(f.n.saturating_mul(4)),
        )?;
        let mut one = vec![NONE; places];
        let mut alone = true;
        for (i, k) in at.iter().enumerate() {
            if let Some(slot) = one.get_mut(*k as usize) {
                alone &= *slot == NONE;
                *slot = row_number(i);
            }
        }
        let seen = match alone {
            true => Seen::One(one),
            false => {
                drop(one);
                Seen::Lists(super::lists(&Some(Arc::new(at)), f.n, places))
            }
        };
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
        // (a worker has every cell: fewer of them where the cells are many beside the rows)
        let few = n.checked_div(f.n.saturating_mul(4)).unwrap_or(usize::MAX);
        let threads = scan::configured_threads().min(few).max(1);
        self.step(n, threads.saturating_mul(f.n).saturating_mul(CELL))?;
        let least = agg == Agg::Min;
        let classes = of_class.as_ref().map(|(fan, l)| (fan.classes_of_codes(), l));
        let add = |state: &mut Added, b: &scan::RowBlock<'_>| {
            let Some((values, more)) = b.codes.split_first() else {
                return;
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
                let g = b.groups.get(r).map_or(0, |g| *g as usize);
                let within = |cell: u32| {
                    compared.iter().zip(more).all(|(c, codes)| {
                        let x = codes.get(r).and_then(|k| c.numbers.get(*k as usize));
                        match (x, c.limits.get(cell as usize)) {
                            (Some(x), Some((a, b))) => (x >= a) & (x <= b),
                            _ => false,
                        }
                    })
                };
                let code = values.get(r).map_or(0, |k| *k as usize);
                let mut give = |k: usize| {
                    for cell in seen.at(k).iter().copied().filter(|c| within(*c)) {
                        match &by {
                            By::Rows => state.count(cell),
                            By::Real(xs, _) => match xs.get(code) {
                                Some(x) if x.to_bits() != Numbers::BLANK => state.real(cell, *x),
                                _ => {}
                            },
                            By::Units(xs, blank) => {
                                if let (Some(x), Some(false)) = (xs.get(code), blank.get(code)) {
                                    state.unit(cell, *x, least);
                                }
                            }
                        }
                    }
                };
                match &classes {
                    None => give(g),
                    Some((map, lists)) => {
                        let k = class_of.and_then(|c| c.get(r)).copied().unwrap_or(0);
                        let class = map.map_or(k, |m| m.get(k as usize).copied().unwrap_or(0));
                        for q in list(lists, class as usize) {
                            give(g.wrapping_mul(count).wrapping_add(*q as usize));
                        }
                    }
                }
            }
        };
        let cells = f.n;
        let made = scan::row_blocks(&sel, &key, &cols, threads, || Added::new(&by, agg, cells), add);
        let Some(mut made) = made.map(Vec::into_iter) else {
            return Ok(None);
        };
        let Some(mut all) = made.next() else {
            return Ok(None);
        };
        made.for_each(|m| all.merge(m, least));
        all.given();
        filters::took(filters::Taken::Pass);
        let blind = self.blind(f, t)?;
        Ok(Some(built(f.n, |i| {
            let k = all.n.get(i).copied().unwrap_or(0);
            if k == 0 || blind.as_ref().is_some_and(|b| b.get(i) == Some(&true)) {
                return Ok(V::Blank);
            }
            match &by {
                _ if of == "COUNTX" => Ok(V::Num(k as f64)),
                By::Rows => Ok(V::Num(k as f64)),
                By::Real(_, dates) => {
                    let b = all.bounds.get(i).copied().unwrap_or(Bounds::NONE);
                    let sum = || all.reals.as_ref().map_or(0.0, |s| s.sum(i).0.value());
                    Ok(real_told(of, *dates, (b, k), sum))
                }
                By::Units(..) => {
                    let sum = all.units.get(i).copied().unwrap_or(0);
                    units_told(of, sum, k, all.ends.get(i).copied().flatten())
                }
            }
        })))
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
