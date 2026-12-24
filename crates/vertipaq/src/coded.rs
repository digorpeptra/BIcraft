//! A column held as its distinct values and one 4-byte code per row (G50): what a load builds
//! while it reads a table, so that a table of many rows never needs one [`CellValue`] per cell
//! (24 bytes and its text) before it is encoded.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::column::CellValue;
use crate::system::TextStorage;

/// The rows of one column: its distinct values in first-occurrence order and the code of each
/// row (an index into them; code 0 is blank). Values are kept exactly as given: reals by their
/// bits (−0 apart from +0, each NaN payload apart), text by its bytes, each [`CellValue`]
/// variant apart (an `Int(5)` is not a `Real(5.0)`), so [`CodedColumn::to_vec`] gives back the
/// values pushed. Every distinct value but the blank occurs in some row.
#[derive(Debug, Clone)]
pub struct CodedColumn {
    /// Distinct values; `values[0]` is `Null`.
    values: Vec<CellValue>,
    codes: Vec<u32>,
    index: Index,
    numbers: NumberIndex,
    /// The storage [`CodedColumn::canonicalize`] made the texts canonical for; lost when a value
    /// is added ([`CodedColumn::insert`]).
    canonical: Option<TextStorage>,
}

/// Distinct values by hash: the first code of each hash, the next code of the same hash in
/// `next` (`NONE` ends a chain), so text is not held twice. It holds the first `next.len()`
/// values: those [`CodedColumn::extend_numbers`] adds wait until a value is looked up here.
#[derive(Debug, Clone, Default)]
struct Index {
    heads: HashMap<u64, u32, BuildHasherDefault<Prehashed>>,
    next: Vec<u32>,
}

const NONE: u32 = u32::MAX;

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
    /// The bits and code of each number, `NONE` for a free slot; a power of two of them, at most
    /// half in use.
    slots: Vec<(u64, u32)>,
}

impl NumberIndex {
    /// Holds every number of `kind` among `values`.
    fn cover(&mut self, kind: u64, values: &[CellValue]) {
        if self.kind != kind {
            *self = NumberIndex {
                kind,
                ..NumberIndex::default()
            };
        }
        for (code, v) in (0u32..).zip(values).skip(self.seen) {
            if let Some((k, bits)) = number_of(v.into())
                && k == kind
            {
                self.add(bits, code);
            }
        }
        self.seen = values.len();
    }

    /// The slot where `bits` is looked for first.
    fn start(&self, bits: u64) -> usize {
        let mixed = u128::from(bits ^ 0x9e37_79b9_7f4a_7c15) * 0x517c_c1b7_2722_0a95_u128;
        ((mixed >> 64) as usize ^ mixed as usize) & self.slots.len().wrapping_sub(1)
    }

    /// The code of `bits` when it is in the first slot looked at, else `NONE`.
    fn first(&self, bits: u64) -> u32 {
        match self.slots.get(self.start(bits)) {
            Some((b, code)) if *b == bits => *code,
            _ => NONE,
        }
    }

    fn find(&self, bits: u64) -> Option<u32> {
        let mut at = self.start(bits);
        while let Some((b, code)) = self.slots.get(at) {
            if *code == NONE {
                return None;
            }
            if *b == bits {
                return Some(*code);
            }
            at = (at + 1) & self.slots.len().wrapping_sub(1);
        }
        None
    }

    /// Adds `bits`, which it does not hold.
    fn add(&mut self, bits: u64, code: u32) {
        if self.held >= self.slots.len() / 2 {
            let len = self.slots.len().saturating_mul(2).max(1024);
            let old = std::mem::replace(&mut self.slots, vec![(0, NONE); len]);
            for (bits, code) in old.into_iter().filter(|(_, code)| *code != NONE) {
                self.put(bits, code);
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
            if slot.1 == NONE {
                *slot = (bits, code);
                return;
            }
            at = (at + 1) & last;
        }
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
    /// The distinct values (none blank), with their hashes, in first-occurrence order.
    values: Vec<(u64, CellRef<'t>)>,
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
        let h = hash_ref(v);
        let mut at = self.index.heads.get(&h).copied().unwrap_or(NONE);
        while at != NONE {
            if self.values.get(at as usize).is_some_and(|(_, x)| same_ref(*x, v)) {
                self.codes.push(at.saturating_add(1));
                return;
            }
            at = self.index.next.get(at as usize).copied().unwrap_or(NONE);
        }
        // a block's rows are far fewer than the codes there are
        let place = u32::try_from(self.values.len()).unwrap_or(NONE);
        let previous = self.index.heads.insert(h, place).unwrap_or(NONE);
        self.index.next.push(previous);
        self.values.push((h, v));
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
            values: vec![CellValue::Null],
            codes: Vec::new(),
            index: Index {
                heads: HashMap::default(),
                next: vec![NONE],
            },
            numbers: NumberIndex::default(),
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
        let mut c = CodedColumn::default();
        c.codes.reserve(rows);
        c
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
                _ => c.code_of_ref(v)?,
            };
            c.codes.push(code);
            last = Some((v, code));
        }
        Ok(c)
    }

