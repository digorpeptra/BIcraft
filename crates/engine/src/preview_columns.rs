//! A visual's whole result kept as columns for its windows (`visual.rows`, G247, G165): each
//! grouping column's codes, each value as a number (another value as its place among the
//! different ones), and the order of the rows. A window writes its own rows only; the million
//! others are never written as values, nor sorted by their texts, nor packed. The rows, their
//! order and their count are those of the result written row by row ([`super::finish_data`]).
//! The evaluators make them ([`Eval::all_rows`], [`Eval::groups_as_columns`]) for what they can
//! order by a key, else they are made of the rows evaluated ([`ColumnRows::of_rows`]). What
//! follows the evaluation reads and adds columns: percentages, visual calculations.
//! Role: store column row

use std::borrow::Cow;
use std::sync::Arc;

use bicraft_render::lines;
use bicraft_report::Visual;
use bicraft_vertipaq::CellValue;
use serde_json::{Value, json};

use super::store::ColData;
use super::{
    Ctx, Eval, Fail, Field, GROUP_BLOCK, Kind, LeafRows, Out, Ranked, each_once, eval, order_spec, out_json,
    rank_classes, rank_keys, sort, unsupported, whole,
};
use crate::row_slots::Slots;

/// Whether the evaluation running keeps its rows as columns.
#[derive(Debug, Default)]
pub(super) enum AsColumns {
    #[default]
    No,
    /// When it can.
    Wanted,
    /// When it can and there are many rows ([`MANY_ROWS`]), of which the first only are shown.
    WantedIfMany,
    /// It did: the grid it gave has no rows.
    Made(ColumnRows),
}

/// Combinations of a table's grouping columns from which its first rows are taken from columns: each
/// as a row of values, sorted by its texts, takes a hundred times the memory of its codes. (Few in
/// tests, so that they do.)
#[cfg(not(test))]
const MANY_ROWS: usize = 1 << 14;
#[cfg(test)]
const MANY_ROWS: usize = 64;

/// Rows kept as columns, in order.
#[derive(Debug)]
pub(crate) struct ColumnRows {
    /// The cells of each field evaluated: the visual's, the hidden ones its formats read, then the
    /// columns added since.
    fields: Vec<Cells>,
    /// The fields evaluated.
    evaluated: usize,
    /// The field of each column of the data, in its order (`None`: a column of blanks).
    written: Vec<Option<usize>>,
    /// The codes of each row met, `width` a row.
    codes: Vec<u32>,
    width: usize,
    /// The rows given, in the visual's order, by their place in `codes`.
    order: Vec<u32>,
    /// How a grouping column's value is read.
    read: fn(&CellValue) -> Out,
}

/// The cells of one field.
#[derive(Debug)]
pub(super) enum Cells {
    /// The codes at this place of each row's, and their column.
    Group(usize, Arc<ColData>),
    Numbers(Numbers),
    /// The place of each row's value among these.
    Values(Vec<u32>, Arc<Vec<Out>>),
}

/// A value per row, blank or a number.
#[derive(Debug, Default)]
pub(super) struct Numbers {
    numbers: Vec<f64>,
    blank: Vec<bool>,
    /// The whole numbers a double may not hold, by row.
    wholes: Vec<(usize, i64)>,
    /// The units of the amounts a double may not hold, by row; those past a Currency too.
    amounts: Vec<(usize, i128)>,
    /// Whether a number without a fraction is written with a decimal point.
    float: bool,
}

impl Numbers {
    pub(super) fn push(&mut self, x: Option<f64>) {
        self.numbers.push(x.unwrap_or(0.0));
        self.blank.push(x.is_none());
    }

    pub(super) fn push_whole(&mut self, n: i64) {
        if whole::is_past(n as f64) {
            self.wholes.push((self.numbers.len(), n));
        }
        self.push(Some(n as f64));
    }

    fn push_amount(&mut self, units: i128) {
        self.amounts.push((self.numbers.len(), units));
        self.push(Some(super::currency::wide_to_f64(units)));
    }

    /// Whether some value is past what a Currency holds.
    fn past_currency(&self) -> bool {
        self.amounts.iter().any(|(_, n)| i64::try_from(*n).is_err())
    }

    /// The whole number of `row`, when a double may not hold it.
    fn whole(&self, row: usize) -> Option<i64> {
        let i = self.wholes.binary_search_by_key(&row, |(r, _)| *r).ok()?;
        self.wholes.get(i).map(|(_, n)| *n)
    }

    /// The units of the amount of `row`, when a double may not hold it.
    fn amount(&self, row: usize) -> Option<i128> {
        let i = self.amounts.binary_search_by_key(&row, |(r, _)| *r).ok()?;
        self.amounts.get(i).map(|(_, n)| *n)
    }

    /// The values of a place ([`Numbers::place`]).
    fn span(&self) -> u128 {
        if self.wholes.is_empty() && self.amounts.is_empty() {
            NUMBERS
        } else {
            NUMBERS * NEAR
        }
    }

    /// The place of `row`'s value among blanks and numbers, whole numbers that share a double each
    /// at its own, and amounts; `None` for a NaN, and for what one place does not tell apart.
    fn place(&self, row: usize) -> Option<u128> {
        let x = self.get(row);
        let p = place(x)?;
        let from = match (self.wholes.is_empty(), self.amounts.is_empty()) {
            (true, true) => return Some(p),
            // (one is counted in units, the other in ten-thousandths)
            (false, false) => return None,
            (false, true) => match (self.whole(row), x) {
                (Some(n), Some(x)) => i128::from(n).checked_sub(x as i128)?,
                _ => 0,
            },
            (true, false) => {
                let units = self.amount(row);
                let from = units.map_or(0, |n| i128::from(super::currency::wide_place(n).1));
                // (far past the largest amount a double stands for more of them)
                if from.unsigned_abs() >= NEAR.checked_div(2)? {
                    return None;
                }
                from
            }
        };
        let from = u128::try_from(from.checked_add(NEAR.checked_div(2)?.try_into().ok()?)?).ok()?;
        p.checked_mul(NEAR)?.checked_add(from)
    }

