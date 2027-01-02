//! The rows a statement over a database file has to hold (a side of a join, a sort, a window, `DISTINCT`), column by
//! column: eight bytes a value and its text once, where a row of [`Val`]s takes 48 bytes a value and an allocation
//! (docs/formats/local-sql.md, *Evaluation and limits*). What goes in comes out the same, each value's type with it.
//!
//! Role: store row sql

use std::cmp::Ordering;
use std::collections::HashMap;
use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hash, Hasher};
use std::rc::Rc;

use super::Dialect;
use super::collate::Coll;
use super::val::{self, IntTy, VRes, Val};
use crate::m::cols::{NONE, span, text_at};

/// From this many different texts on, a column whose texts are mostly different no longer looks for those it has.
const DIFFERENT: usize = if cfg!(test) { 4 } else { 4096 };

/// What the bits of a value are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// An integer of 64 bits at most, its type, and whether it is a literal.
    Int(IntTy, bool),
    /// A decimal's unscaled value, of 64 bits at most, and its scale.
    Dec(u8),
    Real,
    Float,
    Bool,
    Date,
    Time,
    Ts,
    TsTz,
    Text,
    /// A place among the values held as they are.
    Odd,
}

/// The texts of a column.
#[derive(Debug, Clone)]
enum Texts {
    /// Each different one once, a value's bits being its place.
    Few {
        held: Vec<Rc<str>>,
        places: Option<HashMap<Rc<str>, u32>>,
    },
    /// One after the other, a value's bits being its [`span`].
    Many(String),
}

/// The values of a column.
#[derive(Debug, Clone)]
pub(crate) struct Column {
    len: usize,
    /// Empty while every value is NULL.
    bits: Vec<u64>,
    /// Each value's kind, 0 for NULL, else its place in `kinds` and one; empty while all have the kind `tag`.
    tags: Vec<u8>,
    tag: u8,
    kinds: Vec<Kind>,
    texts: Texts,
    /// How many texts were written.
    written: usize,
    odd: Vec<Val>,
}

impl Default for Column {
    fn default() -> Self {
        Self {
            len: 0,
            bits: Vec::new(),
            tags: Vec::new(),
            tag: 0,
            kinds: Vec::new(),
            texts: Texts::Few {
                held: Vec::new(),
                places: None,
            },
            written: 0,
            odd: Vec::new(),
        }
    }
}

/// A value's kind and bits; `None` for a text, and for what has no bits of its own.
fn packed(v: &Val) -> Option<(Kind, u64)> {
    let whole = |x: i128| i64::try_from(x).ok().map(|x| x as u64);
    Some(match v {
        Val::Int(i, ty, literal) => (Kind::Int(*ty, *literal), whole(*i)?),
        Val::Dec(x, s) => (Kind::Dec(*s), whole(*x)?),
        Val::Real(x) => (Kind::Real, x.to_bits()),
        Val::Float(x) => (Kind::Float, u64::from(x.to_bits())),
        Val::Bool(b) => (Kind::Bool, u64::from(*b)),
        Val::Date(d) => (Kind::Date, i64::from(*d) as u64),
        Val::Time(t) => (Kind::Time, *t as u64),
        Val::Ts(t) => (Kind::Ts, *t as u64),
        Val::TsTz(t) => (Kind::TsTz, *t as u64),
        Val::Null | Val::Text(_) | Val::Blob(_) | Val::Interval(_) | Val::Other(..) => return None,
    })
}

impl Column {
    pub fn push(&mut self, v: &Val) {
        match (v, packed(v)) {
            (Val::Null, _) => self.write(0, 0),
            (_, Some((kind, bits))) => self.place(kind, bits, v),
            (Val::Text(t), _) => self.push_text(t, Some(t)),
            _ => self.push_odd(v),
        }
    }

