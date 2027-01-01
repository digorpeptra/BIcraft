//! Rows of a table within the limits that each row of a frame sets on two different numbers, in the plan by blocks
//! (`docs/dev/engine.md`, "Rows between two limits"): the members before this one that sold more. The rows are in the order of one
//! number; they are put in a tree over it as the limit on the other lets them in, the rows of the frame being answered in the order of
//! that limit. No pair of a row and a cell is made.
//!
//! Role: aggregate table row (fast-path)

use bicraft_env::seams::Seam;

use super::between::{Limit, WORTH, same_values, took, within_limit};
use super::group::{Added, Running};
use super::*;

/// Places of the order whose rows are added one by one, not found in the tree.
const BLOCK: Seam = Seam::new("batch::two_limits::BLOCK", 16);

/// The limits on one number: the number of each row, then by operator the place of each row and of each limit in one order.
type OnOne = (Column, Vec<(&'static str, Vec<u64>)>);

/// What the rows let in so far add up to, at any run of places.
struct Growing<'v> {
    of: &'v Added,
    order: &'v [u32],
    /// The rows let in, by place.
    there: Vec<bool>,
    /// Blocks of places, then two together: a tree whose root is at 1.
    nodes: Vec<Running>,
    leaves: usize,
}

impl<'v> Growing<'v> {
    fn new(of: &'v Added, order: &'v [u32]) -> Growing<'v> {
        let leaves = order
            .len()
            .div_ceil(BLOCK.get().max(1))
            .max(1)
            .next_power_of_two();
        Growing {
            of,
            order,
            there: vec![false; order.len()],
            nodes: vec![Running::new(); leaves.saturating_mul(2)],
            leaves,
        }
    }

    /// Bytes of it over `n` places.
    fn bytes(n: usize) -> usize {
        let leaves = n.div_ceil(BLOCK.get().max(1)).max(1).next_power_of_two();
        leaves
            .saturating_mul(2)
            .saturating_mul(size_of::<Running>())
            .saturating_add(n)
    }

    /// Lets in the row at `place`.
    fn add(&mut self, place: usize) {
        let (Some(r), Some(there)) = (self.order.get(place), self.there.get_mut(place)) else {
            return;
        };
        *there = true;
        let block = place.checked_div(BLOCK.get()).unwrap_or(0);
        let mut at = block.saturating_add(self.leaves);
        while at > 0 {
            if let Some(n) = self.nodes.get_mut(at) {
                n.add(self.of, *r as usize);
            }
            at >>= 1;
        }
    }

    fn some(&self, sum: &mut Running, from: usize, to: usize) {
        for p in from..to.min(self.order.len()) {
            if let (Some(true), Some(r)) = (self.there.get(p), self.order.get(p)) {
                sum.add(self.of, *r as usize);
            }
        }
    }

    fn over(&self, (a, b): (usize, usize)) -> Running {
        let size = BLOCK.get().max(1);
        let mut sum = Running::new();
        let (first, last) = (a.div_ceil(size), b.checked_div(size).unwrap_or(0));
        if first >= last {
            self.some(&mut sum, a, b);
            return sum;
        }
        self.some(&mut sum, a, first.saturating_mul(size));
        let (mut l, mut r) = (
            first.saturating_add(self.leaves),
            last.saturating_add(self.leaves),
        );
        while l < r {
            if l & 1 == 1 {
                if let Some(n) = self.nodes.get(l) {
                    sum.merge(n);
                }
                l = l.saturating_add(1);
            }
            if r & 1 == 1 {
                r = r.saturating_sub(1);
                if let Some(n) = self.nodes.get(r) {
                    sum.merge(n);
                }
            }
            (l, r) = (l >> 1, r >> 1);
        }
        self.some(&mut sum, last.saturating_mul(size), b);
        sum
    }
}