    fn get(&self, row: usize) -> Option<f64> {
        let blank = self.blank.get(row).copied().unwrap_or(true);
        self.numbers.get(row).copied().filter(|_| !blank)
    }

    /// The value of `row`.
    fn out(&self, row: usize) -> Out {
        match self.get(row) {
            None => Out::Blank,
            Some(x) if !self.amounts.is_empty() => match self.amount(row) {
                Some(n) => super::amount_or_wrong(Some(n)),
                None => Out::Num(x),
            },
            Some(x) if whole::is_past(x) => match self.whole(row) {
                Some(n) => Out::Cell(CellValue::Int(n)),
                None => Out::Num(x),
            },
            Some(x) => Out::Num(x),
        }
    }

    fn size(&self) -> usize {
        size_of_val(self.numbers.as_slice())
            .saturating_add(self.blank.len())
            .saturating_add(size_of_val(self.wholes.as_slice()))
            .saturating_add(size_of_val(self.amounts.as_slice()))
    }
}

#[cfg(test)]
thread_local! {
    /// The values looked up among those met before to number rows, on this thread.
    pub(crate) static LOOKED_UP: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// What tells a cell apart: what is written of it (two dates of one second are written alike).
#[derive(Debug, PartialEq, Eq, Hash)]
enum Ident<'a> {
    Blank,
    Bool(bool),
    Whole(i64),
    Real(u64),
    /// A date: twice its seconds since 1899-12-30, and one for a time under a second past them.
    Date(i64),
    Text(Cow<'a, str>),
}

impl Ident<'_> {
    fn number(x: f64) -> Ident<'static> {
        // (`value_json`)
        if let Some(t) = bicraft_render::infinite_name(x) {
            Ident::Text(Cow::Borrowed(t))
        } else if !x.is_finite() {
            Ident::Blank
        } else if x.fract() == 0.0 && x.abs() < 9.0e15 {
            Ident::Whole(x as i64)
        } else {
            Ident::Real(x.to_bits())
        }
    }

    fn cell(c: &CellValue) -> Ident<'_> {
        match c {
            CellValue::Text(t) => Ident::Text(Cow::Borrowed(t)),
            c => Ident::plain(c),
        }
    }

    /// [`Ident::cell`] of any value but a text.
    fn plain(c: &CellValue) -> Ident<'static> {
        match c {
            CellValue::Null | CellValue::Text(_) => Ident::Blank,
            CellValue::Int(n) => Ident::Whole(*n),
            CellValue::Real(x) => Ident::number(*x),
            CellValue::Decimal(n) => Ident::number(*n as f64 / 10_000.0),
            CellValue::Bool(b) => Ident::Bool(*b),
            // (`ole_to_iso`)
            CellValue::DateTime(x) if x.is_finite() && x.abs() <= 3_000_000.0 => {
                let days = x.floor();
                let ms = ((x - days) * 86_400_000.0).round() as i64;
                let ms = (days as i64).saturating_mul(86_400_000).saturating_add(ms);
                let half = i64::from(ms.rem_euclid(86_400_000) != 0);
                Ident::Date(ms.div_euclid(1000).saturating_mul(2).saturating_add(half))
            }
            CellValue::DateTime(_) => Ident::Blank,
        }
    }

    /// Whether `next` comes past this one, blanks first, then numbers or dates by size: in a run where each is
    /// past the one before, no value comes twice. `false` for what has no such order here (a text).
    fn is_before(&self, next: &Ident<'_>) -> bool {
        let number = |i: &Ident<'_>| match i {
            // (a double holds these whole numbers)
            Ident::Whole(n) if n.unsigned_abs() < 1 << 53 => Some(*n as f64),
            Ident::Real(bits) => Some(f64::from_bits(*bits)),
            _ => None,
        };
        match (self, next) {
            (Ident::Blank, n) => *n != Ident::Blank && !matches!(n, Ident::Text(_)),
            (Ident::Whole(a), Ident::Whole(b)) | (Ident::Date(a), Ident::Date(b)) => a < b,
            (a, b) => number(a).zip(number(b)).is_some_and(|(a, b)| a < b),
        }
    }

    /// The value's place on a continuous axis, when it is a number or a date (`bicraft_render::place_of` what is
    /// written of it; a date's in days).
    fn place(&self) -> Option<f64> {
        match self {
            Ident::Whole(n) => Some(*n as f64),
            Ident::Real(bits) => Some(f64::from_bits(*bits)).filter(|x| x.is_finite()),
            Ident::Date(half) => Some(half.div_euclid(2) as f64 / 86_400.0),
            // (a text may be a date's)
            Ident::Text(t) => bicraft_render::place_of(&Value::String(t.to_string())),
            Ident::Blank | Ident::Bool(_) => None,
        }
    }

    fn out(o: &Out) -> Ident<'_> {
        match o {
            Out::Blank | Out::Wrong(_) => Ident::Blank,
            Out::Num(x) => Ident::number(*x),
            Out::Cell(c) => Ident::cell(c),
            Out::Large(n) => Ident::number(super::currency::wide_to_f64(**n)),
        }
    }
}

/// Rows numbered by what some of their cells are written as, in order of first appearance.
#[derive(Debug, Default)]
pub(crate) struct Numbered {
    /// The number of each row.
    pub(crate) of: Vec<u32>,
    /// The first row of each number.
    pub(crate) first: Vec<u32>,
}

