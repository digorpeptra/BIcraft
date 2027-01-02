//! The least and the greatest value of a column by group, read from its data ids where these follow the order
//! of its values (`docs/dev/column-store.md`, "Least and greatest values"): a value-encoded column
//! needs neither its dictionary's sort ranks nor a look into a table of as many entries as it has values. For
//! another column the ranks are written by data id first, one table to look into and not two.
//! Role: group column (fast-path)

use crate::packed::Packed;
use crate::reals::{Held, RealValues};
use crate::wide::wide;
use crate::{
    Col, DataIds, Key, Ranged, Selection, Sink, by_id, fold, join, scan_groups_in, scan_groups_within,
};

/// The least and the greatest value of each group, as places in `codes`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ends {
    pub min: Vec<u32>,
    pub max: Vec<u32>,
    /// The groups that have a value.
    pub seen: Vec<bool>,
    /// The codes of the values that end some group, in the order of the values.
    pub codes: Vec<u32>,
}

/// Bytes the scan holds for a group.
pub const END_BYTES: usize = size_of::<End>();

/// The least place above the blanks' and the greatest place met; [`NONE`]: no row yet.
type End = (u32, u32);
const NONE: End = (u32::MAX, 0);

#[inline(always)]
fn meet(a: End, b: End) -> End {
    (a.0.min(b.0), a.1.max(b.1))
}

/// The ends met of the numbers `of` gives each place: 0 for a blank, else one more than its value's rank.
struct Ranked<'a> {
    of: &'a [u32],
    ends: Vec<End>,
}

impl Sink for Ranked<'_> {
    const TAKES_BLOCKS: bool = true;

    fn add_values(&mut self, group: usize, values: &[u32]) {
        let of = self.of;
        let found = wide(
            #[inline(always)]
            || {
                values.iter().fold(NONE, |e, v| {
                    let rank = of.get(*v as usize).copied().unwrap_or(0);
                    meet(e, (rank.wrapping_sub(1), rank))
                })
            },
        );
        if let Some(e) = self.ends.get_mut(group) {
            *e = meet(*e, found);
        }
    }

    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        let rank = self.of.get(value as usize).copied().unwrap_or(0);
        if let Some(e) = self.ends.get_mut(group) {
            *e = meet(*e, (rank.wrapping_sub(1), rank));
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.ends, others, |o| &o.ends, |a, b| *a = meet(*a, b))
    }
}

impl Ranged for Ranked<'_> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.ends, &others, |o| &o.ends);
    }
}

/// The ends met, a blank's place (below `first`) kept out: less `first`, it is larger than any other.
struct Places {
    first: u32,
    ends: Vec<End>,
}

impl Sink for Places {
    const TAKES_BLOCKS: bool = true;

    fn add_values(&mut self, group: usize, values: &[u32]) {
        let first = self.first;
        let found = wide(
            #[inline(always)]
            || {
                let each = values.iter().map(|v| (v.wrapping_sub(first), *v));
                each.fold(NONE, meet)
            },
        );
        if let Some(e) = self.ends.get_mut(group) {
            *e = meet(*e, found);
        }
    }

    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        if let Some(e) = self.ends.get_mut(group) {
            *e = meet(*e, (value.wrapping_sub(self.first), value));
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(&mut self.ends, others, |o| &o.ends, |a, b| *a = meet(*a, b))
    }
}

impl Ranged for Places {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.ends, &others, |o| &o.ends);
    }
}

/// The codes of the least and the greatest value of each group, found by comparing the values of its rows with those met so
/// far: what puts a whole column in order first costs more, once. 0: none, as a blank.
#[derive(Clone)]
pub struct Compared<'a> {
    /// Whether the value of the first code is before that of the second.
    before: &'a (dyn Fn(u32, u32) -> bool + Sync),
    pub least: Vec<u32>,
    pub most: Vec<u32>,
}

impl<'a> Compared<'a> {
    pub fn new(groups: usize, before: &'a (dyn Fn(u32, u32) -> bool + Sync)) -> Self {
        Compared {
            before,
            least: vec![0; groups],
            most: vec![0; groups],
        }
    }
}

