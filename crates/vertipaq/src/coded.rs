//! A column held as its distinct values and one code per row (G50), in as few bits as the codes need
//! ([`Codes`]): what a load builds while it reads a table, so that a table of many rows never
//! needs one [`CellValue`] per cell (24 bytes and its text) before it is encoded.

use bicraft_env::seams::Seam;
use std::hash::Hasher;
use std::sync::{Arc, OnceLock};

use crate::codes::Codes;
use crate::column::CellValue;
use crate::distinct::Distinct;
use crate::numpool::{NumberKind, NumberPool};
use crate::system::TextStorage;
use crate::textpool::TextPool;
use crate::texts::TextRows;

/// The rows of one column: its distinct values in first-occurrence order and the code of each
/// row (an index into them; code 0 is blank). Values are kept exactly as given: reals by their
/// bits (−0 apart from +0, each NaN payload apart), text by its bytes, each [`CellValue`]
/// variant apart (an `Int(5)` is not a `Real(5.0)`), so [`CodedColumn::to_vec`] gives back the
/// values pushed. Every distinct value but the blank occurs in some row.
#[derive(Debug, Clone)]
pub struct CodedColumn {
    /// Distinct values, the first of them the blank. None at all while they are in `pool`.
    values: Distinct,
    /// The distinct values of a column of many texts, where they were read. Adding a value writes them out
    /// first ([`CodedColumn::write_out`]).
    pool: Option<Box<Pooled>>,
    /// Bytes of the texts among them.
    text: usize,
    codes: Codes,
    index: Index,
    numbers: Box<NumberIndex>,
    near: Box<NearIndex>,
    /// The storage [`CodedColumn::canonicalize`] made the texts canonical for; lost when a value
    /// is added ([`CodedColumn::insert`]).
    canonical: Option<TextStorage>,
}

/// The distinct values of a column taken apart ([`CodedColumn::into_parts`]).
#[derive(Debug, Clone)]
pub enum Parts {
    /// The blank's first.
    Cells(Vec<CellValue>),
    /// That of code `c` at place `c - 1`.
    Texts(Arc<TextPool>),
    Numbers(NumberPool),
}

/// The texts of a column, with the cells made for what reads them so ([`CodedColumn::distinct`]).
#[derive(Debug, Clone)]
struct Pooled {
    texts: Arc<TextPool>,
    cells: OnceLock<Vec<CellValue>>,
}

/// Distinct values by hash, in open addressing: a slot holds the high half of a value's hash (its
/// tag), which tells it from most others without reading them, and its code. The highest bits name
/// the slot a value is looked for first, so a larger table is filled in the order of the smaller
/// one ([`most_held`] says when). It holds the first `seen` values: those [`CodedColumn::extend_numbers`] adds wait until a
/// value is looked up here.
#[derive(Debug, Clone, Default)]
pub(crate) struct Index {
    seen: usize,
    held: usize,
    /// Tag and code, `NONE` for a free slot; a power of two of them.
    slots: Vec<(u32, u32)>,
}

const NONE: u32 = u32::MAX;

/// The slots from which an index takes more room than the processor's own caches: it then fills more of
/// them, a table of many such columns being mostly their indexes.
pub(crate) const LARGE: Seam = Seam::new(
    "vertipaq::coded::LARGE",
    if cfg!(test) { 1 << 11 } else { 1 << 16 },
)
.or(1 << 16);

/// The values `slots` slots hold before there are twice as many: half, or three quarters of a large table.
fn most_held(slots: usize) -> usize {
    if slots < LARGE.get() {
        slots / 2
    } else {
        slots / 4 * 3
    }
}

/// Makes room for one more value: twice as much as long as they are few, then a quarter more.
pub(crate) fn room_for_one<T>(values: &mut Vec<T>) {
    if values.len() == values.capacity() && values.len() >= LARGE.get() {
        values.reserve_exact(values.len() / 4);
    }
}

/// The part of a hash an [`Index`] keeps.
pub(crate) fn tag_of(hash: u64) -> u32 {
    (hash >> 32) as u32
}

impl Index {
    /// The slot where `tag` is looked for first.
    fn start(&self, tag: u32) -> usize {
        let bits = self.slots.len().trailing_zeros();
        (u64::from(tag) >> 32u32.saturating_sub(bits)) as usize
    }

    /// No value, with slots for `values`.
    pub(crate) fn with_room(values: usize) -> Self {
        let mut slots = 32usize;
        while most_held(slots) < values {
            slots = slots.saturating_mul(2);
        }
        Self {
            slots: vec![(0, NONE); slots],
            ..Self::default()
        }
    }

    /// The code in the first slot looked at, when it has the tag `tag`, else `NONE`.
    pub(crate) fn first(&self, tag: u32) -> u32 {
        match self.slots.get(self.start(tag)) {
            Some((t, code)) if *t == tag => *code,
            _ => NONE,
        }
    }

    /// The code of the value of tag `tag` that `same` says is the one looked for.
    #[inline]
    pub(crate) fn find(&self, tag: u32, same: impl Fn(u32) -> bool) -> Option<u32> {
        let last = self.slots.len().wrapping_sub(1);
        let mut at = self.start(tag);
        while let Some(&(t, code)) = self.slots.get(at) {
            if code == NONE {
                return None;
            }
            if t == tag && same(code) {
                return Some(code);
            }
            at = (at + 1) & last;
        }
        None
    }

    /// Adds a value it does not hold.
    pub(crate) fn add(&mut self, tag: u32, code: u32) {
        if self.held >= most_held(self.slots.len()) {
            let len = self.slots.len().saturating_mul(2).max(32);
            let old = std::mem::replace(&mut self.slots, vec![(0, NONE); len]);
            for (tag, code) in old.into_iter().filter(|(_, code)| *code != NONE) {
                self.put(tag, code);
            }
        }
        self.put(tag, code);
        self.held += 1;
        self.seen += 1;
    }

    /// Puts a value in the first free slot.
    fn put(&mut self, tag: u32, code: u32) {
        let last = self.slots.len().wrapping_sub(1);
        let mut at = self.start(tag);
        while let Some(slot) = self.slots.get_mut(at) {
            if slot.1 == NONE {
                *slot = (tag, code);
                return;
            }
            at = (at + 1) & last;
        }
    }

    fn heap_bytes(&self) -> usize {
        self.slots.capacity().saturating_mul(size_of::<(u32, u32)>())
    }
}

/// The codes of the distinct numbers of one kind by their bits, in open addressing: a number is
/// found where it is looked for, not by its hash and then its value, two places far apart in
/// memory once the values are many.
#[derive(Debug, Clone, Default)]
struct NumberIndex {
    /// [`number_of`]'s.
    kind: u64,
    /// The distinct values looked at so far.
    seen: usize,
    held: usize,
    /// The bits and code of each number, `NONE` for a free slot; a power of two of them
    /// ([`most_held`]).
    slots: Vec<Slot>,
    /// The column's distinct values are numbers of `kind`, each greater than those before it.
    rising: bool,
}

/// A number's bits, in halves (12 bytes a slot, not 16), and its code.
#[derive(Debug, Clone, Copy)]
struct Slot {
    low: u32,
    high: u32,
    code: u32,
}

impl Slot {
    const FREE: Slot = Slot {
        low: 0,
        high: 0,
        code: NONE,
    };

    fn new(bits: u64, code: u32) -> Slot {
        Slot {
            low: bits as u32,
            high: (bits >> 32) as u32,
            code,
        }
    }

    fn bits(self) -> u64 {
        u64::from(self.high) << 32 | u64::from(self.low)
    }
}

/// A number's bits, every one of them told by each of those given.
#[inline]
pub(crate) fn mixed(bits: u64) -> u64 {
    let mixed = u128::from(bits ^ 0x9e37_79b9_7f4a_7c15) * 0x517c_c1b7_2722_0a95_u128;
    (mixed >> 64) as u64 ^ mixed as u64
}

impl NumberIndex {
    /// Holds every number of `kind` among `values`.
    fn cover(&mut self, kind: u64, values: &Distinct) {
        if self.kind != kind {
            *self = NumberIndex {
                kind,
                ..NumberIndex::default()
            };
        }
        for (code, v) in (self.seen as u32..).zip(values.iter_from(self.seen)) {
            if let Some((k, bits)) = number_of(v)
                && k == kind
            {
                self.add(bits, code);
            }
        }
        self.seen = values.len();
    }

    /// The slot where `bits` is looked for first.
    fn start(&self, bits: u64) -> usize {
        mixed(bits) as usize & self.slots.len().wrapping_sub(1)
    }

    /// The code of `bits` when it is in the first slot looked at, else `NONE`.
    fn first(&self, bits: u64) -> u32 {
        match self.slots.get(self.start(bits)) {
            Some(slot) if slot.bits() == bits => slot.code,
            _ => NONE,
        }
    }

    fn find(&self, bits: u64) -> Option<u32> {
        let mut at = self.start(bits);
        while let Some(slot) = self.slots.get(at) {
            if slot.code == NONE {
                return None;
            }
            if slot.bits() == bits {
                return Some(slot.code);
            }
            at = (at + 1) & self.slots.len().wrapping_sub(1);
        }
        None
    }

    /// Adds `bits`, which it does not hold.
    fn add(&mut self, bits: u64, code: u32) {
        if self.held >= most_held(self.slots.len()) {
            let len = self.slots.len().saturating_mul(2).max(1024);
            let old = std::mem::replace(&mut self.slots, vec![Slot::FREE; len]);
            for slot in old.into_iter().filter(|slot| slot.code != NONE) {
                self.put(slot.bits(), slot.code);
            }
        }
        self.put(bits, code);
        self.held += 1;
    }

    /// Puts `bits` in the first free slot.
    fn put(&mut self, bits: u64, code: u32) {
        let last = self.slots.len().wrapping_sub(1);
        let mut at = self.start(bits);
        while let Some(slot) = self.slots.get_mut(at) {
            if slot.code == NONE {
                *slot = Slot::new(bits, code);
                return;
            }
            at = (at + 1) & last;
        }
    }
}

/// The codes of whole numbers near one another (keys, quantities), each at its own place: no hash, no other
/// number to compare it with, and less room than a [`NumberIndex`] takes.
#[derive(Debug, Clone, Default)]
struct NearIndex {
    /// [`number_of`]'s.
    kind: u64,
    /// The distinct values looked at so far.
    seen: usize,
    /// The number at the first place.
    least: i64,
    /// The code of each number from `least` on, `NONE` for one the column does not have.
    codes: Vec<u32>,
    /// The last numbers appended were looked for here.
    used: bool,
    /// The distinct values whose ends are known, whether they have a place here or not, and those ends: numbers too
    /// far apart are not gone through again for each chunk of rows.
    met: usize,
    ends: Option<(i64, i64)>,
}

