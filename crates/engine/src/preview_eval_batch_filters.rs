//! Rows of a table kept by conditions, in the plan by blocks (`docs/dev/engine.md`, "Rows as filters"):
//! what reads these rows and nothing else is computed under filters that say the same, and no row is listed. A
//! condition that does not depend on the cell is judged once; one that compares a column with a value of the cell stays such a comparison.
//!
//! Role: evaluate dax-expression filter (fast-path)

use super::super::super::context::Every;
use super::super::super::factrows::{ONE_A_ROW, ROWS_A_VALUE};
use super::super::super::storage::batch_lists::members::Number;
use super::super::func::comparison;
use super::super::plan::{Keeps, Kept};
use super::*;
use bicraft_env::seams::Seam;

/// How deep a table or an expression is followed.
const MAX_DEPTH: usize = 64;

/// Rows of a table for each row of a frame, from which the frame's rows are compared with the table's by their
/// limits rather than sorted among them.
const FEW_ROWS: Seam = Seam::new("batch::filters::FEW_ROWS", 16);

/// A column, a number for each of its members, by code, and the limits, both kept, of each row of a frame.
type MembersWithin = (ColId, Vec<f64>, Vec<(f64, f64)>);

/// How a filter that depends on the cell is asked without pairs of rows and cells.
#[derive(Clone, Copy)]
pub(super) enum Taken {
    Conditions,
    Places,
    Pass,
    Running,
    /// The combinations of values that rows hold, counted first.
    Counted,
    /// The first or the last value of a member, as the rows beyond a limit.
    Beyond,
    /// The rows of a place in the order of the column compared.
    Ordered,
    /// The first rows of a cell by the places of their values.
    First,
    /// A scan for each set of lists of values of several columns.
    Sets,
}

