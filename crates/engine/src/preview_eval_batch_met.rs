//! Members met by the facts (`docs/dev/engine.md`, "Operators"): where an expression is blank for a member of which
//! no row of the facts is seen, the pairs of a cell and a member that some row holds are listed, instead of every
//! member in every cell.
//!
//! Role: list row column (fast-path)

use super::super::super::storage::blocks::stops;
use super::super::cols::called;
use super::super::func::endless;
use super::*;
use bicraft_env::seams::Seam;

/// Pairs of a cell and a member from which those the facts hold are looked for.
const PAIRS: Seam = crate::preview::seam("batch::met::PAIRS", 1 << 12, 8);

/// Rows of the facts from which they are looked for however few the pairs.
const MANY_ROWS: Seam = Seam::new("batch::met::MANY_ROWS", 1 << 17);

/// What an expression reads of the facts.
#[derive(Default)]
pub(super) struct Facts {
    pub(super) tabs: Vec<TabId>,
    /// The columns whose filters other rows around replace: a member without a row in the cell may have some there.
    pub(super) replaced: HashSet<ColId>,
    /// The members are listed for the values they give as filters, not for themselves.
    pub(super) as_filters: bool,
}

/// What an expression is where the tables it reads show no row, and what it reads.
type Empty = Option<(V, Facts)>;

