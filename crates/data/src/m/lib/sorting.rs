//! The rows of a table in order, found on columns by the workers (G248;
//! docs/formats/data-sources.md, *Steps by blocks*).
//!
//! Role: sort table row (fast-path)
//!
//! The order is [`super::table::sorted_rows`]', ties in row order. Each row's keys are packed first into
//! one number that compares as they do ([`Packed`]): whole numbers and dates by how far they are from the
//! smallest one, texts by their bytes after those they all begin with. Two rows of the same number are
//! compared cell by cell only when it does not hold their keys whole. Runs of rows are sorted, then
//! merged two by two, each merge cut into parts the workers share.

use std::cmp::Ordering;

use super::columns::{compare, on_pool};
use crate::m::cols::{Cell, View};
use crate::m::eval::blocks::BLOCK;
use crate::m::value::Kind;

/// How a key column's cells are packed.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// Whole numbers, how far from this one.
    Whole(i64),
    /// Other numbers, by [`ordered`]; dates, times and logicals too: how far from this one.
    Ordered(u64),
    /// The bytes of the texts from this one on, so many of them.
    Text(usize, u32),
}

/// A key column in the packed number.
#[derive(Clone, Copy)]
struct Field<'a> {
    view: View<'a>,
    how: How,
    /// The bits it takes, and how many of its lowest ones were left out.
    bits: u32,
    dropped: u32,
    desc: bool,
}

/// The keys of the rows as one number each.
pub(super) struct Packed<'a> {
    fields: Vec<Field<'a>>,
    keys: Vec<(View<'a>, bool)>,
    /// The number holds every key whole: equal numbers are equal keys.
    exact: bool,
    bits: u32,
}

/// Fewest bits worth giving to a column that does not fit whole.
const FEW: u32 = 16;

/// The bits of a double in the order [`crate::m::eval::cmp_number`] puts them.
fn ordered(x: f64) -> u64 {
    let bits = (x + 0.0).to_bits();
    if bits >> 63 == 1 { !bits } else { bits | 1 << 63 }
}

fn signed(x: i64) -> u64 {
    x.cast_unsigned() ^ 1 << 63
}

/// A cell as a number in the order of its kind, a text aside.
fn number(c: &Cell<'_>) -> Option<u64> {
    match c {
        Cell::Logical(b) => Some(u64::from(*b)),
        Cell::Date(x) | Cell::DateTime(x) | Cell::Time(x) | Cell::Duration(x) | Cell::Utc(x) => {
            Some(signed(*x))
        }
        c => c.double().map(ordered),
    }
}

/// The number itself, when it is whole and every double beside it is.
fn whole(c: &Cell<'_>) -> Option<i64> {
    c.double()
        .filter(|x| x.fract() == 0.0 && x.abs() < 9e15)
        .map(|x| x as i64)
}

/// A byte of a text so that bytes compare as UTF-16 code units do: the characters written there with two
/// units come before U+E000 to U+FFFF.
fn unit(b: u8) -> u8 {
    match b {
        0xF0..=0xF4 => b - 2,
        0xEE | 0xEF => b + 5,
        b => b,
    }
}

/// [`crate::m::eval::cmp_text`] of two texts whose case counts.
pub(crate) fn cmp_units(a: &str, b: &str) -> Ordering {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    match a.iter().zip(b).position(|(x, y)| x != y) {
        Some(i) => match (a.get(i), b.get(i)) {
            (Some(x), Some(y)) => unit(*x).cmp(&unit(*y)),
            _ => Ordering::Equal,
        },
        None => a.len().cmp(&b.len()),
    }
}

/// What the cells of a column, or of some rows of it, have in common; nulls aside.
#[derive(Clone, Copy)]
struct Seen {
    kind: Option<Kind>,
    /// The kinds differ, or a cell is an odd value.
    mixed: bool,
    whole: Option<(i64, i64)>,
    not_whole: bool,
    ordered: Option<(u64, u64)>,
    /// How many bytes the texts all begin with, and the longest text.
    shared: usize,
    longest: usize,
    /// A text holds a zero, which looks like its end.
    zero: bool,
}

const NOTHING: Seen = Seen {
    kind: None,
    mixed: false,
    whole: None,
    not_whole: false,
    ordered: None,
    shared: usize::MAX,
    longest: 0,
    zero: false,
};

fn widen<T: Ord + Copy>(a: Option<(T, T)>, b: Option<(T, T)>) -> Option<(T, T)> {
    match (a, b) {
        (Some((a, z)), Some((b, y))) => Some((a.min(b), z.max(y))),
        (a, b) => a.or(b),
    }
}