impl Numbered {
    /// The rows numbered by both.
    pub(crate) fn and(&self, other: &Numbered) -> Numbered {
        let at = |v: &[u32], r: u32| v.get(r as usize).copied().unwrap_or(u32::MAX);
        let mut slots = Slots::default();
        let mut out = Numbered {
            of: Vec::with_capacity(self.of.len()),
            first: Vec::new(),
        };
        for (r, pair) in (0u32..).zip(self.of.iter().copied().zip(other.of.iter().copied())) {
            let next = u32::try_from(out.first.len()).unwrap_or(u32::MAX);
            let first = &out.first;
            let n = slots.find_or_add(&pair, next, |n| {
                let r = at(first, n);
                (at(&self.of, r), at(&other.of, r))
            });
            if n == next {
                out.first.push(r);
            }
            out.of.push(n);
        }
        out
    }
}

/// Values of a number's place in an order: a blank, then the numbers.
const NUMBERS: u128 = 1 << 65;

/// Whole numbers of 64 bits that may share a double: no more than 1,025, 512 on each side. The
/// ten-thousandths of an amount are counted so too, where they are as near.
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
            Cells::Values(..) => return None,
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
    /// Whether the values of field `f`, evaluated for each row, are texts and nothing else (a date a
    /// measure gives is one its cells' text cannot tell from a text).
    pub(super) fn texts_only(&self, f: usize) -> bool {
        match self.fields.get(f) {
            Some(Cells::Values(_, values)) => super::texts_only(values.iter()),
            _ => false,
        }
    }

    /// The texts among the values of field `f` that write a date.
    pub(super) fn dated_texts(&self, f: usize) -> std::collections::BTreeSet<&str> {
        match self.fields.get(f) {
            Some(Cells::Values(_, values)) => super::dated_texts(values.iter()),
            _ => Default::default(),
        }
    }

    /// Whether some value of field `f` is NaN.
    pub(super) fn has_nan(&self, f: usize) -> bool {
        match self.fields.get(f) {
            Some(Cells::Numbers(n)) => n.numbers.iter().any(|x| x.is_nan()),
            Some(Cells::Values(_, values)) => {
                values.iter().any(|v| super::out_num(v).is_some_and(f64::is_nan))
            }
            _ => false,
        }
    }

    /// Whether some value of field `f` is an amount past what a Currency holds.
    pub(super) fn past_currency(&self, f: usize) -> bool {
        match self.fields.get(f) {
            Some(Cells::Numbers(n)) => n.past_currency(),
            Some(Cells::Values(_, values)) => values.iter().any(|v| matches!(v, Out::Large(_))),
            _ => false,
        }
    }

    /// The rows of `codes` (`width` a row) that show a value (some value field of the `shown`
    /// first is not blank; every row when none of them is a value), in the order of `by`, ties in
    /// the order given: the first `cap` of them, and how many there are. `None` when the order is
    /// not one this makes.
    pub(super) fn sorted(
        (fields, shown): (Vec<Cells>, usize),
        codes: Vec<u32>,
        width: usize,
        by: &[SortBy],
        cap: usize,
        read: fn(&CellValue) -> Out,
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
        let values = || {
            fields
                .iter()
                .take(shown)
                .filter(|f| !matches!(f, Cells::Group(..)))
        };
        let every = values().next().is_none();
        let shows = |r: &u32| {
            let r = *r as usize;
            every
                || values().any(|f| match f {
                    Cells::Numbers(n) => n.blank.get(r) == Some(&false),
                    Cells::Values(of, values) => of
                        .get(r)
                        .and_then(|v| values.get(*v as usize))
                        .is_some_and(|o| *o != Out::Blank),
                    Cells::Group(..) => false,
                })
        };
        let given: Vec<u32> = (0..rows).filter(shows).collect();
        let key = |i: usize| -> Option<u128> {
            let r = *given.get(i)? as usize;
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
        let order = sort::sorted(given.len(), key, u128::cmp)?;
        let order = order
            .into_iter()
            .take(cap)
            .map(|i| given.get(i as usize).copied())
            .collect::<Option<Vec<u32>>>()?;
        let count = given.len();
        Some((ColumnRows::new((fields, shown), codes, width, order, read), count))
    }

    fn new(
        (fields, shown): (Vec<Cells>, usize),
        codes: Vec<u32>,
        width: usize,
        order: Vec<u32>,
        read: fn(&CellValue) -> Out,
    ) -> ColumnRows {
        ColumnRows {
            evaluated: fields.len(),
            written: (0..shown.min(fields.len())).map(Some).collect(),
            fields,
            codes,
            width,
            order,
            read,
        }
    }

    /// `rows` as they come, each freed once read: the visual's `shown` first fields, then the hidden
    /// ones. `None` past the numbers of rows it holds.
    pub(super) fn of_rows(rows: Vec<Vec<Out>>, fields: usize, shown: usize) -> Option<ColumnRows> {
        let n = u32::try_from(rows.len()).ok().filter(|n| *n < u32::MAX)?;
        let mut made: Vec<Made> = (0..fields).map(|_| Made::default()).collect();
        for row in rows {
            let mut cells = row.into_iter();
            for m in &mut made {
                m.push(cells.next().unwrap_or(Out::Blank));
            }
        }
        let fields = made.into_iter().map(Made::cells).collect();
        Some(ColumnRows::new(
            (fields, shown),
            Vec::new(),
            0,
            (0..n).collect(),
            stored,
        ))
    }

    /// Rows held.
    pub(crate) fn len(&self) -> usize {
        self.order.len()
    }

    /// The bytes held in memory, without the values of the columns, which are the model's.
    pub(crate) fn size(&self) -> usize {
        let fields = self.fields.iter().map(|f| match f {
            Cells::Numbers(n) => n.size(),
            Cells::Values(of, values) => {
                let texts = values.iter().map(|o| match o {
                    Out::Cell(CellValue::Text(t)) => t.len(),
                    _ => 0,
                });
                texts.fold(
                    size_of_val(of.as_slice()).saturating_add(size_of_val(values.as_slice())),
                    usize::saturating_add,
                )
            }
            Cells::Group(..) => 0,
        });
        fields.fold(
            size_of_val(self.codes.as_slice()).saturating_add(size_of_val(self.order.as_slice())),
            usize::saturating_add,
        )
    }

    /// The place among its field's values of the value of field `f` on the row met `row`-th.
    fn code(&self, row: usize, f: usize) -> Option<u32> {
        match self.fields.get(f)? {
            Cells::Group(at, _) => self.codes.get(row.checked_mul(self.width)?.checked_add(*at)?),
            Cells::Values(of, _) => of.get(row),
            Cells::Numbers(_) => None,
        }
        .copied()
    }

    /// The value of field `f` on the row met `row`-th.
    fn cell(&self, row: usize, f: usize) -> Out {
        let code = || self.code(row, f).map(|c| c as usize);
        match self.fields.get(f) {
            Some(Cells::Group(_, data)) => code().map_or(Out::Blank, |c| (self.read)(&data.values.cell(c))),
            Some(Cells::Values(_, values)) => {
                code().and_then(|c| values.get(c)).cloned().unwrap_or(Out::Blank)
            }
            Some(Cells::Numbers(n)) => n.out(row),
            None => Out::Blank,
        }
    }

    /// What tells apart the value of field `f` on the row met `row`-th.
    fn ident(&self, row: usize, f: usize) -> Ident<'_> {
        let code = || self.code(row, f).map(|c| c as usize);
        match self.fields.get(f) {
            Some(Cells::Group(_, data)) => match code().map(|c| data.values.cell(c)) {
                Some(Cow::Borrowed(c)) => Ident::cell(c),
                Some(Cow::Owned(CellValue::Text(t))) => Ident::Text(Cow::Owned(t)),
                Some(Cow::Owned(c)) => Ident::plain(&c),
                None => Ident::Blank,
            },
            Some(Cells::Values(_, values)) => code()
                .and_then(|c| values.get(c))
                .map_or(Ident::Blank, Ident::out),
            Some(Cells::Numbers(n)) => match n.out(row) {
                Out::Num(x) if n.float && x.is_finite() => Ident::Real(x.to_bits()),
                Out::Num(x) => Ident::number(x),
                Out::Cell(CellValue::Int(x)) => Ident::Whole(x),
                o => super::out_num(&o).map_or(Ident::Blank, Ident::number),
            },
            None => Ident::Blank,
        }
    }

    /// The place of row `i` among the rows met.
    fn met(&self, i: usize) -> Option<usize> {
        self.order.get(i).map(|r| *r as usize)
    }

    /// The field of column `column` of the data.
    pub(super) fn field(&self, column: usize) -> Option<usize> {
        self.written.get(column).copied().flatten()
    }

    /// The column of the data field `f` is written in.
    pub(super) fn column_of(&self, f: usize) -> Option<usize> {
        self.written.iter().position(|w| *w == Some(f))
    }

    /// The value evaluated for field `f` (the visual's, then the hidden ones) on row `i`.
    pub(super) fn evaluated(&self, i: usize, f: usize) -> Out {
        self.met(i).map_or(Out::Blank, |r| self.cell(r, f))
    }

    /// Every field evaluated of row `i`.
    pub(super) fn row(&self, i: usize) -> Vec<Out> {
        (0..self.evaluated).map(|f| self.evaluated(i, f)).collect()
    }

    /// Column `column` of row `i` of the data.
    pub(super) fn out(&self, i: usize, column: usize) -> Out {
        match (self.met(i), self.field(column)) {
            (Some(r), Some(f)) => self.cell(r, f),
            _ => Out::Blank,
        }
    }

    /// [`ColumnRows::value`] as a number, when it is one.
    pub(crate) fn number(&self, i: usize, column: usize) -> Option<f64> {
        match (self.met(i), self.field(column).and_then(|f| self.fields.get(f))) {
            // (without a value written for it)
            (Some(row), Some(Cells::Numbers(n))) if n.amounts.is_empty() => {
                n.get(row).filter(|x| x.is_finite())
            }
            _ => self.value(i, column).as_f64(),
        }
    }

    /// Column `column` of row `i` of the data, as it is written.
    pub(crate) fn value(&self, i: usize, column: usize) -> Value {
        let float = self
            .field(column)
            .is_some_and(|f| matches!(self.fields.get(f), Some(Cells::Numbers(n)) if n.float));
        match self.out(i, column) {
            Out::Num(x) if float => json!(x),
            o => out_json(&o),
        }
    }

    /// Gives `take` each row and what `make` makes of its value in column `column` of the data, made
    /// once for a value the rows share.
    pub(super) fn each<T: Copy>(
        &self,
        column: usize,
        mut make: impl FnMut(Out) -> T,
        mut take: impl FnMut(usize, T),
    ) {
        let Some(f) = self.field(column) else { return };
        let mut known: Vec<Option<T>> = vec![None; self.values_of(f)];
        for (i, row) in self.order.iter().enumerate() {
            let row = *row as usize;
            let slot = self.code(row, f).and_then(|c| known.get_mut(c as usize));
            let made = match slot {
                Some(k) => *k.get_or_insert_with(|| make(self.cell(row, f))),
                None => make(self.cell(row, f)),
            };
            take(i, made);
        }
    }

    /// The columns of the data.
    pub(crate) fn columns(&self) -> usize {
        self.written.len()
    }

    /// The rows `at`, in that order (null for a row not held).
    pub(crate) fn pick(&self, at: &[usize]) -> Value {
        let row = |i: &usize| match *i < self.len() {
            true => Value::Array((0..self.columns()).map(|c| self.value(*i, c)).collect()),
            false => Value::Null,
        };
        Value::Array(at.iter().map(row).collect())
    }

    /// The rows numbered by the values of `columns` of the data.
    pub(crate) fn numbered(&self, columns: &[usize]) -> Numbered {
        let mut made = columns.iter().map(|c| self.numbered_by(*c, |_| ()));
        let Some(first) = made.next() else {
            return Numbered {
                of: vec![0; self.len()],
                first: self.order.first().map(|_| 0).into_iter().collect(),
            };
        };
        made.fold(first, |a, b| a.and(&b))
    }

    /// The rows numbered by the values of `column`, a continuous axis, and the place of each number's value there.
    pub(crate) fn axis(&self, column: usize) -> (Numbered, Vec<Option<f64>>) {
        let mut places = Vec::new();
        let numbered = self.numbered_by(column, |value| places.push(value.place()));
        (numbered, places)
    }

    /// The rows numbered by the values of `column`, each value met told to `new` the first time.
    fn numbered_by(&self, column: usize, mut new: impl FnMut(&Ident<'_>)) -> Numbered {
        let f = self.field(column).unwrap_or(usize::MAX);
        let ident = |i: u32| {
            self.met(i as usize)
                .map_or(Ident::Blank, |row| self.ident(row, f))
        };
        // a sorted column (a chart's axis) is a run where each value is past the one before, so a value is the
        // last or a new one: nothing is looked up before the run ends
        let mut last: Option<Ident<'_>> = None;
        let mut run = true;
        let mut slots = Slots::default();
        // the number of each code met: two codes may be written alike
        let mut known: Vec<u32> = Vec::new();
        let mut out = Numbered {
            of: Vec::with_capacity(self.len()),
            first: Vec::new(),
        };
        for (i, row) in (0u32..).zip(&self.order) {
            let code = self.code(*row as usize, f).map(|c| c as usize);
            if let Some(n) = code.and_then(|c| known.get(c)).filter(|n| **n != u32::MAX) {
                out.of.push(*n);
                continue;
            }
            let next = u32::try_from(out.first.len()).unwrap_or(u32::MAX);
            let first = &out.first;
            let of = |n: u32| first.get(n as usize).map_or(Ident::Blank, |i| ident(*i));
            let here = ident(i);
            let in_run = match &last {
                _ if !run => None,
                None => Some(next),
                Some(l) if l.is_before(&here) => Some(next),
                Some(l) if *l == here => Some(next.saturating_sub(1)),
                Some(_) => None,
            };
            if in_run == Some(next) {
                new(&here);
            }
            let n = match in_run {
                Some(n) => {
                    last = Some(here);
                    n
                }
                None => {
                    if std::mem::take(&mut run) {
                        for n in 0..next {
                            slots.find_or_add(&of(n), n, of);
                        }
                    }
                    #[cfg(test)]
                    LOOKED_UP.with(|n| n.set(n.get() + 1));
                    let n = slots.find_or_add(&here, next, of);
                    if n == next {
                        new(&here);
                    }
                    n
                }
            };
            if n == next {
                out.first.push(i);
            }
            if let Some(c) = code.filter(|c| *c < self.values_of(f)) {
                if known.is_empty() {
                    known.resize(self.values_of(f), u32::MAX);
                }
                if let Some(k) = known.get_mut(c) {
                    *k = n;
                }
            }
            out.of.push(n);
        }
        out
    }

    /// The values field `f` has a code for.
    fn values_of(&self, f: usize) -> usize {
        match self.fields.get(f) {
            Some(Cells::Group(_, data)) => data.values.len(),
            Some(Cells::Values(_, values)) => values.len(),
            _ => 0,
        }
    }

    /// Keeps the rows where `keep` is true.
    pub(crate) fn keep(&mut self, keep: &[bool]) {
        let mut on = keep.iter();
        self.order.retain(|_| on.next() == Some(&true));
    }

    /// Puts the rows in the order `at` gives their places.
    pub(super) fn reorder(&mut self, at: &[u32]) {
        let row = |i: &u32| self.order.get(*i as usize).copied();
        if let Some(order) = at.iter().map(row).collect::<Option<Vec<u32>>>() {
            self.order = order;
        }
    }

    /// The fields evaluated, and those counted among them ([`ColumnRows::read_added`]).
    pub(super) fn evaluated_fields(&self) -> usize {
        self.evaluated
    }

    /// Counts the columns added since among the fields evaluated: what dresses the rows reads them.
    pub(super) fn read_added(&mut self) {
        self.evaluated = self.fields.len();
    }

    /// Puts the columns of the data at places `at` of `width`, blanks elsewhere (a matrix's level
    /// lacks the fields under it).
    pub(super) fn widen(&mut self, at: &[usize], width: usize) {
        let mut wide = vec![None; width];
        for (to, f) in at.iter().zip(&self.written) {
            if let Some(w) = wide.get_mut(*to) {
                *w = *f;
            }
        }
        self.written = wide;
    }

    /// Adds a column at `at` of the data, `value(i)` on row `i`; `float`: a number without a
    /// fraction keeps its decimal point.
    pub(super) fn add(&mut self, at: usize, float: bool, value: impl Fn(usize) -> Out) {
        let f = self.make(float, value);
        self.written.insert(at.min(self.written.len()), Some(f));
    }

    /// Writes `value(i)` in column `at` of the data on row `i`, instead of what it held.
    pub(super) fn replace(&mut self, at: usize, float: bool, value: impl Fn(usize) -> Out) {
        let f = self.make(float, value);
        if let Some(w) = self.written.get_mut(at) {
            *w = Some(f);
        }
    }

    fn make(&mut self, float: bool, value: impl Fn(usize) -> Out) -> usize {
        let mut made = Made::default();
        (0..self.len()).for_each(|i| made.push(value(i)));
        // from the rows' order to the order they were met in
        let met = self
            .order
            .iter()
            .max()
            .map_or(0, |r| (*r as usize).saturating_add(1));
        let cells = match made.cells() {
            Cells::Numbers(n) => {
                let mut out = Numbers {
                    numbers: vec![0.0; met],
                    blank: vec![true; met],
                    wholes: Vec::with_capacity(n.wholes.len()),
                    amounts: Vec::with_capacity(n.amounts.len()),
                    float,
                };
                for (i, r) in self.order.iter().enumerate() {
                    let r = *r as usize;
                    if let (Some(x), Some(to), Some(blank)) =
                        (n.get(i), out.numbers.get_mut(r), out.blank.get_mut(r))
                    {
                        (*to, *blank) = (x, false);
                    }
                }
                for (i, whole) in &n.wholes {
                    out.wholes.extend(self.met(*i).map(|r| (r, *whole)));
                }
                out.wholes.sort_unstable();
                for (i, units) in &n.amounts {
                    out.amounts.extend(self.met(*i).map(|r| (r, *units)));
                }
                out.amounts.sort_unstable();
                Cells::Numbers(out)
            }
            Cells::Values(of, values) => {
                let mut out = vec![u32::MAX; met];
                for (v, r) in of.iter().zip(&self.order) {
                    if let Some(to) = out.get_mut(*r as usize) {
                        *to = *v;
                    }
                }
                Cells::Values(out, values)
            }
            group => group,
        };
        self.fields.push(cells);
        self.fields.len().saturating_sub(1)
    }
}

