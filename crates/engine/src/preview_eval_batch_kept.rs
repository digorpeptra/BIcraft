//! What the store is asked instead of rows, in the plan by blocks (`docs/dev/engine.md`, "First rows and pages"): a
//! condition on one column of a table as a filter by its codes; whether a member has a row as the keys the facts
//! hold; the sums of a frame in one scan.
//!
//! Role: filter table row (fast-path)

use bicraft_env::seams::Seam;
use std::borrow::Cow;

use super::super::cols::{Args, called};
use super::super::func::comparison;
use super::pages::named;
use super::*;
use crate::preview::general::limits::{self, Limits};
use crate::preview::general::pred::codes_compared;
use crate::preview::seam;

/// Values looked at in one task.
const TOGETHER: Seam = Seam::new("batch::kept::TOGETHER", 1 << 16);

/// Members asked about, fewest, for the keys of the facts to be read rather than their rows counted.
const MEMBERS: Seam = seam("batch::kept::MEMBERS", 1 << 8, 2);

/// Values, all columns together, that the sums of one shared scan look up at most: 8 bytes each, they stay in the
/// first-level cache beside the rows and the groups. Beyond, a scan for each column is faster.
const SHARED: Seam = Seam::new("batch::kept::SHARED", 1 << 12);

/// Groups by day of a scan that several periods are added up from, at most: as many as the store groups by each listed value.
const MANY_DAYS: Seam = Seam::new("batch::kept::MANY_DAYS", 1 << 16);

/// Periods beside a number from which, in a card or under a filter on the calendar, one scan by day costs less than theirs.
const CARD_PERIODS: Seam = Seam::new("batch::kept::CARD_PERIODS", 2);

/// Rows for each of these groups, at least.
const FEWER_THAN_ROWS: Seam = seam("batch::kept::FEWER_THAN_ROWS", 16, 1);

#[cfg(test)]
thread_local! {
    /// Conditions on dates or decimal numbers compared where these are stored.
    pub(in super::super) static COMPARED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The order `op` between a value of the rows `own` and what it is compared with, that value on the left. `None`: neither side is one.
fn beside<'x>(op: &'static str, sides: &'x [X; 2], own: Rows) -> Option<(&'static str, &'x X)> {
    match sides {
        [X::Row(r, _), other] if *r == own => Some((op, other)),
        [other, X::Row(r, _)] if *r == own => match op {
            "<" => Some((">", other)),
            "<=" => Some((">=", other)),
            ">" => Some(("<", other)),
            ">=" => Some(("<=", other)),
            _ => None,
        },
        _ => None,
    }
}