impl Sink for Compared<'_> {
    #[inline]
    fn add(&mut self, group: usize, value: u32, _row: usize) {
        let (Some(least), Some(most)) = (self.least.get_mut(group), self.most.get_mut(group)) else {
            return;
        };
        if value == 0 || value == *least || value == *most {
            return;
        }
        if *least == 0 {
            (*least, *most) = (value, value);
        } else if (self.before)(value, *least) {
            *least = value;
        } else if (self.before)(*most, value) {
            *most = value;
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        let before = self.before;
        fold(
            &mut self.least,
            others,
            |o| &o.least,
            |a, b| {
                if b != 0 && (*a == 0 || before(b, *a)) {
                    *a = b;
                }
            },
        )?;
        fold(
            &mut self.most,
            others,
            |o| &o.most,
            |a, b| {
                if b != 0 && (*a == 0 || before(*a, b)) {
                    *a = b;
                }
            },
        )
    }
}

impl Ranged for Compared<'_> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.least, &others, |o| &o.least);
        join(&mut self.most, &others, |o| &o.most);
    }
}

/// The least and the greatest number met, each with its row ([`NO_ROW`]: none yet), of the numbers `of` gives the rows.
struct Reached<F> {
    of: F,
    ends: Vec<[(f64, u32); 2]>,
}

const NO_ROW: u32 = u32::MAX;

impl<F: Fn(usize) -> f64 + Send> Reached<F> {
    #[inline(always)]
    fn meet(ends: &mut [(f64, u32); 2], x: f64, row: u32) {
        let [least, most] = ends;
        // (of a number met twice, the first row: whoever met it)
        if x < least.0 || (x == least.0 && row < least.1) {
            *least = (x, row);
        }
        if x > most.0 || (x == most.0 && row < most.1) {
            *most = (x, row);
        }
    }
}

impl<F: Fn(usize) -> f64 + Send> Sink for Reached<F> {
    const NEEDS_ROW: bool = true;

    #[inline]
    fn add(&mut self, group: usize, _value: u32, row: usize) {
        if let (Some(x), Some(e)) = (RealValues::present((self.of)(row)), self.ends.get_mut(group)) {
            Self::meet(e, x, row as u32);
        }
    }

    fn merge(&mut self, others: &[Self]) -> Option<()> {
        fold(
            &mut self.ends,
            others,
            |o| &o.ends,
            |a, b| {
                // (a worker that met no row of the group has no number of it)
                let met = b.iter().filter(|(_, row)| *row != NO_ROW);
                met.for_each(|(x, row)| Self::meet(a, *x, *row));
            },
        )
    }
}

impl<F: Fn(usize) -> f64 + Send> Ranged for Reached<F> {
    fn append(&mut self, others: Vec<Self>) {
        join(&mut self.ends, &others, |o| &o.ends);
    }
}

/// Bytes [`row_ends`] holds for a group.
pub const ROW_END_BYTES: usize = size_of::<[(f64, u32); 2]>();

/// The codes of the least and of the greatest of the numbers of `codes` in each group of `key`, 0 for a group without one:
/// `numbers` has them one a row, and no value is put in order nor looked for in a table. `max_routed`: as
/// [`super::scan_groups_within`] takes it. `None`: they are not one a row, more rows than 32 bits tell, or a worker failed.
pub fn row_ends(
    sel: &Selection<'_>,
    key: &Key<'_>,
    codes: Col<'_>,
    numbers: &RealValues,
    max_routed: usize,
) -> Option<(Vec<u32>, Vec<u32>)> {
    u32::try_from(sel.rows).ok()?;
    // (two infinities, which no grid holds)
    let none = [(f64::INFINITY, NO_ROW), (f64::NEG_INFINITY, NO_ROW)];
    macro_rules! reached {
        ($of:expr) => {{
            let make = |groups| Reached {
                of: $of,
                ends: vec![none; groups],
            };
            scan_groups_within(sel, key, None, ROW_END_BYTES, max_routed, make)?.ends
        }};
    }
    let ends = match &numbers.held {
        Held::Rows(of, _) => reached!(|row: usize| of.get(row).copied().unwrap_or(RealValues::NONE)),
        Held::Parts(of, parts, _) => {
            reached!(|row: usize| of.get(row).map_or(RealValues::NONE, |x| parts.number(*x)))
        }
        Held::Codes(_) => return None,
    };
    let mut made = Vec::new();
    let mut code = |row: u32| match row {
        NO_ROW => 0,
        row => codes
            .block(row as usize, 1, &mut made)
            .first()
            .copied()
            .unwrap_or(0),
    };
    Some(ends.iter().map(|[a, b]| (code(a.1), code(b.1))).unzip())
}