/// The places a [`NearIndex`] has at most for each value and row to come, and in all.
const NEAR: usize = 16;
const MOST_NEAR: usize = 1 << 24;

impl NearIndex {
    /// Makes a place for every number from `least` to `most`, `rows` rows being looked for among them in a
    /// column of `values`; `false` when the numbers are too far apart.
    fn cover(&mut self, kind: u64, (least, most): (i64, i64), values: &Distinct, rows: usize) -> bool {
        if self.kind != kind {
            *self = NearIndex {
                kind,
                ..NearIndex::default()
            };
        }
        let places = |least: i64, most: i64| usize::try_from(most.abs_diff(least)).ok()?.checked_add(1);
        let room = values
            .len()
            .saturating_add(rows)
            .saturating_mul(NEAR)
            .min(MOST_NEAR);
        // the numbers of the column not looked at yet
        for v in values.iter_from(self.met) {
            if let Some((k, bits)) = number_of(v)
                && k == kind
            {
                let n = bits as i64;
                let (low, high) = self.ends.unwrap_or((n, n));
                self.ends = Some((low.min(n), high.max(n)));
            }
        }
        self.met = values.len();
        let (low, high) = self.ends.unwrap_or((least, most));
        let (mut from, mut to) = (least.min(low), most.max(high));
        let end = i64::try_from(self.codes.len())
            .ok()
            .and_then(|n| self.least.checked_add(n - 1));
        if let Some(end) = end.filter(|_| !self.codes.is_empty()) {
            (from, to) = (from.min(self.least), to.max(end));
        }
        let Some(all) = places(from, to).filter(|all| *all <= room.max(self.codes.len())) else {
            return false;
        };
        if all > self.codes.len() {
            // more than asked for, so that numbers that move on do not have the places made again each time
            let spare = (all / 2).min(room.saturating_sub(all));
            // (no place is past the greatest number)
            let spare = spare.min(usize::try_from(i64::MAX.abs_diff(to)).unwrap_or(usize::MAX));
            let mut codes = vec![NONE; all.saturating_add(spare)];
            let at = usize::try_from(self.least.abs_diff(from)).unwrap_or(0);
            if !self.codes.is_empty()
                && let Some(held) = codes.get_mut(at..at.saturating_add(self.codes.len()))
            {
                held.copy_from_slice(&self.codes);
            }
            (self.codes, self.least) = (codes, from);
        }
        for (code, v) in (self.seen as u32..).zip(values.iter_from(self.seen)) {
            if let Some((k, bits)) = number_of(v)
                && k == kind
                && let Some(slot) = self.place(bits as i64)
            {
                *slot = code;
            }
        }
        self.seen = values.len();
        true
    }

    #[inline]
    fn place(&mut self, n: i64) -> Option<&mut u32> {
        self.codes.get_mut(n.wrapping_sub(self.least) as u64 as usize)
    }
}

