//! The cells of the visual matrix, eight bytes each whatever they hold, so that one of millions of
//! rows fits in memory (G165): a number is its bits, a Currency value or a day its units, a text the
//! place of its words among the matrix's, any other value its place among those, each held once. A level's
//! rows are found by their members without a key per row ([`Slots`]).
//!
//! Role: store visual value

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use bicraft_locale::collation::TextOrder;
use bicraft_vertipaq::system::TextStorage;

use super::{Blanks, V, currency, place_of, whole};
use crate::row_slots::Slots;

/// A cell: the bits of a number, or a mark ([`MARK`]) for any other value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(super) struct Cell(u64);

/// The marks are not numbers; a number that is not one is stored as [`f64::NAN`], another of them.
const MARK: u64 = 0xFFF9 << 48;
const FALSE: u64 = MARK | 1;
const TRUE: u64 = MARK | 2;
/// The first text's.
const TEXT: u64 = MARK | 3;
/// The first of the values held apart ([`Held`]), past every text's.
const HELD: u64 = 0xFFFA << 48;
/// A Currency value, and a date without a time of day, whose units the last 48 bits hold.
const CURRENCY: u64 = 0xFFFB << 48;
const DAY: u64 = 0xFFFC << 48;
const UNITS: u64 = (1 << 48) - 1;

/// A value eight bytes hold but not beside the others: a whole number ([`V::Whole`]), a Currency
/// value of more than 48 bits, the bits of a date with a time of day.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Held {
    Whole(i64),
    Currency(i64),
    /// An amount past a Currency.
    Amount(i128),
    Date(u64),
}

/// What a cell holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    Nothing,
    Number,
    Date,
    Text,
    Truth,
}

impl Cell {
    pub(super) const BLANK: Cell = Cell(MARK);

    fn number(x: f64) -> Cell {
        Cell(if x.is_nan() { f64::NAN } else { x }.to_bits())
    }

    /// The place of its text.
    fn text(self) -> Option<usize> {
        let n = self.0.checked_sub(TEXT).filter(|_| self.0 < HELD)?;
        usize::try_from(n).ok()
    }

    /// The place of the value held apart.
    fn held(self) -> Option<usize> {
        let n = self.0.checked_sub(HELD).filter(|_| self.0 < CURRENCY)?;
        usize::try_from(n).ok()
    }

    /// `n` marked `mark`, when 48 bits hold it.
    fn packed(mark: u64, n: i64) -> Option<Cell> {
        let c = Cell(mark | (n.cast_unsigned() & UNITS));
        (c.units() == n).then_some(c)
    }

    fn units(self) -> i64 {
        (self.0 << 16).cast_signed() >> 16
    }

    fn mark(self) -> u64 {
        self.0 & !UNITS
    }

    pub(super) fn is_text(self) -> bool {
        self.text().is_some()
    }
}

/// The texts of the cells and the values held apart, each once.
#[derive(Debug, Clone, Default)]
pub(super) struct Words {
    list: Vec<Arc<str>>,
    found: Slots,
    /// By text, the first of those that are one member of an axis with it.
    member: Vec<u32>,
    members: Slots,
    held: Vec<Held>,
    placed: Slots,
}

impl Words {
    fn word(&mut self, text: &str) -> u64 {
        let next = u32::try_from(self.list.len()).unwrap_or(u32::MAX);
        let list = &self.list;
        let n = self
            .found
            .find_or_add(&text, next, |n| list.get(n as usize).map_or("", |t| &**t));
        if n == next {
            self.list.push(Arc::from(text));
        }
        TEXT.saturating_add(u64::from(n))
    }

    fn hold(&mut self, v: Held) -> u64 {
        let next = u32::try_from(self.held.len()).unwrap_or(u32::MAX);
        let held = &self.held;
        let n = self
            .placed
            .find_or_add(&v, next, |n| held.get(n as usize).copied().unwrap_or(v));
        if n == next {
            self.held.push(v);
        }
        HELD.saturating_add(u64::from(n))
    }

