//! Measures over the days of another period (`docs/dev/engine.md`, "Running totals and shifted periods"; G760):
//! `TOTALYTD`, `SAMEPERIODLASTYEAR`, `DATEADD`, moving averages, balances, the last day with rows, by day, week or
//! month and by other columns.
//! Role: evaluate measure cell (fast-path)
//!
//! The evaluator gives each cell a filter context of its own, whose list of days it makes, then adds the scan by day
//! over them: as many contexts and lists as cells. Here:
//!
//! - the days each cell sees are read once off the calendar's rows, as runs of places in the order of
//!   the days ([`Spans`]);
//! - the functions of dates are the evaluator's own arithmetic over days ([`moved_dates`], [`period_from`]),
//!   which gives runs of days again, so that one function over another costs no list either;
//! - the filter context is the evaluator's own ([`Engine::calc_ctx_with`]), made for one cell: the cells
//!   differ by the codes of their columns and by their days, whose filters are taken out of it;
//! - the aggregation is one scan by day and by the other columns, the one the visual made already for
//!   its plain sum when it shows one by day. Counts and exact sums of a run of days are the difference of two
//!   running totals; anything else folds the days of the run as the evaluator does.

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::{
    Filter, Interval, Rel, TCol, Tab, breaks_off_among, held_codes, moved_dates, moves_by_ends, moves_dates,
    num, period_around, period_from, reads_data, shift_of, spread, to_date_args,
};
use super::super::found::added;
use super::super::total::Total;
use super::super::{Acc, Entry, VecPlan};
use super::{
    Agg, At, Cells, ColData, ColId, Done, Engine, FCtx, Fail, Halt, Keys, MAX_EXPR_DEPTH, MAX_MEASURES,
    Names, Node, Reads, Scope, Side, TabId, V, arg, literal, need,
};

use crate::preview::{bound, limit};

#[path = "preview_eval_upto.rs"]
pub(in crate::preview::general) mod upto;

/// Most rows of a calendar read here.
const MAX_DAYS: usize = 1 << 20;

/// Days gone through for each cell, at most, before the cells are evaluated the usual way.
const DAYS_PER_CELL: usize = 4_096;

/// Groups by day past which the days a period needs are read alone, when they are few.
const MANY_GROUPS: usize = limit(1 << 18, 2_000);

/// The latest day the evaluator takes ([`Engine::all_dates`]).
const LAST_DAY: f64 = 3_000_000.0;

/// The values of a date column in their order. Place 0 is the blank, no day.
struct Calendar {
    column: ColId,
    table: TabId,
    code: Vec<u32>,
    day: Vec<i64>,
    value: Vec<f64>,
    /// The place of each code.
    place: Vec<u32>,
}

impl Calendar {
    fn len(&self) -> usize {
        self.code.len()
    }

    /// The places of the days from `lo` to `hi`.
    fn within(&self, (lo, hi): (i64, i64)) -> Run {
        // (the blank's day is before them all)
        let from = self.day.partition_point(|d| *d < lo).max(1);
        let to = self.day.partition_point(|d| *d <= hi).max(from);
        (small(from), small(to))
    }

    /// The places of the whole day at `p`.
    fn whole_day(&self, p: u32) -> Run {
        match self.day.get(p as usize) {
            Some(d) if p > 0 => self.within((*d, *d)),
            _ => (0, 0),
        }
    }
}