/// Rows of numbers of one kind ([`CodedColumn::extend_numbers`]).
#[derive(Debug, Clone, Copy)]
pub enum Numbers<'n> {
    Int(&'n [i64]),
    Decimal(&'n [i64]),
    Real(&'n [f64]),
    DateTime(&'n [f64]),
}

/// The rows of a column put after another at once ([`CodedColumn::append_numbers`]).
const ROWS: Seam = Seam::new("vertipaq::coded::ROWS", if cfg!(test) { 40 } else { 1 << 16 }).or(1 << 16);

/// The distinct values, the blank included, that are compared one after the other instead of looked up.
const FEW: Seam = Seam::new("vertipaq::coded::FEW", 5);

/// The rows [`CodedColumn::extend_numbers`] looks up at once.
const TOGETHER: usize = 64;

/// A [`CellValue`] whose text is borrowed.
#[derive(Debug, Clone, Copy)]
pub enum CellRef<'t> {
    Null,
    Int(i64),
    Real(f64),
    Text(&'t str),
    Bool(bool),
    DateTime(f64),
    Decimal(i64),
}

impl<'t> From<&'t CellValue> for CellRef<'t> {
    fn from(v: &'t CellValue) -> Self {
        match v {
            CellValue::Null => CellRef::Null,
            CellValue::Int(n) => CellRef::Int(*n),
            CellValue::Real(x) => CellRef::Real(*x),
            CellValue::Text(s) => CellRef::Text(s),
            CellValue::Bool(b) => CellRef::Bool(*b),
            CellValue::DateTime(x) => CellRef::DateTime(*x),
            CellValue::Decimal(n) => CellRef::Decimal(*n),
        }
    }
}

impl From<CellRef<'_>> for CellValue {
    fn from(v: CellRef<'_>) -> Self {
        match v {
            CellRef::Null => CellValue::Null,
            CellRef::Int(n) => CellValue::Int(n),
            CellRef::Real(x) => CellValue::Real(x),
            CellRef::Text(s) => CellValue::Text(s.to_string()),
            CellRef::Bool(b) => CellValue::Bool(b),
            CellRef::DateTime(x) => CellValue::DateTime(x),
            CellRef::Decimal(n) => CellValue::Decimal(n),
        }
    }
}

/// Consecutive rows of a column coded apart from the others, on any thread, their texts borrowed:
/// [`CodedColumn::append_block`] puts the blocks together in row order.
#[derive(Debug, Default)]
pub struct CodedBlock<'t> {
    /// The distinct values (none blank), with the tags of their hashes, in first-occurrence order.
    values: Vec<(u32, CellRef<'t>)>,
    /// Per row: 0 for a blank, else 1 + the value's place.
    codes: Vec<u32>,
    index: Index,
}

impl<'t> CodedBlock<'t> {
    pub fn with_capacity(rows: usize) -> Self {
        CodedBlock {
            codes: Vec::with_capacity(rows),
            ..CodedBlock::default()
        }
    }

    /// Appends a row.
    pub fn push(&mut self, v: CellRef<'t>) {
        if matches!(v, CellRef::Null) {
            self.codes.push(0);
            return;
        }
        let value = |code: u32| self.values.get((code as usize).wrapping_sub(1));
        // A run of equal values skips the index.
        if let Some(&code) = self.codes.last()
            && value(code).is_some_and(|(_, l)| same_ref(*l, v))
        {
            self.codes.push(code);
            return;
        }
        let tag = tag_of(hash_ref(v));
        let same = |at: u32| self.values.get(at as usize).is_some_and(|(_, x)| same_ref(*x, v));
        if let Some(place) = self.index.find(tag, same) {
            self.codes.push(place.saturating_add(1));
            return;
        }
        // a block's rows are far fewer than the codes there are
        let place = u32::try_from(self.values.len()).unwrap_or(NONE);
        self.index.add(tag, place);
        self.values.push((tag, v));
        self.codes.push(place.saturating_add(1));
    }

    /// Rows.
    pub fn len(&self) -> usize {
        self.codes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }
}

/// Most distinct values of one column: codes are 32-bit and `u32::MAX` ends a chain.
pub const MAX_CODED_DISTINCT: usize = (u32::MAX - 1) as usize;

impl Default for CodedColumn {
    fn default() -> Self {
        CodedColumn {
            values: Distinct::Cells(vec![CellValue::Null]),
            pool: None,
            text: 0,
            codes: Codes::default(),
            // the blank is never looked up
            index: Index {
                seen: 1,
                ..Index::default()
            },
            numbers: Box::default(),
            near: Box::default(),
            canonical: None,
        }
    }
}

impl PartialEq for CodedColumn {
    /// Equal rows (`CellValue` equality, row by row).
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}

impl PartialEq<Vec<CellValue>> for CodedColumn {
    fn eq(&self, other: &Vec<CellValue>) -> bool {
        self.len() == other.len() && self.iter().zip(other).all(|(a, b)| a == b)
    }
}

impl PartialEq<CodedColumn> for Vec<CellValue> {
    fn eq(&self, other: &CodedColumn) -> bool {
        other == self
    }
}

impl CodedColumn {
    /// An empty column with room for `rows` codes.
    pub fn with_capacity(rows: usize) -> Self {
        CodedColumn {
            codes: Codes::with_capacity(rows),
            ..CodedColumn::default()
        }
    }

    /// The codes of `values`, taking each distinct value once.
    pub fn from_values(values: Vec<CellValue>) -> Result<Self, crate::Error> {
        let mut c = CodedColumn::with_capacity(values.len());
        c.extend(values)?;
        Ok(c)
    }

    /// The codes of `values` (a slice), cloning each distinct value once.
    pub fn from_slice(values: &[CellValue]) -> Result<Self, crate::Error> {
        let mut c = CodedColumn::with_capacity(values.len());
        let mut last: Option<(&CellValue, u32)> = None;
        for v in values {
            let code = match last {
                Some((l, code)) if same(l, v) => code,
                _ => c.code_of_ref(v.into())?,
            };
            c.codes.push(code);
            last = Some((v, code));
        }
        Ok(c)
    }

    /// Appends a row.
    pub fn push(&mut self, v: CellValue) -> Result<(), crate::Error> {
        self.write_out();
        // A run of equal values (sorted or repeated data) skips the index.
        if let Some(code) = self.codes.last()
            && self
                .values
                .get(code as usize)
                .is_some_and(|l| same_ref(l, (&v).into()))
        {
            self.codes.push(code);
            return Ok(());
        }
        // so does a column of a few values: true and false, a state
        let few = self.values.len() <= FEW.get();
        if let Some(code) = few
            .then(|| self.values.iter_from(0).position(|x| same_ref(x, (&v).into())))
            .flatten()
        {
            self.codes.push(code as u32);
            return Ok(());
        }
        let code = match v {
            CellValue::Null => 0,
            v => {
                let tag = tag_of(hash_of(&v));
                match self.find(tag, (&v).into()) {
                    Some(code) => code,
                    None => self.insert(tag, v)?,
                }
            }
        };
        self.codes.push(code);
        Ok(())
    }

    /// Appends a text row given by reference: the text is copied only when the column does not
    /// hold it yet (the same column as pushing `CellValue::Text(t.to_string())`).
    pub fn push_str(&mut self, t: &str) -> Result<(), crate::Error> {
        self.write_out();
        let text = |v: Option<CellRef<'_>>| matches!(v, Some(CellRef::Text(s)) if same_text(s, t));
        if let Some(code) = self.codes.last()
            && text(self.values.get(code as usize))
        {
            self.codes.push(code);
            return Ok(());
        }
        let tag = text_tag(t.as_bytes());
        let code = match self.find(tag, CellRef::Text(t)) {
            Some(code) => code,
            None => self.insert(tag, CellValue::Text(t.to_string()))?,
        };
        self.codes.push(code);
        Ok(())
    }

    /// Appends the rows of `block`: the column pushing each of them makes.
    pub fn append_block(&mut self, block: &CodedBlock<'_>) -> Result<(), crate::Error> {
        self.write_out();
        let mut codes: Vec<u32> = Vec::with_capacity(block.values.len().saturating_add(1));
        codes.push(0);
        for (tag, v) in &block.values {
            codes.push(match self.find(*tag, *v) {
                Some(code) => code,
                None => self.insert(*tag, (*v).into())?,
            });
        }
        self.codes.extend_mapped(block.codes.iter().copied(), |c| {
            codes.get(c as usize).copied().unwrap_or(0)
        });
        Ok(())
    }

    /// Appends the rows of `rows`: the column pushing each of them makes.
    pub fn append_texts(&mut self, rows: &TextRows) -> Result<(), crate::Error> {
        let codes = self.codes_of_texts(rows)?;
        let of = |c: u32| codes.get(c as usize).copied().unwrap_or(0);
        self.codes.extend_mapped(rows.codes().iter().copied(), of);
        Ok(())
    }

    /// The code of each text kept in `rows`, after 0, the blank's: those not met yet are added, in their order.
    pub(crate) fn codes_of_texts(&mut self, rows: &TextRows) -> Result<Vec<u32>, crate::Error> {
        self.write_out();
        self.index_all();
        let tags = rows.tags();
        let mut codes: Vec<u32> = Vec::with_capacity(tags.len().saturating_add(1));
        codes.push(0);
        let mut near = [NONE; TOGETHER];
        for (block, tags) in tags.chunks(TOGETHER).enumerate() {
            let from = block.saturating_mul(TOGETHER);
            // the slots, then the values they name, then their texts: reads that do not wait for one
            // another, which the processor makes at the same time
            for (code, tag) in near.iter_mut().zip(tags) {
                *code = self.index.first(*tag);
            }
            for (i, code) in near.iter_mut().enumerate().take(tags.len()) {
                let t = rows.text(from.saturating_add(i)).unwrap_or_default().as_bytes();
                let held = match self.values.get(*code as usize) {
                    Some(CellRef::Text(held)) => held.as_bytes(),
                    _ => &[],
                };
                if held.len() != t.len() || held.last() != t.last() {
                    *code = NONE;
                }
            }
            for (i, (near, tag)) in near.iter().zip(tags).enumerate() {
                let t = rows.text(from.saturating_add(i)).unwrap_or_default();
                let held = self.values.get(*near as usize);
                let code = if matches!(held, Some(CellRef::Text(held)) if same_text(held, t)) {
                    *near
                } else if let Some(code) = self.find(*tag, CellRef::Text(t)) {
                    code
                } else {
                    self.insert(*tag, CellValue::Text(t.to_string()))?
                };
                codes.push(code);
            }
        }
        Ok(codes)
    }

    /// Appends every row of `values`.
    pub fn extend(&mut self, values: impl IntoIterator<Item = CellValue>) -> Result<(), crate::Error> {
        for v in values {
            self.push(v)?;
        }
        Ok(())
    }

    /// Appends rows of numbers, those `blank` flags (none when it is empty) as blanks: the column
    /// pushing each of them makes.
    pub fn extend_numbers(&mut self, values: Numbers<'_>, blank: &[bool]) -> Result<(), crate::Error> {
        self.write_out();
        match values {
            Numbers::Int(v) => self.extend_bits(v, blank, |n| n as u64, CellValue::Int),
            Numbers::Decimal(v) => self.extend_bits(v, blank, |n| n as u64, CellValue::Decimal),
            Numbers::Real(v) => self.extend_bits(v, blank, f64::to_bits, CellValue::Real),
            Numbers::DateTime(v) => self.extend_bits(v, blank, f64::to_bits, CellValue::DateTime),
        }
    }

    fn extend_bits<T: Copy + PartialOrd>(
        &mut self,
        values: &[T],
        blank: &[bool],
        bits: impl Fn(T) -> u64,
        cell: impl Fn(T) -> CellValue,
    ) -> Result<(), crate::Error> {
        let kind = values.first().and_then(|v| number_of((&cell(*v)).into()));
        let Some((kind, _)) = kind else {
            return Ok(());
        };
        let done = self.extend_rising(values, blank, kind, &bits, &cell)?;
        let values = values.get(done..).unwrap_or_default();
        let blank = blank.get(done..).unwrap_or_default();
        if values.is_empty() {
            return Ok(());
        }
        if self.extend_near(values, blank, kind, &bits, &cell)? {
            return Ok(());
        }
        self.numbers.cover(kind, &self.values);
        let mut found = [NONE; TOGETHER];
        let mut codes = [0u32; TOGETHER];
        for (block, rows) in values.chunks(TOGETHER).enumerate() {
            // reads that do not wait for one another: the processor makes them at the same time
            for (code, v) in found.iter_mut().zip(rows) {
                *code = self.numbers.first(bits(*v));
            }
            let blank = blank.get(block.saturating_mul(TOGETHER)..).unwrap_or_default();
            for (row, ((v, first), slot)) in rows.iter().zip(&found).zip(&mut codes).enumerate() {
                *slot = if blank.get(row).copied().unwrap_or(false) {
                    0
                } else if *first != NONE {
                    *first
                } else if let Some(code) = self.numbers.find(bits(*v)) {
                    code
                } else {
                    let code = self.add(cell(*v))?;
                    self.numbers.add(bits(*v), code);
                    code
                };
            }
            self.codes
                .extend_from_slice(codes.get(..rows.len()).unwrap_or_default());
        }
        self.numbers.seen = self.values.len();
        Ok(())
    }

    /// Appends rows of whole numbers near one another ([`NearIndex`]); `false` when they are not, and none is
    /// appended.
    fn extend_near<T: Copy>(
        &mut self,
        values: &[T],
        blank: &[bool],
        kind: u64,
        bits: &impl Fn(T) -> u64,
        cell: &impl Fn(T) -> CellValue,
    ) -> Result<bool, crate::Error> {
        self.near.used = false;
        // integers and fixed decimals
        if !matches!(kind, INT | DECIMAL) {
            return Ok(false);
        }
        let ends = |(least, most): (i64, i64), n: i64| (least.min(n), most.max(n));
        let none = (i64::MAX, i64::MIN);
        let span = if blank.is_empty() {
            values.iter().fold(none, |span, v| ends(span, bits(*v) as i64))
        } else {
            let held = values.iter().zip(blank).filter(|(_, blank)| !**blank);
            held.fold(none, |span, (v, _)| ends(span, bits(*v) as i64))
        };
        if span.0 > span.1 || !self.near.cover(kind, span, &self.values, values.len()) {
            return Ok(false);
        }
        let mut codes = [0u32; 256];
        for (block, rows) in values.chunks(codes.len()).enumerate() {
            let blank = blank.get(block.saturating_mul(256)..).unwrap_or_default();
            // most often every number is there already: found first with nothing decided row by row
            let mut new = false;
            let (held, least) = (&self.near.codes, self.near.least);
            for (v, slot) in rows.iter().zip(&mut codes) {
                let place = (bits(*v) as i64).wrapping_sub(least) as u64;
                *slot = held.get(place as usize).copied().unwrap_or(NONE);
            }
            for (blank, slot) in blank.iter().zip(&mut codes) {
                *slot = if *blank { 0 } else { *slot };
            }
            let found = codes.get_mut(..rows.len()).unwrap_or_default();
            for code in found.iter() {
                new |= *code == NONE;
            }
            if !new {
                self.codes.extend_from_slice(found);
                continue;
            }
            for (row, (v, slot)) in rows.iter().zip(&mut codes).enumerate() {
                if blank.get(row).copied().unwrap_or(false) {
                    *slot = 0;
                    continue;
                }
                let place = self.near.place(bits(*v) as i64);
                *slot = match place.map(|code| *code) {
                    Some(code) if code != NONE => code,
                    _ => {
                        let code = self.add(cell(*v))?;
                        if let Some(place) = self.near.place(bits(*v) as i64) {
                            *place = code;
                        }
                        code
                    }
                };
            }
            self.codes
                .extend_from_slice(codes.get(..rows.len()).unwrap_or_default());
        }
        self.near.seen = self.values.len();
        // (the new ones are between the ends of these rows: none is looked at again)
        self.near.met = self.near.seen;
        let ends = self.near.ends.unwrap_or(span);
        self.near.ends = Some((ends.0.min(span.0), ends.1.max(span.1)));
        self.near.used = true;
        Ok(true)
    }

    /// Whether whole numbers of `kind`, `rows` of them between `ends`, are near enough to be found each at its
    /// place ([`NearIndex`]): the places are then made for all of them.
    pub(crate) fn nears(&mut self, kind: u64, ends: (i64, i64), rows: usize) -> bool {
        self.write_out();
        matches!(kind, INT | DECIMAL) && self.near.cover(kind, ends, &self.values, rows)
    }

    /// Whether the last rows were numbers near one another, found with no index larger than they are.
    pub(crate) fn is_near(&self) -> bool {
        self.near.used
    }

    /// Appends rows of numbers while each is a blank, the number before it, or greater than every one
    /// before it, which needs no looking for: keys and moments that grow. Gives how many rows; the
    /// numbers are put in the index when one is first looked for.
    fn extend_rising<T: Copy + PartialOrd>(
        &mut self,
        values: &[T],
        blank: &[bool],
        kind: u64,
        bits: &impl Fn(T) -> u64,
        cell: &impl Fn(T) -> CellValue,
    ) -> Result<usize, crate::Error> {
        if self.values.len() == 1 {
            *self.numbers = NumberIndex {
                kind,
                rising: true,
                ..NumberIndex::default()
            };
        }
        if !self.numbers.rising || self.numbers.kind != kind {
            return Ok(0);
        }
        // the last number of the column, as one of `values` once one was met
        let mut top: Option<T> = None;
        let mut code = u32::try_from(self.values.len() - 1).unwrap_or(NONE);
        for (row, v) in values.iter().enumerate() {
            if blank.get(row).copied().unwrap_or(false) {
                self.codes.push(0);
                continue;
            }
            let last = self.values.last();
            let again = match top {
                Some(top) => bits(top) == bits(*v),
                None => last.is_some_and(|last| same_ref(last, (&cell(*v)).into())),
            };
            if !again {
                let greater = match top {
                    Some(top) => *v > top,
                    None => last.is_none_or(|last| is_greater((&cell(*v)).into(), last)),
                };
                if !greater {
                    return Ok(row);
                }
                code = self.add(cell(*v))?;
                self.numbers.rising = true;
            }
            top = Some(*v);
            self.codes.push(code);
        }
        Ok(values.len())
    }

    /// Puts in the index the distinct values not there yet.
    fn index_all(&mut self) {
        for v in self.values.iter_from(self.index.seen) {
            let code = u32::try_from(self.index.seen).unwrap_or(NONE);
            self.index.add(tag_of(hash_ref(v)), code);
        }
    }

    /// Adds to `out` the code of each of `values`, numbers of one kind, those the column does not have added.
    pub(crate) fn codes_of(&mut self, values: &crate::Rows, out: &mut Vec<u32>) -> Result<(), crate::Error> {
        // (looked up as rows are, which it has none of meanwhile)
        let rows = std::mem::take(&mut self.codes);
        let done = values.append_to(self);
        let codes = std::mem::replace(&mut self.codes, rows);
        out.extend(codes.iter());
        done
    }

    /// The code of `v`, added if the column does not have it.
    pub(crate) fn code_of_ref(&mut self, v: CellRef<'_>) -> Result<u32, crate::Error> {
        self.write_out();
        if matches!(v, CellRef::Null) {
            return Ok(0);
        }
        let tag = tag_of(hash_ref(v));
        match self.find(tag, v) {
            Some(code) => Ok(code),
            None => self.insert(tag, v.into()),
        }
    }

    fn find(&mut self, tag: u32, v: CellRef<'_>) -> Option<u32> {
        self.index_all();
        let same = |x: CellRef<'_>| same_ref(x, v);
        self.index
            .find(tag, |at| self.values.get(at as usize).is_some_and(same))
    }

    /// Adds a distinct value to the values and the index, which holds all the others.
    fn insert(&mut self, tag: u32, v: CellValue) -> Result<u32, crate::Error> {
        let code = self.add(v)?;
        self.index.add(tag, code);
        Ok(code)
    }

    /// Adds a distinct value, not in the index yet.
    fn add(&mut self, v: CellValue) -> Result<u32, crate::Error> {
        if self.values.len() > MAX_CODED_DISTINCT {
            return Err(too_many());
        }
        let code = u32::try_from(self.values.len())
            .map_err(|_| crate::Error::LimitExceeded("too many distinct values".into()))?;
        if let CellValue::Text(s) = &v {
            self.text = self.text.saturating_add(s.capacity());
        }
        self.values.push(v);
        self.canonical = None;
        self.numbers.rising = false;
        Ok(code)
    }

    /// Makes ready for `more` numbers of `kind`, numbered elsewhere, after the distinct values; the indexes are
    /// made again if a value is looked for. The pool to add them to; `None` when the column holds other values
    /// too, or few: they are added one by one ([`CodedColumn::add_numbered`]).
    pub(crate) fn renumbered(
        &mut self,
        kind: u64,
        more: usize,
    ) -> Result<Option<&mut NumberPool>, crate::Error> {
        self.write_out();
        if self.values.len().saturating_add(more) > MAX_CODED_DISTINCT.saturating_add(1) {
            return Err(too_many());
        }
        self.forget_indexes();
        self.numbers.rising = false;
        if more > 0 {
            self.canonical = None;
        }
        Ok(NumberKind::told(kind).and_then(|kind| self.values.numbers_for(kind, more)))
    }

    /// Adds a distinct number the column does not have.
    pub(crate) fn add_numbered(&mut self, v: CellValue) {
        self.values.push(v);
    }

    /// Appends rows by their codes, each of a value the column has.
    pub(crate) fn add_codes(&mut self, codes: &[u32]) {
        self.codes.extend_from_slice(codes);
    }

    /// See [`Codes::hold_loose`].
    pub(crate) fn hold_loose(&mut self, rows: usize) -> bool {
        self.codes.hold_loose(rows)
    }

    /// Gives the column, which has its distinct values and no row, the codes of its rows ([`Codes::set`]).
    pub(crate) fn set_codes(
        &mut self,
        codes: Vec<u32>,
        loose: bool,
        run: crate::encode::Runner<'_>,
    ) -> Result<(), crate::Error> {
        self.codes.set(codes, self.distinct_len(), loose, run)
    }

    /// [`CodedColumn::add_codes`] of `blocks`, one after the other, on the threads of `run`.
    pub(crate) fn add_code_blocks(
        &mut self,
        blocks: &[Vec<u32>],
        run: crate::encode::Runner<'_>,
    ) -> Result<(), crate::Error> {
        self.codes.extend_from_blocks(blocks, self.distinct_len(), run)
    }

    /// The codes of the rows, which are then to be given again: each distinct value is one of some row's.
    pub(crate) fn take_codes(&mut self) -> Codes {
        std::mem::take(&mut self.codes)
    }

    /// Appends rows whose texts come after `held` others: 0 for a blank, else 1 + the place among them.
    pub(crate) fn add_codes_from(&mut self, codes: &[u32], held: u32) {
        let of = |code: u32| if code == 0 { 0 } else { code.saturating_add(held) };
        let mut room = [0u32; 256];
        for rows in codes.chunks(room.len()) {
            let now = room.get_mut(..rows.len()).unwrap_or_default();
            now.iter_mut()
                .zip(rows)
                .for_each(|(slot, code)| *slot = of(*code));
            self.codes.extend_from_slice(now);
        }
    }

    /// Appends the rows of `part`, whose texts come after `held` others.
    pub(crate) fn add_part(&mut self, part: &CodedColumn, held: u32) {
        let of = |code: u32| if code == 0 { 0 } else { code.saturating_add(held) };
        self.codes.extend_mapped(part.codes.iter(), of);
    }

    /// Whether every distinct value but the blank is a text.
    pub(crate) fn is_of_texts(&self) -> bool {
        let texts = |v: CellRef<'_>| matches!(v, CellRef::Text(_));
        self.pool.is_some() || self.values.iter_from(1).all(texts)
    }

    /// Whether every distinct value is a number of `kind` ([`number_of`]) greater than those before it.
    pub(crate) fn is_rising(&self, kind: u64) -> bool {
        self.values.len() == 1 || (self.numbers.rising && self.numbers.kind == kind)
    }

    /// The distinct values taken out to be put back as a pool of texts ([`CodedColumn::set_pool`]): those
    /// after the blank, with the tag of each; `None` when some value is no text.
    pub(crate) fn take_pool(&mut self) -> Option<(TextPool, Option<Vec<Vec<u32>>>)> {
        if let Some(pool) = self.pool.take() {
            return Some((Arc::unwrap_or_clone(pool.texts), None));
        }
        let Distinct::Cells(cells) = &self.values else {
            return None;
        };
        let (pool, tags) = TextPool::of_cells(cells.get(1..)?)?;
        self.values = Distinct::Cells(Vec::new());
        Some((pool, Some(tags)))
    }

    /// Makes `pool` the distinct values, those there were first.
    pub(crate) fn set_pool(&mut self, pool: TextPool) {
        self.forget_indexes();
        self.numbers.rising = false;
        self.canonical = None;
        self.values = Distinct::Cells(Vec::new());
        self.text = pool.text_bytes();
        self.pool = Some(Box::new(Pooled {
            texts: Arc::new(pool),
            cells: OnceLock::new(),
        }));
    }

    /// Makes the distinct values cells, to add one: the texts of a pool are copied out of it.
    fn write_out(&mut self) {
        if let Some(pool) = self.pool.take() {
            let texts = pool.texts;
            self.values = Distinct::Cells(pool.cells.into_inner().unwrap_or_else(|| texts.cells()));
            self.forget_indexes();
        }
    }

    /// The distinct texts where they were read, that of code `c` at place `c - 1`; `None` when the distinct
    /// values are held as cells.
    pub fn pool(&self) -> Option<&Arc<TextPool>> {
        self.pool.as_ref().map(|p| &p.texts)
    }

    /// The distinct numbers of a column of many of one kind, that of code `c` at place `c - 1`; `None` when the
    /// distinct values are held another way.
    pub fn numbers(&self) -> Option<&NumberPool> {
        match &self.values {
            Distinct::Numbers(p) => Some(&p.numbers),
            Distinct::Cells(_) => None,
        }
    }

    /// Makes the numbers of a column of many of one kind ([`CodedColumn::numbers`]) those of `kind`, each where it is:
    /// the column that mapping each of them makes. `false`, and nothing is changed, where one of them is no such number,
    /// two of them would be one, or the values are held another way.
    pub fn turn_into(&mut self, kind: NumberKind) -> bool {
        let done = self.values.turn_into(kind);
        if done {
            self.forget_indexes();
            *self.numbers = NumberIndex::default();
        }
        done
    }

    /// How many [`CodedColumn::distinct`] values there are, none written out.
    pub fn distinct_len(&self) -> usize {
        match &self.pool {
            Some(p) => p.texts.len().saturating_add(1),
            None => self.values.len(),
        }
    }

    /// The distinct values by code, the blank's first, none written out.
    pub fn values(&self) -> impl Iterator<Item = CellRef<'_>> + '_ {
        (0..self.distinct_len()).filter_map(|code| self.value(u32::try_from(code).ok()?))
    }

    /// The distinct value of `code`, not written out.
    #[inline]
    pub fn value(&self, code: u32) -> Option<CellRef<'_>> {
        match &self.pool {
            Some(p) => match code.checked_sub(1) {
                Some(place) => p.texts.get(place as usize).map(CellRef::Text),
                None => Some(CellRef::Null),
            },
            None => self.values.get(code as usize),
        }
    }

    /// Rows.
    pub fn len(&self) -> usize {
        self.codes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.codes.is_empty()
    }

    /// The value of row `row`.
    pub fn get(&self, row: usize) -> Option<&CellValue> {
        self.codes.get(row).and_then(|c| self.distinct().get(c as usize))
    }

    /// The values row by row.
    pub fn iter(&self) -> impl Iterator<Item = &CellValue> + '_ {
        let values = self.distinct();
        self.codes
            .iter()
            .map(|c| values.get(c as usize).unwrap_or(&CellValue::Null))
    }

    /// The values row by row, as one `CellValue` each.
    pub fn to_vec(&self) -> Vec<CellValue> {
        self.iter().cloned().collect()
    }

    /// Distinct values in first-occurrence order; index 0 is blank (whether or not a row is). Those of a
    /// [`CodedColumn::pool`] or of [`CodedColumn::numbers`] are written out, all of them, and kept: [`CodedColumn::value`] and
    /// [`CodedColumn::distinct_len`] do not.
    pub fn distinct(&self) -> &[CellValue] {
        match &self.pool {
            Some(p) => p.cells.get_or_init(|| p.texts.cells()),
            None => self.values.cells(),
        }
    }

    /// Its distinct values, moved out of it in the form it holds them, and the code of each row.
    pub fn into_parts(self) -> (Parts, Codes) {
        let values = match (self.pool, self.values) {
            (Some(pool), _) => Parts::Texts(pool.texts),
            (None, Distinct::Numbers(p)) => Parts::Numbers(p.numbers),
            (None, Distinct::Cells(cells)) => Parts::Cells(cells),
        };
        (values, self.codes)
    }

    /// The column of these distinct values and the code of each of its rows: what [`CodedColumn::into_parts`] gave. A
    /// code without a value is an error.
    pub fn of_parts(values: Parts, codes: Vec<u32>) -> Result<Self, crate::Error> {
        let mut column = match values {
            Parts::Cells(cells) => {
                let mut cells = cells.into_iter();
                if !matches!(cells.next(), None | Some(CellValue::Null)) {
                    return Err(crate::Error::LimitExceeded(
                        "a first value that is no blank".into(),
                    ));
                }
                return Self::from_codes(cells.collect(), codes);
            }
            Parts::Texts(texts) => {
                let mut column = CodedColumn::default();
                column.set_pool(Arc::unwrap_or_clone(texts));
                column
            }
            Parts::Numbers(numbers) => CodedColumn {
                values: Distinct::from(numbers),
                ..CodedColumn::default()
            },
        };
        let most = codes.iter().fold(0, |most, code| most.max(*code));
        if most as usize >= column.distinct_len() {
            return Err(crate::Error::LimitExceeded("a code out of range".into()));
        }
        column.codes = Codes::of_flat(codes);
        Ok(column)
    }

    /// The code of each row (an index into [`CodedColumn::distinct`]).
    pub fn codes(&self) -> &Codes {
        &self.codes
    }

    /// The first row holding code `code`.
    pub fn first_row(&self, code: u32) -> Option<usize> {
        self.codes.iter().position(|c| c == code)
    }

    /// Appends the rows of `other`.
    pub fn append(&mut self, other: &CodedColumn) -> Result<(), crate::Error> {
        let mut remap: Vec<u32> = vec![NONE; other.distinct_len()];
        for c in &other.codes {
            let Some(slot) = remap.get_mut(c as usize) else {
                return Err(crate::Error::LimitExceeded("a code out of range".into()));
            };
            if *slot == NONE {
                let v = other
                    .value(c)
                    .ok_or_else(|| crate::Error::LimitExceeded("a code out of range".into()))?;
                *slot = self.code_of_ref(v)?;
            }
            self.codes.push(*slot);
        }
        Ok(())
    }

    /// [`CodedColumn::append`] of a column that is not kept: its values are moved.
    pub fn append_owned(&mut self, other: CodedColumn) -> Result<(), crate::Error> {
        if self.is_empty() && self.distinct_len() == 1 {
            *self = other;
            return Ok(());
        }
        if let Some(numbers) = other.numbers() {
            return self.append_numbers(numbers, &other.codes);
        }
        let mut other = other;
        other.write_out();
        self.write_out();
        let CodedColumn { values, codes, .. } = other;
        let Distinct::Cells(cells) = values else {
            return Ok(());
        };
        // the values are in the order the rows first have them, and some row has each: their codes here are given
        // in that order, then those of the rows, all at once (the blank has the code 0 in every column)
        let mut places: Vec<u32> = Vec::with_capacity(cells.len());
        places.push(0);
        for v in cells.into_iter().skip(1) {
            let tag = tag_of(hash_of(&v));
            places.push(match self.find(tag, (&v).into()) {
                Some(code) => code,
                None => self.insert(tag, v)?,
            });
        }
        self.codes.extend_placed(&codes, &places);
        Ok(())
    }

    /// Appends rows by their codes among `numbers`, 0 for a blank: the column pushing each of them makes.
    fn append_numbers(&mut self, numbers: &NumberPool, codes: &Codes) -> Result<(), crate::Error> {
        fn rows<T: Default>(of: &NumberPool, codes: &[u32], read: impl Fn([u8; 8]) -> T) -> Vec<T> {
            let at = |c: &u32| of.numbers().get((*c as usize).checked_sub(1)?);
            let number = |c: &u32| at(c).map_or_else(T::default, |bytes| read(*bytes));
            codes.iter().map(number).collect()
        }
        let (mut from, mut some) = (0usize, vec![0u32; ROWS.get()]);
        while from < codes.len() {
            some.truncate(codes.len().saturating_sub(from));
            codes.copy_to(from, &mut some);
            from = from.saturating_add(some.len());
            let blank: Vec<bool> = match some.contains(&0) {
                true => some.iter().map(|c| *c == 0).collect(),
                false => Vec::new(),
            };
            let whole = || rows(numbers, &some, i64::from_le_bytes);
            let double = || rows(numbers, &some, f64::from_le_bytes);
            match numbers.kind() {
                NumberKind::Int => self.extend_numbers(Numbers::Int(&whole()), &blank)?,
                NumberKind::Decimal => self.extend_numbers(Numbers::Decimal(&whole()), &blank)?,
                NumberKind::Real => self.extend_numbers(Numbers::Real(&double()), &blank)?,
                NumberKind::DateTime => self.extend_numbers(Numbers::DateTime(&double()), &blank)?,
            }
        }
        Ok(())
    }

    /// Appends rows given by their codes into `entries` (a dictionary), `None` for a blank row.
    /// Each entry is looked up once, when a row first uses it, and moved in: an entry no row
    /// uses is not kept, and equal entries become one code, so the column is the one pushing
    /// each row's entry makes.
    pub fn extend_dictionary(
        &mut self,
        mut entries: Vec<CellValue>,
        codes: impl IntoIterator<Item = Option<u32>>,
    ) -> Result<(), crate::Error> {
        self.write_out();
        let mut remap: Vec<u32> = vec![NONE; entries.len()];
        for c in codes {
            let code = match c {
                None => 0,
                Some(c) => {
                    let Some(slot) = remap.get_mut(c as usize) else {
                        return Err(crate::Error::LimitExceeded("a code out of range".into()));
                    };
                    if *slot == NONE {
                        let v = entries
                            .get_mut(c as usize)
                            .map(|v| std::mem::replace(v, CellValue::Null))
                            .unwrap_or(CellValue::Null);
                        *slot = match v {
                            CellValue::Null => 0,
                            v => {
                                let tag = tag_of(hash_of(&v));
                                match self.find(tag, (&v).into()) {
                                    Some(code) => code,
                                    None => self.insert(tag, v)?,
                                }
                            }
                        };
                    }
                    *slot
                }
            };
            self.codes.push(code);
        }
        Ok(())
    }

    /// The column of rows given by their codes: 0 for a blank row, else one more than the place of its
    /// value in `entries`, which are in the order the rows first use them (other codes are an
    /// error), then any no row uses (not kept). The codes are kept as they are unless two entries
    /// are equal or one is blank.
    pub fn from_codes(entries: Vec<CellValue>, mut codes: Vec<u32>) -> Result<Self, crate::Error> {
        let mut most = 0u32;
        for block in codes.chunks(256) {
            // most blocks have no new code
            if block.iter().fold(0, |most, code| most.max(*code)) <= most {
                continue;
            }
            for &code in block {
                if code > most {
                    if Some(code) != most.checked_add(1) {
                        return Err(crate::Error::LimitExceeded("a code out of order".into()));
                    }
                    most = code;
                }
            }
        }
        if most as usize > entries.len() {
            return Err(crate::Error::LimitExceeded("a code out of range".into()));
        }
        let mut column = CodedColumn::default();
        let mut places: Vec<u32> = Vec::with_capacity(entries.len().saturating_add(1));
        places.push(0);
        for v in entries.into_iter().take(most as usize) {
            places.push(match v {
                CellValue::Null => 0,
                v => {
                    let tag = tag_of(hash_of(&v));
                    match column.find(tag, (&v).into()) {
                        Some(code) => code,
                        None => column.insert(tag, v)?,
                    }
                }
            });
        }
        if column.values.len() < places.len() {
            for code in &mut codes {
                *code = places.get(*code as usize).copied().unwrap_or(0);
            }
        }
        // (they are mapped onto those of a longer column, most often, and let go of)
        column.codes = Codes::of_flat(codes);
        Ok(column)
    }

    /// Rows `start..end`, as a column of their own (its distinct values those of these rows).
    pub fn range(&self, start: usize, end: usize) -> Option<CodedColumn> {
        let rows = self.codes.range(start, end)?;
        // (the values are told apart already: each takes the next code when a row first has it)
        let mut places: Vec<u32> = vec![NONE; self.distinct_len()];
        if let Some(blank) = places.first_mut() {
            *blank = 0;
        }
        let mut met: Vec<u32> = Vec::new();
        let mut codes = Codes::with_capacity(rows.len());
        for c in rows {
            let slot = places.get_mut(c as usize)?;
            if *slot == NONE {
                met.push(c);
                *slot = u32::try_from(met.len()).ok()?;
            }
            codes.push(*slot);
        }
        let mut out = CodedColumn::default();
        if let Some(numbers) = self.numbers() {
            let number = |c: &u32| numbers.numbers().get((*c as usize).checked_sub(1)?).copied();
            let some = met.iter().map(number).collect::<Option<Vec<_>>>()?;
            out.values = Distinct::from(NumberPool::of_bytes(numbers.kind(), some));
        } else if let Some(pool) = self.pool().filter(|_| met.len() > crate::growing::MANY.get()) {
            out.set_pool(pool.some(met.iter().map(|c| (*c as usize).saturating_sub(1)))?);
        } else {
            for c in met {
                let v = CellValue::from(self.value(c)?);
                if let CellValue::Text(s) = &v {
                    out.text = out.text.saturating_add(s.capacity());
                }
                out.add_numbered(v);
            }
        }
        out.codes = codes;
        Some(out)
    }

    /// The column with each distinct value replaced through `f` (given the distinct values in
    /// first-occurrence order, it returns as many): row `i` becomes `f`'s value for its code.
    /// Equal results are merged into one code. A per-row mapping that depends only on the value
    /// and on which values came first (text canonicalized to its first spelling) is the same as
    /// mapping every row.
    pub fn map_distinct(
        &self,
        f: impl FnOnce(&[CellValue]) -> Vec<CellValue>,
    ) -> Result<CodedColumn, crate::Error> {
        self.with_values(&f(self.distinct()))
    }

    /// [`CodedColumn::map_distinct`] to `mapped`.
    fn with_values(&self, mapped: &[CellValue]) -> Result<CodedColumn, crate::Error> {
        if mapped.len() != self.distinct_len() {
            return Err(crate::Error::LimitExceeded(
                "a mapping of distinct values changed their count".into(),
            ));
        }
        let mut out = CodedColumn::with_capacity(self.codes.len());
        let mut remap: Vec<u32> = vec![NONE; mapped.len()];
        for c in &self.codes {
            let slot = remap
                .get_mut(c as usize)
                .ok_or_else(|| crate::Error::LimitExceeded("a code out of range".into()))?;
            if *slot == NONE {
                let v = mapped
                    .get(c as usize)
                    .ok_or_else(|| crate::Error::LimitExceeded("a code out of range".into()))?;
                *slot = out.code_of_ref(v.into())?;
            }
            out.codes.push(*slot);
        }
        Ok(out)
    }

    /// The column with its texts as `storage` stores them ([`TextStorage::canonicalize`] of its
    /// distinct values), marked so: done once, however many stages ask for it
    /// ([`CodedColumn::is_canonical`]). A column already in that form is kept, not copied.
    pub fn canonicalize(self, storage: &TextStorage) -> Result<CodedColumn, crate::Error> {
        if self.is_canonical(storage) {
            return Ok(self);
        }
        let changed = match self.pool() {
            Some(pool) => storage.changed_pool(pool),
            // no text but maybe an empty one, which is stored as it is
            None if self.text == 0 => None,
            None => storage.changed(self.values.cells()),
        };
        let mut out = match changed {
            None => self,
            Some(values) => self.with_values(&values)?,
        };
        out.canonical = Some(*storage);
        Ok(out)
    }

    /// Whether [`CodedColumn::canonicalize`] made the texts canonical for `storage` (or for one
    /// that asks for more) and no value was added since. Never true of values only read or pushed,
    /// whatever they hold.
    pub fn is_canonical(&self, storage: &TextStorage) -> bool {
        self.canonical.is_some_and(|c| c.covers(storage))
    }

    /// Bytes of the texts of its distinct values.
    pub fn text_bytes(&self) -> usize {
        self.text
    }

    /// Bytes its texts take: those of a pool with what is held beside them, and written out too if they were.
    fn texts_bytes(&self) -> usize {
        let Some(pool) = &self.pool else {
            return self.text;
        };
        let cells = pool.cells.get().map_or(0, |cells| {
            let each = cells.capacity().saturating_mul(size_of::<CellValue>());
            each.saturating_add(self.text)
        });
        pool.texts.heap_bytes().saturating_add(cells)
    }

    /// Bytes its distinct values take, about, without what they are looked for in.
    pub fn values_bytes(&self) -> usize {
        self.values.heap_bytes().saturating_add(self.texts_bytes())
    }

    /// Bytes this column holds in memory, about (codes, values, their text, the index).
    pub fn heap_bytes(&self) -> usize {
        self.codes
            .bytes()
            .saturating_add(self.values_bytes())
            .saturating_add(self.index.heap_bytes())
            .saturating_add(self.numbers.slots.capacity().saturating_mul(size_of::<Slot>()))
            .saturating_add(self.near.codes.capacity().saturating_mul(4))
    }

    /// Frees spare capacity once the column is complete.
    pub fn shrink_to_fit(&mut self) {
        self.codes.shrink_to_fit();
        self.values.shrink_to_fit();
        self.forget_indexes();
    }

    /// The indexes are made again if more values come.
    fn forget_indexes(&mut self) {
        *self.numbers = NumberIndex {
            kind: self.numbers.kind,
            rising: self.numbers.rising,
            ..NumberIndex::default()
        };
        self.index = Index {
            seen: 1,
            ..Index::default()
        };
        *self.near = NearIndex::default();
    }
}

