//! What `ALLSELECTED` goes back to in the plan by blocks (`docs/formats/dax-functions.md`, "What `ALLSELECTED` goes back to"):
//! the filters around, without those of the groups shown and of the rows iterated, these rows in their place, and with what each
//! `CALCULATE` between has set and taken away. It is made when it is asked for, from the frames gone through.
//!
//! Role: evaluate dax-expression filter

use super::super::super::ArgEff;
use super::super::plan::keeps;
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

/// What the arguments of a `CALCULATE` do to a filter context, for each row of `at`: they are read under the filters there, and
/// done to these and to what `ALLSELECTED` goes back to.
#[derive(Clone)]
pub(super) struct Applied {
    pub(super) at: Rc<Frame>,
    /// The columns whose filters go.
    gone: HashSet<ColId>,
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

impl Run<'_, '_, '_> {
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

    /// Whether what `ALLSELECTED` goes back to is told to be the same for all the rows of `f`, without making it.
    pub(super) fn back_is_one(&self, f: &Rc<Frame>) -> bool {
        let mut frames = up_to_root(f);
        let root = frames.pop();
        let whole = self.eng.outer.visual || root.is_none_or(|r| r.n == 1 || !r.ctx.holds_frames());
        whole
            && frames.iter().all(|at| {
                let rows = at.shown.as_ref().is_none_or(|(around, ..)| around.n == 1);
                rows && at.after.as_ref().is_none_or(|a| a.at.n == 1 || a.is_common())
            })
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
                    self.rows_filters(t, home, &HashSet::new(), around)?
                }
                None if lineage.is_empty() => (Vec::new(), None),
                None => {
                    let kept = keeps(self.eng, None, lineage)?;
                    self.listed(t, &kept, around)?
                }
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

    /// The filters `ALLSELECTED` goes back to in `f`, on `cols` (`None`: all), added to those being made.
    pub(super) fn back_to_shown(
        &mut self,
        cols: Option<&HashSet<ColId>>,
        f: &Rc<Frame>,
        (base, by, tests, among, rowed): Filters<'_>,
    ) -> Out<()> {
        let ctx = self.back_ctx(f)?;
        let mut own = ctx.base.child();
        own.filters.extend(ctx.links.iter().cloned());
        base.filters.extend(self.eng.kept_on(own, cols)?);
        let (mut more, mut when) = (ctx.by.clone(), ctx.when.clone());
        let (mut lists, mut rows) = (ctx.among.clone(), ctx.rowed.clone());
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
    /// question of G942).
    pub(super) fn shown_frame(&mut self, f: &Rc<Frame>) -> Out<Rc<Frame>> {
        let mut base = f.ctx.base.child();
        if f.single {
            let back = self.back_alone(f)?;
            base.filters = self.eng.kept_on(back, None)?;
            return Ok(self.alone_under(f, base));
        }
        base.filters.clear();
        let (mut by, mut when, mut among, mut rowed) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        self.back_to_shown(None, f, (&mut base, &mut by, &mut when, &mut among, &mut rowed))?;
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
                let of = whole_of(self.eng, &shape)?;
                let r = place(&self.map(f, around)?, 0);
                let which = if t.count == 1 { 0 } else { place(&t.of, r) };
                if let Some(tab) = self.tab_of(t, which, &of)? {
                    match self.eng.tab_filters(&back, &tab) {
                        Ok(filters) => back.filters.extend(filters),
                        Err(Fail::Unsupported(_)) => {
                            back.untold.extend(shape.cols.iter().filter_map(|c| c.lin));
                        }
                        Err(e) => return Err(e.into()),
                    }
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
}
