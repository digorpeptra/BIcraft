//! A table's or a one-field slicer's whole result kept as columns for its windows (`visual.rows`,
//! G247): each grouping column's codes, each value as a number, and the order of the rows. A
//! window writes its own rows only; the million others are never written as values, nor sorted by
//! their texts, nor packed. The rows, their order and their count are those of the result written
//! row by row ([`super::finish_data`]), which answers whatever this does not cover: values that
//! are not numbers, an order by two values, anything that reads every row after the evaluation.
//! Role: store column row

use std::sync::Arc;

use bicraft_report::Visual;
use bicraft_vertipaq::CellValue;
use serde_json::Value;

use super::store::ColData;
use super::{
    Ctx, Eval, Fail, Field, GROUP_BLOCK, Kind, LeafRows, MAX_FALLBACK_GROUPS, Out, Ranked, cell_json,
    each_once, eval, num_json, order_spec, rank_classes, rank_keys, sort, unsupported, whole,
};

/// Whether the evaluation running keeps its rows as columns.
#[derive(Debug, Default)]
pub(super) enum AsColumns {
    #[default]
    No,
    /// When it can.
    Wanted,
    /// It did: the grid it gave has no rows.
    Made(ColumnRows),
}

/// Rows kept as columns, in order.
#[derive(Debug)]
pub(crate) struct ColumnRows {
    /// The cells of each field.
    fields: Vec<Cells>,
    /// The codes of each row met, `width` a row.
    codes: Vec<u32>,
    width: usize,
    /// The rows given, in the visual's order, by their place in `codes`.
    order: Vec<u32>,
    /// How a grouping column's value is written.
    write: fn(&CellValue) -> Value,
}

/// The cells of one field.
#[derive(Debug)]
pub(super) enum Cells {
    /// The codes at this place of each row's, and their column.
    Group(usize, Arc<ColData>),
    Numbers(Numbers),
}

/// A value per row, blank or a number.
#[derive(Debug, Default)]
pub(super) struct Numbers {
    numbers: Vec<f64>,
    blank: Vec<bool>,
    /// The whole numbers a double may not hold, by row.
    wholes: Vec<(usize, i64)>,
}

impl Numbers {
    pub(super) fn with_capacity(n: usize) -> Numbers {
        Numbers {
            numbers: Vec::with_capacity(n),
            blank: Vec::with_capacity(n),
            wholes: Vec::new(),
        }
    }

    pub(super) fn push(&mut self, x: Option<f64>) {
        self.numbers.push(x.unwrap_or(0.0));
        self.blank.push(x.is_none());
    }

    pub(super) fn push_whole(&mut self, n: i64) {
        self.wholes.push((self.numbers.len(), n));
        self.push(Some(n as f64));
    }

    /// The whole number of `row`, when a double may not hold it.
    fn whole(&self, row: usize) -> Option<i64> {
        let i = self.wholes.binary_search_by_key(&row, |(r, _)| *r).ok()?;
        self.wholes.get(i).map(|(_, n)| *n)
    }

    /// The values of a place ([`Numbers::place`]).
    fn span(&self) -> u128 {
        if self.wholes.is_empty() {
            NUMBERS
        } else {
            NUMBERS * NEAR
        }
    }

    /// The place of `row`'s value among blanks and numbers, whole numbers that share a double each
    /// at its own; `None` for a NaN.
    fn place(&self, row: usize) -> Option<u128> {
        let x = self.get(row);
        let p = place(x)?;
        if self.wholes.is_empty() {
            return Some(p);
        }
        let from = match (self.whole(row), x) {
            (Some(n), Some(x)) => i128::from(n).checked_sub(x as i128)?,
            _ => 0,
        };
        let from = u128::try_from(from.checked_add(NEAR.checked_div(2)?.try_into().ok()?)?).ok()?;
        p.checked_mul(NEAR)?.checked_add(from)
    }

    fn get(&self, row: usize) -> Option<f64> {
        let blank = self.blank.get(row).copied().unwrap_or(true);
        self.numbers.get(row).copied().filter(|_| !blank)
    }
}

/// Values of a number's place in an order: a blank, then the numbers.
const NUMBERS: u128 = 1 << 65;

/// Whole numbers of 64 bits that may share a double: no more than 1,025, 512 on each side.
const NEAR: u128 = 1 << 11;

