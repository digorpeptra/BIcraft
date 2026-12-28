//! Rows of a table kept by conditions, in the plan by blocks (`docs/batch-evaluation.md`, "Rows as filters"):
//! what reads these rows and nothing else is computed under filters that say the same, and no row is listed. A
//! condition that does not depend on the cell is judged once; one that compares a column with a value of the cell stays such a comparison.
//!
//! Role: evaluate dax-expression filter (fast-path)

use super::super::func::comparison;
use super::super::plan::{Keeps, Kept};
use super::*;

/// How deep a table or an expression is followed.
const MAX_DEPTH: usize = 64;

/// Rows of a table for each row of a frame, from which the frame's rows are compared with the table's by their
/// limits rather than sorted among them.
const FEW_ROWS: usize = 16;

/// How a filter that depends on the cell is asked without pairs of rows and cells.
#[derive(Clone, Copy)]
pub(super) enum Taken {
    Conditions,
    Places,
    Pass,
    Running,
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<[usize; 4]> = const { std::cell::Cell::new([0; 4]) };
}

/// Notes the way taken, for the tests.
pub(super) fn took(_way: Taken) {
    #[cfg(test)]
    HITS.with(|h| {
        let mut all = h.get();
        if let Some(n) = all.get_mut(_way as usize) {
            *n = n.saturating_add(1);
        }
        h.set(all);
    });
}

/// How many times each way was taken on this thread, in the order of [`Taken`].
#[cfg(test)]
pub(in super::super) fn way_hits() -> [usize; 4] {
    HITS.with(std::cell::Cell::get)
}

/// The conditions on rows that `x` is made of: those of an `&&` one by one.
fn each_of<'x>(x: &'x X, out: &mut Vec<&'x X>, depth: usize) {
    match (x, depth < MAX_DEPTH) {
        (X::Both(true, xs), true) => xs.iter().for_each(|x| each_of(x, out, depth.saturating_add(1))),
        _ => out.push(x),
    }
}

/// Whether the values of `c` are numbers, dates or blanks, compared as doubles.
fn plain_numbers(c: &Column) -> bool {
    let plain = |d: &Data| matches!(d, Data::Nums(..) | Data::Units(..));
    match &c.data {
        Data::Coded(d, _) => plain(&d.all().data),
        d => plain(d),
    }
}

/// Whether the rows of `t` depend on nothing but its conditions, and are rows of a table of the model.
fn has_conditions(t: &T, depth: usize) -> bool {
    match t {
        T::Filter(src, ..) if depth < MAX_DEPTH => {
            matches!(src.as_ref(), T::Model(_, false)) || has_conditions(src, depth.saturating_add(1))
        }
        _ => false,
    }
}

