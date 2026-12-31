//! The first cells of a grouping whose list the query's memory does not hold (`docs/dev/batch-evaluation.md`, "Memory,
//! cancellation, roles, caches"; G932): listed a range of the values of one of its columns at a time, the first ones of
//! each range beside those before.
//!
//! - Every cell has one value of the column, so it is in one range: the first cells of the whole are among the first of each.
//! - The range is a filter on what is listed alone. The values are those of the cells under the grouping's own filters:
//!   `ALL` or `ALLSELECTED` in a measure see no range.
//! - Where the order asked begins with a column of the grouping, the ranges are those of its values in that order: once one
//!   holds as many cells as asked, those after it hold none of the first, and are not read.
//! - Whole groups past the memory go by regions (`preview_eval_batch_regions.rs`), which keep the rows of each part. The two never
//!   nest: of what regions may take, the ranges are tried first where the order asked begins with a column, for they stop early.
//! - Each range reads the tables again: too many are refused as halves of cells are ([`Run::may_read_again`]).
//!
//! Role: select dax-expression cell

use super::super::super::mem::Charge;
use super::super::plan::Cells;
use super::cells::First;
use super::pages::{Asked, named};
use super::*;

/// The values of a column whose cells alone are listed.
#[derive(Clone)]
pub(super) struct Part {
    col: ColId,
    codes: Vec<u32>,
}

/// The values of a column cut in ranges.
struct Cut {
    col: ColId,
    /// How many there are.
    values: usize,
    /// Their codes in the order the cells are asked in, and the place of each; `None`: as they are numbered.
    ordered: Option<(Vec<u32>, Vec<u64>)>,
    _held: Charge,
}

impl Cut {
    fn codes(&self, from: usize, to: usize) -> Vec<u32> {
        match &self.ordered {
            Some((codes, _)) => codes.get(from..to).unwrap_or_default().to_vec(),
            None => (row_number(from)..row_number(to)).collect(),
        }
    }

    /// The end of a range of some `len` values from `from`: those that tie are not cut apart.
    fn end(&self, from: usize, len: usize) -> usize {
        let mut to = from.saturating_add(len).min(self.values);
        if let Some((_, places)) = &self.ordered {
            while to < self.values && places.get(to) == places.get(to.saturating_sub(1)) {
                to = to.saturating_add(1);
            }
        }
        to
    }
}

/// The rows of an answer cut by `max_rows`: the order of `ORDER BY` by columns of it (from the largest, a column of the model),
/// and how many are shown.
pub(in super::super) type Shown<'k> = (&'k [(usize, bool, bool)], usize);

