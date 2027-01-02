//! What `ALLSELECTED` goes back to in the plan by blocks (`docs/formats/dax-functions.md`, "What `ALLSELECTED` goes back to"):
//! the filters around, without those of the groups shown and of the rows iterated, these rows in their place, and with what each
//! `CALCULATE` between has set and taken away. It is made when it is asked for, from the frames gone through.
//!
//! Role: evaluate dax-expression filter

use super::super::super::ArgEff;
use super::super::plan::{Keeps, Shape, keeps};
use super::rows::Rowed;
use super::single::whole_of;
use super::*;

/// The parts of a filter context being made.
pub(super) type Filters<'f> = (
    &'f mut FCtx,
    &'f mut Vec<By>,
    &'f mut Vec<When>,
    &'f mut Vec<Among>,
    &'f mut Vec<Rowed>,
);

/// The filters that the rows of an iterator are in a row around it, made for the rows beneath that go back to them. What it was made
/// for is not kept alive: the memory of a question is let go of by parts.
pub(super) struct GoneThrough {
    around: std::rc::Weak<Frame>,
    cell: Option<std::sync::Weak<Vec<u32>>>,
    n: usize,
    which: usize,
    rows: Rows,
    rels: RelKey,
    filters: Option<Rc<Vec<Filter>>>,
}

/// What the arguments of a `CALCULATE` do to a filter context, for each row of `at`: they are read under the filters there, and
/// done to these and to what `ALLSELECTED` goes back to.
#[derive(Clone)]
pub(super) struct Applied {
    pub(super) at: Rc<Frame>,
    /// Rows became filters with what the arguments do.
    pub(super) turned: bool,
    /// The columns whose filters go.
    pub(super) gone: HashSet<ColId>,
    /// What the arguments do that are the same for every row.
    pub(super) effects: Vec<ArgEff>,
    pub(super) filters: Vec<Filter>,
    pub(super) by: Vec<By>,
    pub(super) when: Vec<When>,
    pub(super) among: Vec<Among>,
    pub(super) rowed: Vec<Rowed>,
}

impl Applied {
    pub(super) fn of(at: &Rc<Frame>, gone: HashSet<ColId>) -> Applied {
        Applied {
            at: Rc::clone(at),
            turned: false,
            gone,
            effects: Vec::new(),
            filters: Vec::new(),
            by: Vec::new(),
            when: Vec::new(),
            among: Vec::new(),
            rowed: Vec::new(),
        }
    }

    /// Whether it does the same for every row.
    fn is_common(&self) -> bool {
        self.by.is_empty() && self.when.is_empty() && self.among.is_empty() && self.rowed.is_empty()
    }

    /// `effects`, but for `ALLSELECTED`: it takes nothing from what it goes back to.
    fn written(&self) -> Vec<ArgEff> {
        let written = self.effects.iter().filter(|e| !matches!(e, ArgEff::Back(..)));
        written.cloned().collect()
    }
}

/// The frames from `f` up to the one that `ALLSELECTED` goes back no further than, that one last.
fn up_to_root(f: &Rc<Frame>) -> Vec<Rc<Frame>> {
    let mut out = vec![Rc::clone(f)];
    while let Some(up) = out
        .last()
        .filter(|at| !at.root)
        .and_then(|at| at.up.as_ref())
        .map(|(up, _)| Rc::clone(up))
    {
        out.push(up);
    }
    out
}

/// Whether each filter of `f` is told to be one that a `CALCULATE` was written with, none that a row became: also where one row
/// stands for those of an iterator, which no frame shows.
fn as_written(f: &Rc<Frame>) -> bool {
    let kept = |at: &Rc<Frame>| match (&at.after, &at.up) {
        (Some(a), _) => !a.turned,
        (None, Some((up, _))) => same_filters(&at.ctx, &up.ctx),
        (None, None) => true,
    };
    up_to_root(f).iter().all(|at| at.root || kept(at))
}

