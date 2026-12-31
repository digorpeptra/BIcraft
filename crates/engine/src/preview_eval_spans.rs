//! Sums over a period that moves with the cell (`docs/dev/storage-engine.md`, "Members counted in the
//! cells"): `CALCULATE([Sales], DATESINPERIOD('Date'[Date], MAX('Date'[Date]), -28, DAY))` and
//! `AVERAGEX(DATESINPERIOD(…), [Sales])` by day.
//! Role: evaluate measure date (fast-path)
//!
//! The evaluator lists the dates of each cell's period, makes a filter or rows of them, and adds up the
//! sales of each. The dates of a period follow one another among the sorted dates of the column, so one
//! scan of the sales by date and two places tell a cell its sum, and how many of the dates have one.
//!
//! What the filter of `CALCULATE` replaces is the evaluator's own answer ([`Engine::calc_ctx`]) in the
//! first cell: it depends on the column, not on the dates. Exact sums alone ([`Engine::sums_exactly`]), and a
//! column that holds dates and nothing else. Under `CALCULATE`, each row has to come from one date at most: one that
//! several lead to (a budget by month, related many-to-many to the months of the days) counts once there.

use std::sync::Arc;

use bicraft_dax::ast::Expr;

use super::super::super::{arg, currency, day_of, need, period_from, reads_data};
use super::super::Acc;
use super::{Agg, At, Cells, ColId, Combos, Done, Engine, Env, FCtx, Halt, Node, V, VecPlan, off};

/// Fewest cells: a few read their own dates sooner than a scan by date.
const MIN_CELLS: usize = crate::preview::limit(8, 2);

/// What is made of the sums of the dates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Read {
    Sum,
    Average,
    Count,
}

/// The first and the last day of the period of a cell.
enum Bounds {
    /// `DATESINPERIOD(c, start, n, unit)`.
    From(Node, Box<dyn Fn(i64) -> Option<(i64, i64)>>),
    /// `DATESBETWEEN(c, first, last)`.
    Between(Node, Node),
}

pub(super) struct Span {
    read: Read,
    bounds: Bounds,
    /// The sums by the cells' columns and by date.
    plan: VecPlan,
    /// For each column of the scan, its codes' stride in a group's number and its position in a
    /// combination.
    axes: Vec<(usize, usize, usize)>,
    /// The stride of the dates' codes.
    stride: usize,
    /// The days of the column, sorted, and their codes.
    days: Arc<Vec<(i64, f64)>>,
    codes: Arc<Vec<u32>>,
    /// Up to each day, the sum and the days that have one, when the dates alone group the scan.
    before: Vec<(i128, u64)>,
}

