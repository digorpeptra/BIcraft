//! One reading of the facts for what a visual shows side by side (`docs/dev/batch-evaluation.md`, "Periods beside a number"): values
//! that differ by their days, or by conditions on a column or two, are added up from the groups of one scan, by day and by the values
//! of these columns. The days are those that some value sees, none else being read.
//!
//! Role: merge aggregation (fast-path)

use bicraft_env::seams::Seam;
use std::rc::Rc;
use std::sync::Arc;

use super::kept::parts_of;
use super::*;
use crate::preview::general::storage::state_of;
use crate::preview::seam;

/// Groups of a scan that several values are added up from, at most: as many as the store groups by each listed value.
const MANY_GROUPS: Seam = Seam::new("batch::shared::MANY_GROUPS", 1 << 16);

/// Rows for each of these groups, at least.
const FEWER_THAN_ROWS: Seam = seam("batch::shared::FEWER_THAN_ROWS", 16, 2);

/// Columns whose conditions tell the values apart, at most.
const APART_BY: usize = 2;

/// Values over other days whose days are looked for, at most, and the days of all their cells.
const MOST_MOVED: usize = 16;
const MOST_DAYS: Seam = Seam::new("batch::shared::MOST_DAYS", 1 << 21);

/// Rows of the facts for each of these days, from which knowing them costs less than the reading it spares.
const ROWS_A_DAY: Seam = seam("batch::shared::ROWS_A_DAY", 4, 0);

/// Values of a column for each one that some condition keeps, from which leaving the others out spares more than it costs.
const FEW_KEPT: usize = 4;

/// Expressions in one another that are followed.
const MAX_DEPTH: usize = 64;

/// What is done, outermost first, before an aggregation is read.
#[derive(Clone, Copy)]
enum Step<'x> {
    Bind(&'x [(Slot, Bound)]),
    Under(&'x Calc),
}

/// What stands around an expression: the conditions that are the same in every cell, those of each `CALCULATE` together, and
/// the key of the calendar whose other days it sees.
#[derive(Clone, Default)]
struct Around<'x> {
    own: Vec<Vec<Same>>,
    day: Option<ColId>,
    steps: Vec<Step<'x>>,
}

/// An aggregation that is read.
struct Reading<'x> {
    agg: Agg,
    c: ColId,
    around: Around<'x>,
}

/// The readings of one aggregation under the same conditions.
struct Alike<'x> {
    agg: Agg,
    c: ColId,
    /// The filters but those of the calendar, and their fingerprints.
    under: FCtx,
    fps: Vec<u64>,
    /// Over the days of the cells.
    plain: bool,
    /// Over others: what leads to them.
    moved: Vec<Vec<Step<'x>>>,
}

/// A scan that several readings are added up from.
struct Shared {
    agg: Agg,
    c: ColId,
    under: FCtx,
    by: Vec<ColId>,
}

