//! The first rows an export writes of a visual that has many times as many cells ([`super`], G1114): the cells are
//! evaluated in the visual's order until those rows are made, and the others only counted.
//!
//! Role: evaluate measure row (fast-path)
//!
//! The columns of several tables are crossed, and a measure that always has a value (a target, the names of
//! `ALL(Product[Name])`) shows a row for each crossing: 4,000 sales by 1,096 days are 4.4 million rows, of which a CSV
//! file holds 30,000. Every one was made and sorted: 7 GB, and 13 GB with a text in each.
//!
//! - The rows are those of [`super::planned_rows`], and so is their number: [`Counting`] evaluates of the other cells
//!   what tells whether they show a value. The measure that was the least often blank so far is asked alone, and the
//!   others only for the cells where it is blank. Past the work that takes, the rows are said to be more than those
//!   written, as they are past the cells a visual may have ([`super::first`]).
//! - Where few of the first cells show a value, the others are asked which do before any row is made.
//! - Where the order begins with a value, that value alone is computed for every cell first.
//! - Whether a measure gives texts alone is told by every row (`2024-01-31` is written as a date where another row has a
//!   number): the others are asked where a text written could be read so ([`mixed`]).
//! - An error is told when a cell that was evaluated has one: a row left out may hide one.

use std::time::Duration;

use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::CellValue;

use super::super::columns::Ordered;
use super::super::{Out, Ranked, SortKey, Total, compare_keys, order_spec, rank_classes, sort_key};
use super::first::{deadline, first_batch};
use super::{
    ColId, Combos, Counted, Engine, FCtx, Fail, Field, Named, Planned, TabId, batch, doubted, row_of,
    visual_time, visual_work,
};

/// Cells evaluated at a time, where they are more.
const AT_A_TIME: usize = crate::preview::limit(1 << 19, 50);

/// The first rows of a visual.
#[derive(Default)]
pub(super) struct First {
    pub(super) rows: Vec<Vec<Out>>,
    pub(super) total: Total,
    /// The fields whose values are texts on these rows, and not on all the others.
    pub(super) mixed: Vec<usize>,
}

/// The part of the work a visual may take that goes to counting the rows left out.
const COUNTING: u64 = 8;

