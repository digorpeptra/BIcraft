//! Members folded for the plan by blocks (`docs/dev/engine.md`, "Folds over members"): what each member
//! gives is a function of a few aggregations of its rows, computed group by group of the store's own scans and
//! folded by cell at once, so that no list of the pairs of a cell and a member is made.
//!
//! Role: evaluate measure (fast-path)

use std::borrow::Cow;
use std::sync::Arc;

use bicraft_env::seams::Seam;

use super::super::super::super::trace;
use super::super::super::super::{Fail, hops_to};
use super::super::super::brought::{Brought, Of, added, by_row};
use super::super::super::numbered::{self, Numbered, Work};
use super::super::super::{Acc, Entry, FKind, Filter, Lut, PredSet, Quick};
use super::super::{Agg, ColId, Done, Engine, FCtx, Halt, TabId, V, VecPlan, scan};
use super::{
    Each, FEW_PAIRS, Folded, MAX_MADE, MAX_NESTED, Met, ROWS_PER_PAIR, Shape, TASK, Test, cell_of, in_order,
    push, shown,
};
use crate::preview::general::limits::{self, InRows};
use crate::preview::store::{ColData, Places};
use crate::preview::{currency, whole};

/// Most cells that each task of a scan folds its groups into ([`Engine::fold_as_met`]).
const FOLDED_CELLS: Seam = Seam::new("percell::fold::FOLDED_CELLS", 1 << 10);