impl Run<'_, '_, '_> {
    /// The iterator `of` over the rows of one table that limits on two different numbers keep, one of the numbers having one limit alone.
    /// `None`: other conditions, several tables, a value that the rows alone do not tell, or an error.
    pub(super) fn folded_under_two(
        &mut self,
        (of, whole): (&'static str, bool),
        t: &T,
        (rows, body): (Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        let T::Filter(src, own, tests) = t else {
            return Ok(None);
        };
        if f.n <= 1 || f.single {
            return Ok(None);
        }
        let mut each = Vec::new();
        tests.iter().for_each(|x| filters::each_of(x, &mut each, 0));
        let mut limits: Vec<Limit<'_>> = Vec::with_capacity(each.len());
        for x in each {
            match self.limit_of(*own, x, f)? {
                Some(l) if l.0 != "=" => limits.push(l),
                _ => return Ok(None),
            }
        }
        if limits.len() < 2 || !self.of_member_alone(body, rows, f)? {
            return Ok(None);
        }
        let made = self.table(src, f)?;
        if made.count != 1 || made.err.is_some() || f.n.saturating_mul(made.rel.n) < WORTH.get() {
            return Ok(None);
        }
        let (inner, t) = self.opened(made, *own, f, &Needs::default())?;
        let n = t.rel.n;
        let all = n.saturating_add(f.n);
        let mut on: Vec<OnOne> = Vec::with_capacity(2);
        for (op, of_row, of_frame) in limits {
            let (a, b) = (self.scalar(of_row, &inner)?, self.scalar(of_frame, f)?);
            if a.fails() || b.fails() || group::truths(&a, &b) {
                return Ok(None);
            }
            self.step(all, all.saturating_mul(8))?;
            let Some(keys) = self.compared_keys((&a, n), (&b, f.n))? else {
                return Ok(None);
            };
            match on
                .iter_mut()
                .find(|(x, _)| x.is_same(&a) || same_values(x, &a, n))
            {
                Some((_, more)) => more.push((op, keys)),
                None => on.push((a, vec![(op, keys)])),
            }
        }
        // (the one that lets the rows in has one limit; the other may have two)
        on.sort_by_key(|(_, of)| std::cmp::Reverse(of.len()));
        let [(_, first), (_, second)] = on.as_slice() else {
            return Ok(None);
        };
        let ([(op, lets)], Some((_, by))) = (second.as_slice(), first.first()) else {
            return Ok(None);
        };
        self.set_rows(rows, &inner, t.rel.clone());
        let v = self.scalar(body, &inner)?;
        let Some((x, blank)) = Added::of(&v, n, whole).filter(|_| !v.fails()) else {
            return Ok(None);
        };
        self.step(
            all.saturating_mul(16),
            Growing::bytes(n).saturating_add(all.saturating_mul(40)),
        )?;
        // the rows in the order of the first number, and the run that its limits leave to each row of the frame
        let key = |of: &[u64], i: usize| of.get(i).copied().unwrap_or(0);
        let mut order: Vec<u32> = pool::table(n, row_number);
        order.sort_by_key(|r| key(by, *r as usize));
        let sorted: Vec<(&str, Vec<u64>)> = first.iter().map(|(op, k)| (*op, gathered(k, &order))).collect();
        let run = |i: usize| {
            let asks = sorted.iter().zip(first);
            asks.fold((0, n), |run, ((op, keys), (_, k))| match run.0 < run.1 {
                true => within_limit(op, keys, run, key(k, n.saturating_add(i))),
                false => run,
            })
        };
        // the rows, and those of the frame, from the one that is let in first
        let up = op.starts_with('<');
        let turned = |k: u64| if up { k } else { !k };
        let mut places: Vec<u32> = pool::table(n, row_number);
        places.sort_by_key(|p| {
            let r = order.get(*p as usize).map_or(0, |r| *r as usize);
            turned(key(lets, r))
        });
        let mut asks: Vec<u32> = pool::table(f.n, row_number);
        asks.sort_by_key(|i| turned(key(lets, n.saturating_add(*i as usize))));
        let mut so_far = Growing::new(&x, &order);
        let mut next = places.iter().peekable();
        let mut out = vec![V::Blank; f.n];
        for i in asks.iter().looking() {
            let limit = turned(key(lets, n.saturating_add(*i as usize)));
            while let Some(p) = next.peek() {
                let r = order.get(**p as usize).map_or(0, |r| *r as usize);
                let own = turned(key(lets, r));
                if own > limit || own == limit && !op.ends_with('=') {
                    break;
                }
                if blank.as_ref().is_none_or(|b| b.get(r) != Some(&true)) {
                    so_far.add(**p as usize);
                }
                next.next();
            }
            let run = run(*i as usize);
            if run.0 >= run.1 {
                continue;
            }
            match so_far.over(run).told(of, &x) {
                None => {}
                Some(Ok(v)) => {
                    if let Some(slot) = out.get_mut(*i as usize) {
                        *slot = v;
                    }
                }
                // (which row's error it is, each asked by itself tells)
                Some(Err(_)) => return Ok(None),
            }
        }
        took(1);
        Ok(Some(built(f.n, |i| Ok(out.get(i).cloned().unwrap_or(V::Blank)))))
    }
}
