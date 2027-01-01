//! The first cells of a grouping by several columns in the plan by blocks (`docs/dev/engine.md`, "First rows and
//! pages"): `TOPN` over `SUMMARIZECOLUMNS` by what the rows of a table count or add up to. The rows are added up as
//! their
//! groups are told apart ([`scan::firsts`]) and the few that may be shown are the only ones made: no list of every group, no
//! number for each row, no second scan.
//!
//! Role: group table row (fast-path)

use std::sync::atomic::{AtomicBool, Ordering};

use super::super::super::storage::PredSet;
use super::super::super::storage::brought::{Brought, Numbers, Of, added, by_row};
use super::super::super::storage::fan::Through;
use super::super::super::trace::Kind;
use super::super::cols::BlankAt;
use super::super::plan::Cells;
use super::pages::named;
use super::plain::{Leading, Led, Sieve};
use super::*;
use crate::preview::seam;
use bicraft_env::seams::Seam;
use scan::{Added, Sum};

/// Fewest rows read so.
const LEAST: Seam = seam("batch::firsts::LEAST", 1 << 12, 8);
/// Groups the columns could make up to which a scan has a place for each: their counts stay in a core's own cache, 8 bytes
/// each. Fewer where the rows are fewer than they; past them too, while there is not one for this many rows.
const PLACES: Seam = seam("batch::firsts::PLACES", 1 << 19, 1);
const ROWS_PER_GROUP: Seam = seam("batch::firsts::ROWS_PER_GROUP", 4, 1 << 20);

/// Texts whose order is made to tell apart groups that tie, whether many do or not.
const FEW_TEXTS: Seam = seam("batch::firsts::FEW_TEXTS", 1 << 12, 4);

#[cfg(test)]
thread_local! {
    /// Lists of first groups made so on this thread.
    pub(in crate::preview::general::batch) static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// Values of a dimension counted among the rows that lead to them.
    pub(in crate::preview::general::batch) static MET: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// The groups met by the last reading of every group, and those it kept.
    pub(super) static KEPT: std::cell::Cell<(usize, usize)> = const { std::cell::Cell::new((0, 0)) };
}

/// The columns of a grouping, each with the codes the rows give it by their key.
type KeyedCodes = Vec<(ColId, Arc<Lut>)>;

/// The facts read, the aggregations of their rows asked for, and what gives the rows the codes of the groups.
type AtOnce = (TabId, Vec<(Agg, ColId)>, KeyedCodes);

/// What a group's numbers give.
fn value(agg: Agg, of: Of, sum: &Sum) -> Result<V, Wrong> {
    let count = |n: u32| if n == 0 { V::Blank } else { V::Num(f64::from(n)) };
    Ok(match *sum {
        Sum::Rows(n) => count(n),
        Sum::Whole(n, _) | Sum::Real(n, _) if n == 0 || agg == Agg::Count => count(n),
        Sum::Whole(n, x) if of == Of::Units => match agg {
            Agg::Avg => currency::div_round(i128::from(x), i128::from(n))
                .map(V::Cur)
                .ok_or_else(|| Fail::from(currency::Wrong::TooLarge))?,
            _ => V::Cur(x),
        },
        Sum::Whole(n, x) if agg == Agg::Avg => V::Num(x as f64 / f64::from(n)),
        Sum::Whole(_, x) => V::whole_result(i128::from(x)),
        Sum::Real(n, x) if agg == Agg::Avg => V::Num(x / f64::from(n)),
        Sum::Real(_, x) => V::Num(x),
    })
}

/// A whole number that grows as the values do, none of the two ends; `None`: a value ordered another way.
fn place(v: &V) -> Option<u64> {
    let place = match v {
        V::Cur(x) => (*x as u64) ^ (1 << 63),
        V::Num(x) if x.is_finite() && !whole::is_past(*x) => {
            let bits = (x + 0.0).to_bits();
            if bits >> 63 == 1 { !bits } else { bits | 1 << 63 }
        }
        _ => return None,
    };
    (place != 0 && place != u64::MAX).then_some(place)
}