/// Whether the filters of `a` are those of `b`, the very same ones.
fn same_filters(a: &Rc<Ctx>, b: &Rc<Ctx>) -> bool {
    let base = |f: &Filter, g: &Filter| Arc::ptr_eq(&f.cols, &g.cols);
    let by = |f: &By, g: &By| f.col == g.col && Arc::ptr_eq(&f.codes, &g.codes);
    let when =
        |f: &When, g: &When| f.col == g.col && Rc::ptr_eq(&f.at, &g.at) && Arc::ptr_eq(&f.test, &g.test);
    let among = |f: &Among, g: &Among| Rc::ptr_eq(&f.lists, &g.lists) && Arc::ptr_eq(&f.of, &g.of);
    let rowed = |f: &Rowed, g: &Rowed| Rc::ptr_eq(&f.lists, &g.lists) && Arc::ptr_eq(&f.of, &g.of);
    Rc::ptr_eq(a, b)
        || alike(&a.base.filters, &b.base.filters, base)
            && alike(&a.links, &b.links, base)
            && alike(&a.by, &b.by, by)
            && alike(&a.when, &b.when, when)
            && alike(&a.among, &b.among, among)
            && alike(&a.rowed, &b.rowed, rowed)
}

fn alike<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| same(x, y))
}

/// Filters that `ALLSELECTED` leaves whole: on columns it names and on others, in the filters there and in those it goes back to
/// (`preview_eval_apart.rs`).
#[derive(Default)]
pub(super) struct Whole {
    filters: Vec<Filter>,
    by: Vec<By>,
    among: Vec<Among>,
    rowed: Vec<Rowed>,
}

/// Whether a filter on `of` is on some of the columns of one of `named` and on others.
fn partly(of: &HashSet<ColId>, named: &[&HashSet<ColId>]) -> bool {
    named
        .iter()
        .any(|cols| !of.is_disjoint(cols) && !of.is_subset(cols))
}

/// Why filters are read one row at a time.
const CELL: &str = "a filter of the cell met with another";

/// Whether it says the rows of a cell, or is made of a filter that does.
fn is_of_cell(a: &Among) -> bool {
    let of = |p: &super::Part| matches!(p, super::Part::Among(a) if a.of_cell);
    a.of_cell || a.parts.as_ref().is_some_and(|parts| parts.iter().any(of))
}

fn same_by(f: &By, g: &By) -> bool {
    f.col == g.col && Arc::ptr_eq(&f.codes, &g.codes)
}

fn same_among(f: &Among, g: &Among) -> bool {
    f.col == g.col && Rc::ptr_eq(&f.lists, &g.lists) && Arc::ptr_eq(&f.of, &g.of)
}

fn same_rowed(f: &Rowed, g: &Rowed) -> bool {
    Rc::ptr_eq(&f.lists, &g.lists) && Arc::ptr_eq(&f.of, &g.of)
}

/// Takes from `all` those that `test` holds.
fn taken<T>(all: &mut Vec<T>, test: impl Fn(&T) -> bool) -> Vec<T> {
    all.extract_if(.., |x| test(x)).collect()
}