    fn push_odd(&mut self, v: &Val) {
        let at = self.odd.len() as u64;
        self.odd.push(v.clone());
        // (the kinds a value can have are fewer than a tag tells apart)
        let tag = self.tag_of(Kind::Odd).unwrap_or(0);
        self.write(tag, at);
    }

    fn place(&mut self, kind: Kind, bits: u64, v: &Val) {
        match self.tag_of(kind) {
            Some(tag) => self.write(tag, bits),
            None => self.push_odd(v),
        }
    }

    /// The tag of a kind, given one when it has none; the last one is kept for the values held as they are.
    fn tag_of(&mut self, kind: Kind) -> Option<u8> {
        if let Some(at) = self.kinds.iter().position(|k| *k == kind) {
            return u8::try_from(at + 1).ok();
        }
        let tag = u8::try_from(self.kinds.len() + 1).ok()?;
        if tag == u8::MAX && kind != Kind::Odd {
            return None;
        }
        self.kinds.push(kind);
        Some(tag)
    }

    fn write(&mut self, tag: u8, bits: u64) {
        if self.len == 0 {
            self.tag = tag;
        } else if self.tags.is_empty() && tag != self.tag {
            self.tags.resize(self.len, self.tag);
        }
        if !self.tags.is_empty() {
            self.tags.push(tag);
        }
        if !self.bits.is_empty() || tag != 0 {
            self.bits.resize(self.len, 0);
            self.bits.push(bits);
        }
        self.len += 1;
    }

    /// `shared`: the text as its value holds it.
    fn push_text(&mut self, t: &str, shared: Option<&Rc<str>>) {
        let own = || shared.map_or_else(|| Rc::from(t), Rc::clone);
        if let Texts::Few { held, .. } = &self.texts
            && held.len() >= DIFFERENT
            && held.len().saturating_mul(2) > self.written
        {
            self.spread();
        }
        self.written = self.written.saturating_add(1);
        let bits = match &mut self.texts {
            Texts::Few { held, places } => match places.as_ref().and_then(|p| p.get(t)) {
                Some(at) => Some(u64::from(*at)),
                None => u32::try_from(held.len()).ok().map(|at| {
                    let t = own();
                    held.push(Rc::clone(&t));
                    places.get_or_insert_default().insert(t, at);
                    u64::from(at)
                }),
            },
            Texts::Many(all) => span(all.len(), t.len()).inspect(|_| all.push_str(t)),
        };
        match bits.zip(self.tag_of(Kind::Text)) {
            Some((bits, tag)) => self.write(tag, bits),
            None => self.push_odd(&Val::Text(own())),
        }
    }

    /// Puts the texts one after the other; they stay as they are when one of them is too long for it.
    fn spread(&mut self) {
        let Texts::Few { held, .. } = &self.texts else {
            return;
        };
        let mut all = String::new();
        let mut spans = Vec::with_capacity(held.len());
        for t in held {
            let Some(s) = span(all.len(), t.len()) else {
                // (not tried again before twice as many were written)
                self.written = self.written.saturating_mul(2);
                return;
            };
            all.push_str(t);
            spans.push(s);
        }
        let text = self.kinds.iter().position(|k| *k == Kind::Text);
        let text = text.and_then(|at| u8::try_from(at + 1).ok());
        for (row, bits) in self.bits.iter_mut().enumerate() {
            if text == Some(self.tags.get(row).copied().unwrap_or(self.tag)) {
                *bits = spans.get(*bits as usize).copied().unwrap_or(0);
            }
        }
        self.texts = Texts::Many(all);
    }

    fn at(&self, row: usize) -> Option<(Kind, u64)> {
        let tag = self.tags.get(row).copied().unwrap_or(self.tag);
        let kind = self.kinds.get(usize::from(tag).checked_sub(1)?)?;
        Some((*kind, *self.bits.get(row)?))
    }

    fn held_text(&self, bits: u64) -> &str {
        match &self.texts {
            Texts::Few { held, .. } => held.get(bits as usize).map_or("", |t| t),
            Texts::Many(all) => text_at(all, bits),
        }
    }