impl Run<'_, '_, '_> {
    /// `f` under the first of `tests`, conditions on the rows `own` of the table `src`, that read one of its columns
    /// and nothing else: filters of the store, judged once for each value; and how many they are. The rest may fail
    /// only in a row that these keep.
    pub(super) fn kept_by_codes(
        &mut self,
        src: &T,
        own: Rows,
        tests: &[X],
        f: &Rc<Frame>,
    ) -> Out<(Rc<Frame>, usize)> {
        let T::Model(home, false) = src else {
            return Ok((Rc::clone(f), 0));
        };
        let mut base: Option<FCtx> = None;
        let mut taken = 0usize;
        for x in tests {
            let Some(filter) = self.kept_by_values((*home, own), x, f)? else {
                break;
            };
            base.get_or_insert_with(|| f.ctx.base.child())
                .filters
                .push(filter);
            taken = taken.saturating_add(1);
        }
        let Some(base) = base else {
            return Ok((Rc::clone(f), 0));
        };
        let ctx = Ctx {
            base,
            ..f.ctx.child()
        };
        Ok((Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx)), taken))
    }

    /// The filter that the condition `x`, on the rows `own` of `home`, is where it reads one column of them and nothing else:
    /// judged once for each value, or for each value of the part of them it reads. `None`: it reads something else, or one of
    /// the values is an error or no truth.
    pub(super) fn kept_by_values(
        &mut self,
        (home, own): (TabId, Rows),
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Filter>> {
        let Some((_, c)) = self.reads_one(home, own, x) else {
            return Ok(None);
        };
        if let Some(limits) = self.limits_told((home, own), c, x, f)? {
            return Ok(Some(limits));
        }
        if let Some(kept) = self.values_compared(own, c, x, f)? {
            return Ok(Some(Filter {
                table: home,
                cols: Arc::new(vec![c]),
                kind: FKind::Codes(Arc::new(kept)),
            }));
        }
        // (what reads a part of the column is judged for its values, and the rows are looked up)
        let kind = match self.kept_by_a_part((home, own), c, x, f)? {
            Some(rows) => FKind::Rows(Arc::new(rows)),
            None => match self.by_code(home, own, x, f)? {
                Some((_, made)) if !made.fails() => {
                    let len = self.dict(c)?.len();
                    let holds = match &made.data {
                        Data::Flags(all) if all.len() == len => Some(Arc::clone(all)),
                        _ => {
                            let all: Option<Vec<bool>> = (0..len).map(|i| truth(&made.get(i)).ok()).collect();
                            all.map(Arc::new)
                        }
                    };
                    let Some(allowed) = holds else { return Ok(None) };
                    FKind::Codes(allowed)
                }
                _ => return Ok(None),
            },
        };
        Ok(Some(Filter {
            table: home,
            cols: Arc::new(vec![c]),
            kind,
        }))
    }

    /// The filter that the condition `x`, on the rows `own` of `home`, is where it compares the column `c` of them, one of many
    /// numbers, with a value that is the same for every row of `f`, or is several such conditions together: told by the least
    /// and the greatest number it keeps. `None`: it is told otherwise.
    pub(super) fn limits_told(
        &mut self,
        (home, own): (TabId, Rows),
        c: ColId,
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Filter>> {
        let mut parts = vec![x];
        let mut found: Option<Limits> = None;
        while let Some(x) = parts.pop() {
            if let X::Both(true, xs) = x {
                parts.extend(xs.iter());
                continue;
            }
            let X::Cmp(op, _, sides) = x else {
                return Ok(None);
            };
            let Some((op, other)) = beside(op, sides, own) else {
                return Ok(None);
            };
            let needs = self.needs(|r, n| r.needs_x(other, &HashSet::new(), n));
            let of_rows = needs.rows.iter().any(|(r, _)| *r == own) || needs.whole.contains(&own);
            if of_rows || !matches!(op, "<" | "<=" | ">" | ">=") || !self.many_numbers(c)? {
                return Ok(None);
            }
            let value = self.scalar(other, f)?;
            let Some(one) = self.limits_of(c, op, &value, f)? else {
                return Ok(None);
            };
            found = match found {
                None => Some(one),
                Some(l) => l.and(&one),
            };
        }
        Ok(found.map(|l| Filter {
            table: home,
            cols: Arc::new(vec![c]),
            kind: FKind::Limits(Arc::new(l)),
        }))
    }

    /// Whether each value of the column `c`, one of many dates or decimal numbers, is as `x` asks, where that compares it with values that
    /// are the same for every row of `f`: by code, read where they are stored. `None`: it is told otherwise.
    pub(super) fn values_compared(
        &mut self,
        own: Rows,
        c: ColId,
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Vec<bool>>> {
        let mut parts = vec![x];
        let mut tests: Vec<(&str, V)> = Vec::new();
        while let Some(x) = parts.pop() {
            if let X::Both(true, xs) = x {
                parts.extend(xs.iter());
                continue;
            }
            let X::Cmp(op, _, sides) = x else {
                return Ok(None);
            };
            let Some((op, other)) = beside(op, sides, own) else {
                return Ok(None);
            };
            let needs = self.needs(|r, n| r.needs_x(other, &HashSet::new(), n));
            let of_rows = needs.rows.iter().any(|(r, _)| *r == own) || needs.whole.contains(&own);
            if of_rows || !matches!(op, "<" | "<=" | ">" | ">=") || !self.many_reals(c)? {
                return Ok(None);
            }
            let value = self.scalar(other, f)?;
            if value.fails() || !(f.n == 1 || matches!(value.data, Data::Const(_))) {
                return Ok(None);
            }
            tests.push((op, value.get(0).into_owned()));
        }
        self.reals_compared(c, &tests)
    }

    /// Whether `c` has so many dates, or decimal numbers, that they are compared where they are stored.
    fn many_reals(&mut self, c: ColId) -> Out<bool> {
        let d = self.eng.col_values(c)?;
        let (_, amounts, wholes) = d.kinds();
        let dates = self.eng.col_type(c) == Some(bicraft_model::DataType::DateTime);
        Ok(!amounts && !wholes && d.values.len() >= limits::from() && (d.only_numbers() || dates))
    }

    /// The values of `c` that pass `tests`, by code.
    fn reals_compared(&mut self, c: ColId, tests: &[(&str, V)]) -> Out<Option<Vec<bool>>> {
        let d = self.eng.col_values(c)?;
        self.step(d.values.len(), d.values.len())?;
        let made = codes_compared(&d, tests, self.known.lang);
        #[cfg(test)]
        COMPARED.with(|n| n.set(n.get().saturating_add(usize::from(made.is_some()))));
        Ok(made)
    }

    /// Whether `c` has so many numbers that a limit on them is told by its ends, not by each: they are then held one a row
    /// ([`Engine::numbers_in_rows`]), unless its own ids follow them.
    fn many_numbers(&mut self, c: ColId) -> Out<bool> {
        let d = self.eng.col_values(c)?;
        let (_, amounts, wholes) = d.kinds();
        if !(amounts || wholes) || d.values.len() < limits::from() {
            return Ok(false);
        }
        let rows = self.eng.rows(self.eng.col_table(c)?)?;
        Ok(d.codes.affine().is_some() || self.eng.numbers_in_rows(&d, rows, 1))
    }

    /// The numbers of the column `c`, of many ([`Run::many_numbers`]), that `op` holds of beside `value`, one for all the rows of
    /// `f`. `None`: it is not one, or no number.
    fn limits_of(&mut self, c: ColId, op: &str, value: &Column, f: &Rc<Frame>) -> Out<Option<Limits>> {
        if value.fails() || !(f.n == 1 || matches!(value.data, Data::Const(_))) {
            return Ok(None);
        }
        let with = value.get(0);
        if !matches!(&*with, V::Num(x) if x.is_finite()) && !matches!(&*with, V::Cur(_) | V::Whole(_)) {
            return Ok(None);
        }
        let Some(test) = comparison(op, false, &self.known) else {
            return Ok(None);
        };
        let d = self.eng.col_values(c)?;
        let keeps = |v: &V| match test(&Args::of(&[Ok(Cow::Borrowed(v)), Ok(Cow::Borrowed(&*with))])) {
            Ok(V::Bool(b)) => Some(b),
            _ => None,
        };
        Ok(Limits::new(&d, op, keeps))
    }

    /// Whether `filter`, on one column, lets in every value that its rows have.
    pub(super) fn keeps_all(&mut self, filter: &Filter) -> Out<bool> {
        if let FKind::Limits(l) = &filter.kind {
            return Ok(l.keep_all());
        }
        let (FKind::Codes(allowed), [c]) = (&filter.kind, filter.cols.as_slice()) else {
            return Ok(false);
        };
        let Some((blank, others)) = allowed.split_first() else {
            return Ok(false);
        };
        if !blank && self.eng.col_values(*c)?.codes.known_blank() != Some(false) {
            return Ok(false);
        }
        let each = |i: usize| {
            let part = others.chunks(TOGETHER.get()).nth(i).unwrap_or(&[]);
            part.iter().all(|x| *x)
        };
        // (a few of them say no at once where some are left out)
        let parts = others.len().div_ceil(TOGETHER.get());
        Ok((0..parts.min(1)).all(each) && pool::map(parts, each).is_some_and(|all| all.iter().all(|x| *x)))
    }

    /// The filter `test` of the column `c` with a value that all the rows of `f` share, judged once for each value of the
    /// column. `None`: the rows have values of their own, or one of the comparisons fails.
    pub(super) fn same_for_all(
        &mut self,
        c: ColId,
        (op, test): (&str, &Kernel),
        value: &Column,
        f: &Rc<Frame>,
    ) -> Out<Option<Filter>> {
        if value.fails() || !(f.n == 1 || matches!(value.data, Data::Const(_))) {
            return Ok(None);
        }
        if matches!(op, "<" | "<=" | ">" | ">=")
            && self.many_numbers(c)?
            && let Some(limits) = self.limits_of(c, op, value, f)?
        {
            // (the rows without a match have a blank that may be none of the column's values)
            let limits = match self.holds_blank(c)? {
                true => limits,
                false => limits.without_blank(),
            };
            return Ok(Some(Filter {
                table: self.eng.col_table(c)?,
                cols: Arc::new(vec![c]),
                kind: FKind::Limits(Arc::new(limits)),
            }));
        }
        if matches!(op, "<" | "<=" | ">" | ">=")
            && self.many_reals(c)?
            && let Some(mut kept) = self.reals_compared(c, &[(op, value.get(0).into_owned())])?
        {
            if !self.holds_blank(c)?
                && let Some(blank) = kept.first_mut()
            {
                *blank = false;
            }
            return Ok(Some(Filter {
                table: self.eng.col_table(c)?,
                cols: Arc::new(vec![c]),
                kind: FKind::Codes(Arc::new(kept)),
            }));
        }
        let d = self.dict(c)?;
        self.step(d.len(), d.len())?;
        let with = value.get(0);
        let holds = |k: usize| match test(&Args::of(&[Ok(d.get(row_number(k))), Ok(Cow::Borrowed(&*with))])) {
            Ok(V::Bool(b)) => u8::from(b),
            _ => 2,
        };
        if let Dict::Model(_, data, _) = &d {
            data.values.ready();
        }
        let mut judged = pool::table(d.len(), holds);
        if judged.contains(&2) {
            return Ok(None);
        }
        // (the rows without a match have a blank that may be none of the column's values)
        if !self.holds_blank(c)?
            && let Some(blank) = judged.first_mut()
        {
            *blank = 0;
        }
        Ok(Some(Filter {
            table: self.eng.col_table(c)?,
            cols: Arc::new(vec![c]),
            kind: FKind::Codes(Arc::new(judged.into_iter().map(|b| b == 1).collect())),
        }))
    }

    /// Whether `tests`, on the rows `own` of a table, are the same for every row of `f`.
    pub(super) fn alike(&mut self, own: Rows, tests: &[X], f: &Rc<Frame>) -> bool {
        let needs = self.outer(own, |r, n| {
            tests.iter().for_each(|x| r.needs_x(x, &HashSet::new(), n));
        });
        let apart = |gone: &HashSet<ColId>| f.ctx.by.iter().any(|b| !b.within(gone));
        needs.rows.is_empty()
            && needs.whole.is_empty()
            && needs.slots.is_empty()
            && !needs.shown
            && (!needs.filtered || f.ctx.alike())
            && (needs.context.is_none() || f.ctx.among.is_empty() && f.ctx.rowed.is_empty())
            && !needs.context.as_ref().is_some_and(apart)
    }

    /// The rows of the table `src` that `tests` keep, for each row of `f`, where the conditions do not tell the rows of
    /// `f` apart: judged once a row, then given to those that see it. `None`: another table, or conditions that do.
    pub(super) fn kept_before_cells(
        &mut self,
        src: &T,
        own: Rows,
        tests: &[X],
        f: &Rc<Frame>,
    ) -> Out<Option<Tables>> {
        let T::Model(home, false) = src else {
            return Ok(None);
        };
        if f.n <= 1 || tests.is_empty() || !f.ctx.by_value() || self.blind(f, *home)?.is_some() {
            return Ok(None);
        }
        let by = self.reaching(f, *home)?;
        if by.is_empty() || !self.alike(own, tests, f) {
            return Ok(None);
        }
        let ctx = f.ctx.common();
        let one = Frame::new(1, Some((Rc::clone(f), Some(Arc::new(vec![0])))), Rc::new(ctx));
        let all = self.filtered(src, own, tests, &one)?;
        // (an error of a row is that of the cells that see it)
        let Some((_, rows)) = all.rel.model.clone().filter(|_| all.err.is_none()) else {
            return Ok(None);
        };
        let (mut left, mut right) = (Vec::new(), Vec::new());
        for (col, codes) in by {
            let Some(lut) = self.led(&f.ctx.base, *home, col)? else {
                return Ok(None);
            };
            left.push(self.led_at(&lut, col, &rows)?);
            right.push(codes);
        }
        let (a, b) = self.joined((all.rel.n, left), (f.n, right))?;
        let a = Some(Arc::new(a));
        let rel = self.rel_at(&all.rel, &a)?;
        Ok(Some(Tables {
            rel,
            cell: Some(Arc::new(b)),
            count: f.n,
            of: None,
            err: None,
            order: all.order.at(&a),
        }))
    }

    /// The one column of `home` that `x` reads in the rows `own`, and its place among them. `None`: it reads something
    /// else.
    pub(super) fn reads_one(&mut self, home: TabId, own: Rows, x: &X) -> Option<(usize, ColId)> {
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        let only = needs.whole.is_empty() && needs.slots.is_empty() && needs.context.is_none();
        let mut rows = needs.rows.iter();
        let (Some((r, i)), None, true) = (rows.next(), rows.next(), only) else {
            return None;
        };
        let cols = self.eng.value_cols(home);
        cols.get(*i).copied().filter(|_| *r == own).map(|c| (*i, c))
    }

    /// The column of `home` that `x` reads in the rows `own`, and what `x` gives of each of its codes. `None`: it reads
    /// something else.
    pub(super) fn by_code(
        &mut self,
        home: TabId,
        own: Rows,
        x: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<(ColId, Column)>> {
        let Some((i, c)) = self.reads_one(home, own, x) else {
            return Ok(None);
        };
        let cols = self.eng.value_cols(home);
        let d = self.dict(c)?;
        let len = d.len();
        self.step(len, len.saturating_mul(8))?;
        let mut held = vec![Column::constant(V::Blank); cols.len()];
        if let Some(slot) = held.get_mut(i) {
            *slot = Column::of(Data::Coded(d, Arc::new(pool::table(len, row_number))));
        }
        let up = Some((Rc::clone(f), Some(Arc::new(vec![0; len]))));
        let values = Frame::new(len, up, Rc::clone(&f.ctx));
        let rel = Rel {
            n: len,
            cols: held,
            model: None,
        };
        self.set_rows(own, &values, rel);
        let made = self.scalar(x, &values)?;
        Ok(Some((c, made)))
    }

    /// Whether `x` is blank in each row of `f`, where it is an aggregation under filters and nothing around it.
    pub(super) fn blank_of(&mut self, x: &X, f: &Rc<Frame>) -> Out<Option<Column>> {
        match aggregated_in(x) {
            None => Ok(None),
            Some(_) => self.blank_in(x, f).map(Some),
        }
    }

    /// [`Run::blank_of`] of what [`aggregated_in`] finds.
    fn blank_in(&mut self, x: &X, f: &Rc<Frame>) -> Out<Column> {
        match x {
            X::Calc(c, of) => {
                let (inner, err) = self.calculated_x(c, of, f)?;
                Ok(self.blank_in(of, &inner)?.after(err))
            }
            X::Named(name, of) => {
                let made = self.in_named(name, |run| run.blank_in(of, f))?;
                Ok(made.of_measure(name))
            }
            X::Agg(agg, c) => {
                if let Some(with) = self.with_rows(*agg, *c, f, MEMBERS.get())? {
                    return Ok(Column::of(Data::Flags(Arc::new(pool::table(f.n, |i| {
                        with.get(i) != Some(&true)
                    })))));
                }
                let v = self.aggregate(*agg, *c, f)?;
                Ok(built(f.n, |i| v.read(i).map(|v| V::Bool(v.is_blank()))))
            }
            _ => refuse("an expression the plan does not run"),
        }
    }

    /// Whether the table `t` has no row in each row of `f`, a table of the model under filters.
    pub(super) fn empty_of(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        let mut of = t;
        while let T::Calc(_, t) = of {
            of = t;
        }
        let T::Model(home, false) = of else {
            return Ok(None);
        };
        let Some(c) = self.eng.counted_col(*home) else {
            return Ok(None);
        };
        let (mut t, mut f, mut failing) = (t, Rc::clone(f), None);
        while let T::Calc(c, of) = t {
            let (inner, err) = self.calculated_t(c, of, &f)?;
            failing = either(failing, err);
            (f, t) = (inner, of);
        }
        let made = self.blank_in(&X::Agg(Agg::CountRows, c), &f)?;
        Ok(Some(made.after(failing)))
    }

    /// `test` of a count and zero: what it is for no row, and for some.
    pub(super) fn beside_zero(
        &mut self,
        (op, test): (&str, &Kernel),
        xs: &[X; 2],
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let (x, first) = match counted_beside_zero(op, xs) {
            Some(found) => found,
            None => return Ok(None),
        };
        let (Some(none), Some(some)) = beside_zero_judged(test, first) else {
            return Ok(None);
        };
        let Some(blank) = self.blank_of(x, f)? else {
            return Ok(None);
        };
        Ok(Some(built(f.n, |i| {
            Ok(match &*blank.read(i)? {
                V::Bool(true) => none.clone(),
                _ => some.clone(),
            })
        })))
    }

    /// Whether some row of its table gives `agg(c)` a value in each row of `f`, members of one column: from the keys
    /// that the rows hold. `None`: rows seen otherwise, or fewer rows of `f` than `least`.
    pub(super) fn with_rows(
        &mut self,
        agg: Agg,
        c: ColId,
        f: &Rc<Frame>,
        least: usize,
    ) -> Out<Option<Vec<bool>>> {
        let known = matches!(
            agg,
            Agg::CountRows | Agg::Count | Agg::Sum | Agg::Avg | Agg::Min | Agg::Max
        );
        if !known || f.n < least || !f.ctx.by_value() || !self.sure(agg, c)? {
            return Ok(None);
        }
        let t = self.eng.col_table(c)?;
        let by = self.reaching(f, t)?;
        let [(member, codes)] = by.as_slice() else {
            return Ok(None);
        };
        let lut = self.eng.group_lut(&f.ctx.base, t, *member)?;
        let Some(lut) = lut.filter(|l| !l.numbers_rows()) else {
            return Ok(None);
        };
        let mut base = f.ctx.base.child();
        if agg != Agg::CountRows {
            // (its numbers are added up sooner than its codes are made)
            if self.eng.adds_as_read(c) {
                return Ok(None);
            }
            let d = self.eng.col(c)?;
            let held = (0..d.values.len()).map(|k| !d.values.is_blank(k)).collect();
            base.filters.push(Filter {
                table: t,
                cols: Arc::new(vec![c]),
                kind: FKind::Codes(Arc::new(held)),
            });
        }
        let mut met = self.eng.values_codes(&base, lut.reads(), false)?;
        lut.grouped(&mut met);
        let mut with = vec![false; self.dict(*member)?.len()];
        self.step(f.n.saturating_add(met.len()), f.n)?;
        for k in met {
            if let Some(w) = with.get_mut(k as usize) {
                *w = true;
            }
        }
        let blind = self.blind(f, t)?;
        Ok(Some(pool::table(f.n, |i| {
            let sees = blind.as_ref().is_none_or(|b| b.get(i) != Some(&true));
            sees && codes.get(i).and_then(|k| with.get(*k as usize)) == Some(&true)
        })))
    }

    /// Values shown side by side in one row, each under filters of its own: an aggregation that several of them read over
    /// other days is read by day once, and each is added up from these groups.
    pub(super) fn days_of_row(&mut self, xs: &[X], base: &FCtx) -> Out<()> {
        let mut moved = Vec::new();
        for x in xs {
            self.over_days(x, None, &mut moved, 0);
        }
        for (agg, c, day, periods) in moved {
            if periods < CARD_PERIODS.get() {
                continue;
            }
            let (t, calendar) = (self.eng.col_table(c)?, self.eng.col_table(day)?);
            let mut free = base.child();
            free.filters.retain(|f| f.table != calendar);
            let days = self.eng.col(day)?.values.len().max(1);
            if days <= MANY_DAYS.get() && days.saturating_mul(FEWER_THAN_ROWS.get()) <= self.eng.rows(t)? {
                self.eng.grouped_plan((agg, c), &free, &[day], false)?;
            }
        }
        Ok(())
    }

    /// Adds to `moved` the aggregations that `x` reads under filters on the columns of one calendar alone, told by its key.
    fn over_days(&mut self, x: &X, days: Option<ColId>, moved: &mut Vec<Moved>, depth: usize) {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return;
        };
        match x {
            X::Agg(agg, c) => {
                let Some(day) = days else { return };
                match moved.iter_mut().find(|m| (m.0, m.1, m.2) == (*agg, *c, day)) {
                    Some(m) => m.3 = m.3.saturating_add(1),
                    None => moved.push((*agg, *c, day, 1)),
                }
            }
            X::Named(_, x) | X::Blank(x) | X::Fails(x) => self.over_days(x, days, moved, d),
            X::Fun(_, xs) => xs.iter().for_each(|x| self.over_days(x, days, moved, d)),
            X::Calc(c, x) => {
                let mut on: Vec<ColId> = c.set.iter().map(|s| s.0).collect();
                on.extend(c.when.iter().map(|w| w.0));
                let mut known = c.selected.is_empty();
                for k in &c.kept {
                    match &k.table {
                        T::Dates(of) => on.push(of.col),
                        _ => known = false,
                    }
                }
                known &= c
                    .same
                    .iter()
                    .all(|e| self.compared_columns(&e.written, &mut on, 0));
                let mut key = days;
                for c in on {
                    let own = (self.eng.col_table(c).ok())
                        .and_then(|t| self.eng.unique_col(t).ok().flatten())
                        .filter(|k| self.eng.is_date_key(*k));
                    known &= own.is_some() && (key.is_none() || key == own);
                    key = own;
                }
                if known {
                    self.over_days(x, key, moved, d);
                }
            }
            _ => {}
        }
    }

    /// Adds to `out` the columns that the condition `e` compares; `false`: it is something else than comparisons.
    fn compared_columns(&mut self, e: &Expr, out: &mut Vec<ColId>, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return false;
        };
        match e {
            Expr::Number { .. } | Expr::Str { .. } | Expr::Date { .. } | Expr::Bool { .. } => true,
            Expr::Column {
                table: Some(t), name, ..
            } => match self.eng.col_id(t, name) {
                Some(c) => {
                    out.push(c);
                    true
                }
                None => false,
            },
            Expr::Unary { operand, .. } => self.compared_columns(operand, out, d),
            Expr::Binary { lhs, rhs, .. } => {
                self.compared_columns(lhs, out, d) && self.compared_columns(rhs, out, d)
            }
            Expr::Chain { operands, .. } => operands.iter().all(|x| self.compared_columns(x, out, d)),
            _ => false,
        }
    }

    /// The aggregations that `xs` read in the cells of the grouping `groups` under `base`: several sums in one scan,
    /// where the values they look up are few ([`SHARED`]). With no grouping, each scan is cheaper alone.
    pub(super) fn asked_together(&mut self, xs: &[&X], base: &FCtx, groups: &[ColId]) -> Out<()> {
        let mut found = Vec::new();
        xs.iter()
            .for_each(|x| aggregations(x, &mut found, !self.eng.all_imported(), 0));
        if groups.is_empty() || found.len() < 2 {
            return Ok(());
        }
        // (a sum of a column without a blank counts the rows it adds)
        if let Some((_, rows)) = found.iter().copied().find(|(agg, _)| *agg == Agg::CountRows) {
            let t = self.eng.col_table(rows)?;
            for (agg, c) in found.clone() {
                let sums = matches!(agg, Agg::Sum | Agg::Avg) && self.eng.col_table(c)? == t;
                if sums && !self.eng.adds_as_read(c) && self.eng.col(c)?.codes.known_blank() == Some(false) {
                    self.eng.grouped_plan((agg, c), base, groups, false)?;
                    break;
                }
            }
        }
        self.sums_together(found, base, groups)
    }

    /// The aggregations `found` in the cells of `groups` under `base`: several sums in one scan, where the values they look up are
    /// few ([`SHARED`]).
    pub(super) fn sums_together(
        &mut self,
        mut found: Vec<(Agg, ColId)>,
        base: &FCtx,
        groups: &[ColId],
    ) -> Out<()> {
        // (one read as the import kept it is asked alone: a scan of several would wait for its codes)
        found.retain(|(agg, c)| {
            !(super::asread::by_values(*agg) && self.eng.adds_as_read(*c) || self.eng.ends_by_value(*agg, *c))
        });
        let summed = |agg: &Agg| matches!(agg, Agg::Sum | Agg::Avg);
        let mut cols: Vec<ColId> = found.iter().filter(|(a, _)| summed(a)).map(|(_, c)| *c).collect();
        cols.sort_unstable();
        cols.dedup();
        let mut looked = 0usize;
        for c in cols {
            let d = self.eng.col(c)?;
            // (a value that follows from its code is not looked up: its own scan is the fastest there is)
            looked = looked.saturating_add(match d.codes.affine() {
                Some(_) => SHARED.get().saturating_add(1),
                None => d.codes.col_packed().map_or(0, |p| p.places()),
            });
        }
        if looked > SHARED.get() {
            found.retain(|(a, _)| !summed(a));
        }
        self.eng.prefetch_sums(&found, base, groups)?;
        Ok(())
    }
}

/// What `test` gives of a count and zero, the count being `first` or not: where no row is counted, and where some are.
pub(super) fn beside_zero_judged(test: &Kernel, first: bool) -> (Option<V>, Option<V>) {
    let judged = |count: V| {
        let sides = if first {
            vec![count, V::Num(0.0)]
        } else {
            vec![V::Num(0.0), count]
        };
        called(test, sides).ok()
    };
    (judged(V::Blank), judged(V::Num(1.0)))
}

/// An aggregation read over other days than those shown: with the column of these, and how many times.
type Moved = (Agg, ColId, ColId, usize);

/// The aggregation that `x` is, under filters or not.
pub(in super::super) fn aggregated_in(x: &X) -> Option<Agg> {
    let mut x = named(x);
    while let X::Calc(_, of) = x {
        x = named(of);
    }
    match x {
        X::Agg(agg, _) => Some(*agg),
        _ => None,
    }
}

/// The count that one of `xs` is, compared by `op` with zero, and whether it is the first.
pub(in super::super) fn counted_beside_zero<'x>(op: &str, xs: &'x [X; 2]) -> Option<(&'x X, bool)> {
    if !compares(op) {
        return None;
    }
    let zero = |x: &X| matches!(x, X::Const(V::Num(z)) if *z == 0.0);
    let counts = |x: &X| matches!(aggregated_in(x), Some(Agg::CountRows | Agg::Count));
    match xs {
        [a, b] if counts(a) && zero(b) => Some((a, true)),
        [a, b] if zero(a) && counts(b) => Some((b, false)),
        _ => None,
    }
}

