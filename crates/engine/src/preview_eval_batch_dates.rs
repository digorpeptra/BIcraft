//! The functions of dates in the plan by blocks (`docs/dev/engine.md`, "Functions of dates"): the days that each row
//! of a
//! frame sees are lists of the calendar's days, and a function of dates makes another list of each different one, by the
//! evaluator's own arithmetic over days. As the filter of a `CALCULATE` they are a list of values (`preview_eval_batch_lists.rs`).
//!
//! Role: evaluate dax-expression date

use super::super::super::{
    Interval, breaks_off, broken_off, day_of, moved_dates, period_around, period_from, shift_of,
};
use super::super::cols::Listing;
use super::super::plan::Dates;
use super::*;

impl Run<'_, '_, '_> {
    /// The dates `d` gives for each row of `f`, of the column it reads.
    pub(super) fn dates(&mut self, d: &Dates, f: &Rc<Frame>) -> Out<Tables> {
        let all = self.eng.all_dates(d.col)?;
        let Some(codes) = self.eng.cols.get(d.col).and_then(|i| i.date_codes.clone()) else {
            return refuse("a function of dates over a column that holds more than dates");
        };
        // (one number of intervals, and one end of the year, for the rows asked together)
        let (mut shift, mut year_end, mut told) = (d.shift, d.year_end, None);
        if let Some(x) = &d.count {
            match self.one_value(x, f)? {
                Ok(k) => match shift_of(&k) {
                    Ok(k) => shift.0 = k,
                    Err(e) => told = Some(carried(e)?),
                },
                Err(e) => told = Some(e),
            }
        }
        if let Some(x) = &d.end {
            match self.one_value(x, f)? {
                Ok(v) => match self.eng.year_end_of(v) {
                    Ok(end) => year_end = end,
                    Err(e) => told = told.or(Some(carried(e)?)),
                },
                Err(e) => told = told.or(Some(e)),
            }
        }
        // the places among all the dates of the days from `lo` to `hi`
        let within = |(lo, hi): (i64, i64)| {
            let from = all.partition_point(|(x, _)| *x < lo);
            from..all.partition_point(|(x, _)| *x <= hi).max(from)
        };
        let mut out: Vec<u32> = Vec::new();
        let mut cell: Vec<u32> = Vec::new();
        let mut push = |i: usize, mut ranges: Vec<std::ops::Range<usize>>| {
            ranges.sort_unstable_by_key(|r| r.start);
            let mut done = 0usize;
            for r in ranges {
                let r = r.start.max(done)..r.end;
                done = done.max(r.end);
                out.extend(codes.get(r).unwrap_or_default());
            }
            cell.resize(out.len(), row_number(i));
        };
        let up = d.up.as_str();
        let mut err = None;
        let (count, of) = if matches!(up, "DATESINPERIOD" | "DATESBETWEEN") {
            let mut given = Vec::with_capacity(d.args.len());
            for x in &d.args {
                let (v, own) = self.scalar(x, f)?.split();
                err = either(err, own);
                given.push(v);
            }
            let mut wrong = Listing::default();
            let mut failed = vec![0u32; f.n];
            let day = |k: usize, i: usize| match given.get(k) {
                Some(c) => day_of(&c.get(i)),
                None => Ok(None),
            };
            self.eng.tick(f.n)?;
            let period = |i: usize| -> Result<Option<(i64, i64)>, Fail> {
                let first = day(0, i)?;
                if up == "DATESINPERIOD" {
                    let k = given.get(1).map_or(Ok(0), |c| shift_of(&c.get(i)))?;
                    return Ok(first.and_then(|x| period_from(x, k, d.shift.1)));
                }
                let end = |x: Option<&(i64, f64)>| x.map_or(0, |x| x.0);
                let last = day(1, i)?.unwrap_or_else(|| end(all.last()));
                Ok(Some((first.unwrap_or_else(|| end(all.first())), last)))
            };
            for i in (0..f.n).looking() {
                let range = match period(i) {
                    Ok(range) => range,
                    Err(e) => {
                        if let Some(k) = failed.get_mut(i) {
                            *k = wrong.number(&carried(e)?);
                        }
                        None
                    }
                };
                let range = range.filter(|(lo, hi)| lo <= hi).map(within);
                push(i, range.into_iter().collect());
            }
            err = either(err, wrong.errors(failed));
            (f.n, None)
        } else {
            let Some(src) = &d.of else {
                return refuse("a function of dates without dates");
            };
            let t = self.table(src, f)?;
            let given = self.rel_column(&t.rel, 0)?;
            err = t.err.clone();
            let rows = lists(&t.cell, t.rel.n, t.count);
            let mut wrong = Listing::default();
            let mut failed = vec![0u32; t.count];
            // the place of each code among the dates; a value that is no date has none
            let mut place = vec![NONE; self.dict(d.col)?.len()];
            for (i, c) in codes.iter().enumerate() {
                if let Some(p) = place.get_mut(*c as usize) {
                    *p = row_number(i);
                }
            }
            let Data::Coded(Dict::Model(c, ..), given) = &given.data else {
                return refuse("a function of dates over values that are not a column's");
            };
            if *c != d.col {
                return refuse("a function of dates over values that are not a column's");
            }
            self.step(t.rel.n, t.rel.n.saturating_mul(8))?;
            let whole = self.eng.takes_no_hole(&d.up, d.col);
            for i in 0..t.count {
                let held = list(&rows, i).iter().filter_map(|r| given.get(*r as usize));
                let held = held
                    .filter_map(|c| place.get(*c as usize).copied())
                    .filter(|p| *p != NONE);
                let mut held: Vec<u32> = held.collect();
                held.sort_unstable();
                if whole
                    && breaks_off(
                        held.iter().filter_map(|p| all.get(*p as usize)).map(|x| x.0),
                        &all,
                    )
                    && let Some(k) = failed.get_mut(i)
                {
                    *k = wrong.number(&carried(broken_off(&d.up))?);
                }
                push(i, moved(&d.up, (shift, year_end), &held, &all, &within));
            }
            err = either(err, wrong.errors(failed));
            (t.count, t.of.clone())
        };
        let n = out.len();
        self.step(n, n.saturating_mul(8))?;
        if let Some(e) = told {
            err = either(err, Some(Errors::everywhere(e, count)));
        }
        Ok(Tables {
            rel: Rel {
                n,
                cols: vec![Column::of(Data::Coded(self.dict(d.col)?, Arc::new(out)))],
                model: None,
            },
            cell: Some(Arc::new(cell)),
            count,
            of,
            err,
            order: Order::Same,
        })
    }
}