#[cfg(test)]
thread_local! {
    /// Folds of groups that were not held ([`Engine::fold_as_met`]), so far on this thread.
    pub(in crate::preview::general) static AS_MET: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Aggregations a member's value is made of, at most.
pub(in crate::preview::general) const MAX_LEAVES: usize = 6;

/// Whether a scan of `rows` rows has a place for each of so many pairs of a cell and a member.
pub(in crate::preview::general) fn few(places: Option<usize>, rows: usize) -> bool {
    places.is_some_and(|p| p <= FEW_PAIRS.get() || p.saturating_mul(ROWS_PER_PAIR.get()) <= rows)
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

/// What is folded of many members, by the columns of their aggregations (a NaN: none) and how many they are, and the members that
/// [`Made`] is to be asked of; `None`: all of them.
pub(in crate::preview::general) type Many =
    Arc<dyn Fn(&[&[f64]], usize) -> Option<(Vec<f64>, Vec<u32>)> + Send + Sync>;

/// An iterator over members, as a plan has it.
pub(in crate::preview::general) struct Fold {
    pub(in crate::preview::general) f: &'static str,
    pub(in crate::preview::general) cols: Vec<ColId>,
    /// What the value of a member must be to count, or what is made of it: never both.
    pub(in crate::preview::general) tests: Vec<Test>,
    pub(in crate::preview::general) made: Option<Made>,
    /// The values folded are decimal numbers by their type.
    pub(in crate::preview::general) decimals: bool,
    pub(in crate::preview::general) many: Option<Many>,
}

/// An aggregation of a member's rows; with [`Beside`], of those that pass it.
pub(in crate::preview::general) struct Leaf {
    pub(in crate::preview::general) agg: Agg,
    pub(in crate::preview::general) c: ColId,
    pub(in crate::preview::general) beside: Option<Beside>,
    /// What is folded is the sum of this one, exact however it is added: that of the cell's rows, whichever member each is of.
    pub(in crate::preview::general) whole: bool,
}

/// Rows compared with numbers of their member: `on op made`, all of them.
pub(in crate::preview::general) struct Beside {
    pub(in crate::preview::general) on: ColId,
    pub(in crate::preview::general) tests: Vec<BesideTest>,
}

/// A comparison with a number of the member: what makes it, and the aggregation it is where it is one as it is.
pub(in crate::preview::general) type BesideTest = (&'static str, Made, Option<usize>);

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

/// Rows that conditions keep, and the columns that group them.
type KeptBeside = (PredSet, Vec<(ColId, Arc<Lut>)>);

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
    /// The least or the greatest value of each group of `p` from `from` on; `None`: it is no number. The places first, then the
    /// codes, then the values: each is anywhere in its array, and several are waited for at once.
    pub(super) fn of_groups(&self, p: &VecPlan, from: usize, out: &mut [Option<Quick>]) {
        const NONE: u32 = u32::MAX;
        out.fill(Some(Quick::Blank));
        let Acc::Ranks { min, max, seen, .. } = &p.entry.acc else {
            return out.fill(None);
        };
        let of = if p.agg == Agg::Min { min } else { max };
        let (of, seen) = (of.get(from..).unwrap_or(&[]), seen.get(from..).unwrap_or(&[]));
        let mut found = [NONE; 256];
        let met = of.chunks(found.len()).zip(seen.chunks(found.len()));
        for ((of, seen), out) in met.zip(out.chunks_mut(found.len())) {
            let place = |r: u32| match &self.made {
                Some(_) => r,
                None => self.code(r as usize),
            };
            for ((slot, r), seen) in found.iter_mut().zip(of).zip(seen) {
                *slot = if *seen { place(*r) } else { NONE };
            }
            for (v, k) in out.iter_mut().zip(&found).filter(|(_, k)| **k != NONE) {
                *v = match &self.made {
                    Some(made) => made.get(*k as usize).copied().flatten(),
                    None => quick(&V::of_code(&self.d.values, *k)),
                };
            }
        }
    }

    /// The code at a place.
    fn code(&self, place: usize) -> u32 {
        let codes = match &self.codes {
            Codes::Met(codes) => codes.as_slice(),
            Codes::Every(places) => places.1.as_slice(),
        };
        codes.get(place).copied().unwrap_or(0)
    }

    /// The value at a place.
    fn value(&self, place: usize) -> Option<Quick> {
        quick(&V::of_code(&self.d.values, self.code(place)))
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

/// Folds `groups`, all of one cell, into `met`, but for those whose places it gives: something in them is no plain number. `None`: all of
/// them.
fn fold_many(
    met: &mut Met,
    groups: &scan::Groups<'_>,
    asked: &[(Agg, ColId)],
    from: &[(Option<usize>, Of)],
    inner: &Each,
) -> Option<Vec<u32>> {
    use scan::Made as M;
    let n = groups.rows.len();
    if let ([(Agg::Sum | Agg::Min | Agg::Max, _)], [(Some(i), Of::Units)], None, []) =
        (asked, from, &inner.made, inner.tests.as_slice())
    {
        let M::Whole(counts, xs) = groups.made.get(*i)? else {
            return None;
        };
        (counts.iter().zip(*xs)).for_each(|(k, x)| {
            if *k > 0 {
                met.units(*x);
            }
        });
        return Some(Vec::new());
    }
    // (an amount beside them is another matter)
    if met.currency || from.iter().any(|(_, of)| *of == Of::Units) {
        return None;
    }
    let mut made: Vec<Cow<'_, [f64]>> = Vec::with_capacity(asked.len());
    for ((agg, _), (i, _)) in asked.iter().zip(from) {
        let counted = |k: &u32| if *k > 0 { f64::from(*k) } else { f64::NAN };
        let of = match i {
            None => None,
            Some(i) => Some(groups.made.get(*i)?),
        };
        // (what is infinite is refused where it is met)
        let one = |k: &u32, x: f64| {
            if *k > 0 && x.abs() < f64::INFINITY {
                x
            } else {
                f64::NAN
            }
        };
        let mean = |k: &u32, x: f64| one(k, x / f64::from((*k).max(1)));
        made.push(match of {
            None => groups.rows.iter().map(counted).collect(),
            Some(M::Whole(k, _) | M::Real(k, _)) if *agg == Agg::Count => k.iter().map(counted).collect(),
            Some(M::Whole(k, xs)) => {
                let each = k.iter().zip(*xs);
                match agg {
                    Agg::Avg => each.map(|(k, x)| mean(k, *x as f64)).collect(),
                    _ => each
                        .map(|(k, x)| one(k, if whole::is_small(*x) { *x as f64 } else { f64::NAN }))
                        .collect(),
                }
            }
            Some(M::Real(k, xs)) => {
                let each = k.iter().zip(*xs);
                match agg {
                    Agg::Avg => each.map(|(k, x)| mean(k, *x)).collect(),
                    _ => each.map(|(k, x)| one(k, *x)).collect(),
                }
            }
        });
    }
    let of: Vec<&[f64]> = made.iter().map(AsRef::as_ref).collect();
    if let Some(many) = &inner.many {
        let (xs, left) = many(&of, n)?;
        met.numbers(&xs, inner.decimals, &inner.f);
        met.seen += (n as u64).saturating_sub(left.len() as u64);
        return Some(left);
    }
    let ([xs], None) = (of.as_slice(), &inner.made) else {
        return None;
    };
    let mut tests: Vec<(&str, f64)> = Vec::with_capacity(inner.tests.len());
    for t in &inner.tests {
        let V::Num(with) = t.with else { return None };
        let known = matches!(t.op.as_str(), "=" | "<>" | "<" | "<=" | ">" | ">=");
        tests.push((t.op.as_str(), known.then_some(with)?));
    }
    // (a group without a number is none's: whether it has none or one that is odd is told by its own)
    let (mut left, mut kept) = (Vec::new(), Vec::with_capacity(n));
    for (g, x) in (0u32..).zip(*xs) {
        match x.is_nan() {
            true => left.push(g),
            false => kept.push(*x),
        }
    }
    for (op, with) in tests {
        match op {
            "=" => kept.retain(|x| *x == with),
            "<>" => kept.retain(|x| *x != with),
            "<" => kept.retain(|x| *x < with),
            "<=" => kept.retain(|x| *x <= with),
            ">" => kept.retain(|x| *x > with),
            _ => kept.retain(|x| *x >= with),
        }
    }
    let decimals = from.first().is_some_and(|(_, of)| *of == Of::Reals);
    met.numbers(&kept, decimals, &inner.f);
    Some(left)
}

/// What `agg` gives of a group whose rows bring `sum`; `None`: no number that is held so.
fn quick_of(agg: Agg, of: Of, sum: &scan::Sum) -> Option<Quick> {
    use scan::Sum;
    let real = |x: f64| x.is_finite().then_some(Quick::Num(x + 0.0));
    match *sum {
        Sum::Rows(n) => Some(Quick::Num(f64::from(n))),
        Sum::Whole(0, _) | Sum::Real(0, _) => Some(Quick::Blank),
        Sum::Whole(n, _) | Sum::Real(n, _) if agg == Agg::Count => Some(Quick::Num(f64::from(n))),
        Sum::Whole(n, x) if of == Of::Units => match agg {
            Agg::Avg => currency::div_round(i128::from(x), i128::from(n)).map(Quick::Cur),
            _ => Some(Quick::Cur(x)),
        },
        Sum::Whole(n, x) if agg == Agg::Avg => real(x as f64 / f64::from(n)),
        Sum::Whole(_, x) => Some(Quick::Whole(x)),
        Sum::Real(n, x) if agg == Agg::Avg => real(x / f64::from(n)),
        Sum::Real(_, x) => real(x),
    }
}

/// The number a column is compared with; `None`: none a double holds.
fn number(q: Quick) -> Option<f64> {
    match q {
        Quick::Blank => Some(0.0),
        Quick::Whole(n) => whole::is_small(n).then_some(n as f64),
        Quick::Cur(n) => currency::is_small(n).then(|| currency::to_f64(n)),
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
            codes: false,
            many: None,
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
        }
        match self.members_seen(&shape, fc) {
            Ok(()) => Ok(true),
            Err(Halt::Leave) => Ok(false),
            Err(Halt::Stop(f)) => Err(f),
        }
    }

    /// Whether rows of `t` have no match in the table of `of`, which lists no blank row for them: roles hide it, or the
    /// rows that would show it.
    pub(in crate::preview::general) fn under_a_hidden_blank(
        &mut self,
        fc: &FCtx,
        t: TabId,
        of: ColId,
    ) -> Result<bool, Fail> {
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
            codes,
            many: f.many,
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

    /// The groups that the rows of a table make by `keys` (those at `pos` of the columns of `cards` codes; `None`: in their order), folded
    /// by the first `cells` of the columns as they are met, once all their rows are added up: neither the groups nor their
    /// numbers are held. `None`: a scan has a place for each, their numbers are known, or the aggregations are no numbers.
    pub(super) fn fold_as_met(
        &mut self,
        asked: &[(Agg, ColId)],
        (t, keys, base): (TabId, &Vec<(ColId, Arc<Lut>)>, &FCtx),
        pos: Option<&[usize]>,
        (cards, cells): (&[usize], usize),
        inner: &Each,
    ) -> Done<Option<Folded>> {
        let n = self.rows(t)?;
        let places = numbered::product(cards);
        let count = numbered::product(cards.get(..cells).unwrap_or(&[]));
        let Some(count) = count.filter(|c| *c <= FOLDED_CELLS.get()) else {
            return Ok(None);
        };
        let several =
            keys.iter().any(|(_, l)| l.numbers_rows()) || pos.is_some_and(|p| p.len() != keys.len());
        if several || few(places, n) || self.numbers_known(t, base, keys, places)? {
            return Ok(None);
        }
        if self.aggregation_by(t, n, keys) {
            return Ok(None);
        }
        let Some(Brought { read, from }) = self.brought(asked, n)? else {
            return Ok(None);
        };
        let place = |k: usize| pos.map_or(Some(k), |p| p.get(k).copied()).unwrap_or(usize::MAX);
        // (a group's cell: the codes of the cells' columns, each times the cells its next ones make)
        let mut strides = Vec::with_capacity(keys.len());
        for k in 0..keys.len() {
            let after = cards.get(place(k).saturating_add(1)..cells).unwrap_or(&[]);
            strides.push(match place(k) < cells {
                true => after.iter().fold(1u64, |a, c| a.saturating_mul(*c as u64)),
                false => 0,
            });
        }
        let p = self.pred(base, t)?;
        let kept = self.selected(n, p.as_ref())?;
        let states = count
            .saturating_mul(std::mem::size_of::<Met>())
            .saturating_mul(64);
        let bytes = scan::every_bytes(kept, read.len(), 0, 0).saturating_add(states);
        let Some(_held) = self.room_for(&|| format!("the groups {kept} rows make"), bytes) else {
            return Ok(None);
        };
        let mut data = Vec::with_capacity(keys.len());
        for (_, l) in keys {
            l.make();
            data.push(self.col(l.reads())?);
        }
        let all = PredSet::all(n);
        let sel = p.as_ref().unwrap_or(&all).selection();
        let parts: Vec<scan::KeyPart<'_>> = keys.iter().zip(&data).map(|((_, l), d)| l.part(d)).collect();
        let fills: Vec<_> = read.iter().map(|(_, numbers)| by_row(numbers)).collect();
        let numbers: Vec<_> = (read.iter().zip(&fills))
            .filter_map(|((how, numbers), fill)| Some((added(numbers, Some(fill))?, *how)))
            .collect();
        let brings: Vec<_> = numbers.iter().map(|(a, how)| (a, *how)).collect();
        if brings.len() != read.len() {
            return Ok(None);
        }
        if self.tracing() {
            let groups: Vec<ColId> = keys.iter().map(|(g, _)| *g).collect();
            let of: Vec<ColId> = asked.iter().map(|(_, c)| *c).collect();
            let agg = asked.first().map_or(Agg::CountRows, |a| a.0);
            self.trace_begin(trace::Kind::Aggregate(agg), t, &of, &groups, &base.filters);
        }
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let lang = self.lang;
        let decimals = from.first().is_some_and(|(_, of)| *of == Of::Reals);
        let made = scan::every(
            &sel,
            &parts,
            &brings,
            0,
            || (vec![Met::NONE; count], vec![0u32; cards.len()]),
            |(cells, _), groups, _| {
                let (1, [met]) = (count, cells.as_mut_slice()) else {
                    return scan::Ahead::Not;
                };
                fold_many(met, groups, asked, &from, inner).map_or(scan::Ahead::Not, scan::Ahead::Folded)
            },
            |(cells, codes), g, _| {
                let mut values = [Quick::Blank; MAX_LEAVES];
                let mut some = false;
                for ((slot, (agg, _)), (i, of)) in values.iter_mut().zip(asked).zip(&from) {
                    let sum = match i {
                        None => scan::Sum::Rows(g.rows),
                        Some(i) => *g.sums.get(*i)?,
                    };
                    *slot = quick_of(*agg, *of, &sum)?;
                    some |= !matches!(slot, Quick::Blank);
                }
                if !some {
                    return Some(false);
                }
                let mut cell = 0u64;
                for (k, stride) in strides.iter().enumerate() {
                    // (a code is looked up by its id: only where something reads it)
                    if *stride == 0 && !inner.codes {
                        continue;
                    }
                    let code = g.code(k);
                    cell = cell.wrapping_add(u64::from(code).wrapping_mul(*stride));
                    if let Some(slot) = codes.get_mut(place(k)) {
                        *slot = code;
                    }
                }
                let met = cells.get_mut(usize::try_from(cell).ok()?)?;
                let own = values.get(..asked.len())?;
                match (&inner.made, own) {
                    (Some(made), _) => met.of(own, codes, cell, (made, inner.decimals)),
                    (None, [v]) if super::keeps(lang, &inner.tests, *v)? => match *v {
                        Quick::Num(x) if decimals => met.decimal(x),
                        v => met.add(v),
                    },
                    (None, [_]) => {}
                    _ => return None,
                }
                (!met.refused).then_some(false)
            },
        );
        self.trace_end(made.is_some(), Some(count));
        let Some(made) = made else { return Ok(None) };
        let mut each = made.folded.into_iter().map(|(cells, _)| cells);
        let mut all = each.next().unwrap_or_default();
        for own in each {
            all.iter_mut().zip(&own).for_each(|(a, b)| a.join(b));
        }
        #[cfg(test)]
        AS_MET.with(|n| n.set(n.get().saturating_add(1)));
        let met = |(_, m): &(u64, Met)| m.n > 0 || m.refused || m.seen > 0;
        Ok(Some((0u64..).zip(all).filter(met).collect()))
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
        if plain.len() == leaves.len() {
            let keys = (t, &through.keys, &through.base);
            let made = self.fold_as_met(&plain, keys, Some(&through.pos), (&cards, cells), inner)?;
            if let Some(folded) = made {
                return Ok((cards, folded));
            }
        }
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
                (Some(a), Some(b)) => Numbered::alike(a, b),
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
            if l.whole {
                let dense = by.is_none() && (0..).zip(&pos).all(|(i, p): (usize, &usize)| i == *p);
                if (dense || cells == 0)
                    && let Some(folded) = self.summed_beside(
                        (l.agg, l.c, b.on),
                        fc,
                        (cols, &cards, cells),
                        (&by, groups),
                        &limits,
                        inner.decimals,
                    )?
                {
                    return Ok((cards, folded));
                }
                let kept = self.rows_kept_beside((l.agg, l.c, b.on), fc, cols, (&by, groups), &limits)?;
                let folded =
                    self.summed_by_cell((l.agg, l.c), fc, (cols, cells, &cards), kept, inner.decimals)?;
                return Ok((cards, folded));
            }
            let read = self.kept_beside((l.agg, l.c, b.on), fc, cols, (&by, groups), &limits)?;
            if let Some(slot) = reads.get_mut(i) {
                *slot = Some(read);
            }
        }
        let reads: Vec<Read> = reads.into_iter().flatten().collect();
        // the codes of a group by the columns' own places
        let one = |task: usize| -> Option<Folded> {
            let first = task.checked_mul(TASK.get())?;
            let mut out = Folded::new();
            let (mut held, mut codes) = (vec![0u32; pos.len()], vec![0u32; cols.len()]);
            let mut values = [Quick::Blank; MAX_LEAVES];
            let mut w = Work::default();
            for g in first..first.saturating_add(TASK.get()).min(groups) {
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
        let tasks = groups.div_ceil(TASK.get());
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
                None => Codes::Every(self.end_table(&p.d)),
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
            let read = scan::pool::filled(groups, |from, out| extremes.of_groups(&p, from, out));
            // (a date, a text, a truth is none)
            let read: Option<Vec<Quick>> = read.into_iter().collect();
            return Ok(Read::Values(read.ok_or(Halt::Leave)?));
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
            for (op, made, _) in &b.tests {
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
        // (an aggregation as it is: read out of the scan, no value made for it)
        if let [(op @ (">" | ">=" | "<" | "<="), _, Some(leaf))] = b.tests.as_slice()
            && let Some(Some(r)) = reads.get(*leaf)
        {
            let one = |g: usize| match r.at(g).and_then(number) {
                None => (f64::NAN, f64::NAN),
                Some(x) => match *op {
                    ">" => (x.next_up(), f64::INFINITY),
                    ">=" => (x, f64::INFINITY),
                    "<" => (f64::NEG_INFINITY, x.next_down()),
                    _ => (f64::NEG_INFINITY, x),
                },
            };
            let made = scan::pool::table(groups, one);
            return match made.iter().any(|(least, _)| least.is_nan()) {
                true => Err(Halt::Leave),
                false => Ok(made),
            };
        }
        let task = |t: usize| -> Option<Vec<(f64, f64)>> {
            let from = t.checked_mul(TASK.get())?;
            let (mut held, mut w) = (vec![0u32; strides.len()], Work::default());
            (from..from.saturating_add(TASK.get()).min(groups))
                .map(|g| limits(g, &mut held, &mut w))
                .collect()
        };
        let tasks = groups.div_ceil(TASK.get());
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
        (by, groups): (&Option<Arc<Numbered>>, usize),
        limits: &[(f64, f64)],
    ) -> Done<Read> {
        let (p, keys) = self.rows_kept_beside((agg, c, on), fc, cols, (by, groups), limits)?;
        let (n, d) = (self.rows(self.col_table(c)?)?, self.col(c)?);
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

    /// The rows of the table of `c` whose value of `on` is within the limits of their group, and the columns that group them.
    fn rows_kept_beside(
        &mut self,
        (agg, c, on): (Agg, ColId, ColId),
        fc: &FCtx,
        cols: &[ColId],
        (by, groups): (&Option<Arc<Numbered>>, usize),
        limits: &[(f64, f64)],
    ) -> Done<KeptBeside> {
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
                let met = by.holds_met();
                let made = self.numbered((t, n), &through.base, p.as_ref(), &through.keys, (bytes, met))?;
                let (keys, same) = made.ok_or(Halt::Leave)?;
                if !Numbered::alike(by, &same) {
                    return Err(Halt::Leave);
                }
                keys
            }
        };
        let _held = self.charge_bytes(&move || format!("the rows kept of {n} in {groups} groups"), n)?;
        let mut datas = Vec::with_capacity(keys.len());
        for (_, l) in &keys {
            datas.push(self.col(l.col)?);
        }
        let compared = self.col(own.col)?;
        let parts = keys.iter().zip(&datas).map(|((_, l), d)| l.part(d));
        let key = scan::Key::new(parts.collect()).ok_or(Halt::Leave)?;
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let kept = scan::rows_between(n, &key, xs.of(compared.codes.col())?, limits).ok_or(Halt::Leave)?;
        drop(key);
        let mut p = p.unwrap_or_else(|| PredSet::all(n));
        p.mask(Arc::new(kept));
        Ok((p, keys))
    }

    /// The sum of the whole numbers, or the amounts, of `c` over the rows whose value of `on` is within the limits of their group, in each
    /// cell: the first `cells` of `cols`, of which there are `cards` codes. The rows are judged and added as they are read, once.
    /// `None`: the groups are not told by the codes of the columns alone, or the numbers are others.
    fn summed_beside(
        &mut self,
        (agg, c, on): (Agg, ColId, ColId),
        fc: &FCtx,
        (cols, cards, cells): (&[ColId], &[usize], usize),
        (by, groups): (&Option<Arc<Numbered>>, usize),
        limits: &[(f64, f64)],
        decimals: bool,
    ) -> Done<Option<Folded>> {
        if agg != Agg::Sum || by.is_some() || groups == 0 {
            return Ok(None);
        }
        let t = self.col_table(c)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        let (_, amounts, wholes) = d.kinds();
        let per_code = match (amounts, wholes) {
            (true, _) => self.cur_codes(&d),
            (_, true) => self.int_codes(c, &d)?,
            _ => None,
        };
        let Some(per_code) = per_code else {
            return Ok(None);
        };
        // (many numbers have ids that follow them, or are looked up once a row)
        if d.values.len() >= limits::from() && d.codes.affine().is_none() {
            self.numbers_in_rows(&d, n, 1);
        }
        let line = InRows::new(&d);
        let column = d.codes.col();
        let number = |code: usize| {
            per_code
                .get(code)
                .copied()
                .flatten()
                .unwrap_or(scan::Added::NO_WHOLE)
        };
        let table: Vec<i64> = match (&line, column) {
            (Some(_), _) => Vec::new(),
            (None, scan::Col::Packed(p)) if p.is_lazy() || p.is_far() => return Ok(None),
            (None, scan::Col::Packed(p)) => p.lut().iter().map(|c| number(*c as usize)).collect(),
            (None, scan::Col::Plain(_)) => (0..per_code.len()).map(number).collect(),
        };
        let added = match &line {
            Some(l) => {
                let (ids, first, base, step) = l.even().ok_or(Halt::Leave)?;
                (scan::Col::Packed(ids), scan::Summed::Line { first, base, step })
            }
            None => (column, scan::Summed::Table(&table)),
        };
        let own = self.group_lut(fc, t, on)?.ok_or(Halt::Leave)?;
        let xs = self.numbers_beside(on, own.map_codes())?.ok_or(Halt::Leave)?;
        let through = self.read_through(fc, t, cols)?;
        let p = self.pred(&through.base, t)?.unwrap_or_else(|| PredSet::all(n));
        let mut datas = Vec::with_capacity(through.keys.len());
        for (_, l) in &through.keys {
            datas.push(self.col(l.col)?);
        }
        let compared = self.col(own.col)?;
        let parts = through.keys.iter().zip(&datas).map(|((_, l), d)| l.part(d));
        let key = scan::Key::new(parts.collect()).ok_or(Halt::Leave)?;
        if key.groups() != groups {
            return Ok(None);
        }
        let own_cards = cards.get(..cells).unwrap_or(&[]).to_vec();
        let count = numbered::product(&own_cards).ok_or(Halt::Leave)?.max(1);
        let _held = self.charge_bytes(
            &move || format!("the sums of {count} cells"),
            count
                .saturating_mul(48)
                .saturating_mul(scan::configured_threads()),
        )?;
        self.tick_scan(n)?;
        self.trace_scanned(n);
        let made = scan::sums_between(
            &p.selection(),
            &key,
            xs.of(compared.codes.col())?,
            limits,
            added,
            (count, groups.div_ceil(count)),
        );
        let Some(made) = made else { return Ok(None) };
        #[cfg(test)]
        limits::ADDED.with(|n| n.set(n.get().saturating_add(1)));
        let (sums, counts) = made.into_iter().unzip();
        let sums = scan::Sums::new(sums, counts);
        let entry = Entry {
            cards: own_cards,
            by: None,
            acc: if amounts { Acc::Cur(sums) } else { Acc::Int(sums) },
        };
        let plan = VecPlan {
            agg,
            c,
            d: Arc::clone(&d),
            entry: Arc::new(entry),
            pos: Vec::new(),
        };
        self.tick(count)?;
        let mut out = Folded::new();
        for g in 0..count {
            let v = plan.quick(Some(g)).ok_or(Halt::Leave)?;
            if !matches!(v, Quick::Blank) {
                push(&mut out, g as u64, v, decimals);
            }
        }
        Ok(Some(in_order(out)))
    }

    /// `agg(c)`, which adds up, of the rows `kept` in each cell: the first `cells` of `cols`, of which there are `cards` codes.
    fn summed_by_cell(
        &mut self,
        (agg, c): (Agg, ColId),
        fc: &FCtx,
        (cols, cells, cards): (&[ColId], usize, &[usize]),
        (kept, _): KeptBeside,
        decimals: bool,
    ) -> Done<Folded> {
        let t = self.col_table(c)?;
        let (n, d) = (self.rows(t)?, self.col(c)?);
        let through = self.read_through(fc, t, cols.get(..cells).unwrap_or(&[]))?;
        if !through.fanned.is_empty() || through.pos.len() != cells {
            return Err(Halt::Leave);
        }
        let entry = self
            .compute_with(agg, c, &d, n, Some(kept), &through.keys)?
            .ok_or(Halt::Leave)?;
        let mut strides = vec![0u64; cells];
        for (slot, p) in strides.iter_mut().zip(&through.pos) {
            let after = cards.get(p.saturating_add(1)..cells).unwrap_or(&[]);
            *slot = (after.iter())
                .try_fold(1u64, |a, c| a.checked_mul(*c as u64))
                .ok_or(Halt::Leave)?;
        }
        let groups = match &entry.by {
            Some(by) => by.groups(),
            None => numbered::product(&entry.cards).ok_or(Halt::Leave)?,
        };
        let plan = VecPlan {
            agg,
            c,
            d,
            entry: Arc::new(entry),
            pos: Vec::new(),
        };
        self.tick(groups)?;
        let (mut out, mut held, mut w) = (Folded::new(), vec![0u32; cells], Work::default());
        for g in 0..groups {
            let v = plan.quick(Some(g)).ok_or(Halt::Leave)?;
            if !matches!(v, Quick::Blank) {
                plan.entry.codes(g, &mut w, &mut held);
                push(&mut out, cell_of(&held, &strides), v, decimals);
            }
        }
        Ok(in_order(out))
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
                FKind::Code(_) | FKind::Codes(_) | FKind::Limits(_) => true,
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

/// The number of a value that is one, and that a double tells from the others.
pub(in crate::preview::general) fn plain_number(v: &V) -> Option<f64> {
    match v {
        V::Num(x) => Some(*x),
        V::Cur(n) => currency::is_small(*n).then(|| currency::to_f64(*n)),
        _ => None,
    }
}
