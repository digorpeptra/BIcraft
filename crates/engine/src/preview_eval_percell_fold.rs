//! Members folded for the plan by blocks (`docs/batch-evaluation.md`, "Folds by algebra"): what each member
//! gives is a function of a few aggregations of its rows, computed group by group of the store's own scans and
//! folded by cell at once, so that no list of the pairs of a cell and a member is made.
//!
//! Role: evaluate measure (fast-path)

use std::sync::Arc;

use super::super::super::super::{Fail, hops_to, num};
use super::super::super::numbered::{self, Work};
use super::super::super::{Acc, Entry, FKind, Filter, PredSet, Quick};
use super::super::{Agg, ColId, Done, Engine, FCtx, Halt, TabId, V, VecPlan, scan};
use super::{
    Each, FEW_PAIRS, Folded, MAX_MADE, MAX_NESTED, Met, ROWS_PER_PAIR, Shape, TASK, Test, cell_of, in_order,
    push, shown,
};
use crate::preview::store::{ColData, Places};
use crate::preview::{currency, whole};

/// Aggregations a member's value is made of, at most.
pub(in crate::preview::general) const MAX_LEAVES: usize = 6;

/// Whether a scan of `rows` rows has a place for each of so many pairs of a cell and a member.
pub(in crate::preview::general) fn few(places: Option<usize>, rows: usize) -> bool {
    places.is_some_and(|p| p <= FEW_PAIRS || p.saturating_mul(ROWS_PER_PAIR) <= rows)
}

/// What is known of a member in a cell: its aggregations, the codes of the cell's columns and the members' (none:
/// they are not read), and the number of the cell.
pub(in crate::preview::general) struct Given<'g> {
    pub(in crate::preview::general) values: &'g [Quick],
    pub(in crate::preview::general) codes: &'g [u32],
    pub(in crate::preview::general) cell: u64,
}