impl Run<'_, '_, '_> {
    /// The value of `x` where it is one for all the rows of `f`.
    fn one_value(&mut self, x: &X, f: &Rc<Frame>) -> Out<Result<V, Wrong>> {
        let c = self.scalar(x, f)?;
        if f.n > 1 && !matches!(c.data, Data::Const(_)) {
            return refuse("a period that differs by row");
        }
        Ok(c.read(0).map(std::borrow::Cow::into_owned))
    }
}

/// The places of the dates that the function `up` gives for those at `held`, ascending, moved by so many intervals, in years that
/// end on that day.
fn moved(
    up: &str,
    (shift, year_end): ((i64, Interval), (i64, i64)),
    held: &[u32],
    all: &[(i64, f64)],
    within: &impl Fn((i64, i64)) -> std::ops::Range<usize>,
) -> Vec<std::ops::Range<usize>> {
    let day = |p: &u32| all.get(*p as usize).map(|x| x.0);
    let (Some(first), Some(last)) = (held.first(), held.last()) else {
        return Vec::new();
    };
    let one = |p: usize| std::iter::once(p..p.saturating_add(1)).collect();
    let (Some(lo), Some(hi)) = (day(first), day(last)) else {
        return Vec::new();
    };
    let start = up.starts_with("START") || up.starts_with("OPENING");
    match up {
        "FIRSTDATE" => one(*first as usize),
        "LASTDATE" => one(*last as usize),
        _ if up.starts_with("OPENING") => {
            let before = period_around(up, lo, year_end).0.saturating_sub(1);
            vec![within((before, before))]
        }
        _ if start || up.starts_with("END") || up.starts_with("CLOSING") => {
            let held = within(period_around(up, if start { lo } else { hi }, year_end));
            if held.is_empty() {
                return Vec::new();
            }
            let end = held.end.saturating_sub(1);
            match (start, up.starts_with("CLOSING")) {
                (true, _) => one(held.start),
                (false, false) => one(end),
                // (with all its times of day)
                (false, true) => all.get(end).map(|x| within((x.0, x.0))).into_iter().collect(),
            }
        }
        _ => {
            let mut days: Vec<i64> = held.iter().filter_map(day).collect();
            days.dedup();
            moved_dates(up, &days, shift, year_end)
                .into_iter()
                .filter(|(lo, hi)| lo <= hi)
                .map(within)
                .collect()
        }
    }
}