impl Seen {
    fn and(self, o: Self) -> Self {
        Self {
            kind: self.kind.or(o.kind),
            mixed: self.mixed || o.mixed || matches!((self.kind, o.kind), (Some(a), Some(b)) if a != b),
            whole: widen(self.whole, o.whole),
            not_whole: self.not_whole || o.not_whole,
            ordered: widen(self.ordered, o.ordered),
            shared: self.shared.min(o.shared),
            longest: self.longest.max(o.longest),
            zero: self.zero || o.zero,
        }
    }

    /// Those of `rows` rows of `v`, `first` being a text of the column.
    fn of(v: View<'_>, rows: std::ops::Range<usize>, first: Option<&str>) -> Self {
        let mut out = NOTHING;
        for row in rows {
            let c = match v.cell(row) {
                Some(Cell::Null) => continue,
                Some(c) => c,
                None => return Self { mixed: true, ..out },
            };
            let mut one = Self {
                kind: Some(c.kind()),
                ..NOTHING
            };
            if let Cell::Text(t) = &c {
                let (t, first) = (t.as_bytes(), first.unwrap_or("").as_bytes());
                // no further than what the texts before share
                let most = out.shared.min(first.len()).min(t.len());
                one.shared = t
                    .iter()
                    .zip(first)
                    .take(most)
                    .position(|(a, b)| a != b)
                    .unwrap_or(most);
                one.longest = t.len();
                one.zero = t.contains(&0);
            } else {
                one.ordered = number(&c).map(|n| (n, n));
                one.whole = whole(&c).map(|n| (n, n));
                one.not_whole = one.whole.is_none();
            }
            out = out.and(one);
        }
        out
    }
}

/// The bits a number up to `most` takes.
fn width(most: u64) -> u32 {
    u64::BITS - most.leading_zeros()
}

