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
        // (the number of intervals and the end of the year: each different one of them moves the days of its rows)
        let asked = [&d.count, &d.end];
        let mut given = [None, None];
        for (x, slot) in asked.iter().zip(&mut given) {
            *slot = x.as_ref().map(|x| self.scalar(x, f)).transpose()?;
        }
        let [by_count, by_end] = given;
        let moves = |run: &mut Self, r: usize| -> Out<Moves> {
            let mut made = Moves {
                by: (d.shift, d.year_end),
                wrong: None,
            };
            let read = |c: &Column| c.read(r).map(std::borrow::Cow::into_owned);
            if let Some(c) = &by_count {
                match read(c) {
                    Ok(k) => match shift_of(&k) {
                        Ok(k) => made.by.0.0 = k,
                        Err(e) => made.wrong = Some(carried(e)?),
                    },
                    Err(e) => made.wrong = Some(e),
                }
            }
            if let Some(c) = &by_end {
                let wrong = match read(c) {
                    Ok(v) => match run.eng.year_end_of(v) {
                        Ok(end) => {
                            made.by.1 = end;
                            None
                        }
                        Err(e) => Some(carried(e)?),
                    },
                    Err(e) => Some(e),
                };
                made.wrong = made.wrong.or(wrong);
            }
            Ok(made)
        };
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
            // (the days of each table, and by how many they move: each two once)
            let told = |c: &&Column| f.n > 1 && (c.err.is_some() || !matches!(c.data, Data::Const(_)));
            let differ: Vec<&Column> = [&by_count, &by_end].into_iter().flatten().filter(told).collect();
            let (first, of): (Map, Map) = if differ.is_empty() {
                (None, t.of.clone())
            } else {
                let mut parts = vec![(self.table_of_rows(&t, f.n), t.count)];
                let mut apart = true;
                for c in differ {
                    apart = apart && self.told_apart(c, f.n, &mut parts);
                }
                if !apart {
                    parts = vec![(Arc::new(pool::table(f.n, row_number)), f.n)];
                }
                self.step(f.n.saturating_mul(parts.len()), f.n.saturating_mul(8))?;
                let g = self.combined(f.n, &parts)?;
                (Some(Arc::new(g.first)), Some(Arc::new(g.of)))
            };
            let count = first.as_ref().map_or(t.count, |r| r.len());
            // (the table of each)
            let which: Vec<u32> = match &first {
                None => (0..t.count).map(row_number).collect(),
                Some(first) => gathered(&self.table_of_rows(&t, f.n), first),
            };
            if first.is_some() {
                err = err.and_then(|e| e.at(&which));
            }
            let one = match first {
                None => Some(moves(self, 0)?),
                Some(_) => None,
            };
            let mut wrong = Listing::default();
            let mut failed = vec![0u32; count];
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
            for (i, own) in which.iter().enumerate().looking() {
                let more;
                let by = match &one {
                    Some(one) => one,
                    None => {
                        let r = first.as_ref().and_then(|r| r.get(i));
                        more = moves(self, r.map_or(0, |r| *r as usize))?;
                        &more
                    }
                };
                let held = list(&rows, *own as usize)
                    .iter()
                    .filter_map(|r| given.get(*r as usize));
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
                if let (Some(e), Some(k)) = (&by.wrong, failed.get_mut(i).filter(|k| **k == 0)) {
                    *k = wrong.number(e);
                }
                let days = moved(&d.up, by.by, &held, &all, &within);
                push(i, days);
            }
            err = either(err, wrong.errors(failed));
            (count, of)
        };
        let n = out.len();
        self.step(n, n.saturating_mul(8))?;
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

/// By how much the days of a table move: so many intervals, in years that end on a day; or why they do not.
struct Moves {
    by: ((i64, Interval), (i64, i64)),
    wrong: Option<Wrong>,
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