    /// The text of a row; `None` when it holds another value.
    pub fn text(&self, row: usize) -> Option<&str> {
        match self.at(row)? {
            (Kind::Text, bits) => Some(self.held_text(bits)),
            _ => None,
        }
    }

    /// The value of a row; NULL past the last one.
    pub fn get(&self, row: usize) -> Val {
        let Some((kind, bits)) = self.at(row) else {
            return Val::Null;
        };
        match kind {
            Kind::Int(ty, literal) => Val::Int(i128::from(bits as i64), ty, literal),
            Kind::Dec(s) => Val::Dec(i128::from(bits as i64), s),
            Kind::Real => Val::Real(f64::from_bits(bits)),
            Kind::Float => Val::Float(f32::from_bits(bits as u32)),
            Kind::Bool => Val::Bool(bits != 0),
            Kind::Date => Val::Date(bits as i32),
            Kind::Time => Val::Time(bits as i64),
            Kind::Ts => Val::Ts(bits as i64),
            Kind::TsTz => Val::TsTz(bits as i64),
            Kind::Text => match &self.texts {
                Texts::Few { held, .. } => held.get(bits as usize).cloned().map_or(Val::Null, Val::Text),
                Texts::Many(all) => Val::Text(Rc::from(text_at(all, bits))),
            },
            Kind::Odd => self.odd.get(bits as usize).cloned().unwrap_or(Val::Null),
        }
    }

    fn push_row(&mut self, of: &Column, row: usize) {
        match of.at(row) {
            None => self.write(0, 0),
            Some((Kind::Text, bits)) => match &of.texts {
                Texts::Few { held, .. } => match held.get(bits as usize) {
                    Some(t) => self.push_text(t, Some(t)),
                    None => self.write(0, 0),
                },
                Texts::Many(all) => self.push_text(text_at(all, bits), None),
            },
            Some((Kind::Odd, _)) => self.push(&of.get(row)),
            Some((kind, bits)) => match self.tag_of(kind) {
                Some(tag) => self.write(tag, bits),
                None => self.push_odd(&of.get(row)),
            },
        }
    }

    fn append(&mut self, of: &Column) {
        (0..of.len).for_each(|row| self.push_row(of, row));
    }

    /// The values of these rows, in their order.
    pub fn pick(&self, rows: &[u32]) -> Column {
        let shared = match &self.texts {
            Texts::Few { held, .. } => held.len() <= rows.len(),
            Texts::Many(_) => false,
        };
        if !(self.odd.is_empty() && (self.written == 0 || shared)) {
            let mut out = Column::default();
            // (texts mostly different among all are so among these)
            if matches!(self.texts, Texts::Many(_)) && rows.len() >= DIFFERENT {
                out.texts = Texts::Many(String::new());
            }
            for row in rows {
                out.push_row(self, *row as usize);
            }
            return out;
        }
        let of = |row: &u32| *row as usize;
        let bits = |row: &u32| self.bits.get(of(row)).copied().unwrap_or(0);
        let tags = |row: &u32| self.tags.get(of(row)).copied().unwrap_or(0);
        Column {
            len: rows.len(),
            bits: match self.bits.is_empty() {
                true => Vec::new(),
                false => rows.iter().map(bits).collect(),
            },
            tags: match self.tags.is_empty() {
                true => Vec::new(),
                false => rows.iter().map(tags).collect(),
            },
            tag: self.tag,
            kinds: self.kinds.clone(),
            texts: self.texts.clone(),
            written: self.written.min(rows.len()),
            odd: Vec::new(),
        }
    }

    pub fn map(&self, mut f: impl FnMut(Val) -> Val) -> Column {
        let mut out = Column::default();
        (0..self.len).for_each(|row| out.push(&f(self.get(row))));
        out
    }