/// Groups with what their rows add up to.
pub(super) struct Told {
    pub(super) n: usize,
    /// The codes of each, a column after the other.
    pub(super) codes: Vec<Codes>,
    pub(super) sums: Vec<(Agg, ColId, Column)>,
}

/// Whether `x` is made of aggregations of the rows of its cell and of nothing else, which are added to `out`.
fn made_of_sums(x: &X, out: &mut Vec<(Agg, ColId)>, depth: usize) -> bool {
    let Some(d) = depth.checked_add(1).filter(|d| *d < 64) else {
        return false;
    };
    let mut all = |xs: &[X]| xs.iter().all(|x| made_of_sums(x, out, d));
    match x {
        X::Const(_) => true,
        X::Agg(agg @ (Agg::CountRows | Agg::Count | Agg::Sum | Agg::Avg | Agg::Min | Agg::Max), c) => {
            if !out.contains(&(*agg, *c)) {
                out.push((*agg, *c));
            }
            true
        }
        X::Fun(_, xs) | X::First(xs) => all(xs),
        X::Cmp(_, _, xs) | X::Both(_, xs) => all(xs.as_slice()),
        X::If(xs) => all(xs.as_slice()),
        X::Named(_, x) | X::Blank(x) | X::Fails(x) => made_of_sums(x, out, d),
        X::Caught(a, b) => made_of_sums(a, out, d) && made_of_sums(b, out, d),
        _ => false,
    }
}

/// What `agg` gives of a group as 64 bits: those of a double, or of a whole number of units; `None`: a number that is
/// neither.
fn word(agg: Agg, of: Of, sum: &Sum) -> Option<u64> {
    let blank = if of == Of::Units && agg != Agg::Count {
        Added::NO_WHOLE as u64
    } else {
        Added::NO_REAL
    };
    let real = |x: f64| (x.is_finite() && !whole::is_past(x)).then(|| (x + 0.0).to_bits());
    let small = |x: i64| whole::is_small(x).then(|| (x as f64).to_bits());
    match *sum {
        Sum::Rows(n) => Some(f64::from(n).to_bits()),
        Sum::Whole(0, _) | Sum::Real(0, _) => Some(blank),
        Sum::Whole(n, _) | Sum::Real(n, _) if agg == Agg::Count => Some(f64::from(n).to_bits()),
        Sum::Whole(n, x) if of == Of::Units => match agg {
            Agg::Avg => currency::div_round(i128::from(x), i128::from(n)).map(|x| x as u64),
            _ => Some(x as u64),
        }
        .filter(|x| *x != Added::NO_WHOLE as u64),
        Sum::Whole(n, x) if agg == Agg::Avg => Some((x as f64 / f64::from(n)).to_bits()),
        Sum::Whole(_, x) => small(x),
        Sum::Real(n, x) if agg == Agg::Avg => real(x / f64::from(n)),
        Sum::Real(_, x) => real(x),
    }
}