/// The place of `x` among blanks and numbers, as [`super::compare`] orders them; `None` for a NaN,
/// which has none.
fn place(x: Option<f64>) -> Option<u128> {
    let Some(x) = x else {
        return Some(0);
    };
    if x.is_nan() {
        return None;
    }
    // (-0.0 is 0.0; the bits of numbers sort as they do, those of negative ones backwards)
    let bits = (x + 0.0).to_bits();
    let bits = if bits >> 63 == 1 { !bits } else { bits | 1 << 63 };
    Some(1 << 64 | u128::from(bits))
}

/// A sort column of [`ColumnRows::sorted`].
pub(super) enum SortBy {
    /// A grouping column's ranks, most significant first, at this place of each row's codes.
    Ranks(usize, Ranked),
    /// The numbers of this field, descending or not.
    Numbers(usize, bool),
}

/// What orders a visual's rows, as [`super::Sorter::new`] takes it: the visual, whether each of its
/// fields groups, and by which column.
pub(super) type Ordered<'v> = (&'v Visual, &'v [bool], &'v [Option<(String, String)>]);

/// How the rows of a visual sort ([`super::order_spec`]), its fields' cells being `cells`; `None`
/// when no key says it.
pub(super) fn sort_by(
    ctx: &mut Ctx<'_>,
    (v, is_group, names): Ordered<'_>,
    cells: &[Cells],
) -> Option<Vec<SortBy>> {
    let mut by = Vec::new();
    for (i, desc) in order_spec(v, is_group) {
        by.push(match cells.get(i)? {
            Cells::Numbers(_) => SortBy::Numbers(i, desc),
            Cells::Group(at, data) => {
                let (t, c) = names.get(i)?.clone()?;
                let (ranked, _) = rank_classes(ctx, &[(t, c, Arc::clone(data), desc)])?;
                SortBy::Ranks(*at, ranked.into_iter().next()?)
            }
        });
    }
    Some(by)
}

impl ColumnRows {
    /// The rows of `codes` (`width` a row) that show a value (some field of numbers is not blank),
    /// in the order of `by`, ties in the order given: the first `cap` of them, and how many there
    /// are. `None` when the order is not one this makes.
    pub(super) fn sorted(
        fields: Vec<Cells>,
        codes: Vec<u32>,
        width: usize,
        by: &[SortBy],
        cap: usize,
        write: fn(&CellValue) -> Value,
    ) -> Option<(ColumnRows, usize)> {
        let numbers = |f: usize| match fields.get(f) {
            Some(Cells::Numbers(n)) => Some(n),
            _ => None,
        };
        let spans = by.iter().map(|b| match b {
            SortBy::Ranks(_, (ranks, _)) => ranks.0.len().max(1) as u128,
            SortBy::Numbers(f, _) => numbers(*f).map_or(NUMBERS, Numbers::span),
        });
        spans.clone().try_fold(1u128, |a, b| a.checked_mul(b))?;
        let spans: Vec<u128> = spans.collect();
        let rows = u32::try_from(codes.len().checked_div(width)?).ok()?;
        let shows = |r: &u32| {
            fields.iter().any(|f| match f {
                Cells::Numbers(n) => n.blank.get(*r as usize) == Some(&false),
                Cells::Group(..) => false,
            })
        };
        let shown: Vec<u32> = (0..rows).filter(shows).collect();
        let key = |i: usize| -> Option<u128> {
            let r = *shown.get(i)? as usize;
            let mut key = 0u128;
            for (b, span) in by.iter().zip(&spans) {
                let at = match b {
                    SortBy::Ranks(at, (ranks, _)) => {
                        let code = *codes.get(r.checked_mul(width)?.checked_add(*at)?)?;
                        u128::from(*ranks.0.get(code as usize)?)
                    }
                    SortBy::Numbers(f, desc) => {
                        let p = numbers(*f)?.place(r)?;
                        if *desc {
                            span.checked_sub(1)?.checked_sub(p)?
                        } else {
                            p
                        }
                    }
                };
                key = key.checked_mul(*span)?.checked_add(at)?;
            }
            Some(key)
        };
        let order = sort::sorted(shown.len(), key, u128::cmp)?;
        let order = order
            .into_iter()
            .take(cap)
            .map(|i| shown.get(i as usize).copied())
            .collect::<Option<Vec<u32>>>()?;
        let made = ColumnRows {
            fields,
            codes,
            width,
            order,
            write,
        };
        Some((made, shown.len()))
    }