    fn held_at(&self, c: Cell) -> Option<Held> {
        self.held.get(c.held()?).copied()
    }

    /// What `c` holds, told without its value.
    pub(super) fn holds(&self, c: Cell) -> Holds {
        match c.mark() {
            MARK => match c.0 {
                MARK => Holds::Nothing,
                FALSE | TRUE => Holds::Truth,
                _ => Holds::Text,
            },
            DAY => Holds::Date,
            HELD if matches!(self.held_at(c), Some(Held::Date(_))) => Holds::Date,
            _ => Holds::Number,
        }
    }

    /// The cell that holds `v`.
    pub(super) fn cell(&mut self, v: &V) -> Cell {
        match v {
            V::Blank => Cell::BLANK,
            V::Num(x) => Cell::number(*x),
            V::Whole(n) => Cell(self.hold(Held::Whole(*n))),
            V::Cur(n) => Cell::packed(CURRENCY, *n).unwrap_or_else(|| Cell(self.hold(Held::Currency(*n)))),
            V::Large(n) => Cell(self.hold(Held::Amount(**n))),
            V::Date(x) => Some(*x as i64)
                .filter(|day| *day as f64 == *x)
                .and_then(|day| Cell::packed(DAY, day))
                .unwrap_or_else(|| Cell(self.hold(Held::Date(x.to_bits())))),
            V::Bool(b) => Cell(if *b { TRUE } else { FALSE }),
            V::Text(t) => Cell(self.word(t)),
        }
    }

    /// What `c` holds.
    pub(super) fn value(&self, c: Cell) -> V {
        match c.0 {
            MARK => V::Blank,
            FALSE => V::Bool(false),
            TRUE => V::Bool(true),
            _ => match c.mark() {
                MARK => {
                    let text = c.text().and_then(|n| self.list.get(n));
                    V::Text(text.map_or(String::new(), |t| t.to_string()))
                }
                HELD => match self.held_at(c) {
                    Some(Held::Whole(n)) => V::Whole(n),
                    Some(Held::Currency(n)) => V::Cur(n),
                    Some(Held::Amount(n)) => V::amount(n),
                    Some(Held::Date(x)) => V::Date(f64::from_bits(x)),
                    None => V::Blank,
                },
                CURRENCY => V::Cur(c.units()),
                DAY => V::Date(c.units() as f64),
                _ => V::Num(f64::from_bits(c.0)),
            },
        }
    }

    /// The texts and the values `other` holds apart (`cells` hold them), here from now on.
    pub(super) fn take(&mut self, other: &Words, cells: &mut [Cell]) {
        let texts: Vec<u64> = other.list.iter().map(|t| self.word(t)).collect();
        let held: Vec<u64> = other.held.iter().map(|v| self.hold(*v)).collect();
        for c in cells {
            let to = match c.text() {
                Some(n) => texts.get(n),
                None => c.held().and_then(|n| held.get(n)),
            };
            if let Some(n) = to {
                *c = Cell(*n);
            }
        }
    }

    /// Finds the members the texts added since are ([`V::stored_key`]: a text as its column stores it).
    pub(super) fn classify(&mut self, texts: &TextStorage) {
        let Words {
            list,
            member,
            members,
            ..
        } = self;
        for (n, text) in list.iter().enumerate().skip(member.len()) {
            let next = u32::try_from(n).unwrap_or(u32::MAX);
            let first = members.find_or_add(&texts.equivalence_key(text), next, |n| {
                texts.equivalence_key(list.get(n as usize).map_or("", |t| &**t))
            });
            member.push(first);
        }
    }