/// The [`word`]s of many groups, one group's after another's, added to `out`; `None`: one of them has none.
fn words(
    groups: &scan::Groups<'_>,
    asked: &[(Agg, ColId)],
    from: &[(Option<usize>, Of)],
    out: &mut Vec<u64>,
) -> Option<()> {
    use scan::Made as M;
    let (start, width) = (out.len(), asked.len());
    out.resize(start.saturating_add(groups.rows.len().saturating_mul(width)), 0);
    for (at, ((agg, _), (i, of))) in asked.iter().zip(from).enumerate() {
        let slots = out.get_mut(start..)?.iter_mut().skip(at).step_by(width);
        let made = match i {
            None => None,
            Some(i) => Some(groups.made.get(*i)?),
        };
        let mut fine = true;
        // (where one is not as it should be, all are made again, one by one)
        let mut real = |k: &u32, x: f64| {
            fine &= *k == 0 || (x.is_finite() && !whole::is_past(x));
            if *k == 0 {
                Added::NO_REAL
            } else {
                (x + 0.0).to_bits()
            }
        };
        match made {
            None => (slots.zip(groups.rows)).for_each(|(o, k)| *o = f64::from(*k).to_bits()),
            Some(M::Whole(k, _) | M::Real(k, _)) if *agg == Agg::Count => {
                slots.zip(*k).for_each(|(o, k)| *o = real(k, f64::from(*k)));
            }
            Some(M::Whole(k, xs)) if *of == Of::Units => {
                if *agg == Agg::Avg {
                    return None;
                }
                for (o, (k, x)) in slots.zip(k.iter().zip(*xs)) {
                    fine &= *x != Added::NO_WHOLE;
                    *o = if *k == 0 { Added::NO_WHOLE } else { *x } as u64;
                }
            }
            Some(M::Whole(k, xs)) if *agg == Agg::Avg => {
                let each = slots.zip(k.iter().zip(*xs));
                each.for_each(|(o, (k, x))| *o = real(k, *x as f64 / f64::from((*k).max(1))));
            }
            Some(M::Whole(k, xs)) => {
                for (o, (k, x)) in slots.zip(k.iter().zip(*xs)) {
                    let small = *k == 0 || whole::is_small(*x);
                    *o = real(k, if small { *x as f64 } else { f64::NAN });
                }
            }
            Some(M::Real(k, xs)) if *agg == Agg::Avg => {
                let each = slots.zip(k.iter().zip(*xs));
                each.for_each(|(o, (k, x))| *o = real(k, x / f64::from((*k).max(1))));
            }
            Some(M::Real(k, xs)) => {
                slots
                    .zip(k.iter().zip(*xs))
                    .for_each(|(o, (k, x))| *o = real(k, *x));
            }
        }
        if !fine {
            return None;
        }
    }
    Some(())
}

/// The column of [`word`]s.
fn of_words(agg: Agg, of: Of, mut words: Vec<u64>) -> Column {
    let units = of == Of::Units && agg != Agg::Count;
    let none = if units {
        Added::NO_WHOLE as u64
    } else {
        Added::NO_REAL
    };
    let any = AtomicBool::new(false);
    let look = |_: usize, part: &mut [u64]| {
        if part.iter().fold(false, |any, w| any | (*w == none)) {
            any.store(true, Ordering::Relaxed);
        }
    };
    let blank = of != Of::Rows && (pool::parts(&mut words, 1, look).is_none() || any.into_inner());
    let mask = blank.then(|| Arc::new(pool::table(words.len(), |i| words.get(i) == Some(&none))));
    if blank {
        let zero = |part: &mut [u64]| part.iter_mut().filter(|w| **w == none).for_each(|w| *w = 0);
        if pool::parts(&mut words, 1, |_, part| zero(part)).is_none() {
            zero(&mut words);
        }
    }
    // (one word each: they stay where they are)
    Column::of(match units {
        true => Data::Units(Arc::new(words.into_iter().map(|w| w as i64).collect()), mask),
        false => Data::Nums(
            false,
            Arc::new(words.into_iter().map(f64::from_bits).collect()),
            mask,
        ),
    })
}