    /// Appends a row.
    pub fn push(&mut self, v: CellValue) -> Result<(), crate::Error> {
        // A run of equal values (sorted or repeated data) skips the index.
        if let Some(&code) = self.codes.last()
            && self.values.get(code as usize).is_some_and(|l| same(l, &v))
        {
            self.codes.push(code);
            return Ok(());
        }
        let code = match v {
            CellValue::Null => 0,
            v => {
                let h = hash_of(&v);
                match self.find(h, &v) {
                    Some(code) => code,
                    None => self.insert(h, v)?,
                }
            }
        };
        self.codes.push(code);
        Ok(())
    }

    /// Appends a text row given by reference: the text is copied only when the column does not
    /// hold it yet (the same column as pushing `CellValue::Text(t.to_string())`).
    pub fn push_str(&mut self, t: &str) -> Result<(), crate::Error> {
        let text = |v: Option<&CellValue>| matches!(v, Some(CellValue::Text(s)) if s == t);
        if let Some(&code) = self.codes.last()
            && text(self.values.get(code as usize))
        {
            self.codes.push(code);
            return Ok(());
        }
        self.index_all();
        let h = hash_text(t);
        let mut at = self.index.heads.get(&h).copied().unwrap_or(NONE);
        while at != NONE {
            if text(self.values.get(at as usize)) {
                self.codes.push(at);
                return Ok(());
            }
            at = self.index.next.get(at as usize).copied().unwrap_or(NONE);
        }
        let code = self.insert(h, CellValue::Text(t.to_string()))?;
        self.codes.push(code);
        Ok(())
    }

    /// Appends the rows of `block`: the column pushing each of them makes.
    pub fn append_block(&mut self, block: &CodedBlock<'_>) -> Result<(), crate::Error> {
        let mut codes: Vec<u32> = Vec::with_capacity(block.values.len().saturating_add(1));
        codes.push(0);
        for (h, v) in &block.values {
            codes.push(match self.find_ref(*h, *v) {
                Some(code) => code,
                None => self.insert(*h, (*v).into())?,
            });
        }
        self.codes.extend(
            block
                .codes
                .iter()
                .map(|&c| codes.get(c as usize).copied().unwrap_or(0)),
        );
        Ok(())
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
        match values {
            Numbers::Int(v) => self.extend_bits(v, blank, |n| n as u64, CellValue::Int),
            Numbers::Decimal(v) => self.extend_bits(v, blank, |n| n as u64, CellValue::Decimal),
            Numbers::Real(v) => self.extend_bits(v, blank, f64::to_bits, CellValue::Real),
            Numbers::DateTime(v) => self.extend_bits(v, blank, f64::to_bits, CellValue::DateTime),
        }
    }