impl super::every::Numbers for ColumnRows {
    fn count(&self) -> usize {
        self.len()
    }

    fn number(&self, row: usize, field: usize) -> Option<f64> {
        let row = self.met(row)?;
        let code = || self.code(row, field).map(|c| c as usize);
        match self.fields.get(field)? {
            Cells::Group(_, data) => super::as_num(&data.values.cell(code()?)),
            Cells::Values(_, values) => values.get(code()?).and_then(super::out_num),
            Cells::Numbers(n) => n.get(row),
        }
    }
}

/// A grouping column's value as the rows hold it.
pub(super) fn stored(c: &CellValue) -> Out {
    match c {
        CellValue::Null => Out::Blank,
        c => Out::Cell(c.clone()),
    }
}

/// The cells of a field made a value at a time: numbers until another value comes.
#[derive(Default)]
struct Made {
    numbers: Numbers,
    values: Option<(Vec<u32>, Vec<Out>, Slots)>,
}

/// What tells two values apart, whatever is written of them.
#[derive(PartialEq, Eq, Hash)]
enum Exact<'a> {
    Blank,
    Bits(u8, u64),
    Amount(i128),
    Text(&'a str),
}

impl Exact<'_> {
    fn of(o: Option<&Out>) -> Exact<'_> {
        match o {
            None | Some(Out::Blank | Out::Wrong(_) | Out::Cell(CellValue::Null)) => Exact::Blank,
            Some(Out::Num(x)) => Exact::Bits(0, x.to_bits()),
            Some(Out::Large(n)) => Exact::Amount(**n),
            Some(Out::Cell(c)) => match c {
                CellValue::Null => Exact::Blank,
                CellValue::Int(n) => Exact::Bits(1, n.cast_unsigned()),
                CellValue::Real(x) => Exact::Bits(2, x.to_bits()),
                CellValue::Decimal(n) => Exact::Bits(3, n.cast_unsigned()),
                CellValue::DateTime(x) => Exact::Bits(4, x.to_bits()),
                CellValue::Bool(b) => Exact::Bits(5, u64::from(*b)),
                CellValue::Text(t) => Exact::Text(t),
            },
        }
    }
}

