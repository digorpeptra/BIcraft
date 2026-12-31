//! Members of a period beside those of others, in the plan by blocks (`docs/dev/batch-evaluation.md`, "Members of a period"): how
//! many are in `EXCEPT` or `INTERSECT` of the members two filter contexts see, or pass conditions on what each one had before the
//! cell's days, on its first or last day. Each such table is a set made of others; the store tells the members of every cell from one distinct
//! count (`preview_eval_batch_members_store.rs`), and no list of the members of a cell is made.
//!
//! Role: count dax-expression value (fast-path)

use super::super::super::storage::batch_lists::members::{Number, Numbered, Seen};
use super::super::func::comparison;
use super::super::plan::SetOf;
use super::kept::{aggregated_in, beside_zero_judged, counted_beside_zero};
use super::*;
use bicraft_scan::membersets::Step;

/// How deep a table is followed.
const MAX_DEPTH: usize = 32;

/// Sets, and conditions on members, that one table is made of at most.
const MOST_SETS: usize = 8;

/// A table as sets of the values of one column.
#[derive(Default)]
struct Sets {
    col: Option<ColId>,
    seen: Vec<Seen>,
    within: Vec<Numbered>,
    steps: Vec<Step>,
    /// The first set is of the values that the row itself sees.
    of_row: bool,
    /// A first or a last value within a limit is asked as the rows beyond it.
    beyond: bool,
    /// One was.
    beyond_taken: bool,
}