    fn extend_bits<T: Copy>(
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
        self.numbers.cover(kind, &self.values);
        self.codes.reserve(values.len());
        let mut found = [NONE; TOGETHER];
        for (block, rows) in values.chunks(TOGETHER).enumerate() {
            // reads that do not wait for one another: the processor makes them at the same time
            for (code, v) in found.iter_mut().zip(rows) {
                *code = self.numbers.first(bits(*v));
            }
            let blank = blank.get(block.saturating_mul(TOGETHER)..).unwrap_or_default();
            for (row, (v, first)) in rows.iter().zip(&found).enumerate() {
                let code = if blank.get(row).copied().unwrap_or(false) {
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
                self.codes.push(code);
            }
        }
        self.numbers.seen = self.values.len();
        Ok(())
    }

    /// Puts in the index the distinct values not there yet.
    fn index_all(&mut self) {
        for v in self.values.iter().skip(self.index.next.len()) {
            let code = u32::try_from(self.index.next.len()).unwrap_or(NONE);
            let previous = self.index.heads.insert(hash_of(v), code).unwrap_or(NONE);
            self.index.next.push(previous);
        }
    }

    fn code_of_ref(&mut self, v: &CellValue) -> Result<u32, crate::Error> {
        if matches!(v, CellValue::Null) {
            return Ok(0);
        }
        let h = hash_of(v);
        match self.find(h, v) {
            Some(code) => Ok(code),
            None => self.insert(h, v.clone()),
        }
    }

    fn find(&mut self, h: u64, v: &CellValue) -> Option<u32> {
        self.find_ref(h, v.into())
    }

    fn find_ref(&mut self, h: u64, v: CellRef<'_>) -> Option<u32> {
        self.index_all();
        let mut at = *self.index.heads.get(&h)?;
        while at != NONE {
            if self
                .values
                .get(at as usize)
                .is_some_and(|x| same_ref(x.into(), v))
            {
                return Some(at);
            }
            at = self.index.next.get(at as usize).copied().unwrap_or(NONE);
        }
        None
    }

    /// Adds a distinct value to the values and the index, which holds all the others.
    fn insert(&mut self, h: u64, v: CellValue) -> Result<u32, crate::Error> {
        let code = self.add(v)?;
        let previous = self.index.heads.insert(h, code).unwrap_or(NONE);
        self.index.next.push(previous);
        Ok(code)
    }

    /// Adds a distinct value, not in the index yet.
    fn add(&mut self, v: CellValue) -> Result<u32, crate::Error> {
        if self.values.len() > MAX_CODED_DISTINCT {
            return Err(crate::Error::LimitExceeded(format!(
                "more than {MAX_CODED_DISTINCT} distinct values in one column"
            )));
        }
        let code = u32::try_from(self.values.len())
            .map_err(|_| crate::Error::LimitExceeded("too many distinct values".into()))?;
        self.values.push(v);
        self.canonical = None;
        Ok(code)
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
        self.codes.get(row).and_then(|&c| self.values.get(c as usize))
    }

    /// The values row by row.
    pub fn iter(&self) -> impl Iterator<Item = &CellValue> + '_ {
        self.codes
            .iter()
            .map(|&c| self.values.get(c as usize).unwrap_or(&CellValue::Null))
    }

    /// The values row by row, as one `CellValue` each.
    pub fn to_vec(&self) -> Vec<CellValue> {
        self.iter().cloned().collect()
    }

    /// Distinct values in first-occurrence order; index 0 is blank (whether or not a row is).
    pub fn distinct(&self) -> &[CellValue] {
        &self.values
    }

    /// The code of each row (an index into [`CodedColumn::distinct`]).
    pub fn codes(&self) -> &[u32] {
        &self.codes
    }

    /// The first row holding code `code`.
    pub fn first_row(&self, code: u32) -> Option<usize> {
        self.codes.iter().position(|&c| c == code)
    }

    /// Appends the rows of `other`.
    pub fn append(&mut self, other: &CodedColumn) -> Result<(), crate::Error> {
        let mut remap: Vec<u32> = vec![NONE; other.values.len()];
        self.codes.reserve(other.codes.len());
        for &c in &other.codes {
            let Some(slot) = remap.get_mut(c as usize) else {
                return Err(crate::Error::LimitExceeded("a code out of range".into()));
            };
            if *slot == NONE {
                let v = other
                    .values
                    .get(c as usize)
                    .ok_or_else(|| crate::Error::LimitExceeded("a code out of range".into()))?;
                *slot = self.code_of_ref(v)?;
            }
            self.codes.push(*slot);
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
        let mut remap: Vec<u32> = vec![NONE; entries.len()];
        let codes = codes.into_iter();
        self.codes.reserve(codes.size_hint().0);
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
                                let h = hash_of(&v);
                                match self.find(h, &v) {
                                    Some(code) => code,
                                    None => self.insert(h, v)?,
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
        for &code in &codes {
            if code > most {
                if Some(code) != most.checked_add(1) {
                    return Err(crate::Error::LimitExceeded("a code out of order".into()));
                }
                most = code;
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
                    let h = hash_of(&v);
                    match column.find(h, &v) {
                        Some(code) => code,
                        None => column.insert(h, v)?,
                    }
                }
            });
        }
        if column.values.len() < places.len() {
            for code in &mut codes {
                *code = places.get(*code as usize).copied().unwrap_or(0);
            }
        }
        column.codes = codes;
        Ok(column)
    }