/// What is folded of a member; `None`: a value that is folded otherwise.
pub(in crate::preview::general) type Made = Arc<dyn Fn(&Given<'_>) -> Option<Quick> + Send + Sync>;

/// An iterator over members, as a plan has it.
pub(in crate::preview::general) struct Fold {
    pub(in crate::preview::general) f: &'static str,
    pub(in crate::preview::general) cols: Vec<ColId>,
    /// What the value of a member must be to count, or what is made of it: never both.
    pub(in crate::preview::general) tests: Vec<Test>,
    pub(in crate::preview::general) made: Option<Made>,
    /// The values folded are decimal numbers by their type.
    pub(in crate::preview::general) decimals: bool,
}

/// An aggregation of a member's rows; with [`Beside`], of those that pass it.
pub(in crate::preview::general) struct Leaf {
    pub(in crate::preview::general) agg: Agg,
    pub(in crate::preview::general) c: ColId,
    pub(in crate::preview::general) beside: Option<Beside>,
}

/// Rows compared with numbers of their member: `on op made`, all of them.
pub(in crate::preview::general) struct Beside {
    pub(in crate::preview::general) on: ColId,
    pub(in crate::preview::general) tests: Vec<(&'static str, Made)>,
}

/// The cells by number (their codes as the digits of one, `cards` of each), with what their members give.
pub(in crate::preview::general) struct ByCell {
    pub(in crate::preview::general) cards: Vec<usize>,
    pub(in crate::preview::general) folded: Arc<Folded>,
}

impl ByCell {
    pub(in crate::preview::general) fn at(&self, cell: u64) -> Option<&Met> {
        let i = self.folded.binary_search_by_key(&cell, |(k, _)| *k).ok()?;
        self.folded.get(i).map(|(_, m)| m)
    }
}

impl Met {
    pub(in crate::preview::general) fn seen(&self) -> u64 {
        self.seen
    }

    pub(in crate::preview::general) fn none() -> Met {
        Met::NONE
    }

    /// Adds a value of any kind; of two kinds, the evaluator's own aggregation is asked.
    fn mixed(&mut self, v: Quick, decimals: bool) {
        let amount = matches!(v, Quick::Cur(_));
        if !matches!(v, Quick::Blank) && self.n > 0 && self.currency != amount {
            self.refused = true;
            return;
        }
        if matches!(v, Quick::Num(x) if !x.is_finite()) {
            self.refused = true;
            return;
        }
        match v {
            Quick::Num(x) if decimals => self.decimal(x),
            v => self.add(v),
        }
    }

    /// Adds what `made` gives of the value `v` of a member of the cell `cell`.
    #[inline]
    pub(super) fn made(&mut self, cell: u64, v: Option<Quick>, made: (&Made, bool)) {
        match v {
            Some(Quick::Blank) => {}
            Some(v) => self.of(&[v], &[], cell, made),
            None => self.refused = true,
        }
    }

    #[inline]
    fn of(&mut self, values: &[Quick], codes: &[u32], cell: u64, (made, decimals): (&Made, bool)) {
        self.seen += 1;
        match made(&Given { values, codes, cell }) {
            Some(v) => self.mixed(v, decimals),
            None => self.refused = true,
        }
    }

    /// Adds `v` for `k` members more. `None`: their sum is not told exactly.
    pub(in crate::preview::general) fn more(&mut self, v: Quick, k: u64, decimals: bool) -> Option<()> {
        if k == 0 || matches!(v, Quick::Blank) {
            return Some(());
        }
        let mut all = Met::NONE;
        all.mixed(v, decimals);
        all.n = k;
        match v {
            Quick::Cur(x) => all.units = i128::from(x).checked_mul(i128::from(k))?,
            Quick::Num(x) => {
                let times = k as f64;
                let sum = x * times;
                // (the product is exact, or it is not the sum)
                if x.mul_add(times, -sum) != 0.0 {
                    return None;
                }
                all.sum = scan::RealSum::NEW;
                all.sum.add(sum);
                all.size = sum.abs();
            }
            _ => return None,
        }
        self.join(&all);
        Some(())
    }

    /// [`Met::result`] as a value; `None`: the evaluator's own aggregation is asked.
    pub(in crate::preview::general) fn value(&self, f: &str) -> Option<V> {
        self.result(f).map(shown)
    }
}

/// Adds the result `v` of an iterator inside to the last cell of `out`, or to a new one: an amount for some members and
/// another number for others are added up by the evaluator.
pub(super) fn push_result(out: &mut Folded, cell: u64, v: Quick, decimals: bool) {
    let amount = matches!(v, Quick::Cur(_));
    let apart = |m: &Met| m.n > 0 && m.currency != amount && !matches!(v, Quick::Blank);
    let mixes = out.last().is_some_and(|(last, m)| *last == cell && apart(m));
    push(out, cell, v, decimals);
    if let Some((_, met)) = out.last_mut() {
        met.refused |= mixes;
    }
}

/// Adds what `made` gives of `values` to the last cell of `out`, or to a new one.
#[inline]
pub(super) fn push_made(
    out: &mut Folded,
    cell: u64,
    values: &[Quick],
    codes: &[u32],
    made: (&Made, bool),
) -> Option<()> {
    if values.iter().all(|v| matches!(v, Quick::Blank)) {
        return Some(());
    }
    if out.last().is_none_or(|(last, _)| *last != cell) {
        out.push((cell, Met::NONE));
    }
    let (_, met) = out.last_mut()?;
    met.of(values, codes, cell, made);
    (!met.refused).then_some(())
}

/// The value of a group in a scan.
enum Read {
    Plan(VecPlan),
    Values(Vec<Quick>),
}

impl Read {
    #[inline]
    fn at(&self, g: usize) -> Option<Quick> {
        match self {
            Read::Plan(p) => p.quick(Some(g)),
            Read::Values(v) => Some(v.get(g).copied().unwrap_or(Quick::Blank)),
        }
    }
}

/// The values of a column by their place in its order; `None`: one that is no number.
pub(super) struct Extremes {
    d: Arc<ColData>,
    /// The code at each place.
    codes: Codes,
    /// All of them, when fewer than the groups that ask for one.
    made: Option<Vec<Option<Quick>>>,
}

/// The codes of a column in the order of their values: of those that a scan met, or of all.
enum Codes {
    Met(Arc<Vec<u32>>),
    Every(Places),
}

impl Extremes {
    /// The least or the greatest value of the group `g` of `p`; `None`: it is no number.
    pub(super) fn at(&self, p: &VecPlan, g: usize) -> Option<Quick> {
        let Acc::Ranks { min, max, seen, .. } = &p.entry.acc else {
            return None;
        };
        let of = if p.agg == Agg::Min { min } else { max };
        match (seen.get(g), of.get(g), &self.made) {
            (Some(true), Some(r), Some(made)) => made.get(*r as usize).copied().flatten(),
            (Some(true), Some(r), None) => self.value(*r as usize),
            _ => Some(Quick::Blank),
        }
    }

    /// The value at a place.
    fn value(&self, place: usize) -> Option<Quick> {
        let codes = match &self.codes {
            Codes::Met(codes) => codes.as_slice(),
            Codes::Every(places) => places.1.as_slice(),
        };
        let code = codes.get(place).copied().unwrap_or(0);
        quick(&V::of_code(&self.d.values, code))
    }
}

/// A value of the evaluator as a number of one kind; `None`: a date, a text, a truth, a number too large.
pub(in crate::preview::general) fn quick(v: &V) -> Option<Quick> {
    match v {
        V::Blank => Some(Quick::Blank),
        V::Num(x) if !x.is_nan() => Some(Quick::Num(*x)),
        V::Cur(x) => Some(Quick::Cur(*x)),
        V::Whole(x) => Some(Quick::Whole(*x)),
        _ => None,
    }
}

/// The number a column is compared with; `None`: none a double holds.
fn number(q: Quick) -> Option<f64> {
    match q {
        Quick::Blank => Some(0.0),
        Quick::Whole(n) => whole::is_small(n).then_some(n as f64),
        Quick::Cur(n) => Some(currency::to_f64(n)),
        Quick::Num(x) => (!x.is_nan()).then_some(x),
    }
}

impl Engine<'_, '_> {
    /// `folds`, the outer first, over members that [`Engine::members_told`] knows, of the aggregations `leaves` of the members' rows in `fc`, by the columns
    /// `axes` of the cells; `codes`: what is made reads the innermost members' codes. `None`: a value that is
    /// not a number the scans hold.
    pub(in crate::preview::general) fn fold_members(
        &mut self,
        folds: Vec<Fold>,
        (leaves, codes): (&[Leaf], bool),
        fc: &FCtx,
        axes: &[ColId],
    ) -> Result<Option<ByCell>, Fail> {
        match self.members_folded(folds, (leaves, codes), fc, axes) {
            Ok(by) => Ok(Some(by)),
            Err(Halt::Leave) => Ok(None),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    /// Whether each member of the columns `cols` with a value of `c` in `fc` is one that the values of the columns
    /// list there, and its row makes the context the groups of a scan are.
    pub(in crate::preview::general) fn members_told(
        &mut self,
        cols: &[ColId],
        c: ColId,
        fc: &FCtx,
    ) -> Result<bool, Fail> {
        let each = Each {
            f: String::new(),
            cols: cols.to_vec(),
            tests: Vec::new(),
            made: None,
            decimals: false,
        };
        let shape = Shape {
            each: vec![each],
            leaf: (Agg::CountRows, c),
        };
        // (a row of several members would be added to each of them)
        let t = self.col_table(c)?;
        // (nor does a table that they reach otherwise than from many to one list a blank for rows without a match)
        let path = self.expanded_in(fc, t);
        for of in cols {
            let home = self.col_table(*of)?;
            // (across a one-to-one relationship a row without a match shows no blank either)
            let hops = hops_to(&path, home);
            let pair = |r: &usize| self.rels.get(*r).is_none_or(|r| r.from_one && r.to_one);
            if hops.is_none_or(|h| h.iter().any(pair)) || self.group_lut(fc, t, *of)?.is_none() {
                return Ok(false);
            }
            if home != t && self.ctx.st.security.is_some() && self.under_a_hidden_blank(fc, t, *of)? {
                return Ok(false);
            }
        }
        match self.members_seen(&shape, fc) {
            Ok(()) => Ok(true),
            Err(Halt::Leave) => Ok(false),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    /// Whether rows of `t` have no match in the table of `of`, which lists no blank row for them: roles hide it, or the
    /// rows that would show it.
    fn under_a_hidden_blank(&mut self, fc: &FCtx, t: TabId, of: ColId) -> Result<bool, Fail> {
        let home = self.col_table(of)?;
        // (a key is blank in no row of its table)
        let told = self.unique_col(home)?.unwrap_or(of);
        if self.has_blank_row(home)? && self.values_codes(fc, told, true)?.contains(&0) {
            return Ok(false);
        }
        let Some(lut) = self.group_lut(fc, t, told)? else {
            return Ok(true);
        };
        let key = self.col(lut.reads())?;
        let map = lut.map_codes().unwrap_or(&[]);
        Ok(map.iter().skip(1).any(|k| *k == 0) || self.blank_code_kept(&key)?)
    }

    fn members_folded(
        &mut self,
        folds: Vec<Fold>,
        (leaves, codes): (&[Leaf], bool),
        fc: &FCtx,
        axes: &[ColId],
    ) -> Done<ByCell> {
        let first = leaves.first().ok_or(Halt::Leave)?;
        if folds.len() > MAX_NESTED || leaves.len() > MAX_LEAVES {
            return Err(Halt::Leave);
        }
        let each = folds.into_iter().map(|f| Each {
            f: f.f.to_string(),
            cols: f.cols,
            tests: f.tests,
            made: f.made,
            decimals: f.decimals,
        });
        let shape = Shape {
            each: each.collect(),
            leaf: (first.agg, first.c),
        };
        // (one aggregation alone needs no list of the groups)
        let alone = leaves.len() == 1 && first.beside.is_none() && !codes;
        let leaves = if alone { &[] } else { leaves };
        let (cards, folded) = self.folded_members(&shape, leaves, fc, axes)?;
        Ok(ByCell { cards, folded })
    }

    /// The groups of several aggregations by the columns `cols`, folded by the first `cells` of them.
    pub(super) fn fold_several(
        &mut self,
        leaves: &[Leaf],
        fc: &FCtx,
        cols: &[ColId],
        cells: usize,
        inner: &Each,
    ) -> Done<(Vec<usize>, Folded)> {
        let made = inner.made.as_ref().ok_or(Halt::Leave)?;
        let t = self.col_table(leaves.first().ok_or(Halt::Leave)?.c)?;
        for l in leaves {
            if self.col_table(l.c)? != t {
                return Err(Halt::Leave);
            }
        }
        let through = self.read_through(fc, t, cols)?;
        if !through.fanned.is_empty() || through.pos.len() != cols.len() {
            return Err(Halt::Leave);
        }
        let cards: Vec<usize> = through.keys.iter().map(|(_, l)| l.card.max(1)).collect();
        let plain: Vec<(Agg, ColId)> = leaves
            .iter()
            .filter(|l| l.beside.is_none())
            .map(|l| (l.agg, l.c))
            .collect();
        self.prefetch_sums(&plain, fc, cols)?;
        // the plain ones, whose groups are numbered alike
        let mut plans: Vec<Option<VecPlan>> = Vec::with_capacity(leaves.len());
        for l in leaves {
            plans.push(match &l.beside {
                Some(_) => None,
                None => Some(self.vector_plan(l.agg, l.c, fc, cols)?.ok_or(Halt::Leave)?),
            });
        }
        let one = plans.iter().flatten().next().ok_or(Halt::Leave)?;
        let (by, pos) = (one.entry.by.clone(), one.pos.clone());
        let dense = one.entry.cards.clone();
        let alike = |p: &VecPlan| {
            let same = match (&by, &p.entry.by) {
                (None, None) => p.entry.cards == dense,
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            };
            same && p.pos == pos
        };
        if !plans.iter().flatten().all(alike) {
            return Err(Halt::Leave);
        }
        let groups = match &by {
            Some(by) => by.groups(),
            None => numbered::product(&dense).ok_or(Halt::Leave)?,
        };
        self.tick(groups.saturating_mul(leaves.len()))?;
        let mut strides = vec![0u64; pos.len()];
        for (slot, p) in strides.iter_mut().zip(&pos) {
            if *p < cells {
                let after = cards.get(p.saturating_add(1)..cells).unwrap_or(&[]);
                *slot = (after.iter())
                    .try_fold(1u64, |a, c| a.checked_mul(*c as u64))
                    .ok_or(Halt::Leave)?;
            }
        }
        let entry = Arc::clone(&one.entry);
        let mut reads: Vec<Option<Read>> = Vec::with_capacity(plans.len());
        for p in plans {
            reads.push(match p {
                None => None,
                Some(p) => Some(self.group_reads(p, groups)?),
            });
        }
        // the ones whose rows are compared with a number of their member
        for (i, l) in leaves.iter().enumerate() {
            let Some(b) = &l.beside else { continue };
            let limits = self.limits(b, &reads, &entry, &strides, groups)?;
            let read = self.kept_beside((l.agg, l.c, b.on), fc, cols, (&by, groups), &limits)?;
            if let Some(slot) = reads.get_mut(i) {
                *slot = Some(read);
            }
        }
        let reads: Vec<Read> = reads.into_iter().flatten().collect();
        // the codes of a group by the columns' own places
        let one = |task: usize| -> Option<Folded> {
            let first = task.checked_mul(TASK)?;
            let mut out = Folded::new();
            let (mut held, mut codes) = (vec![0u32; pos.len()], vec![0u32; cols.len()]);
            let mut values = [Quick::Blank; MAX_LEAVES];
            let mut w = Work::default();
            for g in first..first.saturating_add(TASK).min(groups) {
                let mut some = false;
                for (slot, r) in values.iter_mut().zip(&reads) {
                    *slot = r.at(g)?;
                    some |= !matches!(slot, Quick::Blank);
                }
                if !some {
                    continue;
                }
                entry.codes(g, &mut w, &mut held);
                for (p, c) in pos.iter().zip(&held) {
                    if let Some(slot) = codes.get_mut(*p) {
                        *slot = *c;
                    }
                }
                let cell = cell_of(&held, &strides);
                push_made(
                    &mut out,
                    cell,
                    values.get(..reads.len())?,
                    &codes,
                    (made, inner.decimals),
                )?;
            }
            Some(out)
        };
        let tasks = groups.div_ceil(TASK);
        let parts: Option<Vec<Folded>> = match scan::configured_threads() > 1 && tasks > 2 {
            true => scan::pool::map(tasks, one).and_then(|p| p.into_iter().collect()),
            false => (0..tasks).map(one).collect(),
        };
        Ok((cards, in_order(parts.ok_or(Halt::Leave)?.concat())))
    }

    /// The values that the least or the greatest of the `groups` groups of `p` can be: an extreme is a place in the
    /// order of the column's values. No more of them are made than there are groups. `None`: the scan holds something else.
    pub(super) fn extremes(&mut self, p: &VecPlan, groups: usize) -> Done<Option<Extremes>> {
        let Acc::Ranks { order, .. } = &p.entry.acc else {
            return Ok(None);
        };
        let places = order.as_ref().map_or(p.d.values.len(), |o| o.len());
        self.tick(places.min(groups))?;
        p.d.values.ready();
        let mut all = Extremes {
            d: Arc::clone(&p.d),
            codes: match order {
                Some(met) => Codes::Met(Arc::clone(met)),
                None => Codes::Every(self.rank_table(&p.d)),
            },
            made: None,
        };
        if places < groups {
            all.made = Some(scan::pool::table(places, |r| all.value(r)));
        }
        Ok(Some(all))
    }

    /// The value of each group of `p`, read as it is asked where the scan holds a number.
    fn group_reads(&mut self, p: VecPlan, groups: usize) -> Done<Read> {
        if groups == 0 || p.quick(Some(0)).is_some() {
            return Ok(Read::Plan(p));
        }
        if let Some(extremes) = self.extremes(&p, groups)? {
            let of = |g| extremes.at(&p, g).unwrap_or(Quick::Num(f64::NAN));
            let read = scan::pool::table(groups, of);
            // (a date, a text, a truth)
            if read.iter().any(|q| matches!(q, Quick::Num(x) if x.is_nan())) {
                return Err(Halt::Leave);
            }
            return Ok(Read::Values(read));
        }
        if groups > MAX_MADE {
            return Err(Halt::Leave);
        }
        let mut out = Vec::with_capacity(groups);
        for g in 0..groups {
            out.push(quick(&self.plan_value(&p, Some(g))?).ok_or(Halt::Leave)?);
        }
        Ok(Read::Values(out))
    }

    /// The least and the greatest number the conditions `b` leave in each group, both of them kept.
    fn limits(
        &mut self,
        b: &Beside,
        reads: &[Option<Read>],
        entry: &Entry,
        strides: &[u64],
        groups: usize,
    ) -> Done<Vec<(f64, f64)>> {
        let _held = self.charge_bytes(
            &move || format!("the limits of {groups} groups"),
            groups.saturating_mul(16),
        )?;
        let d = self.col(b.on)?;
        // (`==` tells a blank from zero, which these numbers do not)
        let blank = self.blank_code_kept(&d)?;
        let limits = |g: usize, held: &mut [u32], w: &mut Work| -> Option<(f64, f64)> {
            let mut values = [Quick::Blank; MAX_LEAVES];
            let mut some = false;
            for (slot, r) in values.iter_mut().zip(reads) {
                if let Some(r) = r {
                    *slot = r.at(g)?;
                    some |= !matches!(slot, Quick::Blank);
                }
            }
            if !some {
                // (no row, or rows whose values are all blank: told below by the numbers alone)
                values = [Quick::Blank; MAX_LEAVES];
            }
            entry.codes(g, w, held);
            let given = Given {
                values: values.get(..reads.len())?,
                codes: &[],
                cell: cell_of(held, strides),
            };
            let (mut least, mut most) = (f64::NEG_INFINITY, f64::INFINITY);
            for (op, made) in &b.tests {
                let v = made(&given)?;
                let x = number(v)?;
                match *op {
                    "<" => most = most.min(x.next_down()),
                    "<=" => most = most.min(x),
                    ">=" => least = least.max(x),
                    ">" => least = least.max(x.next_up()),
                    "==" if matches!(v, Quick::Blank) || blank && x == 0.0 => return None,
                    "=" | "==" => (least, most) = (least.max(x), most.min(x)),
                    _ => return None,
                }
            }
            Some((least, most))
        };
        let task = |t: usize| -> Option<Vec<(f64, f64)>> {
            let from = t.checked_mul(TASK)?;
            let (mut held, mut w) = (vec![0u32; strides.len()], Work::default());
            (from..from.saturating_add(TASK).min(groups))
                .map(|g| limits(g, &mut held, &mut w))
                .collect()
        };
        let tasks = groups.div_ceil(TASK);
        let parts = scan::pool::map(tasks, task).unwrap_or_else(|| (0..tasks).map(task).collect());
        let parts: Option<Vec<_>> = parts.into_iter().collect();
        Ok(parts.ok_or(Halt::Leave)?.concat())
    }

    /// `agg(c)` of the rows of each group whose value of `on` is within the limits of the group.
    fn kept_beside(
        &mut self,
        (agg, c, on): (Agg, ColId, ColId),
        fc: &FCtx,
        cols: &[ColId],
        (by, groups): (&Option<Arc<numbered::Numbered>>, usize),
        limits: &[(f64, f64)],
    ) -> Done<Read> {
        let t = self.col_table(c)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        let own = self.group_lut(fc, t, on)?.ok_or(Halt::Leave)?;
        let xs = self.numbers_beside(on, own.map_codes())?.ok_or(Halt::Leave)?;
        let through = self.read_through(fc, t, cols)?;
        let p = self.pred(&through.base, t)?;
        let keys = match by {
            None => through.keys,
            Some(by) => {
                let bytes = Self::group_bytes(agg, d.values.len());
                let made = self.numbered((t, n), &through.base, p.as_ref(), &through.keys, (bytes, true))?;
                let (keys, same) = made.ok_or(Halt::Leave)?;
                if !Arc::ptr_eq(by, &same) {
                    return Err(Halt::Leave);
                }
                keys
            }
        };
        let _held = self.charge_bytes(&move || format!("the rows kept of {n}"), n)?;
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in &keys {
            datas.push(self.col(l.col)?);
        }
        let compared = self.col(own.col)?;
        let parts = keys.iter().zip(&datas).map(|((_, l), d)| l.part(d));
        let key = scan::Key::new(parts.collect()).ok_or(Halt::Leave)?;
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let kept = scan::rows_between(n, &key, xs.of(compared.codes.col()), limits).ok_or(Halt::Leave)?;
        drop(key);
        let mut p = p.unwrap_or_else(|| PredSet::all(n));
        p.mask(Arc::new(kept));
        let entry = self
            .compute_with(agg, c, &d, n, Some(p), &keys)?
            .ok_or(Halt::Leave)?;
        let plan = VecPlan {
            agg,
            c,
            d,
            entry: Arc::new(entry),
            pos: Vec::new(),
        };
        self.group_reads(plan, groups)
    }

    /// The sum of `c` over the members of a cell from the sum of the cell: whether the sums are exact however they
    /// are added.
    pub(in crate::preview::general) fn adds_exactly(&mut self, c: ColId) -> Result<bool, Fail> {
        match self.sums_exactly(c) {
            Ok(exact) => Ok(exact),
            Err(Halt::Leave) => Ok(false),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    /// The members of `c` that have a value of `summed`, as a distinct count: of which column, and in which
    /// context. `None`: a member may be several rows of its table.
    pub(in crate::preview::general) fn members_counted(
        &mut self,
        c: ColId,
        summed: ColId,
        fc: &FCtx,
    ) -> Result<Option<(ColId, FCtx)>, Fail> {
        match self.counted_as(c, summed, fc) {
            Ok(r) => Ok(Some(r)),
            Err(Halt::Leave) => Ok(None),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    fn counted_as(&mut self, c: ColId, summed: ColId, fc: &FCtx) -> Done<(ColId, FCtx)> {
        let t: TabId = self.col_table(summed)?;
        let counted = if self.col_table(c)? == t {
            // (a filter of several columns, or of rows, is not replaced whole)
            let alone = |f: &Filter| match &f.kind {
                FKind::Code(_) | FKind::Codes(_) => true,
                _ => f.table != t,
            };
            if !fc.filters.iter().all(alone) {
                return Err(Halt::Leave);
            }
            c
        } else {
            self.key_of_members(c, t, fc)?.ok_or(Halt::Leave)?
        };
        // the rows that have a value: the others give their member a blank, which is not counted
        let d = self.col(summed)?;
        let mut fc = fc.child();
        if self.blank_code_kept(&d)? {
            let mut some = vec![true; d.values.len()];
            if let Some(blank) = some.first_mut() {
                *blank = false;
            }
            fc.filters.push(Filter {
                table: t,
                cols: Arc::new(vec![summed]),
                kind: FKind::Codes(Arc::new(some)),
            });
        }
        Ok((counted, fc))
    }
}

/// The number of a value that is one.
pub(in crate::preview::general) fn plain_number(v: &V) -> Option<f64> {
    match v {
        V::Num(_) | V::Cur(_) => num(v).ok().flatten(),
        _ => None,
    }
}