#[cfg(test)]
thread_local! {
    static EVERY_ROW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Makes every row of an export before its first ones are taken, and leads none by the days it shifts to, on this
/// thread (tests).
#[cfg(test)]
pub(super) fn set_every_row(on: bool) {
    EVERY_ROW.with(|e| e.set(on));
}

#[cfg(test)]
pub(super) fn every_row() -> bool {
    EVERY_ROW.with(std::cell::Cell::get)
}

#[cfg(not(test))]
pub(super) const fn every_row() -> bool {
    false
}

/// The place of a cell in the order: the ranks of its columns before the value the order reads, that value, the ranks
/// of the columns after it, and the cell's number, which orders those that tie.
#[derive(Clone)]
struct Place {
    before: u128,
    value: Option<SortKey>,
    after: u128,
    cell: usize,
}

/// How the cells of a visual are ordered.
struct Order {
    before: Vec<(usize, Ranked)>,
    /// The field whose values the order reads, and whether they descend.
    value: Option<(usize, bool)>,
    after: Vec<(usize, Ranked)>,
    lang: TextOrder,
    /// The values of that field, [`AT_A_TIME`] cells each.
    values: Vec<Planned>,
}

impl Order {
    /// `None`: two values order the rows, or the ranks of the columns do not fit a key.
    fn of(eng: &mut Engine<'_, '_>, fields: &[Field], groups: &[ColId], order: Ordered<'_>) -> Option<Order> {
        let (v, is_group, names) = order;
        let mut made = Order {
            before: Vec::new(),
            value: None,
            after: Vec::new(),
            lang: eng.ctx.text_order(),
            values: Vec::new(),
        };
        let mut spans = [1u128; 2];
        for (i, desc) in order_spec(v, is_group) {
            let Field::Group(g) = fields.get(i)? else {
                if made.value.replace((i, desc)).is_some() {
                    return None;
                }
                continue;
            };
            let (t, c) = names.get(i)?.clone()?;
            let data = eng.col(*groups.get(*g)?).ok()?;
            let (ranked, _) = rank_classes(eng.ctx, &[(t, c, data, desc)])?;
            let ranked = ranked.into_iter().next()?;
            let after = made.value.is_some();
            let span = spans.get_mut(usize::from(after))?;
            *span = span.checked_mul(ranked.0.0.len().max(1) as u128)?;
            let side = if after { &mut made.after } else { &mut made.before };
            side.push((*g, ranked));
        }
        Some(made)
    }

    fn key(of: &[(usize, Ranked)], codes: &[u32]) -> u128 {
        of.iter().fold(0, |key: u128, (g, (ranks, _))| {
            let rank = &ranks.0;
            let own = codes.get(*g).and_then(|c| rank.get(*c as usize)).copied();
            let span = rank.len().max(1) as u128;
            key.saturating_mul(span)
                .saturating_add(u128::from(own.unwrap_or(0)))
        })
    }

    fn place(&self, cell: usize, codes: &[u32]) -> Result<Place, Fail> {
        let value = match self.value {
            Some((f, _)) => match self.values.get(cell / AT_A_TIME) {
                Some(part) => Some(sort_key(self.lang, &part.at(f, cell % AT_A_TIME)?.out())),
                None => return super::internal(),
            },
            None => None,
        };
        Ok(Place {
            before: Order::key(&self.before, codes),
            value,
            after: Order::key(&self.after, codes),
            cell,
        })
    }

    fn compare(&self, a: &Place, b: &Place) -> std::cmp::Ordering {
        let values = || match (&a.value, &b.value, self.value) {
            (Some(x), Some(y), Some((_, true))) => compare_keys(y, x),
            (Some(x), Some(y), _) => compare_keys(x, y),
            _ => std::cmp::Ordering::Equal,
        };
        a.before
            .cmp(&b.before)
            .then_with(values)
            .then_with(|| a.after.cmp(&b.after))
            .then_with(|| a.cell.cmp(&b.cell))
    }

    /// The `m` first cells after `after`, in order; `among`: of these alone.
    fn first(
        &self,
        cells: &Combos,
        among: Option<&[bool]>,
        after: Option<&Place>,
        m: usize,
    ) -> Result<Vec<Place>, Fail> {
        let last = m.saturating_sub(1);
        let mut found: Vec<Place> = Vec::new();
        // no place past the greatest of `m` found is one of the first
        let mut most: Option<Place> = None;
        for (i, codes) in cells.iter().enumerate() {
            if among.is_some_and(|a| a.get(i) != Some(&true)) {
                continue;
            }
            let place = self.place(i, codes)?;
            if after.is_some_and(|a| self.compare(&place, a).is_le())
                || most
                    .as_ref()
                    .is_some_and(|most| self.compare(&place, most).is_gt())
            {
                continue;
            }
            found.push(place);
            if found.len() >= m.saturating_mul(2).max(1024) {
                let (_, greatest, _) = found.select_nth_unstable_by(last, |a, b| self.compare(a, b));
                most = Some(greatest.clone());
                found.truncate(m);
            }
        }
        found.sort_unstable_by(|a, b| self.compare(a, b));
        found.truncate(m);
        Ok(found)
    }
}

/// A visual's cells: the fields it shows, the filters around them, and its grouping columns.
#[derive(Clone, Copy)]
struct Of<'f> {
    fields: &'f [Field],
    base: &'f FCtx,
    groups: &'f [ColId],
}

impl<'f> Of<'f> {
    /// The fields that have values.
    fn values(&self) -> Vec<usize> {
        let value = |f: &usize| self.fields.get(*f).and_then(Field::item).is_some();
        (0..self.fields.len()).filter(value).collect()
    }