impl Engine<'_, '_> {
    /// `up(src, …)` where `src` is a period: an iterator over its dates, or `CALCULATE` under them.
    pub(super) fn span_node(
        &mut self,
        up: &str,
        args: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Node> {
        if off()
            || at.row.is_some()
            || !at.level.rows.is_empty()
            || at.level.parts > 1
            || cells.combos.len() < MIN_CELLS
            || !self.groups.is_empty()
            || self.reads_a_source()
        {
            return Err(Halt::Leave);
        }
        let (src, body, read) = match (up, args) {
            ("CALCULATE", [Some(body), Some(src)]) => (src, body, Read::Sum),
            ("SUMX", [Some(src), Some(body)]) => (src, body, Read::Sum),
            ("AVERAGEX", [Some(src), Some(body)]) => (src, body, Read::Average),
            ("COUNTX" | "COUNTAX", [Some(src), Some(body)]) => (src, body, Read::Count),
            _ => return Err(Halt::Leave),
        };
        let Expr::Call {
            name, args: dates, ..
        } = src
        else {
            return Err(Halt::Leave);
        };
        let between = match (name.to_ascii_uppercase().as_str(), dates.len()) {
            ("DATESINPERIOD", 4) => false,
            ("DATESBETWEEN", 3) => true,
            _ => return Err(Halt::Leave),
        };
        let calculated = up == "CALCULATE";
        // (alone, an aggregation does not turn the row into filters)
        if at.names.in_expr(body) || !calculated && !self.transits(body) {
            return Err(Halt::Leave);
        }
        let Some((Agg::Sum, summed)) = self.direct_agg(body, &Env::new(), 0) else {
            return Err(Halt::Leave);
        };
        let c = match need(dates, 0, name)? {
            e @ Expr::Column { .. } => self.col_ref(e).ok_or(Halt::Leave)?,
            _ => return Err(Halt::Leave),
        };
        if !self.sums_exactly(summed)? {
            return Err(Halt::Leave);
        }
        let days = self.all_dates(c)?;
        let codes = self
            .cols
            .get(c)
            .and_then(|i| i.date_codes.clone())
            .ok_or(Halt::Leave)?;
        // the context of the sum but for its dates, and the columns the cells still vary by
        let (fc, left) = match calculated {
            true => self.around_dates(args, c, at, cells)?,
            false => {
                let mut fc = at.level.fc.child();
                self.remove_cols(&mut fc.filters, &std::collections::HashSet::from([c]))?;
                let left = at.level.axes.iter().filter(|(a, _)| *a != c);
                (fc, left.copied().collect())
            }
        };
        // (a row that several dates lead to would be added once for each, where `CALCULATE` adds it once; an
        // iterator over the dates adds it for each of them)
        let t = self.col_table(summed)?;
        if calculated && self.group_lut(&fc, t, c)?.is_none() {
            return Err(Halt::Leave);
        }
        let of: Vec<ColId> = left.iter().map(|(a, _)| *a).chain([c]).collect();
        let plan = self.vector_plan(Agg::Sum, summed, &fc, &of)?.ok_or(Halt::Leave)?;
        if plan.entry.by.is_some() || !matches!(plan.entry.acc, Acc::Cur(_) | Acc::Int(_)) {
            return Err(Halt::Leave);
        }
        self.hold(&plan.entry, cells)?;
        // (the last column varies fastest)
        let (mut stride, mut by_date, mut axes) = (1usize, None, Vec::new());
        for (card, p) in plan.entry.cards.iter().zip(&plan.pos).rev() {
            match left.get(*p) {
                Some((_, at)) => axes.push((*card, stride, *at)),
                None => by_date = Some(stride),
            }
            stride = stride.checked_mul((*card).max(1)).ok_or(Halt::Leave)?;
        }
        let stride = by_date.ok_or(Halt::Leave)?;
        let bounds = self.period_bounds(between, name, dates, at, cells)?;
        let mut p = Span {
            read,
            bounds,
            plan,
            axes,
            stride,
            days,
            codes,
            before: Vec::new(),
        };
        if p.axes.is_empty() {
            self.tick(p.codes.len())?;
            let (mut sum, mut some) = (0i128, 0u64);
            p.before.push((sum, some));
            for code in p.codes.iter() {
                let (x, n) = p.of_date(0, *code);
                sum = sum.saturating_add(x);
                some += u64::from(n > 0);
                p.before.push((sum, some));
            }
        }
        hit();
        Ok(Node::Span(Box::new(p)))
    }

    /// Whether `body` turns the row it is evaluated in into filters: a measure, or `CALCULATE` without
    /// other filters.
    pub(super) fn transits(&mut self, body: &Expr) -> bool {
        match body {
            Expr::Column { table, name, .. } => self.measure_def(table.as_deref(), name).is_some(),
            Expr::Call { name, args, .. } => name.eq_ignore_ascii_case("CALCULATE") && args.len() == 1,
            _ => false,
        }
    }

    /// The context `CALCULATE(args)` makes in the first cell without its filter on the dates `c`, and
    /// the cells' own columns whose filters it leaves.
    fn around_dates(
        &mut self,
        args: &[Option<Expr>],
        c: ColId,
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<(FCtx, Vec<(ColId, usize)>)> {
        let (mut fc, own) = self.in_cell(at, cells, 0, |eng, s, own| {
            Ok((eng.calc_ctx(args, s)?, own.to_vec()))
        })?;
        let mut left = Vec::new();
        for (axis, cols) in at.level.axes.iter().zip(&own) {
            if let Some(k) = fc.filters.iter().position(|f| Arc::ptr_eq(&f.cols, cols)) {
                fc.filters.remove(k);
                left.push(*axis);
            }
        }
        // the dates' filter is on their column alone, and no other is on it
        let on: Vec<usize> = (0..fc.filters.len())
            .filter(|i| fc.filters.get(*i).is_some_and(|f| f.cols.contains(&c)))
            .collect();
        match on.as_slice() {
            [i] if fc.filters.get(*i).is_some_and(|f| f.cols.as_slice() == [c]) => {
                fc.filters.remove(*i);
            }
            _ => return Err(Halt::Leave),
        }
        if left.iter().any(|(a, _)| *a == c) {
            return Err(Halt::Leave);
        }
        Ok((fc, left))
    }

    fn period_bounds(
        &mut self,
        between: bool,
        name: &str,
        dates: &[Option<Expr>],
        at: &At,
        cells: &mut Cells<'_>,
    ) -> Done<Bounds> {
        let d = at.deeper();
        let first = self.node(need(dates, 1, name)?, &d, cells)?;
        if between {
            return Ok(Bounds::Between(
                first,
                self.node(need(dates, 2, name)?, &d, cells)?,
            ));
        }
        let count = need(dates, 2, name)?;
        if reads_data(count, &at.names.env, 0) || at.names.in_expr(count) {
            return Err(Halt::Leave);
        }
        let k = self.in_cell(at, cells, 0, |eng, s, _| eng.int_arg(count, s))?;
        let unit = self.interval(arg(dates, 3), name)?;
        Ok(Bounds::From(
            first,
            Box::new(move |start| period_from(start, k, unit)),
        ))
    }

    /// The value of `p` in cell `i`.
    pub(super) fn span_value(&mut self, p: &mut Span, cells: &mut Cells<'_>, i: usize) -> Done<V> {
        let range = match &mut p.bounds {
            Bounds::From(first, of) => day_of(&self.cell(first, cells, i)?)?.and_then(&**of),
            Bounds::Between(first, last) => {
                let first = day_of(&self.cell(first, cells, i)?)?;
                let last = day_of(&self.cell(last, cells, i)?)?;
                let end = |d: Option<&(i64, f64)>| d.map_or(0, |d| d.0);
                Some((
                    first.unwrap_or_else(|| end(p.days.first())),
                    last.unwrap_or_else(|| end(p.days.last())),
                ))
            }
        };
        let Some((lo, hi)) = range.filter(|(lo, hi)| lo <= hi) else {
            return Ok(V::Blank);
        };
        let from = p.days.partition_point(|(d, _)| *d < lo);
        let to = p.days.partition_point(|(d, _)| *d <= hi);
        let (sum, some) = match (p.before.get(from), p.before.get(to)) {
            (Some(a), Some(b)) => (b.0.saturating_sub(a.0), b.1.saturating_sub(a.1)),
            _ => {
                let Some(base) = p.group(cells.combos, i) else {
                    return Ok(V::Blank);
                };
                cells.folded = cells.folded.saturating_add(to.saturating_sub(from));
                let (mut sum, mut some) = (0i128, 0u64);
                for code in p.codes.get(from..to).unwrap_or(&[]) {
                    let (x, n) = p.of_date(base, *code);
                    sum = sum.saturating_add(x);
                    some += u64::from(n > 0);
                }
                (sum, some)
            }
        };
        if some == 0 {
            return Ok(V::Blank);
        }
        let money = matches!(p.plan.entry.acc, Acc::Cur(_));
        Ok(match (p.read, money) {
            (Read::Count, _) => V::Num(some as f64),
            (Read::Sum, true) => V::amount_of(Some(sum)).map_err(|_| Halt::Leave)?,
            (Read::Sum, false) => V::whole_result(sum),
            (Read::Average, true) => {
                V::amount_of(currency::div_wide(sum, i128::from(some))).map_err(|_| Halt::Leave)?
            }
            (Read::Average, false) => V::Num(sum as f64 / some as f64),
        })
    }
}

impl Span {
    /// The number of the group of cell `i` at the dates' first code; `None`: it has no row.
    fn group(&self, combos: &Combos, i: usize) -> Option<usize> {
        let combo = combos.get(i)?;
        self.axes.iter().try_fold(0usize, |g, (card, stride, at)| {
            let code = *combo.get(*at)? as usize;
            (code < *card).then(|| g.saturating_add(code.saturating_mul(*stride)))
        })
    }

    /// The sum and the values of the date `code` in the group `base`.
    fn of_date(&self, base: usize, code: u32) -> (i128, u64) {
        let g = base.saturating_add((code as usize).saturating_mul(self.stride));
        match &self.plan.entry.acc {
            Acc::Cur(sums) | Acc::Int(sums) => sums.get(g),
            _ => (0, 0),
        }
    }
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Measures over a moving period read from sums by date so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn spans_hits() -> usize {
    HITS.with(std::cell::Cell::get)
}

/// One more measure.
fn hit() {
    #[cfg(test)]
    HITS.with(|h| h.set(h.get() + 1));
}