    /// The kinds some row has.
    fn met(&self) -> Vec<Kind> {
        if self.tags.is_empty() {
            let one = usize::from(self.tag).checked_sub(1).filter(|_| self.len > 0);
            return one.and_then(|k| self.kinds.get(k)).into_iter().copied().collect();
        }
        let mut met = [false; 256];
        self.tags.iter().for_each(|t| met[usize::from(*t)] = true);
        let kinds = self.kinds.iter().zip(met.iter().skip(1));
        kinds.filter_map(|(k, met)| met.then_some(*k)).collect()
    }

    /// A value of each kind the column holds, and each of those held as they are.
    pub fn samples(&self) -> Vec<Val> {
        let mut out = Vec::new();
        for kind in self.met() {
            out.push(match kind {
                Kind::Int(ty, literal) => Val::Int(0, ty, literal),
                Kind::Dec(s) => Val::Dec(0, s),
                Kind::Real => Val::Real(0.0),
                Kind::Float => Val::Float(0.0),
                Kind::Bool => Val::Bool(false),
                Kind::Date => Val::Date(0),
                Kind::Time => Val::Time(0),
                Kind::Ts => Val::Ts(0),
                Kind::TsTz => Val::TsTz(0),
                Kind::Text => Val::Text(Rc::from("")),
                Kind::Odd => {
                    out.extend(self.odd.iter().cloned());
                    continue;
                }
            });
        }
        out
    }

    /// The column with the type `ty` for each of its integers.
    pub fn of_int_type(&mut self, ty: IntTy) {
        let one = Kind::Int(ty, false);
        if self.met().iter().all(|k| *k == one) {
            return;
        }
        *self = self.map(|v| match v {
            Val::Int(n, ..) => Val::Int(n, ty, false),
            v => v,
        });
    }

    /// The order of two rows, NULLs where `nulls_first` puts them, and why two values have none: those follow their
    /// kinds, for an order must hold among all of them.
    fn compare(&self, a: usize, b: usize, by: &Placed, d: Dialect) -> (Ordering, Option<String>) {
        let (x, y) = match (self.at(a), self.at(b)) {
            (None, None) => return (Ordering::Equal, None),
            (None, Some(_)) => return (by.null, None),
            (Some(_), None) => return (by.null.reverse(), None),
            (Some(x), Some(y)) => (x, y),
        };
        let (o, why) = match (x.0, y.0) {
            (Kind::Text, Kind::Text) => {
                let same = matches!(self.texts, Texts::Few { .. }) && x.1 == y.1;
                let of = |bits| self.held_text(bits).as_bytes();
                (
                    if same {
                        Ordering::Equal
                    } else {
                        of(x.1).cmp(of(y.1))
                    },
                    None,
                )
            }
            (Kind::Real | Kind::Float | Kind::Odd, _) => ordered(&self.get(a), &self.get(b), d),
            (p, q) if p == q => ((x.1 as i64).cmp(&(y.1 as i64)), None),
            _ => ordered(&self.get(a), &self.get(b), d),
        };
        (if by.desc { o.reverse() } else { o }, why)
    }

    /// A number for each row that is smaller only where the row comes before, when the column's values are of one kind.
    fn leading(&self, by: &Placed) -> Option<impl Fn(usize) -> u64> {
        let met = self.met();
        let (kind, more) = met.split_first()?;
        if !more.is_empty() || *kind == Kind::Odd {
            return None;
        }
        let null = if by.null.is_lt() { 0 } else { u64::MAX };
        let desc = by.desc;
        let real = |x: f64| match x.to_bits() {
            _ if x.is_nan() => u64::MAX,
            _ if x == 0.0 => 1 << 63,
            bits if bits >> 63 == 0 => bits | 1 << 63,
            bits => !bits,
        };
        Some(move |row: usize| {
            let Some((kind, bits)) = self.at(row) else {
                return null;
            };
            let n = match kind {
                Kind::Text => {
                    let mut first = [0; 8];
                    let text = self.held_text(bits).as_bytes();
                    first.iter_mut().zip(text).for_each(|(to, b)| *to = *b);
                    u64::from_be_bytes(first)
                }
                Kind::Real => real(f64::from_bits(bits)),
                Kind::Float => real(f64::from(f32::from_bits(bits as u32))),
                _ => bits ^ 1 << 63,
            };
            if desc { !n } else { n }
        })
    }
}