/// Which cells of a grouping are kept from one range to the next.
#[derive(Clone, Copy)]
enum Kept<'k> {
    /// The first ones as `TOPN` takes them, with those that tie with the last.
    First(Asked<'k>),
    /// As many as are shown of an answer, in its order.
    Shown(Shown<'k>),
}

/// Ranges tried first, fewest: one that does not fit is cut again, and so are those after it.
const RANGES: usize = 4;
/// Values of the first range of those in the order asked, fewest; each range after it has [`WIDER`] times as many.
const FIRST: usize = 1 << 10;
const WIDER: usize = 4;
/// Values of a range up to which its cells may be read by the ways that hold less, one after the other at worst.
const FEW: usize = 64;
/// Ranges that one which does not fit is cut into, most.
const MOST_CUT: usize = 16;
/// Bytes of a value put in its order, while it is.
const ORDERED: usize = 40;
/// Bytes of a value of a cell, about.
const CELL: usize = 9;

/// The rows `asked`, as the cells are asked for them.
fn asked_first(asked: Option<Asked<'_>>) -> Option<First<'_>> {
    asked.map(|(keys, take)| First {
        keys,
        take,
        kept: None,
    })
}

impl Run<'_, '_, '_> {
    /// `base` as the cells of the range asked for now are listed under.
    pub(super) fn listed_under(&mut self, base: &FCtx, groups: &[ColId]) -> Out<Option<FCtx>> {
        let Some(part) = self.part.take().filter(|p| groups.contains(&p.col)) else {
            return Ok(None);
        };
        let mut narrowed = base.child();
        narrowed
            .filters
            .push(self.eng.codes_filter(part.col, &part.codes)?);
        Ok(Some(narrowed))
    }

    /// The cells of `c` that hold the first ones by the order asked, or the error one of them is: all of them listed at once,
    /// or by ranges where the memory of the query does not hold their list.
    pub(super) fn cells_first(
        &mut self,
        c: &Cells,
        first: First<'_>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>)> {
        // (a level that rolls the column up has no range of it)
        if !c.alone() {
            return self.cells(c, Some(first), f);
        }
        let of = Kept::First((first.keys, first.take));
        let (rel, err, _) = self.in_ranges_of(c, of, f)?;
        Ok((rel, err))
    }

    /// The rows of `t`, an answer whose order and number of rows shown are `shown`, or its error. Where the memory of the
    /// query does not hold all the cells of the grouping `t` is, the rows shown alone, and how many there are of all.
    pub(in super::super) fn answer_shown(
        &mut self,
        t: &T,
        shown: Shown<'_>,
        f: &Rc<Frame>,
    ) -> Out<Result<(Rel, Option<usize>), Wrong>> {
        let grouping = |t: &T| matches!(t, T::Cells(c) if c.alone() && !c.groups.is_empty());
        let found = match t {
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(super::Held::Later(at, t, there)) if at.n == 1 && grouping(&t) => {
                    Some((at, t, Some(there)))
                }
                _ => None,
            },
            _ => None,
        };
        let made = match (&found, t) {
            (Some((at, of, Some(there))), _) => match of.as_ref() {
                T::Cells(c) => self.as_defined(there, |r| r.in_ranges_of(c, Kept::Shown(shown), at))?,
                _ => return Ok(self.answer(t, f)?.map(|rel| (rel, None))),
            },
            (_, T::Cells(c)) if grouping(t) => self.in_ranges_of(c, Kept::Shown(shown), f)?,
            _ => return Ok(self.answer(t, f)?.map(|rel| (rel, None))),
        };
        let (rel, err, all) = made;
        Ok(match err.as_ref().and_then(|e| e.get(0)) {
            Some(e) => Err(Arc::clone(e)),
            None => Ok((rel, all)),
        })
    }

    /// The cells of `c` that `of` keeps, or the error one of them is; and how many there are of all, where they were told by
    /// ranges and all are counted.
    fn in_ranges_of(
        &mut self,
        c: &Cells,
        of: Kept<'_>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>, Option<usize>)> {
        let first = match of {
            Kept::First(asked) => Some(asked),
            Kept::Shown(_) => None,
        };
        let before = self.holding();
        let kept = self.eng.mem.kept_so_far();
        // (the more values the column has, the finer the ranges)
        let mut widest: Option<(ColId, usize)> = None;
        for g in &c.groups {
            let n = self.eng.col(*g)?.values.len();
            if widest.is_none_or(|(_, most)| n > most) {
                widest = Some((*g, n));
            }
        }
        // (regions take the rest where they go around, but what stops at the first ones asked)
        let regions = self.in_regions && !self.halves_beneath;
        let ordered = first
            .and_then(|(keys, _)| keys.first())
            .is_some_and(|(i, _)| *i < c.groups.len());
        let free = !self.in_ranges && !(self.in_regions && self.in_part) && (ordered || !regions);
        let Some((col, values)) = widest.filter(|(_, n)| *n > 1 && free && self.eng.mem.on()) else {
            let (rel, err) = self.cells(c, asked_first(first), f)?;
            return Ok((rel, err, None));
        };
        let around = (self.in_regions, self.halves_beneath, self.in_part);
        (self.in_ranges, self.in_regions) = (true, true);
        let made = self.cells(c, asked_first(first), f);
        (self.in_ranges, self.in_regions) = (false, around.0);
        let refused = match made {
            Err(Stop::Failed(e)) if super::super::wants_memory(&e) => e,
            made => return made.map(|(rel, err)| (rel, err, None)),
        };
        let wanted = self.eng.mem.wanted;
        let rows = self.eng.rows(self.eng.col_table(col)?)?;
        self.let_go(before)?;
        self.forget_lists(kept);
        let parts = self.parts_wanted().max(RANGES);
        let cut = self.cut_by(c, first, (col, values))?;
        if regions && cut.ordered.is_none() {
            // (they cut by what the whole needed)
            self.eng.mem.wanted = wanted;
            return Err(Stop::Failed(refused));
        }
        let values = cut.values;
        let take = first.map_or(0, |(_, take)| take);
        let mut len = match cut.ordered {
            Some(_) => take.max(FIRST),
            None => values.div_ceil(parts).max(1),
        };
        let mut from = 0usize;
        let mut best: Option<(Rel, Charge)> = None;
        let mut all = 0usize;
        while from < values {
            let to = cut.end(from, len);
            let before = self.holding();
            let kept = self.eng.mem.kept_so_far();
            self.part = Some(Part {
                col: cut.col,
                codes: cut.codes(from, to),
            });
            // (a range of one value is cut no more: its values are, where they can be)
            self.in_ranges = len > 1;
            // (a scan holds nothing for the cells of the others; few values are cut no smaller where a slower way holds less)
            (self.in_regions, self.in_part) = (true, true);
            self.halves_beneath = around.1 || len <= FEW;
            let made = self.first_of_range(c, of, best.as_ref().map(|(b, _)| b), f);
            self.part = None;
            self.in_ranges = false;
            (self.in_regions, self.halves_beneath, self.in_part) = around;
            match made {
                // (they outlive the range: what does not hold them holds no answer)
                Ok((rel, None, read)) => {
                    all = all.saturating_add(read);
                    let (n, width) = (rel.n, rel.cols.len());
                    let bytes = n.saturating_mul(width).saturating_mul(CELL);
                    let held = self.eng.charge_bytes(&|| format!("the first {n} cells"), bytes)?;
                    best = Some((rel, held));
                }
                Ok((rel, err, _)) => return Ok((rel, err, None)),
                Err(Stop::Failed(e)) if super::super::wants_memory(&e) => {
                    if len <= 1 || !self.may_read_again(rows, 1) {
                        return Err(Stop::Failed(e));
                    }
                    self.let_go(before)?;
                    self.forget_lists(kept);
                    len = len.div_ceil(self.parts_wanted().min(MOST_CUT));
                    continue;
                }
                Err(e) => return Err(e),
            }
            #[cfg(test)]
            RANGES_READ.with(|n| n.set(n.get().saturating_add(1)));
            self.let_go(before)?;
            self.forget_lists(kept);
            from = to;
            if cut.ordered.is_some() {
                if best.as_ref().is_some_and(|(b, _)| b.n >= take) {
                    break;
                }
                len = len.saturating_mul(WIDER);
            }
            if from < values && !self.may_read_again(rows, 1) {
                return Err(Stop::Failed(refused));
            }
        }
        match best {
            Some((best, _)) => Ok((best, None, first.is_none().then_some(all))),
            None => Err(Stop::Failed(refused)),
        }
    }

    /// The ranges of the values of the column the order asked begins with, where no cell that is not read could be an error;
    /// else of those of the column `widest`.
    fn cut_by(&mut self, c: &Cells, asked: Option<Asked<'_>>, widest: (ColId, usize)) -> Out<Cut> {
        let first = asked
            .and_then(|(keys, _)| keys.first())
            .and_then(|(i, desc)| Some((*c.groups.get(*i)?, *desc)));
        let mut sure = true;
        for x in &c.values {
            sure &= match named(x) {
                X::Agg(agg, c) => self.sure(*agg, *c)?,
                _ => false,
            };
        }
        let as_numbered = Cut {
            col: widest.0,
            values: widest.1,
            ordered: None,
            _held: Charge::default(),
        };
        let Some((col, desc)) = first.filter(|_| sure) else {
            return Ok(as_numbered);
        };
        let dict = self.dict(col)?;
        let n = dict.len();
        let bytes = n.saturating_mul(ORDERED);
        let held = match self
            .eng
            .charge_bytes(&|| format!("the order of {n} values"), bytes)
        {
            Ok(held) => held,
            // (without room for their order they are read as they are numbered, all of them)
            Err(e) if super::super::wants_memory(&e) => return Ok(as_numbered),
            Err(e) => return Err(Stop::Failed(e)),
        };
        let all: Vec<u32> = pool::table(n, row_number);
        let values = Column::of(Data::Coded(dict, Arc::new(all.clone())));
        let of = super::super::cols::places(&values, n, self.known.lang, super::super::cols::BlankAt::First);
        let place = |k: u32| {
            let at = of.get(k as usize).copied().unwrap_or(0);
            if desc { !at } else { at }
        };
        let mut ordered: Vec<(u64, u32)> = all.into_iter().map(|k| (place(k), k)).collect();
        pool::sort(&mut ordered);
        let (places, codes) = ordered.into_iter().unzip();
        Ok(Cut {
            col,
            values: n,
            ordered: Some((codes, places)),
            _held: held,
        })
    }

    /// The cells that `of` keeps of those of a range and of `best`, and how many the range has where all are listed.
    fn first_of_range(
        &mut self,
        c: &Cells,
        of: Kept<'_>,
        best: Option<&Rel>,
        f: &Rc<Frame>,
    ) -> Out<(Rel, Option<Errors>, usize)> {
        let first = match of {
            Kept::First(asked) => Some(asked),
            Kept::Shown(_) => None,
        };
        let (made, err) = self.cells(c, asked_first(first), f)?;
        if err.is_some() {
            return Ok((made, err, 0));
        }
        let read = made.n;
        let all = match best {
            Some(best) => self.one_after_another(&[best.clone(), made])?,
            None => made,
        };
        let rows = match of {
            Kept::First((keys, take)) => {
                let mut order = Vec::with_capacity(keys.len());
                for (i, desc) in keys {
                    order.push((self.rel_column(&all, *i)?, *desc));
                }
                self.first_of_all(&order, all.n, take)?
            }
            Kept::Shown((keys, take)) => {
                // (as the rows of an answer are, whatever that is for a blank or a text)
                let bytes = all
                    .n
                    .saturating_mul(keys.len())
                    .saturating_mul(std::mem::size_of::<V>());
                let _values = self
                    .eng
                    .charge_bytes(&|| "the values a range is ordered by".to_string(), bytes)?;
                let mut values = Vec::with_capacity(keys.len());
                for (i, ..) in keys {
                    let own = super::super::callers::values(&self.rel_column(&all, *i)?, all.n);
                    let own = own.into_iter().map(|v| v.unwrap_or(V::Blank));
                    values.push(own.collect::<Vec<V>>());
                }
                let ways: Vec<(bool, bool)> = keys.iter().map(|(_, desc, stored)| (*desc, *stored)).collect();
                let mut rows: Vec<usize> = (0..all.n).collect();
                let at = |r: usize, k: usize| values.get(k).and_then(|v| v.get(r)).unwrap_or(&V::Blank);
                super::super::super::tables::sort_rows(self.known.lang, &mut rows, &ways, &at);
                rows.truncate(take);
                rows.into_iter().map(row_number).collect()
            }
        };
        Ok((self.rel_at(&all, &Some(Arc::new(rows)))?, None, read))
    }

    /// Lets go of the lists kept since `kept` for whoever asks for them again: nobody lists the same range twice.
    pub(super) fn forget_lists(&mut self, kept: usize) {
        self.listed.clear();
        if let Some(store) = &mut self.eng.store {
            store.drop_caches();
        }
        self.eng.forget_results();
        self.eng.mem.forget_since(kept);
    }
}

#[cfg(test)]
thread_local! {
    /// Ranges of cells listed on this thread.
    static RANGES_READ: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Ranges of cells listed so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn ranges_read() -> usize {
    RANGES_READ.with(std::cell::Cell::get)
}