    fn planned(&self, eng: &mut Engine<'_, '_>, cells: &Combos) -> Result<Planned, Fail> {
        Planned::of(
            eng,
            self.fields,
            &|_| true,
            (self.base, self.groups, cells),
            false,
        )
        .unwrap_or_else(super::internal)
    }

    /// The fields `wanted` alone in `cells`, the others left out ([`Planned::at`] has nothing for them).
    fn some(&self, eng: &mut Engine<'_, '_>, wanted: &[usize], cells: &Combos) -> Result<Planned, Fail> {
        let wanted = |f: usize| wanted.contains(&f);
        Planned::of(eng, self.fields, &wanted, (self.base, self.groups, cells), false)
            .unwrap_or_else(super::internal)
    }
}

/// The first rows of a visual whose `fields` have the cells `candidates`, and how many there are, when an export writes
/// fewer of them ([`super::super::PreviewLimits::top_rows`]). `None`: they are made as any visual's are.
///
/// A blank member taken to be there that may not be, and shows a value, is left in [`Engine::blank_untold`], as
/// [`super::planned_rows`] does.
pub(super) fn first_of(
    eng: &mut Engine<'_, '_>,
    fields: &[Field],
    (base, groups, candidates): (&FCtx, &[ColId], &Combos),
    (order, named): (Ordered<'_>, Named<'_>),
) -> Result<Option<First>, Fail> {
    let n = eng.ctx.limits.rows_per_visual;
    let few = n == 0 || groups.is_empty() || candidates.len() <= n;
    if !eng.ctx.limits.top_rows || every_row() || few || !batch::on() || eng.store.is_none() {
        return Ok(None);
    }
    let of = Of { fields, base, groups };
    let Some(mut order) = Order::of(eng, fields, groups, order) else {
        return Ok(None);
    };
    let untold = std::mem::take(&mut eng.blank_untold);
    // (they have the time of an export, as past the cells a visual may have)
    let until = deadline(eng.ctx.limits.budget);
    let before = (eng.max_work, eng.max_time);
    (eng.max_work, eng.max_time) = (u64::MAX, until.saturating_add(visual_time()));
    let made = rows_of(eng, of, candidates, (&mut order, named), (&untold, until));
    let made = made.map(|made| {
        made.map(|(rows, total)| First {
            mixed: mixed(eng, of, candidates, &rows),
            rows,
            total,
        })
    });
    (eng.max_work, eng.max_time) = before;
    match made {
        Ok(Some(made)) => Ok(Some(made)),
        // (asked again without the blank member; so is what failed, as `planned_rows` does)
        Ok(None) | Err(_) if !untold.is_empty() => {
            eng.blank_untold = untold;
            Ok(Some(First::default()))
        }
        Ok(None) => Ok(None),
        Err(e) => Err(e),
    }
}