impl Made {
    fn push(&mut self, o: Out) {
        if self.values.is_none() {
            match &o {
                Out::Blank | Out::Wrong(_) | Out::Cell(CellValue::Null) => {
                    return self.numbers.push(None);
                }
                Out::Num(x) | Out::Cell(CellValue::Real(x)) => return self.numbers.push(Some(*x)),
                Out::Cell(CellValue::Int(n)) => return self.numbers.push_whole(*n),
                Out::Cell(CellValue::Decimal(n)) => {
                    return match super::currency::is_small(*n) {
                        true => self.numbers.push(Some(*n as f64 / 10_000.0)),
                        false => self.numbers.push_amount(i128::from(*n)),
                    };
                }
                Out::Large(n) => return self.numbers.push_amount(**n),
                Out::Cell(_) => {
                    let numbers = std::mem::take(&mut self.numbers);
                    self.values = Some(Default::default());
                    for r in 0..numbers.numbers.len() {
                        self.value(numbers.out(r));
                    }
                }
            }
        }
        self.value(o);
    }

    fn value(&mut self, o: Out) {
        let Some((of, values, slots)) = &mut self.values else {
            return;
        };
        let next = u32::try_from(values.len()).unwrap_or(u32::MAX);
        let n = slots.find_or_add(&Exact::of(Some(&o)), next, |n| {
            // (a row's own number is not looked up before it is held)
            Exact::of(values.get(n as usize))
        });
        of.push(n);
        if n == next {
            values.push(o);
        }
    }