/// The order of two values that are not NULL, and why they have none: then that of their kinds.
pub(super) fn ordered(x: &Val, y: &Val, d: Dialect) -> (Ordering, Option<String>) {
    match val::compare(x, y, d) {
        Ok(o) => (o, None),
        Err(why) => {
            // (numbers compare with each other)
            let kind = |v: &Val| match val::compare_class(v) {
                n @ 0..=0b111 => n.min(1),
                n => n,
            };
            (kind(x).cmp(&kind(y)), Some(why))
        }
    }
}

/// Where a sort puts the values of a key.
#[derive(Debug, Clone, Copy)]
pub(super) struct Placed {
    pub desc: bool,
    /// Where a NULL comes, next to a value.
    pub null: Ordering,
}

impl Placed {
    /// As `ORDER BY` says it, else as the dialect does: SQLite's NULLs are the smallest values, DuckDB's come last.
    pub fn of((desc, nulls_first): (bool, Option<bool>), d: Dialect) -> Self {
        let first = nulls_first.unwrap_or(d == Dialect::Sqlite && !desc);
        let null = if first { Ordering::Less } else { Ordering::Greater };
        Self { desc, null }
    }
}

/// The order of two rows by several columns.
pub(super) fn compare(
    keys: &[(&Column, Placed)],
    a: usize,
    b: usize,
    d: Dialect,
) -> (Ordering, Option<String>) {
    let mut first = None;
    for (column, by) in keys {
        let (o, why) = column.compare(a, b, by, d);
        first = first.or(why);
        if o.is_ne() {
            return (o, first);
        }
    }
    (Ordering::Equal, first)
}

/// Sorts `rows`, which are in their order, by the keys; equal ones keep it. An error when two values cannot be compared.
pub(super) fn sort(rows: &mut [u32], keys: &[(&Column, Placed)], d: Dialect) -> VRes<()> {
    let mut error = None;
    let mut by = |a: u32, b: u32| {
        let (o, why) = compare(keys, a as usize, b as usize, d);
        if let Some(why) = why {
            error.get_or_insert(why);
        }
        o.then(a.cmp(&b))
    };
    let first = keys.first().filter(|_| rows.len() > 32);
    if let Some(leading) = first.and_then(|(c, placed)| c.leading(placed)) {
        let mut led: Vec<(u64, u32)> = rows.iter().map(|r| (leading(*r as usize), *r)).collect();
        led.sort_unstable_by(|(x, a), (y, b)| x.cmp(y).then_with(|| by(*a, *b)));
        rows.iter_mut().zip(led).for_each(|(to, (_, r))| *to = r);
    } else {
        rows.sort_unstable_by(|a, b| by(*a, *b));
    }
    error.map_or(Ok(()), Err)
}

/// Rows, held by column.
#[derive(Debug, Clone, Default)]
pub(crate) struct Store {
    len: usize,
    cols: Vec<Column>,
}

impl Store {
    pub fn new(width: usize) -> Self {
        Self {
            len: 0,
            cols: vec![Column::default(); width],
        }
    }