impl Run<'_, '_, '_> {
    /// The rows of `f` under the filters `c`, where they are the rows of one table that conditions keep and `x` reads that table
    /// alone: a row of it is seen when the filters around show it and the conditions of each of them keep it. `None`:
    /// another table, an expression that reads more, or a condition that fails.
    ///
    /// Such rows replace the filters on what they lead to: for what reads the table alone, that is the filters there are and the
    /// conditions. It is not so of the members of another table, which they filter too, nor where another argument takes a filter away.
    pub(super) fn under_rows(&mut self, c: &Calc, x: &X, f: &Rc<Frame>) -> Out<Option<Rc<Frame>>> {
        let plain = c.rows.is_empty() && c.same.is_empty() && c.set.is_empty() && c.when.is_empty();
        if !plain || !c.selected.is_empty() {
            return Ok(None);
        }
        let of = |k: &Kept| match &k.keeps {
            Keeps::Rows(home) => Some(*home),
            _ => None,
        };
        let Some(home) = c.kept.first().and_then(of) else {
            return Ok(None);
        };
        // (the blank row, that rows without a match lead to, is none of a table's rows)
        if c.kept.iter().any(|k| of(k) != Some(home))
            || self.eng.has_blank_row(home)?
            || !self.reads_only(x, home, false, 0)
        {
            return Ok(None);
        }
        let mut under = Rc::clone(f);
        for k in &c.kept {
            under = match self.conditions(&k.table, (f, &under), false, 0)? {
                Some((_, g)) => g,
                None => return Ok(None),
            };
        }
        took(Taken::Conditions);
        Ok(Some(under))
    }

    /// The table whose rows `t` keeps by conditions, and the rows `under`, those of `f` under other filters, under these conditions
    /// too. Each is judged where `f` is: neither among the rows that another filter keeps, whose errors are told too, nor among
    /// those a `FILTER` inside keeps, which hides none of the table from an aggregation outside. `None`: something else, a condition
    /// that fails, or (`alike`) one that tells the rows of `f` apart.
    fn conditions(
        &mut self,
        t: &T,
        (f, under): (&Rc<Frame>, &Rc<Frame>),
        alike: bool,
        depth: usize,
    ) -> Out<Option<(TabId, Rc<Frame>)>> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return Ok(None);
        };
        match t {
            T::Model(home, false) => Ok(Some((*home, Rc::clone(under)))),
            T::Filter(src, own, tests) => {
                if alike && !self.alike(*own, tests, f) {
                    return Ok(None);
                }
                let Some((home, g)) = self.conditions(src, (f, under), alike, d)? else {
                    return Ok(None);
                };
                Ok(self.under_tests(home, *own, tests, (f, &g))?.map(|g| (home, g)))
            }
            // (a variable is the rows seen where it is defined: the same filters see the same)
            T::Slot(s) => {
                let Some((at, t)) = self.written.get(*s).cloned().flatten() else {
                    return Ok(None);
                };
                let failing = match self.slots.get(*s) {
                    Some(Some(Held::Tables(_, t))) => t.err.is_some(),
                    _ => false,
                };
                if failing || !Rc::ptr_eq(&at.ctx, &f.ctx) || self.map(f, &at).is_err() {
                    return Ok(None);
                }
                self.conditions(&t, (f, under), alike, d)
            }
            _ => Ok(None),
        }
    }

    /// The rows of `under`, those of `f` under other conditions, under the conditions `tests` too, on the rows `own` of `home`. What
    /// these compare with is computed under the filters of `f`: no condition changes them for another.
    fn under_tests(
        &mut self,
        home: TabId,
        own: Rows,
        tests: &[X],
        (f, under): (&Rc<Frame>, &Rc<Frame>),
    ) -> Out<Option<Rc<Frame>>> {
        // (conditions that no row of `f` changes are left whole: the store judges several columns in one pass)
        let whole = self.alike(own, tests, f);
        let mut each = Vec::new();
        match whole {
            true => each.extend(tests),
            false => tests.iter().for_each(|x| each_of(x, &mut each, 0)),
        }
        let cols = self.eng.value_cols(home);
        // which way each goes, before a value is read
        let (mut by_row, mut beside) = (Vec::new(), Vec::new());
        let mut base = under.ctx.base.child();
        for x in each {
            let same = whole || self.alike(own, std::slice::from_ref(x), f);
            if same && self.reads_one(home, own, x).is_some() {
                by_row.push(x);
            } else if let Some(b) = self.compared(own, x).filter(|b| compares(b.op))
                && let X::Row(_, i) = b.inner
                && let Some(c) = cols.get(*i)
            {
                beside.push((*c, b.op, b.outer));
            } else if same {
                by_row.push(x);
            } else {
                return Ok(None);
            }
        }
        // (several columns together: the store judges the whole condition by vectors, in one pass over the rows, sooner than a
        // part of it for each value of a column of many)
        let several = by_row.iter().any(|x| self.reads_one(home, own, x).is_none());
        let by_store = match self.asked.get(&own).cloned().filter(|_| whole && several) {
            Some(e) => {
                let scope = Scope {
                    fc: &f.ctx.base,
                    rc: &[],
                    env: &self.env,
                    depth: 0,
                    mdepth: 0,
                };
                self.eng.fact_rows_where(home, &e, &scope)?
            }
            None => None,
        };
        let rows = |mask: Arc<Vec<bool>>| Filter {
            table: home,
            cols: Arc::new(cols.clone()),
            kind: FKind::Rows(mask),
        };
        if let Some(mask) = by_store {
            base.filters.push(rows(mask));
            // (it has all of them)
            by_row.clear();
            beside.clear();
        }
        let mut left = Vec::with_capacity(by_row.len());
        for x in by_row {
            match self.kept_by_values((home, own), x, f)? {
                Some(filter) => base.filters.push(filter),
                None => left.push(x),
            }
        }
        if !left.is_empty() {
            let Some(mask) = self.judged_once(home, own, &left, f)? else {
                return Ok(None);
            };
            base.filters.push(rows(Arc::new(mask)));
        }
        let mut when = under.ctx.when.clone();
        for (col, op, x) in beside {
            let v = self.scalar(x, f)?;
            let Some(test) = comparison(op, false, &self.known) else {
                return Ok(None);
            };
            let mut failing = Vec::new();
            let value = self.comparable(col, &test, v, (0, &mut failing), f.n)?;
            if !failing.is_empty() {
                return Ok(None);
            }
            match self.same_for_all(col, &test, &value, f)? {
                Some(filter) => base.filters.push(filter),
                None => when.push(When {
                    col,
                    op,
                    at: Rc::clone(f),
                    test,
                    value,
                }),
            }
        }
        let ctx = Ctx {
            base,
            when,
            ..under.ctx.child()
        };
        Ok(Some(Frame::new(
            f.n,
            Some((Rc::clone(under), None)),
            Rc::new(ctx),
        )))
    }

    /// The rows of `home` that `tests` keep, conditions that are the same for every row of `f`: judged once a row, of
    /// those that the common filters show, by the number of the row. `None`: one of them fails.
    fn judged_once(&mut self, home: TabId, own: Rows, tests: &[&X], f: &Rc<Frame>) -> Out<Option<Vec<bool>>> {
        let ctx = f.ctx.common();
        let one = Frame::new(1, Some((Rc::clone(f), Some(Arc::new(vec![0])))), Rc::new(ctx));
        let all = self.table(&T::Model(home, false), &one)?;
        let before = self.holding();
        let (rows, t) = self.opened(all, own, &one, &Needs::default())?;
        let n = t.rel.n;
        self.step(n, n)?;
        let mut keeps = vec![true; n];
        for x in tests {
            let v = self.scalar(x, &rows)?;
            let judged = |i: usize| match &v.data {
                Data::Flags(b) => u8::from(b.get(i) == Some(&true)),
                _ => truth(&v.get(i)).map_or(2, u8::from),
            };
            let holds = pool::table(n, judged);
            if v.fails() || holds.contains(&2) {
                return Ok(None);
            }
            keeps.iter_mut().zip(holds).for_each(|(k, h)| *k &= h == 1);
        }
        // (the one that stands for those without a match is none of the table's)
        let size = self.eng.rows(home)?.saturating_add(1);
        let mask = match t.rel.model.as_ref().and_then(|(_, rows)| rows.as_ref()) {
            None => {
                keeps.resize(size, false);
                keeps
            }
            Some(rows) => {
                let mut mask = vec![false; size];
                for (r, k) in rows.iter().zip(keeps) {
                    if let Some(m) = mask.get_mut(*r as usize) {
                        *m = k;
                    }
                }
                mask
            }
        };
        self.let_go(before)?;
        Ok(Some(mask))
    }

    /// The number of rows of the table `t` in each row of `f`, rows of a table of the model that conditions keep: filters and a
    /// count of the store. `None`: another table, or conditions that tell the rows of `f` apart, or fail.
    pub(super) fn counted_rows(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        if !has_conditions(t, 0) || !f.ctx.when.is_empty() {
            return Ok(None);
        }
        let Some((home, kept)) = self.conditions(t, (f, f), true, 0)? else {
            return Ok(None);
        };
        match self.eng.counted_col(home) {
            Some(c) => self.aggregate(Agg::CountRows, c, &kept).map(Some),
            None => Ok(None),
        }
    }

    /// An aggregation of the rows of `t` in each row of `f`, rows of a table that conditions keep: of one of its columns
    /// (`body`, in the rows given), or how many they are. `None`: another table or value, or rows of `f` as many as the table's, which
    /// are to be sorted among them.
    pub(super) fn of_conditions(
        &mut self,
        of: &str,
        t: &T,
        body: Option<(Rows, &X)>,
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        if !has_conditions(t, 0) {
            return Ok(None);
        }
        let mut src = t;
        while let T::Filter(of, ..) = src {
            src = of;
        }
        let T::Model(home, false) = src else {
            return Ok(None);
        };
        let (agg, c) = match body {
            None => (Agg::CountRows, self.eng.counted_col(*home)),
            Some((rows, X::Row(r, i))) if *r == rows => {
                let c = self.eng.value_cols(*home).get(*i).copied();
                let number = |c: &ColId| {
                    use bicraft_model::DataType::{Decimal, Double, Int64};
                    matches!(self.eng.col_type(*c), Some(Int64 | Double | Decimal))
                };
                let agg = match of {
                    "SUMX" => Agg::Sum,
                    "AVERAGEX" => Agg::Avg,
                    "MINX" => Agg::Min,
                    "MAXX" => Agg::Max,
                    _ => return Ok(None),
                };
                (agg, c.filter(number))
            }
            _ => return Ok(None),
        };
        let Some(c) = c else { return Ok(None) };
        if f.n.saturating_mul(FEW_ROWS) > self.eng.rows(*home)? || self.eng.has_blank_row(*home)? {
            return Ok(None);
        }
        match self.conditions(t, (f, f), false, 0)? {
            Some((_, g)) => self.aggregate(agg, c, &g).map(Some),
            None => Ok(None),
        }
    }

    /// Whether `x` reads, of what is around the rows `own`, nothing that tells the rows of `f` apart.
    fn of_member_alone(&mut self, x: &X, own: Rows, f: &Rc<Frame>) -> Out<bool> {
        let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
        let others = needs.rows.iter().any(|(r, _)| *r != own)
            || needs.whole.iter().any(|r| *r != own)
            || !needs.slots.is_empty()
            || needs.shown;
        if others || !f.ctx.by_value() {
            return Ok(false);
        }
        let Some(gone) = &needs.context else {
            return Ok(true);
        };
        for b in f.ctx.by.iter().filter(|b| !b.within(gone)) {
            let home = self.eng.col_table(b.col)?;
            if needs.anywhere {
                return Ok(false);
            }
            for t in &needs.tabs {
                if home == *t || self.eng.reach(&f.ctx.base, *t)?.get(home) == Some(&true) {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// How many members of `t` each row of `f` sees, the values of a column of which a number of their own is compared with one of the row:
    /// the number is made once a member, and the members are counted from the rows whose member's is within the row's limits. `None`:
    /// another table, a number that the row changes too, or an error.
    pub(super) fn counted_members(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        let T::Filter(src, own, tests) = t else {
            return Ok(None);
        };
        let (T::Values(c, blank), [X::Cmp(op, _, sides)]) = (src.as_ref(), tests.as_slice()) else {
            return Ok(None);
        };
        let home = self.eng.col_table(*c)?;
        let more = *blank && self.eng.has_blank_row(home)? || self.eng.hides_blank(home);
        if f.n <= 1 || more || !f.ctx.by_value() || f.ctx.by.iter().any(|b| b.on(*c)) {
            return Ok(None);
        }
        let [a, b] = sides.as_ref();
        let flipped = [("<", ">"), ("<=", ">="), (">", "<"), (">=", "<="), ("=", "=")];
        let reads_own = |r: &mut Self, x: &X| {
            let n = r.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
            n.rows.iter().any(|(k, _)| k == own) || n.whole.contains(own)
        };
        let (of_member, of_row, op) = match (reads_own(self, a), reads_own(self, b)) {
            (true, false) => (a, b, *op),
            (false, true) => match flipped.iter().find(|(o, _)| o == op) {
                Some((_, o)) => (b, a, *o),
                None => return Ok(None),
            },
            _ => return Ok(None),
        };
        // (its aggregations alone: a column of the member is a condition of the store's)
        let aggregated = self
            .needs(|r, n| r.needs_x(of_member, &HashSet::new(), n))
            .context
            .is_some();
        if !aggregated
            || !matches!(op, "<" | "<=" | ">" | ">=" | "=")
            || !self.of_member_alone(of_member, *own, f)?
        {
            return Ok(None);
        }
        // the members under the filters that all the rows share, and the number of each
        let one = Frame::new(
            1,
            Some((Rc::clone(f), Some(Arc::new(vec![0])))),
            Rc::new(f.ctx.common()),
        );
        let all = self.table(src, &one)?;
        let (members, all) = self.opened(all, *own, &one, &Needs::default())?;
        let Data::Coded(_, codes) = self.rel_column(&all.rel, 0)?.data else {
            return Ok(None);
        };
        let v = self.scalar(of_member, &members)?;
        let n = all.rel.n;
        let Some((xs, none)) = doubles(&v, n).filter(|_| !v.fails() && plain_numbers(&v)) else {
            return Ok(None);
        };
        if xs.iter().any(|x| !x.is_finite() || whole::is_past(*x)) {
            return Ok(None);
        }
        let size = self.dict(*c)?.len();
        self.step(n, size.saturating_mul(8))?;
        let mut numbers = vec![f64::NAN; size];
        for (i, k) in codes.iter().enumerate() {
            let blank = none.as_ref().and_then(|b| b.get(i)) == Some(&true);
            if let Some(slot) = numbers.get_mut(*k as usize) {
                *slot = if blank {
                    0.0
                } else {
                    xs.get(i).copied().unwrap_or(0.0)
                };
            }
        }
        // the limits of each row, as those of a condition on a column
        let bound = self.scalar(of_row, f)?;
        let Some(test) = comparison(op, false, &self.known) else {
            return Ok(None);
        };
        let compared = When {
            col: *c,
            op,
            at: Rc::clone(f),
            test,
            value: bound,
        };
        let Some(mut limits) = self.limits(&[&compared], f)? else {
            return Ok(None);
        };
        if let Some(b) = self.blind(f, home)? {
            let blind = limits.iter_mut().zip(b).filter(|(_, b)| *b);
            blind.for_each(|(l, _)| *l = (f64::INFINITY, f64::NEG_INFINITY));
        }
        let (cols, codes): (Vec<ColId>, Vec<Codes>) = self.reaching(f, home)?.into_iter().unzip();
        let base = f.ctx.base.child();
        let on = (*c, Some(numbers));
        let made =
            match self
                .eng
                .aggregate_beside_numbers((Agg::Distinct, *c), &base, (&cols, &codes), on, &limits)
            {
                Ok(made) => made,
                Err(e) => {
                    carried(e)?;
                    return Ok(None);
                }
            };
        Ok(made.map(|v| built(v.len(), |i| Ok(v.get(i).cloned().unwrap_or(V::Blank)))))
    }

    /// Whether `x` reads the rows of `home` that the filters show, and of the model nothing else; in the rows of an iterator
    /// (`within`), also what these lead to, which no filter changes.
    fn reads_only(&mut self, x: &X, home: TabId, within: bool, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        let mut all = |xs: &[X]| xs.iter().all(|x| self.reads_only(x, home, within, d));
        match x {
            X::Const(_) | X::Row(..) | X::Slot(_) => true,
            X::Agg(_, c) => self.eng.col_table(*c).is_ok_and(|t| t == home),
            X::Named(_, x) | X::Fails(x) | X::Blank(x) => self.reads_only(x, home, within, d),
            X::Fun(_, xs) | X::Text(_, xs) | X::First(xs) => all(xs),
            X::Cmp(_, _, xs) | X::Both(_, xs) => all(xs.as_slice()),
            X::If(xs) => all(xs.as_slice()),
            X::Caught(a, b) => [a, b].into_iter().all(|x| self.reads_only(x, home, within, d)),
            X::Let(bs, x) => {
                let mut value = |(_, b): &(Slot, Bound)| match b {
                    Bound::X(x) => self.reads_only(x, home, within, d),
                    Bound::T(_) => false,
                };
                bs.iter().all(&mut value) && self.reads_only(x, home, within, d)
            }
            X::Count(t) | X::Empty(t) => self.rows_of(t, home, d),
            X::Iter(_, t, _, body) => self.rows_of(t, home, d) && self.reads_only(body, home, true, d),
            _ => {
                within
                    && self
                        .needs(|r, n| r.needs_x(x, &HashSet::new(), n))
                        .context
                        .is_none()
            }
        }
    }

    /// Whether `t` is rows of `home`, or those of them that conditions which read `home` alone keep.
    fn rows_of(&mut self, t: &T, home: TabId, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        match t {
            T::Model(t, false) => *t == home,
            T::Filter(src, _, tests) => {
                self.rows_of(src, home, d) && tests.iter().all(|x| self.reads_only(x, home, true, d))
            }
            _ => false,
        }
    }
}
