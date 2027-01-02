//! Rows of a table between limits that each row of a frame sets, in the plan by blocks (`docs/dev/engine.md`, "Rows
//! between two limits"): the five members before, those up to this one, those that sold more. The rows are put in
//! the order
//! of what is compared once, and what a row of the frame keeps is a run of that order, found by two searches: no pair of a
//! row and a cell is written. `TOPN` of such rows by the same order, and a window over one relation, are runs too.
//!
//! Role: filter table row (fast-path)

use bicraft_env::seams::Seam;

use super::super::plan::{Keeps, Kept};
use super::group::{Added, Running};
use super::lists::{Among, Listed, one_after_another};
use super::*;

/// Pairs of a row and a cell from which the rows are put in order.
pub(super) const WORTH: Seam = crate::preview::seam("batch::between::WORTH", 1 << 16, 1);

/// Numbers of an order folded together before any is asked for ([`Folded`]).
const BLOCK: Seam = Seam::new("batch::between::BLOCK", 16);

/// Rows of the frame answered by a thread before the next ones.
const ASKED: usize = 1 << 12;

#[cfg(test)]
thread_local! {
    /// How many times runs were filters, were folded, were written as rows, were those of kinds of cells, and were added up beside
    /// a number of the cell.
    static TAKEN: std::cell::Cell<[usize; 5]> = const { std::cell::Cell::new([0; 5]) };
}

pub(super) fn took(_way: usize) {
    #[cfg(test)]
    TAKEN.with(|t| {
        let mut all = t.get();
        if let Some(n) = all.get_mut(_way) {
            *n = n.saturating_add(1);
        }
        t.set(all);
    });
}

/// How many times runs went each way, on this thread.
#[cfg(test)]
pub(in super::super) fn between_hits() -> [usize; 5] {
    TAKEN.with(std::cell::Cell::get)
}

/// For each row of a frame, a run of the rows of a table in an order.
pub(super) struct Between {
    pub(super) t: Tables,
    /// The rows of the table as a frame.
    pub(super) inner: Rc<Frame>,
    /// Rows of the table, each once at most.
    pub(super) order: Arc<Vec<u32>>,
    /// The first place of each run, and one past its last.
    pub(super) runs: Vec<(u32, u32)>,
    /// What the rows are in the order of, and the key of each place, ascending within the rows a run is in.
    pub(super) by: Option<(Column, Vec<u64>)>,
}

impl Between {
    /// The order of the rows `rows`, whose own is `made`, that are the first by their keys: from the largest where `desc`, then as in the
    /// table.
    pub(super) fn by_its_keys(&self, desc: bool, made: &Order, rows: &Map) -> Order {
        let Some((_, keys)) = &self.by else {
            return made.clone();
        };
        let mut of_row = vec![0u64; self.t.rel.n];
        for (r, k) in self.order.iter().zip(keys).looking() {
            if let Some(slot) = of_row.get_mut(*r as usize) {
                *slot = if desc { !*k } else { *k };
            }
        }
        Order::Keys(Arc::new(vec![of_row]), Arc::new(self.t.order.clone())).at(rows)
    }
}

/// A condition on rows that keeps a run of them: the operator, what it compares in a row, and with what.
pub(super) type Limit<'x> = (&'static str, &'x X, &'x X);

/// The places of `keys` within `run` that a limit on the key `k` leaves.
pub(super) fn within_limit(op: &str, keys: &[u64], (from, to): (usize, usize), k: u64) -> (usize, usize) {
    let of = keys.get(from..to).unwrap_or(&[]);
    let before = |k: u64| from.saturating_add(of.partition_point(|x| *x < k));
    let up_to = |k: u64| from.saturating_add(of.partition_point(|x| *x <= k));
    match op {
        "<" => (from, before(k)),
        "<=" => (from, up_to(k)),
        ">" => (up_to(k), to),
        ">=" => (before(k), to),
        _ => (before(k), up_to(k)),
    }
}

/// The aggregation of the values at any run of places, from those of blocks of them put together two by two.
struct Folded<'v> {
    of: &'v Added,
    blank: Option<&'v [bool]>,
    order: &'v [u32],
    /// Blocks, then two together, then four: a tree whose root is at 1.
    nodes: Vec<Running>,
    leaves: usize,
}