    fn cells(self) -> Cells {
        match self.values {
            Some((of, values, _)) => Cells::Values(of, Arc::new(values)),
            None => Cells::Numbers(self.numbers),
        }
    }
}

impl lines::Rows for ColumnRows {
    fn count(&self) -> usize {
        self.len()
    }

    fn cell(&self, row: usize, column: usize) -> lines::Cell<'_> {
        let (Some(row), Some(f)) = (self.met(row), self.field(column)) else {
            return lines::Cell::Blank;
        };
        let code = || self.code(row, f).map(|c| c as usize);
        match self.fields.get(f) {
            // (a text is borrowed: the values are written out when it is not where it was read)
            Some(Cells::Group(_, data)) if data.values.texts() => code().map_or(lines::Cell::Blank, |c| {
                super::analytics::line_text(&data.values, c)
            }),
            Some(Cells::Group(_, data)) => code().map_or(lines::Cell::Blank, |c| {
                super::analytics::line_plain(&data.values.cell(c))
            }),
            Some(Cells::Values(_, values)) => match code().and_then(|c| values.get(c)) {
                Some(Out::Num(x)) => lines::Cell::Num(*x),
                Some(o @ Out::Large(_)) => super::out_num(o).map_or(lines::Cell::Blank, lines::Cell::Num),
                Some(Out::Cell(c)) => super::analytics::line_cell(c),
                _ => lines::Cell::Blank,
            },
            Some(Cells::Numbers(n)) => match n.get(row) {
                Some(x) => lines::Cell::Num(x),
                _ => lines::Cell::Blank,
            },
            None => lines::Cell::Blank,
        }
    }

    fn value(&self, row: usize, column: usize) -> Value {
        ColumnRows::value(self, row, column)
    }
}