impl Run<'_, '_, '_> {
    /// Takes from the filters being made in `f` those that the `ALLSELECTED` of `selected` leave whole.
    pub(super) fn whole_in(
        &mut self,
        selected: &[Option<HashSet<ColId>>],
        f: &Rc<Frame>,
        (base, by, _, among, rowed): Filters<'_>,
    ) -> Out<Whole> {
        // (where one goes back to every filter, none is put back in part)
        let Some(named) = selected.iter().map(Option::as_ref).collect::<Option<Vec<_>>>() else {
            return Ok(Whole::default());
        };
        let cut = |cols: &HashSet<ColId>| partly(cols, &named);
        let of_cell = among.iter().any(is_of_cell)
            || rowed.iter().any(|r| r.of_cell)
            || base.filters.iter().any(|f| self.eng.is_of_cell(f));
        let some = of_cell
            || named
                .iter()
                .any(|cols| base.filters.iter().any(|f| f.is_partly_on(cols)))
            || by.iter().any(|b| b.cols.as_deref().is_some_and(cut))
            || among.iter().any(|a| cut(&a.cols))
            || rowed.iter().any(|r| cut(&r.cols));
        if !some {
            return Ok(Whole::default());
        }
        let back = self.back_ctx(f)?;
        let backs: Vec<_> = (named.iter())
            .map(|cols| (Some(*cols), back.base.filters.as_slice()))
            .collect();
        let filters = self.eng.whole_of_backs(base, &backs);
        if of_cell {
            // (what the cell says of a filter goes where that filter is given back)
            let given = self.eng.given_back(&filters, &backs, (base, &base.filters));
            if !given.is_empty() {
                let mut left = Vec::with_capacity(among.len());
                for a in among.drain(..) {
                    let made = is_of_cell(&a) && given.made(self.eng.col_table(a.col)?, a.cols.iter());
                    match made {
                        true if !a.of_cell => return refuse(CELL),
                        true => {}
                        false => left.push(a),
                    }
                }
                *among = left;
                rowed.retain(|r| !(r.of_cell && given.made(r.table, r.cols.iter())));
            }
        }
        Ok(Whole {
            filters,
            by: taken(by, |b| {
                b.cols.as_deref().is_some_and(cut) && back.by.iter().any(|x| same_by(x, b))
            }),
            among: taken(among, |a| {
                cut(&a.cols) && back.among.iter().any(|x| same_among(x, a))
            }),
            rowed: taken(rowed, |r| {
                cut(&r.cols) && back.rowed.iter().any(|x| same_rowed(x, r))
            }),
        })
    }

    /// Puts `whole` back, without what the arguments beside `ALLSELECTED` take away on the columns it does not name: the filters on
    /// `gone`, and those of `effects`.
    pub(super) fn put_whole(
        &mut self,
        mut whole: Whole,
        selected: &[Option<HashSet<ColId>>],
        (gone, effects): (&HashSet<ColId>, &[ArgEff]),
        (base, by, _, among, rowed): Filters<'_>,
    ) -> Out<()> {
        let none = whole.by.is_empty() && whole.among.is_empty() && whole.rowed.is_empty();
        if none && whole.filters.is_empty() {
            return Ok(());
        }
        let named: HashSet<ColId> = selected.iter().flatten().flatten().copied().collect();
        let freed = self.eng.freed_in(effects, base).map(|mut f| {
            f.extend(gone.iter().copied());
            f
        });
        if !none {
            let mut cut = match &freed {
                Some(f) => f.clone(),
                None => (whole.by.iter().filter_map(|b| b.cols.as_deref()))
                    .chain(whole.among.iter().map(|a| &*a.cols))
                    .chain(whole.rowed.iter().map(|r| &*r.cols))
                    .flatten()
                    .copied()
                    .collect(),
            };
            cut.retain(|c| !named.contains(c));
            let parts = (&mut whole.by, &mut Vec::new(), &mut whole.among, &mut whole.rowed);
            self.without(&cut, parts)?;
        }
        base.filters
            .extend(self.eng.left_whole(whole.filters, freed, &named)?);
        by.extend(whole.by);
        among.extend(whole.among);
        rowed.extend(whole.rowed);
        Ok(())
    }

    /// Whether a filter gone back to in `f`, and still there, is on some of the columns `named` and on others: the rows of
    /// `ALLSELECTED` as a table are then those it leaves under the filters on its others.
    pub(super) fn is_narrowed(&mut self, named: &HashSet<ColId>, f: &Rc<Frame>) -> Out<bool> {
        if self.is_all_written(f) {
            return Ok(false);
        }
        let ctx = Rc::clone(&f.ctx);
        let cut = |cols: &HashSet<ColId>| partly(cols, &[named]);
        let some = ctx.base.filters.iter().any(|g| g.is_partly_on(named))
            || ctx.by.iter().any(|b| b.cols.as_deref().is_some_and(cut))
            || ctx.among.iter().any(|a| cut(&a.cols))
            || ctx.rowed.iter().any(|r| cut(&r.cols));
        // (a table given as a filter is one on the tables its rows lead to as well)
        let own = &ctx.base.filters;
        let mut led = own
            .iter()
            .filter(|g| !self.eng.led_by(g, (&ctx.base, own), named).is_empty())
            .peekable();
        if !some && led.peek().is_none() {
            return Ok(false);
        }
        let led: Vec<Filter> = led.cloned().collect();
        let back = self.back_ctx(f)?;
        if led.iter().any(|g| back.base.filters.iter().any(|b| b.is_same(g))) {
            return Ok(true);
        }
        let there = |g: &Filter| g.is_partly_on(named) && back.base.filters.iter().any(|b| b.is_same(g));
        Ok(ctx.base.filters.iter().any(there)
            || ctx
                .by
                .iter()
                .any(|b| b.cols.as_deref().is_some_and(cut) && back.by.iter().any(|x| same_by(x, b)))
            || ctx
                .among
                .iter()
                .any(|a| cut(&a.cols) && back.among.iter().any(|x| same_among(x, a)))
            || ctx
                .rowed
                .iter()
                .any(|r| cut(&r.cols) && back.rowed.iter().any(|x| same_rowed(x, r))))
    }

    /// The filters that `a` sets, added to those being made.
    pub(super) fn put(&mut self, a: Applied, (base, by, tests, among, rowed): Filters<'_>) -> Out<()> {
        base.filters.extend(a.filters);
        for new in a.by {
            self.meet(new, &a.at, by, among)?;
        }
        for new in a.among {
            self.keep_among(new, &a.at, by, among)?;
        }
        rowed.extend(a.rowed);
        tests.extend(a.when);
        Ok(())
    }

    /// Whether no filter around `f` is of a group or of a row iterated: `ALLSELECTED` takes none away.
    pub(super) fn is_all_written(&self, f: &Rc<Frame>) -> bool {
        !self.eng.outer.visual && up_to_root(f).iter().all(|at| at.shown.is_none())
    }

    /// The `ALLSELECTED` of `c` in `f` that take something away: none where every filter was written. Those on columns of several
    /// tables stay whole there, where taking them away and putting them back would cut them in two (G1257).
    pub(super) fn taken_back<'c>(&self, c: &'c Calc, f: &Rc<Frame>) -> &'c [Option<HashSet<ColId>>] {
        match self.eng.shadow && c.rows.is_empty() && self.is_all_written(f) && as_written(f) {
            true => &[],
            false => &c.selected,
        }
    }

    /// Whether what `ALLSELECTED` goes back to is told to be the same for all the rows of `f`, without making it.
    pub(super) fn back_is_one(&self, f: &Rc<Frame>) -> bool {
        let mut frames = up_to_root(f);
        let root = frames.pop();
        let whole = self.eng.outer.visual || root.is_none_or(|r| r.n == 1 || !r.ctx.holds_frames());
        whole
            && frames.iter().all(|at| {
                let rows = at
                    .shown
                    .as_ref()
                    .is_none_or(|(around, t, _)| around.n == 1 || t.count == 1);
                rows && at.after.as_ref().is_none_or(|a| a.at.n == 1 || a.is_common())
            })
    }

    /// Adds to `parts` what the filters that `ALLSELECTED` goes back to tell the rows of `f` apart by: the tables iterated around
    /// them, and what each `CALCULATE` has set; `false`: nothing less than the rows does.
    pub(super) fn back_apart(&mut self, f: &Rc<Frame>, parts: &mut Vec<(Codes, usize)>) -> Out<bool> {
        let none = HashSet::new();
        let all = |_: TabId| true;
        let mut frames = up_to_root(f);
        if let Some(root) = frames.pop().filter(|_| !self.eng.outer.visual) {
            let ctx = &root.ctx;
            let filters = (&ctx.by[..], &ctx.when[..], &ctx.among[..], &ctx.rowed[..]);
            if !self.told_by_filters(f, filters, (&none, &all), parts)? {
                return Ok(false);
            }
        }
        for g in frames {
            if let Some((around, t, _)) = g.shown.as_ref().filter(|(_, t, _)| t.count > 1) {
                match through(&t.of, &self.map(f, around)?) {
                    Some(m) => parts.push((m, t.count)),
                    None => return Ok(false),
                }
            }
            if let Some(a) = &g.after {
                let filters = (&a.by[..], &a.when[..], &a.among[..], &a.rowed[..]);
                if !self.told_by_filters(f, filters, (&none, &all), parts)? {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// The filters that `ALLSELECTED` goes back to in the rows of `f`.
    fn back_ctx(&mut self, f: &Rc<Frame>) -> Out<Rc<Ctx>> {
        let mut between = Vec::new();
        let mut back = None;
        for at in up_to_root(f) {
            if let Some((_, made)) = self.backs.iter().find(|(g, _)| Rc::ptr_eq(g, &at)) {
                back = Some(Rc::clone(made));
                break;
            }
            between.push(at);
        }
        let mut back = match back {
            Some(back) => back,
            None => match between.pop() {
                Some(root) if !self.eng.outer.visual => Rc::clone(&root.ctx),
                _ => Rc::new(Ctx {
                    base: self.eng.outer.child(),
                    ..Ctx::default()
                }),
            },
        };
        for g in between.into_iter().rev() {
            if g.shown.is_some() || g.after.is_some() {
                back = Rc::new(self.back_through(&back, &g)?);
                remember(&mut self.backs, (g, Rc::clone(&back)));
            }
        }
        Ok(back)
    }

    /// The filters `back`, gone back to around `g`, in its rows.
    fn back_through(&mut self, back: &Ctx, g: &Rc<Frame>) -> Out<Ctx> {
        let mut base = back.base.child();
        base.filters.extend(back.links.iter().cloned());
        if let Some((up, _)) = &g.up {
            base.rels.clone_from(&up.ctx.base.rels);
        }
        let (mut by, mut when) = (back.by.clone(), back.when.clone());
        let (mut among, mut rowed) = (back.among.clone(), back.rowed.clone());
        if let Some((around, t, rows)) = &g.shown {
            let shape = self.iterated.iter().find(|(r, _)| r == rows);
            let Some(shape) = shape.map(|(_, s)| s.clone()) else {
                return refuse("ALLSELECTED in rows that are not told");
            };
            let lineage = shape.cols.iter().enumerate();
            let lineage: Vec<(usize, ColId)> = lineage.filter_map(|(i, c)| Some((i, c.lin?))).collect();
            let (lists, own) = match shape.model {
                // (the rows of a table filter those they lead to as well)
                Some(home) => {
                    base.filters.extend(self.links_of(&around.ctx.base, home)?);
                    self.rows_filters(t, home, &HashSet::new(), None, around)?
                }
                None if lineage.is_empty() => (Vec::new(), None),
                None => match keeps(self.eng, None, lineage)? {
                    // (columns of several tables: no list tells them, and who reads them asks each row alone)
                    Keeps::Across(of) => {
                        base.untold.extend(of.iter().map(|(_, c)| *c));
                        (Vec::new(), None)
                    }
                    kept => self.listed(t, &kept, around)?,
                },
            };
            for a in lists {
                self.keep_among(a, around, &mut by, &mut among)?;
            }
            rowed.extend(own);
        }
        if let Some(a) = g.after.clone() {
            self.eng.remove_cols(&mut base.filters, &a.gone)?;
            self.without(&a.gone, (&mut by, &mut when, &mut among, &mut rowed))?;
            let effects = a.written();
            if !effects.is_empty() {
                let told = |_: &mut Self, _: &FCtx| Ok(Ok(effects));
                let parts = (&mut by, &mut when, &mut among, &mut rowed);
                // (an error is that of the filters around, and told there)
                if self.with_common(told, &mut base, parts)?.is_some() {
                    return refuse("ALLSELECTED under filters that are an error");
                }
            }
            let a = Applied::clone(&a);
            self.put(a, (&mut base, &mut by, &mut when, &mut among, &mut rowed))?;
        }
        let links = self.links_apart(&mut base);
        Ok(Ctx {
            base,
            by,
            when,
            among,
            rowed,
            links,
            scope: Rc::clone(&g.ctx.scope),
        })
    }

    /// The filters `ALLSELECTED` goes back to in `f`, on `cols` (`None`: all), added to those being made; not those of `whole`.
    pub(super) fn back_to_shown(
        &mut self,
        cols: Option<&HashSet<ColId>>,
        whole: &Whole,
        f: &Rc<Frame>,
        (base, by, tests, among, rowed): Filters<'_>,
    ) -> Out<()> {
        let ctx = self.back_ctx(f)?;
        let untold = &ctx.base.untold;
        if cols.map_or(!untold.is_empty(), |cols| untold.iter().any(|c| cols.contains(c))) {
            return refuse(ACROSS);
        }
        let mut own = ctx.base.child();
        own.filters.extend(ctx.links.iter().cloned());
        base.filters.extend(self.eng.kept_on(own, cols, &whole.filters)?);
        let (mut more, mut when) = (ctx.by.clone(), ctx.when.clone());
        let (mut lists, mut rows) = (ctx.among.clone(), ctx.rowed.clone());
        more.retain(|b| !whole.by.iter().any(|x| same_by(x, b)));
        lists.retain(|a| !whole.among.iter().any(|x| same_among(x, a)));
        rows.retain(|r| !whole.rowed.iter().any(|x| same_rowed(x, r)));
        if let Some(cols) = cols {
            let mut on: HashSet<ColId> = when.iter().map(|w| w.col).collect();
            for b in &more {
                match &b.cols {
                    None => on.extend([b.col]),
                    Some(l) => on.extend(l.iter().copied()),
                }
            }
            on.extend(lists.iter().flat_map(|a| a.cols.iter().copied()));
            on.extend(rows.iter().flat_map(|r| r.cols.iter().copied()));
            on.retain(|c| !cols.contains(c));
            self.without(&on, (&mut more, &mut when, &mut lists, &mut rows))?;
        }
        by.extend(more);
        tests.extend(when);
        among.extend(lists);
        rowed.extend(rows);
        Ok(())
    }

    /// The rows of `f` under the filters `ALLSELECTED` goes back to, by the relationships in use where it stands (the twelfth
    /// question of G942); of one row, those of `named` under what the filters left whole say there.
    pub(super) fn shown_frame(&mut self, f: &Rc<Frame>, named: Option<&HashSet<ColId>>) -> Out<Rc<Frame>> {
        let mut base = f.ctx.base.child();
        if f.single {
            let mut back = self.back_alone(f)?;
            if let Some(named) = named
                && !self.is_all_written(f)
            {
                self.eng.narrow_back(&f.ctx.base.filters, &mut back, named)?;
            }
            base.filters = self.eng.kept_on(back, None, &[])?;
            return Ok(self.alone_under(f, base));
        }
        base.filters.clear();
        let (mut by, mut when, mut among, mut rowed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        self.back_to_shown(
            None,
            &Whole::default(),
            f,
            (&mut base, &mut by, &mut when, &mut among, &mut rowed),
        )?;
        let links = self.links_apart(&mut base);
        let ctx = Ctx {
            base,
            by,
            when,
            among,
            rowed,
            links,
            scope: Rc::clone(&f.ctx.scope),
        };
        Ok(Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(ctx)))
    }

    /// The filters that `ALLSELECTED` goes back to in the one row of `f`, all of them common ones.
    pub(super) fn back_alone(&mut self, f: &Rc<Frame>) -> Out<FCtx> {
        let mut frames = up_to_root(f);
        let mut back = match frames.pop() {
            Some(root) if !self.eng.outer.visual => {
                let r = place(&self.map(f, &root)?, 0);
                self.settled(&root, r)?
            }
            _ => self.eng.outer.child(),
        };
        for g in frames.into_iter().rev() {
            if let Some((up, _)) = &g.up {
                back.rels.clone_from(&up.ctx.base.rels);
            }
            if let Some((around, t, rows)) = &g.shown {
                let shape = self.iterated.iter().find(|(k, _)| k == rows);
                let Some(shape) = shape.map(|(_, s)| s.clone()) else {
                    return refuse("ALLSELECTED in rows that are not told");
                };
                let r = place(&self.map(f, around)?, 0);
                match self.rows_gone_through(&back, (around, r), t, (*rows, &shape))? {
                    Some(filters) => back.filters.extend(filters.iter().cloned()),
                    None => back.untold.extend(shape.cols.iter().filter_map(|c| c.lin)),
                }
            }
            if let Some(a) = g.after.clone() {
                let r = place(&self.map(f, &a.at)?, 0);
                let mut filters = a.filters.clone();
                for b in &a.by {
                    filters.push(self.settled_by(b, &a.at, r)?);
                }
                for l in &a.among {
                    filters.push(self.settled_among(l, &a.at, r)?);
                }
                for o in &a.rowed {
                    filters.push(self.settled_rows(o, &a.at, r)?);
                }
                for w in &a.when {
                    filters.push(self.values_kept(w, r)?);
                }
                self.eng.remove_cols(&mut back.filters, &a.gone)?;
                back = self.eng.with_effects(a.written(), back)?;
                back.filters.extend(filters);
            }
        }
        back.rels.clone_from(&f.ctx.base.rels);
        back.visual = false;
        Ok(back)
    }

    /// The filters that the rows iterated in the row `r` of `around` are, as a set, by the relationships of `back`; `None`: no filter
    /// tells them. The rows beneath ask for the same ones by turns, each alone.
    fn rows_gone_through(
        &mut self,
        back: &FCtx,
        (around, r): (&Rc<Frame>, usize),
        t: &Tables,
        (rows, shape): (Rows, &Shape),
    ) -> Out<Option<Rc<Vec<Filter>>>> {
        #[cfg(test)]
        super::super::ASKED_ALONE.with(|n| n.set(n.get().saturating_add(1)));
        let which = if t.count == 1 { 0 } else { place(&t.of, r) };
        let rels = rel_key(back);
        let cell = t.cell.as_ref().map(Arc::downgrade);
        let there = |b: &&GoneThrough| {
            let one_cell = match (&b.cell, &cell) {
                (Some(a), Some(b)) => a.ptr_eq(b),
                (a, b) => a.is_none() && b.is_none(),
            };
            std::ptr::eq(b.around.as_ptr(), Rc::as_ptr(around))
                && (b.which, b.rows, b.n) == (which, rows, t.rel.n)
                && one_cell
                && b.rels == rels
        };
        if let Some(b) = self.gone_through.iter().find(there) {
            return Ok(b.filters.clone());
        }
        #[cfg(test)]
        super::super::MADE_ALONE.with(|n| n.set(n.get().saturating_add(1)));
        let of = whole_of(self.eng, shape)?;
        let filters = match self.tab_of(t, which, &of)? {
            None => Some(Vec::new()),
            Some(tab) => match self.eng.tab_filters(back, &tab) {
                Ok(filters) => Some(filters),
                Err(Fail::Unsupported(_)) => None,
                Err(e) => return Err(e.into()),
            },
        };
        let filters = filters.map(Rc::new);
        let made = GoneThrough {
            around: Rc::downgrade(around),
            cell,
            n: t.rel.n,
            which,
            rows,
            rels,
            filters: filters.clone(),
        };
        remember(&mut self.gone_through, made);
        Ok(filters)
    }
}
