//! Conditions with a value of each cell as runs of places, in the plan by blocks (`docs/dev/engine.md`, "A filter
//! stays a condition"): `x > w` keeps the values after `w` in the order of the column, so that one scan by the
//! column compared answers
//! every cell, each adding the groups between two places. Where rows lead to several members of a column, a
//! filter or a condition on it keeps classes of rows, which are runs of the places of their key.
//!
//! Role: aggregate column value (fast-path)

use super::super::super::storage::batch_lists::Lists as Listed;
use super::super::super::storage::fan::Fan;
use super::*;
use bicraft_env::seams::Seam;

/// Most groups of the scan for each row of its table: past these a pass that reads each row once is better.
const GROUPS: Seam = Seam::new("batch::places::GROUPS", 1);

/// Groups made whatever the rows.
const FEW_GROUPS: Seam = Seam::new("batch::places::FEW_GROUPS", 1 << 16);

/// Least and most of what a cell keeps, both kept.
type Limits = (f64, f64);

/// What keeps nothing.
const NOTHING: Limits = (f64::INFINITY, f64::NEG_INFINITY);

impl Run<'_, '_, '_> {
    /// The limits that the comparisons `tests` of one column set in each row of `f`. `None`: one of them is no order of numbers, or
    /// a value is none that a double holds.
    pub(super) fn limits(&mut self, tests: &[&When], f: &Rc<Frame>) -> Out<Option<Vec<Limits>>> {
        let mut limits = vec![(f64::NEG_INFINITY, f64::INFINITY); f.n];
        for w in tests {
            if !matches!(w.op, "<" | "<=" | ">" | ">=" | "=") {
                return Ok(None);
            }
            // (NaN has no place among numbers)
            if self.eng.col(w.col)?.holds_nan() {
                return Ok(None);
            }
            let map = self.map(f, &w.at)?;
            let bound = self.at(&w.value, &map)?;
            let number = |v: &V| matches!(v, V::Num(_) | V::Date(_) | V::Cur(_) | V::Blank);
            let plain = match &bound.data {
                Data::Nums(..) | Data::Units(..) => true,
                Data::Const(v) => number(v),
                Data::Coded(d, _) => matches!(d.all().data, Data::Nums(..) | Data::Units(..)),
                _ => false,
            };
            let Some((xs, blank)) = doubles(&bound, f.n).filter(|_| plain && !bound.fails()) else {
                return Ok(None);
            };
            // (a blank is zero beside a number)
            let at = |i: usize| match blank.as_ref().and_then(|b| b.get(i)) {
                Some(true) => 0.0,
                _ => xs.get(i).copied().unwrap_or(0.0),
            };
            if (0..f.n).any(|i| !at(i).is_finite() || whole::is_past(at(i))) {
                return Ok(None);
            }
            for (i, (least, most)) in limits.iter_mut().enumerate() {
                let x = at(i);
                match w.op {
                    "<" => *most = most.min(x.next_down()),
                    "<=" => *most = most.min(x),
                    ">=" => *least = least.max(x),
                    ">" => *least = least.max(x.next_up()),
                    _ => (*least, *most) = (least.max(x), most.min(x)),
                }
            }
        }
        Ok(Some(limits))
    }

    /// `f` without the conditions on a column that its rows have one value of: a row whose value does not meet one sees
    /// nothing. `None`: there is none.
    pub(super) fn settled_by_value(&mut self, f: &Rc<Frame>) -> Out<Option<Rc<Frame>>> {
        let ctx = Rc::clone(&f.ctx);
        let known = |w: &When| ctx.by.iter().position(|b| b.col == w.col);
        if !ctx.when.iter().any(|w| known(w).is_some()) {
            return Ok(None);
        }
        let (mut by, mut when) = (ctx.by.clone(), Vec::new());
        for w in &ctx.when {
            let Some(b) = known(w).and_then(|i| by.get_mut(i)) else {
                when.push(w.clone());
                continue;
            };
            let map = self.map(f, &b.at)?;
            let codes = self.moved(&b.codes, &map)?;
            let own = Column::of(Data::Coded(self.dict(w.col)?, Arc::clone(&codes)));
            let to = self.map(f, &w.at)?;
            let with = self.at(&w.value, &to)?;
            // (a value that cannot be compared is the filter's error already: such a row sees nothing)
            let met = self.applied(&[&own, &with], &w.test, f.n)?.split().0;
            let blank = self.holds_blank(w.col)?;
            let had = b.none.clone();
            let none = pool::table(f.n, |i| {
                let hidden = !blank && codes.get(i) == Some(&0);
                let was = had.as_ref().is_some_and(|h| h.get(place(&map, i)) == Some(&true));
                hidden || was || !truth(&met.get(i)).unwrap_or(false)
            });
            *b = By {
                col: b.col,
                at: Rc::clone(f),
                codes,
                none: Some(Arc::new(none)),
                cols: b.cols.clone(),
                // (it says more than the rows it was made of, which go on leading where they did)
                from: b.from.clone().map(rows::Origin::less),
                parts: b.parts.clone(),
            };
        }
        let under = Ctx {
            by,
            when,
            ..ctx.child()
        };
        Ok(Some(Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(under))))
    }

    /// The numbers of the codes of `c` and whether a condition that a blank meets keeps it. `None`: other values.
    pub(super) fn numbers_of_codes(&mut self, c: ColId) -> Out<Option<Vec<f64>>> {
        let d = self.dict(c)?;
        let n = d.len();
        if !matches!(d.all().data, Data::Nums(..) | Data::Units(..)) {
            return Ok(None);
        }
        let Some((mut xs, blank)) = doubles(d.all(), n) else {
            return Ok(None);
        };
        // (a blank is zero, where it is one of the column's values)
        let holds = self.holds_blank(c)?;
        for (x, _) in xs
            .iter_mut()
            .zip(blank.iter().flat_map(|b| b.iter()))
            .filter(|(_, b)| **b)
        {
            *x = if holds { 0.0 } else { f64::NAN };
        }
        if !holds && let Some(x) = xs.first_mut() {
            *x = f64::NAN;
        }
        let past = |x: &f64| x.is_infinite() || whole::is_past(*x);
        Ok((!xs.iter().any(past)).then_some(xs))
    }

    /// The values of `c` within the limits of each row of `f`, as a list for each different two limits.
    fn listed_between(&mut self, c: ColId, tests: &[&When], f: &Rc<Frame>) -> Out<Option<lists::Among>> {
        let Some(limits) = self.limits(tests, f)? else {
            return Ok(None);
        };
        let Some(xs) = self.numbers_of_codes(c)? else {
            return Ok(None);
        };
        // (the blank among the numbers, where its zero is; what is none of the values last)
        let mut order: Vec<u32> = (0..xs.len()).map(row_number).collect();
        let x = |k: &u32| xs.get(*k as usize).copied().unwrap_or(f64::NAN);
        self.step(order.len(), order.len().saturating_mul(4))?;
        let looks = pool::Looks::default();
        order.sort_by(|a, b| {
            looks.step();
            match (x(a), x(b)) {
                (a, b) if a.is_nan() || b.is_nan() => a.is_nan().cmp(&b.is_nan()),
                (a, b) => a.partial_cmp(&b).unwrap_or(std::cmp::Ordering::Equal),
            }
        });
        let held = order.partition_point(|k| !x(k).is_nan());
        let order_of = order.get(..held).unwrap_or_default();
        let g = grouped::<_, std::hash::DefaultHasher>(f.n, |i| {
            let (a, b) = limits.get(i).copied().unwrap_or(NOTHING);
            (a.to_bits(), b.to_bits())
        });
        let (mut first, mut runs) = (vec![0u32], Vec::new());
        for r in &g.first {
            let (least, most) = limits.get(*r as usize).copied().unwrap_or(NOTHING);
            let from = order_of.partition_point(|k| x(k) < least);
            let to = order_of.partition_point(|k| x(k) <= most);
            if from < to {
                runs.push((row_number(from), row_number(to)));
            }
            first.push(row_number(runs.len()));
        }
        Ok(Some(lists::Among {
            col: c,
            cols: Rc::new(HashSet::from([c])),
            at: Rc::clone(f),
            of: Arc::new(g.of),
            lists: Rc::new(Listed::new(c, Arc::new(order), (first, runs))),
            from: None,
            led: false,
            parts: None,
            rows: None,
            of_cell: false,
        }))
    }

    /// The classes of `fan` that have a member with the values `by` of a row of `f`, which its conditions `tests` keep: the
    /// different things asked, by row, and the classes of each. `None`: more than `most` to go through.
    pub(super) fn asked_of(
        &mut self,
        fan: &Fan,
        by: &[(ColId, Codes)],
        tests: &[&When],
        most: usize,
        f: &Rc<Frame>,
    ) -> Out<Option<(Vec<u32>, Lists)>> {
        let mut parts: Vec<(Codes, usize)> = by.iter().map(|(_, k)| (Arc::clone(k), 0)).collect();
        for w in tests {
            let map = self.map(f, &w.at)?;
            let v = self.at(&w.value, &map)?;
            if v.fails() || !self.told_apart(&v, f.n, &mut parts) {
                return Ok(None);
            }
        }
        self.step(f.n.saturating_mul(parts.len().max(1)), f.n.saturating_mul(8))?;
        let g = self.combined(f.n, &parts)?;
        // the members by the values asked for, and the classes each is in
        let place = |c: ColId| fan.cols().iter().position(|x| *x == c);
        let code = |m: usize, i: usize| fan.member(row_number(m)).get(i).copied().unwrap_or(NONE);
        let at: Option<Vec<(usize, &Codes)>> = by.iter().map(|(c, k)| Some((place(*c)?, k))).collect();
        let Some(at) = at else { return Ok(None) };
        let members = fan.members();
        let mut of_codes: HashMap<Vec<u32>, Vec<u32>> = HashMap::new();
        for m in 0..members {
            let key = at.iter().map(|(i, _)| code(m, *i)).collect();
            of_codes.entry(key).or_default().push(row_number(m));
        }
        let (mut member, mut class) = (Vec::with_capacity(fan.listed()), Vec::with_capacity(fan.listed()));
        for k in 0..fan.classes() {
            member.extend_from_slice(fan.list(k));
            class.resize(member.len(), row_number(k));
        }
        self.step(
            member.len().saturating_add(members),
            member.len().saturating_mul(12),
        )?;
        let of_member = super::lists(&Some(Arc::new(member.clone())), member.len(), members);
        let of_member: Lists = (of_member.0, gathered(&class, &of_member.1));
        let (mut first, mut all) = (vec![0u32], Vec::new());
        let mut work = 0usize;
        let mut met: Vec<u32> = Vec::new();
        for r in &g.first {
            let r = *r as usize;
            let key: Vec<u32> = at.iter().map(|(_, k)| k.get(r).copied().unwrap_or(0)).collect();
            let mut own = of_codes.get(&key).cloned().unwrap_or_default();
            work = work.saturating_add(own.len());
            for w in tests {
                let Some(i) = place(w.col) else { return Ok(None) };
                let to = self.map(f, &w.at)?;
                let kept = self.values_kept(w, super::place(&to, r))?;
                let FKind::Codes(allowed) = &kept.kind else {
                    return Ok(None);
                };
                work = work.saturating_add(allowed.len());
                own.retain(|m| allowed.get(code(*m as usize, i) as usize) == Some(&true));
            }
            met.clear();
            for m in &own {
                met.extend_from_slice(list(&of_member, *m as usize));
            }
            work = work.saturating_add(met.len());
            if work > most {
                return Ok(None);
            }
            met.sort_unstable();
            met.dedup();
            all.extend_from_slice(&met);
            first.push(row_number(all.len()));
        }
        self.step(work, all.len().saturating_mul(4))?;
        Ok(Some((g.of, (first, all))))
    }

    /// The keys by which the rows of a table lead to a member that a row of `f` asks for and that its conditions keep, as a
    /// list for each different thing asked: the classes of `fan` are runs of the keys' places.
    fn listed_classes(
        &mut self,
        fan: &Fan,
        by: &[(ColId, Codes)],
        tests: &[&When],
        most: usize,
        f: &Rc<Frame>,
    ) -> Out<Option<lists::Among>> {
        let Some((of, classes)) = self.asked_of(fan, by, tests, most, f)? else {
            return Ok(None);
        };
        // the keys in the order of their classes
        let keys = self.dict(fan.reads())?.len();
        let class_of: Vec<u32> = match fan.classes_of_codes() {
            Some(map) => (0..keys).map(|k| map.get(k).copied().unwrap_or(0)).collect(),
            None => (0..keys).map(row_number).collect(),
        };
        self.step(keys, keys.saturating_mul(8))?;
        let (starts, order) = super::lists(&Some(Arc::new(class_of)), keys, fan.classes());
        let (mut first, mut runs) = (vec![0u32], Vec::<(u32, u32)>::new());
        for k in 0..classes.0.len().saturating_sub(1) {
            let start = runs.len();
            for class in list(&classes, k) {
                let at = |k: usize| starts.get(k).copied().unwrap_or(0);
                let (a, b) = (at(*class as usize), at((*class as usize).saturating_add(1)));
                match runs.get_mut(start..).and_then(<[_]>::last_mut) {
                    _ if a == b => {}
                    Some(last) if last.1 == a => last.1 = b,
                    _ => runs.push((a, b)),
                }
            }
            first.push(row_number(runs.len()));
        }
        Ok(Some(lists::Among {
            col: fan.reads(),
            cols: Rc::new(HashSet::from([fan.reads()])),
            at: Rc::clone(f),
            of: Arc::new(of),
            lists: Rc::new(Listed::new(fan.reads(), Arc::new(order), (first, runs))),
            from: None,
            led: false,
            parts: None,
            rows: None,
            of_cell: false,
        }))
    }

    /// `agg(c)` in each row of `f`, whose conditions compare columns with values of the row, from one scan by the columns
    /// compared too, each condition being a run of places in its column's order. `None`: more groups than rows, or a
    /// comparison that is no run.
    pub(super) fn aggregated_by_places(&mut self, agg: Agg, c: ColId, f: &Rc<Frame>) -> Out<Option<Column>> {
        let ctx = Rc::clone(&f.ctx);
        let t = self.eng.col_table(c)?;
        if !(ctx.among.is_empty() && ctx.rowed.is_empty()) || bridge::way_is_asked() {
            return Ok(None);
        }
        let on = self.tests_on(f, t)?;
        let tests: Vec<&When> = on.iter().filter_map(|i| ctx.when.get(*i)).collect();
        let rows = self.eng.rows(t)?;
        let several = self.several(f, t)?;
        let fans = match several.is_empty() {
            true => None,
            false => match self.members(&ctx.base, t, &several, f.n)? {
                Some(fans) => Some(fans),
                None => return Ok(None),
            },
        };
        let fans: &[Fan] = fans.as_ref().map_or(&[], |f| f.as_slice());
        // the columns the scan is to group by, before anything is made
        let reach = self.eng.reach(&ctx.base, t)?;
        let mut groups = 1usize;
        let mut left = Vec::new();
        for b in ctx.telling(self.eng, t, &reach) {
            if !several.contains(&b.col) {
                groups = groups.saturating_mul(self.dict(b.col)?.len().max(1));
                left.push(b.clone());
            }
        }
        let mut compared: Vec<ColId> = Vec::new();
        for w in tests.iter().filter(|w| !several.contains(&w.col)) {
            if !compared.contains(&w.col) {
                compared.push(w.col);
            }
        }
        let read = compared.iter().copied().chain(fans.iter().map(Fan::reads));
        let read: Vec<ColId> = read.collect();
        // (each a list of its own: of two on one column the cells would see the rows of either)
        if read
            .iter()
            .enumerate()
            .any(|(i, c)| read.iter().take(i).any(|x| x == c))
            || left.iter().any(|b| read.contains(&b.col))
            || read.len() > 1
        {
            return Ok(None);
        }
        for c in &read {
            groups = groups.saturating_mul(self.dict(*c)?.len().max(1));
        }
        if groups > rows.saturating_mul(GROUPS.get()).max(FEW_GROUPS.get()) {
            return Ok(None);
        }
        let mut among = Vec::with_capacity(read.len());
        for c in compared {
            let own: Vec<&When> = tests.iter().copied().filter(|w| w.col == c).collect();
            let Some(a) = self.listed_between(c, &own, f)? else {
                return Ok(None);
            };
            among.push(a);
        }
        let by = self.reaching(f, t)?;
        for fan in fans {
            let own: Vec<(ColId, Codes)> = by
                .iter()
                .filter(|(c, _)| fan.cols().contains(c))
                .cloned()
                .collect();
            let on: Vec<&When> = tests
                .iter()
                .copied()
                .filter(|w| fan.cols().contains(&w.col))
                .collect();
            let Some(a) = self.listed_classes(fan, &own, &on, rows.max(FEW_GROUPS.get()), f)? else {
                return Ok(None);
            };
            among.push(a);
        }
        // (a value that the column does not hold sees nothing, whichever way its rows are read)
        let blind = self.blind(f, t)?;
        let under = Ctx {
            by: left,
            when: Vec::new(),
            among,
            ..ctx.child()
        };
        let g = Frame::new(f.n, Some((Rc::clone(f), None)), Rc::new(under));
        let made = match self.aggregated(agg, c, &g) {
            // (lists that the store does not group by: another way)
            Err(Stop::Refused(_)) => return Ok(None),
            made => made?,
        };
        filters::took(filters::Taken::Places);
        Ok(Some(match blind {
            None => made,
            Some(b) => built(f.n, |i| match b.get(i) {
                Some(true) => Ok(V::Blank),
                _ => made.read(i).map(std::borrow::Cow::into_owned),
            }),
        }))
    }
}
