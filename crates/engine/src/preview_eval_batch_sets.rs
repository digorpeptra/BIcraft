//! Sets of tables (`UNION`, `INTERSECT`, `EXCEPT`) and values read in their order (`CONCATENATEX`, `MEDIANX`, percentiles) in the
//! plan by blocks (`docs/batch-evaluation.md`): each once for all the cells, the rows of each cell apart.
//!
//! Role: evaluate dax-expression table

use super::super::super::pieces::too_long;
use super::super::super::text::MAX_TEXT;
use super::super::super::{text_of, whole_median};
use super::super::plan::{InOrder, Ordered, Read, SetOf};
use super::*;
use crate::preview::Nth;
use crate::preview::TextOrder;

/// The first spelling of the texts that are one value in a cell.
type Spellings = HashMap<(u32, bicraft_vertipaq::system::EquivalenceKey), String>;

impl Run<'_, '_, '_> {
    /// The rows of the tables `ts` together, or those of the first that the second has or not.
    pub(super) fn set(&mut self, how: SetOf, ts: &[T], own: &[bool], f: &Rc<Frame>) -> Out<Tables> {
        let mut parts: Vec<(Rel, Arc<Vec<u32>>)> = Vec::with_capacity(ts.len());
        let (mut failing, mut orders) = (None, Vec::with_capacity(ts.len()));
        for t in ts {
            let t = self.table(t, f)?;
            failing = either(failing, t.failing(f.n));
            let (cell, picked) = self.spread(&t, f.n)?;
            let rel = self.rel_at(&t.rel, &picked)?;
            let cols = (0..self.width(&rel))
                .map(|i| self.rel_column(&rel, i))
                .collect::<Out<Vec<_>>>()?;
            orders.push(t.order.at(&picked));
            let n = rel.n;
            let cell = cell.unwrap_or_else(|| Arc::new(pool::table(n, row_number)));
            let rel = Rel { n, cols, model: None };
            parts.push((rel, cell));
        }
        let made = |rel: Rel, cell: Vec<u32>, order: Order| Tables {
            rel,
            cell: Some(Arc::new(cell)),
            count: f.n,
            of: None,
            err: failing,
            order,
        };
        if how == SetOf::Union {
            let cell: Vec<u32> = parts.iter().flat_map(|(_, c)| c.iter().copied()).collect();
            let rels: Vec<Rel> = parts.into_iter().map(|(r, _)| r).collect();
            // (the rows of the first, then those of the next)
            let which = rels.iter().enumerate();
            let which = which
                .flat_map(|(k, r)| std::iter::repeat_n(row_number(k), r.n))
                .collect();
            let each = rels
                .iter()
                .zip(&orders)
                .flat_map(|(r, o)| (0..r.n).map(|i| o.place(i)));
            let order = Order::After(Arc::new(which), Arc::new(each.collect()));
            let mut rel = self.one_after_another(&rels)?;
            for (c, _) in rel.cols.iter_mut().zip(own).filter(|(_, own)| **own) {
                if let Some(once) = self.one_spelling_each(c, rel.n, &cell, &order)? {
                    *c = once;
                }
            }
            return Ok(made(rel, cell, order));
        }
        let [(a, x), (b, y)] = parts.as_slice() else {
            return refuse("a set of other than two tables");
        };
        // the rows of both, numbered by what they hold
        let mut keys: Vec<(Codes, Codes)> = vec![(Arc::clone(x), Arc::clone(y))];
        for (c, d) in a.cols.iter().zip(&b.cols) {
            keys.push(self.same_numbers(c, a.n, d, b.n)?);
        }
        let n = a.n.saturating_add(b.n);
        let parts: Vec<(Arc<Vec<u32>>, usize)> = keys
            .iter()
            .map(|(l, r)| {
                let of = |i: usize| match i.checked_sub(a.n) {
                    None => l.get(i).copied().unwrap_or(0),
                    Some(i) => r.get(i).copied().unwrap_or(0),
                };
                (Arc::new(pool::table(n, of)), 0)
            })
            .collect();
        self.step(n.saturating_mul(parts.len()), n.saturating_mul(8))?;
        let g = self.combined(n, &parts)?;
        let (left, right) = g.of.split_at(a.n.min(g.of.len()));
        let mut there = vec![false; g.first.len()];
        for k in right {
            if let Some(t) = there.get_mut(*k as usize) {
                *t = true;
            }
        }
        let keep = how == SetOf::Both;
        let rows = (0u32..).zip(left);
        let rows = rows
            .filter(|(_, k)| there.get(**k as usize) == Some(&keep))
            .map(|(i, _)| i);
        let rows: Vec<u32> = rows.collect();
        let cell = gathered(x, &rows);
        let rows = Some(Arc::new(rows));
        let mut rel = self.rel_at(a, &rows)?;
        if how == SetOf::Both {
            // (spelled as the second table spells them first)
            let second = orders.get(1).cloned().unwrap_or_default();
            for ((c, d), _) in rel.cols.iter_mut().zip(&b.cols).zip(own).filter(|(_, own)| **own) {
                if !c.holds_texts(rel.n) {
                    continue;
                }
                let first = self.first_spellings(d, b.n, y, &second)?;
                let keys = self.keys();
                let n = rel.n;
                let as_there = built(n, |i| {
                    let v = c.get(i).into_owned();
                    let V::Text(t) = &v else { return Ok(v) };
                    let k = (cell.get(i).copied().unwrap_or(0), keys.equivalence_key(t));
                    Ok(first.get(&k).map_or(v, |t| V::Text(t.clone())))
                });
                *c = as_there;
            }
        }
        let order = orders.first().map_or(Order::Same, |o| o.at(&rows));
        Ok(made(rel, cell, order))
    }

    /// The values of an expression over the rows of a table, read in their order.
    pub(super) fn listed_values(&mut self, l: &Ordered, f: &Rc<Frame>) -> Out<Column> {
        if let Some(made) = self.column_at(l, f)? {
            return Ok(made);
        }
        let with = match &l.with {
            Some(x) => self.scalar(x, f)?,
            None => Column::constant(V::Blank),
        };
        if let Some(made) = self.numbers_at(l, &with, f)? {
            return Ok(made);
        }
        let mut t = self.table(&l.table, f)?;
        // (what stands between the values, or the place asked for, may differ in rows that have one table)
        if !matches!(with.data, Data::Const(_)) && !(t.of.is_none() && t.count == f.n) {
            let (cell, picked) = self.spread(&t, f.n)?;
            t = Tables {
                rel: self.rel_at(&t.rel, &picked)?,
                cell,
                count: f.n,
                of: None,
                err: t.failing(f.n),
                order: t.order.at(&picked),
            };
        }
        let needs = self.outer(l.rows, |r, n| {
            r.needs_x(&l.body, &HashSet::new(), n);
            l.keys.iter().for_each(|(x, _)| r.needs_x(x, &HashSet::new(), n));
        });
        let (inner, t) = self.opened(t, l.rows, f, &needs)?;
        // (the first row in error tells it, its value before its keys)
        let (c, mut err) = self.scalar(&l.body, &inner)?.split();
        let mut order = Vec::with_capacity(l.keys.len());
        let mut unlike: Vec<(usize, Column)> = Vec::new();
        for (x, desc) in &l.keys {
            let (k, own) = self.scalar(x, &inner)?.split();
            err = either(err, own);
            if of_two_types(&k, t.rel.n) {
                unlike.push((order.len(), k.clone()));
            }
            order.push(self.order(&k, t.rel.n, *desc, BlankAt::Same)?);
            // (a blank ties with a zero, and comes before it: G942)
            if matches!(l.read, Read::Joined) {
                let first = |i: usize| k.get(i).is_blank() != *desc;
                order.push((0..t.rel.n).map(|i| u64::from(!first(i))).collect());
            }
        }
        let rows = lists(&t.cell, t.rel.n, t.count);
        self.step(t.rel.n.saturating_mul(4), t.count.saturating_mul(32))?;
        let made = match l.read {
            Read::Joined => {
                // (texts that the order asked for does not tell apart come in the order of the table)
                if tied(&c, &rows, t.count, &order) {
                    order.push(self.turns(&t, &rows));
                }
                let lang = self.known.lang;
                built(t.count, |i| {
                    // (a text has no place beside a number)
                    for (k, keys) in &unlike {
                        never_compared(keys, order.get(..*k).unwrap_or_default(), list(&rows, i), lang)?;
                    }
                    joined_text(&c, &with, list(&rows, i), &order, i)
                })
            }
            Read::Statistic(up) => {
                let order = match self.in_order(l.order, &t) {
                    Err(Stop::Refused(_)) => self.turns(&t, &rows),
                    order => order?,
                };
                built(t.count, |i| in_turn(up, &c, list(&rows, i), &order))
            }
            Read::Nth(up) => built(t.count, |i| nth(up, &c, &with, list(&rows, i), i)),
        };
        let err = t.with_rows(err);
        self.told(&made.after(err), &t, f)
    }

    /// The first spelling of each text of `c` in each cell, in the evaluator's order: of `n` rows, `cell` that of each.
    fn first_spellings(&mut self, c: &Column, n: usize, cell: &[u32], order: &Order) -> Out<Spellings> {
        self.step(n.saturating_mul(4), n.saturating_mul(8))?;
        let mut rows: Vec<u32> = (0..n).map(row_number).collect();
        if !matches!(order, Order::Same) {
            order.sort(&mut rows);
        }
        let keys = self.keys();
        let mut first = Spellings::new();
        for r in rows {
            if let V::Text(t) = c.get(r as usize).as_ref() {
                let k = (
                    cell.get(r as usize).copied().unwrap_or(0),
                    keys.equivalence_key(t),
                );
                first.entry(k).or_insert_with(|| t.clone());
            }
        }
        Ok(first)
    }

    /// `c` with the texts that are one value in a cell spelled one way, the first met; `None`: they are.
    fn one_spelling_each(
        &mut self,
        c: &Column,
        n: usize,
        cell: &[u32],
        order: &Order,
    ) -> Out<Option<Column>> {
        if !c.holds_texts(n) {
            return Ok(None);
        }
        let first = self.first_spellings(c, n, cell, order)?;
        let keys = self.keys();
        let spelled = |i: usize| match c.get(i).as_ref() {
            V::Text(t) => {
                let k = (cell.get(i).copied().unwrap_or(0), keys.equivalence_key(t));
                first.get(&k).filter(|s| *s != t).cloned()
            }
            _ => None,
        };
        if (0..n).all(|i| spelled(i).is_none()) {
            return Ok(None);
        }
        Ok(Some(built(n, |i| match spelled(i) {
            Some(t) => Ok(V::Text(t)),
            None => c.read(i).map(std::borrow::Cow::into_owned),
        })))
    }

    /// The turn of each row of `t` among those of its table, `rows`.
    fn turns(&self, t: &Tables, rows: &Lists) -> Vec<u64> {
        let mut turn = vec![0u64; t.rel.n];
        for k in 0..t.count {
            let mut own = list(rows, k).to_vec();
            t.order.sort(&mut own);
            for (i, r) in (0u64..).zip(own).looking() {
                if let Some(slot) = turn.get_mut(r as usize) {
                    *slot = i;
                }
            }
        }
        turn
    }

    /// Where each row of `t` comes in the evaluator's table.
    fn in_order(&mut self, order: InOrder, t: &Tables) -> Out<Vec<u64>> {
        let codes = match (order, &t.rel.model) {
            (InOrder::Rows, Some((_, None))) => return Ok((0..t.rel.n as u64).collect()),
            (InOrder::Rows, Some((_, Some(rows)))) => Arc::clone(rows),
            // (the values of a column come in the order of their codes)
            (InOrder::Codes, _) => match self.rel_column(&t.rel, 0)?.data {
                Data::Coded(_, codes) => codes,
                _ => return refuse("rows read in an order that is not told"),
            },
            _ => return refuse("rows read in an order that is not told"),
        };
        Ok(codes.iter().map(|c| u64::from(*c)).collect())
    }
}