    /// `rows` of `width` values.
    pub fn of(width: usize, rows: Vec<Vec<Val>>) -> Self {
        let mut out = Self::new(width);
        rows.iter().for_each(|r| out.push(r));
        out
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn width(&self) -> usize {
        self.cols.len()
    }

    /// Adds a row; a value it lacks is NULL.
    pub fn push(&mut self, row: &[Val]) {
        for (i, c) in self.cols.iter_mut().enumerate() {
            c.push(row.get(i).unwrap_or(&Val::Null));
        }
        self.len += 1;
    }

    pub fn append(&mut self, more: &Store) {
        for (c, of) in self.cols.iter_mut().zip(&more.cols) {
            c.append(of);
        }
        self.len = self.len.saturating_add(more.len);
    }

    pub fn get(&self, row: usize, column: usize) -> Val {
        self.cols.get(column).map_or(Val::Null, |c| c.get(row))
    }

    pub fn row(&self, row: usize) -> Vec<Val> {
        self.cols.iter().map(|c| c.get(row)).collect()
    }

    pub fn iter(&self) -> impl Iterator<Item = Vec<Val>> + '_ {
        (0..self.len).map(|row| self.row(row))
    }

    /// Writes the values of `columns` of a row to their places in `to`.
    pub fn load(&self, row: usize, columns: &[usize], to: &mut [Val]) {
        for c in columns {
            if let (Some(to), Some(column)) = (to.get_mut(*c), self.cols.get(*c)) {
                *to = column.get(row);
            }
        }
    }

    pub fn column(&self, i: usize) -> Option<&Column> {
        self.cols.get(i)
    }

    pub fn column_mut(&mut self, i: usize) -> Option<&mut Column> {
        self.cols.get_mut(i)
    }

    pub fn add_column(&mut self, column: Column) {
        self.cols.push(column);
    }

    /// The columns, each freed as it is used.
    pub fn into_columns(self) -> impl Iterator<Item = Column> {
        self.cols.into_iter()
    }

    /// The columns at these places, NULLs where there is none.
    pub fn placed(self, places: &[Option<usize>]) -> Self {
        let nulls = || Column {
            len: self.len,
            ..Column::default()
        };
        let of = |at: &Option<usize>| at.and_then(|at| self.cols.get(at).cloned()).unwrap_or_else(nulls);
        Self {
            len: self.len,
            cols: places.iter().map(of).collect(),
        }
    }

    /// Keeps these rows, in their order; a column at a time.
    pub fn keep(&mut self, rows: &[u32]) {
        for c in &mut self.cols {
            *c = c.pick(rows);
        }
        self.len = rows.len();
    }

    /// The rows of a part.
    pub fn part(&self, rows: std::ops::Range<usize>) -> Self {
        let rows: Vec<u32> = rows.take_while(|r| *r < self.len).map(|r| r as u32).collect();
        Self {
            len: rows.len(),
            cols: self.cols.iter().map(|c| c.pick(&rows)).collect(),
        }
    }
}

/// Where the rows of a hash are: a chain of them for each, their first ones in `heads`.
#[derive(Debug, Default)]
pub(super) struct Index {
    heads: Vec<u32>,
    /// The row after each in its chain, and its hash.
    rows: Vec<(u32, u32)>,
}

impl Index {
    /// An index for `rows` rows, which does not move them as they are added from the last one to the first: a chain
    /// then goes from its first row to its last.
    pub fn sized(rows: usize) -> Self {
        Self {
            heads: vec![NONE; rows.max(8).next_power_of_two()],
            rows: vec![(NONE, 0); rows],
        }
    }

    fn head(&self, hash: u32) -> usize {
        hash as usize & self.heads.len().wrapping_sub(1)
    }

    pub fn add(&mut self, row: u32, hash: u64) {
        let (at, hash) = (row as usize, hash as u32);
        if at >= self.rows.len() {
            self.rows.resize(at + 1, (NONE, 0));
            if self.rows.len() > self.heads.len() {
                self.grow();
            }
        }
        let head = self.head(hash);
        if let (Some(head), Some(to)) = (self.heads.get_mut(head), self.rows.get_mut(at)) {
            *to = (*head, hash);
            *head = row;
        }
    }

