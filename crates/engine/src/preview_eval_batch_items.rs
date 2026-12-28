//! Calculation groups in the plan by blocks (`docs/batch-evaluation.md`, "Calculation groups"): a reference to a
//! measure is the measure's expression, or that of the item its row of the frame is under, each translated once. The rows
//! are parted by the item that applies, told by the filter context, and each part is evaluated whole.
//!
//! Role: evaluate measure cell

use super::super::super::Kind;
use super::super::super::calc::Applies;
use super::super::super::tables::number_kind;
use super::super::cols::Args;
use super::super::func::{arithmetic, of_type};
use super::super::plan::{Referred, Typed, Which, Written};
use super::*;

/// Most items within items.
const DEEPEST: usize = 48;

/// What applies to a measure, the highest precedence first.
type Applied = Vec<(usize, Applies)>;

impl Run<'_, '_, '_> {
    /// What the groups apply to a measure in each row of `f`: the different lists, and that of each row.
    fn items_applied(&mut self, f: &Rc<Frame>) -> Out<(Vec<Applied>, Vec<u32>)> {
        let mut kinds: Vec<(usize, Vec<Option<Applies>>)> = Vec::new();
        let mut parts: Vec<(Arc<Vec<u32>>, usize)> = Vec::new();
        for gi in 0..self.eng.groups.len() {
            let used = u32::try_from(gi).ok().and_then(|i| 1u64.checked_shl(i));
            let Some(used) = used else {
                return refuse("a model of many calculation groups");
            };
            if f.ctx.base.applied & used != 0 {
                continue;
            }
            let Some(g) = self.eng.groups.get(gi) else {
                continue;
            };
            let (Some(name), ord) = (g.name_col, g.ord_col) else {
                continue;
            };
            let has = |a: Applies| g.written(a).is_some().then_some(a);
            let (several, without) = (has(Applies::Multiple), has(Applies::Unfiltered));
            if !is_filtered(&f.ctx, &HashSet::from([name])) {
                if (several.is_some() || without.is_some())
                    && ord.is_some_and(|o| is_filtered(&f.ctx, &HashSet::from([o])))
                {
                    let why = "a filter on the ordinal column alone of a calculation group with selection expressions";
                    return Err(Stop::Failed(Fail::Unsupported(why.into())));
                }
                parts.push((Arc::new(vec![0; f.n]), 1));
                kinds.push((gi, vec![without]));
                continue;
            }
            let t = self.table(&T::Values(name, false), f)?;
            let c = self.rel_column(&t.rel, 0)?;
            let rows = lists(&t.cell, t.rel.n, t.count);
            let Some(g) = self.eng.groups.get(gi) else {
                continue;
            };
            let one = |i: usize| match list(&rows, i) {
                [r] => match c.get(*r as usize).as_ref() {
                    V::Text(name) => g.item_named(name),
                    _ => None,
                },
                _ => several,
            };
            kinds.push((gi, (0..t.count).map(one).collect()));
            let of = match (&t.of, t.count) {
                (_, 1) => Arc::new(vec![0; f.n]),
                (Some(of), _) => Arc::clone(of),
                (None, _) => Arc::new(pool::table(f.n, row_number)),
            };
            parts.push((of, t.count));
        }
        if f.n == 0 {
            return Ok((vec![Vec::new()], Vec::new()));
        }
        // (rows under other tables of values may be under the same item)
        let g = combined(f.n, &parts);
        let mut all: Vec<Applied> = Vec::new();
        let mut of_class = Vec::with_capacity(g.first.len());
        for r in &g.first {
            let mut one: Applied = Vec::new();
            for ((gi, what), (of, _)) in kinds.iter().zip(&parts) {
                let k = of.get(*r as usize).map_or(usize::MAX, |k| *k as usize);
                one.extend(what.get(k).copied().flatten().map(|a| (*gi, a)));
            }
            let groups = &self.eng.groups;
            one.sort_by_key(|(gi, _)| std::cmp::Reverse(groups.get(*gi).map_or(0, |g| g.precedence())));
            let at = all.iter().position(|a| *a == one).unwrap_or_else(|| {
                all.push(one);
                all.len().saturating_sub(1)
            });
            of_class.push(row_number(at));
        }
        Ok((all, gathered(&of_class, &g.of)))
    }

    /// The rows of `f` that are in part `k`, where the groups `used` are applied already.
    fn part(&self, f: &Rc<Frame>, of: &[u32], k: usize, used: u64) -> Rc<Frame> {
        let mut ctx = f.ctx.child();
        ctx.base.applied |= used;
        let ctx = Rc::new(ctx);
        let rows: Vec<u32> = (0..f.n)
            .filter(|i| of.get(*i).is_some_and(|c| *c as usize == k))
            .map(row_number)
            .collect();
        let whole = rows.len() == f.n;
        let up = (!whole).then(|| Arc::new(rows));
        let n = up.as_ref().map_or(f.n, |r| r.len());
        Frame::new(n, Some((Rc::clone(f), up)), ctx)
    }

    /// One of the expressions of a measure, in the rows of `f`.
    fn told_by(&mut self, k: usize, which: Which, f: &Rc<Frame>) -> Out<Column> {
        let items = Rc::clone(&self.items);
        let Some(x) = items.get(k).and_then(|r: &Referred| r.of(which)) else {
            return refuse("a calculation item that is not valid");
        };
        let x = match x {
            Written::Made(x) => x,
            Written::Refused(why) => return refuse(why),
        };
        // (one within itself would write over what the outer one reads)
        if self.inside.len() >= DEEPEST || self.inside.contains(&(k, which)) {
            return refuse("a calculation item within itself");
        }
        self.inside.push((k, which));
        let made = self.scalar(x, f);
        self.inside.pop();
        made
    }

    /// The values of the parts of `f`, each in its rows, as one column.
    fn put_together(&mut self, parts: Vec<Column>, of: &[u32], n: usize) -> Out<Column> {
        if let [_] = parts.as_slice() {
            return parts.into_iter().next().map_or_else(|| refuse("no part"), Ok);
        }
        self.step(n, n.saturating_mul(16))?;
        let mut place = vec![0u32; n];
        let mut met = vec![0u32; parts.len()];
        for (p, k) in place.iter_mut().zip(of) {
            if let Some(m) = met.get_mut(*k as usize) {
                *p = *m;
                *m = m.saturating_add(1);
            }
        }
        Ok(built(n, |i| {
            let c = of.get(i).and_then(|k| parts.get(*k as usize));
            let r = place.get(i).map_or(usize::MAX, |p| *p as usize);
            c.map_or(Ok(V::Blank), |c| c.read(r).map(std::borrow::Cow::into_owned))
        }))
    }

    /// The measure `k` in each row of `f`, under the calculation items there.
    pub(super) fn referred(&mut self, k: usize, f: &Rc<Frame>) -> Out<Column> {
        let same = |(at, of, _): &&(Rc<Frame>, usize, Column)| Rc::ptr_eq(at, f) && *of == k;
        if let Some((.., made)) = self.measures.iter().find(same) {
            return Ok(made.clone());
        }
        let (all, of) = self.items_applied(f)?;
        let mut parts = Vec::with_capacity(all.len());
        for (i, one) in all.iter().enumerate() {
            let (which, used) = match one.first() {
                None => (Which::Body, 0),
                Some((gi, what)) => (Which::Item(*gi, *what), 1u64 << (gi & 63)),
            };
            let inner = match (all.len(), used) {
                (1, 0) => Rc::clone(f),
                _ => self.part(f, &of, i, used),
            };
            parts.push(self.told_by(k, which, &inner)?);
        }
        let made = self.put_together(parts, &of, f.n)?;
        remember(&mut self.measures, (Rc::clone(f), k, made.clone()));
        Ok(made)
    }

    /// Arithmetic between the values `of`, by the types their expressions have under the items that apply to each row.
    pub(super) fn under_items(&mut self, t: &Typed, of: [&Column; 2], f: &Rc<Frame>) -> Out<Column> {
        let at = match t.at.rows.is_empty() {
            true => Rc::clone(f),
            false => self.calculated(&t.at, f)?.0,
        };
        let (all, class) = self.items_applied(&at)?;
        // (a question about the type itself: a value of two has none)
        let sums = matches!(t.op, "+" | "-" | "*");
        let mut kinds: Vec<(Option<Kind>, Option<Kind>)> = Vec::with_capacity(all.len());
        for one in all {
            let mut told = |x: &Expr| {
                let mut items = self.eng.type_items_of(one.clone());
                items.selected = t.selected.clone();
                let told = self
                    .eng
                    .typing_under(items, &t.env, sums, |eng| eng.type_in(x, &t.scope));
                told.map(number_kind)
            };
            let [a, b] = &t.sides;
            kinds.push((told(a), told(b)));
        }
        let mut made = Vec::with_capacity(kinds.len());
        for of in &kinds {
            made.push(match arithmetic(t.op, *of, &self.known) {
                Some(k) => k,
                None => of_type(t.op, of.0.map(|k| k == Kind::Int)),
            });
        }
        if let [k] = made.as_slice() {
            return self.applied(&of, k, f.n);
        }
        self.step(f.n, f.n.saturating_mul(16))?;
        let [a, b] = of;
        Ok(built(f.n, |i| {
            let k = class.get(i).and_then(|k| made.get(*k as usize));
            match k {
                Some(k) => k(&Args::of(&[a.read(i), b.read(i)])),
                None => Ok(V::Blank),
            }
        }))
    }

    /// The format string of the measure `k` in each row of `f`: that of the first item applied that has one, else its own.
    pub(super) fn format_of(&mut self, k: usize, f: &Rc<Frame>) -> Out<Column> {
        let (all, of) = self.items_applied(f)?;
        let items = Rc::clone(&self.items);
        let Some(own) = items.get(k) else {
            return refuse("a measure that is not there");
        };
        let mut parts = Vec::with_capacity(all.len());
        for (i, one) in all.iter().enumerate() {
            let mut used = 0u64;
            let mut found = None;
            for (gi, what) in one {
                used |= 1u64 << (gi & 63);
                if own.of(Which::Format(*gi, *what)).is_some() {
                    found = Some(Which::Format(*gi, *what));
                    break;
                }
            }
            let (which, used) = match found {
                Some(w) => (w, used),
                None => (Which::Own, 0),
            };
            if which == Which::Own && own.of(Which::Own).is_none() {
                let text = own.def.format.clone();
                parts.push(Column::constant(text.map_or(V::Blank, V::Text)));
                continue;
            }
            let inner = self.part(f, &of, i, used);
            parts.push(self.told_by(k, which, &inner)?);
        }
        self.put_together(parts, &of, f.n)
    }
}