    /// Rows `start..end`, as a column of their own (its distinct values those of these rows).
    pub fn range(&self, start: usize, end: usize) -> Option<CodedColumn> {
        let codes = self.codes.get(start..end)?;
        let mut remap: Vec<u32> = vec![NONE; self.values.len()];
        if let Some(r) = remap.first_mut() {
            *r = 0;
        }
        let mut out = CodedColumn::with_capacity(codes.len());
        for &c in codes {
            let slot = remap.get_mut(c as usize)?;
            if *slot == NONE {
                let v = self.values.get(c as usize)?;
                *slot = out.code_of_ref(v).ok()?;
            }
            out.codes.push(*slot);
        }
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
        let mapped = f(&self.values);
        if mapped.len() != self.values.len() {
            return Err(crate::Error::LimitExceeded(
                "a mapping of distinct values changed their count".into(),
            ));
        }
        let mut out = CodedColumn::with_capacity(self.codes.len());
        let mut remap: Vec<u32> = vec![NONE; mapped.len()];
        for &c in &self.codes {
            let slot = remap
                .get_mut(c as usize)
                .ok_or_else(|| crate::Error::LimitExceeded("a code out of range".into()))?;
            if *slot == NONE {
                let v = mapped
                    .get(c as usize)
                    .ok_or_else(|| crate::Error::LimitExceeded("a code out of range".into()))?;
                *slot = out.code_of_ref(v)?;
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
        let mut out = match storage.changed(&self.values) {
            None => self,
            Some(values) => self.map_distinct(|_| values)?,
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

    /// Bytes this column holds in memory, about (codes, values, their text, the index).
    pub fn heap_bytes(&self) -> usize {
        let text: usize = self
            .values
            .iter()
            .map(|v| match v {
                CellValue::Text(s) => s.capacity(),
                _ => 0,
            })
            .fold(0, usize::saturating_add);
        self.codes
            .capacity()
            .saturating_mul(4)
            .saturating_add(self.values.capacity().saturating_mul(size_of::<CellValue>()))
            .saturating_add(text)
            .saturating_add(self.index.next.capacity().saturating_mul(4))
            .saturating_add(self.index.heads.capacity().saturating_mul(17))
            .saturating_add(
                self.numbers
                    .slots
                    .capacity()
                    .saturating_mul(size_of::<(u64, u32)>()),
            )
    }

    /// Frees spare capacity once the column is complete.
    pub fn shrink_to_fit(&mut self) {
        self.codes.shrink_to_fit();
        self.values.shrink_to_fit();
        // made again if more numbers come
        self.numbers = NumberIndex::default();
    }
}

/// Exactly the same value (reals by bits).
fn same(a: &CellValue, b: &CellValue) -> bool {
    same_ref(a.into(), b.into())
}

fn same_ref(a: CellRef<'_>, b: CellRef<'_>) -> bool {
    match (a, b) {
        (CellRef::Null, CellRef::Null) => true,
        (CellRef::Int(x), CellRef::Int(y)) | (CellRef::Decimal(x), CellRef::Decimal(y)) => x == y,
        (CellRef::Real(x), CellRef::Real(y)) | (CellRef::DateTime(x), CellRef::DateTime(y)) => {
            x.to_bits() == y.to_bits()
        }
        (CellRef::Text(x), CellRef::Text(y)) => x == y,
        (CellRef::Bool(x), CellRef::Bool(y)) => x == y,
        _ => false,
    }
}

fn hash_of(v: &CellValue) -> u64 {
    hash_ref(v.into())
}

/// The kind and bits of a value of fixed size: two values are the same when both are.
fn number_of(v: CellRef<'_>) -> Option<(u64, u64)> {
    Some(match v {
        CellRef::Null | CellRef::Text(_) => return None,
        CellRef::Int(n) => (1, n as u64),
        CellRef::Real(x) => (2, x.to_bits()),
        CellRef::Bool(b) => (4, u64::from(b)),
        CellRef::DateTime(x) => (5, x.to_bits()),
        CellRef::Decimal(n) => (6, n as u64),
    })
}

fn hash_ref(v: CellRef<'_>) -> u64 {
    let Some((kind, bits)) = number_of(v) else {
        if let CellRef::Text(s) = v {
            return hash_text(s);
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

/// [`hash_of`] of a text value.
fn hash_text(s: &str) -> u64 {
    let mut h = Fx(0);
    h.add(3);
    h.write(s.as_bytes());
    h.finish()
}

/// A small multiplicative hash (the values are ours, not an attacker's choice of collisions
/// beyond a slower chain).
struct Fx(u64);

impl Fx {
    fn add(&mut self, w: u64) {
        self.0 = (self.0.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for Fx {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.add(u64::from_le_bytes(*w));
        }
        let mut last = [0u8; 8];
        for (d, s) in last.iter_mut().zip(rest) {
            *d = *s;
        }
        self.add(u64::from_le_bytes(last) ^ (bytes.len() as u64).rotate_left(56));
    }

    fn finish(&self) -> u64 {
        // spread the high bits into the low ones the table uses
        self.0 ^ (self.0 >> 29)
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
        assert_eq!(lower.codes(), &[1, 2, 2, 0, 2, 3]);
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