/// [`first_of`]; `None`: a blank member of `untold` shows a value, and is not there.
fn rows_of(
    eng: &mut Engine<'_, '_>,
    of: Of<'_>,
    candidates: &Combos,
    (order, named): (&mut Order, Named<'_>),
    (untold, until): (&[TabId], Duration),
) -> Result<Option<Counted>, Fail> {
    let n = eng.ctx.limits.rows_per_visual;
    if let Some((f, _)) = order.value {
        for from in (0..candidates.len()).step_by(AT_A_TIME) {
            let part = of.some(eng, &[f], &candidates.part(from, AT_A_TIME))?;
            part.told(of.fields, named)?;
            order.values.push(part);
        }
    }
    let mut made = Rows {
        of,
        named,
        rows: Vec::new(),
        blank: vec![0; of.fields.len()],
    };
    // the first ones: nearly all of them, where some measure always has a value
    let m = first_batch(n);
    let first = order.first(candidates, None, None, m)?;
    let mut asked = vec![false; candidates.len()];
    for place in &first {
        if let Some(asked) = asked.get_mut(place.cell) {
            *asked = true;
        }
    }
    if !made.take(eng, candidates, &first, untold)? {
        return Ok(None);
    }
    let whole = made.rows.len();
    if first.len() < m || whole > n {
        // the others: how many of them show a value
        let mut count = whole;
        made.rows.truncate(n);
        (eng.max_work, eng.max_time) = (
            eng.work.saturating_add(visual_work() / COUNTING),
            eng.start.elapsed().saturating_add(visual_time()),
        );
        let mut counting = Counting::of(of, named, untold, &made.blank, true);
        // (a few first: what takes too much work is told soon)
        let (mut from, mut most) = (0usize, (AT_A_TIME / 8).max(1));
        while from < candidates.len() {
            let cells = left_of(candidates, &asked, from, most);
            match counting.shown(eng, &cells) {
                Ok(Some(there)) => count = count.saturating_add(there.iter().filter(|t| **t).count()),
                Ok(None) => return Ok(None),
                Err(Fail::Unsupported(r)) if r != crate::CANCELLED && untold.is_empty() => {
                    return Ok(Some((made.rows, Total::Over(n))));
                }
                Err(e) => return Err(e),
            }
            from = from.saturating_add(most);
            most = AT_A_TIME;
        }
        return Ok(Some((made.rows, Total::Counted(count))));
    }
    // few of them show a value: which of the others do, then the first of those
    let mut there = vec![false; candidates.len()];
    let mut count = whole;
    let mut counting = Counting::of(of, named, untold, &made.blank, false);
    for from in (0..candidates.len()).step_by(AT_A_TIME) {
        let cells = left_of(candidates, &asked, from, AT_A_TIME);
        let shown = match counting.shown(eng, &cells) {
            Err(Fail::Unsupported(_)) if !made.rows.is_empty() && eng.start.elapsed() >= until => {
                return Ok(Some((made.rows, Total::Stopped(until))));
            }
            shown => shown?,
        };
        let Some(shown) = shown else {
            return Ok(None);
        };
        count = count.saturating_add(shown.iter().filter(|t| **t).count());
        let places = (from..candidates.len()).filter(|i| asked.get(*i) == Some(&false));
        for (i, shown) in places.zip(shown) {
            if let Some(there) = there.get_mut(i) {
                *there = shown;
            }
        }
    }
    let next = order.first(candidates, Some(&there), None, n.saturating_sub(whole))?;
    if !next.is_empty() && !made.take(eng, candidates, &next, untold)? {
        return Ok(None);
    }
    Ok(Some((made.rows, Total::Counted(count))))
}

/// The fields whose values are texts on every row of `rows`, one of which reads as a date or a number, and that are something
/// else in another of the cells `candidates`; none past the work a visual may take.
fn mixed(eng: &mut Engine<'_, '_>, of: Of<'_>, candidates: &Combos, rows: &[Vec<Out>]) -> Vec<usize> {
    let doubtful = |f: &usize| {
        let mut read = false;
        for v in rows.iter().filter_map(|r| r.get(*f)) {
            match v {
                Out::Blank | Out::Cell(CellValue::Null) => {}
                Out::Cell(CellValue::Text(t)) => {
                    read |= t.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.'));
                }
                _ => return false,
            }
        }
        read
    };
    let mut left: Vec<usize> = of.values().into_iter().filter(doubtful).collect();
    let mut found = Vec::new();
    for from in (0..candidates.len()).step_by(AT_A_TIME) {
        if left.is_empty() {
            break;
        }
        let Ok(made) = of.some(eng, &left, &candidates.part(from, AT_A_TIME)) else {
            break;
        };
        left.retain(|f| {
            let others = made.has_others(*f);
            if others {
                found.push(*f);
            }
            !others
        });
    }
    found
}

/// The cells of the `from`-th to `most` further that were not `asked` for.
fn left_of(candidates: &Combos, asked: &[bool], from: usize, most: usize) -> Combos {
    let to = from.saturating_add(most).min(candidates.len());
    let mut cells = Combos::with_capacity(candidates.width, to.saturating_sub(from));
    for i in (from..to).filter(|i| asked.get(*i) == Some(&false)) {
        cells.push(candidates.get(i).unwrap_or(&[]));
    }
    cells
}

/// The rows made.
struct Rows<'f> {
    of: Of<'f>,
    named: Named<'f>,
    rows: Vec<Vec<Out>>,
    /// In how many of the cells asked for each field is blank.
    blank: Vec<usize>,
}

