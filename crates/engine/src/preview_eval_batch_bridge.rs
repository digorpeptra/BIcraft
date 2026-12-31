//! Rows that lead to several members, in the plan by blocks (`docs/dev/batch-evaluation.md`, "Rows that lead to
//! several members"): the rows of a table with the rows of a frame that see them, where a filter reaches the
//! table through a many-to-many relationship or one filtered both ways. The store's lists of members
//! (`preview_eval_fan.rs`) are the bridge of a join; where it has none, each different filter context is asked.
//!
//! Role: group relationship row (fast-path)

use super::super::super::storage::VecPlan;
use super::super::super::storage::fan::Fan;
use super::*;
use bicraft_env::seams::Seam;

/// Filter contexts asked one at a time rather than listing every member the keys of a relationship lead to.
const FEW_CELLS: Seam = crate::preview::seam("batch::bridge::FEW_CELLS", 16, 2);

/// How the rows of a table are joined with the members they lead to.
#[derive(Clone, Copy, PartialEq)]
pub(in super::super) enum Way {
    /// The rows repeated for each member that a cell asks for.
    ByRow,
    /// The cells repeated for each class of rows their member is in.
    ByCell,
    /// Each filter context asked by its own filters.
    #[cfg(test)]
    Apart,
}

#[cfg(test)]
thread_local! {
    /// The way every join takes, for the tests.
    pub(in super::super) static WAY: std::cell::Cell<Option<Way>> = const { std::cell::Cell::new(None) };
}

/// The way a test asked for.
#[cfg(test)]
fn asked_way() -> Option<Way> {
    WAY.with(std::cell::Cell::get)
}

#[cfg(not(test))]
fn asked_way() -> Option<Way> {
    None
}

/// Whether a test asked for each filter context by its own filters.
fn each_apart() -> bool {
    #[cfg(test)]
    let apart = asked_way() == Some(Way::Apart);
    #[cfg(not(test))]
    let apart = false;
    apart
}

/// Whether a test asked for one way of joining.
pub(super) fn way_is_asked() -> bool {
    asked_way().is_some() || each_apart()
}

/// Different values of conditions that are each a scan rather than a join: a scan reads a row in about a nanosecond,
/// the join takes some hundred for each row and cell that sees it.
pub(super) const FEW_VALUES: Seam = crate::preview::seam("batch::bridge::FEW_VALUES", 64, 3);

/// Rows whose values are looked at first.
const SOME: usize = crate::preview::limit(1 << 10, 8);

/// Those whose scans cost less than one that groups by the column compared too.
pub(super) const FEWEST_VALUES: Seam = crate::preview::seam("batch::bridge::FEWEST_VALUES", 2, 1);

/// Rows of a table, by number, each with the row of a frame that sees it.
pub(super) struct Reached {
    pub(super) n: usize,
    pub(super) rows: Map,
    pub(super) cell: Map,
}

/// The two sides of a join being made: the numbers to join by, and what each entry stands for.
struct Side {
    n: usize,
    of: Map,
    keys: Vec<Codes>,
}

impl Side {
    /// The entries `picked`, repeated or left out.
    fn pick(&mut self, picked: Vec<u32>) {
        for k in &mut self.keys {
            *k = Arc::new(gathered(k, &picked));
        }
        self.n = picked.len();
        self.of = through(&self.of, &Some(Arc::new(picked)));
    }
}

/// One entry of a side with each of the numbers it leads to.
type Pairs = (Vec<u32>, Vec<u32>);

/// `each` of the entries `0..n`, repeated for each number `list` gives them.
fn repeated<'l>(n: usize, list: impl Fn(usize) -> &'l [u32]) -> Pairs {
    let total = (0..n)
        .looking()
        .fold(0usize, |s, i| s.saturating_add(list(i).len()));
    let (mut at, mut to) = (Vec::with_capacity(total), Vec::with_capacity(total));
    for i in (0..n).looking() {
        let own = list(i);
        at.extend(std::iter::repeat_n(row_number(i), own.len()));
        to.extend_from_slice(own);
    }
    (at, to)
}

/// Whether a list is of what rows lead to ([`lists::Among::led`]).
fn of_rows(ctx: &Ctx, l: &Rc<lists::Listed>) -> bool {
    ctx.among.iter().any(|a| Rc::ptr_eq(&a.lists, l) && a.led)
}