impl Run<'_, '_, '_> {
    /// Reads once what `xs` show several times of the same aggregations in `cells`, those of `groups` under `base`.
    pub(super) fn read_once(
        &mut self,
        xs: &[X],
        base: &FCtx,
        groups: &[ColId],
        cells: &Rc<Frame>,
    ) -> Out<()> {
        let sure = !self.eng.all_imported();
        let mut found = Vec::new();
        for x in xs {
            self.readings(x, &Around::default(), sure, &mut found, 0);
        }
        if found.len() < 2 {
            return Ok(());
        }
        // (what is not read here is read in its turn: so is its error told, and what has no room here has some there)
        let refused = self.eng.mem.refused;
        let made = self.shared_scans(&found, base, groups, cells);
        match made {
            // (where others hold the memory of the process, the question is asked again in its turn)
            Err(Stop::Failed(f)) if !super::super::super::storage::blocks::stops(&f) && !others_hold(&f) => {}
            Err(Stop::Refused(_)) | Ok(()) => {}
            Err(e) => return Err(e),
        }
        self.eng.mem.refused = refused;
        Ok(())
    }

    fn shared_scans(
        &mut self,
        found: &[Reading<'_>],
        base: &FCtx,
        groups: &[ColId],
        cells: &Rc<Frame>,
    ) -> Out<()> {
        // (one calendar: a value over the days of another is read in its turn)
        let day = found.iter().find_map(|r| r.around.day);
        let calendar = day.map(|d| self.eng.col_table(d)).transpose()?;
        let mut free = base.child();
        let on_days = |f: &Filter| Some(f.table) == calendar;
        let sliced: Vec<Filter> = free.filters.iter().filter(|f| on_days(f)).cloned().collect();
        free.filters.retain(|f| !on_days(f));
        let mut all: Vec<Alike<'_>> = Vec::new();
        'found: for r in found {
            if r.around.day.is_some_and(|d| Some(d) != day) || self.eng.adds_as_read(r.c) {
                continue;
            }
            let mut under = free.child();
            for of_one in &r.around.own {
                match self.cells_filters(of_one, &[], &under, cells)? {
                    Ok(more) => under = more,
                    Err(_) => continue 'found,
                }
            }
            let fps = self.eng.context_fps(&under)?.0;
            let state = state_of(r.agg, true, true);
            let same = |a: &&mut Alike<'_>| {
                (state_of(a.agg, true, true), a.c) == (state, r.c)
                    && a.fps == fps
                    && rel_key(&a.under) == rel_key(&under)
            };
            let at = match all.iter_mut().find(same) {
                Some(at) => at,
                None => {
                    all.push(Alike {
                        agg: r.agg,
                        c: r.c,
                        under,
                        fps,
                        plain: false,
                        moved: Vec::new(),
                    });
                    let Some(at) = all.last_mut() else { continue };
                    at
                }
            };
            match r.around.day {
                None => at.plain = true,
                Some(_) => at.moved.push(r.around.steps.clone()),
            }
        }
        let mut scans: Vec<Shared> = Vec::new();
        while let Some(first) = all.first() {
            let of = (state_of(first.agg, true, true), first.c);
            let (own, others) = all
                .into_iter()
                .partition(|a: &Alike<'_>| (state_of(a.agg, true, true), a.c) == of);
            all = others;
            let own: Vec<Alike<'_>> = own;
            let whole: Vec<&Alike<'_>> = own.iter().collect();
            let around = (&sliced[..], groups, day, cells);
            // (all of them together, else those under the same conditions)
            if let Some(scan) = self.one_scan(&whole, around)? {
                scans.push(scan);
            } else if own.len() > 1 {
                for a in &own {
                    scans.extend(self.one_scan(&[a], around)?);
                }
            }
        }
        // the sums of one grouping in one pass; those first that count the rows they add
        scans.sort_by_key(|s| s.agg == Agg::CountRows);
        let mut done = vec![false; scans.len()];
        for (i, s) in scans.iter().enumerate() {
            if done.get(i) == Some(&true) {
                continue;
            }
            let mut together = Vec::new();
            for (k, other) in scans.iter().enumerate().skip(i) {
                let same = other.by == s.by
                    && rel_key(&other.under) == rel_key(&s.under)
                    && self.eng.context_fps(&other.under)?.0 == self.eng.context_fps(&s.under)?.0;
                if same && let Some(d) = done.get_mut(k) {
                    *d = true;
                    together.push((other.agg, other.c));
                }
            }
            self.sums_together(together.clone(), &s.under, &s.by)?;
            for (agg, c) in together {
                self.eng.grouped_plan((agg, c), &s.under, &s.by, false)?;
            }
        }
        Ok(())
    }

    /// The scan that all of `own` are added up from; `None`: one of them alone reads the rows, or its groups would be too many.
    fn one_scan(
        &mut self,
        own: &[&Alike<'_>],
        (sliced, groups, day, cells): (&[Filter], &[ColId], Option<ColId>, &Rc<Frame>),
    ) -> Out<Option<Shared>> {
        let Some(first) = own.first() else {
            return Ok(None);
        };
        let times = |a: &&Alike<'_>| a.moved.len().saturating_add(usize::from(a.plain));
        if own.iter().map(times).sum::<usize>() < 2 {
            return Ok(None);
        }
        let day = day.filter(|_| own.iter().any(|a| !a.moved.is_empty()));
        // the conditions they share, and the columns that the others are on
        let mut under = first.under.child();
        let mut apart: Vec<(ColId, Option<Vec<bool>>)> = Vec::new();
        if own.len() > 1 {
            if !adds_up(first.agg) || own.iter().any(|a| rel_key(&a.under) != rel_key(&first.under)) {
                return Ok(None);
            }
            let mut kept = Vec::with_capacity(under.filters.len());
            for f in std::mem::take(&mut under.filters) {
                let fp = self.eng.filter_fp(&f)?;
                if own.iter().all(|a| a.fps.contains(&fp)) {
                    kept.push((fp, f));
                }
            }
            for a in own {
                for f in &a.under.filters {
                    let fp = self.eng.filter_fp(f)?;
                    if kept.iter().any(|(k, _)| *k == fp) {
                        continue;
                    }
                    let (FKind::Code(_) | FKind::Codes(_), [c]) = (&f.kind, f.cols.as_slice()) else {
                        return Ok(None);
                    };
                    if !apart.iter().any(|(of, _)| of == c) {
                        apart.push((*c, Some(vec![false; self.eng.col(*c)?.values.len()])));
                    }
                }
            }
            if apart.len() > APART_BY {
                return Ok(None);
            }
            // (the values that some of them keeps; all where one has no condition on the column)
            for (c, all) in &mut apart {
                for a in own {
                    let mut of = a.under.filters.iter().filter(|f| f.cols.as_slice() == [*c]);
                    let (Some(one), None) = (of.next(), of.next()) else {
                        *all = None;
                        break;
                    };
                    let Some(all) = all else { break };
                    match &one.kind {
                        FKind::Code(x) => {
                            if let Some(a) = all.get_mut(*x as usize) {
                                *a = true;
                            }
                        }
                        FKind::Codes(k) => all.iter_mut().zip(k.iter()).for_each(|(a, k)| *a |= k),
                        _ => {}
                    }
                }
            }
            under.filters = kept.into_iter().map(|(_, f)| f).collect();
        }
        let mut by = Vec::with_capacity(groups.len().saturating_add(3));
        for g in groups {
            // (the days tell the months)
            let told = match day {
                Some(d) => self.eng.col_table(*g)? == self.eng.col_table(d)?,
                None => false,
            };
            if !told {
                by.push(*g);
            }
        }
        by.extend(day);
        for (c, _) in &apart {
            if !by.contains(c) {
                by.push(*c);
            }
        }
        let mut places = 1usize;
        for g in &by {
            places = places.saturating_mul(self.eng.col(*g)?.values.len().max(1));
        }
        let rows = self.eng.rows(self.eng.col_table(first.c)?)?;
        if places > MANY_GROUPS.get() || places.saturating_mul(FEWER_THAN_ROWS.get()) > rows {
            return Ok(None);
        }
        for (_, kept) in &mut apart {
            let few = |k: &Vec<bool>| k.iter().filter(|k| **k).count().saturating_mul(FEW_KEPT) <= k.len();
            *kept = kept.take().filter(few);
        }
        match day {
            None => under.filters.extend(sliced.iter().cloned()),
            // (the days are always left out: rows in their order are not even looked at)
            Some(d) if !sliced.is_empty() => match self.days_seen(own, d, rows, cells)? {
                Some(seen) => apart.push((d, Some(seen))),
                // (every day would be read for a few of them)
                None => return Ok(None),
            },
            Some(_) => {}
        }
        for (c, kept) in apart {
            let Some(kept) = kept.filter(|k| k.contains(&false)) else {
                continue;
            };
            let f = Filter {
                table: self.eng.col_table(c)?,
                cols: Arc::new(vec![c]),
                kind: FKind::Codes(Arc::new(kept)),
            };
            self.eng.is_wider(&f)?;
            under.filters.push(f);
        }
        Ok(Some(Shared {
            agg: first.agg,
            c: first.c,
            under,
            by,
        }))
    }

    /// The days that `own` see in `cells`, by their codes; `None`: not known at little cost.
    fn days_seen(
        &mut self,
        own: &[&Alike<'_>],
        day: ColId,
        rows: usize,
        cells: &Rc<Frame>,
    ) -> Out<Option<Vec<bool>>> {
        let calendar = self.eng.col_table(day)?;
        let count = self.eng.col(day)?.values.len();
        // (cells that the calendar does not tell apart see the same days)
        let mut parts = Vec::new();
        for b in &cells.ctx.by {
            if self.eng.col_table(b.col)? == calendar {
                let map = self.map(cells, &b.at)?;
                parts.push((self.moved(&b.codes, &map)?, 0));
            }
        }
        let few = match parts.is_empty() {
            true => Frame::new(
                1,
                Some((Rc::clone(cells), Some(Arc::new(vec![0])))),
                Rc::clone(&cells.ctx),
            ),
            false => self.one_of_each(cells, &parts)?.0,
        };
        let moved: Vec<&Vec<Step<'_>>> = own.iter().flat_map(|a| &a.moved).collect();
        let most = few.n.saturating_mul(count).saturating_mul(moved.len());
        if moved.len() > MOST_MOVED || most > MOST_DAYS.get() || most.saturating_mul(ROWS_A_DAY.get()) > rows
        {
            return Ok(None);
        }
        let mut seen = vec![false; count];
        let none: Vec<Step<'_>> = Vec::new();
        let plain = own.iter().any(|a| a.plain).then_some(&none);
        for steps in plain.into_iter().chain(moved) {
            let mut f = Rc::clone(&few);
            for step in steps {
                match step {
                    Step::Bind(bs) => {
                        // (one that reads the facts would read them here first)
                        if !self.binds_only(bs, calendar)? {
                            return Ok(None);
                        }
                        self.bind(bs, &f)?;
                    }
                    Step::Under(c) => f = self.calculated(c, &f)?.0,
                }
            }
            for k in self.days_of_cells(day, &f)? {
                if let Some(s) = seen.get_mut(k as usize) {
                    *s = true;
                }
            }
        }
        Ok(Some(seen))
    }

    /// The days that some row of `f` sees, and others perhaps: read off its list of days or its one limit where it has one.
    fn days_of_cells(&mut self, day: ColId, f: &Rc<Frame>) -> Out<Vec<u32>> {
        if let Some(a) = f.ctx.among.iter().find(|a| a.col == day) {
            let map = self.map(f, &a.at)?;
            let of = self.moved(&a.of, &map)?;
            return Ok(a.lists.together(of.iter().copied()));
        }
        let f = self.farthest(day, f)?.unwrap_or_else(|| Rc::clone(f));
        let days = self.table(&T::Values(day, false), &f)?;
        let codes = self.rel_column(&days.rel, 0)?;
        self.codes_in(day, &codes, days.rel.n)
    }

    /// The row of `f` that sees the days of all the others, where one limit on the calendar tells what they see.
    fn farthest(&mut self, day: ColId, f: &Rc<Frame>) -> Out<Option<Rc<Frame>>> {
        let calendar = self.eng.col_table(day)?;
        let mut limits = Vec::new();
        for w in &f.ctx.when {
            if self.eng.col_table(w.col)? == calendar {
                limits.push(w);
            }
        }
        let [w] = limits.as_slice() else {
            return Ok(None);
        };
        let up = match w.op {
            "<" | "<=" => true,
            ">" | ">=" => false,
            _ => return Ok(None),
        };
        let map = self.map(f, &w.at)?;
        let Some((v, blank)) = doubles_held(&w.value, w.at.n) else {
            return Ok(None);
        };
        // (a blank is compared in a way of its own)
        if blank.is_some_and(|b| b.contains(&true)) {
            return Ok(None);
        }
        let of = |i: &usize| v.get(place(&map, *i)).copied().unwrap_or(f64::NAN);
        let by = |a: &usize, b: &usize| of(a).total_cmp(&of(b));
        let last = match up {
            true => (0..f.n).max_by(by),
            false => (0..f.n).min_by(by),
        };
        let one = |i: usize| {
            Frame::new(
                1,
                Some((Rc::clone(f), Some(Arc::new(vec![row_number(i)])))),
                Rc::clone(&f.ctx),
            )
        };
        Ok(last.map(one))
    }

    /// Whether the variables `bs` read no table but `home`.
    fn binds_only(&mut self, bs: &[(Slot, Bound)], home: TabId) -> Out<bool> {
        let needs = self.needs(|r, n| r.needs_bounds(bs, &HashSet::new(), n));
        Ok(!needs.anywhere && needs.tabs.iter().all(|t| *t == home))
    }

    /// The key of the calendar that `c` is a column of.
    fn day_of(&mut self, c: ColId) -> Option<ColId> {
        let t = self.eng.col_table(c).ok()?;
        self.day_of_table(t)
    }

    /// The key of `t`, a calendar; the columns of another table are not read to tell it is none.
    fn day_of_table(&mut self, t: TabId) -> Option<ColId> {
        if !self.eng.table_cols(t).iter().any(|c| self.eng.is_date_key(*c)) {
            return None;
        }
        let key = self.eng.unique_col(t).ok().flatten()?;
        self.eng.is_date_key(key).then_some(key)
    }

    /// Adds to `out` the aggregations that `x` reads, each with what is `around` it. `sure`: not those that no cell may need
    /// ([`parts_of`]).
    fn readings<'x>(
        &mut self,
        x: &'x X,
        around: &Around<'x>,
        sure: bool,
        out: &mut Vec<Reading<'x>>,
        depth: usize,
    ) {
        let Some(d) = depth.checked_add(1).filter(|d| *d < MAX_DEPTH) else {
            return;
        };
        match x {
            X::Agg(agg, c) => out.push(Reading {
                agg: *agg,
                c: *c,
                around: around.clone(),
            }),
            X::First(_) | X::Both(..) | X::If(_) => {
                for x in parts_of(x, sure) {
                    self.readings(x, around, sure, out, d);
                }
            }
            X::Fun(_, xs) | X::Text(_, xs) => {
                for x in xs {
                    self.readings(x, around, sure, out, d);
                }
            }
            X::Cmp(_, _, xs) => {
                for x in xs.iter() {
                    self.readings(x, around, sure, out, d);
                }
            }
            X::Blank(x) | X::Fails(x) | X::Named(_, x) => self.readings(x, around, sure, out, d),
            X::Caught(a, b) => {
                self.readings(a, around, sure, out, d);
                self.readings(b, around, sure, out, d);
            }
            X::Let(bs, x) => {
                for (_, b) in bs {
                    if let Bound::X(b) = b {
                        self.readings(b, around, sure, out, d);
                    }
                }
                let mut within = around.clone();
                within.steps.push(Step::Bind(bs));
                self.readings(x, &within, sure, out, d);
            }
            X::Calc(c, x) => {
                if let Some(within) = self.around(c, around) {
                    self.readings(x, &within, sure, out, d);
                }
            }
            _ => {}
        }
    }

    /// What is around the expression that `c` calculates; `None`: filters that tell its cells apart by something else than their days.
    fn around<'x>(&mut self, c: &'x Calc, around: &Around<'x>) -> Option<Around<'x>> {
        if !(c.rows.is_empty() && c.selected.is_empty()) {
            return None;
        }
        let mut within = around.clone();
        let mut own = Vec::new();
        // the calendar's columns, and those of each condition
        let mut days: Vec<ColId> = c
            .set
            .iter()
            .map(|s| s.0)
            .chain(c.when.iter().map(|w| w.0))
            .collect();
        for k in &c.kept {
            match (&k.keeps, &k.table) {
                (_, T::Dates(of)) => days.push(of.col),
                (Keeps::Nothing, _) => {}
                (Keeps::Column(_, c), _) => days.push(*c),
                (Keeps::Rows(t) | Keeps::Several(t, _), _) => days.push(self.day_of_table(*t)?),
                (Keeps::Across(_), _) => return None,
            }
        }
        for s in &c.same {
            let cols = self.columns_on(s)?;
            match cols.iter().filter(|c| self.day_of(**c).is_some()).count() {
                0 if s.table.is_some() && s.alone => own.push(s.clone()),
                n if n > 0 && n == cols.len() => days.extend(cols),
                _ => return None,
            }
        }
        for c in days {
            let key = self.day_of(c)?;
            if within.day.is_some_and(|d| d != key) {
                return None;
            }
            within.day = Some(key);
        }
        if !own.is_empty() {
            within.own.push(own);
        }
        within.steps.push(Step::Under(c));
        Some(within)
    }

    /// The columns that the filter `s` is on, or takes filters off; `None`: it is something else.
    fn columns_on(&mut self, s: &Same) -> Option<Vec<ColId>> {
        if let Some(table) = &s.table {
            let cols: Option<Vec<ColId>> = table.1.iter().map(|c| c.lin).collect();
            return cols.filter(|c| !c.is_empty());
        }
        let Expr::Call { name, args, .. } = &s.written else {
            return None;
        };
        let frees = ["ALL", "REMOVEFILTERS", "ALLNOBLANKROW", "ALLCROSSFILTERED"];
        if !frees.iter().any(|f| name.eq_ignore_ascii_case(f)) {
            return None;
        }
        let mut cols = Vec::with_capacity(args.len());
        for a in args {
            match a.as_ref()? {
                Expr::Name { name, .. } => {
                    let t = self.eng.table_id(name)?;
                    cols.push(self.eng.table_cols(t).first().copied()?);
                }
                Expr::Column {
                    table: Some(t), name, ..
                } => cols.push(self.eng.col_id(t, name)?),
                _ => return None,
            }
        }
        Some(cols).filter(|c| !c.is_empty())
    }
}

/// Whether the groups of `agg` by one more column add up to its own.
fn adds_up(agg: Agg) -> bool {
    matches!(
        agg,
        Agg::Sum | Agg::Avg | Agg::Count | Agg::CountBlank | Agg::CountRows | Agg::Min | Agg::Max
    )
}

/// Whether `f` is a want of memory that others may have, and not of the question's own cap.
fn others_hold(f: &Fail) -> bool {
    let own = matches!(f, Fail::Miss(super::super::super::super::store::Miss::Error(why)) if why.contains("than its cap"));
    super::super::wants_memory(f) && !own
}