impl Rows<'_> {
    /// Adds the rows of the cells `places` of `candidates`; `false`: a blank member of `untold` shows a value, and is not
    /// there.
    fn take(
        &mut self,
        eng: &mut Engine<'_, '_>,
        candidates: &Combos,
        places: &[Place],
        untold: &[TabId],
    ) -> Result<bool, Fail> {
        eng.tick(0)?;
        let of = self.of;
        let mut cells = Combos::with_capacity(of.groups.len(), places.len());
        for place in places {
            cells.push(candidates.get(place.cell).unwrap_or(&[]));
        }
        let made = of.planned(eng, &cells)?;
        made.told(of.fields, self.named)?;
        let named = self.named;
        let mut shows = Vec::with_capacity(cells.len());
        for (i, codes) in cells.iter().enumerate() {
            let row = row_of(eng, of.fields, of.fields.len(), of.groups, codes, |_, f, _| {
                made.at(f, i).map_err(|e| named(f, e))
            })?;
            for (f, blank) in self.blank.iter_mut().enumerate() {
                let own = row.as_ref().and_then(|r| r.get(f));
                *blank = blank.saturating_add(usize::from(own.is_none_or(|o| *o == Out::Blank)));
            }
            shows.push(row.is_some());
            self.rows.extend(row);
        }
        Ok(!doubted(
            eng,
            &|i| shows.get(i) == Some(&true),
            untold,
            of.groups,
            &cells,
        )?)
    }
}

/// Tells which cells show a value.
struct Counting<'f> {
    of: Of<'f>,
    untold: &'f [TabId],
    named: Named<'f>,
    /// The fields asked in every cell, and those asked where they are blank.
    first: Vec<usize>,
    others: Vec<usize>,
}

impl<'f> Counting<'f> {
    /// `blank`: how often each field was; `dense`: the one that seldom was tells most cells.
    fn of(of: Of<'f>, named: Named<'f>, untold: &'f [TabId], blank: &[usize], dense: bool) -> Counting<'f> {
        let mut first = of.values();
        first.sort_by_key(|f| blank.get(*f).copied());
        let others = match dense {
            true => first.split_off(1.min(first.len())),
            false => Vec::new(),
        };
        Counting {
            of,
            untold,
            named,
            first,
            others,
        }
    }

    /// Whether each of `cells` shows a value; `None`: a blank member of `untold` does, and is not there.
    fn shown(&mut self, eng: &mut Engine<'_, '_>, cells: &Combos) -> Result<Option<Vec<bool>>, Fail> {
        if cells.len() == 0 {
            return Ok(Some(Vec::new()));
        }
        let mut there = self.there(eng, &self.first, cells)?;
        if !self.others.is_empty() && there.contains(&false) {
            let mut left = Combos::new(cells.width);
            let blank = there.iter().zip(cells.iter()).filter(|(there, _)| !**there);
            blank.for_each(|(_, codes)| left.push(codes));
            let others = self.there(eng, &self.others, &left)?;
            for (there, other) in there.iter_mut().filter(|t| !**t).zip(others) {
                *there = other;
            }
        }
        let shows = |i: usize| there.get(i) == Some(&true);
        let doubts = doubted(eng, &shows, self.untold, self.of.groups, cells)?;
        Ok((!doubts).then_some(there))
    }

    /// Whether one of `fields` has a value in each of `cells`.
    fn there(&self, eng: &mut Engine<'_, '_>, fields: &[usize], cells: &Combos) -> Result<Vec<bool>, Fail> {
        eng.tick(0)?;
        let made = self.of.some(eng, fields, cells)?;
        made.told(self.of.fields, self.named)?;
        Ok(made.shown().unwrap_or_else(|| vec![true; cells.len()]))
    }
}