fn too_many() -> crate::Error {
    crate::Error::LimitExceeded(format!(
        "more than {MAX_CODED_DISTINCT} distinct values in one column"
    ))
}

/// The kind and bits of a number ([`number_of`]).
pub(crate) fn bits_and_kind(v: &CellValue) -> Option<(u64, u64)> {
    number_of(v.into())
}

/// Exactly the same value (reals by bits).
fn same(a: &CellValue, b: &CellValue) -> bool {
    same_ref(a.into(), b.into())
}

/// Equal texts. Two empty ones are not compared as bytes: an empty `String` points nowhere, and a `memcmp`
/// made of masked loads (glibc's with AVX-512) takes a hundred times longer over such an address.
#[inline]
pub(crate) fn same_text(a: &str, b: &str) -> bool {
    a.len() == b.len() && (a.is_empty() || a == b)
}

fn same_ref(a: CellRef<'_>, b: CellRef<'_>) -> bool {
    match (a, b) {
        (CellRef::Null, CellRef::Null) => true,
        (CellRef::Int(x), CellRef::Int(y)) | (CellRef::Decimal(x), CellRef::Decimal(y)) => x == y,
        (CellRef::Real(x), CellRef::Real(y)) | (CellRef::DateTime(x), CellRef::DateTime(y)) => {
            x.to_bits() == y.to_bits()
        }
        (CellRef::Text(x), CellRef::Text(y)) => same_text(x, y),
        (CellRef::Bool(x), CellRef::Bool(y)) => x == y,
        _ => false,
    }
}

