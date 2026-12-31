//! Calculation groups in the plan by blocks (`docs/batch-evaluation.md`, "Calculation groups"): a reference to a
//! measure is the measure's expression, or that of the item its row of the frame is under, each translated once. The rows
//! are parted by the item that applies, told by the filter context, and each part is evaluated whole.
//!
//! Role: evaluate measure cell

use super::super::super::Kind;
use super::super::super::calc::Applies;
use super::super::super::tables::{arithmetic_type, is_blank_call, number_kind};
use super::super::cols::Args;
use super::super::func::{arithmetic, of_type};
use super::super::plan::{Referred, Typed, Which, Written};
use super::*;
use bicraft_env::seams::Seam;
use bicraft_model::DataType;

/// Most items within items.
const DEEPEST: usize = super::super::super::MAX_MEASURE_DEPTH;

/// How deep a measure is when its values are kept by what their frame holds, in how many rows at most, and how many of them.
const DEEP: Seam = Seam::new("batch::items::DEEP", 4);
const FEW_ROWS: Seam = Seam::new("batch::items::FEW_ROWS", 64);
const MOST_KEPT: Seam = Seam::new("batch::items::MOST_KEPT", 1 << 15);

/// What applies to a measure, the highest precedence first.
type Applied = Vec<(usize, Applies)>;

