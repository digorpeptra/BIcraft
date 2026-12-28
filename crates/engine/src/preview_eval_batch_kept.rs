//! What the store is asked instead of rows, in the plan by blocks (`docs/batch-evaluation.md`, "Pages and lists"): a
//! condition on one column of a table as a filter by its codes; whether a member has a row as the keys the facts
//! hold; the sums of a frame in one scan.
//!
//! Role: filter table row (fast-path)

use std::borrow::Cow;

use super::super::cols::{Args, called};
use super::pages::named;
use super::*;
use crate::preview::limit;

/// Members asked about, fewest, for the keys of the facts to be read rather than their rows counted.
const MEMBERS: usize = limit(1 << 8, 2);

/// Values, all columns together, that the sums of one shared scan look up at most: 8 bytes each, they stay in the
/// first-level cache beside the rows and the groups. Beyond, a scan for each column is faster.
const SHARED: usize = 1 << 12;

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
        // (what reads a part of the column is judged for its values, and the rows are looked up)
        let kind = match self.kept_by_a_part((home, own), c, x, f)? {
            Some(rows) => FKind::Rows(Arc::new(rows)),
            None => match self.by_code(home, own, x, f)? {
                Some((_, made)) if !made.fails() => {
                    let len = self.dict(c)?.len();
                    let holds: Option<Vec<bool>> = (0..len).map(|i| truth(&made.get(i)).ok()).collect();
                    let Some(allowed) = holds else { return Ok(None) };
                    FKind::Codes(Arc::new(allowed))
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

    /// The filter `test` of the column `c` with a value that all the rows of `f` share, judged once for each value of the
    /// column. `None`: the rows have values of their own, or one of the comparisons fails.
    pub(super) fn same_for_all(
        &mut self,
        c: ColId,
        test: &Kernel,
        value: &Column,
        f: &Rc<Frame>,
    ) -> Out<Option<Filter>> {
        if value.fails() || !(f.n == 1 || matches!(value.data, Data::Const(_))) {
            return Ok(None);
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
                let (inner, err) = self.calculated(c, f)?;
                Ok(self.blank_in(of, &inner)?.after(err))
            }
            X::Named(name, of) => Ok(self.blank_in(of, f)?.of_measure(name)),
            X::Agg(agg, c) => {
                if let Some(with) = self.with_rows(*agg, *c, f, MEMBERS)? {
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
            let (inner, err) = self.calculated(c, &f)?;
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
        let judged = |count: V| {
            let sides = if first {
                vec![count, V::Num(0.0)]
            } else {
                vec![V::Num(0.0), count]
            };
            called(test, sides).ok()
        };
        let (Some(none), Some(some)) = (judged(V::Blank), judged(V::Num(1.0))) else {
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

    /// The aggregations that `xs` read in the cells of the grouping `groups` under `base`: several sums in one scan,
    /// where the values they look up are few ([`SHARED`]). With no grouping, each scan is cheaper alone.
    pub(super) fn asked_together(&mut self, xs: &[X], base: &FCtx, groups: &[ColId]) -> Out<()> {
        let mut found = Vec::new();
        xs.iter().for_each(|x| aggregations(x, &mut found, 0));
        if groups.is_empty() || found.len() < 2 {
            return Ok(());
        }
        // (one read as the import kept it is asked alone: a scan of several would wait for its codes)
        found.retain(|(agg, c)| !(super::asread::by_values(*agg) && self.eng.adds_as_read(*c)));
        let summed = |agg: &Agg| matches!(agg, Agg::Sum | Agg::Avg);
        let mut cols: Vec<ColId> = found.iter().filter(|(a, _)| summed(a)).map(|(_, c)| *c).collect();
        cols.sort_unstable();
        cols.dedup();
        let mut looked = 0usize;
        for c in cols {
            let d = self.eng.col(c)?;
            // (a value that follows from its code is not looked up: its own scan is the fastest there is)
            looked = looked.saturating_add(match d.codes.affine() {
                Some(_) => SHARED.saturating_add(1),
                None => d.codes.col_packed().map_or(0, |p| p.lut().len()),
            });
        }
        if looked > SHARED {
            found.retain(|(a, _)| !summed(a));
        }
        self.eng.prefetch_sums(&found, base, groups)?;
        Ok(())
    }
}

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

/// The aggregations `x` reads in its own filter context.
fn aggregations(x: &X, out: &mut Vec<(Agg, ColId)>, depth: usize) {
    let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
        return;
    };
    match x {
        X::Agg(agg, c) if !out.contains(&(*agg, *c)) => out.push((*agg, *c)),
        X::Fun(_, xs) | X::Text(_, xs) | X::First(xs) => xs.iter().for_each(|x| aggregations(x, out, d)),
        X::Cmp(_, _, xs) | X::Both(_, xs) => xs.iter().for_each(|x| aggregations(x, out, d)),
        X::If(xs) => xs.iter().for_each(|x| aggregations(x, out, d)),
        X::Blank(x) | X::Fails(x) | X::Named(_, x) => aggregations(x, out, d),
        X::Caught(a, b) => {
            aggregations(a, out, d);
            aggregations(b, out, d);
        }
        X::Let(bs, x) => {
            for (_, b) in bs {
                if let Bound::X(b) = b {
                    aggregations(b, out, d);
                }
            }
            aggregations(x, out, d);
        }
        _ => {}
    }
}