impl Run<'_, '_, '_> {
    /// The cells of the grouping `c`, of one level under `base`, that are among the first `take` by `keys` (a column of the
    /// grouping and whether it goes from the largest), with those that tie by the first key: the rows of the facts are read
    /// once. `None`: the first key is none of the values, a value is no sum, count or average of a column of the facts
    /// `behind`, or a scan has a place for each group.
    pub(super) fn first_groups(
        &mut self,
        c: &Cells,
        base: &FCtx,
        behind: Option<&[TabId]>,
        (keys, take): (&[(usize, bool)], usize),
    ) -> Out<Option<Rel>> {
        let (Some([t]), Some((first, desc))) = (behind, keys.first().copied()) else {
            return Ok(None);
        };
        let (t, n) = (*t, self.eng.rows(*t)?);
        let several = c.groups.len() > 1 && c.flags.is_empty() && !c.ignored.contains(&true);
        let together = base.filters.iter().any(|f| matches!(f.kind, FKind::Together(_)));
        if n < LEAST.get() || take == 0 || !several || together {
            return Ok(None);
        }
        let mut asked = Vec::with_capacity(c.values.len());
        for x in &c.values {
            match named(x) {
                X::Agg(agg @ (Agg::CountRows | Agg::Count | Agg::Sum | Agg::Avg), of)
                    if self.eng.col_table(*of)? == t =>
                {
                    asked.push((*agg, *of));
                }
                _ => return Ok(None),
            }
        }
        let Some(ordered) = first.checked_sub(c.groups.len()).filter(|i| *i < asked.len()) else {
            return Ok(None);
        };
        let Some(by) = self.read_by_groups((t, n), base, &c.groups)? else {
            return Ok(None);
        };
        let mut read = Vec::with_capacity(asked.len());
        for (agg, of) in &asked {
            let Some(numbers) = self.eng.numbers_brought(*agg, *of, n)? else {
                return Ok(None);
            };
            read.push(numbers);
        }
        // (what ties by the value is told apart by the next key: by many texts, only where many groups do tie)
        let mut then = None;
        if let Some((k, desc)) = keys.get(1).copied()
            && let Some(of) = c.groups.get(k)
        {
            let (d, lang) = (self.dict(*of)?, self.known.lang);
            let dear = d.of_texts() && d.len() > FEW_TEXTS.get();
            then = Some((k, dear, move || {
                let mut by = places(d.all(), d.len(), lang, BlankAt::First);
                if desc {
                    by.iter_mut().for_each(|p| *p = !*p);
                }
                by
            }));
        }
        let bytes = scan::firsts_bytes(n);
        let refused = self.eng.mem.refused;
        let what = move || format!("the groups {n} rows make");
        let Ok(_held) = self.eng.charge_bytes(&what, bytes) else {
            self.eng.mem.refused = refused;
            return Ok(None);
        };
        self.eng
            .trace_begin(Kind::Group, t, &[], &c.groups, &base.filters);
        let made = self.firsts_of(&asked, &read, (t, n), base, &by, (ordered, desc, take, then));
        let few = matches!(&made, Ok(Some((_, columns))) if !columns.is_empty());
        self.eng.trace_end(few, None);
        let Some((codes, columns)) = made? else {
            return Ok(None);
        };
        bicraft_env::timings::mark("query: first cells found");
        let width = c.groups.len();
        let count = codes.len().checked_div(width).unwrap_or(0);
        let mut cols = Vec::with_capacity(width.saturating_add(columns.len()));
        for (g, of) in c.groups.iter().enumerate() {
            let at = |i: usize| i.saturating_mul(width).saturating_add(g);
            let own = pool::table(count, |i| codes.get(at(i)).copied().unwrap_or(0));
            cols.push(Column::of(Data::Coded(self.dict(*of)?, Arc::new(own))));
        }
        cols.extend(columns);
        #[cfg(test)]
        MADE.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some(Rel {
            n: count,
            cols,
            model: None,
        }))
    }

    /// How the rows of `t`, `n` of them, give the codes of the columns `groups` under `base`, where these make so many groups that
    /// a scan has no place for each. `None`: they are few, or a row leads to several values of a column, or to one that is hidden.
    fn read_by_groups(
        &mut self,
        (t, n): (TabId, usize),
        base: &FCtx,
        groups: &[ColId],
    ) -> Out<Option<KeyedCodes>> {
        for g in groups {
            // (a role hides the blank member that rows without a match lead to)
            let home = self.eng.col_table(*g)?;
            // (the store lists the members of a dimension in the order of its rows, not of the facts')
            if home != t
                && (self.in_turn
                    || self.eng.hides_blank(home)
                    || self.eng.under_a_hidden_blank(base, t, *g)?)
            {
                return Ok(None);
            }
        }
        let Through { keys: by, fanned, .. } = self.eng.read_unmade(base, t, groups)?;
        if !fanned.is_empty() || by.len() != groups.len() || by.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        // (all of them told by one column of the rows: its values are fewer to number)
        let mut read = by.iter().map(|(_, l)| l.reads());
        let one = read.next();
        if read.all(|c| Some(c) == one) {
            return Ok(None);
        }
        let places = by
            .iter()
            .try_fold(1usize, |a, (_, l)| a.checked_mul(l.card.max(1)));
        if places.is_some_and(|g| g <= PLACES.get().min(n) || g.saturating_mul(ROWS_PER_GROUP.get()) < n) {
            return Ok(None);
        }
        Ok((!self.eng.aggregation_by(t, n, &by)).then_some(by))
    }

    /// The facts `behind` whose rows make every group of `groups` under `base` in one reading, the aggregations that the values `xs`
    /// are made of, and what gives the rows the codes of the groups. `None`: see [`Run::every_group`].
    fn told_at_once(
        &mut self,
        xs: &[X],
        groups: &[ColId],
        base: &FCtx,
        behind: Option<&[TabId]>,
    ) -> Out<Option<AtOnce>> {
        let Some([t]) = behind else { return Ok(None) };
        let (t, n) = (*t, self.eng.rows(*t)?);
        let together = base.filters.iter().any(|f| matches!(f.kind, FKind::Together(_)));
        if n < LEAST.get() || groups.len() < 2 || together {
            return Ok(None);
        }
        let mut asked = Vec::new();
        if xs.is_empty() || !xs.iter().all(|x| made_of_sums(x, &mut asked, 0)) || asked.is_empty() {
            return Ok(None);
        }
        for (_, of) in &asked {
            if self.eng.col_table(*of)? != t {
                return Ok(None);
            }
        }
        let Some(by) = self.read_by_groups((t, n), base, groups)? else {
            return Ok(None);
        };
        Ok(Some((t, asked, by)))
    }

    /// Whether [`Run::every_group`] makes the groups, and the memory holds them.
    pub(super) fn adds_up_at_once(
        &mut self,
        xs: &[X],
        groups: &[ColId],
        base: &FCtx,
        behind: Option<&[TabId]>,
    ) -> Out<bool> {
        let Some((t, asked, _)) = self.told_at_once(xs, groups, base, behind)? else {
            return Ok(false);
        };
        let n = self.eng.rows(t)?;
        let bytes = scan::every_bytes(n, asked.len(), asked.len(), groups.len());
        let refused = self.eng.mem.refused;
        let held = self
            .eng
            .charge_bytes(&move || format!("the groups {n} rows make"), bytes);
        if held.is_err() {
            self.eng.mem.refused = refused;
        }
        Ok(held.is_ok())
    }

    /// Every group of the columns `groups` that the rows of the facts `behind` make under `base`, in the order of their first rows:
    /// the codes of each, a column after the other, and the aggregations that the values `xs` are made of. All is read once, as
    /// the groups are told apart; those that `sieve` leaves out by their values are not, nor those that are surely not among the first
    /// ones `led`. `None`: the values read something else, or a scan has a place for each group.
    pub(super) fn every_group(
        &mut self,
        xs: &[X],
        groups: &[ColId],
        base: &FCtx,
        (behind, sieve, led): (Option<&[TabId]>, Option<Sieve>, Option<Led>),
    ) -> Out<Option<Told>> {
        let Some((t, asked, by)) = self.told_at_once(xs, groups, base, behind)? else {
            return Ok(None);
        };
        let n = self.eng.rows(t)?;
        let Some(Brought { read, from }) = self.eng.brought(&asked, n)? else {
            return Ok(None);
        };
        let p = self.eng.pred(base, t)?;
        let kept = self.eng.selected(n, p.as_ref())?;
        let bytes = scan::every_bytes(kept, read.len(), asked.len(), groups.len());
        let refused = self.eng.mem.refused;
        let what = move || format!("the groups {kept} rows make");
        let Ok(_held) = self.eng.charge_bytes(&what, bytes) else {
            self.eng.mem.refused = refused;
            return Ok(None);
        };
        let mut data = Vec::with_capacity(by.len());
        for (_, l) in &by {
            l.make();
            data.push(self.eng.col(l.reads())?);
        }
        let all = PredSet::all(n);
        let sel = p.as_ref().unwrap_or(&all).selection();
        let parts: Vec<scan::KeyPart<'_>> = by.iter().zip(&data).map(|((_, l), d)| l.part(d)).collect();
        let fills: Vec<_> = read.iter().map(|(_, numbers)| by_row(numbers)).collect();
        let numbers: Vec<_> = (read.iter().zip(&fills))
            .filter_map(|((how, numbers), fill)| Some((added(numbers, Some(fill))?, *how)))
            .collect();
        let brings: Vec<_> = numbers.iter().map(|(a, how)| (a, *how)).collect();
        if brings.len() != read.len() {
            return Ok(None);
        }
        self.eng.trace_begin(Kind::Group, t, &[], groups, &base.filters);
        self.eng.tick_scan(n)?;
        self.eng.trace_scanned(n);
        // (the aggregation that each value is)
        let own = |x: &X| match named(x) {
            X::Agg(agg, c) => asked.iter().position(|a| a == &(*agg, *c)),
            _ => None,
        };
        let lead = led
            .filter(|_| sieve.is_none())
            .and_then(|led| Leading::of(xs, led, &own));
        let own: Vec<usize> = xs.iter().map(|x| own(x).unwrap_or(usize::MAX)).collect();
        let is_amount = |i: usize| {
            let plain = from.get(i).zip(asked.get(i));
            plain.is_none_or(|((_, of), (agg, _))| *of == Of::Units && *agg != Agg::Count)
        };
        let made = scan::every(
            &sel,
            &parts,
            &brings,
            asked.len(),
            || (),
            |(), groups, out| {
                let start = out.len();
                if words(groups, &asked, &from, out).is_none() {
                    out.truncate(start);
                    return scan::Ahead::Not;
                }
                if sieve.is_none() && lead.is_none() {
                    return scan::Ahead::Said(None);
                }
                let (n, width) = (groups.rows.len(), asked.len());
                let words = |i: usize| out.get(start..).unwrap_or(&[]).iter().skip(i).step_by(width);
                // (an amount is judged as one)
                let number = |i: usize| -> Vec<f64> {
                    match is_amount(i) {
                        true => vec![f64::NAN; n],
                        false => words(i).map(|w| f64::from_bits(*w)).collect(),
                    }
                };
                let Some(sieve) = &sieve else {
                    let Some(lead) = &lead else {
                        return scan::Ahead::Said(None);
                    };
                    let plain: Vec<Vec<f64>> = (0..width).map(number).collect();
                    // (amounts have the order of their units)
                    let units = |i: usize| -> Vec<f64> {
                        let of = |w: &u64| match *w as i64 {
                            Added::NO_WHOLE => f64::NAN,
                            x => x as f64,
                        };
                        words(i).map(of).collect()
                    };
                    let units: Vec<Option<Vec<f64>>> =
                        (0..width).map(|i| is_amount(i).then(|| units(i))).collect();
                    let of: Vec<&[f64]> = plain.iter().map(Vec::as_slice).collect();
                    let alone: Vec<&[f64]> = (units.iter().zip(&of))
                        .map(|(units, plain)| units.as_ref().map_or(*plain, Vec::as_slice))
                        .collect();
                    return scan::Ahead::Said(Some(lead.keeps(&of, &alone, n)));
                };
                // (the values as their aggregations are)
                let column = |i: &usize| number(*i);
                let columns: Vec<Vec<f64>> = own.iter().map(column).collect();
                let of: Vec<&[f64]> = columns.iter().map(Vec::as_slice).collect();
                scan::Ahead::Said(Some(sieve.keeps(&of, n)))
            },
            |(), g, out| {
                for ((slot, (agg, _)), (i, of)) in out.iter_mut().zip(&asked).zip(&from) {
                    let sum = match i {
                        None => Sum::Rows(g.rows),
                        Some(i) => *g.sums.get(*i)?,
                    };
                    *slot = word(*agg, *of, &sum)?;
                }
                let number = |i: usize| {
                    let i = *own.get(i)?;
                    // (an amount is judged as one)
                    let amount = from.get(i)?.1 == Of::Units && asked.get(i)?.0 != Agg::Count;
                    let x = *out.get(i)?;
                    (!amount && x != Added::NO_REAL).then_some(f64::from_bits(x))
                };
                Some(sieve.as_ref().is_none_or(|s| !s.drops(&number)))
            },
        );
        self.eng.trace_returned(made.as_ref().map_or(0, |m| m.met));
        self.eng.trace_end(made.is_some(), None);
        let Some(made) = made else { return Ok(None) };
        #[cfg(test)]
        KEPT.with(|k| k.set((made.met, made.kept)));
        bicraft_env::timings::mark("query: every cell added up");
        let mut sums = Vec::with_capacity(asked.len());
        for (((agg, c), (_, of)), words) in asked.iter().zip(&from).zip(made.said) {
            sums.push((*agg, *c, of_words(*agg, *of, words)));
        }
        #[cfg(test)]
        MADE.with(|n| n.set(n.get().saturating_add(1)));
        Ok(Some(Told {
            n: made.kept,
            codes: made.codes.into_iter().map(Arc::new).collect(),
            sums,
        }))
    }

    /// [`Met`], counted among the rows, where each leads to one value of the column and every filter that reaches it reaches them: no list
    /// of the members that the rows of each cell lead to is made. `None`: rows without a match, or a table filtered another way.
    pub(super) fn met_by_rows(&mut self, c: &Calc, f: &Rc<Frame>) -> Out<Option<Column>> {
        let Some(met) = &c.met else {
            return Ok(None);
        };
        let base = &f.ctx.base;
        if !f.ctx.rowed.is_empty() || !f.ctx.links.is_empty() || self.led(base, met.home, met.col)?.is_none()
        {
            return Ok(None);
        }
        let to = self.eng.col_table(met.col)?;
        let (rows, of) = (self.eng.reach(base, met.home)?, self.eng.reach(base, to)?);
        let led: Vec<TabId> = self
            .eng
            .expanded_in(base, met.home)
            .iter()
            .map(|(t, _)| *t)
            .collect();
        // the tables on the way
        for t in led.iter().filter(|t| **t != met.home) {
            if !self.eng.expanded_in(base, *t).iter().any(|(t, _)| *t == to) {
                continue;
            }
            // (the blank that rows without a match lead to is a group of the rows, and no value of the column)
            if rows.get(*t) != Some(&true) || self.eng.hides_blank(*t) || self.eng.has_blank_row(*t)? {
                return Ok(None);
            }
        }
        let others = of.iter().enumerate().filter(|(t, by)| **by && *t != to);
        for (t, _) in others {
            if t == met.home || !led.contains(&t) {
                return Ok(None);
            }
        }
        #[cfg(test)]
        MET.with(|n| n.set(n.get().saturating_add(1)));
        self.scalar(&met.of, f).map(Some)
    }

    /// How many different values together several columns of a table, or of those it leads to, have in the rows that the filters every row of `f` has
    /// in common leave: `COUNTROWS(SUMMARIZE(T, T[a], T[b]))`. `None`: another table, or other filters.
    pub(super) fn counted_groups(&mut self, t: &T, f: &Rc<Frame>) -> Out<Option<Column>> {
        let T::Distinct(src) = t else {
            return Ok(None);
        };
        let T::Select(rows, own, false, xs) = src.as_ref() else {
            return Ok(None);
        };
        let T::Model(home, false) = rows.as_ref() else {
            return Ok(None);
        };
        let n = self.eng.rows(*home)?;
        if xs.len() < 2 || n < LEAST.get() || !f.ctx.alike() || !f.ctx.links.is_empty() {
            return Ok(None);
        }
        let columns = self.eng.value_cols(*home);
        let mut cols: Vec<ColId> = Vec::with_capacity(xs.len());
        for x in xs {
            let c = match x {
                X::Row(r, i) if r == own => columns.get(*i).copied(),
                // (a role hides the blank that rows without a match lead to)
                X::Related(r, c) if r == own => {
                    let home = self.eng.col_table(*c)?;
                    (!self.eng.hides_blank(home)).then_some(*c)
                }
                _ => None,
            };
            // (values spelled in two ways are one, which codes do not say)
            let Some(c) = c.filter(|c| !cols.contains(c)) else {
                return Ok(None);
            };
            if !self.eng.own_keys(c)? {
                return Ok(None);
            }
            cols.push(c);
        }
        let Through { keys, base, .. } = self.eng.read_unmade(&f.ctx.base, *home, &cols)?;
        if keys.len() != cols.len() || keys.iter().any(|(_, l)| l.numbers_rows()) {
            return Ok(None);
        }
        keys.iter().for_each(|(_, l)| l.make());
        let count = self.eng.combinations_alone(&keys, *home, &base)?;
        #[cfg(test)]
        MADE.with(|n| n.set(n.get().saturating_add(1)));
        Ok(count.map(|k| {
            Column::constant(match k {
                0 => V::Blank,
                k => V::Num(k as f64),
            })
        }))
    }

    /// The codes of the groups found, one per column each, and the values `asked` of them, read from `read`.
    fn firsts_of(
        &mut self,
        asked: &[(Agg, ColId)],
        read: &[(Of, Numbers)],
        (t, n): (TabId, usize),
        base: &FCtx,
        by: &[(ColId, Arc<Lut>)],
        (ordered, desc, take, then): (usize, bool, usize, Option<(usize, bool, impl Fn() -> Vec<u64>)>),
    ) -> Out<Option<(Vec<u32>, Vec<Column>)>> {
        let p = self.eng.pred(base, t)?;
        let mut data = Vec::with_capacity(by.len());
        for (_, l) in by {
            l.make();
            data.push(self.eng.col(l.reads())?);
        }
        let all = PredSet::all(n);
        let sel = p.as_ref().unwrap_or(&all).selection();
        let parts: Vec<scan::KeyPart<'_>> = by.iter().zip(&data).map(|((_, l), d)| l.part(d)).collect();
        let (Some((agg, _)), Some((of, numbers))) = (asked.get(ordered), read.get(ordered)) else {
            return Ok(None);
        };
        // (a group without the value asked first is none where it is the only one, and has its place where another may show it)
        let alone = asked.len() == 1;
        let odd = AtomicBool::new(false);
        let told = |sum: &Sum| {
            let v = value(*agg, *of, sum).ok()?;
            if v.is_blank() {
                return (!alone).then_some(if desc { u64::MAX } else { 0 });
            }
            let Some(place) = place(&v) else {
                odd.store(true, Ordering::Relaxed);
                return None;
            };
            Some(if desc { !place } else { place })
        };
        self.eng.tick_scan(n)?;
        self.eng.trace_scanned(n);
        let fills: Vec<_> = read.iter().map(|(_, numbers)| by_row(numbers)).collect();
        let added = |i: usize, numbers| added(numbers, fills.get(i));
        let brings = added(ordered, numbers);
        let ask = scan::Asked {
            brings: brings.as_ref(),
            take,
            then: then.as_ref().map(|(column, dear, places)| scan::Then {
                column: *column,
                places,
                dear: *dear,
            }),
            among: &[],
        };
        let Some(made) = scan::firsts(&sel, &parts, &ask, told) else {
            return Ok(None);
        };
        self.eng.trace_returned(made.groups);
        if odd.into_inner() {
            return Ok(None);
        }
        let count = made.sums.len();
        let mut columns = Vec::with_capacity(asked.len());
        for (i, ((agg, _), (of, numbers))) in asked.iter().zip(read).enumerate() {
            let other;
            let sums = if i == ordered {
                &made.sums
            } else {
                let brings = added(i, numbers);
                let ask = scan::Asked {
                    brings: brings.as_ref(),
                    take: usize::MAX,
                    then: None,
                    among: &made.codes,
                };
                self.eng.tick_scan(n)?;
                self.eng.trace_scanned(n);
                // (the same rows make the same groups, in the same order)
                let Some(again) =
                    scan::firsts(&sel, &parts, &ask, |_| Some(0)).filter(|o| o.codes == made.codes)
                else {
                    return Ok(None);
                };
                other = again.sums;
                &other
            };
            let column = built(count, |i| {
                sums.get(i).map_or(Ok(V::Blank), |s| value(*agg, *of, s))
            });
            // (whose error it is, and which cells without a value are none, is told by who makes them all)
            let blank = !alone && (0..count).any(|i| column.get(i).is_blank());
            if column.fails() || blank {
                return Ok(None);
            }
            columns.push(column);
        }
        Ok(Some((made.codes, columns)))
    }
}

#[cfg(test)]
#[path = "preview_eval_batch_firsts_tests.rs"]
mod tests;