impl Run<'_, '_, '_> {
    /// What the groups apply to a measure in each row of `f`: the different lists, and that of each row.
    fn items_applied(&mut self, f: &Rc<Frame>) -> Out<(Vec<Applied>, Vec<u32>)> {
        let mut kinds: Vec<(usize, Vec<Option<Applies>>)> = Vec::new();
        let mut parts: Vec<(Arc<Vec<u32>>, usize)> = Vec::new();
        for gi in 0..self.eng.groups.len() {
            if f.ctx.base.applied.holds(gi) {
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
        let g = self.combined(f.n, &parts)?;
        let mut all: Vec<Applied> = Vec::new();
        let mut of_class = Vec::with_capacity(g.first.len());
        for r in &g.first {
            let mut one: Applied = Vec::new();
            for ((gi, what), (of, _)) in kinds.iter().zip(&parts) {
                let k = of.get(*r as usize).map_or(usize::MAX, |k| *k as usize);
                one.extend(what.get(k).copied().flatten().map(|a| (*gi, a)));
            }
            // (`ALLSELECTED` may give back the item that is being applied)
            let mut one = f.ctx.base.applied.left_of(one)?;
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

    /// The rows of `f` that are in part `k`, where `used` is applied already.
    fn part(&self, f: &Rc<Frame>, of: &[u32], k: usize, used: &[(usize, Applies)]) -> Rc<Frame> {
        let mut ctx = f.ctx.child();
        for (gi, what) in used {
            ctx.base.applied.take(*gi, *what);
        }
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
        if self.inside.len() >= DEEPEST {
            return Err(Fail::Unsupported(self.too_deep()).into());
        }
        // (one within itself, under another item meanwhile, writes over the variables and the rows the outer one reads)
        let again = self.inside.contains(&(k, which));
        let outer = again.then(|| {
            let slots = (self.slots.clone(), self.since.clone());
            (slots, self.rows.clone(), self.written.clone())
        });
        self.inside.push((k, which));
        let made = self.scalar(x, f);
        self.inside.pop();
        if let Some((slots, rows, written)) = outer {
            ((self.slots, self.since), self.rows, self.written) = (slots, rows, written);
        }
        made
    }

    /// Why the measures being read are too many: a calculation item within itself, where there is one.
    fn too_deep(&self) -> String {
        let mut last = self.inside.iter().rev();
        let item = last.find_map(|at| match at.1 {
            Which::Item(gi, what) if self.inside.iter().filter(|x| *x == at).nth(1).is_some() => {
                self.eng.groups.get(gi).map(|g| g.name_of(what).to_string())
            }
            _ => None,
        });
        match item {
            None => "measure references nest too deeply".into(),
            Some(name) => format!(
                "measure references nest too deeply: the calculation item \"{name}\" is applied within itself without end: name in ALLSELECTED(…) the tables or \
                 columns of the total, and in CALCULATE an item that does not come back to this one"
            ),
        }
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
        let deep = self.deep(k, f)?;
        if let Some(made) = deep.as_ref().and_then(|d| self.deep.get(d)) {
            return Ok(made.clone());
        }
        let drawn = self.eng.drawn;
        let (all, of) = self.items_applied(f)?;
        let mut parts = Vec::with_capacity(all.len());
        for (i, one) in all.iter().enumerate() {
            let (which, used) = match one.first() {
                None => (Which::Body, &[][..]),
                Some((gi, what)) => (Which::Item(*gi, *what), one.get(..1).unwrap_or_default()),
            };
            let inner = match (all.len(), used) {
                (1, []) => Rc::clone(f),
                _ => self.part(f, &of, i, used),
            };
            parts.push(self.told_by(k, which, &inner)?);
        }
        let made = self.put_together(parts, &of, f.n)?;
        self.remembers(f);
        remember(&mut self.measures, (Rc::clone(f), k, made.clone()));
        if let Some(deep) = deep.filter(|_| self.eng.drawn == drawn && !made.fails()) {
            if self.deep.len() >= MOST_KEPT.get() {
                self.deep.clear();
                self.deep_bytes = 0;
            }
            let codes = deep.by.iter().map(|(_, k)| k.len().saturating_mul(4));
            let bytes = codes.fold(made.bytes(), usize::saturating_add);
            self.deep_bytes = self.deep_bytes.saturating_add(bytes);
            self.deep.insert(deep, made.clone());
        }
        Ok(made)
    }

    /// What the values of the measure `k` in `f` are kept by, where measures are deep in others: paths are few above, and what
    /// everyday measures ask costs nothing for it. `None`: they depend on more, or the rows are many.
    fn deep(&mut self, k: usize, f: &Rc<Frame>) -> Out<Option<Deep>> {
        // (without calculation groups, one referred to is deep already)
        let least = if self.eng.groups.is_empty() { 0 } else { DEEP.get() };
        if self.inside.len() < least || f.n > FEW_ROWS.get() {
            return Ok(None);
        }
        let ctx = Rc::clone(&f.ctx);
        let plain = |b: &By| b.none.is_none() && b.cols.is_none() && b.parts.is_none();
        let told =
            ctx.when.is_empty() && ctx.among.is_empty() && ctx.rowed.is_empty() && ctx.links.is_empty();
        let items = Rc::clone(&self.items);
        let (true, Some(r)) = (told && ctx.by.iter().all(plain), items.get(k)) else {
            return Ok(None);
        };
        let Some(of) = self.eng.known_by(&r.def, &ctx.base)? else {
            return Ok(None);
        };
        let mut by = Vec::with_capacity(ctx.by.len());
        for b in &ctx.by {
            let map = self.map(f, &b.at)?;
            by.push((b.col, self.moved(&b.codes, &map)?.to_vec()));
        }
        Ok(Some(Deep { of, rows: f.n, by }))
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
                self.eng
                    .typing_under(items, &t.env, sums, |eng| eng.type_in(x, &t.scope))
            };
            let [a, b] = &t.sides;
            let mut left = told(a);
            // (a blank among the operands of a chain is a whole number)
            let mut beside = |x: &Expr| match is_blank_call(x) {
                true => Some(DataType::Int64),
                false => told(x),
            };
            if t.upto > 0 {
                left = beside(a);
            }
            for (op, x) in t.chain.iter().take(t.upto) {
                left = match *op {
                    "&&" | "||" => Some(DataType::Boolean),
                    "&" => Some(DataType::String),
                    op => (left.zip(beside(x))).map(|(a, b)| arithmetic_type(op, a, b)),
                };
            }
            kinds.push((left.map(number_kind), told(b).map(number_kind)));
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
            let mut used = 0usize;
            let mut found = None;
            for (gi, what) in one {
                used = used.saturating_add(1);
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
            let inner = self.part(f, &of, i, one.get(..used).unwrap_or_default());
            parts.push(self.told_by(k, which, &inner)?);
        }
        self.put_together(parts, &of, f.n)
    }
}