fn of_texts(up: &str) -> Wrong {
    Wrong::new(Fail::dax(format!("{up}() of text values")))
}

/// A statistic of the numbers of `c` at `rows`, taken in the order `order`.
fn in_turn(up: &'static str, c: &Column, rows: &[u32], order: &[u64]) -> Result<V, Wrong> {
    let mut rows = rows.to_vec();
    let looks = pool::Looks::default();
    rows.sort_by_key(|r| {
        looks.step();
        order.get(*r as usize).copied().unwrap_or(0)
    });
    let mut xs = Vec::with_capacity(rows.len());
    for r in rows.into_iter().looking() {
        let v = c.read(r as usize)?;
        match v.as_ref() {
            V::Blank => {}
            V::Text(_) => return Err(of_texts(up)),
            v => xs.extend(super::super::super::num(v)?),
        }
    }
    pool::look();
    Ok(super::super::super::more::statistic(up, &xs)?)
}

/// The texts of `c` at `rows` in the order `keys`, that of `with` between them.
fn joined_text(c: &Column, with: &Column, rows: &[u32], keys: &[Vec<u64>], cell: usize) -> Result<V, Wrong> {
    if rows.is_empty() {
        return Ok(V::Blank);
    }
    let key = |r: u32| keys.iter().map(move |k| k.get(r as usize).copied().unwrap_or(0));
    let mut rows = rows.to_vec();
    let looks = pool::Looks::default();
    rows.sort_by(|a, b| {
        looks.step();
        key(*a).cmp(key(*b))
    });
    let mut out = String::new();
    let between = text_of(with.read(cell)?.as_ref());
    for (i, r) in rows.iter().enumerate().looking() {
        let text = text_of(c.read(*r as usize)?.as_ref());
        if i > 0 {
            out.push_str(&between);
        }
        out.push_str(&text);
        if out.len() > MAX_TEXT {
            return Err(Wrong::new(too_long()));
        }
    }
    Ok(V::Text(out))
}