#[cfg(test)]
thread_local! {
    static HITS: std::cell::Cell<[usize; 9]> = const { std::cell::Cell::new([0; 9]) };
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
pub(in super::super) fn way_hits() -> [usize; 9] {
    HITS.with(std::cell::Cell::get)
}

/// The conditions on rows that `x` is made of: those of an `&&` one by one.
pub(super) fn each_of<'x>(x: &'x X, out: &mut Vec<&'x X>, depth: usize) {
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

/// Whether `t` is every row of a table of the model, whatever filters it, or those of them that conditions keep.
fn of_every_row(t: &T, depth: usize) -> bool {
    match t {
        T::Filter(src, ..) if depth < MAX_DEPTH => of_every_row(src, depth.saturating_add(1)),
        T::Fixed("ALL" | "ALLNOBLANKROW", Every::Rows(_)) => true,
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
        // (every row of the table takes the place of the filters on it, a row around among them)
        let every = c.kept.iter().all(|k| !k.keep && of_every_row(&k.table, 0));
        let replaced = || every && f.ctx.base.rels.is_empty() && self.left_as_filters(c).is_empty();
        let plain = (c.rows.is_empty() || replaced())
            && (c.same.is_empty() && c.set.is_empty() && c.when.is_empty())
            && (!every || f.ctx.base.rels.is_empty());
        // (rows that lead to others by relationships that are not in use here filter by these too)
        if !plain
            || !c.selected.is_empty()
            || c.kept
                .iter()
                .any(|k| self.made_by_rels(&k.table, &f.ctx.base.rels, 0).is_some())
        {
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
        if every {
            let gone: HashSet<ColId> = self.eng.expanded_cols(home).into_iter().collect();
            let mut ctx = f.ctx.child();
            ctx.base.filters.extend(std::mem::take(&mut ctx.links));
            self.eng.remove_cols(&mut ctx.base.filters, &gone)?;
            let own = (&mut ctx.by, &mut ctx.when, &mut ctx.among, &mut ctx.rowed);
            self.without(&gone, own)?;
            self.eng.reset_groups(&mut ctx.base, &mut gone.iter().copied());
            ctx.links = self.links_apart(&mut ctx.base);
            under = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx));
        }
        for k in &c.kept {
            under = match self.conditions(&k.table, (f, &under), (false, every), 0)? {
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
        (alike, every): (bool, bool),
        depth: usize,
    ) -> Out<Option<(TabId, Rc<Frame>)>> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return Ok(None);
        };
        match t {
            T::Model(home, false) if !every => Ok(Some((*home, Rc::clone(under)))),
            T::Fixed(_, Every::Rows(home)) if every => Ok(Some((*home, Rc::clone(under)))),
            T::Filter(src, own, tests) => {
                if alike && !self.alike(*own, tests, f) {
                    return Ok(None);
                }
                let Some((home, g)) = self.conditions(src, (f, under), (alike, every), d)? else {
                    return Ok(None);
                };
                Ok(self
                    .under_tests(home, (*own, every), tests, (f, &g))?
                    .map(|g| (home, g)))
            }
            T::Slot(_) if every || self.hidden_are_there() => Ok(None),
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
                self.conditions(&t, (f, under), (alike, every), d)
            }
            _ => Ok(None),
        }
    }

    /// The rows of `under`, those of `f` under other conditions, under the conditions `tests` too, on the rows `own` of `home`. What
    /// these compare with is computed under the filters of `f`: no condition changes them for another. `every`: the rows are all those
    /// of `home`, not those that the filters of `f` show, so that a condition that is no filter by a value is left (`None`).
    fn under_tests(
        &mut self,
        home: TabId,
        (own, every): (Rows, bool),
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
        // (so are the numbers of a column of many: read where the rows are, not once a value and once a row)
        // (limits on whole numbers or amounts of many need neither: the scan that adds compares the ids of its rows)
        let mut limited = Vec::with_capacity(by_row.len());
        for x in &by_row {
            let Some((_, c)) = self.reads_one(home, own, x) else {
                break;
            };
            match self.limits_told((home, own), c, x, f)? {
                Some(filter) => limited.push(filter),
                None => break,
            }
        }
        if limited.len() == by_row.len() {
            by_row.clear();
            for filter in limited {
                if !self.keeps_all(&filter)? {
                    base.filters.push(filter);
                }
            }
        }
        let mut several = false;
        let rows = self.eng.rows(home)?;
        for x in &by_row {
            several |= match self.reads_one(home, own, x) {
                None => true,
                Some((_, c)) => {
                    let d = self.eng.col_values(c)?;
                    !d.values.texts()
                        && d.values.len().saturating_mul(ROWS_A_VALUE) > rows
                        && rows > ONE_A_ROW
                }
            };
        }
        let by_store = match self
            .asked
            .get(&own)
            .cloned()
            .filter(|_| whole && several && !every)
        {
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
                // (what every value meets keeps every row)
                Some(filter) if self.keeps_all(&filter)? => {}
                Some(filter) => base.filters.push(filter),
                None => left.push(x),
            }
        }
        if every && !left.is_empty() {
            return Ok(None);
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
            match self.same_for_all(col, (op, &test), &value, f)? {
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
        let Some((home, kept)) = self.conditions(t, (f, f), (true, false), 0)? else {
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
        if f.n.saturating_mul(FEW_ROWS.get()) > self.eng.rows(*home)? || self.eng.has_blank_row(*home)? {
            return Ok(None);
        }
        match self.conditions(t, (f, f), (false, false), 0)? {
            Some((_, g)) => self.aggregate(agg, c, &g).map(Some),
            None => Ok(None),
        }
    }

    /// Whether `x` reads, of what is around the rows `own`, nothing that tells the rows of `f` apart.
    pub(super) fn of_member_alone(&mut self, x: &X, own: Rows, f: &Rc<Frame>) -> Out<bool> {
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
        self.of_members_within(t, (Agg::Distinct, None), f)
    }

    /// The iterator `of` over the members of `t` that [`Run::counted_members`] counts, of `body`, an aggregation in the row `own` of each: the
    /// rows of these members are all that is left to it. A sum of exact sums is that of the rows; the others fold the members of the rows.
    pub(super) fn folded_members_within(
        &mut self,
        of: &'static str,
        t: &T,
        (own, body): (Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let T::Filter(src, ..) = t else {
            return Ok(None);
        };
        let (mut x, mut turned) = (super::pages::named(body), false);
        while let X::Calc(calc, inner) = x {
            let plain = calc.same.is_empty()
                && calc.set.is_empty()
                && calc.when.is_empty()
                && calc.kept.is_empty()
                && calc.selected.is_empty();
            if !plain || calc.rows.iter().any(|r| r.rows != own || r.model.is_some()) {
                return Ok(None);
            }
            turned |= !calc.rows.is_empty();
            x = super::pages::named(inner);
        }
        let X::Agg(agg, summed) = x else {
            return Ok(None);
        };
        if !turned {
            return Ok(None);
        }
        if (of, *agg) == ("SUMX", Agg::Sum) && self.adds_exactly(*summed)? {
            return self.of_members_within(t, (Agg::Sum, Some(*summed)), f);
        }
        let Some((c, numbers, limits)) = self.members_within(t, f)? else {
            return Ok(None);
        };
        let home = self.eng.col_table(c)?;
        if self.eng.col_table(*summed)? != home || *summed == c {
            return Ok(None);
        }
        let (cols, codes): (Vec<ColId>, Vec<Codes>) = self.reaching(f, home)?.into_iter().unzip();
        let base = f.ctx.base.child();
        let kept = self
            .eng
            .rows_of_members_within(c, &base, (&cols, &codes), numbers, &limits)?;
        let Some(mut kept) = kept else {
            return Ok(None);
        };
        // (the blank row, which these members have not)
        kept.push(false);
        self.step(0, kept.len())?;
        let mut ctx = f.ctx.child();
        ctx.base.filters.push(Filter {
            table: home,
            cols: Arc::new(vec![*summed]),
            kind: FKind::Rows(Arc::new(kept)),
        });
        let under = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx));
        self.folds(of, src, Some((own, body)), &under)
    }

    /// The column of the members of `t`, the number of each and the limits that each row of `f` sets to it. `None`: another table, or
    /// a comparison of another kind.
    fn members_within(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<MembersWithin>> {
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
        let Some((of_member, of_row, op)) = self.of_member_and_row(*own, op, sides) else {
            return Ok(None);
        };
        let Some(numbers) = self.numbers_by_member(*c, (*own, true), of_member, f)? else {
            return Ok(None);
        };
        let Some(mut limits) = self.limits_of_rows(*c, op, of_row, f)? else {
            return Ok(None);
        };
        if let Some(b) = self.blind(f, home)? {
            let blind = limits.iter_mut().zip(b).filter(|(_, b)| *b);
            blind.for_each(|(l, _)| *l = (f64::INFINITY, f64::NEG_INFINITY));
        }
        Ok(Some((*c, numbers, limits)))
    }

    /// `agg` of the column `of` (`None`: the members' own) over the rows of the members of `t` that a comparison keeps.
    fn of_members_within(
        &mut self,
        t: &T,
        (agg, of): (Agg, Option<ColId>),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let Some((c, numbers, limits)) = self.members_within(t, f)? else {
            return Ok(None);
        };
        let home = self.eng.col_table(c)?;
        let of = of.unwrap_or(c);
        if self.eng.col_table(of)? != home {
            return Ok(None);
        }
        let (cols, codes): (Vec<ColId>, Vec<Codes>) = self.reaching(f, home)?.into_iter().unzip();
        let base = f.ctx.base.child();
        let on = (c, Some(numbers));
        let made = match self
            .eng
            .aggregate_beside_numbers((agg, of), &base, (&cols, &codes), on, &limits)
        {
            Ok(made) => made,
            Err(e) => {
                carried(e)?;
                return Ok(None);
            }
        };
        Ok(made.map(|v| built(v.len(), |i| Ok(v.get(i).cloned().unwrap_or(V::Blank)))))
    }

    /// The side of a comparison that reads the row `own` of a member, the one that does not, and the operator with the first on its left.
    /// `None`: neither or both do, or it is no order of numbers.
    pub(super) fn of_member_and_row<'x>(
        &mut self,
        own: Rows,
        op: &'static str,
        sides: &'x [X; 2],
    ) -> Option<(&'x X, &'x X, &'static str)> {
        let [a, b] = sides;
        let flipped = [("<", ">"), ("<=", ">="), (">", "<"), (">=", "<="), ("=", "=")];
        let reads_own = |r: &mut Self, x: &X| {
            let n = r.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
            n.rows.iter().any(|(k, _)| *k == own) || n.whole.contains(&own)
        };
        let other = flipped.iter().find(|(o, _)| *o == op).map(|(_, o)| *o)?;
        match (reads_own(self, a), reads_own(self, b)) {
            (true, false) => Some((a, b, op)),
            (false, true) => Some((b, a, other)),
            _ => None,
        }
    }

    /// The number that `of_member` is for each member of `c`, whose row is `own`, by code. `seen`: the members are among those that the
    /// filters all the rows of `f` share show; else they may be any. `None`: a number that the row changes too, or an error.
    pub(super) fn numbers_by_member(
        &mut self,
        c: ColId,
        (own, seen): (Rows, bool),
        of_member: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Vec<f64>>> {
        // (its aggregations alone: a column of the member is a condition of the store's)
        let aggregated = self
            .needs(|r, n| r.needs_x(of_member, &HashSet::new(), n))
            .context
            .is_some();
        if !aggregated || !self.of_member_alone(of_member, own, f)? {
            return Ok(None);
        }
        if let Some(Number::Read {
            agg, c: of, base, by, ..
        }) = self.number_scanned(of_member, own, c, f)?
            && by.is_empty()
            && let Some(numbers) = self.eng.numbers_of_members((agg, of), &base, c)?
        {
            return Ok(Some(numbers));
        }
        // the members under the filters that all the rows share, and the number of each
        let one = Frame::new(
            1,
            Some((Rc::clone(f), Some(Arc::new(vec![0])))),
            Rc::new(f.ctx.common()),
        );
        let size = self.dict(c)?.len();
        let all = match seen {
            true => self.table(&T::Values(c, false), &one)?,
            false => {
                self.step(size, size.saturating_mul(4))?;
                let codes = Arc::new(pool::table(size, row_number));
                Tables::one(Rel {
                    n: size,
                    cols: vec![Column::of(Data::Coded(self.dict(c)?, codes))],
                    model: None,
                })
            }
        };
        let (members, all) = self.opened(all, own, &one, &Needs::default())?;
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
        self.step(n, size.saturating_mul(8))?;
        let mut numbers = vec![f64::NAN; size];
        for (i, k) in codes.iter().enumerate().looking() {
            let blank = none.as_ref().and_then(|b| b.get(i)) == Some(&true);
            if let Some(slot) = numbers.get_mut(*k as usize) {
                *slot = if blank {
                    0.0
                } else {
                    xs.get(i).copied().unwrap_or(0.0)
                };
            }
        }
        Ok(Some(numbers))
    }

    /// What `op`, with `of_row` on its right, leaves of the numbers of the members of `c` in each row of `f`: two limits, both kept.
    pub(super) fn limits_of_rows(
        &mut self,
        c: ColId,
        op: &'static str,
        of_row: &X,
        f: &Rc<Frame>,
    ) -> Out<Option<Vec<(f64, f64)>>> {
        let bound = self.scalar(of_row, f)?;
        let Some(test) = comparison(op, false, &self.known) else {
            return Ok(None);
        };
        let compared = When {
            col: c,
            op,
            at: Rc::clone(f),
            test,
            value: bound,
        };
        self.limits(&[&compared], f)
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
                // (nor does it ask what is filtered, which rows as a filter say of more tables)
                let needs = self.needs(|r, n| r.needs_x(x, &HashSet::new(), n));
                within && needs.context.is_none() && !needs.loose
            }
        }
    }

    /// Whether `t` is rows of `home` or the values of a column in them, or those of them that conditions which read `home` alone keep.
    fn rows_of(&mut self, t: &T, home: TabId, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return false;
        };
        match t {
            T::Model(t, false) => *t == home,
            T::Values(c, _) => self.eng.col_table(*c).is_ok_and(|t| t == home),
            T::Filter(src, _, tests) => {
                self.rows_of(src, home, d) && tests.iter().all(|x| self.reads_only(x, home, true, d))
            }
            _ => false,
        }
    }
}
