//! Groups that the memory of a query does not hold together, by parts (`docs/dev/batch-evaluation.md`, "Groups past memory"): each
//! part has the groups of a range of the values of one of their columns, as if a filter that nothing shows were on it, and what is
//! asked of the groups is made of each part in turn: the rows a condition keeps, the first ones, one value for each group.
//! What was made of a part is let go before the next one. The first cells alone of one grouping, or the rows shown of an answer,
//! go by ranges (`preview_eval_batch_ranges.rs`): neither goes on within a part of the other.
//!
//! Role: group dax-expression partition

use std::cell::RefCell;

use super::super::super::super::store::ColData;
use super::super::super::mem::Charge;
use super::*;

/// Parts that a grouping is cut into at most.
const MOST_PARTS: usize = 1 << 10;
/// Parts that one which does not fit is cut into at most.
const MOST_CUT: usize = 64;
/// Rows of the largest table up to which what parts do not answer is asked by halves of the cells: some tens of readings, a second
/// at most. Beyond, the refusal is told at once.
const HALVED: usize = 1 << 20;
/// Times in a row that smaller parts may need no less than the ones before: it is not the groups that take the room.
const MOST_IN_VAIN: usize = 2;

/// Bytes that a value of a group takes while it is made: its state in a scan, then itself.
const VALUE_MADE: usize = 40;

/// The codes `from..to` of a column that has `of`.
#[derive(Clone, Copy)]
pub(super) struct Side {
    col: ColId,
    from: u32,
    to: u32,
    of: u32,
}

/// Some of the groups: those whose values are among these codes of each column.
pub(super) type Region = Vec<Side>;

/// A column of the model, and the code each row of an answer has in it.
type Coded = (Arc<ColData>, Codes);

/// The columns of a grouping, each by its place in a table made of it, and the filters its combinations are listed under.
type ListedAs = (Vec<(usize, ColId)>, FCtx);

/// What a part makes.
enum Made {
    Rows(Rel),
    Wrong(Wrong),
}

/// `region` in some `parts` of about as many values, by the first of its columns that has several; `None`: one group.
fn cut(region: &Region, parts: usize) -> Option<Vec<Region>> {
    let at = region.iter().position(|s| s.to.saturating_sub(s.from) > 1)?;
    let side = *region.get(at)?;
    let count = side.to.saturating_sub(side.from);
    let parts = u32::try_from(parts).unwrap_or(u32::MAX).clamp(2, count.max(2));
    let place = |k: u32| {
        let part = u64::from(count).saturating_mul(u64::from(k)) / u64::from(parts);
        side.from.saturating_add(u32::try_from(part).unwrap_or(count))
    };
    let of = |k: u32| {
        let mut part = region.clone();
        if let Some(s) = part.get_mut(at) {
            (s.from, s.to) = (place(k), place(k.saturating_add(1)));
        }
        part
    };
    Some((0..parts).map(of).collect())
}

/// Whether there was no room for what `made` asked.
fn no_room<R>(made: &Out<R>) -> bool {
    matches!(made, Err(Stop::Failed(e)) if super::super::wants_memory(e))
}

/// Whether `made` was refused for more groups than are listed at once.
fn listed_too_many<R>(made: &Out<R>) -> bool {
    matches!(made, Err(Stop::Failed(Fail::Unsupported(why))) if why.ends_with(super::super::super::CANDIDATES_CAP))
}