/// Whether rows of `c` that the order `keys` does not tell apart are other texts: they come in the order of the evaluator's
/// table, which is not told here.
fn tied(c: &Column, rows: &Lists, count: usize, keys: &[Vec<u64>]) -> bool {
    let key = |r: u32| keys.iter().map(move |k| k.get(r as usize).copied().unwrap_or(0));
    let one = |i: usize| {
        let mut rows = list(rows, i).to_vec();
        let looks = pool::Looks::default();
        rows.sort_by(|a, b| {
            looks.step();
            key(*a).cmp(key(*b))
        });
        let text = |r: u32| text_of(&c.get(r as usize));
        let next = rows.iter().zip(rows.iter().skip(1));
        next.into_iter()
            .any(|(a, b)| key(*a).eq(key(*b)) && text(*a) != text(*b))
    };
    (0..count).any(one)
}

/// The median or a percentile (`k`) of the numbers of `c` at `rows`.
fn nth(up: &'static str, c: &Column, k: &Column, rows: &[u32], cell: usize) -> Result<V, Wrong> {
    let mut xs = Vec::with_capacity(rows.len());
    let (mut wholes, mut whole) = (Vec::new(), true);
    let mut past = false;
    for r in rows.iter().looking() {
        let v = c.read(*r as usize)?;
        match v.as_ref() {
            V::Blank => continue,
            V::Text(_) => return Err(of_texts(up)),
            v => {
                past |= matches!(v, V::Whole(_));
                match v.as_whole() {
                    Some(n) => wholes.push(n),
                    None => whole = false,
                }
                xs.extend(super::super::super::num(v)?);
            }
        }
    }
    if up == "MEDIANX" && past && whole {
        wholes.sort_unstable();
        let all: Vec<(i64, u64)> = wholes.into_iter().map(|x| (x, 1)).collect();
        return Ok(whole_median(&all, all.len() as u64));
    }
    if xs.is_empty() {
        return Ok(V::Blank);
    }
    let looks = pool::Looks::default();
    xs.sort_by(|a, b| {
        looks.step();
        super::super::super::number_order(*a, *b)
    });
    let k = match up {
        "MEDIANX" => 0.5,
        _ => super::super::super::num(k.read(cell)?.as_ref())?.unwrap_or(0.0),
    };
    Nth::new(up, k)
        .of_sorted(&xs)
        .map(V::Num)
        .ok_or_else(|| out_of_range(up))
}