impl Run<'_, '_, '_> {
    /// How many members of `t` each row of `f` sees, where `t` is made of sets of the values of a column of the facts. `None`:
    /// another table, a plain list, or conditions of another kind.
    pub(super) fn counted_in_sets(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        if f.single || f.n == 0 || matches!(t, T::Values(..) | T::Model(..)) {
            return Ok(None);
        }
        // (where the pairs of a cell and a day are too many, the number of each member is compared)
        for beyond in [true, false] {
            let mut s = Sets {
                of_row: listed_here(t, 0),
                beyond,
                ..Sets::default()
            };
            if !self.set_of(t, f, &mut s, 0)? || s.steps.len() < 2 {
                return Ok(None);
            }
            let again = s.beyond_taken;
            let made = self.counted_of(s, f)?;
            if made.is_some() || !again {
                return Ok(made);
            }
        }
        Ok(None)
    }

    fn counted_of(&mut self, s: Sets, f: &Rc<Frame>) -> Out<Option<Column>> {
        let Some(c) = s.col else { return Ok(None) };
        self.step(f.n, f.n.saturating_mul(8))?;
        let made = match self.eng.counted_sets(c, s.seen, s.within, &s.steps, f.n) {
            Ok(made) => made,
            Err(e) => {
                carried(e)?;
                return Ok(None);
            }
        };
        #[cfg(test)]
        if made.is_some() {
            IN_SETS.with(|n| n.set(n.get().saturating_add(1)));
        }
        Ok(made.map(|k| {
            built(f.n, |i| {
                Ok(match k.get(i) {
                    None | Some(0) => V::Blank,
                    Some(k) => V::Num(*k as f64),
                })
            })
        }))
    }

    /// Adds to `s` the steps that make `t` in each row of `f`; `false`: it is not made of sets.
    fn set_of(&mut self, t: &T, f: &Rc<Frame>, s: &mut Sets, depth: usize) -> Out<bool> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return Ok(false);
        };
        match t {
            T::Values(c, blank) => {
                let home = self.eng.col_table(*c)?;
                let more = *blank && self.eng.has_blank_row(home)? || self.eng.hides_blank(home);
                if more || s.col.is_some_and(|had| had != *c) {
                    return Ok(false);
                }
                s.col = Some(*c);
                self.seen_there(f, home, *c, s)
            }
            T::Distinct(t) => match t.as_ref() {
                T::Set(SetOf::Union, ts, _) => self.sets_together(Step::Either, ts, f, s, d),
                t => self.set_of(t, f, s, d),
            },
            T::Set(SetOf::Both, ts, _) => self.sets_together(Step::Both, ts, f, s, d),
            T::Set(SetOf::Without, ts, _) => self.sets_together(Step::Without, ts, f, s, d),
            T::Calc(calc, t) => {
                let (inner, err) = self.calculated_t(calc, t, f)?;
                match err {
                    Some(_) => Ok(false),
                    None => self.set_of(t, &inner, s, d),
                }
            }
            // (the same rows of the same filters see the same table)
            T::Slot(k) => {
                let Some((at, t)) = self.written.get(*k).cloned().flatten() else {
                    return Ok(false);
                };
                if !Rc::ptr_eq(&at.ctx, &f.ctx) || self.map(f, &at).is_err() {
                    return Ok(false);
                }
                self.set_of(&t, f, s, d)
            }
            T::Filter(src, own, tests) => {
                if !self.set_of(src, f, s, d)? {
                    return Ok(false);
                }
                for x in tests {
                    if !self.kept_of_set(x, *own, f, s, d)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn sets_together(&mut self, how: Step, ts: &[T], f: &Rc<Frame>, s: &mut Sets, depth: usize) -> Out<bool> {
        for (i, t) in ts.iter().enumerate() {
            if !self.set_of(t, f, s, depth)? {
                return Ok(false);
            }
            if i > 0 {
                s.steps.push(how);
            }
        }
        Ok(!ts.is_empty())
    }

    /// Adds the values of `c`, a column of `home`, that each row of `f` sees; `false`: its filters are of another kind.
    fn seen_there(&mut self, f: &Rc<Frame>, home: TabId, c: ColId, s: &mut Sets) -> Out<bool> {
        let listed = match f.ctx.when.is_empty() {
            true => None,
            false => match self.conditions_as_lists(home, f, usize::MAX)? {
                None => return Ok(false),
                made => made,
            },
        };
        let f = listed.as_ref().unwrap_or(f);
        let ctx = Rc::clone(&f.ctx);
        let plain = ctx.rowed.is_empty()
            && ctx.by.iter().all(|b| b.cols.is_none() && !b.on(c))
            && ctx.among.iter().all(|a| !a.cols.contains(&c));
        if !plain || s.seen.len() >= MOST_SETS {
            return Ok(false);
        }
        let mut lists = self.lists_reaching(f, home)?;
        if lists.len() > 1 {
            return Ok(false);
        }
        let (by, codes): (Vec<ColId>, Vec<Codes>) = self.reaching(f, home)?.into_iter().unzip();
        s.steps.push(Step::Set(s.seen.len()));
        s.seen.push(Seen {
            base: ctx.base.child(),
            by,
            codes,
            list: lists.pop(),
            blind: self.blind(f, home)?,
        });
        Ok(true)
    }

    /// Adds what the condition `x` on the members, the rows `own`, leaves of the set made last; `false`: a condition of another kind.
    fn kept_of_set(&mut self, x: &X, own: Rows, f: &Rc<Frame>, s: &mut Sets, depth: usize) -> Out<bool> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return Ok(false);
        };
        match x {
            X::Both(true, xs) => {
                for x in xs.iter() {
                    if !self.kept_of_set(x, own, f, s, d)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            X::Blank(x) => {
                if aggregated_in(x).is_none() || !self.with_a_value(x, own, f, s)? {
                    return Ok(false);
                }
                s.steps.push(Step::Without);
                Ok(true)
            }
            X::Cmp(op, test, sides) => {
                if let Some((x, first)) = counted_beside_zero(op, sides) {
                    let (Some(V::Bool(none)), Some(V::Bool(some))) = beside_zero_judged(test, first) else {
                        return Ok(false);
                    };
                    if none == some || !self.with_a_value(x, own, f, s)? {
                        return Ok(false);
                    }
                    s.steps.push(if some { Step::Both } else { Step::Without });
                    return Ok(true);
                }
                let Some(c) = s.col.filter(|_| s.within.len() < MOST_SETS) else {
                    return Ok(false);
                };
                // (those of the row itself: another set may have members that its filters hide)
                let seen = s.seen.len() == 1 && s.of_row;
                let Some((of_member, of_row, op)) = self.of_member_and_row(own, op, sides) else {
                    return Ok(false);
                };
                let each = self.of_each_member(of_member, own, c, f)?;
                // (a number of the member in the very cell is one for each pair: the store folds these)
                if let Some((.., at)) = &each
                    && s.seen.len() == 1
                    && self.sees_the_cell(at, c, f)?
                {
                    return Ok(false);
                }
                if let Some(each) = each.as_ref().filter(|_| s.beyond)
                    && let Some(how) = self.rows_beyond(each, (op, of_row), c, f, s)?
                {
                    s.steps.push(how);
                    s.beyond_taken = true;
                    return Ok(true);
                }
                let scanned = match each {
                    Some(each) => self.scanned(each, c)?,
                    None => None,
                };
                let of = match scanned {
                    Some(of) => of,
                    None => match self.numbers_by_member(c, (own, seen), of_member, f)? {
                        Some(numbers) => Number::Given(numbers),
                        None => return Ok(false),
                    },
                };
                let Some(limits) = self.limits_of_rows(c, op, of_row, f)? else {
                    return Ok(false);
                };
                let numbered = Numbered { of, limits };
                s.steps.push(Step::Within(s.within.len()));
                s.steps.push(Step::Both);
                s.within.push(numbered);
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// Adds the members that have a row whose value of `of` tells whether their first or last one (`agg`) is within `op` and the
    /// limit `of_row` of each row of `f`: the first is no earlier than a day where no row is before it, and it is before
    /// where some row is. What the set is to those made before; `None`: another aggregation or order, or
    /// members that may have no value.
    fn rows_beyond(
        &mut self,
        (agg, of, at): &(Agg, ColId, Rc<Frame>),
        (op, of_row): (&'static str, &X),
        c: ColId,
        f: &Rc<Frame>,
        s: &mut Sets,
    ) -> Out<Option<Step>> {
        let (op, how) = match (agg, op) {
            (Agg::Min, ">=") => ("<", Step::Without),
            (Agg::Min, ">") => ("<=", Step::Without),
            (Agg::Max, "<=") => (">", Step::Without),
            (Agg::Max, "<") => (">=", Step::Without),
            (Agg::Min, "<" | "<=") | (Agg::Max, ">" | ">=") => (op, Step::Both),
            _ => return Ok(None),
        };
        // (each member that the row sees has a value there, which a blank would not be)
        if s.seen.len() != 1 || !s.of_row || self.holds_blank(*of)? || !self.sees_no_less(at, c, f)? {
            return Ok(None);
        }
        let Some(col) = self.key_of_same_values(*of, at, c)? else {
            return Ok(None);
        };
        let value = self.scalar(of_row, f)?;
        let Some(test) = comparison(op, false, &self.known).filter(|_| !value.fails()) else {
            return Ok(None);
        };
        let mut ctx = at.ctx.child();
        ctx.when.push(When {
            col,
            op,
            at: Rc::clone(f),
            test,
            value,
        });
        let frame = Frame::new(at.n, Some((Rc::clone(at), None)), Rc::new(ctx));
        let home = self.eng.col_table(c)?;
        Ok(self.seen_there(&frame, home, c, s)?.then(|| {
            filters::took(filters::Taken::Beyond);
            how
        }))
    }

    /// The key that the column `of`, of the table of `c`, leads to in `at`, where each of its values is that of the key: the filters
    /// on days are on it, and one scan then tells both.
    fn key_of_same_values(&mut self, of: ColId, at: &Rc<Frame>, c: ColId) -> Out<Option<ColId>> {
        let home = self.eng.col_table(c)?;
        for (t, _) in self.eng.expanded(home) {
            let Some(key) = self.eng.unique_col(t)?.filter(|_| t != home) else {
                continue;
            };
            let Some(lut) = self.led(&at.ctx.base, home, key)?.filter(|l| l.reads() == of) else {
                continue;
            };
            let (own, keys) = (self.dict(of)?, self.dict(key)?);
            let mut to: Vec<u32> = (0..own.len()).map(row_number).collect();
            self.step(to.len(), to.len().saturating_mul(4))?;
            lut.make();
            lut.grouped(&mut to);
            // (the blank of the days that no row of the calendar has)
            let same = |(i, k): (usize, &u32)| match (&*own.get(row_number(i)), &*keys.get(*k)) {
                _ if i == 0 => true,
                (V::Num(x), V::Num(y)) | (V::Date(x), V::Date(y)) => x == y,
                _ => false,
            };
            return Ok(to.iter().enumerate().all(same).then_some(key));
        }
        Ok(None)
    }

    /// Whether every filter that the rows of `at` have on the table of `c` is one of those that the rows of `f` have.
    fn sees_no_less(&mut self, at: &Rc<Frame>, c: ColId, f: &Rc<Frame>) -> Out<bool> {
        let home = self.eng.col_table(c)?;
        if !f.ctx.by_value() || !at.ctx.by_value() {
            return Ok(false);
        }
        let around = self.reaching(f, home)?;
        let own = self.reaching(at, home)?;
        let had = |(c, k): &(ColId, Codes)| {
            around
                .iter()
                .any(|(o, of)| o == c && (Arc::ptr_eq(of, k) || of == k))
        };
        if !own.iter().all(had) {
            return Ok(false);
        }
        let mut all = Vec::with_capacity(f.ctx.base.filters.len());
        for x in &f.ctx.base.filters {
            all.push(self.eng.filter_fp(x)?);
        }
        for x in &at.ctx.base.filters {
            if !all.contains(&self.eng.filter_fp(x)?) {
                return Ok(false);
            }
        }
        Ok(true)
    }

    /// Adds the members for which `x`, an aggregation in the row `own` of each, has a value: those met by the rows that hold
    /// one, under the filters `x` has when the member's own is taken away.
    fn with_a_value(&mut self, x: &X, own: Rows, f: &Rc<Frame>, s: &mut Sets) -> Out<bool> {
        let Some(c) = s.col else { return Ok(false) };
        let Some((agg, of, at)) = self.of_each_member(x, own, c, f)? else {
            return Ok(false);
        };
        let known = matches!(
            agg,
            Agg::CountRows | Agg::Count | Agg::Sum | Agg::Avg | Agg::Min | Agg::Max
        );
        // (a sum that overflows is an error, not a value)
        if !known || !self.sure(agg, of)? {
            return Ok(false);
        }
        let home = self.eng.col_table(c)?;
        let mut ctx = at.ctx.child();
        if agg != Agg::CountRows {
            let d = self.eng.col(of)?;
            let held = (0..d.values.len()).map(|k| !d.values.is_blank(k)).collect();
            ctx.base.filters.push(Filter {
                table: home,
                cols: Arc::new(vec![of]),
                kind: FKind::Codes(Arc::new(held)),
            });
        }
        let frame = Frame::new(at.n, Some((Rc::clone(&at), None)), Rc::new(ctx));
        self.seen_there(&frame, home, c, s)
    }

    /// The aggregation of rows of the table of `c` that `x` is in the row `own` of each of its members, and the rows of `f` under the
    /// filters it has but the member's own. `None`: another expression, or filters that the member changes otherwise.
    pub(super) fn of_each_member(
        &mut self,
        x: &X,
        own: Rows,
        c: ColId,
        f: &Rc<Frame>,
    ) -> Out<Option<(Agg, ColId, Rc<Frame>)>> {
        let home = self.eng.col_table(c)?;
        // a row that stands for every member: what is read of it is refused below
        let codes = Arc::new(vec![0; f.n]);
        let column = Column::of(Data::Coded(self.dict(c)?, codes));
        let rel = Rel {
            n: f.n,
            cols: vec![column],
            model: None,
        };
        let was = self.rows.get(own).cloned().flatten();
        // (in a frame of its own: what is remembered of `f` is of its own rows)
        let probe = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::clone(&f.ctx));
        self.set_rows(own, &probe, rel);
        let made = self.followed(x, (own, c, home), &probe);
        if let Some(slot) = self.rows.get_mut(own) {
            *slot = was;
        }
        made
    }

    fn followed(
        &mut self,
        x: &X,
        (own, c, home): (Rows, ColId, TabId),
        f: &Rc<Frame>,
    ) -> Out<Option<(Agg, ColId, Rc<Frame>)>> {
        let (mut at, mut x, mut turned) = (Rc::clone(f), x, false);
        loop {
            match x {
                X::Named(_, of) => x = of,
                X::Calc(calc, of) => {
                    let again = turned && calc.rows.iter().any(|r| r.rows == own);
                    if again || !self.apart_from(calc, (own, c), turned, &at)? {
                        return Ok(None);
                    }
                    let (inner, err) = self.calculated_x(calc, of, &at)?;
                    if err.is_some() {
                        return Ok(None);
                    }
                    turned |= calc.rows.iter().any(|r| r.rows == own);
                    (at, x) = (inner, of);
                }
                X::Agg(agg, of) => {
                    let mut ctx = at.ctx.child();
                    let had = ctx.by.len();
                    ctx.by.retain(|b| b.col != c || b.cols.is_some());
                    let one = ctx.by.len().checked_add(1) == Some(had);
                    if !turned || !one || self.eng.col_table(*of)? != home {
                        return Ok(None);
                    }
                    let frame = Frame::new(at.n, Some((Rc::clone(&at), None)), Rc::new(ctx));
                    return Ok(Some((*agg, *of, frame)));
                }
                _ => return Ok(None),
            }
        }
    }

    /// Whether the rows of `at` see of the table of `c` what those of `f` do, no filter less nor more.
    fn sees_the_cell(&mut self, at: &Rc<Frame>, c: ColId, f: &Rc<Frame>) -> Out<bool> {
        let home = self.eng.col_table(c)?;
        let by_value = f.ctx.by_value() && at.ctx.by_value();
        if !by_value || self.reaching(f, home)?.len() != self.reaching(at, home)?.len() {
            return Ok(false);
        }
        let mut told = |fc: &FCtx| -> Out<Vec<u64>> {
            let mut all = Vec::with_capacity(fc.filters.len());
            for x in &fc.filters {
                all.push(self.eng.filter_fp(x)?);
            }
            all.sort_unstable();
            Ok(all)
        };
        Ok(told(&at.ctx.base)? == told(&f.ctx.base)?)
    }

    /// The number that `x` is in the row `own` of each member of `c`, as one scan tells it. `None`: another expression, or
    /// filters of another kind.
    pub(super) fn number_scanned(
        &mut self,
        x: &X,
        own: Rows,
        c: ColId,
        f: &Rc<Frame>,
    ) -> Out<Option<Number>> {
        match self.of_each_member(x, own, c, f)? {
            Some(each) => self.scanned(each, c),
            None => Ok(None),
        }
    }

    /// What [`Run::of_each_member`] finds as numbers that a scan holds.
    fn scanned(&mut self, (agg, of, at): (Agg, ColId, Rc<Frame>), c: ColId) -> Out<Option<Number>> {
        let ctx = Rc::clone(&at.ctx);
        let plain = ctx.by_value()
            && ctx
                .by
                .iter()
                .all(|b| b.cols.is_none() && b.none.is_none() && !b.on(c));
        let known = matches!(agg, Agg::Min | Agg::Max) || agg == Agg::Sum && self.adds_exactly(of)?;
        if !plain || !known {
            return Ok(None);
        }
        let home = self.eng.col_table(c)?;
        let (by, codes) = self.reaching(&at, home)?.into_iter().unzip();
        Ok(Some(Number::Read {
            agg,
            c: of,
            base: Box::new(ctx.base.child()),
            by,
            codes,
        }))
    }

    /// Whether the filters `calc` are the same for all the members `c`, whose rows are `own`: they read nothing of the member, nor
    /// tables that a filter on it, once it is one, reaches.
    fn apart_from(&mut self, calc: &Calc, (own, c): (Rows, ColId), turned: bool, f: &Rc<Frame>) -> Out<bool> {
        let args = Calc {
            same: calc.same.clone(),
            selected: calc.selected.clone(),
            ..Calc::default()
        };
        let needs = self.needs(|r, n| {
            r.needs_calc(&args, &HashSet::new(), n);
            let values = calc.set.iter().map(|(.., x, _)| x);
            for x in values.chain(calc.when.iter().map(|(.., x, _)| x)) {
                r.needs_x(x, &HashSet::new(), n);
            }
            for k in &calc.kept {
                r.needs_t(&k.table, &HashSet::new(), n);
            }
        });
        if needs.rows.iter().any(|(r, _)| *r == own) || needs.whole.contains(&own) || needs.shown {
            return Ok(false);
        }
        let Some(gone) = needs.context.as_ref().filter(|_| turned) else {
            return Ok(true);
        };
        if gone.contains(&c) {
            return Ok(true);
        }
        if needs.anywhere || needs.turns {
            return Ok(false);
        }
        let home = self.eng.col_table(c)?;
        for t in &needs.tabs {
            if *t == home || self.eng.reach(&f.ctx.base, *t)?.get(home) == Some(&true) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Whether the first set of `t` is of the values the row that asks sees, no filter changed before.
fn listed_here(t: &T, depth: usize) -> bool {
    match t {
        T::Values(..) => true,
        T::Filter(t, ..) | T::Distinct(t) if depth < MAX_DEPTH => listed_here(t, depth.saturating_add(1)),
        _ => false,
    }
}

#[cfg(test)]
thread_local! {
    /// Tables counted as sets so far on this thread.
    static IN_SETS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Tables counted as sets so far on this thread.
#[cfg(test)]
pub(in crate::preview::general::batch) fn in_sets() -> usize {
    IN_SETS.with(std::cell::Cell::get)
}