impl Run<'_, '_, '_> {
    /// Whether what is asked in the frame `f` may be made by ranges of its groups: nothing around does so.
    pub(super) fn goes_by_regions(&self, f: &Frame) -> bool {
        !self.in_ranges && !self.in_regions && f.n == 1 && !self.eng.tabs.iter().any(|t| t.hidden_blank)
    }

    /// Whether parts may make what `made` was refused: for want of room, or for more groups than are listed at once where rows hold
    /// them all.
    fn parts_may<R>(&self, made: &Out<R>) -> bool {
        no_room(made) || self.eng.mem.many > 0 && listed_too_many(made)
    }

    /// Whether the rows of `t` are those of its parts by ranges of the values of a column of a grouping, one after the other:
    /// nothing is read to know. The first rows of a table are not those of its parts: [`Run::table_by_regions`] takes them.
    pub(super) fn has_regions(&mut self, t: &T, depth: usize) -> bool {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return false;
        };
        match t {
            T::Top(k, src, own, keys) if depth == 0 => {
                let read = keys.iter().map(|(x, _)| x).chain([k.as_ref()]);
                self.has_regions(src, d) && !self.goes_back_to(*own, read)
            }
            T::Filter(src, own, xs) | T::Select(src, own, _, xs) => {
                self.has_regions(src, d) && !self.goes_back_to(*own, xs)
            }
            T::Calc(_, t) | T::Let(_, t) => self.has_regions(t, d),
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(Held::Later(at, t, _)) => at.n == 1 && self.has_regions(&t, d),
                _ => false,
            },
            _ => !self.grouped_on(t).is_empty(),
        }
    }

    /// Whether one of `xs`, read in the rows `own` of a table, goes back to all of these (`ALLSELECTED`): a part has not all of them.
    pub(super) fn goes_back_to<'x>(&mut self, own: Rows, xs: impl IntoIterator<Item = &'x X>) -> bool {
        let needs = self.outer(own, |r, n| {
            xs.into_iter().for_each(|x| r.needs_x(x, &HashSet::new(), n));
        });
        needs.shown
    }

    /// The columns of the model that tell apart the groups `t` lists; none: another table, or one whose rows depend on more than
    /// the rows that a filter on these columns leaves.
    fn grouped_on(&mut self, t: &T) -> Vec<ColId> {
        let (src, on) = match t {
            T::Values(c, _) => return vec![*c],
            T::Cells(c) if c.alone() => return c.groups.clone(),
            T::Distinct(src) => (src, None),
            T::First(src, on) => (src, Some(on)),
            T::Group(src, by, _, xs) if xs.is_empty() => (src, Some(by)),
            _ => return Vec::new(),
        };
        let (rows, made) = match src.as_ref() {
            T::Select(rows, own, false, xs) => (rows.as_ref(), Some((own, xs))),
            rows => (rows, None),
        };
        let mut home = rows;
        while let T::Filter(t, own, tests) = home {
            // (what a condition reads of the filters around would be read in a part)
            let needs = self.outer(*own, |r, n| {
                tests.iter().for_each(|x| r.needs_x(x, &HashSet::new(), n))
            });
            if !needs.none() {
                return Vec::new();
            }
            home = t;
        }
        let T::Model(home, _) = home else {
            return Vec::new();
        };
        let columns = self.eng.value_cols(*home);
        let of = |i: usize| match made {
            None => columns.get(i).copied(),
            Some((own, xs)) => match xs.get(i)? {
                X::Row(r, i) if r == own => columns.get(*i).copied(),
                X::Related(r, c) if r == own => Some(*c),
                _ => None,
            },
        };
        if let Some((own, xs)) = made {
            let needs = self.outer(*own, |r, n| {
                xs.iter().for_each(|x| r.needs_x(x, &HashSet::new(), n))
            });
            if !needs.none() {
                return Vec::new();
            }
        }
        match on {
            Some(on) => on.iter().filter_map(|i| of(*i)).collect(),
            None => (0..made.map_or(columns.len(), |(_, xs)| xs.len()))
                .filter_map(of)
                .collect(),
        }
    }

    /// The columns by whose values the rows of `t` are parted ([`Run::has_regions`]).
    fn parted_by(&mut self, t: &T, depth: usize) -> Vec<ColId> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return Vec::new();
        };
        match t {
            T::Top(_, t, ..) | T::Filter(t, ..) | T::Select(t, ..) | T::Calc(_, t) | T::Let(_, t) => {
                self.parted_by(t, d)
            }
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(Held::Later(_, t, _)) => self.parted_by(&t, d),
                _ => Vec::new(),
            },
            _ => self.grouped_on(t),
        }
    }

    /// The filters that leave the groups of `region` alone.
    pub(super) fn region_filters(&mut self, region: &Region) -> Out<Vec<Filter>> {
        let mut out = Vec::new();
        for s in region.iter().filter(|s| s.to.saturating_sub(s.from) < s.of) {
            let codes: Vec<u32> = (s.from..s.to).collect();
            out.push(self.eng.codes_filter(s.col, &codes)?);
        }
        Ok(out)
    }

    /// The table `t`, by ranges of its groups where they do not fit together.
    pub(super) fn table_by_regions(&mut self, t: &T, f: &Rc<Frame>) -> Out<Tables> {
        let kept = self.eng.mem.kept_so_far();
        let whole = self.all_together(f, |run| run.table(t, f))?;
        let short = match whole {
            Ok(made) => return Ok(made),
            Err(short) => short,
        };
        // (of the first rows of each part, the first so far alone are held)
        let first: RefCell<Option<(Rel, Charge)>> = RefCell::new(None);
        let part = |run: &mut Self, region: &Region| {
            let mut made = run.range_of(t, region, f)?;
            if let (T::Top(k, _, own, keys), None) = (t, &made.err) {
                let before = first.borrow().as_ref().map(|(rel, _)| rel.clone());
                if let Some(before) = before {
                    let both = run.one_after_another(&[before, made.rel])?;
                    made = run.topped(Tables::one(both), *own, (k, None), keys, f)?;
                }
                if made.err.is_none() {
                    let bytes = made
                        .rel
                        .cols
                        .iter()
                        .fold(0usize, |b, c| b.saturating_add(c.bytes()));
                    let held = run
                        .eng
                        .charge_bytes(&|| "the first rows so far".to_string(), bytes)?;
                    first.replace(Some((made.rel, held)));
                    return Ok(Made::Rows(Rel::none()));
                }
            }
            let t = made;
            Ok(
                match t
                    .err
                    .as_ref()
                    .and_then(|e| t.order.firsts(e, 1, |_| 0))
                    .and_then(|e| e.get(0).cloned())
                {
                    Some(e) => Made::Wrong(e),
                    None => Made::Rows(t.rel),
                },
            )
        };
        let parts = match self.regions_joined(t, self.eng.max_candidates, &part)? {
            None => return self.without_regions((short, kept), |run| run.table(t, f)),
            Some(Err(e)) => {
                return Ok(Tables {
                    err: Some(Errors::everywhere(e, 1)),
                    ..Tables::one(Rel::none())
                });
            }
            Some(Ok(all)) => Tables::one(all),
        };
        let made = match first.into_inner() {
            Some((rel, _)) => Tables::one(rel),
            None => parts,
        };
        let made = Tables::one(self.in_the_order_of_the_whole(t, made.rel, f)?);
        match t {
            // (the first rows come by their keys, those that tie as the whole has them)
            T::Top(k, _, own, keys) if made.rel.n > 0 => self.topped(made, *own, (k, None), keys, f),
            _ => Ok(made),
        }
    }

    /// `rel`, the rows of `t` made by parts, in the order that they have made together, which is that of the parts neither where a blank is
    /// among the values nor under a filter: the combinations of each table by their first row, its blank member last. Of a short
    /// answer alone ([`IN_ORDER`]): DAX promises none without `ORDER BY`. As they are where `rel` has not the columns of the grouping.
    fn in_the_order_of_the_whole(&mut self, t: &T, rel: Rel, f: &Rc<Frame>) -> Out<Rel> {
        if rel.n < 2 || rel.n > IN_ORDER.get() {
            return Ok(rel);
        }
        let Some((cols, fc)) = self.listed_as(t, f, 0)? else {
            return Ok(rel);
        };
        let mut tables: Vec<(TabId, Vec<Coded>)> = Vec::new();
        for (at, c) in cols {
            let codes = match rel.cols.get(at).map(|x| (&x.data, &x.err)) {
                Some((Data::Coded(Dict::Model(of, ..), codes), None)) if *of == c => Arc::clone(codes),
                _ => return Ok(rel),
            };
            let (home, one) = (self.eng.col_table(c)?, (self.eng.col(c)?, codes));
            match tables.iter_mut().find(|(t, _)| *t == home) {
                Some((_, all)) => all.push(one),
                None => tables.push((home, vec![one])),
            }
        }
        let mut places: Vec<Vec<u32>> = vec![Vec::with_capacity(tables.len()); rel.n];
        for (home, cols) in &tables {
            let firsts = self.first_rows_of(*home, cols, rel.n, &fc)?;
            for (own, first) in places.iter_mut().zip(firsts) {
                own.push(first);
            }
        }
        let mut order: Vec<u32> = (0..rel.n).map(row_number).collect();
        order.sort_by(|a, b| places.get(*a as usize).cmp(&places.get(*b as usize)));
        self.rel_at(&rel, &Some(Arc::new(order)))
    }

    /// The first row of `t` seen under `fc` that has the values each of `n` rows has in `cols`; past them all where none has.
    fn first_rows_of(&mut self, t: TabId, cols: &[Coded], n: usize, fc: &FCtx) -> Out<Vec<u32>> {
        let codes_of = |i: usize| -> Vec<u32> {
            let of = |(_, codes): &(_, Codes)| codes.get(i).copied().unwrap_or(0);
            cols.iter().map(of).collect()
        };
        let mut left: HashMap<Vec<u32>, u32> = (0..n).map(|i| (codes_of(i), u32::MAX)).collect();
        let own = self.eng.narrowed_to(fc, t, Narrowed::Own);
        let seen = self.eng.mask(own.as_ref().unwrap_or(fc), t)?;
        let rows = self.eng.rows(t)?;
        self.eng.tick_scan(rows)?;
        let (mut to_find, mut codes) = (left.len(), Vec::with_capacity(cols.len()));
        for row in 0..rows {
            if to_find == 0 {
                break;
            }
            if !seen.as_ref().is_none_or(|s| s.get(row) == Some(&true)) {
                continue;
            }
            codes.clear();
            codes.extend(cols.iter().map(|(d, _)| d.codes.get(row).unwrap_or(0)));
            if let Some(first) = left.get_mut(&codes).filter(|first| **first == u32::MAX) {
                *first = row_number(row);
                to_find = to_find.saturating_sub(1);
            }
        }
        let first = |i: usize| left.get(&codes_of(i)).copied().unwrap_or(u32::MAX);
        Ok((0..n).map(first).collect())
    }

    /// The columns of the grouping that `t` is made of, in its order, each by its place among those of `t`, and the filters under which its
    /// combinations are listed; `None`: one is not among them, or it is no grouping by columns of tables put together.
    fn listed_as(&mut self, t: &T, f: &Rc<Frame>, depth: usize) -> Out<Option<ListedAs>> {
        let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
            return Ok(None);
        };
        match t {
            T::Top(_, src, ..) | T::Filter(src, ..) | T::Select(src, _, true, _) => self.listed_as(src, f, d),
            T::Select(src, own, false, xs) => {
                let Some((cols, fc)) = self.listed_as(src, f, d)? else {
                    return Ok(None);
                };
                let now = |(at, c): (usize, ColId)| {
                    let same = |x: &X| matches!(x, X::Row(r, i) if r == own && *i == at);
                    Some((xs.iter().position(same)?, c))
                };
                let cols: Option<Vec<_>> = cols.into_iter().map(now).collect();
                Ok(cols.map(|cols| (cols, fc)))
            }
            T::Calc(c, src) => {
                let (inner, _) = self.calculated(c, f)?;
                self.listed_as(src, &inner, d)
            }
            T::Let(bs, src) => {
                self.bind(bs, f)?;
                self.listed_as(src, f, d)
            }
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(Held::Later(at, t, there)) => self.as_defined(&there, |r| r.listed_as(&t, &at, d)),
                _ => Ok(None),
            },
            T::Cells(c) if c.alone() => {
                let around = self.settled(f, 0)?;
                let base = self.cells_filters(&c.filters, &[], &around, f)?;
                Ok(base
                    .ok()
                    .map(|fc| (c.groups.iter().copied().enumerate().collect(), fc)))
            }
            T::Values(c, _) => Ok(Some((vec![(0, *c)], self.settled(f, 0)?))),
            _ => Ok(None),
        }
    }

    /// `x`, a count of the rows of `t` or an aggregation of a value of each, by ranges of its groups where they do not fit together.
    pub(super) fn value_by_regions(&mut self, x: &X, t: &T, f: &Rc<Frame>) -> Out<Column> {
        let kept = self.eng.mem.kept_so_far();
        let whole = self.all_together(f, |run| run.scalar(x, f))?;
        let short = match whole {
            Ok(made) => return Ok(made),
            Err(short) => short,
        };
        // (of each part its number of rows, or the value of each of these)
        let part = |run: &mut Self, region: &Region| {
            let made = run.range_of(t, region, f)?;
            let mut err = made.err.clone();
            let rel = match x {
                X::Iter(_, _, rows, body) => {
                    let needs = run.outer(*rows, |r, n| r.needs_x(body, &HashSet::new(), n));
                    let (inner, made) = run.opened(made, *rows, f, &needs)?;
                    let (c, own) = run.scalar(body, &inner)?.split();
                    err = either(err, own.and_then(|e| made.order.firsts(&e, 1, |_| 0)));
                    Rel {
                        n: made.rel.n,
                        cols: vec![c],
                        model: None,
                    }
                }
                _ => Rel {
                    n: 1,
                    cols: vec![Column::constant(V::Num(made.rel.n as f64))],
                    model: None,
                },
            };
            Ok(match err.and_then(|e| e.get(0).cloned()) {
                Some(e) => Made::Wrong(e),
                None => Made::Rows(rel),
            })
        };
        let all = match self.regions_joined(t, usize::MAX, &part)? {
            None => return self.without_regions((short, kept), |run| run.scalar(x, f)),
            Some(Err(e)) => return Ok(Column::failed(e, f.n)),
            Some(Ok(all)) => all,
        };
        let X::Iter(of, _, rows, _) = x else {
            let rows = (0..all.n).filter_map(|i| match all.cols.first()?.get(i).as_ref() {
                V::Num(x) => Some(*x),
                _ => None,
            });
            let rows: f64 = rows.sum();
            return Ok(Column::constant(if rows == 0.0 {
                V::Blank
            } else {
                V::Num(rows)
            }));
        };
        let c = all
            .cols
            .first()
            .cloned()
            .unwrap_or_else(|| Column::constant(V::Blank));
        let whole = self.whole.contains(rows);
        self.gathered_by((*of, whole), &c, (all.n, &Order::Same), &None, 1)
    }

    /// `ask` for all the groups together, no cell halved: the want of room, where there was none, for them to be parted.
    fn all_together<R>(
        &mut self,
        f: &Rc<Frame>,
        ask: impl FnOnce(&mut Self) -> Out<R>,
    ) -> Out<Result<R, Stop>> {
        let (had, before) = (self.holding(), self.trying());
        self.in_regions = true;
        self.eng.mem.many = 0;
        let made = ask(self);
        self.in_regions = false;
        if !self.parts_may(&made) {
            return made.map(Ok);
        }
        self.goes_one_by_one(TOO_MANY, f, before);
        self.let_go(had)?;
        self.eng.forget_results();
        made.map_or_else(|e| Ok(Err(e)), |made| Ok(Ok(made)))
    }

    /// `ask` where parts of the groups took no less room than all of them, its cells halved; `short`: what did not fit, of which
    /// nothing is held any more, but what there was when `kept` charges were kept.
    fn without_regions<R>(
        &mut self,
        (short, kept): (Stop, usize),
        ask: impl FnOnce(&mut Self) -> Out<R>,
    ) -> Out<R> {
        if self.most_rows() > HALVED {
            return Err(short);
        }
        self.forget_lists(kept);
        self.in_regions = true;
        let was = std::mem::replace(&mut self.halves_beneath, true);
        let made = ask(self);
        self.halves_beneath = was;
        self.in_regions = false;
        if no_room(&made) {
            return Err(short);
        }
        made
    }

    /// What `make` makes of each part of the groups of `t`, `most_made` rows at most, or the first error of one; `None`: parts do not take
    /// less room, or they have more rows.
    fn by_regions(
        &mut self,
        t: &T,
        most_made: usize,
        make: &dyn Fn(&mut Self, &Region) -> Out<Made>,
    ) -> Out<Option<Result<Vec<Rel>, Wrong>>> {
        let mut parts = self.parts_wanted().min(READS_AGAIN);
        let mut region = Region::new();
        for c in self.parted_by(t, 0) {
            let of = u32::try_from(self.dict(c)?.len()).unwrap_or(u32::MAX);
            if !region.iter().any(|s| s.col == c) {
                region.push(Side {
                    col: c,
                    from: 0,
                    to: of,
                    of,
                });
            }
        }
        // (by the first column that has enough values for the parts to be alike, else by the one that has most)
        let enough = parts.saturating_mul(4);
        let by = region.iter().position(|s| s.of as usize >= enough).or_else(|| {
            let most = region.iter().map(|s| s.of).max()?;
            region.iter().position(|s| s.of == most)
        });
        if let Some(by) = by {
            region.get_mut(..=by).unwrap_or_default().rotate_right(1);
        }
        let Some(mut left) = cut(&region, parts) else {
            return Ok(None);
        };
        bicraft_env::timings::mark("query: groups taken by ranges of a column");
        left.reverse();
        let (mut out, mut made_rows): (Vec<Rel>, usize) = (Vec::new(), 0);
        let (mut needed, mut in_vain) = (self.eng.mem.needed(), 0usize);
        // (each part reads the rows again: as many times as halves may, some seconds of scans)
        let rows = (0..self.eng.tabs.len())
            .filter_map(|t| self.eng.rows(t).ok())
            .max();
        let most = MOST_READ_AGAIN
            .checked_div(rows.unwrap_or(0))
            .unwrap_or(MOST_PARTS);
        let (most, mut done) = (most.clamp(READS_AGAIN, MOST_PARTS), 0usize);
        while let Some(region) = left.pop() {
            self.eng.tick(1)?;
            done = done.saturating_add(1);
            let (had, before) = (self.holding(), self.trying());
            let listed = std::mem::take(&mut self.listed);
            (self.in_regions, self.in_part) = (true, true);
            let made = make(self, &region);
            (self.in_regions, self.in_part) = (false, false);
            self.listed = listed;
            self.within.clear();
            if self.parts_may(&made) {
                let too_many = listed_too_many(&made);
                let top = self.top();
                self.goes_one_by_one(TOO_MANY, &top, before);
                self.let_go(had)?;
                self.eng.forget_results();
                let now = self.eng.mem.needed();
                in_vain = match !too_many && now.saturating_mul(10) > needed.saturating_mul(9) {
                    true => in_vain.saturating_add(1),
                    false => 0,
                };
                needed = now;
                parts = self.parts_wanted().min(MOST_CUT);
                if bicraft_env::timings::on() {
                    let (left, room) = (left.len(), self.eng.mem.room());
                    bicraft_env::timings::mark(&format!(
                        "query: part of the groups without room, {now} bytes needed, {room} free, {left} parts left, cut in {parts}"
                    ));
                }
                let cut_so = left.len().saturating_add(1).saturating_mul(parts);
                let many = done.saturating_add(cut_so) > most;
                if in_vain > MOST_IN_VAIN || many {
                    return Ok(None);
                }
                // (the others are as large)
                left.push(region);
                let mut smaller = Vec::with_capacity(left.len().saturating_mul(parts));
                for part in &left {
                    match cut(part, parts) {
                        Some(cut) => smaller.extend(cut.into_iter().rev()),
                        None if left.len() == 1 => return Ok(None),
                        None => smaller.push(part.clone()),
                    }
                }
                left = smaller;
                continue;
            }
            let made = made?;
            self.let_go(had)?;
            self.eng.forget_results();
            #[cfg(test)]
            PARTS_MADE.with(|n| n.set(n.get().saturating_add(1)));
            match made {
                Made::Wrong(e) => return Ok(Some(Err(e))),
                Made::Rows(rel) if rel.n == 0 && !out.is_empty() => {}
                Made::Rows(rel) => {
                    made_rows = made_rows.saturating_add(rel.n);
                    if made_rows > most_made {
                        return Ok(None);
                    }
                    let bytes = rel.cols.iter().fold(0usize, |b, c| b.saturating_add(c.bytes()));
                    self.step(0, worth_counting(bytes))?;
                    out.push(rel);
                }
            }
        }
        Ok(Some(Ok(out)))
    }

    /// The want of room for `values` values of each of `n` groups, told from their number before any is made, where parts of them are
    /// tried next: a scan that goes by ranges for want of room, then the next one that has none, take longer than all the parts.
    pub(super) fn fits_with_values(&mut self, n: usize, values: usize) -> Out<()> {
        if !self.smaller_parts_next() || n < 2 {
            return Ok(());
        }
        let bytes = n.saturating_mul(values).saturating_mul(VALUE_MADE);
        if bytes <= self.eng.mem.room() {
            return Ok(());
        }
        let what = format!("the {values} values of {n} groups");
        Err(self.eng.mem.no_room(&what, bytes).into())
    }

    /// The rows of the largest table.
    pub(super) fn most_rows(&mut self) -> usize {
        let rows = (0..self.eng.tabs.len()).filter_map(|t| self.eng.rows(t).ok());
        rows.max().unwrap_or(0)
    }

    /// The rows of the parts of the groups of `t` that `make` makes, one after the other ([`Run::by_regions`]); `None` too where what
    /// they leave does not fit together.
    fn regions_joined(
        &mut self,
        t: &T,
        rows: usize,
        make: &dyn Fn(&mut Self, &Region) -> Out<Made>,
    ) -> Out<Option<Result<Rel, Wrong>>> {
        let had = self.holding();
        let made = match self.by_regions(t, rows, make) {
            Ok(Some(Ok(parts))) => self.one_after_another(&parts).map(|all| Some(Ok(all))),
            Ok(Some(Err(e))) => Ok(Some(Err(e))),
            Ok(None) => Ok(None),
            Err(e) => Err(e),
        };
        if self.parts_may(&made) || matches!(made, Ok(None)) {
            self.let_go(had)?;
            self.eng.forget_results();
            return Ok(None);
        }
        made
    }

    /// Parts that leave each some half of the room there is, by what the last thing that did not fit needed.
    pub(super) fn parts_wanted(&mut self) -> usize {
        // (of rows that hold too many groups, a third of the most that are listed in each)
        let each = (self.eng.max_candidates / 3).max(1);
        let many = std::mem::take(&mut self.eng.mem.many).div_ceil(each);
        let room = self.eng.mem.room().max(1);
        let twice = self.eng.mem.needed().saturating_mul(2);
        twice.div_ceil(room).max(many).clamp(2, MOST_PARTS / 4)
    }

    /// The rows of `t` that are of the groups `region`.
    fn range_of(&mut self, t: &T, region: &Region, f: &Rc<Frame>) -> Out<Tables> {
        roomy_in(self, |r| &mut *r.eng, |r| r.part_of(t, region, f))
    }

    fn part_of(&mut self, t: &T, region: &Region, f: &Rc<Frame>) -> Out<Tables> {
        match t {
            T::Cells(c) => {
                self.within.clone_from(region);
                let (rel, err) = self.cells(c, None, f)?;
                Ok(Tables {
                    err,
                    ..Tables::one(rel)
                })
            }
            T::Top(k, src, own, keys) => {
                let t = self.range_of(src, region, f)?;
                self.topped(t, *own, (k, None), keys, f)
            }
            T::Select(src, own, keeps, xs) => {
                let t = self.range_of(src, region, f)?;
                self.selected(t, *own, *keeps, xs, f)
            }
            T::Filter(src, own, tests) => {
                let t = self.range_of(src, region, f)?;
                // (a variable of its own, for the conditions to be judged as those on any table)
                let slot = self.slots.len();
                self.slots.push(None);
                self.since.push((0, 0));
                self.hold(slot, Held::Tables(Rc::clone(f), t));
                let made = self.filtered(&T::Slot(slot), *own, tests, f);
                self.slots.truncate(slot);
                self.since.truncate(slot);
                made
            }
            T::Calc(c, src) => {
                let (inner, failing) = self.calculated(c, f)?;
                Ok(self.range_of(src, region, &inner)?.after(failing, f.n))
            }
            T::Let(bs, src) => {
                let failing = self.bind(bs, f)?;
                Ok(self.range_of(src, region, f)?.after(failing, f.n))
            }
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(Held::Later(at, t, there)) => self.as_defined(&there, |r| r.range_of(&t, region, &at)),
                _ => refuse("a variable that is not a table"),
            },
            _ => {
                let mut ctx = f.ctx.child();
                ctx.base.filters.extend(self.region_filters(region)?);
                let zero = Some(Arc::new(vec![0]));
                let inner = Frame::new(1, Some((Rc::clone(f), zero)), Rc::new(ctx));
                self.table(t, &inner)
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// Parts of groups made for want of memory, so far on this thread.
    static PARTS_MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Parts of groups made for want of memory, so far on this thread.
#[cfg(test)]
pub(in crate::preview::general) fn parts_made() -> usize {
    PARTS_MADE.with(std::cell::Cell::get)
}