/// The ends of `column` in the groups of `key`, whose data ids from `first` on are values in ascending order,
/// those below it blank. `max_routed`, and `range` (the groups `lo..lo + len` alone, the workers' states held to
/// so many bytes), as [`super::scan_groups_range`] takes them. `None`: a worker failed.
pub fn id_ends(
    sel: &Selection<'_>,
    key: &Key<'_>,
    column: &Packed,
    first: u32,
    max_routed: usize,
    range: Option<(usize, usize, usize)>,
) -> Option<Ends> {
    column.number();
    // (a place for each id met, in the order of the ids)
    let (first, _) = column.places_within(first, u32::MAX);
    let make = |groups: usize| Places {
        first,
        ends: vec![NONE; groups],
    };
    let found = scan_ends(sel, key, column, max_routed, range, make)?;
    Some(numbered(&found.ends, first, column.lut()))
}

/// The least and the greatest rank of `column` in the groups of `key`, `ranks` the rank of each code; the others as
/// [`id_ends`] takes them, whose [`Ends::codes`] is empty here. `None`: a worker failed.
pub fn rank_ends(
    sel: &Selection<'_>,
    key: &Key<'_>,
    column: &Packed,
    ranks: &[u32],
    max_routed: usize,
    range: Option<(usize, usize, usize)>,
) -> Option<Ends> {
    let of = by_id(column, |code| match code {
        0 => 0,
        code => ranks.get(code as usize).copied().unwrap_or(0).saturating_add(1),
    });
    let make = |groups: usize| Ranked {
        of: &of,
        ends: vec![NONE; groups],
    };
    let found = scan_ends(sel, key, column, max_routed, range, make)?;
    let mut out = Ends::default();
    for (lo, hi) in found.ends {
        out.min.push(lo);
        out.max.push(hi.saturating_sub(1));
        out.seen.push(lo != u32::MAX);
    }
    Some(out)
}

/// The scan of [`id_ends`] and [`rank_ends`], into the states `make` gives.
fn scan_ends<S: Ranged>(
    sel: &Selection<'_>,
    key: &Key<'_>,
    column: &Packed,
    max_routed: usize,
    range: Option<(usize, usize, usize)>,
    make: impl Fn(usize) -> S + Sync,
) -> Option<S> {
    let values = Some(DataIds(column));
    let (lo, len, most) = range.unwrap_or((0, key.groups(), usize::MAX));
    let len = len.min(key.groups().saturating_sub(lo));
    match range {
        None => scan_groups_in::<S, false, _>(sel, key, values, END_BYTES, max_routed, lo, len, most, make),
        Some(_) => scan_groups_in::<S, true, _>(sel, key, values, END_BYTES, max_routed, lo, len, most, make),
    }
}

/// The ends as numbers among the values met there, `lut` the code of each place.
fn numbered(ends: &[End], first: u32, lut: &[u32]) -> Ends {
    let mut met = vec![0u64; lut.len().div_ceil(64)];
    let of =
        |e: &End| (*e != NONE && e.0 != u32::MAX && e.1 >= first).then(|| (e.0.wrapping_add(first), e.1));
    for (lo, hi) in ends.iter().filter_map(of) {
        for place in [lo, hi] {
            if let Some(w) = met.get_mut((place / 64) as usize) {
                *w |= 1 << (place % 64);
            }
        }
    }
    let mut before = Vec::with_capacity(met.len());
    let mut codes = Vec::new();
    for (word, codes_of) in met.iter().zip(lut.chunks(64)) {
        before.push(u32::try_from(codes.len()).unwrap_or(u32::MAX));
        let mut left = *word;
        while left != 0 {
            codes.push(codes_of.get(left.trailing_zeros() as usize).copied().unwrap_or(0));
            left &= left - 1;
        }
    }
    let number = |place: u32| {
        let at = (place / 64) as usize;
        let below = met.get(at).copied().unwrap_or(0) & ((1u64 << (place % 64)) - 1);
        before
            .get(at)
            .copied()
            .unwrap_or(0)
            .saturating_add(below.count_ones())
    };
    let mut out = Ends {
        codes,
        ..Ends::default()
    };
    for e in ends {
        let told = of(e);
        let (lo, hi) = told.map_or(NONE, |(lo, hi)| (number(lo), number(hi)));
        out.min.push(lo);
        out.max.push(hi);
        out.seen.push(told.is_some());
    }
    out
}

#[cfg(test)]
#[path = "ends_tests.rs"]
mod tests;