    /// What tells apart the member `c` is on an axis ([`V::stored_key`]).
    pub(super) fn member(&self, c: Cell) -> u64 {
        match c.text() {
            Some(n) => TEXT.saturating_add(self.member.get(n).copied().map_or(n as u64, u64::from)),
            None => {
                let number = |x: f64| if x == 0.0 { 0 } else { x.to_bits() };
                match self.value(c) {
                    V::Num(x) | V::Date(x) => number(x),
                    V::Cur(n) if currency::is_small(n) => number(currency::to_f64(n)),
                    // a whole number is one with the double that holds it ([`Key::of`])
                    V::Whole(n) if (n as f64) as i128 == i128::from(n) => number(n as f64),
                    _ => c.0,
                }
            }
        }
    }

    /// The rank of each of `cells` in the order of [`super::cmp_v`]: equal ones share it.
    pub(super) fn ranks(&self, cells: &[Cell], lang: TextOrder, blanks: Blanks) -> Vec<u32> {
        let mut told = cells.to_vec();
        told.sort_unstable();
        told.dedup();
        let blank = match blanks {
            Blanks::First => 0,
            Blanks::Default => 2,
            Blanks::Last => 6,
        };
        let key = |i: usize| {
            let v = told.get(i).map_or(V::Blank, |c| self.value(*c));
            let number = |class: u8, place: whole::Place| (class, place, Vec::new());
            match &v {
                V::Blank => number(blank, (0.0, 0)),
                V::Text(t) => (4, (0.0, 0), lang.sort_key(t)),
                V::Bool(b) => number(5, (f64::from(u8::from(*b)), 0)),
                v => {
                    let p = place_of(v).unwrap_or((0.0, 0));
                    number(if p.0 >= 0.0 { 3 } else { 1 }, p)
                }
            }
        };
        let (places, _, shared) = super::super::place_codes(told.len(), |i, _| key(i));
        let ranks = shared.unwrap_or(places);
        cells
            .iter()
            .map(|c| {
                let at = told.binary_search(c).ok();
                at.and_then(|i| ranks.get(i)).copied().unwrap_or(0)
            })
            .collect()
    }
}

/// The members of a row on some fields, told apart as [`Words::member`] tells them.
pub(super) struct Members<'a> {
    pub(super) words: &'a Words,
    pub(super) row: &'a [Cell],
    pub(super) fields: &'a [usize],
}

impl Members<'_> {
    fn each(&self) -> impl Iterator<Item = u64> + '_ {
        self.fields.iter().map(|f| {
            let c = self.row.get(*f).copied().unwrap_or(Cell::BLANK);
            self.words.member(c)
        })
    }
}

impl PartialEq for Members<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.each().eq(other.each())
    }
}

impl Eq for Members<'_> {}

impl Hash for Members<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.each().for_each(|m| m.hash(state));
    }
}

/// A level: its cells, a row of every field after the other, each row found by its members.
#[derive(Debug, Clone, Default)]
pub(super) struct Level {
    width: usize,
    cells: Vec<Cell>,
    rows: usize,
    index: Slots,
}