impl Eval<'_, '_> {
    /// The distinct combinations of the grouping columns among `table`'s visible rows, as
    /// [`Eval::top_rows`] gives them, all kept as columns: the first `cap` in the visual's order
    /// (`spec`: grouping column, descending) and how many there are; `fields`: the grouping column
    /// of each field. `None` where that has none, past `cap` combinations or the memory a limit
    /// admits.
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
        let Some(ranked) = self.ranked(&order)? else {
            return Ok(None);
        };
        let rows = self.ctx.rows(table)?;
        let mut reaches = Vec::with_capacity(order.len());
        for (g, _) in &order {
            reaches.push(self.reach(table, *g, rows)?);
        }
        let mask = self.masks.get(&table.to_lowercase()).cloned().flatten();
        // the keys met, sorted and each once whenever twice as many as may be are held
        let most = cap.saturating_mul(2).max(GROUP_BLOCK);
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
                if keys.len() > cap {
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
        if count > cap {
            return Ok(None);
        }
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
        let shown = fields.len();
        let made = ColumnRows::new((fields, shown), codes, width, (0..kept).collect(), stored);
        Ok(Some((made, count)))
    }
}

impl Eval<'_, '_> {
    /// The rows of the groups `rows` (their aggregations of `kinds`), as [`super::evaluate`] writes
    /// them, kept as columns: the first `cap` in the visual's order and how many there are; the
    /// `shown` first of `fields` are the visual's. `None` for an order no key says.
    pub(super) fn groups_as_columns(
        &mut self,
        order: Ordered<'_>,
        (fields, shown): (&[Field], usize),
        (rows, kinds): (&LeafRows, &[Kind]),
        cap: usize,
    ) -> Result<Option<(ColumnRows, usize)>, (usize, super::currency::Wrong)> {
        let n = rows.keys.len();
        let mut values = Vec::with_capacity(fields.len());
        for (i, f) in fields.iter().enumerate() {
            values.push(match f {
                Field::Group(_) => None,
                Field::Value(ir) => {
                    let mut made = Made::default();
                    for r in 0..n {
                        made.push(eval(ir, rows.of(r), kinds).map_err(|w| (i, w))?);
                    }
                    Some(made.cells())
                }
            });
        }
        Ok(self.valued_as_columns(order, (fields, values, shown), rows, cap))
    }