    /// Rows held.
    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }

    /// The bytes held in memory, without the values of the columns, which are the model's.
    pub(crate) fn size(&self) -> usize {
        let numbers = self.fields.iter().map(|f| match f {
            Cells::Numbers(n) => size_of_val(n.numbers.as_slice())
                .saturating_add(n.blank.len())
                .saturating_add(size_of_val(n.wholes.as_slice())),
            Cells::Group(..) => 0,
        });
        numbers.fold(
            size_of_val(self.codes.as_slice()).saturating_add(size_of_val(self.order.as_slice())),
            usize::saturating_add,
        )
    }

    fn cell(&self, row: usize, f: &Cells) -> Value {
        match f {
            Cells::Group(at, data) => row
                .checked_mul(self.width)
                .and_then(|r| self.codes.get(r.checked_add(*at)?))
                .and_then(|code| data.values.get(*code as usize))
                .map_or(Value::Null, self.write),
            Cells::Numbers(n) => match n.get(row) {
                None => Value::Null,
                Some(x) if whole::is_past(x) => n.whole(row).map_or_else(|| num_json(x), Value::from),
                Some(x) => num_json(x),
            },
        }
    }

    /// The first cell of row `i`.
    pub(crate) fn first(&self, i: usize) -> Option<Value> {
        Some(self.cell(*self.order.get(i)? as usize, self.fields.first()?))
    }

    /// The rows `at`, in that order (null for a row not held).
    pub(crate) fn pick(&self, at: &[usize]) -> Value {
        let row = |i: &usize| match self.order.get(*i) {
            Some(r) => Value::Array(self.fields.iter().map(|f| self.cell(*r as usize, f)).collect()),
            None => Value::Null,
        };
        Value::Array(at.iter().map(row).collect())
    }
}

impl Eval<'_, '_> {
    /// The distinct combinations of the grouping columns among `table`'s visible rows, as
    /// [`Eval::top_rows`] gives them, all kept as columns: the first `cap` in the visual's order
    /// (`spec`: grouping column, descending) and how many there are; `fields`: the grouping column
    /// of each field. `None` where that has none, past [`MAX_FALLBACK_GROUPS`] combinations or the
    /// memory a limit admits.
    pub(super) fn all_rows(
        &mut self,
        table: &str,
        spec: &[(usize, bool)],
        fields: &[usize],
        cap: usize,
    ) -> Result<Option<(ColumnRows, usize)>, Fail> {
        let order = each_once(spec);
        if order.len() != self.groups.len() {
            return Ok(None);
        }
        let Some(ranked) = self.ranked(&order) else {
            return Ok(None);
        };
        let rows = self.ctx.rows(table)?;
        let mut reaches = Vec::with_capacity(order.len());
        for (g, _) in &order {
            reaches.push(self.reach(table, *g, rows)?);
        }
        let mask = self.masks.get(&table.to_lowercase()).cloned().flatten();
        // the keys met, sorted and each once whenever twice as many as may be are held
        let most = MAX_FALLBACK_GROUPS.saturating_mul(2);
        let mut charge = self.ctx.st.memory.pool().empty(bicraft_mem::Class::Query);
        if charge
            .try_grow(rows.min(most).saturating_mul(size_of::<u128>()))
            .is_err()
        {
            return Ok(None);
        }
        let mut keys: Vec<u128> = Vec::with_capacity(rows.min(most));
        let mut block_keys = vec![0u128; GROUP_BLOCK.min(rows)];
        let mut codes = vec![0u32; GROUP_BLOCK.min(rows)];
        let mut buf = Vec::new();
        let mut start = 0usize;
        while start < rows {
            let len = GROUP_BLOCK.min(rows - start);
            let (Some(bk), Some(cs)) = (block_keys.get_mut(..len), codes.get_mut(..len)) else {
                break;
            };
            if self.ctx.s.is_cancelled() {
                return unsupported(crate::CANCELLED);
            }
            if keys.len().saturating_add(len) > most {
                keys.sort_unstable();
                keys.dedup();
                if keys.len() > MAX_FALLBACK_GROUPS {
                    return Ok(None);
                }
            }
            rank_keys(&reaches, &ranked, start, bk, cs, &mut buf);
            match &mask {
                None => keys.extend_from_slice(bk),
                Some(m) => keys.extend(
                    (start..)
                        .zip(bk.iter())
                        .filter(|(r, _)| m.get(*r) == Some(&true))
                        .map(|(_, k)| *k),
                ),
            }
            start = start.saturating_add(len);
        }
        keys.sort_unstable();
        keys.dedup();
        let count = keys.len();
        if count > MAX_FALLBACK_GROUPS {
            return Ok(None);
        }
        keys.truncate(cap);
        let Ok(kept) = u32::try_from(keys.len()) else {
            return Ok(None);
        };
        // each key back to its codes, the least significant column first
        let width = order.len();
        let mut codes = Vec::with_capacity(keys.len().saturating_mul(width));
        for mut key in keys {
            for (ranks, _) in ranked.iter().rev() {
                let card = ranks.0.len().max(1) as u128;
                let rank = usize::try_from(key % card).unwrap_or(0);
                codes.push(ranks.1.get(rank).copied().unwrap_or(u32::MAX));
                key /= card;
            }
        }
        let cells = |g: &usize| -> Option<Cells> {
            let at = order.iter().rev().position(|(x, _)| x == g)?;
            Some(Cells::Group(at, Arc::clone(&self.groups.get(*g)?.data)))
        };
        let Some(fields) = fields.iter().map(cells).collect::<Option<Vec<_>>>() else {
            return Ok(None);
        };
        let made = ColumnRows {
            fields,
            codes,
            width,
            order: (0..kept).collect(),
            write: cell_json,
        };
        Ok(Some((made, count)))
    }
}