impl Level {
    /// A level of `rows` rows of `width` cells, all blank, none found yet.
    pub(super) fn blank(rows: usize, width: usize) -> Level {
        Level {
            width,
            cells: vec![Cell::BLANK; rows.saturating_mul(width)],
            rows: 0,
            index: Slots::default(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.rows
    }

    pub(super) fn row(&self, r: usize) -> &[Cell] {
        row_of(&self.cells, self.width, r)
    }

    pub(super) fn cell(&self, r: usize, f: usize) -> Cell {
        self.row(r).get(f).copied().unwrap_or(Cell::BLANK)
    }

    pub(super) fn set(&mut self, r: usize, f: usize, c: Cell) {
        if f < self.width
            && let Some(to) = r
                .checked_mul(self.width)
                .and_then(|at| self.cells.get_mut(at.checked_add(f)?))
        {
            *to = c;
        }
    }

    /// The row whose members on `fields` are those of `row`.
    pub(super) fn find(&self, words: &Words, fields: &[usize], row: &[Cell]) -> Option<usize> {
        let members = |row| Members { words, row, fields };
        let n = self
            .index
            .find(&members(row), |n| members(self.row(n as usize)))?;
        Some(n as usize)
    }

    /// Finds, from now on, the rows set in a [`Level::blank`] of `rows` by their members on `fields`:
    /// a row whose members are those of one before leaves its place to the next. The place of each
    /// row, when one did.
    pub(super) fn settle(&mut self, words: &Words, fields: &[usize], rows: usize) -> Option<Vec<u32>> {
        let mut places: Option<Vec<u32>> = None;
        for r in 0..rows {
            let at = self.rows;
            if at != r {
                let from = r.saturating_mul(self.width);
                let to = at.saturating_mul(self.width);
                if from.saturating_add(self.width) <= self.cells.len() {
                    self.cells.copy_within(from..from.saturating_add(self.width), to);
                }
            }
            let next = u32::try_from(at).unwrap_or(u32::MAX);
            let (cells, width) = (&self.cells, self.width);
            let members = |n: u32| Members {
                words,
                row: row_of(cells, width, n as usize),
                fields,
            };
            let n = self.index.find_or_add(&members(next), next, members);
            if n == next {
                self.rows = self.rows.saturating_add(1);
            } else if places.is_none() {
                places = Some((0..u32::try_from(r).unwrap_or(u32::MAX)).collect());
            }
            if let Some(p) = &mut places {
                p.push(n);
            }
        }
        self.cells.truncate(self.rows.saturating_mul(self.width));
        places
    }

    /// Adds `row` unless one has its members on `fields`: the place of that one or of `row`, and
    /// whether it was added.
    pub(super) fn add(&mut self, words: &Words, fields: &[usize], row: &[Cell]) -> (usize, bool) {
        if self.rows == 0 {
            self.width = row.len();
        }
        let next = self.rows;
        self.cells.extend_from_slice(row);
        let (cells, width) = (&self.cells, self.width);
        let members = |n: u32| Members {
            words,
            row: row_of(cells, width, n as usize),
            fields,
        };
        let new = u32::try_from(next).unwrap_or(u32::MAX);
        let n = self.index.find_or_add(&members(new), new, members) as usize;
        if n == next {
            self.rows = self.rows.saturating_add(1);
        } else {
            self.cells.truncate(next.saturating_mul(self.width));
        }
        (n, n == next)
    }
}

fn row_of(cells: &[Cell], width: usize, r: usize) -> &[Cell] {
    let from = r.saturating_mul(width);
    cells.get(from..from.saturating_add(width)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cell_gives_back_what_it_was_made_of() {
        let mut words = Words::default();
        let values = [
            V::Blank,
            V::Num(0.0),
            V::Num(-1.5),
            V::Num(f64::INFINITY),
            V::Num(f64::NEG_INFINITY),
            V::Num(f64::MIN_POSITIVE),
            V::Num(1.0e18),
            V::Whole(1_000_000_000_000_000_000),
            V::Whole(1_000_000_000_000_000_001),
            V::Whole(i64::MIN),
            V::Bool(true),
            V::Bool(false),
            V::Text(String::new()),
            V::Text("été".into()),
            V::Cur(12_345),
            V::Cur(10_000),
            V::Cur(-1),
            V::Cur(i64::MAX),
            V::Date(45_306.0),
            V::Date(-3.0),
            V::Date(45_306.604_166_7),
        ];
        let cells: Vec<Cell> = values.iter().map(|v| words.cell(v)).collect();
        for (v, c) in values.iter().zip(&cells) {
            assert_eq!(words.value(*c), *v);
            assert_eq!(words.cell(v), *c, "each is held once");
            let holds = match v {
                V::Blank => Holds::Nothing,
                V::Text(_) => Holds::Text,
                V::Bool(_) => Holds::Truth,
                V::Date(_) => Holds::Date,
                _ => Holds::Number,
            };
            assert_eq!(words.holds(*c), holds, "{v:?}");
        }
        // told apart as the model tells its values: a whole number and the double that holds it are one
        let texts = TextStorage::default();
        words.classify(&texts);
        for (a, x) in values.iter().zip(&cells) {
            for (b, y) in values.iter().zip(&cells) {
                let one = words.member(*x) == words.member(*y);
                assert_eq!(one, a.stored_key(&texts) == b.stored_key(&texts), "{a:?} {b:?}");
            }
        }
        // what another matrix held, here
        let mut here = Words::default();
        here.cell(&V::Text("a".into()));
        here.cell(&V::Whole(i64::MAX));
        let mut moved = cells.clone();
        here.take(&words, &mut moved);
        assert_eq!(moved.iter().map(|c| here.value(*c)).collect::<Vec<_>>(), values);
        let nan = words.cell(&V::Num(-f64::NAN));
        assert!(matches!(words.value(nan), V::Num(x) if x.is_nan()));
        assert!(!cells.contains(&nan));
    }

    #[test]
    fn ranks_follow_the_order_of_values() {
        let lang = TextOrder::default();
        let values = [
            V::Num(3.0),
            V::Text("b".into()),
            V::Blank,
            V::Num(-2.0),
            V::Text("B".into()),
            V::Bool(true),
            V::Num(0.0),
            V::Num(-0.0),
            V::Num(3.0),
            V::Num(f64::NAN),
            V::Text("a".into()),
            V::Bool(false),
            V::Whole(1_000_000_000_000_000_001),
            V::Whole(1_000_000_000_000_000_000),
            V::Num(1.0e18),
            V::Whole(-1_000_000_000_000_000_001),
            V::Num(-1.0e18),
            V::Cur(30_000),
            V::Cur(-20_001),
            V::Cur(i64::MAX),
            V::Cur(i64::MAX - 1),
            V::Date(2.5),
            V::Date(45_306.0),
        ];
        let mut words = Words::default();
        let cells: Vec<Cell> = values.iter().map(|v| words.cell(v)).collect();
        for blanks in [Blanks::Default, Blanks::First, Blanks::Last] {
            let ranks = words.ranks(&cells, lang, blanks);
            for (a, x) in values.iter().zip(&ranks) {
                for (b, y) in values.iter().zip(&ranks) {
                    assert_eq!(x.cmp(y), super::super::cmp_v(lang, a, b, blanks), "{a:?} {b:?}");
                }
            }
        }
    }

    #[test]
    fn rows_of_the_same_members_are_one() {
        let texts = TextStorage::default();
        let mut words = Words::default();
        let row = |words: &mut Words, t: &str, x: f64| vec![words.cell(&V::Text(t.into())), Cell::number(x)];
        let rows: Vec<Vec<Cell>> = [("a", 1.0), ("b", 2.0), ("a", 3.0), ("c", 4.0)]
            .iter()
            .map(|(t, x)| row(&mut words, t, *x))
            .collect();
        words.classify(&texts);
        let mut settled = Level::blank(4, 2);
        for (r, cells) in rows.iter().enumerate() {
            for (f, c) in cells.iter().enumerate() {
                settled.set(r, f, *c);
            }
        }
        assert_eq!(settled.settle(&words, &[0], 4), Some(vec![0, 1, 0, 2]));
        let mut added = Level::default();
        let places: Vec<usize> = rows.iter().map(|r| added.add(&words, &[0], r).0).collect();
        assert_eq!(places, [0, 1, 0, 2]);
        for level in [&settled, &added] {
            assert_eq!(level.len(), 3);
            assert_eq!(level.row(2), rows[3]);
            assert_eq!(level.find(&words, &[0], &rows[2]), Some(0));
            let other = row(&mut words.clone(), "d", 1.0);
            assert_eq!(level.find(&words, &[0], &other), None);
        }
    }
}