pub(super) fn out_of_range(up: &str) -> Wrong {
    Wrong::new(Fail::dax(format!("{up}(): the percentile is out of range")))
}

/// What a value is to a comparison: a text, a truth or a number; a blank is any of them.
fn type_of(v: &V) -> u8 {
    match v {
        V::Blank => 0,
        V::Text(_) => 1,
        V::Bool(_) => 2,
        _ => 4,
    }
}

/// Whether the `n` values of `c` are of types that cannot be compared.
fn of_two_types(c: &Column, n: usize) -> bool {
    let all = match &c.data {
        Data::Coded(d, _) => d.values().fold(0, |k, v| k | type_of(&v)),
        Data::Vals(_) => (0..n).fold(0, |k, i| k | type_of(&c.get(i))),
        _ => 0,
    };
    all.count_ones() > 1
}

/// The error of comparing two values of `c` in the rows `rows`, where two that the keys `before` do not tell apart are of types
/// that cannot be compared.
fn never_compared(c: &Column, before: &[Vec<u64>], rows: &[u32], lang: TextOrder) -> Result<(), Wrong> {
    let mut first: HashMap<Vec<u64>, u32> = HashMap::new();
    for r in rows {
        let v = c.get(*r as usize);
        if v.is_blank() {
            continue;
        }
        let of = |k: &Vec<u64>| k.get(*r as usize).copied().unwrap_or(0);
        let one = *first.entry(before.iter().map(of).collect()).or_insert(*r);
        super::super::super::compare_vals(lang, &c.get(one as usize), &v).map_err(Wrong::new)?;
    }
    Ok(())
}