impl Eval<'_, '_> {
    /// The rows of the groups `rows` (their aggregations of `kinds`), as [`super::evaluate`] writes
    /// them, kept as columns: the first `cap` in the visual's order and how many there are. `None`
    /// for a value that is not a number, or an order no key says.
    pub(super) fn groups_as_columns(
        &mut self,
        order: Ordered<'_>,
        fields: &[Field],
        (rows, kinds): (&LeafRows, &[Kind]),
        cap: usize,
    ) -> Option<(ColumnRows, usize)> {
        let n = rows.keys.len();
        let mut cells = Vec::with_capacity(fields.len());
        for f in fields {
            cells.push(match f {
                Field::Group(g) => Cells::Group(*g, Arc::clone(&self.groups.get(*g)?.data)),
                Field::Value(ir) => {
                    let mut kept = Numbers::with_capacity(n);
                    for r in 0..n {
                        kept.push(match eval(ir, rows.of(r), kinds) {
                            Out::Blank => None,
                            Out::Num(x) => Some(x),
                            Out::Cell(CellValue::Int(n)) => {
                                kept.push_whole(n);
                                continue;
                            }
                            Out::Cell(_) => return None,
                        });
                    }
                    Cells::Numbers(kept)
                }
            });
        }
        let by = sort_by(self.ctx, order, &cells)?;
        // (a key's codes as [`Eval::decode_into`] reads them)
        let cards: Vec<u128> = self
            .groups
            .iter()
            .map(|g| g.data.values.len().max(1) as u128)
            .collect();
        let mut codes = Vec::with_capacity(n.saturating_mul(cards.len()));
        for key in &rows.keys {
            let mut rest = *key;
            for card in &cards {
                codes.push(u32::try_from(rest % card).ok()?);
                rest /= card;
            }
        }
        ColumnRows::sorted(cells, codes, cards.len(), &by, cap, cell_json)
    }
}

#[cfg(test)]
thread_local! {
    static OFF: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static MADE: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Writes every whole result row by row (`true`) or not, on this thread (tests).
#[cfg(test)]
pub(crate) fn set_columns_off(off: bool) {
    OFF.with(|o| o.set(off));
}

#[cfg(test)]
pub(super) fn columns_off() -> bool {
    OFF.with(std::cell::Cell::get)
}

/// The whole results kept as columns so far on this thread (tests).
#[cfg(test)]
pub(crate) fn columns_made() -> usize {
    MADE.with(std::cell::Cell::get)
}

impl AsColumns {
    /// Asked of the evaluation of a whole result.
    pub(super) fn wanted() -> AsColumns {
        #[cfg(test)]
        if columns_off() {
            return AsColumns::No;
        }
        AsColumns::Wanted
    }

    /// The rows made, if any; the next evaluation keeps none.
    pub(super) fn take(&mut self) -> Option<ColumnRows> {
        match std::mem::take(self) {
            AsColumns::Made(c) => {
                #[cfg(test)]
                MADE.with(|m| m.set(m.get().saturating_add(1)));
                Some(c)
            }
            _ => None,
        }
    }
}