    fn grow(&mut self) {
        let old = std::mem::take(&mut self.heads);
        self.heads = vec![NONE; self.rows.len().max(8).next_power_of_two().saturating_mul(2)];
        // (the last row, not in a chain yet, is in none of the old ones)
        for first in old {
            let mut row = first;
            while let Some((next, hash)) = self.rows.get(row as usize).copied() {
                let head = self.head(hash);
                if let (Some(head), Some(to)) = (self.heads.get_mut(head), self.rows.get_mut(row as usize)) {
                    *to = (*head, hash);
                    *head = row;
                }
                row = next;
            }
        }
    }

    fn of_hash(&self, mut row: u32, hash: u32) -> Option<u32> {
        while let Some((next, h)) = self.rows.get(row as usize) {
            if *h == hash {
                return Some(row);
            }
            row = *next;
        }
        None
    }

    /// The first row of a hash.
    pub fn first(&self, hash: u64) -> Option<u32> {
        let hash = hash as u32;
        self.of_hash(*self.heads.get(self.head(hash))?, hash)
    }

    /// The row of the same hash after this one.
    pub fn after(&self, row: u32) -> Option<u32> {
        let (next, hash) = self.rows.get(row as usize)?;
        self.of_hash(*next, *hash)
    }
}

/// Hashes values, alike where they compare equal.
#[derive(Debug, Default)]
pub(super) struct Hashes(RandomState);

impl Hashes {
    pub fn of<'v>(&self, values: impl Iterator<Item = &'v Val>, d: Dialect) -> VRes<u64> {
        let mut h = self.0.build_hasher();
        for v in values {
            match v {
                Val::Text(t) => t.hash(&mut h),
                v => val::key(v, d)?.hash(&mut h),
            }
        }
        Ok(h.finish())
    }
}

/// The different rows of a [`Store`], by the values of its first columns.
#[derive(Debug)]
pub(super) struct Different {
    index: Index,
    hashes: Hashes,
    colls: Vec<Coll>,
    d: Dialect,
}

impl Different {
    /// `colls`: how each column's texts compare.
    pub fn new(colls: Vec<Coll>, d: Dialect) -> Self {
        Self {
            index: Index::default(),
            hashes: Hashes::default(),
            colls,
            d,
        }
    }

    /// The row among those added whose values are equal to these, else the hash to [`Self::add`] theirs with.
    pub fn find(&self, rows: &Store, values: &[Val]) -> VRes<Result<u32, u64>> {
        let binary = self.colls.iter().all(|c| *c == Coll::Binary);
        let folded: Vec<Val>;
        let values = match binary {
            true => values,
            false => {
                let pairs = values.iter().zip(&self.colls);
                folded = pairs.map(|(v, c)| c.fold(v.clone())).collect();
                &folded
            }
        };
        let hash = self.hashes.of(values.iter(), self.d)?;
        let mut row = self.index.first(hash);
        while let Some(r) = row {
            if self.equal(rows, r as usize, values)? {
                return Ok(Ok(r));
            }
            row = self.index.after(r);
        }
        Ok(Err(hash))
    }