fn hash_of(v: &CellValue) -> u64 {
    hash_ref(v.into())
}

/// Whether number `a` is greater than `b`, a number of its kind; any number is greater than a blank.
fn is_greater(a: CellRef<'_>, b: CellRef<'_>) -> bool {
    match (a, b) {
        (CellRef::Int(x), CellRef::Int(y)) | (CellRef::Decimal(x), CellRef::Decimal(y)) => x > y,
        (CellRef::Real(x), CellRef::Real(y)) | (CellRef::DateTime(x), CellRef::DateTime(y)) => x > y,
        (_, CellRef::Null) => true,
        _ => false,
    }
}

/// The kinds [`number_of`] tells of numbers.
pub(crate) const INT: u64 = 1;
pub(crate) const REAL: u64 = 2;
pub(crate) const DATE_TIME: u64 = 5;
pub(crate) const DECIMAL: u64 = 6;

/// The kind and bits of a value of fixed size: two values are the same when both are.
pub(crate) fn number_of(v: CellRef<'_>) -> Option<(u64, u64)> {
    Some(match v {
        CellRef::Null | CellRef::Text(_) => return None,
        CellRef::Int(n) => (INT, n as u64),
        CellRef::Real(x) => (REAL, x.to_bits()),
        CellRef::Bool(b) => (4, u64::from(b)),
        CellRef::DateTime(x) => (DATE_TIME, x.to_bits()),
        CellRef::Decimal(n) => (DECIMAL, n as u64),
    })
}