fn small(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// Places from the first one up to the second, not included.
type Run = (u32, u32);

/// The days of each context: runs of places, ascending and apart.
struct Spans {
    keys: Rc<Keys>,
    /// The positions the contexts are told by.
    pos: Vec<usize>,
    /// The first run of each context, and one past the last.
    first: Vec<u32>,
    runs: Vec<Run>,
}

impl Spans {
    fn new(keys: &Rc<Keys>, pos: &[usize]) -> Spans {
        Spans {
            keys: Rc::clone(keys),
            pos: pos.to_vec(),
            first: vec![0],
            runs: Vec::with_capacity(keys.count),
        }
    }

    /// The runs of the next context, in any order.
    fn push(&mut self, runs: &mut Vec<Run>) {
        runs.retain(|r| r.0 < r.1);
        runs.sort_unstable();
        let start = self.runs.len();
        for r in runs.drain(..) {
            match self.runs.get_mut(start..).and_then(<[Run]>::last_mut) {
                Some(last) if r.0 <= last.1 => last.1 = last.1.max(r.1),
                _ => self.runs.push(r),
            }
        }
        self.first.push(small(self.runs.len()));
    }

    fn of(&self, k: usize) -> &[Run] {
        let at = |i: usize| self.first.get(i).map(|x| *x as usize);
        match (at(k), at(k.saturating_add(1))) {
            (Some(a), Some(b)) => self.runs.get(a..b).unwrap_or_default(),
            _ => &[],
        }
    }

    /// Whether the contexts and their days are the same.
    fn same(&self, other: &Spans) -> bool {
        Rc::ptr_eq(&self.keys, &other.keys) && self.first == other.first && self.runs == other.runs
    }

    /// The first and the last place of a context, the blank left out.
    fn ends(&self, k: usize) -> Option<(u32, u32)> {
        let runs = self.of(k);
        let first = runs.iter().find(|r| r.1 > 1)?;
        Some((first.0.max(1), runs.last()?.1.checked_sub(1)?))
    }
}

/// What the cells of an expression see besides its days.
struct Around {
    calendar: Rc<Calendar>,
    /// The days that their own filter leaves. What a function reads of them is [`Engine::shown_days`].
    seen: Rc<Spans>,
    /// `seen` accounts for the filters of `fc` too: the days are those of the cells, no filter was set on them.
    told: bool,
    /// The filters the cells share, none on the days that `seen` tells.
    fc: FCtx,
    /// The grouping columns whose code each cell adds.
    axes: Vec<(ColId, usize)>,
    /// Those that `seen` accounts for; none once a period has replaced them.
    dates: Vec<(ColId, usize)>,
    /// The day's own position in the grouping, when it is one of its columns: a scan has its columns in the
    /// same order, to be the one of the plain sum.
    day_at: Option<usize>,
    /// The cells see few of the days.
    sliced: bool,
    /// What hides the others (a slicer of a year), and whether each day is seen: a scan under those filters
    /// gives any of the days seen, and is the one the plain sum is added up from. No filter: another day may
    /// share its date.
    slicer: Rc<(Vec<Filter>, Vec<bool>)>,
    /// Filters may hide the row of the facts without a day, which `seen` then does not tell.
    blank_unsure: bool,
    /// The days stand for a filter on other columns of their table ([`upto`]).
    stands: bool,
    /// They may be all the days before the cell's, not those of a period.
    long: bool,
}

/// A bound of `DATESBETWEEN`, or the start of `DATESINPERIOD`.
#[derive(Clone, Copy)]
struct Bound {
    of: From,
    /// Days added; `None`: the value itself.
    plus: Option<f64>,
}

#[derive(Clone, Copy)]
enum From {
    First,
    Last,
    /// The same in every cell (`None`: a blank).
    Is(Option<f64>),
}

/// The column `e` names, no measure.
fn column(eng: &mut Engine<'_, '_>, e: &Expr) -> Option<ColId> {
    match e {
        Expr::Column {
            table: Some(t),
            name,
            variation: None,
            ..
        } if eng.measure_def(Some(t), name).is_none() => eng.col_id(t, name),
        _ => None,
    }
}

/// The name in capitals and the arguments of a call.
fn call(e: &Expr) -> Option<(String, &[Option<Expr>])> {
    match e {
        Expr::Call { name, args, .. } => Some((name.to_ascii_uppercase(), args)),
        _ => None,
    }
}

/// Whether `up` gives dates of its first argument's column this module knows how to find.
fn gives_dates(up: &str) -> bool {
    moves_dates(up)
        || is_edge(up)
        || is_balance(up)
        || matches!(
            up,
            "DATESINPERIOD" | "DATESBETWEEN" | "FIRSTDATE" | "LASTDATE" | "FIRSTNONBLANK" | "LASTNONBLANK"
        )
}

fn is_edge(up: &str) -> bool {
    (up.starts_with("STARTOF") || up.starts_with("ENDOF")) && in_months(up)
}

pub(super) fn is_balance(up: &str) -> bool {
    (up.starts_with("OPENINGBALANCE") || up.starts_with("CLOSINGBALANCE")) && in_months(up)
}

fn in_months(up: &str) -> bool {
    ["MONTH", "QUARTER", "YEAR"].iter().any(|p| up.ends_with(p))
}

impl Engine<'_, '_> {
    /// `CALCULATE(args)` in every cell when one of its filters is a period; [`Halt::Leave`]: something else.
    pub(super) fn period_node(
        &mut self,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let (dates, _) = split(args)?;
        if at.row.is_some() || !at.level.rows.is_empty() || !at.level.fc.untold.is_empty() {
            return Err(Halt::Leave);
        }
        let around = self.seen_days(dates, at, cells)?;
        let node = self.calculated(args, &around, at, cells)?;
        hit();
        Ok(node)
    }

    /// `OPENINGBALANCEMONTH(args)` and its like (`up`) as `CALCULATE` over the day it reads.
    pub(super) fn balance_node(
        &mut self,
        e: &Expr,
        up: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let args = balance_args(e, up, args).ok_or(Halt::Leave)?;
        self.period_node(&args, at, cells)
    }

    // --- the days ----------------------------------------------------------------------------

    /// The date column that the function of dates `e` reads.
    fn date_column(&mut self, e: &Expr, depth: usize) -> Done<ColId> {
        if depth > MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        if let Some(c) = column(self, e) {
            return Ok(c);
        }
        match call(e) {
            Some((up, args)) if gives_dates(&up) => {
                self.date_column(arg(args, 0).ok_or(Halt::Leave)?, depth.saturating_add(1))
            }
            _ => Err(Halt::Leave),
        }
    }

    /// The values of `column` in their order, all of them above 0 and below `most`.
    fn places_of(&mut self, column: ColId, most: f64) -> Done<Calendar> {
        let table = self.col_table(column)?;
        let nums = self.nums(column)?;
        if nums.len() > MAX_DAYS {
            return Err(Halt::Leave);
        }
        self.tick(nums.len())?;
        let mut all = Vec::with_capacity(nums.len());
        for (code, x) in (0u32..).zip(nums.iter()).skip(1) {
            match x {
                Some(x) if *x > 0.0 && *x < most => all.push((*x, code)),
                _ => return Err(Halt::Leave),
            }
        }
        all.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        let mut place = vec![0u32; nums.len()];
        let mut c = Calendar {
            column,
            table,
            code: vec![0],
            day: vec![i64::MIN],
            value: vec![0.0],
            place: Vec::new(),
        };
        for (x, code) in all {
            *place.get_mut(code as usize).ok_or(Halt::Leave)? = small(c.len());
            c.code.push(code);
            c.day.push(x.floor() as i64);
            c.value.push(x);
        }
        c.place = place;
        Ok(c)
    }

    /// The days each cell sees of the column that the period `dates` is over.
    fn seen_days(&mut self, dates: &Expr, at: &At, cells: &mut Cells<'_>) -> Done<Around> {
        let column = self.date_column(dates, 0)?;
        self.seen_places(column, LAST_DAY, at, cells)
    }

    /// The values each cell sees of `column`, numbers above 0 and below `most`.
    fn seen_places(&mut self, column: ColId, most: f64, at: &At, cells: &mut Cells<'_>) -> Done<Around> {
        let level = &at.level;
        let table = self.col_table(column)?;
        let reach = self.reach(&level.fc, table)?;
        let (mut own, mut axes) = (Vec::new(), Vec::new());
        for (c, p) in &level.axes {
            let t = self.col_table(*c)?;
            if t == table {
                own.push((*c, *p));
            } else if reach.get(t).copied().unwrap_or(true) {
                return Err(Halt::Leave);
            } else {
                axes.push((*c, *p));
            }
        }
        let calendar = self.places_of(column, most)?;
        let mut pos: Vec<usize> = own.iter().map(|(_, p)| *p).collect();
        pos.sort_unstable();
        let keys = self.keys(&pos, cells)?;
        let mut seen: Vec<(u32, u32)> = Vec::new();
        let mut blank_unsure = false;
        let blank = self.has_blank_row(table)?;
        let filtered = level
            .fc
            .filters
            .iter()
            .any(|f| reach.get(f.table).copied().unwrap_or(true));
        let code_at = |k: usize, p: usize| {
            let combo = cells.combos.get(keys.a_cell(k)?)?;
            combo.get(p).copied()
        };
        if let [(c, p)] = own.as_slice()
            && *c == column
        {
            let mut held = vec![false; calendar.len()];
            for code in self.values_codes(&level.fc, column, true)? {
                if let Some(h) = calendar
                    .place
                    .get(code as usize)
                    .and_then(|p| held.get_mut(*p as usize))
                {
                    *h = true;
                }
            }
            for k in 0..keys.count {
                let code = code_at(k, *p).ok_or(Halt::Leave)?;
                let place = calendar.place.get(code as usize).copied().ok_or(Halt::Leave)?;
                if held.get(place as usize) == Some(&true) {
                    seen.push((small(k), place));
                }
            }
        } else {
            let n = self.rows(table)?;
            if n > MAX_DAYS {
                return Err(Halt::Leave);
            }
            let mut told = HashMap::with_capacity(keys.count);
            for k in 0..keys.count {
                let codes: Option<Vec<u32>> = own.iter().map(|(_, p)| code_at(k, *p)).collect();
                told.insert(codes.ok_or(Halt::Leave)?, small(k));
            }
            let days = self.col(column)?;
            let of = own
                .iter()
                .map(|(c, _)| self.col(*c))
                .collect::<Result<Vec<_>, _>>()?;
            let rows = self.visible_rows(&level.fc, table)?;
            self.tick(rows.len().saturating_mul(own.len().saturating_add(1)))?;
            let mut codes = vec![0u32; own.len()];
            for r in rows {
                let r = r as usize;
                for (x, d) in codes.iter_mut().zip(&of) {
                    *x = d.codes.get(r).ok_or(Halt::Leave)?;
                }
                if let Some(k) = told.get(&codes) {
                    let day = days.codes.get(r).ok_or(Halt::Leave)?;
                    seen.push((*k, calendar.place.get(day as usize).copied().ok_or(Halt::Leave)?));
                }
            }
            // the row of the facts without a day
            codes.fill(0);
            if blank && let Some(k) = told.get(&codes) {
                blank_unsure = filtered;
                seen.push((*k, 0));
            }
        }
        seen.sort_unstable();
        seen.dedup();
        let mut spans = Spans::new(&keys, &pos);
        let mut runs: Vec<Run> = Vec::new();
        let mut left = seen.iter().peekable();
        for k in 0..keys.count {
            while let Some((_, p)) = left.next_if(|(of, _)| *of as usize == k) {
                match runs.last_mut() {
                    Some(r) if r.1 == *p => r.1 = p.saturating_add(1),
                    _ => runs.push((*p, p.saturating_add(1))),
                }
            }
            spans.push(&mut runs);
        }
        let mut read = vec![false; calendar.len()];
        for (_, p) in &seen {
            if let Some(x) = read.get_mut(*p as usize) {
                *x = true;
            }
        }
        let day_at = own.iter().find(|(c, _)| *c == column).map(|(_, p)| *p);
        let sliced = few(&read);
        let mut slicer = Vec::new();
        if sliced && self.is_date_key(column) {
            slicer.extend(level.fc.filters.iter().filter(|f| f.table == table).cloned());
        }
        Ok(Around {
            day_at,
            sliced,
            slicer: Rc::new((slicer, read)),
            calendar: Rc::new(calendar),
            seen: Rc::new(spans),
            told: true,
            fc: level.fc.child(),
            axes,
            dates: own,
            blank_unsure,
            stands: false,
            long: false,
        })
    }

    /// The days that a function of dates, or the first and the last of them, reads in each context: those of
    /// `around.seen` that the other filters leave. A condition on the month set beside a period, or within it, stays
    /// a filter of its own (G822).
    fn shown_days(&mut self, around: &Around) -> Done<Rc<Spans>> {
        let (cal, seen) = (&around.calendar, &around.seen);
        if around.told {
            return Ok(Rc::clone(seen));
        }
        let reach = self.reach(&around.fc, cal.table)?;
        let reaches = |t: TabId| reach.get(t).copied().unwrap_or(true);
        // (each cell would have other days)
        for (c, _) in &around.axes {
            if reaches(self.col_table(*c)?) {
                return Err(Halt::Leave);
            }
        }
        if !around.fc.filters.iter().any(|f| reaches(f.table)) {
            return Ok(Rc::clone(seen));
        }
        let mut shown = vec![false; cal.len()];
        for code in self.values_codes(&around.fc, cal.column, true)? {
            let p = cal.place.get(code as usize).copied().ok_or(Halt::Leave)?;
            *shown.get_mut(p as usize).ok_or(Halt::Leave)? = true;
        }
        let shown = upto::runs_of(shown.into_iter());
        let mut out = Spans::new(&seen.keys, &seen.pos);
        let mut runs: Vec<Run> = Vec::new();
        let mut read = 0usize;
        for k in 0..seen.keys.count {
            let of = seen.of(k);
            // (the runs shown that end before the first day are not gone through)
            let from = of.first().map_or(0, |r| shown.partition_point(|s| s.1 <= r.0));
            upto::common(of, shown.get(from..).unwrap_or_default(), &mut runs);
            read = read.saturating_add(of.len()).saturating_add(runs.len());
            if read > bound(MAX_DAYS.max(seen.keys.count.saturating_mul(DAYS_PER_CELL)), 16) {
                return Err(Halt::Leave);
            }
            out.push(&mut runs);
        }
        self.tick(read)?;
        Ok(Rc::new(out))
    }

    /// The days that `e` (the date column, or a function of dates over it) gives in each context.
    fn days(
        &mut self,
        e: &Expr,
        around: &Around,
        at: &At,
        cells: &mut Cells<'_>,
        depth: usize,
    ) -> Done<Rc<Spans>> {
        let cal = Rc::clone(&around.calendar);
        if depth > MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        if let Some(c) = column(self, e) {
            return match c == cal.column {
                true => self.shown_days(around),
                false => Err(Halt::Leave),
            };
        }
        let (up, args) = call(e).ok_or(Halt::Leave)?;
        let first = arg(args, 0).ok_or(Halt::Leave)?;
        let same = |eng: &mut Self, x: &Expr| column(eng, x) == Some(cal.column);
        let mut runs: Vec<Run> = Vec::new();
        match up.as_str() {
            "FIRSTNONBLANK" | "LASTNONBLANK" => {
                if !same(self, first) || args.len() != 2 {
                    return Err(Halt::Leave);
                }
                let body = arg(args, 1).ok_or(Halt::Leave)?;
                return self.non_blank_days(body, up.starts_with("LAST"), around, at, cells);
            }
            "DATESINPERIOD" => {
                if !same(self, first) || args.len() != 4 {
                    return Err(Halt::Leave);
                }
                let start = self.bound(arg(args, 1).ok_or(Halt::Leave)?, around, at, cells, 0)?;
                let k = self.shift(arg(args, 2), at)?;
                let iv = self.interval(arg(args, 3), &up)?;
                let shown = self.shown_days(around)?;
                let mut out = Spans::new(&shown.keys, &shown.pos);
                for i in 0..shown.keys.count {
                    if let Some(day) = day_at(start, &cal, &shown, i)?
                        && let Some(range) = period_from(day, k, iv)
                    {
                        runs.push(cal.within(range));
                    }
                    out.push(&mut runs);
                }
                return Ok(Rc::new(out));
            }
            "DATESBETWEEN" => {
                if !same(self, first) || args.len() != 3 {
                    return Err(Halt::Leave);
                }
                let lo = self.bound(arg(args, 1).ok_or(Halt::Leave)?, around, at, cells, 0)?;
                let hi = self.bound(arg(args, 2).ok_or(Halt::Leave)?, around, at, cells, 0)?;
                let shown = self.shown_days(around)?;
                let mut out = Spans::new(&shown.keys, &shown.pos);
                for i in 0..shown.keys.count {
                    let lo = day_at(lo, &cal, &shown, i)?.unwrap_or(i64::MIN.saturating_add(1));
                    let hi = day_at(hi, &cal, &shown, i)?.unwrap_or(i64::MAX);
                    if lo <= hi {
                        runs.push(cal.within((lo, hi)));
                    }
                    out.push(&mut runs);
                }
                return Ok(Rc::new(out));
            }
            _ if gives_dates(&up) => {}
            _ => return Err(Halt::Leave),
        }
        let of = self.days(first, around, at, cells, depth.saturating_add(1))?;
        let shift = match up.as_str() {
            "DATEADD" | "PARALLELPERIOD" => {
                (self.shift(arg(args, 1), at)?, self.interval(arg(args, 2), &up)?)
            }
            _ => (0, Interval::Day),
        };
        if up == "PARALLELPERIOD" && shift.1 == Interval::Day {
            return Err(Halt::Leave);
        }
        let year_end = match (arg(args, 1), up.ends_with("YEAR") || up == "DATESYTD") {
            (Some(x @ Expr::Str { .. }), true) if up != "SAMEPERIODLASTYEAR" => {
                let (fc, env) = (FCtx::default(), Default::default());
                self.year_end(Some(x), &constant_scope(&fc, &env))?
            }
            (Some(_), true) => return Err(Halt::Leave),
            _ => (12, 31),
        };
        let mut out = Spans::new(&of.keys, &of.pos);
        let mut d: Vec<i64> = Vec::new();
        let mut read = 0usize;
        for i in 0..of.keys.count {
            let Some((lo, hi)) = of.ends(i) else {
                out.push(&mut runs);
                continue;
            };
            let day = |p: u32| cal.day.get(p as usize).copied().ok_or(Halt::Leave);
            if up == "FIRSTDATE" || up == "LASTDATE" {
                let p = if up == "FIRSTDATE" { lo } else { hi };
                runs.push((p, p.saturating_add(1)));
            } else if is_edge(&up) || is_balance(&up) {
                let start = up.starts_with("START") || up.starts_with("OPENING");
                let (a, b) = period_around(&up, day(if start { lo } else { hi })?, year_end);
                let held = cal.within((a, b));
                if up.starts_with("OPENING") {
                    runs.push(cal.within((a.saturating_sub(1), a.saturating_sub(1))));
                } else if held.0 < held.1 {
                    let end = held.1.saturating_sub(1);
                    runs.push(match (start, is_balance(&up)) {
                        (true, _) => (held.0, held.0.saturating_add(1)),
                        (false, false) => (end, held.1),
                        // (with all its times of day)
                        (false, true) => cal.whole_day(end),
                    });
                }
            } else {
                d.clear();
                if moves_by_ends(&up) {
                    d.extend([day(lo)?, day(hi)?]);
                } else {
                    for r in of.of(i) {
                        let from = r.0.max(1) as usize;
                        d.extend_from_slice(cal.day.get(from..r.1 as usize).unwrap_or_default());
                    }
                }
                d.dedup();
                read = read.saturating_add(d.len());
                // (an error, of this cell alone: the evaluator tells it)
                if self.takes_no_hole(&up, cal.column)
                    && breaks_off_among(d.iter().copied(), |lo, hi| {
                        let (from, to) = cal.within((lo.saturating_add(1), hi.saturating_sub(1)));
                        from < to
                    })
                {
                    return Err(Halt::Leave);
                }
                runs.extend(
                    moved_dates(&up, &d, shift, year_end)
                        .into_iter()
                        .map(|r| cal.within(r)),
                );
            }
            out.push(&mut runs);
        }
        self.tick(read.saturating_add(of.keys.count))?;
        Ok(Rc::new(out))
    }

    /// A number of intervals written out.
    fn shift(&mut self, e: Option<&Expr>, at: &At) -> Done<i64> {
        Ok(shift_of(&self.same_value(e.ok_or(Halt::Leave)?, at)?)?)
    }

    /// The value of `e` when it is the same in every cell.
    fn same_value(&mut self, e: &Expr, at: &At) -> Done<V> {
        if at.names.in_expr(e) || reads_data(e, &at.names.env, 0) {
            return Err(Halt::Leave);
        }
        let fc = FCtx::default();
        Ok(self.scalar(e, &constant_scope(&fc, &at.names.env))?)
    }

    fn bound(&mut self, e: &Expr, around: &Around, at: &At, cells: &Cells<'_>, depth: usize) -> Done<Bound> {
        let d = depth.saturating_add(1);
        if d > MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        if let Some((up, [Some(x)])) = call(e)
            && column(self, x) == Some(around.calendar.column)
        {
            let of = match up.as_str() {
                "MAX" | "LASTDATE" => From::Last,
                "MIN" | "FIRSTDATE" => From::First,
                _ => return Err(Halt::Leave),
            };
            return Ok(Bound { of, plus: None });
        }
        if let Expr::Binary { op, lhs, rhs, .. } = e
            && (op == "+" || op == "-")
            && let Ok(v) = self.same_value(rhs, at)
            && let Ok(of) = self.bound(lhs, around, at, cells, d)
        {
            let by = num(&v)?.unwrap_or(0.0);
            let by = if op == "-" { -by } else { by };
            // (three numbers added up in another order may be another day)
            return match of.plus {
                None => Ok(Bound { plus: Some(by), ..of }),
                Some(_) => Err(Halt::Leave),
            };
        }
        // a variable that holds such a bound, in the cells' own context
        if let Expr::Name { name, .. } = e
            && let Some((k, _)) = at.names.slot(name)
        {
            let (of, there) = cells.given.get(*k).ok_or(Halt::Leave)?;
            let (of, there) = (Rc::clone(of), there.clone());
            if around.dates.is_empty() || !Rc::ptr_eq(&there.level, &at.level) {
                return Err(Halt::Leave);
            }
            return self.bound(&of, around, &there, cells, d);
        }
        let v = self.same_value(e, at)?;
        Ok(Bound {
            of: From::Is(num(&v)?),
            plus: None,
        })
    }

    /// Whether the days of a cell tell its rows of the calendar: with a date on two rows, that of another month or
    /// day of the week would be read with the cell's own (G858). Once a filter on the days has replaced
    /// the cells' own, the days alone tell them.
    fn days_tell_rows(&mut self, around: &Around) -> Done<bool> {
        let cal = &around.calendar;
        // (nor has the one side of a relationship a value on two rows)
        let one = |r: &Rel| r.to == cal.column && r.to_one || r.from == cal.column && r.from_one;
        if around.dates.iter().all(|(c, _)| *c == cal.column) {
            return Ok(true);
        }
        // (a row without a date is told from the row of the facts without a day by its other columns alone)
        let days = self.col(cal.column)?;
        if self.blank_code_kept(&days)? {
            return Ok(false);
        }
        if self.rels.iter().any(one) {
            return Ok(true);
        }
        self.tick(days.codes.len())?;
        let mut met = vec![false; cal.len()];
        for code in days.codes.iter() {
            match met.get_mut(*code as usize) {
                Some(m) if !*m => *m = true,
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// The first or last day of each cell on which `body` is not blank.
    fn non_blank_days(
        &mut self,
        body: &Expr,
        latest: bool,
        around: &Around,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Rc<Spans>> {
        if around.blank_unsure || !self.days_tell_rows(around)? {
            return Err(Halt::Leave);
        }
        // a measure or a `CALCULATE` takes the day of the row as a filter
        let inner = match body {
            Expr::Column { table, name, .. } if self.measure_def(table.as_deref(), name).is_some() => body,
            _ => match call(body) {
                Some((up, [Some(x)])) if up == "CALCULATE" => x,
                _ => return Err(Halt::Leave),
            },
        };
        let (agg, c) = self.direct_agg(inner, &at.names.env, 0).ok_or(Halt::Leave)?;
        let shown = self.shown_days(around)?;
        let (plan, others) = self.by_day(agg, c, around, None, cells)?;
        let mut pos = shown.pos.clone();
        pos.extend(&others.pos);
        pos.sort_unstable();
        pos.dedup();
        let keys = self.keys(&pos, cells)?;
        let mut out = Spans::new(&keys, &pos);
        let mut runs: Vec<Run> = Vec::new();
        let mut combo = Vec::new();
        let cal = &around.calendar;
        let mut tried = 0usize;
        for k in 0..keys.count {
            let i = keys.a_cell(k).ok_or(Halt::Leave)?;
            others.fill(&mut combo, cells, i)?;
            let days = shown.of(shown.keys.at(i));
            let mut found = None;
            let mut turn = |p: u32| -> Done<bool> {
                tried = tried.saturating_add(1);
                *combo.get_mut(others.day).ok_or(Halt::Leave)? =
                    *cal.code.get(p as usize).ok_or(Halt::Leave)?;
                let g = plan.group_of(&combo);
                Ok(!self.plan_value(&plan, g)?.is_blank())
            };
            let mut ordered: Vec<&Run> = days.iter().collect();
            if latest {
                ordered.reverse();
            }
            'days: for r in ordered {
                for n in r.0..r.1 {
                    let p = match latest {
                        true => r.1.saturating_sub(1).saturating_sub(n.saturating_sub(r.0)),
                        false => n,
                    };
                    if turn(p)? {
                        found = Some(p);
                        break 'days;
                    }
                }
            }
            runs.extend(found.map(|p| (p, p.saturating_add(1))));
            out.push(&mut runs);
        }
        self.tick(tried)?;
        Ok(Rc::new(out))
    }

    // --- the context ---------------------------------------------------------------------------

    /// `CALCULATE(args)` for the cells of `around`: over a period, or under filters that are the same for
    /// all.
    fn calculated(
        &mut self,
        args: &[Option<Expr>],
        around: &Around,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        let body = arg(args, 0).ok_or(Halt::Leave)?;
        // (what `ALLSELECTED` goes back to under the days of each cell is of each cell)
        let goes_back = self.shadow && self.reads_shown(body, 0, &mut std::collections::HashSet::new());
        if goes_back || !self.leaves_days(args, around) {
            return Err(Halt::Leave);
        }
        let (dates, filters) = match split(args) {
            Ok((d, f)) => (Some(d), f),
            Err(_) => match self.days_upto(args, around, at)? {
                Some((seen, others, whole)) => {
                    for f in &others {
                        if !self.same_for_all(f, around, at)? {
                            return Err(Halt::Leave);
                        }
                    }
                    let mut inner = self.inside(&others, Some(seen), around, at, cells)?;
                    (inner.stands, inner.long) = (whole, true);
                    return self.over_days(body, &inner, &at.deeper(), cells);
                }
                None => (None, args.iter().skip(1).flatten().collect()),
            },
        };
        for f in &filters {
            if !self.same_for_all(f, around, at)? {
                return Err(Halt::Leave);
            }
        }
        let seen = match dates {
            Some(d) => Some(self.days(d, around, at, cells, 0)?),
            None => None,
        };
        let inner = self.inside(&filters, seen, around, at, cells)?;
        let at = At {
            depth: at.depth.saturating_add(1),
            ..at.clone()
        };
        self.over_days(body, &inner, &at, cells)
    }

    /// Whether the filter argument `f` is the same whatever the codes and the days of the cells.
    fn same_for_all(&mut self, f: &Expr, around: &Around, at: &At) -> Done<bool> {
        let mut reads = Reads::default();
        if !self.filter_reads(f, &at.names, &mut reads, 0) || !reads.positions.is_empty() {
            return Ok(false);
        }
        for t in reads.tables {
            let reach = self.reach(&around.fc, t)?;
            let mut vary = vec![around.calendar.table];
            for (c, _) in &around.axes {
                vary.push(self.col_table(*c)?);
            }
            if vary.iter().any(|v| reach.get(*v).copied().unwrap_or(true)) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// What the expression of a `CALCULATE` sees: the evaluator's own context for one cell, the cell's own
    /// filters and that on the days taken out of it. `seen`: the days of the period, when there is one.
    fn inside(
        &mut self,
        filters: &[&Expr],
        seen: Option<Rc<Spans>>,
        around: &Around,
        at: &At,
        cells: &Cells<'_>,
    ) -> Done<Around> {
        let cal = &around.calendar;
        // (a cell that has days, so that their filter is one)
        let days = seen.as_ref().unwrap_or(&around.seen);
        let k = (0..days.keys.count)
            .find(|k| !days.of(*k).is_empty())
            .unwrap_or(0);
        let i = days.keys.a_cell(k).ok_or(Halt::Leave)?;
        let combo = cells.combos.get(i).ok_or(Halt::Leave)?;
        let mut fc = around.fc.child();
        let mut own = Vec::with_capacity(around.axes.len());
        for (c, p) in around.dates.iter().chain(&around.axes) {
            let f = self.codes_filter(*c, &[*combo.get(*p).ok_or(Halt::Leave)?])?;
            own.push((*c, *p, Arc::clone(&f.cols)));
            fc.filters.push(f);
        }
        let mut on_days = None;
        if around.dates.is_empty() {
            let f = self.codes_filter(cal.column, &codes_of(cal, around.seen.of(around.seen.keys.at(i))))?;
            on_days = Some(Arc::clone(&f.cols));
            fc.filters.push(f);
        }
        let tabs = match &seen {
            Some(_) => {
                let of = |r: &Run| (r.0..r.1).filter_map(|p| cal.value.get(p as usize).map(|x| (p, *x)));
                let rows = days.of(k).iter().flat_map(of);
                let rows = rows.map(|(p, x)| vec![if p == 0 { V::Blank } else { V::Date(x) }]);
                vec![Tab::tuples(vec![TCol::of(cal.column)], rows.collect())]
            }
            None => Vec::new(),
        };
        let env = at.names.now(&cells.slots);
        let s = Scope {
            fc: &fc,
            rc: &[],
            env: &env,
            depth: at.depth,
            mdepth: at.mdepth,
        };
        let model = u32::from(at.in_model);
        self.in_model_measure = self.in_model_measure.saturating_add(model);
        let made = self.calc_ctx_with(filters, tabs, &s);
        self.in_model_measure = self.in_model_measure.saturating_sub(model);
        let mut made = made?;
        if !made.untold.is_empty() {
            return Err(Halt::Leave);
        }
        // the filter on the days: the period's own is the last one set, alone on its column
        let on: Vec<usize> = made
            .filters
            .iter()
            .enumerate()
            .filter(|(_, f)| match (&seen, &on_days) {
                (Some(_), _) => f.cols.as_slice() == [cal.column],
                (None, Some(cols)) => Arc::ptr_eq(&f.cols, cols),
                (None, None) => false,
            })
            .map(|(i, _)| i)
            .collect();
        match on.as_slice() {
            [one] => drop(made.filters.remove(*one)),
            _ => return Err(Halt::Leave),
        }
        let mut axes = Vec::new();
        for (c, p, cols) in own {
            if let Some(k) = made.filters.iter().position(|f| Arc::ptr_eq(&f.cols, &cols)) {
                // (a month left beside another month's days)
                if around.dates.iter().any(|(_, q)| *q == p) {
                    return Err(Halt::Leave);
                }
                made.filters.remove(k);
                axes.push((c, p));
            }
        }
        axes.sort_unstable_by_key(|(_, p)| *p);
        Ok(Around {
            day_at: around.day_at,
            sliced: around.sliced,
            slicer: Rc::clone(&around.slicer),
            calendar: Rc::clone(cal),
            seen: Rc::clone(days),
            told: false,
            fc: made,
            axes,
            dates: Vec::new(),
            blank_unsure: seen.is_none() && around.blank_unsure,
            stands: around.stands,
            long: around.long,
        })
    }

    // --- the expression ------------------------------------------------------------------------

    /// `e` over the days of `around`.
    fn over_days(&mut self, e: &Expr, around: &Around, at: &At, cells: &mut Cells<'_>) -> Done<Node> {
        if at.depth >= MAX_EXPR_DEPTH {
            return Err(Halt::Leave);
        }
        if let Some((agg, c)) = self.direct_agg(e, &at.names.env, 0) {
            // (these are changed from one cell to the next elsewhere: `preview_eval_running.rs`)
            if around.long && listed(agg) {
                return Err(Halt::Leave);
            }
            return self.day_totals(agg, c, around, cells);
        }
        let d = at.deeper();
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => {
                literal(e).map(Node::Const).ok_or(Halt::Leave)
            }
            // (a variable holds its value, whatever the context)
            Expr::Name { name, .. } => match at.names.slot(name) {
                Some((k, _)) => Ok(Node::Slot(*k)),
                None => self.same_value(e, at).map(Node::Const),
            },
            Expr::Column {
                table,
                name,
                variation: None,
                ..
            } => {
                let def = self.measure_def(table.as_deref(), name).ok_or(Halt::Leave)?;
                let (Some(body), true) = (&def.expr, at.mdepth < MAX_MEASURES) else {
                    return Err(Halt::Leave);
                };
                let inner = At {
                    names: Rc::new(Names::default()),
                    mdepth: at.mdepth.saturating_add(1),
                    in_model: at.in_model || def.in_model,
                    ..d
                };
                self.over_days(body, around, &inner, cells)
            }
            // (variables of the days seen are written where a condition compares with them)
            Expr::Var { bindings, body, .. } => {
                let mut known: Vec<(String, Expr)> = Vec::new();
                for b in bindings {
                    let value = upto::bounds_written(&b.value, &known, 0).ok_or(Halt::Leave)?;
                    if at.names.in_expr(&value) || !upto::rowless(self, &value, 0) {
                        return Err(Halt::Leave);
                    }
                    known.push((b.name.to_lowercase(), value));
                }
                let body = upto::bounds_written(body, &known, 0).ok_or(Halt::Leave)?;
                self.over_days(&body, around, &d, cells)
            }
            Expr::Unary { op, operand, .. } => {
                let x = self.over_days(operand, around, &d, cells)?;
                Ok(Node::Unary(op.to_ascii_uppercase(), Box::new(x)))
            }
            Expr::Binary { op, lhs, rhs, .. } if matches!(op.as_str(), "+" | "-" | "*" | "/") => {
                let a = Box::new(self.over_days(lhs, around, &d, cells)?);
                let b = Box::new(self.over_days(rhs, around, &d, cells)?);
                let of = |e: &Expr| Side::Of(Box::new(e.clone()), Rc::clone(&at.names));
                Ok(Node::Arith(op.clone(), a, b, Box::new((of(lhs), of(rhs)))))
            }
            Expr::Call { name, args, .. } => {
                let up = name.to_ascii_uppercase();
                match up.as_str() {
                    "DIVIDE" => {
                        let a = self.over_days(need(args, 0, &up)?, around, &d, cells)?;
                        let b = self.over_days(need(args, 1, &up)?, around, &d, cells)?;
                        let alt = match arg(args, 2) {
                            Some(x) => Some(Box::new(self.over_days(x, around, &d, cells)?)),
                            None => None,
                        };
                        Ok(Node::Divide(Box::new(a), Box::new(b), alt))
                    }
                    "CALCULATE" => self.calculated(args, around, at, cells),
                    "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => {
                        let args = to_date_args(e, &up, args)?;
                        split(&args)?;
                        self.calculated(&args, around, at, cells)
                    }
                    _ if is_balance(&up) => {
                        let args = balance_args(e, &up, args).ok_or(Halt::Leave)?;
                        split(&args)?;
                        self.calculated(&args, around, at, cells)
                    }
                    _ => Err(Halt::Leave),
                }
            }
            _ => Err(Halt::Leave),
        }
    }

    /// The scan of `agg(c)` by day, then by the grouping columns that reach its rows, whose positions
    /// come with it. `wanted`: the only days read, when they are given.
    fn by_day(
        &mut self,
        agg: Agg,
        c: ColId,
        around: &Around,
        wanted: Option<&Spans>,
        cells: &mut Cells<'_>,
    ) -> Done<(VecPlan, Others)> {
        let cal = &around.calendar;
        let t = self.col_table(c)?;
        let reach = self.reach(&around.fc, t)?;
        let reaches = |of: Option<&bool>| of.copied().unwrap_or(true);
        // (a row of several days would be added several times)
        if !reaches(reach.get(cal.table)) || self.group_lut(&around.fc, t, cal.column)?.is_none() {
            return Err(Halt::Leave);
        }
        let (mut cols, mut others) = (Vec::new(), Vec::new());
        for (a, p) in &around.axes {
            if !reaches(reach.get(self.col_table(*a)?)) {
                continue;
            }
            if self.group_lut(&around.fc, t, *a)?.is_none() {
                return Err(Halt::Leave);
            }
            cols.push(*a);
            others.push(*p);
        }
        let day = around.day_at.unwrap_or(0);
        let day = others.iter().filter(|p| **p < day).count();
        cols.insert(day, cal.column);
        let mut fc = around.fc.child();
        let every = around.day_at.is_some() || self.serves_the_plain_sum(&cols)?;
        if let Some(spans) = wanted.filter(|_| around.sliced || !every) {
            let mut read = vec![false; cal.len()];
            for r in &spans.runs {
                let of = read.get_mut(r.0 as usize..r.1 as usize);
                of.into_iter().flatten().for_each(|x| *x = true);
            }
            let (slicer, held) = around.slicer.as_ref();
            // (place 0, the rows without a day, is not one the slicer's filters leave)
            let within = !slicer.is_empty()
                && read.first() != Some(&true)
                && read.iter().zip(held).all(|(wanted, seen)| !wanted || *seen);
            if within {
                fc.filters.extend(slicer.iter().cloned());
            } else if few(&read) {
                let codes = read.iter().zip(&cal.code).filter(|(x, _)| **x).map(|(_, c)| *c);
                let f = self.codes_filter(cal.column, &codes.collect::<Vec<u32>>())?;
                fc.filters.push(f);
            }
        }
        let plan = self
            .grouped_plan((agg, c), &fc, &cols, false)?
            .ok_or(Halt::Leave)?;
        self.hold(&plan.entry, cells)?;
        Ok((plan, Others { pos: others, day }))
    }

    /// The scan by day that [`Engine::period_node`] asks for to give `e`, the aggregation `agg` over a period,
    /// made before the plain one of the grouping `groups` under `base`, which is then found in it.
    /// `false`: `e` is not one it gives.
    pub(in crate::preview::general::storage) fn read_period_first(
        &mut self,
        (agg, c): (Agg, ColId),
        e: &Expr,
        base: &FCtx,
        groups: &[ColId],
    ) -> Result<bool, Fail> {
        let Some((up, args)) = call(e) else {
            return Ok(false);
        };
        let args = match up.starts_with("TOTAL") {
            true => to_date_args(e, &up, args)?,
            false => args.to_vec(),
        };
        let axis = match args.as_slice() {
            [_, Some(one)] => self.compared_axis(one),
            _ => None,
        };
        // (a condition up to a value of the cell reads the days as a period does)
        let (column, to_date) = if let Some(column) = axis {
            (column, false)
        } else {
            let Ok((dates, others)) = split(&args) else {
                return Ok(false);
            };
            let Ok(column) = self.date_column(dates, 0) else {
                return Ok(false);
            };
            if !others.is_empty() {
                return Ok(false);
            }
            let to_date = up_to_a_day(dates);
            (column, to_date)
        };
        let table = self.col_table(column)?;
        // (by day, the plain scan is the one, but where a slicer leaves some of the days)
        if groups.contains(&column) && !base.filters.iter().any(|f| f.table == table) {
            return Ok(true);
        }
        let mut fc = base.child();
        let mut few = false;
        if base.filters.iter().any(|f| f.table == table) {
            // under a slicer of dates, which a period replaces, every day is read: not for a few of them, but
            // those of a period up to a day are among them (an earlier year's are read on their own)
            let days = self.values_codes(base, column, false)?.len();
            few = days.saturating_mul(4) < self.col(column)?.values.len();
            if few && !(to_date && self.is_date_key(column)) {
                if self.slicer_spares(c, base, table)? {
                    return Ok(true);
                }
                few = false;
            }
            if !few && self.is_date_key(column) {
                let cols = self.table_cols(table).into_iter().collect();
                self.remove_cols(&mut fc.filters, &cols)?;
            }
        }
        let base = &fc;
        let t = self.col_table(c)?;
        let reach = self.reach(base, t)?;
        let mut cols = Vec::with_capacity(groups.len().saturating_add(1));
        for g in groups {
            let of = self.col_table(*g)?;
            if *g == column || of != table && reach.get(of).copied().unwrap_or(true) {
                cols.push(*g);
            }
        }
        if !cols.contains(&column) {
            cols.insert(0, column);
        }
        if !reach.get(table).copied().unwrap_or(true) {
            return Ok(few);
        }
        for g in &cols {
            if self.group_lut(base, t, *g)?.is_none() {
                return Ok(few);
            }
        }
        // (the period reads the days it needs, and the plain sum its own groups)
        if !self.serves_the_plain_sum(&cols)? {
            return Ok(true);
        }
        Ok(self.grouped_plan((agg, c), base, &cols, false)?.is_some() || few)
    }

    /// Whether `e` shows the days up to those of the cell (`TOTALYTD`, `CALCULATE` over `DATESYTD`), which are among a slicer's.
    pub(in crate::preview::general::storage) fn to_date(&self, e: &Expr) -> bool {
        call(e).is_some_and(|(up, args)| match up.as_str() {
            "TOTALYTD" | "TOTALQTD" | "TOTALMTD" => true,
            "CALCULATE" => args.get(1).and_then(Option::as_ref).is_some_and(up_to_a_day),
            _ => false,
        })
    }

    /// Whether the slicers on the calendar `table` spare a scan of `c` under `base` more than half of the rows it
    /// reads without them: the plain sum and that of a period, a scan each under them, then cost less
    /// than the one of every day that gives both.
    fn slicer_spares(&mut self, c: ColId, base: &FCtx, table: TabId) -> Result<bool, Fail> {
        let t = self.col_table(c)?;
        let mut other = base.child();
        other.filters.retain(|f| f.table != table);
        self.spares_half(t, base, &other)
    }

    /// Whether a scan of `t` reads less than half as many rows under `fewer` as under `all`.
    pub(in crate::preview::general::storage) fn spares_half(
        &mut self,
        t: TabId,
        fewer: &FCtx,
        all: &FCtx,
    ) -> Result<bool, Fail> {
        let n = self.rows(t)?;
        let left = |eng: &mut Self, fc: &FCtx| {
            let p = eng.pred(fc, t)?;
            Ok::<usize, Fail>(p.map_or(n, |p| p.selection().rows_read()))
        };
        let (fewer, all) = (left(self, fewer)?, left(self, all)?);
        Ok(fewer.saturating_mul(2) < all)
    }

    /// Whether the plain `agg(c)` by month is worth adding up from a scan of every day by `cols`: not when
    /// the days make many more groups.
    fn serves_the_plain_sum(&mut self, cols: &[ColId]) -> Result<bool, Fail> {
        let mut groups = 1usize;
        for g in cols {
            groups = groups.saturating_mul(self.col(*g)?.values.len());
        }
        Ok(groups <= MANY_GROUPS)
    }

    /// `agg(c)` over the days of each cell, when these are the same days in all of them (last year's, by customer,
    /// under a slicer of a year) and a scan by day would make far more groups than the cells ask for: the days are
    /// then a filter as any other. `None`: another way.
    fn one_period(
        &mut self,
        agg: Agg,
        c: ColId,
        around: &Around,
        cells: &mut Cells<'_>,
    ) -> Done<Option<Node>> {
        let (cal, seen) = (&around.calendar, &around.seen);
        let runs = seen.of(0);
        if runs.is_empty() || (1..seen.keys.count).any(|k| seen.of(k) != runs) {
            return Ok(None);
        }
        let t = self.col_table(c)?;
        let reach = self.reach(&around.fc, t)?;
        let reaches = |of: Option<&bool>| of.copied().unwrap_or(true);
        if !reaches(reach.get(cal.table)) || self.group_lut(&around.fc, t, cal.column)?.is_none() {
            return Ok(None);
        }
        let (mut cols, mut pos) = (vec![cal.column], Vec::new());
        for (a, p) in &around.axes {
            if reaches(reach.get(self.col_table(*a)?)) {
                cols.push(*a);
                pos.push(*p);
            }
        }
        if around.day_at.is_some() || self.serves_the_plain_sum(&cols)? {
            return Ok(None);
        }
        cols.remove(0);
        for g in &cols {
            if self.group_lut(&around.fc, t, *g)?.is_none() {
                return Ok(None);
            }
        }
        let codes = runs.iter().map(|r| cal.code.get(r.0 as usize..r.1 as usize));
        let codes = codes.collect::<Option<Vec<_>>>().ok_or(Halt::Leave)?.concat();
        let mut fc = around.fc.child();
        fc.filters.push(self.codes_filter(cal.column, &codes)?);
        let Some(plan) = self.grouped_plan((agg, c), &fc, &cols, false)? else {
            return Ok(None);
        };
        self.hold(&plan.entry, cells)?;
        let n = cells.combos.len();
        let charge = self.charge_bytes(
            &|| format!("the periods of {n} combinations"),
            n.saturating_mul(std::mem::size_of::<V>()),
        )?;
        cells.charges.push(charge);
        self.tick(n)?;
        let mut out = Vec::with_capacity(n);
        let mut combo = Vec::with_capacity(pos.len());
        for i in 0..n {
            let of = cells.combos.get(i).ok_or(Halt::Leave)?;
            combo.clear();
            for p in &pos {
                combo.push(*of.get(*p).ok_or(Halt::Leave)?);
            }
            out.push(self.plan_value(&plan, plan.group_of(&combo))?);
        }
        #[cfg(test)]
        ONE_PERIOD.with(|h| h.set(h.get().saturating_add(1)));
        Ok(Some(Node::Values(out, None)))
    }

    /// `agg(c)` over the days of each cell.
    fn day_totals(&mut self, agg: Agg, c: ColId, around: &Around, cells: &mut Cells<'_>) -> Done<Node> {
        if let Some(node) = self.one_period(agg, c, around, cells)? {
            return Ok(node);
        }
        let (cal, seen) = (&around.calendar, &around.seen);
        let (plan, others) = self.by_day(agg, c, around, Some(seen), cells)?;
        let n = cells.combos.len();
        // (a growth names last year's sum twice)
        let made = cells.periods.iter().find(|m| {
            Arc::ptr_eq(&m.entry, &plan.entry)
                && (m.agg, m.column) == (agg, c)
                && m.others == others.pos
                && m.seen.same(seen)
        });
        if let Some(m) = made {
            self.tick(n)?;
            return Ok(Node::Values(m.values.as_ref().clone(), None));
        }
        let own = self.keys(&others.pos, cells)?;
        let acc = &plan.entry.acc;
        let exact = matches!(
            acc,
            Acc::Rows(_) | Acc::Blanks(_) | Acc::Cur(_) | Acc::Int(_) | Acc::Real(..)
        );
        let carried = Total::carries(agg, acc);
        let charge = self.charge_bytes(
            &|| format!("the periods of {n} combinations"),
            n.saturating_mul(std::mem::size_of::<V>().saturating_mul(2).saturating_add(8)),
        )?;
        cells.charges.push(charge);
        // the cells of each combination of the other columns, with their contexts
        let mut upto = vec![0usize; own.count.saturating_add(1)];
        for i in 0..n {
            let k = own.at(i).saturating_add(1);
            let x = upto.get_mut(k).ok_or(Halt::Leave)?;
            *x = x.saturating_add(1);
        }
        let mut all = 0usize;
        for x in &mut upto {
            all = all.saturating_add(*x);
            *x = all;
        }
        let bounds = upto.clone();
        let mut order = vec![(0u32, 0u32); n];
        for i in 0..n {
            let at = upto.get_mut(own.at(i)).ok_or(Halt::Leave)?;
            *order.get_mut(*at).ok_or(Halt::Leave)? = (small(i), small(seen.keys.at(i)));
            *at = at.saturating_add(1);
        }
        let mut out = vec![V::Blank; n];
        let mut combo = Vec::new();
        let mut held_now = Sliding::of(acc);
        let mut groups: Vec<Option<usize>> = Vec::new();
        let mut sums: Vec<(i128, u64)> = Vec::new();
        let mut buf: Vec<usize> = Vec::new();
        let most = n.saturating_mul(DAYS_PER_CELL);
        let mut done = 0usize;
        for ends in bounds.windows(2) {
            let of = match ends {
                [a, b] => order.get(*a..*b).unwrap_or_default(),
                _ => &[],
            };
            let runs_of = |k: u32| seen.of(k as usize);
            let from = of
                .iter()
                .filter_map(|(_, k)| runs_of(*k).first())
                .map(|r| r.0)
                .min();
            let to = of
                .iter()
                .filter_map(|(_, k)| runs_of(*k).last())
                .map(|r| r.1)
                .max();
            let (Some(from), Some(to), Some((one, _))) = (from, to, of.first()) else {
                continue;
            };
            others.fill(&mut combo, cells, *one as usize)?;
            groups.clear();
            for code in cal.code.get(from as usize..to as usize).ok_or(Halt::Leave)? {
                *combo.get_mut(others.day).ok_or(Halt::Leave)? = *code;
                groups.push(plan.group_of(&combo));
            }
            let mut work = groups.len();
            if exact {
                sums.clear();
                sums.push((0, 0));
                let (mut sum, mut rows) = (0i128, 0u64);
                for g in &groups {
                    if let Some(g) = g {
                        let (x, k) = exact_of(agg, acc, *g);
                        sum = sum.saturating_add(x);
                        rows = rows.saturating_add(k);
                    }
                    sums.push((sum, rows));
                }
            }
            let place = |p: u32| p.saturating_sub(from) as usize;
            if let Some(h) = &mut held_now {
                h.clear();
            }
            let mut last: Option<(Run, V)> = None;
            let mut grown: Option<(Run, Total)> = None;
            for (i, k) in of {
                let runs = runs_of(*k);
                if runs.is_empty() {
                    continue;
                }
                // the same days as the last cell's (a quarter before, day after day), or one day alone
                if let ([r], Some((run, v))) = (runs, &last)
                    && r == run
                {
                    *out.get_mut(*i as usize).ok_or(Halt::Leave)? = v.clone();
                    continue;
                }
                let alone = match runs {
                    [(a, b)] if !exact && b.saturating_sub(*a) == 1 => groups.get(place(*a)).copied(),
                    _ => None,
                };
                let v = if let Some(g) = alone {
                    self.plan_value(&plan, g)?
                } else if exact {
                    let (mut sum, mut rows) = (0i128, 0u64);
                    for r in runs {
                        let a = sums.get(place(r.0)).ok_or(Halt::Leave)?;
                        let b = sums.get(place(r.1)).ok_or(Halt::Leave)?;
                        sum = sum.saturating_add(b.0.saturating_sub(a.0));
                        rows = rows.saturating_add(b.1.saturating_sub(a.1));
                    }
                    let total = match acc {
                        Acc::Cur(_) => Total::Exact(true, sum, rows),
                        Acc::Int(_) => Total::Exact(false, sum, rows),
                        Acc::Real(grid, _) => Total::Real(*grid, sum, rows),
                        _ => Total::Rows(rows),
                    };
                    self.total_value(&total, agg, c, &plan.d, acc)?
                } else {
                    let held = |r: &Run| groups.get(place(r.0)..place(r.1)).unwrap_or_default();
                    let held = runs.iter().flat_map(held).flatten().copied();
                    let one = match (&mut held_now, runs) {
                        (Some(h), [r]) if carried => Some((h, place(r.0)..place(r.1))),
                        _ => None,
                    };
                    if let Some((h, run)) = one {
                        work = work.saturating_add(h.moved(acc, &groups, run));
                        self.slid_value(h, agg, c, &plan.d)?
                    } else if carried {
                        // a run that starts where the last cell's did and goes on: its total too
                        let on = match (grown.take(), runs) {
                            (Some((run, total)), [r]) if run.0 == r.0 && run.1 <= r.1 => Some((run.1, total)),
                            _ => None,
                        };
                        let (from, mut total) = on.unwrap_or_else(|| (0, Total::new(acc)));
                        let left = |r: &Run| groups.get(place(r.0.max(from))..place(r.1)).unwrap_or_default();
                        for g in runs.iter().flat_map(left).flatten() {
                            total.add(agg, acc, *g);
                            work = work.saturating_add(1);
                        }
                        let v = self.total_value(&total, agg, c, &plan.d, acc)?;
                        if let [r] = runs {
                            grown = Some((*r, total));
                        }
                        v
                    } else {
                        buf.clear();
                        buf.extend(held);
                        buf.sort_unstable();
                        work = work.saturating_add(buf.len());
                        self.fold(agg, c, &plan.d, &plan.entry, &buf)?
                    }
                };
                if let [r] = runs {
                    last = Some((*r, v.clone()));
                }
                *out.get_mut(*i as usize).ok_or(Halt::Leave)? = v;
            }
            done = done.saturating_add(work);
            if done > most {
                return Err(Halt::Leave);
            }
            self.tick(work)?;
        }
        cells.periods.push(Made {
            entry: Arc::clone(&plan.entry),
            agg,
            column: c,
            others: others.pos,
            seen: Rc::clone(seen),
            values: Rc::new(out.clone()),
        });
        Ok(Node::Values(out, None))
    }
}

/// The values of an aggregation over the days of each cell, for the next time the measure asks for them.
pub(super) struct Made {
    entry: Arc<Entry>,
    agg: Agg,
    column: ColId,
    others: Vec<usize>,
    seen: Rc<Spans>,
    values: Rc<Vec<V>>,
}

impl Engine<'_, '_> {
    /// `agg(c)` of the rows held of each value, as [`spread`] gives it.
    fn slid_value(&mut self, h: &Sliding, agg: Agg, c: ColId, d: &ColData) -> Result<V, Fail> {
        let nums = self.spread_nums(agg, c, d)?;
        if let (Agg::Sum | Agg::Avg, false, Some(nums)) = (agg, d.kinds().2, &nums) {
            return Ok(added(agg, nums, held_codes(&h.rows)));
        }
        spread(agg, d, nums.as_deref().map(Vec::as_slice), held_codes(&h.rows))
    }
}

/// The exact sum and the count of a group (the count alone for rows and values counted).
#[inline]
fn exact_of(agg: Agg, acc: &Acc, g: usize) -> (i128, u64) {
    let at = |v: &[u64]| (0, v.get(g).copied().unwrap_or(0));
    match acc {
        Acc::Rows(v) => at(v),
        Acc::Blanks(b) if agg == Agg::CountBlank => at(&b.blank),
        Acc::Blanks(b) => at(&b.nonblank),
        Acc::Cur(v) | Acc::Int(v) | Acc::Real(_, v) => v.get(g),
        _ => (0, 0),
    }
}

/// Whether every value of the days is needed together: nothing goes on from one cell to the next.
fn listed(agg: Agg) -> bool {
    matches!(
        agg,
        Agg::Distinct | Agg::DistinctNoBlank | Agg::Median | Agg::Percentile(_)
    )
}

/// Whether the days `dates` are those of a period up to a day of the cell.
fn up_to_a_day(dates: &Expr) -> bool {
    call(dates).is_some_and(|(up, _)| matches!(up.as_str(), "DATESYTD" | "DATESQTD" | "DATESMTD"))
}

/// Whether a quarter of the days, or fewer, are among them.
fn few(read: &[bool]) -> bool {
    read.iter().filter(|x| **x).count().saturating_mul(4) < read.len()
}

/// The columns of a scan by day: the positions of the grouping's, and the place of the day among them.
struct Others {
    pos: Vec<usize>,
    day: usize,
}

impl Others {
    /// The codes of cell `i`, any code for the day.
    fn fill(&self, combo: &mut Vec<u32>, cells: &Cells<'_>, i: usize) -> Done<()> {
        let of = cells.combos.get(i).ok_or(Halt::Leave)?;
        combo.clear();
        for p in &self.pos {
            combo.push(*of.get(*p).ok_or(Halt::Leave)?);
        }
        combo.insert(self.day.min(combo.len()), 0);
        Ok(())
    }
}

/// The rows of each value over a run of days that moves from one cell to the next: only the days that
/// enter and leave are counted.
struct Sliding {
    rows: Vec<u64>,
    run: Range<usize>,
}

impl Sliding {
    /// `None`: the scan does not hold the rows of each value.
    fn of(acc: &Acc) -> Option<Sliding> {
        let card = match acc {
            Acc::Hist(h, _) => h.card,
            Acc::Counts(k, _) => k.card(),
            _ => return None,
        };
        Some(Sliding {
            rows: vec![0; card],
            run: 0..0,
        })
    }

    fn clear(&mut self) {
        self.rows.fill(0);
        self.run = 0..0;
    }

    fn change(&mut self, acc: &Acc, groups: &[Option<usize>], days: Range<usize>, more: bool) -> usize {
        let turn = |a: &mut u64, n: u64| {
            *a = if more {
                a.wrapping_add(n)
            } else {
                a.wrapping_sub(n)
            };
        };
        let mut read = 0usize;
        for g in groups.get(days).unwrap_or_default().iter().flatten() {
            match acc {
                Acc::Hist(h, _) => {
                    let of = h.group(*g);
                    read = read.saturating_add(of.len());
                    self.rows.iter_mut().zip(of).for_each(|(a, n)| turn(a, *n));
                }
                Acc::Counts(k, _) => {
                    read = read.saturating_add(k.held(*g));
                    for (code, n) in k.group(*g) {
                        if let Some(a) = self.rows.get_mut(code as usize) {
                            turn(a, n);
                        }
                    }
                }
                _ => {}
            }
        }
        read
    }

    /// Moves to the days `to`; what was read, in values.
    fn moved(&mut self, acc: &Acc, groups: &[Option<usize>], to: Range<usize>) -> usize {
        let now = self.run.clone();
        let both = now.start.max(to.start)..now.end.min(to.end);
        let mut read = self.rows.len();
        if both.len().saturating_mul(2) < now.len() || both.is_empty() {
            self.clear();
            read = read.saturating_add(self.change(acc, groups, to.clone(), true));
        } else {
            for (days, more) in [
                (now.start..both.start, false),
                (both.end..now.end, false),
                (to.start..both.start, true),
                (both.end..to.end, true),
            ] {
                read = read.saturating_add(self.change(acc, groups, days, more));
            }
        }
        self.run = to;
        read
    }
}

fn codes_of(cal: &Calendar, runs: &[Run]) -> Vec<u32> {
    let of = |r: &Run| cal.code.get(r.0 as usize..r.1 as usize).unwrap_or_default();
    runs.iter().flat_map(of).copied().collect()
}

/// The day of a bound in context `i`, which shows the days `shown`, as the evaluator reads it; `None`: a blank.
fn day_at(b: Bound, cal: &Calendar, shown: &Spans, i: usize) -> Done<Option<i64>> {
    let value = |p: u32| cal.value.get(p as usize).copied();
    let of = match b.of {
        From::Is(x) => x,
        From::First => shown.ends(i).and_then(|(p, _)| value(p)),
        From::Last => shown.ends(i).and_then(|(_, p)| value(p)),
    };
    let x = match b.plus {
        // (a blank adds as zero)
        Some(by) => Some(of.unwrap_or(0.0) + by),
        None => of,
    };
    match x {
        Some(x) if !x.is_finite() || x.abs() >= LAST_DAY => Err(Halt::Leave),
        x => Ok(x.map(|x| x.floor() as i64)),
    }
}

/// The one period among the filters of `CALCULATE(args)`, and the other filters.
fn split(args: &[Option<Expr>]) -> Done<(&Expr, Vec<&Expr>)> {
    let is = |e: &&Expr| call(e).is_some_and(|(up, _)| gives_dates(&up));
    let (dates, others): (Vec<&Expr>, Vec<&Expr>) = args.iter().skip(1).flatten().partition(is);
    match dates.as_slice() {
        [one] => Ok((*one, others)),
        _ => Err(Halt::Leave),
    }
}

/// The arguments of the `CALCULATE` a balance function is, its own name the function of the day it reads.
fn balance_args(e: &Expr, up: &str, args: &[Option<Expr>]) -> Option<Vec<Option<Expr>>> {
    let (body, dates) = (arg(args, 0)?, arg(args, 1)?);
    let year = up.ends_with("YEAR");
    let (filter, end) = match (arg(args, 2), arg(args, 3)) {
        (Some(x @ Expr::Str { .. }), None) if year => (None, Some(x)),
        (f, None) => (f, None),
        (f, Some(x)) if year => (f, Some(x)),
        _ => return None,
    };
    let mut of = vec![Some(dates.clone())];
    of.extend(end.map(|x| Some(x.clone())));
    let day = Expr::Call {
        name: up.to_string(),
        name_span: e.span(),
        args: of,
        span: e.span(),
    };
    let mut all = vec![Some(body.clone()), Some(day)];
    all.extend(filter.map(|f| Some(f.clone())));
    Some(all)
}

fn constant_scope<'s>(fc: &'s FCtx, env: &'s super::Env) -> Scope<'s> {
    Scope {
        fc,
        rc: &[],
        env,
        depth: 0,
        mdepth: 0,
    }
}

#[cfg(test)]
thread_local! {
    /// The measures computed so on this thread, for the tests.
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Those whose days were the same in every cell ([`Engine::one_period`]).
    static ONE_PERIOD: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(in crate::preview::general) fn one_periods() -> usize {
    ONE_PERIOD.with(std::cell::Cell::get)
}

#[cfg(test)]
pub(in crate::preview::general) fn period_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get().saturating_add(1)));
}