    fn equal(&self, rows: &Store, row: usize, values: &[Val]) -> VRes<bool> {
        for ((column, v), coll) in rows.cols.iter().zip(values).zip(&self.colls) {
            let same = match (column.text(row), v, coll) {
                (Some(a), Val::Text(b), Coll::Binary) => *a == **b,
                (Some(_), v, Coll::Binary) if !matches!(v, Val::Text(_)) => false,
                _ => val::key(&coll.fold(column.get(row)), self.d)? == val::key(v, self.d)?,
            };
            if !same {
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub fn add(&mut self, row: usize, hash: u64) {
        // (rows are capped far below what 32 bits number: `Cx::rows`)
        if let Ok(row) = u32::try_from(row) {
            self.index.add(row, hash);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A value of each kind, those at the ends of 64 bits and past them, many texts and few.
    fn values() -> Vec<Val> {
        let int = |n: i128, ty| Val::Int(n, ty, false);
        let mut out = vec![
            Val::Null,
            int(1, IntTy::I8),
            Val::Int(1, IntTy::I32, true),
            int(i128::from(i64::MIN), IntTy::I64),
            int(i128::MAX, IntTy::I128),
            Val::Dec(-1250, 2),
            Val::Dec(i128::MIN, 38),
            Val::Real(-0.0),
            Val::Real(f64::NAN),
            Val::Float(1.5),
            Val::Bool(true),
            Val::Date(-1),
            Val::Time(5),
            Val::Ts(i64::MAX),
            Val::TsTz(-7),
            Val::Blob(Rc::from([1u8, 2].as_slice())),
            Val::Interval([1, 2, 3]),
        ];
        out.extend((0..20).map(|i| Val::Text(Rc::from(format!("é {}", i % 13)))));
        out
    }

    #[test]
    fn what_is_held_comes_out_the_same() {
        let values = values();
        let mut rows = Store::new(2);
        for (i, v) in values.iter().enumerate() {
            // the second column begins with NULLs and holds texts alone
            let text = values.get(i + 17).cloned().unwrap_or(Val::Null);
            rows.push(&[v.clone(), if i < 3 { Val::Null } else { text }]);
        }
        let wanted: Vec<String> = rows.iter().map(|r| format!("{r:?}")).collect();
        for (i, (v, held)) in values.iter().zip(&wanted).enumerate() {
            assert!(held.starts_with(&format!("[{v:?}, ")), "{i}: {held}");
        }
        let order: Vec<u32> = (0..values.len() as u32).rev().collect();
        for picked in [order.clone(), order.iter().copied().step_by(7).collect()] {
            let mut kept = rows.clone();
            kept.keep(&picked);
            let kept: Vec<String> = kept.iter().map(|r| format!("{r:?}")).collect();
            let wanted: Vec<String> = picked.iter().map(|r| wanted[*r as usize].clone()).collect();
            assert_eq!(kept, wanted);
        }
        let mut twice = rows.part(0..5);
        twice.append(&rows.part(5..values.len()));
        let twice: Vec<String> = twice.iter().map(|r| format!("{r:?}")).collect();
        assert_eq!(twice, wanted);
    }

    /// The number a sort begins with never says other than the comparison of the values.
    #[test]
    fn what_a_sort_begins_with_is_the_order_of_the_values() {
        let reals = [
            f64::NEG_INFINITY,
            -2.5,
            -0.0,
            0.0,
            1e-300,
            3.0,
            f64::INFINITY,
            f64::NAN,
        ];
        let ints = [i64::MIN, -1, 0, 1, i64::MAX].map(|n| val::Val::Int(n.into(), IntTy::I64, false));
        let texts = ["", "a", "a\0", "abcdefgh", "abcdefghi", "b", "é"].map(|t| Val::Text(Rc::from(t)));
        let dates = [-3, 0, 9].map(Val::Date);
        for mut of in [
            reals.map(Val::Real).to_vec(),
            reals.map(|x| Val::Float(x as f32)).to_vec(),
            ints.to_vec(),
            texts.to_vec(),
            dates.to_vec(),
        ] {
            of.push(Val::Null);
            let mut column = Column::default();
            of.iter().for_each(|v| column.push(v));
            for (desc, nulls) in [
                (false, None),
                (true, None),
                (false, Some(true)),
                (true, Some(false)),
            ] {
                let by = Placed::of((desc, nulls), Dialect::Duckdb);
                let leading = column.leading(&by).unwrap();
                for a in 0..of.len() {
                    for b in 0..of.len() {
                        let (o, why) = column.compare(a, b, &by, Dialect::Duckdb);
                        assert!(why.is_none());
                        let first = leading(a).cmp(&leading(b));
                        assert!(first.is_eq() || first == o, "{:?} {:?} {by:?}", of[a], of[b]);
                    }
                }
            }
        }
    }
}