fn hash_ref(v: CellRef<'_>) -> u64 {
    let Some((kind, bits)) = number_of(v) else {
        if let CellRef::Text(s) = v {
            return hash_folded(s.as_bytes());
        }
        let mut h = Fx(0);
        h.add(0);
        return h.finish();
    };
    let mut h = Fx(0);
    h.add(kind);
    h.add(bits);
    h.finish()
}

/// The bytes of `w` from A to Z made small letters, the others as they are.
#[inline]
pub fn ascii_lowered(w: u64) -> u64 {
    const LOW: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x80 * LOW;
    // (without a carry from one byte into the next)
    let low = w & !HIGH;
    let from_a = low.wrapping_add((0x80 - 0x41) * LOW);
    let past_z = low.wrapping_add((0x80 - 0x5b) * LOW);
    w | ((from_a & !past_z & !w & HIGH) >> 2)
}

/// The tag by which a text is looked up: the same for texts that differ by the case of ASCII letters alone,
/// so that texts of different tags are known to be different values of a column (en-US).
pub fn text_tag(text: &[u8]) -> u32 {
    tag_of(hash_folded(text))
}

/// Some character of a text is no ASCII one ([`text_marks`]).
pub(crate) const BEYOND_ASCII: u8 = 1;
/// A character below the space, one that starts as U+FFFE and U+FFFF do, or a space at the end: the text may lose it when it is
/// stored.
pub(crate) const MAY_LOSE: u8 = 2;

/// Bytes that are not UTF-8.
pub(crate) const NOT_UTF8: u8 = 4;

/// What the bytes of a text say of it, for [`TextRows::of_pages`]: some of these three, or none.
pub fn text_marks(text: &[u8]) -> u8 {
    crate::utf8::page_marks(text, text.last() == Some(&b' '))
}

/// [`hash_of`] of a text value: [`hash_text`] of its bytes but for the case of ASCII letters.
#[inline]
pub(crate) fn hash_folded(b: &[u8]) -> u64 {
    hash_words(b, without_case)
}

const EACH: u64 = 0x0101_0101_0101_0101;

/// `w` with one bit less in the bytes that may be letters: the same for a capital and its small letter, and
/// for few other bytes (`_` and U+007F), which only have the same tag then.
#[inline]
fn without_case(w: u64) -> u64 {
    w | (w & (0x40 * EACH)) >> 1
}

/// Whether two texts are the same but for the case of ASCII letters.
pub(crate) fn same_folded(a: &[u8], b: &[u8]) -> bool {
    a.eq_ignore_ascii_case(b)
}

/// The hash of the bytes of a text.
#[inline]
pub(crate) fn hash_text(b: &[u8]) -> u64 {
    hash_words(b, |w| w)
}

/// A hash of the words of a text, `of` each, two at a time: the last ones from its end, over some of those
/// before them. How many there are takes few branches: texts of a column differ in length, which no processor
/// can predict.
#[inline]
fn hash_words(b: &[u8], of: impl Fn(u64) -> u64) -> u64 {
    const FIRST: u64 = 0x9e37_79b9_7f4a_7c15;
    const SECOND: u64 = 0x517c_c1b7_2722_0a95;
    let two = |h: u64, first: u64, second: u64| {
        let both = u128::from(of(first) ^ h) * u128::from(of(second) ^ SECOND);
        (both >> 64) as u64 ^ both as u64
    };
    let h = (b.len() as u64 ^ FIRST).wrapping_mul(FIRST);
    let word = |b: &[u8; 8]| u64::from_le_bytes(*b);
    if let Some(end) = b.last_chunk::<16>() {
        let before = b.get(..b.len() - 1).unwrap_or_default().as_chunks::<16>().0;
        return before.iter().chain([end]).fold(h, |h, words| {
            let [first, second] = words.as_chunks::<8>().0 else {
                return h;
            };
            two(h, word(first), word(second))
        });
    }
    if let (Some(first), Some(last)) = (b.first_chunk::<8>(), b.last_chunk::<8>()) {
        return two(h, word(first), word(last));
    }
    let only = match (b.first_chunk::<4>(), b.last_chunk::<4>()) {
        (Some(first), Some(last)) => {
            u64::from(u32::from_le_bytes(*first)) | u64::from(u32::from_le_bytes(*last)) << 32
        }
        // fewer than four bytes
        _ => b.iter().fold(0, |w, c| w << 8 | u64::from(*c)),
    };
    two(h, only, only)
}

/// A small multiplicative hash (the values are ours, not an attacker's choice of collisions
/// beyond a slower chain).
struct Fx(u64);

impl Fx {
    #[inline]
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
    }

    fn finish(self) -> u64 {
        // its high bits, those a table uses, are those every bit went into
        self.0
    }
}

/// The hasher of keys that are already hashes.
#[derive(Default)]
pub(crate) struct Prehashed(u64);