impl Run<'_, '_, '_> {
    /// The columns of the context of `f` that filter `t` and that a row of `t` leads to several values of:
    /// those with a value for each row, those compared with one, those with a list of values.
    pub(super) fn several(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Vec<ColId>> {
        let ctx = Rc::clone(&f.ctx);
        let reach = self.eng.reach(&ctx.base, t)?;
        let mut out = Vec::new();
        let by = ctx.telling(self.eng, t, &reach).into_iter().map(|b| b.col);
        let compared = by.chain(ctx.when.iter().map(|w| w.col));
        let told = |a: &&lists::Among| !ctx.implied(self.eng, a.from.as_ref(), a.col, (t, &reach));
        let listed = ctx.among.iter().filter(told).map(|a| a.col);
        let cols: Vec<ColId> = compared.chain(listed).collect();
        for c in cols {
            let home = self.eng.col_table(c)?;
            let reaches = home == t || reach.get(home) == Some(&true);
            if reaches && !out.contains(&c) && self.led(&ctx.base, t, c)?.is_none() {
                out.push(c);
            }
        }
        Ok(out)
    }

    /// The members the rows of `t` lead to in the columns `cols`, for `asked` filter contexts. `None`: by more
    /// ways than one, or lists that cost more than asking each context.
    pub(super) fn members(
        &mut self,
        base: &FCtx,
        t: TabId,
        cols: &[ColId],
        asked: usize,
    ) -> Out<Option<Arc<Vec<Fan>>>> {
        let known = self.eng.led_members(base, t, cols, false)?;
        Ok(match known {
            None if asked > FEW_CELLS.get() => self.eng.led_members(base, t, cols, true)?,
            known => known,
        })
    }

    /// [`Run::reached`] where a list of values filters `t` by more ways than one: a row may be let in by one value on one way and
    /// by another on the other, so that the list is not taken value by value. `None`: no list does.
    pub(super) fn lists_whole(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Option<Reached>> {
        let lists = self.lists_reaching(f, t)?;
        if lists.is_empty() {
            return Ok(None);
        }
        let several = self.several(f, t)?;
        if !lists.iter().any(|(l, _)| several.contains(&l.col)) {
            return Ok(None);
        }
        let base = f.ctx.base.child();
        match self.members(&base, t, &several, f.n)? {
            Some(_) => Ok(None),
            None => Ok(Some(self.asked_apart(f, t)?)),
        }
    }

    /// The rows of `t` that each row of `f` sees, its filters that depend on the row too: a row of `t` once for
    /// each, however many of its members let it in; `among`: of these rows alone, in their order. More pairs than `most`: refused, unless `f` has one row.
    pub(super) fn reached(
        &mut self,
        f: &Rc<Frame>,
        t: TabId,
        most: usize,
        among: Option<&[u32]>,
    ) -> Out<Reached> {
        let ctx = Rc::clone(&f.ctx);
        // (one row is dealt with in no parts)
        let most = if f.n > 1 { most } else { MAX_PAIRS };
        let several = self.several(f, t)?;
        let fans = match several.is_empty() {
            true => None,
            false if each_apart() => return self.asked_apart(f, t),
            false => match self.members(&ctx.base, t, &several, f.n)? {
                Some(fans) => Some(fans),
                None => return self.asked_apart(f, t),
            },
        };
        let (n, rows) = match (self.visible(f, t)?, among) {
            (seen, None) => seen,
            // (both in the order of the table)
            ((n, rows), Some(asked)) => {
                let there = |r: &&u32| match &rows {
                    None => (**r as usize) < n,
                    Some(rows) => rows.binary_search(r).is_ok(),
                };
                let few: Vec<u32> = asked.iter().filter(there).copied().collect();
                (few.len(), Some(Arc::new(few)))
            }
        };
        let mut left = Side {
            n,
            of: None,
            keys: Vec::new(),
        };
        let mut right = Side {
            n: f.n,
            of: None,
            keys: Vec::new(),
        };
        let by = self.reaching(f, t)?;
        for (c, codes) in &by {
            if let Some(lut) = self.led(&ctx.base, t, *c)? {
                left.keys.push(self.led_at(&lut, *c, &rows)?);
                right.keys.push(Arc::clone(codes));
            }
        }
        // the columns only compared with a value: the code of each entry's member
        let listed = self.lists_reaching(f, t)?;
        let tested = ctx.when.iter().map(|w| (w.col, false));
        let lists = listed.iter().map(|(l, _)| (l.col, of_rows(&ctx, l)));
        let tested: Vec<(ColId, bool)> = tested.chain(lists).collect();
        let mut met: Vec<(ColId, Codes)> = Vec::new();
        for fan in fans.iter().flat_map(|f| f.iter()) {
            self.bridge(
                (fan, most),
                &by,
                &tested,
                &rows,
                (&mut left, &mut right),
                &mut met,
            )?;
        }
        let (mut row, mut cell): (Map, Map) = match right.keys.is_empty() && right.n == 1 {
            true => (None, Some(Arc::new(vec![0u32; left.n]))),
            false => {
                let (a, b) = self.joined_to((left.n, left.keys), (right.n, right.keys), most)?;
                (Some(Arc::new(a)), Some(Arc::new(b)))
            }
        };
        cell = through(&right.of, &cell);
        let mut again = false;
        for i in self.tests_on(f, t)? {
            let Some(w) = ctx.when.get(i) else { continue };
            let own = match met.iter().find(|(c, _)| *c == w.col) {
                Some((_, codes)) => {
                    again = true;
                    self.moved(codes, &row)?
                }
                None => {
                    let Some(lut) = self.led(&ctx.base, t, w.col)? else {
                        return refuse("a column that rows lead to in no known way");
                    };
                    let own = self.led_at(&lut, w.col, &rows)?;
                    let own = self.moved(&own, &left.of)?;
                    self.moved(&own, &row)?
                }
            };
            // (numbers within limits: compared as such, not one value after the other)
            if let Some(xs) = self.numbers_of_codes(w.col)?
                && let Some(limits) = self.limits(&[w], f)?
            {
                let k = own.len();
                self.step(k, k.saturating_mul(4))?;
                let within = |i: usize| {
                    let x = own.get(i).and_then(|c| xs.get(*c as usize)).copied();
                    match (x, limits.get(place(&cell, i))) {
                        (Some(x), Some((a, b))) => (x >= *a) & (x <= *b),
                        _ => false,
                    }
                };
                let part = |t: usize| -> Vec<u32> {
                    let from = t.saturating_mul(TASK.get());
                    let to = from.saturating_add(TASK.get()).min(k);
                    (from..to).filter(|i| within(*i)).map(row_number).collect()
                };
                let parts = k.div_ceil(TASK.get());
                let kept = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
                let picked = Some(Arc::new(pool::joined(kept)));
                row = through(&row, &picked);
                cell = through(&cell, &picked);
                continue;
            }
            // (rows may lead to a blank that is not one of the column's values: a role hides that member)
            let hidden = match self.holds_blank(w.col)? {
                true => None,
                false => Some(Arc::clone(&own)),
            };
            let own = Column::of(Data::Coded(self.dict(w.col)?, own));
            let to = through(&self.map(f, &w.at)?, &cell);
            let with = self.at(&w.value, &to)?;
            let k = cell.as_ref().map_or(0, |c| c.len());
            // (a value that cannot be compared is the filter's error already: such a row sees nothing)
            let mut kept = self.applied(&[&own, &with], &w.test, k)?.split().0;
            if let Some(codes) = hidden {
                kept = built(k, |i| match codes.get(i) {
                    Some(0) => Ok(V::Bool(false)),
                    _ => kept.read(i).map(std::borrow::Cow::into_owned),
                });
            }
            let (picked, _) = self.kept(&kept, k)?;
            row = match (&row, &picked) {
                (None, p) => p.clone().or_else(|| Some(Arc::new(pool::table(k, row_number)))),
                (r, p) => through(r, p),
            };
            cell = through(&cell, &picked);
        }
        for (l, of) in listed {
            let own = match met.iter().find(|(c, _)| *c == l.col) {
                Some((_, codes)) => {
                    again = true;
                    self.moved(codes, &row)?
                }
                None => {
                    let Some(lut) = self.led(&ctx.base, t, l.col)? else {
                        return refuse("a column that rows lead to in no known way");
                    };
                    let own = self.led_at(&lut, l.col, &rows)?;
                    let own = self.moved(&own, &left.of)?;
                    self.moved(&own, &row)?
                }
            };
            let blank = of_rows(&ctx, &l) || self.holds_blank(l.col)?;
            let k = own.len();
            self.step(k, k)?;
            let (l, cells) = (l.as_ref(), &cell);
            let kept = pool::table(k, |i| {
                let code = own.get(i).copied().filter(|c| *c != 0 || blank);
                l.holds(of.get(place(cells, i)).copied(), code)
            });
            let (picked, _) = self.kept(&Column::of(Data::Flags(Arc::new(kept))), k)?;
            row = match (&row, &picked) {
                (None, p) => p.clone().or_else(|| Some(Arc::new(pool::table(k, row_number)))),
                (r, p) => through(r, p),
            };
            cell = through(&cell, &picked);
        }
        row = through(&left.of, &row);
        if again {
            // (two members of a row that a condition both keeps let it in once)
            let k = cell.as_ref().map_or(0, |c| c.len());
            let parts: Vec<_> = row
                .iter()
                .chain(cell.iter())
                .map(|p| (Arc::clone(p), 0))
                .collect();
            self.step(k.saturating_mul(2), k.saturating_mul(8))?;
            let first = Some(Arc::new(self.combined(k, &parts)?.first));
            (row, cell) = (through(&row, &first), through(&cell, &first));
        }
        if let Some(b) = self.blind(f, t)? {
            let k = cell.as_ref().map_or(0, |c| c.len());
            let seen = built(k, |i| Ok(V::Bool(b.get(place(&cell, i)) != Some(&true))));
            let (picked, _) = self.kept(&seen, k)?;
            (row, cell) = (through(&row, &picked), through(&cell, &picked));
        }
        Ok(Reached {
            n: cell.as_ref().map_or(0, |c| c.len()),
            rows: through(&rows, &row),
            cell,
        })
    }

    /// Adds to the two sides of the join the members of one way: the rows of the table repeated for each member
    /// that some cell asks for, or the cells for each list their member is in, whichever makes fewer.
    fn bridge(
        &mut self,
        (fan, most): (&Fan, usize),
        by: &[(ColId, Codes)],
        tested: &[(ColId, bool)],
        rows: &Map,
        (left, right): (&mut Side, &mut Side),
        met: &mut Vec<(ColId, Codes)>,
    ) -> Out<()> {
        // where the columns with a value for each cell are in a member, and those codes
        let mut at = Vec::new();
        let mut asked: Vec<Codes> = Vec::new();
        for (i, c) in fan.cols().iter().enumerate() {
            if let Some((_, codes)) = by.iter().find(|(b, _)| b == c) {
                at.push(i);
                asked.push(self.moved(codes, &right.of)?);
            }
        }
        // the different members asked for, and the one of each cell
        let parts: Vec<_> = asked.iter().map(|k| (Arc::clone(k), 0)).collect();
        self.step(
            right.n.saturating_mul(parts.len().max(1)),
            right.n.saturating_mul(8),
        )?;
        let g = self.combined(right.n, &parts)?;
        let mut numbers: HashMap<Vec<u32>, u32> = HashMap::with_capacity(g.first.len());
        for (k, r) in g.first.iter().enumerate().looking() {
            let codes = asked.iter().map(|a| a.get(*r as usize).copied().unwrap_or(0));
            numbers.insert(codes.collect(), row_number(k));
        }
        // the members of each class that are asked for, with those numbers
        let classes = fan.classes();
        let (mut from, mut own, mut keys) = (vec![0u32], Vec::new(), Vec::new());
        let mut number: Vec<Option<Option<u32>>> = vec![None; fan.members()];
        let mut told = Vec::with_capacity(at.len());
        self.step(fan.listed(), fan.listed().saturating_mul(8))?;
        // (a condition lets in the blank row of a table only where a blank is one of the column's values)
        let mut without: Vec<usize> = Vec::new();
        for (i, c) in fan.cols().iter().enumerate() {
            // (what rows let in is judged with them)
            let mut on = tested.iter().filter(|(t, _)| t == c).map(|(_, rows)| rows);
            if on.next().is_some_and(|rows| !rows) && on.all(|rows| !rows) && !self.holds_blank(*c)? {
                without.push(i);
            }
        }
        for class in 0..classes {
            for m in fan.list(class) {
                let k = match number.get(*m as usize).copied().flatten() {
                    Some(k) => k,
                    None => {
                        let member = fan.member(*m);
                        told.clear();
                        told.extend(at.iter().map(|i| member.get(*i).copied().unwrap_or(NONE)));
                        let held = without.iter().all(|i| member.get(*i) != Some(&0));
                        let k = numbers.get(&told).copied().filter(|_| held);
                        if let Some(slot) = number.get_mut(*m as usize) {
                            *slot = Some(k);
                        }
                        k
                    }
                };
                if let Some(k) = k {
                    own.push(*m);
                    keys.push(k);
                }
            }
            from.push(row_number(own.len()));
        }
        let lists: Lists = (from, keys);
        // the class of each row of the table
        let codes = self.row_codes(fan.reads())?;
        let codes = self.moved(&codes, &through(rows, &left.of))?;
        self.step(left.n, left.n.saturating_mul(4))?;
        let class = match fan.classes_of_codes() {
            Some(map) => gathered(map, &codes),
            None => codes.to_vec(),
        };
        let listed = |c: u32| list(&lists, c as usize).len();
        let by_row = class.iter().fold(0usize, |s, c| s.saturating_add(listed(*c)));
        // the classes each member asked for is in
        let mut of_class: Vec<u32> = Vec::with_capacity(lists.1.len());
        for c in 0..classes {
            of_class.extend(std::iter::repeat_n(row_number(c), list(&lists, c).len()));
        }
        let asked = g.first.len();
        let inverse = super::lists(&Some(Arc::new(lists.1.clone())), lists.1.len(), asked);
        let wanted = |k: &u32| match asked {
            1 => lists.1.len(),
            _ => list(&inverse, *k as usize).len(),
        };
        let by_cell = g.of.iter().fold(0usize, |s, k| s.saturating_add(wanted(k)));
        let compared = fan.cols().iter().any(|c| tested.iter().any(|(t, _)| t == c));
        let way = asked_way().unwrap_or(match by_row <= by_cell {
            true => Way::ByRow,
            false => Way::ByCell,
        });
        if compared || way == Way::ByRow {
            if by_row > most {
                return refuse(TOO_MANY);
            }
            self.step(by_row, by_row.saturating_mul(12))?;
            // (the places in the lists, which give the number and the member)
            let places: Vec<u32> = pool::table(lists.1.len(), row_number);
            let places: Lists = (lists.0.clone(), places);
            let (rows, to) = repeated(left.n, |i| list(&places, class.get(i).map_or(0, |c| *c as usize)));
            for (_, codes) in met.iter_mut() {
                *codes = Arc::new(gathered(codes, &rows));
            }
            left.pick(rows);
            left.keys.push(Arc::new(gathered(&lists.1, &to)));
            right.keys.push(Arc::new(g.of));
            for (i, c) in fan
                .cols()
                .iter()
                .enumerate()
                .filter(|(_, c)| tested.iter().any(|(t, _)| t == *c))
            {
                let code = |m: &u32| fan.member(*m).get(i).copied().unwrap_or(0);
                let codes: Vec<u32> = own.iter().map(code).collect();
                met.push((*c, Arc::new(gathered(&codes, &to))));
            }
            return Ok(());
        }
        if by_cell > most {
            return refuse(TOO_MANY);
        }
        self.step(by_cell, by_cell.saturating_mul(12))?;
        let (cells, to) = repeated(right.n, |i| {
            list(&inverse, g.of.get(i).map_or(0, |k| *k as usize))
        });
        right.pick(cells);
        right.keys.push(Arc::new(gathered(&of_class, &to)));
        left.keys.push(Arc::new(class));
        Ok(())
    }

    /// The filter context of row `i` of `f` as the evaluator holds one; `None`: it sees nothing of `t`.
    fn context_of(&mut self, f: &Rc<Frame>, i: usize, t: TabId) -> Out<Option<FCtx>> {
        let ctx = Rc::clone(&f.ctx);
        let reach = self.eng.reach(&ctx.base, t)?;
        let mut fc = ctx.base.child();
        for b in ctx.telling(self.eng, t, &reach) {
            let r = place(&self.map(f, &b.at)?, i);
            if b.none.as_ref().is_some_and(|n| n.get(r) == Some(&true)) {
                let home = self.eng.col_table(b.col)?;
                if home == t || reach.get(home) == Some(&true) {
                    return Ok(None);
                }
                continue;
            }
            fc.filters.push(Filter {
                table: self.eng.col_table(b.col)?,
                cols: Arc::new(vec![b.col]),
                kind: FKind::Code(b.codes.get(r).copied().unwrap_or(0)),
            });
        }
        for w in &ctx.when {
            let r = place(&self.map(f, &w.at)?, i);
            fc.filters.push(self.values_kept(w, r)?);
        }
        for (l, of) in self.lists_reaching(f, t)? {
            let codes: Vec<u32> = l.codes(of.get(i).map_or(usize::MAX, |k| *k as usize)).collect();
            fc.filters.push(self.eng.codes_filter(l.col, &codes)?);
        }
        Ok(Some(fc))
    }

    /// The condition `w` for the row `r` of the frame it is of, as the values it keeps.
    pub(super) fn values_kept(&mut self, w: &When, r: usize) -> Out<Filter> {
        let with = Column::constant(w.value.get(r).into_owned());
        let d = self.dict(w.col)?;
        let n = d.len();
        let kept = self.applied(&[d.all(), &with], &w.test, n)?.split().0;
        let (kept, _) = self.kept(&kept, n)?;
        let mut allowed = vec![kept.is_none(); n];
        for k in kept.iter().flat_map(|k| k.iter()) {
            if let Some(a) = allowed.get_mut(*k as usize) {
                *a = true;
            }
        }
        if !self.holds_blank(w.col)?
            && let Some(blank) = allowed.first_mut()
        {
            *blank = false;
        }
        Ok(Filter {
            table: self.eng.col_table(w.col)?,
            cols: Arc::new(vec![w.col]),
            kind: FKind::Codes(Arc::new(allowed)),
        })
    }

    /// `agg(c)` in each row of `f` where its conditions compare with few different values: each is a filter of a
    /// grouped scan of its own, whatever the aggregation and however many members rows lead to. `None`: they are more
    /// than `most`.
    pub(super) fn aggregated_by_value(
        &mut self,
        agg: Agg,
        c: ColId,
        f: &Rc<Frame>,
        most: usize,
    ) -> Out<Option<Column>> {
        let ctx = Rc::clone(&f.ctx);
        let t = self.eng.col_table(c)?;
        let tests = self.tests_on(f, t)?;
        // (some of the rows tell nearly always that the values are more, without a look at the others)
        if f.n > SOME.saturating_mul(4) {
            let each = f.n.div_ceil(SOME);
            let some: Vec<u32> = (0..f.n).step_by(each).map(row_number).collect();
            let mut parts: Vec<(Codes, usize)> = Vec::new();
            for w in tests.iter().filter_map(|i| ctx.when.get(*i)) {
                let map = self.map(f, &w.at)?;
                let at = Some(Arc::new(
                    some.iter()
                        .map(|i| row_number(place(&map, *i as usize)))
                        .collect(),
                ));
                let v = self.at(&w.value, &at)?;
                parts.extend(self.numbers_told(&v, some.len())?);
            }
            if combined(some.len(), &parts).first.len() > most {
                return Ok(None);
            }
        }
        let mut parts: Vec<(Codes, usize)> = Vec::new();
        for w in tests.iter().filter_map(|i| ctx.when.get(*i)) {
            let map = self.map(f, &w.at)?;
            let v = self.at(&w.value, &map)?;
            if v.fails() {
                return Ok(None);
            }
            // (a value of its own for each row: `numbers` gives none for a constant)
            parts.extend(self.numbers_told(&v, f.n)?);
        }
        self.step(f.n.saturating_mul(parts.len().max(1)), f.n.saturating_mul(8))?;
        let g = self.combined(f.n, &parts)?;
        if g.first.len() > most {
            return Ok(None);
        }
        let rows = super::lists(&Some(Arc::new(g.of.clone())), f.n, g.first.len());
        let (mut at, mut made) = (vec![0u32; f.n], Vec::with_capacity(f.n));
        for (k, first) in g.first.iter().enumerate().looking() {
            let mut base = ctx.base.child();
            for w in tests.iter().filter_map(|i| ctx.when.get(*i)) {
                let r = place(&self.map(f, &w.at)?, *first as usize);
                base.filters.push(self.values_kept(w, r)?);
            }
            let own = list(&rows, k).to_vec();
            for r in &own {
                if let Some(slot) = at.get_mut(*r as usize) {
                    *slot = row_number(made.len());
                }
                made.push(V::Blank);
            }
            let mut under = ctx.child();
            (under.base, under.when) = (base, Vec::new());
            let n = own.len();
            let up = Some((Rc::clone(f), Some(Arc::new(own))));
            let v = self.aggregated(agg, c, &Frame::new(n, up, Rc::new(under)))?;
            if v.fails() {
                return Ok(None);
            }
            let from = made.len().saturating_sub(n);
            for (i, slot) in made.iter_mut().skip(from).enumerate() {
                *slot = v.get(i).into_owned();
            }
        }
        let made = built(f.n, |i| {
            let r = at.get(i).map_or(usize::MAX, |r| *r as usize);
            Ok(made.get(r).cloned().unwrap_or(V::Blank))
        });
        Ok(Some(made))
    }

    /// [`Run::reached`], each row of `f` asked of the store by its own filters.
    fn asked_apart(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Reached> {
        let (mut rows, mut cell) = (Vec::new(), Vec::new());
        for i in (0..f.n).looking() {
            let Some(fc) = self.context_of(f, i, t)? else {
                continue;
            };
            let own = self.eng.visible_rows(&fc, t)?;
            if f.n > 1 && rows.len().saturating_add(own.len()) > self.most {
                return refuse(TOO_MANY);
            }
            self.step(own.len(), own.len().saturating_mul(8))?;
            cell.extend(std::iter::repeat_n(row_number(i), own.len()));
            rows.extend(own);
        }
        Ok(Reached {
            n: rows.len(),
            rows: Some(Arc::new(rows)),
            cell: Some(Arc::new(cell)),
        })
    }

    /// The scan that gives `agg(c)` for `asked` combinations of codes that rows lead to several of, by the lists of
    /// members however long, unless the combinations are few. `None`: each is to be asked.
    pub(super) fn aggregated_together(
        &mut self,
        (agg, c): (Agg, ColId),
        base: &FCtx,
        cols: &[ColId],
        asked: usize,
    ) -> Out<Option<VecPlan>> {
        if asked <= FEW_CELLS.get() {
            return Ok(None);
        }
        Ok(self.eng.fanned_agg((agg, c), base, cols)?)
    }

    /// Whether `t` has a blank row that some row of `f` may see. Knowing that it has one takes the keys of the tables that lead to
    /// it: a DirectQuery source is asked for them where a row would see it alone.
    pub(super) fn may_see_blank(&mut self, f: &Rc<Frame>, t: TabId) -> Out<bool> {
        let known = self.eng.tabs.get(t).is_none_or(|t| t.blank_row.is_some());
        if !known && !self.eng.all_imported() {
            match self.sees_blank(f, t) {
                Ok(seen) if !seen.contains(&true) => return Ok(false),
                Ok(_) | Err(Stop::Refused(_)) => {}
                Err(e) => return Err(e),
            }
        }
        Ok(self.eng.has_blank_row(t)?)
    }

    /// Which rows of `f` see the blank row of `t`, that the unmatched rows of other tables lead to.
    pub(super) fn sees_blank(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Vec<bool>> {
        if let Some(led) = self.led_by_rows(f, t)? {
            return self.sees_blank(&led, t);
        }
        let ctx = Rc::clone(&f.ctx);
        let reach = self.eng.reach(&ctx.base, t)?;
        if ctx
            .rowed
            .iter()
            .any(|r| r.table == t || reach.get(r.table) == Some(&true))
        {
            return refuse("the blank row of a table under rows as a filter");
        }
        let several = self.several(f, t)?;
        let fans = match several.is_empty() {
            true => None,
            false => match self.members(&ctx.base, t, &several, f.n)? {
                Some(fans) => Some(fans),
                None => {
                    let mut out = Vec::with_capacity(f.n);
                    for i in (0..f.n).looking() {
                        out.push(match self.context_of(f, i, t)? {
                            Some(fc) => (self.eng.mask(&fc, t)?).is_none_or(|m| m.last() == Some(&true)),
                            None => false,
                        });
                    }
                    return Ok(out);
                }
            },
        };
        let base = (self.eng.mask(&ctx.base, t)?).is_none_or(|m| m.last() == Some(&true));
        let mut out = vec![base; f.n];
        if !base {
            return Ok(out);
        }
        let by = self.reaching(f, t)?;
        for (_, codes) in by.iter().filter(|(c, _)| !several.contains(c)) {
            for (o, k) in out.iter_mut().zip(codes.iter()) {
                *o &= *k == 0;
            }
        }
        let tests = self.tests_on(f, t)?;
        let tests: Vec<&When> = tests.iter().filter_map(|i| ctx.when.get(*i)).collect();
        let all = Some(Arc::new(pool::table(f.n, row_number)));
        for w in tests.iter().filter(|w| !several.contains(&w.col)) {
            let holds = self.holds_blank(w.col)?;
            let blank = Column::constant(V::Blank);
            let kept = self.judged(w, &blank, f, &all)?;
            for (o, k) in out.iter_mut().zip(kept) {
                *o &= k && holds;
            }
        }
        // (a list lets it in where it has the blank)
        let listed = self.lists_reaching(f, t)?;
        for (l, of) in listed.iter().filter(|(l, _)| !several.contains(&l.col)) {
            let holds = of_rows(&ctx, l) || self.holds_blank(l.col)?;
            for (o, k) in out.iter_mut().zip(of.iter()) {
                *o &= holds && l.holds(Some(*k), Some(0));
            }
        }
        for fan in fans.iter().flat_map(|f| f.iter()) {
            let mut lists_of = Vec::new();
            for (i, c) in fan.cols().iter().enumerate() {
                for (l, of) in listed.iter().filter(|(l, _)| l.col == *c) {
                    lists_of.push((i, l, of, self.ordered(l.col)?.1));
                }
            }
            let at: Vec<(usize, &Codes)> = (fan.cols().iter().enumerate())
                .filter_map(|(i, c)| Some((i, &by.iter().find(|(b, _)| b == c)?.1)))
                .collect();
            let tests: Vec<(usize, &When)> = (fan.cols().iter().enumerate())
                .flat_map(|(i, c)| tests.iter().filter(move |w| w.col == *c).map(move |w| (i, *w)))
                .collect();
            let mut members: HashMap<Vec<u32>, Vec<u32>> = HashMap::new();
            for m in fan.blank() {
                let member = fan.member(*m);
                let code = |i: &usize| member.get(*i).copied().unwrap_or(NONE);
                let mut held = true;
                for (i, w) in &tests {
                    held &= code(i) != 0 || self.holds_blank(w.col)?;
                }
                for (i, l, ..) in &lists_of {
                    held &= code(i) != 0 || of_rows(&ctx, l) || self.holds_blank(l.col)?;
                }
                if held {
                    let key = at.iter().map(|(i, _)| code(i)).collect();
                    members.entry(key).or_default().push(*m);
                }
            }
            // the cells that see it so far, with each member it is under
            let own = |i: usize| -> &[u32] {
                let key: Vec<u32> = at.iter().map(|(_, k)| k.get(i).copied().unwrap_or(0)).collect();
                match out.get(i) {
                    Some(true) => members.get(&key).map_or(&[], Vec::as_slice),
                    _ => &[],
                }
            };
            let (cells, under) = repeated(f.n, own);
            self.step(cells.len(), cells.len().saturating_mul(8))?;
            let mut kept = vec![true; cells.len()];
            for (i, l, of, ..) in &lists_of {
                for ((k, c), m) in kept.iter_mut().zip(&cells).zip(&under) {
                    *k &= l.holds(of.get(*c as usize).copied(), fan.member(*m).get(*i).copied());
                }
            }
            let cells = Some(Arc::new(cells));
            for (i, w) in &tests {
                let code = |m: &u32| fan.member(*m).get(*i).copied().unwrap_or(0);
                let codes = Arc::new(under.iter().map(code).collect());
                let own = Column::of(Data::Coded(self.dict(w.col)?, codes));
                for (a, b) in kept.iter_mut().zip(self.judged(w, &own, f, &cells)?) {
                    *a &= b;
                }
            }
            out = vec![false; f.n];
            for (c, _) in cells
                .iter()
                .flat_map(|c| c.iter())
                .zip(kept)
                .filter(|(_, k)| *k)
                .looking()
            {
                if let Some(o) = out.get_mut(*c as usize) {
                    *o = true;
                }
            }
        }
        if let Some(b) = self.blind(f, t)? {
            out.iter_mut().zip(b).for_each(|(o, b)| *o &= !b);
        }
        Ok(out)
    }

    /// The conditions of the context of `f` that filter `t`, by their places.
    pub(super) fn tests_on(&mut self, f: &Rc<Frame>, t: TabId) -> Out<Vec<usize>> {
        self.not_across(f, t)?;
        let ctx = Rc::clone(&f.ctx);
        let reach = self.eng.reach(&ctx.base, t)?;
        let mut out = Vec::new();
        for (i, w) in ctx.when.iter().enumerate() {
            let home = self.eng.col_table(w.col)?;
            if home == t || reach.get(home) == Some(&true) {
                out.push(i);
            }
        }
        Ok(out)
    }

    /// Whether the values `own` meet the condition `w` in each of the rows `cells` of `f`.
    fn judged(&mut self, w: &When, own: &Column, f: &Rc<Frame>, cells: &Map) -> Out<Vec<bool>> {
        let n = cells.as_ref().map_or(f.n, |c| c.len());
        let to = through(&self.map(f, &w.at)?, cells);
        let with = self.at(&w.value, &to)?;
        let kept = self.applied(&[own, &with], &w.test, n)?.split().0;
        let (kept, _) = self.kept(&kept, n)?;
        let mut out = vec![kept.is_none(); n];
        for i in kept.iter().flat_map(|k| k.iter()) {
            if let Some(o) = out.get_mut(*i as usize) {
                *o = true;
            }
        }
        Ok(out)
    }

    /// The code of `c` in the row that each of the rows `rows` of `t` leads to, one relationship after the
    /// other, as `RELATED` reads it: the way `base` leaves usable, where filters have several. `None`: it leaves none.
    pub(super) fn related(&mut self, base: &FCtx, t: TabId, c: ColId, rows: &Map) -> Out<Option<Codes>> {
        if let Some(lut) = self.led(base, t, c)? {
            return Ok(Some(self.led_at(&lut, c, rows)?));
        }
        let home = self.eng.col_table(c)?;
        let path = self.eng.expanded_in(base, t);
        let Some(hops) = super::super::super::hops_to(&path, home) else {
            return Ok(None);
        };
        // the row reached so far, `NONE` past an unmatched key
        let n = match rows {
            Some(r) => r.len(),
            None => self.eng.rows(t)?,
        };
        let mut at: Vec<u32> = pool::table(n, |i| row_number(place(rows, i)));
        for r in hops {
            let Some((from, to)) = self.eng.rels.get(r).map(|r| (r.from, r.to)) else {
                return refuse("a relationship that is not there");
            };
            let own = self.row_codes(from)?;
            let keys = self.eng.rel_map(r, true)?;
            let Some(first) = self.eng.col(to)?.rows_of_codes() else {
                return refuse("a key whose rows are not known");
            };
            self.step(n, n.saturating_mul(4))?;
            at = pool::table(n, |i| {
                let row = at.get(i).copied().filter(|r| *r != NONE);
                let key = row
                    .and_then(|r| own.get(r as usize))
                    .and_then(|k| keys.get(*k as usize));
                let key = key.copied().filter(|k| *k != NONE);
                key.and_then(|k| first.get(k as usize).copied()).unwrap_or(NONE)
            });
        }
        let codes = self.row_codes(c)?;
        Ok(Some(Arc::new(gathered(&codes, &at))))
    }
}