/// The parts of `x` that are computed after its first tells whether they are needed, with that one; `sure`: that one alone, since a
/// DirectQuery source would be asked for the others.
pub(super) fn parts_of(x: &X, sure: bool) -> &[X] {
    let all = match x {
        X::If(xs) => xs.as_slice(),
        X::Both(_, xs) => xs.as_slice(),
        X::First(xs) => xs.as_slice(),
        _ => &[],
    };
    match all.split_first() {
        Some((first, _)) if sure => std::slice::from_ref(first),
        _ => all,
    }
}

/// The aggregations `x` reads in its own filter context. `sure`: not those that no cell may need ([`parts_of`]).
fn aggregations(x: &X, out: &mut Vec<(Agg, ColId)>, sure: bool, depth: usize) {
    let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
        return;
    };
    match x {
        X::Agg(agg, c) if !out.contains(&(*agg, *c)) => out.push((*agg, *c)),
        X::First(_) | X::Both(..) | X::If(_) => {
            parts_of(x, sure)
                .iter()
                .for_each(|x| aggregations(x, out, sure, d));
        }
        X::Fun(_, xs) | X::Text(_, xs) => xs.iter().for_each(|x| aggregations(x, out, sure, d)),
        X::Cmp(_, _, xs) => xs.iter().for_each(|x| aggregations(x, out, sure, d)),
        X::Blank(x) | X::Fails(x) | X::Named(_, x) => aggregations(x, out, sure, d),
        X::Caught(a, b) => {
            aggregations(a, out, sure, d);
            aggregations(b, out, sure, d);
        }
        X::Let(bs, x) => {
            for (_, b) in bs {
                if let Bound::X(b) = b {
                    aggregations(b, out, sure, d);
                }
            }
            aggregations(x, out, sure, d);
        }
        _ => {}
    }
}