    /// [`Eval::groups_as_columns`], the cells of the values made (`None`: a grouping column).
    fn valued_as_columns(
        &mut self,
        order: Ordered<'_>,
        (fields, values, shown): (&[Field], Vec<Option<Cells>>, usize),
        rows: &LeafRows,
        cap: usize,
    ) -> Option<(ColumnRows, usize)> {
        let n = rows.keys.len();
        let mut cells = Vec::with_capacity(fields.len());
        for (f, value) in fields.iter().zip(values) {
            cells.push(match (f, value) {
                (Field::Group(g), _) => Cells::Group(*g, Arc::clone(&self.groups.get(*g)?.data)),
                (Field::Value(_), value) => value?,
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
        ColumnRows::sorted((cells, shown), codes, cards.len(), &by, cap, stored)
    }
}

/// The cells of a field whose values are `values`, a row each.
pub(super) fn column(values: impl Iterator<Item = Out>) -> Cells {
    let mut made = Made::default();
    values.for_each(|o| made.push(o));
    made.cells()
}

/// [`column`] of `n` rows whose values are those of `codes` different ones, `code` telling which each row has and
/// `value` what it is: a text that rows share is made once.
pub(super) fn coded(
    n: usize,
    codes: usize,
    code: impl Fn(usize) -> u32,
    value: impl Fn(u32) -> Out,
) -> Cells {
    let mut known = vec![u32::MAX; codes];
    let (mut first, mut of) = (Vec::new(), Vec::with_capacity(n));
    for i in 0..n {
        let c = code(i);
        let next = u32::try_from(first.len()).unwrap_or(u32::MAX);
        let at = match known.get_mut(c as usize) {
            Some(at) if *at != u32::MAX => *at,
            Some(at) => {
                *at = next;
                first.push(c);
                next
            }
            None => {
                first.push(c);
                next
            }
        };
        of.push(at);
    }
    match column(first.iter().map(|c| value(*c))) {
        Cells::Values(own, values) => {
            let place = |at: &u32| own.get(*at as usize).copied().unwrap_or(u32::MAX);
            Cells::Values(of.iter().map(place).collect(), values)
        }
        _ => column((0..n).map(|i| value(code(i)))),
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

#[cfg(not(test))]
const fn columns_off() -> bool {
    false
}

/// The whole results kept as columns so far on this thread (tests).
#[cfg(test)]
pub(crate) fn columns_made() -> usize {
    MADE.with(std::cell::Cell::get)
}

/// Whether whole results are kept as columns: always, but in some tests.
pub(super) fn on() -> bool {
    !columns_off()
}

impl AsColumns {
    /// Asked of the evaluation of a visual whose every row is kept, when nothing changes its rows
    /// after it (`direct`).
    pub(super) fn wanted(direct: bool) -> AsColumns {
        match direct && on() {
            true => AsColumns::Wanted,
            false => AsColumns::No,
        }
    }

    /// Asked of the evaluation of a table whose first rows are shown.
    pub(super) fn wanted_if_many() -> AsColumns {
        #[cfg(test)]
        if columns_off() {
            return AsColumns::No;
        }
        AsColumns::WantedIfMany
    }

    /// The most rows kept: every one, or the first that are shown.
    pub(super) fn most(&self, limits: &super::PreviewLimits) -> usize {
        match self {
            AsColumns::WantedIfMany => limits.rows_per_visual,
            _ => crate::visual_rows::whole_rows(),
        }
    }

    /// Whether the evaluation of `rows` rows keeps them as columns.
    pub(super) fn wants(&self, rows: usize) -> bool {
        match self {
            AsColumns::Wanted => true,
            AsColumns::WantedIfMany => rows >= MANY_ROWS,
            AsColumns::No | AsColumns::Made(_) => false,
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The rows numbered by one column of `values`, and how many values were looked up.
    fn numbered(values: &[Out]) -> (Numbered, u64) {
        let rows = values.iter().map(|v| vec![v.clone()]).collect();
        let made = ColumnRows::of_rows(rows, 1, 1).unwrap();
        LOOKED_UP.with(|n| n.set(0));
        (made.numbered(&[0]), LOOKED_UP.with(std::cell::Cell::get))
    }

    #[test]
    fn a_value_is_placed_on_an_axis_where_what_is_written_of_it_is() {
        let cells = [
            CellValue::Int(-7),
            CellValue::Real(2.5),
            CellValue::Real(f64::NAN),
            CellValue::Decimal(12_345),
            CellValue::DateTime(45_000.0),
            CellValue::DateTime(45_000.000_017),
            CellValue::DateTime(-3.25),
            CellValue::Bool(true),
            CellValue::Text("2026-01-15".into()),
            CellValue::Text(" 12 ".into()),
            CellValue::Text("x".into()),
            CellValue::Null,
        ];
        let values = cells.map(Out::Cell).into_iter();
        for v in values.chain([Out::Blank, Out::Num(1e300), Out::Num(f64::INFINITY)]) {
            let written = bicraft_render::place_of(&out_json(&v));
            let made = ColumnRows::of_rows(vec![vec![v.clone()]], 1, 1).unwrap();
            match (made.axis(0).1[0], written) {
                (Some(a), Some(b)) => assert!((a - b).abs() <= 1e-6 * b.abs().max(1.0), "{v:?}: {a}, {b}"),
                (a, b) => assert_eq!(a, b, "{v:?}"),
            }
        }
    }

    #[test]
    fn a_run_of_rising_values_is_numbered_without_a_lookup_and_others_the_same() {
        let whole = |n: i64| Out::Cell(CellValue::Int(n));
        let date = |x: f64| Out::Cell(CellValue::DateTime(x));
        let text = |t: &str| Out::Cell(CellValue::Text(t.into()));
        let rising: Vec<Out> = [Out::Blank, Out::Blank]
            .into_iter()
            .chain((-500..500).flat_map(|n| [whole(n), whole(n)]))
            .collect();
        let past_a_double = (0..100).map(|n| whole((1 << 60) + n)).collect();
        let halves = (0..500).map(|n| Out::Num(f64::from(n) / 2.0)).collect();
        let days = (0..500).map(|n| date(40_000.0 + f64::from(n))).collect();
        // (value lists that rise and then do not: an early value comes back, a blank, a text)
        let mut back = rising.clone();
        back.extend([whole(7), whole(900), Out::Blank, whole(-500), Out::Num(0.5)]);
        let falling = rising.iter().rev().cloned().collect();
        let mixed = vec![
            date(3.0),
            whole(3),
            Out::Num(3.0),
            Out::Num(2.5),
            date(3.0),
            date(4.0),
        ];
        let texts = vec![Out::Blank, text("b"), text("a"), text("b"), Out::Blank];
        for (name, values, runs) in [
            ("rising", rising, true),
            ("past a double", past_a_double, true),
            ("halves", halves, true),
            ("days", days, true),
            ("back", back, false),
            ("falling", falling, false),
            ("mixed", mixed, false),
            ("texts", texts, false),
        ] {
            let mut met: Vec<String> = Vec::new();
            let (mut of, mut first) = (Vec::new(), Vec::new());
            for (i, v) in (0u32..).zip(&values) {
                let written = out_json(v).to_string();
                let n = met.iter().position(|m| *m == written).unwrap_or_else(|| {
                    met.push(written);
                    first.push(i);
                    met.len() - 1
                });
                of.push(n as u32);
            }
            let (got, looked_up) = numbered(&values);
            assert_eq!((got.of, got.first), (of, first), "{name}");
            assert_eq!(looked_up == 0, runs, "{name}: {looked_up} values looked up");
        }
    }
}