impl Run<'_, '_, '_> {
    /// The value of `x`, in the row context `rows`, for a member of which the facts that `x` aggregates show no
    /// row; `None`: not known, or it reads something else.
    pub(super) fn without_rows(&mut self, x: &X, rows: Rows) -> Empty {
        let mut facts = Facts {
            as_filters: true,
            ..Facts::default()
        };
        let v = self.empty(x, rows, false, &mut Vec::new(), &mut facts, 0)?;
        (!facts.tabs.is_empty()).then_some((v, facts))
    }

    fn empty(
        &mut self,
        x: &X,
        rows: Rows,
        inside: bool,
        slots: &mut Vec<(Slot, V)>,
        facts: &mut Facts,
        depth: usize,
    ) -> Option<V> {
        let d = depth.checked_add(1).filter(|d| *d < 64)?;
        match x {
            X::Const(v) => Some(v.clone()),
            X::Slot(s) => slots.iter().rev().find(|(k, _)| k == s).map(|(_, v)| v.clone()),
            X::Let(bs, x) => {
                for (s, b) in bs {
                    let Bound::X(b) = b else { return None };
                    let v = self.empty(b, rows, inside, slots, facts, d)?;
                    slots.push((*s, v));
                }
                self.empty(x, rows, inside, slots, facts, d)
            }
            X::Named(_, x) => self.empty(x, rows, inside, slots, facts, d),
            X::Text(op, xs) => {
                let mut vals = Vec::with_capacity(xs.len());
                for x in xs {
                    vals.push(self.empty(x, rows, inside, slots, facts, d)?);
                }
                op.of_values(vals, &self.known)
            }
            X::Blank(x) => Some(V::Bool(self.empty(x, rows, inside, slots, facts, d)?.is_blank())),
            X::Fun(k, xs) => self.of_empty(k, xs, rows, inside, slots, facts, d),
            X::Cmp(_, k, xs) => self.of_empty(k, xs.as_slice(), rows, inside, slots, facts, d),
            X::If(xs) => {
                let [c, a, b] = xs.as_ref();
                let c = self.empty(c, rows, inside, slots, facts, d)?;
                let side = if truth(&c).ok()? { a } else { b };
                self.empty(side, rows, inside, slots, facts, d)
            }
            X::Both(and, xs) => {
                let [a, b] = xs.as_ref();
                let a = truth(&self.empty(a, rows, inside, slots, facts, d)?).ok()?;
                if a != *and {
                    return Some(V::Bool(a));
                }
                let b = self.empty(b, rows, inside, slots, facts, d)?;
                Some(V::Bool(truth(&b).ok()?))
            }
            // (an error here is not told from what is not known)
            X::Caught(a, _) => self
                .empty(a, rows, inside, slots, facts, d)
                .filter(|v| !endless(v)),
            X::Fails(a) => {
                let a = self.empty(a, rows, inside, slots, facts, d)?;
                Some(V::Bool(endless(&a)))
            }
            // the member is a filter there, and nothing else is taken away
            X::Calc(c, x) => {
                let turned = inside || c.rows.iter().any(|r| r.rows == rows);
                let kept = c.same.is_empty()
                    && c.kept.is_empty()
                    && c.selected.is_empty()
                    && c.set.iter().all(|s| s.3)
                    && c.when.iter().all(|w| w.3);
                if !(turned && kept) {
                    return None;
                }
                for r in c.rows.iter().filter(|r| r.rows != rows) {
                    facts.replaced.extend(r.cols.iter().map(|(_, c)| *c));
                    for (t, _) in r.model.iter().flat_map(|t| self.eng.expanded(*t)) {
                        facts.replaced.extend(self.eng.table_cols(t));
                    }
                }
                self.empty(x, rows, true, slots, facts, d)
            }
            X::Agg(agg, c) if inside && *agg != Agg::CountBlank => {
                let t = self.eng.col_table(*c).ok()?;
                if !facts.tabs.contains(&t) {
                    facts.tabs.push(t);
                }
                Some(V::Blank)
            }
            _ => None,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn of_empty(
        &mut self,
        k: &Kernel,
        xs: &[X],
        rows: Rows,
        inside: bool,
        slots: &mut Vec<(Slot, V)>,
        facts: &mut Facts,
        depth: usize,
    ) -> Option<V> {
        let mut vals = Vec::with_capacity(xs.len());
        for x in xs {
            vals.push(self.empty(x, rows, inside, slots, facts, depth)?);
        }
        called(k, vals).ok()
    }

    /// Whether a filter of `ctx`, or one on `c`, reaches the rows of `facts` through the blank row of a table they lead to: a
    /// cell of which no row is there may then see the facts without a match, which no pair of values tells.
    pub(super) fn blank_between(&mut self, facts: &[TabId], c: &ColId, ctx: &Ctx) -> Out<bool> {
        let mut homes = HashSet::new();
        for c in ctx.by.iter().map(|b| &b.col).chain([c]) {
            homes.insert(self.eng.col_table(*c)?);
        }
        for t in facts {
            let path = self.eng.expanded_in(&ctx.base, *t);
            let beyond = |h: &&TabId| !path.iter().any(|(x, _)| x == *h);
            let beyond: Vec<&TabId> = homes.iter().filter(beyond).collect();
            if beyond.is_empty() {
                continue;
            }
            for (x, _) in path.iter().filter(|(x, _)| x != t) {
                let reach = self.eng.reach(&ctx.base, *x)?;
                if beyond.iter().any(|h| reach.get(**h) == Some(&true)) && self.eng.has_blank_row(*x)? {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    /// The table `t`, the members of a column, for each row of `f`: those that some row of `facts` has there.
    /// `None`: another table, or pairs the store does not list.
    pub(super) fn met(&mut self, t: &T, facts: &Facts, f: &Rc<Frame>) -> Out<Option<Tables>> {
        let T::Values(c, true) = t else {
            return Ok(None);
        };
        let ctx = Rc::clone(&f.ctx);
        let replaced = |c: &ColId| facts.replaced.contains(c);
        if ctx.by.iter().any(|b| replaced(&b.col))
            || (ctx.base.filters.iter()).any(|x| x.cols.iter().any(replaced))
        {
            return Ok(None);
        }
        // (a member as a filter takes its column away from a filter on several, and sees the rows that what is left keeps: one
        // that the cell does not list may have some there, G944)
        let loosened = |x: &Filter| match &x.kind {
            FKind::Link(l) => x.cols.contains(c) || l.cols.iter().all(|k| k == c),
            _ => x.cols.len() > 1 && x.cols.contains(c),
        };
        if facts.as_filters && ctx.base.filters.iter().any(loosened) {
            return Ok(None);
        }
        let facts = facts.tabs.as_slice();
        let plain = ctx.when.is_empty()
            && ctx.among.is_empty()
            && ctx.rowed.is_empty()
            && ctx
                .by
                .iter()
                .all(|b| b.none.is_none() && b.cols.is_none() && b.col != *c);
        // (the facts are not read for no cell: a DirectQuery table would be asked for)
        if !plain || f.n == 0 {
            return Ok(None);
        }
        let members = self.eng.col(*c)?.values.len();
        // (few pairs, and few rows to make them from, are made at once)
        let mut rows = 0usize;
        for t in facts {
            rows = rows.max(self.eng.rows(*t)?);
        }
        if members.saturating_mul(f.n) < PAIRS.get() && rows < MANY_ROWS.get() {
            return Ok(None);
        }
        // (a member that does not filter the facts sees the same rows as the others: its cell says who is listed)
        let home = self.eng.col_table(*c)?;
        for t in facts {
            if *t != home && self.eng.reach(&ctx.base, *t)?.get(home) != Some(&true) {
                return Ok(None);
            }
        }
        // (nor, but in the facts themselves, one that the cell's other filters reach: whether a blank is among the
        // members is then the cell's to say)
        if facts.iter().any(|t| *t != home) {
            let reach = self.eng.reach(&ctx.base, home)?;
            for b in &ctx.by {
                let from = self.eng.col_table(b.col)?;
                if from != home && reach.get(from) == Some(&true) {
                    return Ok(None);
                }
            }
        }
        if self.blank_between(facts, c, &ctx)? {
            return Ok(None);
        }
        let mut shown = vec![false; members];
        for code in self.eng.values_codes(&ctx.base, *c, true)? {
            if let Some(s) = shown.get_mut(code as usize) {
                *s = true;
            }
        }
        // (a filter that reaches neither the facts nor the members says nothing of a pair, and two such of one
        // table may have no row in common)
        let mut reaching = vec![false; ctx.by.len()];
        for t in facts.iter().chain([&home]) {
            let reach = self.eng.reach(&ctx.base, *t)?;
            for (r, b) in reaching.iter_mut().zip(&ctx.by) {
                let from = self.eng.col_table(b.col)?;
                *r |= from == *t || reach.get(from) == Some(&true);
            }
        }
        let by: Vec<&By> = ctx
            .by
            .iter()
            .zip(reaching)
            .filter(|(_, r)| *r)
            .map(|(b, _)| b)
            .collect();
        let mut cols: Vec<ColId> = by.iter().map(|b| b.col).collect();
        let mut own = Vec::with_capacity(cols.len());
        for b in &by {
            let map = self.map(f, &b.at)?;
            own.push(self.moved(&b.codes, &map)?);
        }
        // (the rows of the frame are the cells, or several that these filters do not tell apart)
        let parts: Vec<_> = own.iter().map(|k| (Arc::clone(k), 0)).collect();
        let alone = self.combined(f.n, &parts)?.first.len() == f.n;
        cols.push(*c);
        let listed = self.eng.listing(true, |eng| {
            let alone = eng.without_listed(&ctx.base, &cols)?;
            eng.combos(
                alone.as_ref().unwrap_or(&ctx.base),
                &cols,
                Narrowed::Own,
                Some(facts),
            )
        });
        let combos = match listed.and_then(|l| self.eng.combos_together(&ctx.base, &cols, Some(facts), l)) {
            Ok(l) => l,
            Err(e) if stops(&e) => return Err(Stop::Failed(e)),
            // (more than may be crossed)
            Err(_) => return Ok(None),
        };
        let n = combos.len();
        let width = cols.len();
        self.step(n, n.saturating_mul(width).saturating_mul(4))?;
        let all: &[u32] = &combos.codes;
        let mut codes: Vec<Arc<Vec<u32>>> = (0..width)
            .map(|k| {
                let at = |i: usize| i.saturating_mul(width).saturating_add(k);
                Arc::new(pool::table(n, |i| all.get(at(i)).copied().unwrap_or(0)))
            })
            .collect();
        let (Some(member), Some(cells)) = (codes.last().cloned(), codes.get(..own.len()).map(<[_]>::to_vec))
        else {
            return Ok(None);
        };
        let (mut rows, mut cell) = self.joined((n, cells), (f.n, own))?;
        // (unmatched rows are under a blank that the column may not have)
        let shows = |r: u32| {
            let code = member.get(r as usize).copied().unwrap_or(0);
            shown.get(code as usize) == Some(&true)
        };
        if rows.iter().any(|r| !shows(*r)) {
            (rows, cell) = rows.into_iter().zip(cell).filter(|(r, _)| shows(*r)).unzip();
        }
        let cell = Arc::new(cell);
        let mut of = Arc::clone(&member);
        if alone && rows.len() == n {
            // the codes of the cells at these rows are the list's own
            for (b, k) in by.iter().zip(&codes) {
                if self.map(f, &b.at)?.is_none() {
                    remember(
                        &mut self.moved,
                        (Arc::clone(&b.codes), Arc::clone(&cell), Arc::clone(k)),
                    );
                }
            }
            remember(
                &mut self.listed,
                Combined {
                    cols,
                    codes: std::mem::take(&mut codes),
                    combos: Rc::new(combos),
                },
            );
        } else {
            of = Arc::new(gathered(&of, &rows));
        }
        let order = Order::Codes(Arc::clone(&of));
        let rel = Rel {
            n: of.len(),
            cols: vec![Column::of(Data::Coded(self.dict(*c)?, of))],
            model: None,
        };
        let one = f.n == 1;
        Ok(Some(Tables {
            rel,
            cell: (!one).then_some(cell),
            count: f.n,
            of: None,
            err: None,
            order,
        }))
    }
}