impl Hasher for Prehashed {
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(*b);
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = n;
    }

    fn finish(&self) -> u64 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_come_back_exactly() {
        let nan = f64::from_bits(0x7ff8_0000_0000_0001);
        let values = vec![
            CellValue::Real(0.0),
            CellValue::Real(-0.0),
            CellValue::Int(5),
            CellValue::Real(5.0),
            CellValue::Decimal(5),
            CellValue::DateTime(5.0),
            CellValue::Null,
            CellValue::Text("a".into()),
            CellValue::Text("A".into()),
            CellValue::Real(nan),
            CellValue::Real(f64::NAN),
            CellValue::Int(5),
            CellValue::Bool(true),
            CellValue::Text("a".into()),
        ];
        let c = CodedColumn::from_values(values.clone()).unwrap();
        let back = c.to_vec();
        assert_eq!(back.len(), values.len());
        for (a, b) in back.iter().zip(&values) {
            match (a, b) {
                (CellValue::Real(x), CellValue::Real(y)) => assert_eq!(x.to_bits(), y.to_bits()),
                _ => assert_eq!(a, b),
            }
        }
        // −0 and +0, the two NaNs and every variant of 5 are apart; "a" and Int(5) repeat
        assert_eq!(c.distinct().len(), 1 + 11);
        assert_eq!(CodedColumn::from_slice(&values).unwrap().codes(), c.codes());
    }

    /// Blocks coded apart and put together are the column their rows make one by one: the same
    /// distinct values in the same order, the same codes.
    #[test]
    fn blocks_put_together_are_the_rows_pushed() {
        let texts = ["", "a", "A", "b", "a longer text", "a longer texT", "é"];
        let mut rng = 0x9E37_79B9_7F4A_7C15u64;
        let mut next = |n: u64| {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng % n
        };
        for rows in [0usize, 1, 40, 500] {
            let values: Vec<CellValue> = (0..rows)
                .map(|_| {
                    let n = next(5) as i64 - 2;
                    match next(9) {
                        0 => CellValue::Null,
                        1 => CellValue::Int(n),
                        2 => CellValue::Real(n as f64 * -0.0),
                        3 => CellValue::Decimal(n),
                        4 => CellValue::DateTime(n as f64),
                        5 => CellValue::Bool(n > 0),
                        _ => CellValue::Text(texts[next(7) as usize].into()),
                    }
                })
                .collect();
            let whole = CodedColumn::from_values(values.clone()).unwrap();
            for size in [1usize, 7, 600] {
                let mut out = CodedColumn::default();
                for part in values.chunks(size) {
                    let mut b = CodedBlock::with_capacity(part.len());
                    part.iter().for_each(|v| b.push(v.into()));
                    assert_eq!(b.len(), part.len());
                    out.append_block(&b).unwrap();
                }
                assert_eq!(out.codes(), whole.codes());
                let bits = |c: &CodedColumn| format!("{:?}", c.distinct());
                assert_eq!(bits(&out), bits(&whole));
                // the index is whole: a value pushed next is found
                for v in &values {
                    out.push(v.clone()).unwrap();
                }
                assert_eq!(out.distinct().len(), whole.distinct().len());
            }
        }
    }

    #[test]
    fn ranges_and_mappings_recode_in_first_occurrence_order() {
        let t = |s: &str| CellValue::Text(s.into());
        let c =
            CodedColumn::from_values(vec![t("x"), t("a"), t("A"), CellValue::Null, t("a"), t("b")]).unwrap();
        let r = c.range(2, 6).unwrap();
        assert_eq!(r.to_vec(), vec![t("A"), CellValue::Null, t("a"), t("b")]);
        assert_eq!(r.distinct().len(), 4);
        assert!(c.range(4, 7).is_none());
        let mut joined = c.range(0, 2).unwrap();
        joined.append(&c.range(2, 6).unwrap()).unwrap();
        assert_eq!(joined.codes(), c.codes());
        assert_eq!(joined.distinct(), c.distinct());
        let lower = c
            .map_distinct(|d| {
                d.iter()
                    .map(|v| match v {
                        CellValue::Text(s) => CellValue::Text(s.to_lowercase()),
                        v => v.clone(),
                    })
                    .collect()
            })
            .unwrap();
        assert_eq!(
            lower.to_vec(),
            vec![t("x"), t("a"), t("a"), CellValue::Null, t("a"), t("b")]
        );
        assert_eq!(lower.distinct().len(), 4);
        assert_eq!(lower.codes().to_vec(), [1, 2, 2, 0, 2, 3]);
    }

    #[test]
    fn the_texts_are_counted_once_however_they_come() {
        let mut c = CodedColumn::default();
        for v in ["ab", "cde", "ab"] {
            c.push(CellValue::Text(v.into())).unwrap();
        }
        c.push_str("cde").unwrap();
        c.push(CellValue::Int(7)).unwrap();
        assert_eq!(c.text_bytes(), 5);
        let mut other =
            CodedColumn::from_values(vec![CellValue::Text("fg".into()), CellValue::Null]).unwrap();
        other.append(&c).unwrap();
        assert_eq!(other.text_bytes(), 7);
        assert_eq!(other.range(0, 2).unwrap().text_bytes(), 2);
    }

    #[test]
    fn text_pushed_by_reference_codes_as_text_pushed_by_value() {
        let rows = [
            "a",
            "b",
            "a",
            "a",
            "",
            "é",
            "b",
            "5",
            "abcdefghijklmnopq",
            "",
            "a",
        ];
        let mut by_value = CodedColumn::default();
        let mut mixed = CodedColumn::default();
        for (i, r) in rows.iter().enumerate() {
            by_value.push(CellValue::Text((*r).to_string())).unwrap();
            // every other row by reference, so both ways meet the same distinct values
            if i % 2 == 0 {
                mixed.push_str(r).unwrap();
            } else {
                mixed.push(CellValue::Text((*r).to_string())).unwrap();
            }
            if i == 4 {
                by_value.push(CellValue::Int(5)).unwrap();
                mixed.push(CellValue::Int(5)).unwrap();
                by_value.push(CellValue::Null).unwrap();
                mixed.push(CellValue::Null).unwrap();
            }
        }
        assert_eq!(mixed.codes(), by_value.codes());
        assert_eq!(mixed.distinct(), by_value.distinct());
        assert_eq!(mixed.to_vec(), by_value.to_vec());
    }

    /// Cultures whose identity differs: en-US (ASCII case), the plain collation, French accents,
    /// tailored alphabets.
    const CULTURES: [&str; 7] = ["en-US", "en-GB", "fr-FR", "tr-TR", "sv-SE", "cs-CZ", "ja-JP"];

    fn next(seed: &mut u64, n: usize) -> usize {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        (*seed % n as u64) as usize
    }

    /// Numbers appended many at once, between values that come in every other way, make the column
    /// pushing each row makes: few or many distinct ones, of one kind or several, with blanks,
    /// doubles by their bits.
    /// A column moved after another makes the column its rows pushed one by one make, whichever values
    /// both have; its codes take the bytes its values ask for.
    #[test]
    fn a_column_moved_after_another_is_the_pushed_one() {
        let mut seed = 0x51ED_270B_u64;
        let mut below = |n: u64| {
            seed = seed.wrapping_mul(0x5851_F42D_4C95_7F2D).wrapping_add(0x1405_7B7E);
            (seed >> 33) % n
        };
        let mut packed = 0;
        for round in 0..60 {
            let distinct = [3, 250, 700, 70_000][round % 4];
            let mut parts: Vec<Vec<CellValue>> = Vec::new();
            for _ in 0..3 {
                let rows = below(12_000);
                let value = |n: u64| match n % 5 {
                    0 => CellValue::Null,
                    1 | 2 => CellValue::Text(format!("t{n}")),
                    _ => CellValue::Int(n as i64),
                };
                parts.push((0..rows).map(|_| value(below(distinct))).collect());
            }
            let mut moved = CodedColumn::default();
            for p in &parts {
                moved.append_owned(CodedColumn::from_slice(p).unwrap()).unwrap();
            }
            let pushed = CodedColumn::from_values(parts.concat()).unwrap();
            assert_eq!(moved.codes(), pushed.codes(), "round {round}");
            assert_eq!(moved.distinct(), pushed.distinct(), "round {round}");
            assert_eq!(moved.text_bytes() > 0, pushed.text_bytes() > 0);
            assert_eq!(moved.codes().bytes(), pushed.codes().bytes(), "round {round}");
            packed += usize::from(moved.codes().bytes() < 3 * moved.len());
        }
        // (columns of more rows than a block)
        assert!(packed > 10, "{packed}");
    }

    #[test]
    fn numbers_appended_together_make_the_pushed_column() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for round in 0..120 {
            // up to more than the first table holds
            let distinct = [3, 40, 3000][round % 3];
            let (mut got, mut want) = (CodedColumn::default(), CodedColumn::default());
            for _ in 0..1 + next(&mut seed, 6) {
                let n = next(&mut seed, 700);
                let ints: Vec<i64> = (0..n)
                    .map(|_| (next(&mut seed, distinct) as i64 - 1) * [1, 1 << 40][round % 2])
                    .collect();
                let reals: Vec<f64> = (0..n)
                    .map(|_| match next(&mut seed, distinct) {
                        0 => 0.0,
                        1 => -0.0,
                        2 => f64::NAN,
                        x => x as f64 / 4.0,
                    })
                    .collect();
                let blank: Vec<bool> = match next(&mut seed, 3) {
                    0 => Vec::new(),
                    _ => (0..n).map(|_| next(&mut seed, 5) == 0).collect(),
                };
                // most rounds keep to one kind
                let kind = if next(&mut seed, 3) > 0 {
                    round % 4
                } else {
                    next(&mut seed, 6)
                };
                type Cell<'a> = &'a dyn Fn(usize) -> CellValue;
                let (numbers, cell): (Numbers<'_>, Cell<'_>) = match kind {
                    0 => (Numbers::Int(&ints), &|i| CellValue::Int(ints[i])),
                    1 => (Numbers::Decimal(&ints), &|i| CellValue::Decimal(ints[i])),
                    2 => (Numbers::Real(&reals), &|i| CellValue::Real(reals[i])),
                    3 => (Numbers::DateTime(&reals), &|i| CellValue::DateTime(reals[i])),
                    kind => {
                        let more: Vec<CellValue> = (0..n)
                            .map(|i| match i % 3 {
                                0 => CellValue::Int(ints[i]),
                                1 => CellValue::Real(reals[i]),
                                _ => CellValue::Text(ints[i].to_string()),
                            })
                            .collect();
                        if kind == 4 {
                            got.extend(more.clone()).unwrap();
                        } else {
                            got.append(&CodedColumn::from_values(more.clone()).unwrap())
                                .unwrap();
                        }
                        got.push_str("5").unwrap();
                        want.extend(more).unwrap();
                        want.push(CellValue::Text("5".into())).unwrap();
                        continue;
                    }
                };
                got.extend_numbers(numbers, &blank).unwrap();
                for i in 0..n {
                    let blank = blank.get(i).copied().unwrap_or(false);
                    want.push(if blank { CellValue::Null } else { cell(i) }).unwrap();
                }
                if next(&mut seed, 4) == 0 {
                    got.shrink_to_fit();
                }
            }
            assert_eq!(got.codes(), want.codes(), "round {round}");
            assert_eq!(format!("{:?}", got.distinct()), format!("{:?}", want.distinct()));
        }
    }

    /// Numbers that grow, which are not looked for, make the pushed column too: repeated, between
    /// blanks, over several calls, until one is smaller or of another kind, before and after the
    /// spare room is given back, with values that compare as no number does (−0, NaN).
    #[test]
    fn numbers_that_grow_make_the_pushed_column() {
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let (mut rose, mut fell) = (0, 0);
        for round in 0..400 {
            let (mut got, mut want) = (CodedColumn::default(), CodedColumn::default());
            let mut at = next(&mut seed, 40) as i64 - 20;
            for _ in 0..1 + next(&mut seed, 5) {
                let n = next(&mut seed, 200);
                let falls = if next(&mut seed, 3) == 0 { 50 } else { usize::MAX };
                let mut grow = || {
                    at += next(&mut seed, 3) as i64;
                    if next(&mut seed, falls) == 1 {
                        at -= next(&mut seed, 9) as i64;
                    }
                    at
                };
                let ints: Vec<i64> = (0..n).map(|_| grow()).collect();
                let real = |v: &i64| match v {
                    0 => [0.0, -0.0][round % 2],
                    7 if round % 5 == 0 => f64::NAN,
                    v => *v as f64 / 2.0,
                };
                let reals: Vec<f64> = ints.iter().map(real).collect();
                let blank: Vec<bool> = match next(&mut seed, 2) {
                    0 => Vec::new(),
                    _ => (0..n).map(|_| next(&mut seed, 5) == 0).collect(),
                };
                let (numbers, cell): (Numbers<'_>, &dyn Fn(usize) -> CellValue) = match round % 4 {
                    0 => (Numbers::Int(&ints), &|i| CellValue::Int(ints[i])),
                    1 => (Numbers::Decimal(&ints), &|i| CellValue::Decimal(ints[i])),
                    2 => (Numbers::Real(&reals), &|i| CellValue::Real(reals[i])),
                    _ => (Numbers::DateTime(&reals), &|i| CellValue::DateTime(reals[i])),
                };
                got.extend_numbers(numbers, &blank).unwrap();
                for i in 0..n {
                    let blank = blank.get(i).copied().unwrap_or(false);
                    want.push(if blank { CellValue::Null } else { cell(i) }).unwrap();
                }
                if got.numbers.rising {
                    rose += 1;
                } else {
                    fell += 1;
                }
                match next(&mut seed, 9) {
                    0 => got.shrink_to_fit(),
                    1 => {
                        let other = [
                            CellValue::Text("a".into()),
                            CellValue::Int(at + 1),
                            CellValue::Null,
                        ];
                        let other = other[next(&mut seed, 3)].clone();
                        got.push(other.clone()).unwrap();
                        want.push(other).unwrap();
                    }
                    _ => {}
                }
            }
            assert_eq!(got.codes(), want.codes(), "round {round}");
            assert_eq!(format!("{:?}", got.distinct()), format!("{:?}", want.distinct()));
        }
        assert!(rose > 200 && fell > 200, "{rose} {fell}");
    }

    /// A column made of a dictionary's entries and codes in the order the rows first use them is the one
    /// pushing each row makes, equal and blank entries included; other codes are an error.
    #[test]
    fn a_column_of_codes_is_the_pushed_one() {
        let pool = [
            CellValue::Null,
            CellValue::Int(1),
            CellValue::Int(2),
            CellValue::Real(0.0),
            CellValue::Real(-0.0),
            CellValue::Real(f64::NAN),
            CellValue::Real(2.0),
            CellValue::Text("a".into()),
        ];
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for round in 0..500 {
            // from no repeated entry to many
            let entries: Vec<CellValue> = match round % 3 {
                0 => (0..5).map(CellValue::Int).collect(),
                _ => (0..8)
                    .map(|_| pool[next(&mut seed, pool.len())].clone())
                    .collect(),
            };
            let mut most = 0;
            let codes: Vec<u32> = (0..next(&mut seed, 40))
                .map(|_| {
                    let code = next(&mut seed, (most + 2).min(entries.len() + 1));
                    most = most.max(code);
                    code as u32
                })
                .collect();
            let row = |c: &u32| match c {
                0 => CellValue::Null,
                c => entries[*c as usize - 1].clone(),
            };
            let want = CodedColumn::from_values(codes.iter().map(row).collect()).unwrap();
            let mut got = CodedColumn::from_codes(entries.clone(), codes).unwrap();
            assert_eq!(got.codes(), want.codes());
            assert_eq!(format!("{:?}", got.distinct()), format!("{:?}", want.distinct()));
            // it goes on as a pushed column does
            let mut want = want;
            for v in &pool {
                got.push(v.clone()).unwrap();
                want.push(v.clone()).unwrap();
            }
            assert_eq!(got.codes(), want.codes());
        }
        let two = || vec![CellValue::Int(1), CellValue::Int(2)];
        assert!(CodedColumn::from_codes(two(), vec![1, 0, 2, 1]).is_ok());
        assert!(CodedColumn::from_codes(two(), vec![2, 1]).is_err());
        assert!(CodedColumn::from_codes(two(), vec![1, 2, 3]).is_err());
    }

    /// G236: a column made canonical is, value for value and code for code, the one mapping its
    /// distinct values gives, in every culture, imported or not; and once marked, making it
    /// canonical again for what the mark covers would change nothing.
    #[test]
    fn a_canonical_column_is_the_mapped_one() {
        let texts = [
            "a", "A", "a ", "A\t", "b", "\u{1}b", "é", "É", "e\u{301}", "E", "Ω", "ω", "ı", "i", "I", "İ",
            "ch", "CH", "Ａ", "ア", "ｱ", "あ", "", " ", "\u{1}", "co-op", "coop", "ß", "ss", "å", "Å",
            "x\r\n",
        ];
        // over eight bytes, every letter in both cases
        let long = [
            "The quick brown fox jumps over the lazy dog",
            "tHE QUICK BROWN FOX JUMPS OVER THE LAZY DOG",
            "The quick brown fox jumps over the lazy cog",
            "Forêt de Zürich",
            "FORêT DE ZüRICH",
            "FORÊT DE ZÜRICH",
            "forêt de zürich ",
        ];
        let texts: Vec<&str> = texts.into_iter().chain(long).collect();
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let (mut kept, mut changed) = (0, 0);
        for round in 0..600 {
            let storage = TextStorage::for_culture(CULTURES[round % CULTURES.len()], round % 2 == 0);
            let pool = 1 + next(&mut seed, texts.len());
            let from = next(&mut seed, texts.len());
            let rows: Vec<CellValue> = (0..next(&mut seed, 30))
                .map(|_| match next(&mut seed, 12) {
                    0 => CellValue::Null,
                    1 => CellValue::Int(1),
                    2 => CellValue::Real(f64::NAN),
                    _ => CellValue::Text(texts[(from + next(&mut seed, pool)) % texts.len()].into()),
                })
                .collect();
            let c = CodedColumn::from_values(rows).unwrap();
            assert!(!c.is_canonical(&storage));
            let want = c.map_distinct(|d| storage.canonicalize(d)).unwrap();
            if want.distinct().len() == c.distinct().len() && want == c {
                kept += 1;
            } else {
                changed += 1;
            }
            let got = c.canonicalize(&storage).unwrap();
            assert_eq!(got.codes(), want.codes());
            assert_eq!(format!("{:?}", got.distinct()), format!("{:?}", want.distinct()));
            // the mark says for which storages nothing is left to do
            for culture in CULTURES {
                for imported in [false, true] {
                    let other = TextStorage::for_culture(culture, imported);
                    if got.is_canonical(&other) {
                        let again = got.map_distinct(|d| other.canonicalize(d)).unwrap();
                        assert_eq!(again.codes(), got.codes());
                        assert_eq!(format!("{:?}", again.distinct()), format!("{:?}", got.distinct()));
                    }
                }
            }
        }
        assert!(kept > 50 && changed > 50, "{kept} kept, {changed} changed");
    }

    /// G236: the mark goes with any value added, does not pass to another collation or to import
    /// trimming not done, and is never on values only read, pushed, cut or mapped.
    #[test]
    fn the_canonical_mark_follows_the_texts() {
        let t = |s: &str| CellValue::Text(s.into());
        let us = TextStorage::for_culture("en-US", false);
        let us_import = TextStorage::for_culture("en-US", true);
        let fr = TextStorage::for_culture("fr-FR", false);
        let plain = CodedColumn::from_values(vec![t("a"), t("b"), t("a")]).unwrap();
        assert!(!plain.is_canonical(&us) && !CodedColumn::default().is_canonical(&us));
        let c = plain.clone().canonicalize(&us).unwrap();
        assert!(c.is_canonical(&us) && c.clone().is_canonical(&us));
        assert!(!c.is_canonical(&us_import) && !c.is_canonical(&fr));
        assert!(!c.is_canonical(&TextStorage::exact()));
        assert!(c.clone().canonicalize(&us_import).unwrap().is_canonical(&us));
        // a row of a known value adds no text; a new value does, whichever way it comes
        let mut same = c.clone();
        same.push_str("b").unwrap();
        assert!(same.is_canonical(&us));
        type Add<'a> = &'a dyn Fn(&mut CodedColumn);
        let adds: [Add<'_>; 5] = [
            &|c| c.push(t("B")).unwrap(),
            &|c| c.push_str("B").unwrap(),
            &|c| c.extend([t("a"), t("B")]).unwrap(),
            &|c| {
                let more = CodedColumn::from_values(vec![t("B")]).unwrap();
                c.append(&more.canonicalize(&us).unwrap()).unwrap();
            },
            &|c| c.extend_dictionary(vec![t("B")], [Some(0)]).unwrap(),
        ];
        for add in adds {
            let mut more = c.clone();
            add(&mut more);
            assert!(!more.is_canonical(&us));
            assert_eq!(more.canonicalize(&us).unwrap().distinct().len(), 3);
        }
        assert!(!c.range(0, 2).unwrap().is_canonical(&us));
        assert!(!c.map_distinct(<[CellValue]>::to_vec).unwrap().is_canonical(&us));
    }
}
