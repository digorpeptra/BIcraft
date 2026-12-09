//! A column held as its distinct values and one 4-byte code per row (G50): what a load builds
//! while it reads a table, so that a table of many rows never needs one [`CellValue`] per cell
//! (24 bytes and its text) before it is encoded.

use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use crate::column::CellValue;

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
}

/// Distinct values by hash: the first code of each hash, the next code of the same hash in
/// `next` (`NONE` ends a chain), so text is not held twice.
#[derive(Debug, Clone, Default)]
struct Index {
    heads: HashMap<u64, u32, BuildHasherDefault<Prehashed>>,
    next: Vec<u32>,
}

const NONE: u32 = u32::MAX;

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

    /// Appends every row of `values`.
    pub fn extend(&mut self, values: impl IntoIterator<Item = CellValue>) -> Result<(), crate::Error> {
        for v in values {
            self.push(v)?;
        }
        Ok(())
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

    fn find(&self, h: u64, v: &CellValue) -> Option<u32> {
        let mut at = *self.index.heads.get(&h)?;
        while at != NONE {
            if self.values.get(at as usize).is_some_and(|x| same(x, v)) {
                return Some(at);
            }
            at = self.index.next.get(at as usize).copied().unwrap_or(NONE);
        }
        None
    }

    fn insert(&mut self, h: u64, v: CellValue) -> Result<u32, crate::Error> {
        if self.values.len() > MAX_CODED_DISTINCT {
            return Err(crate::Error::LimitExceeded(format!(
                "more than {MAX_CODED_DISTINCT} distinct values in one column"
            )));
        }
        let code = u32::try_from(self.values.len())
            .map_err(|_| crate::Error::LimitExceeded("too many distinct values".into()))?;
        let previous = self.index.heads.insert(h, code).unwrap_or(NONE);
        self.index.next.push(previous);
        self.values.push(v);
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
    }

    /// Frees spare capacity once the column is complete.
    pub fn shrink_to_fit(&mut self) {
        self.codes.shrink_to_fit();
        self.values.shrink_to_fit();
    }
}

/// Exactly the same value (reals by bits).
fn same(a: &CellValue, b: &CellValue) -> bool {
    match (a, b) {
        (CellValue::Real(x), CellValue::Real(y)) | (CellValue::DateTime(x), CellValue::DateTime(y)) => {
            x.to_bits() == y.to_bits()
        }
        _ => a == b,
    }
}

fn hash_of(v: &CellValue) -> u64 {
    let mut h = Fx(0);
    match v {
        CellValue::Null => h.add(0),
        CellValue::Int(n) => {
            h.add(1);
            h.add(*n as u64);
        }
        CellValue::Real(x) => {
            h.add(2);
            h.add(x.to_bits());
        }
        CellValue::Text(s) => return hash_text(s),
        CellValue::Bool(b) => {
            h.add(4);
            h.add(u64::from(*b));
        }
        CellValue::DateTime(x) => {
            h.add(5);
            h.add(x.to_bits());
        }
        CellValue::Decimal(n) => {
            h.add(6);
            h.add(*n as u64);
        }
    }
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
struct Prehashed(u64);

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
}