impl<'v> Folded<'v> {
    fn new(of: &'v Added, blank: Option<&'v [bool]>, order: &'v [u32]) -> Folded<'v> {
        let blocks = order.len().div_ceil(BLOCK.get());
        let leaves = blocks.max(1).next_power_of_two();
        let mut made = Folded {
            of,
            blank,
            order,
            nodes: Vec::new(),
            leaves,
        };
        let block = |b: usize| {
            let from = b.saturating_mul(BLOCK.get());
            let mut sum = Running::new();
            made.add(&mut sum, from, from.saturating_add(BLOCK.get()));
            sum
        };
        let each = pool::map(blocks, block).unwrap_or_else(|| (0..blocks).map(block).collect());
        let mut nodes = vec![Running::new(); leaves];
        nodes.extend(each);
        nodes.resize_with(leaves.saturating_mul(2), Running::new);
        for i in (1..leaves).rev() {
            let two = i.saturating_mul(2);
            let mut sum = nodes.get(two).cloned().unwrap_or_else(Running::new);
            if let Some(other) = nodes.get(two.saturating_add(1)) {
                sum.merge(other);
            }
            if let Some(slot) = nodes.get_mut(i) {
                *slot = sum;
            }
        }
        made.nodes = nodes;
        made
    }

    /// Bytes of it over `n` places.
    fn bytes(n: usize) -> usize {
        let blocks = n.div_ceil(BLOCK.get()).max(1).next_power_of_two();
        blocks.saturating_mul(2).saturating_mul(size_of::<Running>())
    }

    /// Adds the values at the places from `a` up to `b`.
    fn add(&self, to: &mut Running, a: usize, b: usize) {
        for r in self.order.get(a..b.min(self.order.len())).unwrap_or(&[]) {
            let i = *r as usize;
            if self.blank.is_none_or(|b| b.get(i) != Some(&true)) {
                to.add(self.of, i);
            }
        }
    }

    fn over(&self, (a, b): (u32, u32)) -> Running {
        let (a, b, size) = (a as usize, b as usize, BLOCK.get().max(1));
        let mut sum = Running::new();
        let (first, last) = (a.div_ceil(size), b.checked_div(size).unwrap_or(0));
        if first >= last {
            self.add(&mut sum, a, b);
            return sum;
        }
        self.add(&mut sum, a, first.saturating_mul(size));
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
        self.add(&mut sum, last.saturating_mul(size), b);
        sum
    }
}

impl Run<'_, '_, '_> {
    /// The rows of `t` that each row of `f` keeps, as runs of one order. `None`: another table, conditions that are no limits on
    /// one number, or an error, which going row by row tells.
    pub(super) fn between(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Between>> {
        if f.n <= 1 || f.single {
            return Ok(None);
        }
        match t {
            T::Filter(src, own, tests) => {
                if !self.has_limits(*own, tests, f)? {
                    return Ok(None);
                }
                let made = self.table(src, f)?;
                let found = self.within_limits(&made, *own, tests, f)?;
                Ok(found.and_then(|(b, left)| left.is_empty().then_some(b)))
            }
            T::Top(k, src, own, keys) => match keys.as_slice() {
                [(key, desc)] => self.first_between(k, src, *own, (key, *desc), f),
                _ => Ok(None),
            },
            T::Window(w, pick) => self.window_between(w, pick, f),
            // (the filters choose the rows; what is computed in them is under those of `f`)
            T::Calc(c, of) => {
                let own = match of.as_ref() {
                    T::Filter(_, own, _) | T::Top(_, _, own, _) => *own,
                    T::Window(w, _) => w.rows,
                    _ => return Ok(None),
                };
                let (under, failing) = self.calculated_t(c, of, f)?;
                if failing.is_some() {
                    return Ok(None);
                }
                let Some(b) = self.between(of, &under)? else {
                    return Ok(None);
                };
                let (inner, t) = self.opened(b.t, own, f, &Needs::default())?;
                Ok(Some(Between { t, inner, ..b }))
            }
            // (a variable not made yet is the same table where it is read)
            T::Slot(s) => match self.slots.get(*s).cloned().flatten() {
                Some(Held::Later(at, t, there)) if at.n > 1 && Rc::ptr_eq(&at.ctx, &f.ctx) => {
                    let map = self.map(f, &at)?;
                    let Some(b) = self.as_defined(&there, |run| run.between(&t, &at))? else {
                        return Ok(None);
                    };
                    let runs = match &map {
                        None => b.runs,
                        Some(m) => gathered(&b.runs, m),
                    };
                    Ok(Some(Between { runs, ..b }))
                }
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    /// `x` as a limit on the rows `own`: a side that reads them and nothing that tells the rows of `f` apart, compared in order with one
    /// that does not read them.
    pub(super) fn limit_of<'x>(&mut self, own: Rows, x: &'x X, f: &Rc<Frame>) -> Out<Option<Limit<'x>>> {
        let X::Cmp(op, _, sides) = x else {
            return Ok(None);
        };
        let Some((of_row, of_frame, op)) = self.of_member_and_row(own, op, sides) else {
            return Ok(None);
        };
        let told = self.of_member_alone(of_row, own, f)?;
        Ok(told.then_some((op, of_row, of_frame)))
    }

    /// The place of each of the values `a` of `n` rows, then of the values `b` of `m`, in the one order they are compared in. `None`:
    /// neither numbers nor texts on both sides. (Of numbers a blank is zero, and NaN has no place; a blank among texts is compared as
    /// the empty one, and is left to who compares.)
    pub(super) fn compared_keys(
        &mut self,
        (a, n): (&Column, usize),
        (b, m): (&Column, usize),
    ) -> Out<Option<Vec<u64>>> {
        let all = n.saturating_add(m);
        if let Some(numbers) = join_numbers(a, n, b, m) {
            let known = !holds_nan(&numbers);
            return Ok(known.then(|| places(&numbers, all, self.known.lang, BlankAt::First)));
        }
        let texts = |c: &Column, n: usize| {
            (0..n)
                .looking()
                .all(|i| matches!(&*c.get(i), V::Text(t) if !t.is_empty()))
        };
        if !texts(a, n) || !texts(b, m) {
            return Ok(None);
        }
        let joined = match (&a.data, &b.data) {
            (Data::Coded(d, x), Data::Coded(e, y)) if one_dictionary(d, e) => {
                let codes = x.iter().take(n).chain(y.iter().take(m)).copied().collect();
                Column::of(Data::Coded(d.clone(), Arc::new(codes)))
            }
            _ => built(all, |i| {
                Ok(match i.checked_sub(n) {
                    None => a.get(i).into_owned(),
                    Some(i) => b.get(i).into_owned(),
                })
            }),
        };
        self.order(&joined, all, false, BlankAt::Same).map(Some)
    }

    /// Whether the first of `tests` tell of a limit, before any data is read.
    fn has_limits(&mut self, own: Rows, tests: &[X], f: &Rc<Frame>) -> Out<bool> {
        let mut each = Vec::new();
        tests.iter().for_each(|x| filters::each_of(x, &mut each, 0));
        for x in each {
            match self.limit_of(own, x, f)? {
                Some((op, ..)) if op != "=" => return Ok(true),
                Some(_) => {}
                None if self.alike(own, std::slice::from_ref(x), f) => {}
                None => return Ok(false),
            }
        }
        Ok(false)
    }

    /// The rows of the tables `t` of `f` that the limits among `tests`, on the rows `own`, keep; and the conditions left to judge,
    /// from the first that is none on. `None`: there is no limit, values that have no such order, or an error.
    pub(super) fn within_limits<'x>(
        &mut self,
        t: &Tables,
        own: Rows,
        tests: &'x [X],
        f: &Rc<Frame>,
    ) -> Out<Option<(Between, Vec<&'x X>)>> {
        let pairs = match t.count {
            1 => f.n.saturating_mul(t.rel.n),
            _ => t.rel.n,
        };
        if t.err.is_some() || pairs < WORTH.get() {
            return Ok(None);
        }
        let mut each = Vec::new();
        tests.iter().for_each(|x| filters::each_of(x, &mut each, 0));
        let (mut limits, mut equal, mut judged): (Vec<Limit<'x>>, Vec<Limit<'x>>, Vec<&X>) =
            (Vec::new(), Vec::new(), Vec::new());
        let mut left = Vec::new();
        for x in each {
            // (a condition after one that is left is judged after it: its errors are those of the rows that one keeps)
            if !left.is_empty() {
                left.push(x);
                continue;
            }
            match self.limit_of(own, x, f)? {
                Some(l) if l.0 == "=" => equal.push(l),
                Some(l) => limits.push(l),
                None if self.alike(own, std::slice::from_ref(x), f) && f.ctx.when.is_empty() => {
                    judged.push(x)
                }
                None => left.push(x),
            }
        }
        if limits.is_empty() {
            return Ok(None);
        }
        let opened = self.opened(t.clone(), own, f, &Needs::default())?;
        let found = self.runs_within(opened, (limits, equal, judged), f)?;
        Ok(found.map(|b| (b, left)))
    }

    /// The runs of the rows of `t`, whose frame is `inner`, that each row of `f` keeps by `limits` on one number, among those that
    /// have the same values (`equal`) and meet the conditions `judged`, which the rows alone tell.
    pub(super) fn runs_within<'x>(
        &mut self,
        (inner, t): (Rc<Frame>, Tables),
        (limits, equal, judged): (Vec<Limit<'x>>, Vec<Limit<'x>>, Vec<&'x X>),
        f: &Rc<Frame>,
    ) -> Out<Option<Between>> {
        let n = t.rel.n;
        let all = n.saturating_add(f.n);
        // what each limit compares, one number for every one of them, and the keys of the rows then of what they are compared with
        let mut by: Option<Column> = None;
        let mut asked: Vec<(&'static str, Vec<u64>)> = Vec::with_capacity(limits.len());
        for (op, of_row, of_frame) in limits {
            let (a, b) = (self.scalar(of_row, &inner)?, self.scalar(of_frame, f)?);
            if a.fails() || b.fails() || group::truths(&a, &b) {
                return Ok(None);
            }
            let same = by
                .as_ref()
                .is_none_or(|by| by.is_same(&a) || same_values(by, &a, n));
            let Some(keys) = self.compared_keys((&a, n), (&b, f.n))?.filter(|_| same) else {
                return Ok(None);
            };
            asked.push((op, keys));
            by.get_or_insert(a);
            self.step(all, all.saturating_mul(8))?;
        }
        // the rows of one table, and with the same values as the frame's row, are together
        let mut parts: Vec<(Codes, usize)> = Vec::new();
        let mut beside = |of_frame: Codes, of_rows: Codes| {
            let of = |i: usize| match i.checked_sub(n) {
                None => of_rows.get(i).copied().unwrap_or(0),
                Some(i) => of_frame.get(i).copied().unwrap_or(0),
            };
            parts.push((Arc::new(pool::table(all, of)), 0));
        };
        if t.count > 1 {
            let cell = t
                .cell
                .clone()
                .unwrap_or_else(|| Arc::new(pool::table(n, row_number)));
            beside(self.table_of_rows(&t, f.n), cell);
        }
        for (_, of_row, of_frame) in equal {
            let (a, b) = (self.scalar(of_row, &inner)?, self.scalar(of_frame, f)?);
            let Some((x, y)) = self.equal_numbers(&b, f.n, &a, n)? else {
                return Ok(None);
            };
            beside(x, y);
        }
        let mut kept: Map = None;
        for x in judged {
            let c = self.scalar(x, &inner)?;
            let (rows, err) = self.kept(&c, n)?;
            if err.is_some() {
                return Ok(None);
            }
            kept = match (kept, rows) {
                (None, m) | (m, None) => m,
                // (both ascending)
                (Some(a), Some(b)) => Some(Arc::new(
                    a.iter().filter(|r| b.binary_search(r).is_ok()).copied().collect(),
                )),
            };
        }
        let part = match parts.is_empty() {
            true => None,
            false => Some(self.combined(all, &parts)?),
        };
        let of = |i: usize| part.as_ref().and_then(|p| p.of.get(i)).copied().unwrap_or(0);
        let Some((_, first)) = asked.first() else {
            return Ok(None);
        };
        self.step(all.saturating_mul(4), all.saturating_mul(24))?;
        let len = kept.as_ref().map_or(n, |k| k.len());
        let mut rows: Vec<(u32, u64, u32)> = pool::table(len, |i| {
            let r = place(&kept, i);
            (of(r), first.get(r).copied().unwrap_or(0), row_number(r))
        });
        pool::sort(&mut rows);
        let order: Vec<u32> = pool::table(len, |i| rows.get(i).map_or(0, |x| x.2));
        let count = part.as_ref().map_or(1, |p| p.first.len());
        let mut starts = vec![0u32; count.saturating_add(1)];
        for (i, (g, ..)) in rows.iter().enumerate().looking() {
            if let Some(end) = starts.get_mut((*g as usize).saturating_add(1)) {
                *end = row_number(i.saturating_add(1));
            }
        }
        drop(rows);
        // (a group without a row ends where the one before does)
        let mut last = 0;
        for s in &mut starts {
            last = last.max(*s);
            *s = last;
        }
        let keys: Vec<(&str, Vec<u64>)> = (asked.iter()).map(|(op, k)| (*op, gathered(k, &order))).collect();
        let start = |g: usize| starts.get(g).map_or(0, |s| *s as usize);
        let runs = pool::table(f.n, |i| {
            let at = n.saturating_add(i);
            let g = of(at) as usize;
            let mut run = (start(g), start(g.saturating_add(1)));
            for ((op, keys), (_, asks)) in keys.iter().zip(&asked) {
                run = within_limit(op, keys, run, asks.get(at).copied().unwrap_or(0));
                if run.0 >= run.1 {
                    return (0, 0);
                }
            }
            (row_number(run.0), row_number(run.1))
        });
        Ok(Some(Between {
            t,
            inner,
            order: Arc::new(order),
            runs,
            by: by.zip(keys.into_iter().next().map(|(_, k)| k)),
        }))
    }

    /// The first rows of the runs of `src` by `key`, which is what they are in the order of, with those that tie with the last.
    fn first_between(
        &mut self,
        k: &X,
        src: &T,
        own: Rows,
        (key, desc): (&X, bool),
        f: &Rc<Frame>,
    ) -> Out<Option<Between>> {
        if !self.of_member_alone(key, own, f)? {
            return Ok(None);
        }
        let Some(b) = self.between(src, f)? else {
            return Ok(None);
        };
        let Some((by, keys)) = &b.by else {
            return Ok(None);
        };
        self.set_rows(own, &b.inner, b.t.rel.clone());
        let c = self.scalar(key, &b.inner)?;
        // (a blank is before zero there, and is zero to a limit)
        let blank = doubles_held(&c, b.t.rel.n).is_none_or(|(_, b)| b.is_some_and(|b| b.contains(&true)));
        if c.fails() || blank || !(by.is_same(&c) || same_values(by, &c, b.t.rel.n)) {
            return Ok(None);
        }
        let (asked, not) = self.asked_rows(k, f)?;
        if not.is_some() {
            return Ok(None);
        }
        let runs = pool::table(f.n, |i| {
            let (from, to) = b.runs.get(i).copied().unwrap_or_default();
            let (from, to, take) = (from as usize, to as usize, pages::rows_asked(&asked, i));
            let (a, b) = match (take, desc) {
                (0, _) => return (0, 0),
                (k, _) if k >= to.saturating_sub(from) => (from, to),
                (k, true) => {
                    let last = keys.get(to.saturating_sub(k)).copied().unwrap_or(0);
                    (within_limit(">=", keys, (from, to), last).0, to)
                }
                (k, false) => {
                    let last = from.saturating_add(k).saturating_sub(1);
                    let last = keys.get(last).copied().unwrap_or(0);
                    (from, within_limit("<=", keys, (from, to), last).1)
                }
            };
            (row_number(a), row_number(b))
        });
        Ok(Some(Between { runs, ..b }))
    }

    /// The rows of the runs `b` written out, those of each row of `f` in the order of its table; and which they are there.
    pub(super) fn written_out(&mut self, b: &Between, f: &Rc<Frame>) -> Out<(Tables, Map)> {
        took(2);
        let size = |r: &(u32, u32)| r.1.saturating_sub(r.0) as usize;
        let total = b.runs.iter().fold(0usize, |s, r| s.saturating_add(size(r)));
        if total > self.most {
            return refuse(TOO_MANY);
        }
        self.step(total, total.saturating_mul(8))?;
        let (order, runs) = (b.order.as_slice(), b.runs.as_slice());
        let part = |p: usize| -> (Vec<u32>, Vec<u32>) {
            let from = p.saturating_mul(ASKED);
            let runs = runs.get(from..from.saturating_add(ASKED).min(runs.len()));
            let (mut rows, mut cell) = (Vec::new(), Vec::new());
            for (i, (a, z)) in (from..).zip(runs.unwrap_or(&[])).looking() {
                let at = rows.len();
                rows.extend_from_slice(order.get(*a as usize..*z as usize).unwrap_or(&[]));
                if let Some(own) = rows.get_mut(at..) {
                    own.sort_unstable();
                }
                cell.resize(rows.len(), row_number(i));
            }
            (rows, cell)
        };
        let parts = b.runs.len().div_ceil(ASKED);
        let made = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
        let (rows, cell): (Vec<Vec<u32>>, Vec<Vec<u32>>) = made.into_iter().unzip();
        let rows = Some(Arc::new(pool::joined(rows)));
        let made = Tables {
            rel: self.rel_at(&b.t.rel, &rows)?,
            cell: Some(Arc::new(pool::joined(cell))),
            count: f.n,
            of: None,
            err: None,
            order: b.t.order.at(&rows),
        };
        Ok((made, rows))
    }

    /// The iterator `of` over runs of rows, of a value that the rows alone tell: folded once by blocks, then put together for each
    /// row of `f`. `None`: other rows, another value, or an error among the values or the sums.
    pub(super) fn folded_between(
        &mut self,
        (of, whole): (&'static str, bool),
        t: &T,
        (rows, body): (Rows, &X),
        f: &Rc<Frame>,
    ) -> Out<Option<Column>> {
        if f.n <= 1 || f.single {
            return Ok(None);
        }
        if let Some(made) = self.summed_beside((of, rows), t, body, f)? {
            return Ok(Some(made));
        }
        let Some(b) = self.runs_for(t, (rows, body), f)? else {
            return Ok(None);
        };
        self.set_rows(rows, &b.inner, b.t.rel.clone());
        let v = self.scalar(body, &b.inner)?;
        let n = b.t.rel.n;
        let Some((x, blank)) = Added::of(&v, n, whole).filter(|_| !v.fails()) else {
            return Ok(None);
        };
        self.step(
            n.saturating_add(f.n.saturating_mul(8)),
            Folded::bytes(b.order.len()).saturating_add(f.n.saturating_mul(size_of::<V>())),
        )?;
        let folded = Folded::new(&x, blank.as_deref(), &b.order);
        let runs = b.runs.as_slice();
        let part = |p: usize| -> Option<Vec<V>> {
            let from = p.saturating_mul(ASKED);
            let runs = runs.get(from..from.saturating_add(ASKED).min(runs.len()))?;
            let of = |r: &(u32, u32)| match folded.over(*r).told(of, &x) {
                None => Some(V::Blank),
                Some(v) => v.ok(),
            };
            runs.iter().looking().map(of).collect()
        };
        let parts = b.runs.len().div_ceil(ASKED);
        let made = pool::map(parts, part).unwrap_or_else(|| (0..parts).map(part).collect());
        // (which row's error it is, each asked by itself tells)
        let Some(made) = made.into_iter().collect::<Option<Vec<Vec<V>>>>() else {
            return Ok(None);
        };
        took(1);
        let at = |i: usize| {
            made.get(i.checked_div(ASKED)?)?
                .get(i.checked_rem(ASKED)?)
                .cloned()
        };
        Ok(Some(built(f.n, |i| Ok(at(i).unwrap_or(V::Blank)))))
    }

    /// The filter that the table `k` is in each row of `f`, where it is runs of an order of the members of one column, or of the rows
    /// of a table that lead to no other: a list for each different run. `None`: another filter.
    pub(super) fn kept_between(
        &mut self,
        k: &Kept,
        spared: Option<&HashSet<TabId>>,
        f: &Rc<Frame>,
    ) -> Out<Option<Among>> {
        // (which column tells the rows, and what the filter is on)
        let (home, on) = match &k.keeps {
            Keeps::Column(i, c) => (None, (Some(*i), *c)),
            Keeps::Rows(home) => {
                let base = f.ctx.base.child();
                let leads = self.eng.expanded_in(&base, *home);
                let mut others = leads.iter().filter(|(d, _)| d != home);
                let alone = others.all(|(d, _)| spared.is_some_and(|s| s.contains(d)));
                match self.eng.unique_col(*home)? {
                    Some(u) if alone && !self.paired(&base, *home) => (Some(*home), (None, u)),
                    _ => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        let Some(b) = self.between(&k.table, f)? else {
            return Ok(None);
        };
        let (at, c) = on;
        let codes = match (at, home, &b.t.rel.model) {
            (Some(i), ..) => {
                let v = self.rel_column(&b.t.rel, i)?;
                self.codes_in(c, &v, b.t.rel.n)?
            }
            (_, Some(home), Some((t, rows))) if *t == home => self.codes_at((home, c), rows)?.to_vec(),
            _ => return Ok(None),
        };
        // the codes in the order of the places, each once, and how many come before each place
        let size = self.dict(c)?.len().max(1);
        self.step(size, size.saturating_mul(12))?;
        let mut met = vec![false; size];
        let mut order: Vec<u32> = Vec::with_capacity(size);
        let mut before: Vec<u32> = Vec::with_capacity(b.order.len().saturating_add(1));
        for r in b.order.iter().looking() {
            before.push(row_number(order.len()));
            let code = codes.get(*r as usize).copied().unwrap_or(NONE);
            // (a value the column does not hold keeps nothing)
            if code == NONE {
                continue;
            }
            match met.get_mut(code as usize) {
                Some(m) if !*m => *m = true,
                _ => return Ok(None),
            }
            order.push(code);
        }
        before.push(row_number(order.len()));
        order.extend((0u32..).zip(&met).filter(|(_, m)| !**m).map(|(c, _)| c));
        let (own, _) = self.ordered(c)?;
        let order = if *own == order { own } else { Arc::new(order) };
        let place = |p: u32| before.get(p as usize).copied().unwrap_or(0);
        let runs = pool::table(f.n, |i| {
            let (a, z) = b.runs.get(i).copied().unwrap_or_default();
            (place(a), place(z))
        });
        let g = grouped::<_, std::hash::DefaultHasher>(f.n, |i| runs.get(i).copied().unwrap_or_default());
        let each = g.first.iter().map(|r| {
            let run = runs.get(*r as usize).copied();
            run.filter(|(a, z)| a < z).into_iter().collect()
        });
        let lists = Listed::new(c, order, one_after_another(each));
        took(0);
        let (cols, from) = match home {
            None => (HashSet::from([c]), None),
            Some(home) => (
                self.eng.table_cols(home).into_iter().collect(),
                Some(self.origin(home, &f.ctx.base.rels)),
            ),
        };
        Ok(Some(Among {
            col: c,
            cols: Rc::new(cols),
            at: Rc::clone(f),
            of: Arc::new(g.of),
            lists: Rc::new(lists),
            led: from.is_some(),
            from,
            parts: None,
            rows: None,
            of_cell: false,
        }))
    }
}

/// Whether two columns of numbers have the same ones in each of `n` rows.
pub(super) fn same_values(a: &Column, b: &Column, n: usize) -> bool {
    if a.may_hold_texts() && b.may_hold_texts() {
        return (0..n).looking().all(|i| match (&*a.get(i), &*b.get(i)) {
            (V::Text(x), V::Text(y)) => x == y,
            _ => false,
        });
    }
    let (Some((x, p)), Some((y, q))) = (doubles_held(a, n), doubles_held(b, n)) else {
        return false;
    };
    let blank = |b: &Option<Vec<bool>>, i: usize| b.as_ref().and_then(|b| b.get(i)) == Some(&true);
    (0..n).all(|i| x.get(i) == y.get(i) && blank(&p, i) == blank(&q, i))
}