impl<'a> Packed<'a> {
    /// The keys `keys` (each descending or not) of `rows` rows, the first ones that fit 128 bits.
    pub fn of(keys: Vec<(View<'a>, bool)>, rows: usize) -> Self {
        let mut out = Self {
            fields: Vec::with_capacity(keys.len()),
            exact: true,
            bits: 0,
            keys,
        };
        for &(view, desc) in &out.keys {
            let left = u128::BITS - out.bits;
            let first = (0..rows).find_map(|r| match view.cell(r) {
                Some(Cell::Text(t)) => Some(t),
                _ => None,
            });
            let seen = on_pool(rows.div_ceil(BLOCK), |b| {
                let from = b.saturating_mul(BLOCK);
                Seen::of(view, from..from.saturating_add(BLOCK).min(rows), first.as_deref())
            });
            let seen = seen.into_iter().fold(NOTHING, Seen::and);
            if seen.mixed {
                out.exact = false;
                break;
            }
            // a null is 0, before the others
            let (how, bits, whole) = match (seen.whole, seen.ordered) {
                (Some((min, max)), _) if !seen.not_whole && seen.kind == Some(Kind::Number) => {
                    (How::Whole(min), width(max.abs_diff(min).saturating_add(1)), true)
                }
                // one more than the largest distance has 65 bits at most
                (_, Some((min, max))) => match (max - min).checked_add(1) {
                    Some(most) => (How::Ordered(min), width(most), true),
                    None => (How::Ordered(min), 65, true),
                },
                _ => {
                    let from = if seen.kind.is_some() { seen.shared } else { 0 };
                    let bytes = u32::try_from(seen.longest.saturating_sub(from)).unwrap_or(u32::MAX);
                    // a bit for null, then whole bytes
                    let fit = bytes.min((left.saturating_sub(1) / 8).min(15));
                    let text = How::Text(from, fit);
                    (
                        text,
                        fit.saturating_mul(8).saturating_add(1),
                        fit == bytes && !seen.zero,
                    )
                }
            };
            if bits > left && left < FEW {
                out.exact = false;
                break;
            }
            let dropped = bits.saturating_sub(left);
            out.fields.push(Field {
                view,
                how,
                bits: bits - dropped,
                dropped,
                desc,
            });
            out.bits = out.bits.saturating_add(bits - dropped);
            if !whole || dropped > 0 {
                out.exact = false;
                break;
            }
        }
        out
    }

    /// The number of row `row`.
    fn key(&self, row: usize) -> u128 {
        let mut out = 0u128;
        for f in &self.fields {
            let n = match (f.view.cell(row), f.how) {
                (None | Some(Cell::Null), _) => 0,
                (Some(Cell::Text(t)), How::Text(from, bytes)) => {
                    let mut n = 1u128;
                    let mut left = t.as_bytes().get(from..).unwrap_or_default().iter();
                    for _ in 0..bytes {
                        n = n << 8 | u128::from(left.next().map_or(0, |b| unit(*b)));
                    }
                    n
                }
                (Some(c), How::Whole(min)) => {
                    whole(&c).map_or(0, |x| u128::from(x.abs_diff(min)).saturating_add(1))
                }
                (Some(c), How::Ordered(min)) => {
                    number(&c).map_or(0, |x| u128::from(x.saturating_sub(min)).saturating_add(1))
                }
                _ => 0,
            } >> f.dropped;
            let most = u128::MAX.checked_shr(u128::BITS - f.bits).unwrap_or(0);
            let n = if f.desc { most.saturating_sub(n) } else { n };
            out = out.checked_shl(f.bits).unwrap_or(0) | n;
        }
        out
    }

    /// The keys of two rows of the same number compared cell by cell.
    fn cells(&self, x: u32, y: u32) -> Ordering {
        if self.exact {
            return Ordering::Equal;
        }
        let mut by_key = self.keys.iter().map(|(v, desc)| {
            let o = compare(*v, x as usize, y as usize);
            if *desc { o.reverse() } else { o }
        });
        by_key.find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
    }

    /// The first `n` of `rows` rows in order; `None` when `stopped`.
    pub fn first(&self, rows: usize, n: usize, stopped: &(dyn Fn() -> bool + Sync)) -> Option<Vec<u32>> {
        if self.bits <= u64::BITS {
            self.sorted(rows, n, stopped, |row| self.key(row) as u64)
        } else {
            self.sorted(rows, n, stopped, |row| self.key(row))
        }
    }

    fn sorted<K: Ord + Copy + Send + Sync>(
        &self,
        rows: usize,
        n: usize,
        stopped: &(dyn Fn() -> bool + Sync),
        key: impl Fn(usize) -> K + Sync,
    ) -> Option<Vec<u32>> {
        let cmp = |x: &(K, u32), y: &(K, u32)| {
            x.0.cmp(&y.0)
                .then_with(|| self.cells(x.1, y.1))
                .then(x.1.cmp(&y.1))
        };
        // enough runs for the workers to share, few enough to merge a few times
        let size = rows.div_ceil(RUNS).max(BLOCK);
        let mut parts: Vec<Vec<(K, u32)>> = on_pool(rows.div_ceil(size), |b| {
            let from = b.saturating_mul(size);
            let mut part: Vec<(K, u32)> = (from..from.saturating_add(size).min(rows))
                .map(|row| (key(row), row as u32))
                .collect();
            if stopped() {
                return Vec::new();
            }
            if n < part.len() {
                part.select_nth_unstable_by(n, cmp);
                part.truncate(n);
                part.shrink_to_fit();
            }
            part.sort_unstable_by(cmp);
            part
        });
        while parts.len() > 1 {
            if stopped() {
                return None;
            }
            // each two runs, cut where the workers may merge the pieces apart
            let mut cuts = Vec::new();
            for (i, pair) in parts.chunks(2).enumerate() {
                let [a, b] = pair else {
                    cuts.push((i, 0..pair.first().map_or(0, Vec::len), 0..0));
                    continue;
                };
                let (mut x, mut y) = (0, 0);
                while x < a.len() || y < b.len() {
                    let to = x.saturating_add(PIECE);
                    let (nx, ny) = match a.get(to) {
                        Some(at) => (to, b.partition_point(|z| cmp(z, at).is_lt()).max(y)),
                        None => (a.len(), b.len()),
                    };
                    cuts.push((i, x..nx, y..ny));
                    (x, y) = (nx, ny);
                }
            }
            let pieces = on_pool(cuts.len(), |c| {
                let Some((i, x, y)) = cuts.get(c) else {
                    return Vec::new();
                };
                let run = |i: usize, of: &std::ops::Range<usize>| {
                    parts.get(i).and_then(|p| p.get(of.clone())).unwrap_or_default()
                };
                let at = i.saturating_mul(2);
                merge(run(at, x), run(at.saturating_add(1), y), cmp)
            });
            let mut next: Vec<Vec<(K, u32)>> = Vec::with_capacity(parts.len().div_ceil(2));
            let mut last = usize::MAX;
            let lens: Vec<usize> = parts.chunks(2).map(|p| p.iter().map(Vec::len).sum()).collect();
            drop(parts);
            for ((i, ..), piece) in cuts.iter().zip(pieces) {
                if last != *i {
                    last = *i;
                    next.push(Vec::with_capacity(lens.get(*i).copied().unwrap_or(0)));
                }
                if let Some(run) = next.last_mut() {
                    run.extend(piece);
                    run.truncate(n);
                }
            }
            parts = next;
        }
        let sorted = parts.pop().unwrap_or_default();
        (!stopped()).then(|| sorted.into_iter().map(|(_, row)| row).collect())
    }
}

/// The runs sorted apart, at most.
const RUNS: usize = 32;
/// The rows of a run merged at once by a worker.
const PIECE: usize = if cfg!(test) { 5 } else { 1 << 16 };

/// Two sorted runs as one.
fn merge<T: Copy>(a: &[T], b: &[T], cmp: impl Fn(&T, &T) -> Ordering) -> Vec<T> {
    let mut out = Vec::with_capacity(a.len().saturating_add(b.len()));
    let (mut a, mut b) = (a.iter().peekable(), b.iter().peekable());
    loop {
        let first = match (a.peek(), b.peek()) {
            (Some(x), Some(y)) => cmp(x, y).is_le(),
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => return out,
        };
        out.extend(if first { a.next() } else { b.next() });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::m::cols::{Cells, Joined};
    use crate::m::value::Value;

    /// Columns of cells whose packed number could mislead: texts that begin alike, are cut, hold a zero or
    /// characters of two units, whole numbers beside others, zeros of both signs, kinds mixed.
    fn column(next: &mut impl FnMut(usize) -> usize, rows: usize) -> Cells {
        let texts = [
            "",
            "a",
            "a\0",
            "a\0b",
            "ab",
            "\u{FFFD}",
            "\u{E000}",
            "\u{1F600}",
            "é",
            "zz",
            "a long text of many bytes, one",
            "a long text of many bytes, two",
        ];
        let numbers = [
            0.0,
            -0.0,
            1.0,
            -7.0,
            2.5,
            f64::NAN,
            f64::INFINITY,
            -1e300,
            1e15,
            9e15,
            3.0,
        ];
        let (kind, begin) = (next(7), if next(2) == 0 { "Customer " } else { "" });
        let mut out = Joined::with_capacity(rows);
        for _ in 0..rows {
            let n = next(12);
            out.push(&match (kind, n) {
                (_, 0) => Value::Null,
                (0, n) => Value::text(format!("{begin}{}", texts[n % texts.len()])),
                (1, n) => Value::num(numbers[n % numbers.len()]),
                (2, n) => Value::num(n as f64 - 5.0),
                (3, n) => Value::Date(n as i64 * 1000 - 4000),
                (4, n) => Value::Logical(n > 5),
                (5, n) if n > 9 => Value::text(texts[n % texts.len()]),
                (5, n) => Value::num(n as f64),
                (_, n) => Value::DateTime(if n > 6 { i64::MAX } else { i64::MIN + n as i64 }),
            });
        }
        out.finish()
    }

    #[test]
    fn packed_keys_sort_as_the_cells_do() {
        let mut state = 0x1234_5678_9ABC_DEF1u64;
        let mut next = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        for _ in 0..1500 {
            let rows = next(300);
            let columns: Vec<Cells> = (0..1 + next(4)).map(|_| column(&mut next, rows)).collect();
            let keys: Vec<(View<'_>, bool)> = columns.iter().map(|c| (c.view(), next(2) == 0)).collect();
            let mut order: Vec<u32> = (0..rows as u32).collect();
            order.sort_by(|&x, &y| {
                keys.iter()
                    .map(|(v, desc)| {
                        let o = compare(*v, x as usize, y as usize);
                        if *desc { o.reverse() } else { o }
                    })
                    .find(|o| o.is_ne())
                    .unwrap_or(Ordering::Equal)
            });
            let n = if next(2) == 0 { rows } else { next(rows + 1) };
            order.truncate(n);
            assert_eq!(Packed::of(keys, rows).first(rows, n, &|| false).unwrap(), order);
        }
    }

    #[test]
    fn bytes_compare_as_utf_16_units() {
        let texts = [
            "",
            "a",
            "é",
            "\u{D7FF}",
            "\u{E000}",
            "\u{FFFF}",
            "\u{10000}",
            "\u{10FFFF}",
            "b",
        ];
        for a in texts {
            for b in texts {
                for (x, y) in [
                    (a.to_string(), b.to_string()),
                    (format!("{a}{b}"), format!("{b}{a}")),
                ] {
                    assert_eq!(
                        cmp_units(&x, &y),
                        x.encode_utf16().cmp(y.encode_utf16()),
                        "{x:?} {y:?}"
                    );
                }
            }
        }
    }
}
