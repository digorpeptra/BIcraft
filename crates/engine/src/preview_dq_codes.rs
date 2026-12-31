//! The columns of a DirectQuery table's rows coded as they stream from the source (G141,
//! BIcraft's own design, see `preview_dq.rs`): each column's distinct values in first-occurrence
//! order and one code per row, the [`CodedColumn`] that appending every chunk's values to it
//! builds ([`bicraft_data::Values::append_to`]), so the table is never held as one value per
//! row.
//!
//! Role: create column (direct-query, streaming)
//!
//! A column the connector hands over packed as machine numbers (whole numbers, currency,
//! doubles, dates: one per row) is coded by the bits of each number in a map of its own, one
//! lookup per row, then turned into its [`CodedColumn`] once at the end; any other column, or a
//! chunk of another shape, goes through [`CodedColumn`] itself. Two numbers are the same value
//! when their bits are, as [`CodedColumn`] compares them (a −0 apart from a +0).

use std::cmp::Ordering;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

use bicraft_data::{CellValue, Chunk, ChunkColumn, DataType, Error, Values};
use bicraft_vertipaq::CodedColumn;

/// The kind of a packed number column, and its cell of a number's bits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Int,
    Decimal,
    Real,
    DateTime,
}

impl Kind {
    fn cell(self, bits: u64) -> CellValue {
        match self {
            Kind::Int => CellValue::Int(bits.cast_signed()),
            Kind::Decimal => CellValue::Decimal(bits.cast_signed()),
            Kind::Real => CellValue::Real(f64::from_bits(bits)),
            Kind::DateTime => CellValue::DateTime(f64::from_bits(bits)),
        }
    }
}

/// A multiplicative hash of a number's bits (the codes' map; the values are the source's, a
/// collision only lengthens a probe) and of the names an expression reads on every row.
#[derive(Default)]
pub(in crate::preview) struct Mix(u64);

impl Hasher for Mix {
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        let last = rest.iter().fold(0, |n, b| (n << 8) | u64::from(*b));
        for w in words.iter().map(|w| u64::from_le_bytes(*w)).chain([last]) {
            self.0 = (self.0.rotate_left(8) ^ w).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        }
    }

    fn write_u64(&mut self, n: u64) {
        self.0 = n.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    }

    fn finish(&self) -> u64 {
        // the high bits, which the multiplication mixed most, into the low ones
        self.0 ^ (self.0 >> 32)
    }
}

/// Whole numbers (and currency units) from 0 below this are coded through a table indexed by
/// the number instead of the map (keys, quantities, small codes).
const SMALL: u64 = 1 << 16;

/// A packed number column being coded: each distinct number's bits (code `i + 1`; code 0 is
/// blank) and the code of each row.
struct Numbers {
    kind: Kind,
    index: HashMap<u64, u32, BuildHasherDefault<Mix>>,
    /// The code of each whole number below [`SMALL`] (0: not seen yet), once one is.
    small: Vec<u32>,
    distinct: Vec<u64>,
    codes: Vec<u32>,
}

impl Numbers {
    fn new(kind: Kind) -> Self {
        Numbers {
            kind,
            index: HashMap::default(),
            small: Vec::new(),
            distinct: Vec::new(),
            codes: Vec::new(),
        }
    }

    /// A new distinct number's code.
    fn add(&mut self, bits: u64) -> Result<u32, Error> {
        let code = u32::try_from(self.distinct.len())
            .ok()
            .and_then(|n| n.checked_add(1))
            .filter(|c| *c < u32::MAX)
            .ok_or_else(|| Error::LimitExceeded("too many distinct values in one column".into()))?;
        self.distinct.push(bits);
        Ok(code)
    }

    fn code(&mut self, bits: u64) -> Result<u32, Error> {
        if bits < SMALL && matches!(self.kind, Kind::Int | Kind::Decimal) {
            if self.small.is_empty() {
                self.small = vec![0; SMALL as usize];
            }
            let at = usize::try_from(bits).unwrap_or(usize::MAX);
            if let Some(code) = self.small.get(at).copied().filter(|c| *c != 0) {
                return Ok(code);
            }
            let code = self.add(bits)?;
            if let Some(slot) = self.small.get_mut(at) {
                *slot = code;
            }
            return Ok(code);
        }
        if let Some(code) = self.index.get(&bits) {
            return Ok(*code);
        }
        let code = self.add(bits)?;
        self.index.insert(bits, code);
        Ok(code)
    }

    fn push(&mut self, bits: impl Iterator<Item = u64>, blank: &[bool]) -> Result<(), Error> {
        let mut last: Option<(u64, u32)> = None;
        for (row, b) in bits.enumerate() {
            if blank.get(row).copied().unwrap_or(false) {
                self.codes.push(0);
                continue;
            }
            let code = match last {
                Some((l, code)) if l == b => code,
                _ => self.code(b)?,
            };
            last = Some((b, code));
            self.codes.push(code);
        }
        Ok(())
    }

    /// The same rows as a [`CodedColumn`].
    fn into_coded(self) -> Result<CodedColumn, Error> {
        let mut entries = Vec::with_capacity(self.distinct.len().saturating_add(1));
        entries.push(CellValue::Null);
        entries.extend(self.distinct.iter().map(|b| self.kind.cell(*b)));
        let mut c = CodedColumn::default();
        c.extend_dictionary(
            entries,
            self.codes.iter().map(|code| (*code != 0).then_some(*code)),
        )
        .map_err(|e| Error::LimitExceeded(e.to_string()))?;
        Ok(c)
    }
}

enum State {
    Numbers(Numbers),
    Coded(CodedColumn),
}

/// One column of the answer being coded.
pub(super) struct Coder {
    name: String,
    data_type: DataType,
    state: State,
}

/// The kind of a packed number column.
fn kind_of(values: &Values) -> Option<Kind> {
    Some(match values {
        Values::Int { .. } => Kind::Int,
        Values::Decimal { .. } => Kind::Decimal,
        Values::Real { .. } => Kind::Real,
        Values::DateTime { .. } => Kind::DateTime,
        _ => return None,
    })
}

impl Coder {
    /// A column of the answer, from its first chunk's column (its rows not taken yet).
    pub(super) fn new(c: &ChunkColumn) -> Self {
        let state = match kind_of(&c.values) {
            Some(kind) => State::Numbers(Numbers::new(kind)),
            None => State::Coded(CodedColumn::default()),
        };
        Coder {
            name: c.name.clone(),
            data_type: c.data_type,
            state,
        }
    }

    /// Appends the rows of one chunk's column.
    pub(super) fn push(&mut self, values: Values) -> Result<(), Error> {
        if let State::Numbers(n) = &mut self.state {
            match (&values, n.kind) {
                (Values::Int { values, blank }, Kind::Int) => {
                    return n.push(values.iter().map(|v| v.cast_unsigned()), blank);
                }
                (Values::Decimal { values, blank }, Kind::Decimal) => {
                    return n.push(values.iter().map(|v| v.cast_unsigned()), blank);
                }
                (Values::Real { values, blank }, Kind::Real)
                | (Values::DateTime { values, blank }, Kind::DateTime) => {
                    return n.push(values.iter().map(|v| v.to_bits()), blank);
                }
                // another shape: the rows so far become a coded column, which takes the rest
                _ => {
                    let n = std::mem::replace(n, Numbers::new(Kind::Int));
                    self.state = State::Coded(n.into_coded()?);
                }
            }
        }
        match &mut self.state {
            State::Coded(c) => values.append_to(c),
            State::Numbers(_) => Ok(()),
        }
    }

    /// The column's rows, as appending every chunk's values to a [`CodedColumn`] gives them.
    pub(super) fn finish(self) -> Result<ChunkColumn, Error> {
        let coded = match self.state {
            State::Numbers(n) => n.into_coded()?,
            State::Coded(c) => c,
        };
        Ok(ChunkColumn {
            name: self.name,
            data_type: self.data_type,
            values: Values::Coded(coded),
        })
    }
}

/// An order of the cells of a column, the same whoever sent them.
fn before(a: &CellValue, b: &CellValue) -> Ordering {
    let number = |v: &CellValue| match v {
        CellValue::Real(x) | CellValue::DateTime(x) => *x,
        _ => 0.0,
    };
    let kind = |v: &CellValue| match v {
        CellValue::Null => 0u8,
        CellValue::Bool(_) => 1,
        CellValue::Int(_) => 2,
        CellValue::Decimal(_) => 3,
        CellValue::Real(_) => 4,
        CellValue::DateTime(_) => 5,
        CellValue::Text(_) => 6,
    };
    match (a, b) {
        (CellValue::Text(a), CellValue::Text(b)) => a.cmp(b),
        (CellValue::Int(a), CellValue::Int(b)) | (CellValue::Decimal(a), CellValue::Decimal(b)) => a.cmp(b),
        (CellValue::Bool(a), CellValue::Bool(b)) => a.cmp(b),
        _ => (kind(a).cmp(&kind(b))).then_with(|| number(a).total_cmp(&number(b))),
    }
}

/// `values` as `stored` gives them when they come in their own order: which of several spellings of a text is kept is
/// then not a matter of which came first.
pub(super) fn whatever_came_first(
    values: Vec<CellValue>,
    stored: impl FnOnce(Vec<CellValue>) -> Vec<CellValue>,
) -> Vec<CellValue> {
    if !values.iter().any(|v| matches!(v, CellValue::Text(_))) {
        return stored(values);
    }
    let mut order: Vec<usize> = (0..values.len()).collect();
    let cell = |i: usize| values.get(i).unwrap_or(&CellValue::Null);
    order.sort_by(|a, b| before(cell(*a), cell(*b)));
    let given = stored(order.iter().map(|i| cell(*i).clone()).collect());
    let mut out = vec![CellValue::Null; values.len()];
    for (i, v) in order.into_iter().zip(given) {
        if let Some(slot) = out.get_mut(i) {
            *slot = v;
        }
    }
    out
}

/// The rows of `data` in an order of their own values: a source gives its groups in one that its statistics choose, and
/// under a role these count the rows it hides.
pub(super) fn in_order(data: Chunk) -> Result<Chunk, Error> {
    let rows = data.row_count();
    let columns = data.into_columns();
    let mut coded = Vec::with_capacity(columns.len());
    for c in columns {
        let of = match c.values {
            Values::Coded(of) => of,
            other => {
                let mut of = CodedColumn::default();
                other.append_to(&mut of)?;
                of
            }
        };
        coded.push((c.name, c.data_type, of));
    }
    // the place of each row's value among those of its column
    let mut places: Vec<Vec<u32>> = Vec::with_capacity(coded.len());
    for (.., of) in &coded {
        let held = of.distinct();
        let mut order: Vec<usize> = (0..held.len()).collect();
        let cell = |i: usize| held.get(i).unwrap_or(&CellValue::Null);
        order.sort_by(|a, b| before(cell(*a), cell(*b)));
        let mut place = vec![0u32; held.len()];
        for (n, i) in order.into_iter().enumerate() {
            if let Some(slot) = place.get_mut(i) {
                *slot = u32::try_from(n).unwrap_or(u32::MAX);
            }
        }
        let codes = of.codes();
        places.push(codes.map_range(0, rows, |c| place.get(c as usize).copied().unwrap_or(0)));
    }
    let mut order: Vec<usize> = (0..rows).collect();
    order.sort_by(|a, b| {
        let mut by = places.iter().map(|p| p.get(*a).cmp(&p.get(*b)));
        by.find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
    });
    let mut out = Vec::with_capacity(coded.len());
    for (name, data_type, of) in coded {
        let codes: Vec<u32> = of.codes().map_range(0, rows, |c| c);
        let mut one = CodedColumn::default();
        let of_row = order.iter().map(|r| codes.get(*r).copied().filter(|c| *c != 0));
        one.extend_dictionary(of.distinct().to_vec(), of_row)
            .map_err(|e| Error::LimitExceeded(e.to_string()))?;
        out.push(ChunkColumn {
            name,
            data_type,
            values: Values::Coded(one),
        });
    }
    Chunk::new(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The same groups sent in any order are the same rows in the same order, each with its own figure, and keep the same
    /// spelling of a text.
    #[test]
    fn groups_are_told_the_same_whatever_order_they_come_in() {
        type Group = (Option<&'static str>, Option<i64>, f64);
        let groups: [Group; 5] = [
            (Some("club"), Some(3), 1.5),
            (Some("Club"), Some(3), -2.0),
            (None, Some(7), 0.0),
            (Some("bar"), None, 4.0),
            (Some("Club"), Some(1), 8.0),
        ];
        let sent = |by: &[usize]| {
            let of =
                |f: &dyn Fn(&Group) -> CellValue| Values::Cells(by.iter().map(|i| f(&groups[*i])).collect());
            let column = |name: &str, data_type, values| ChunkColumn {
                name: name.into(),
                data_type,
                values,
            };
            let text = |g: &Group| g.0.map_or(CellValue::Null, |t| CellValue::Text(t.into()));
            let number = |g: &Group| g.1.map_or(CellValue::Null, CellValue::Int);
            let chunk = Chunk::new(vec![
                column("name", DataType::String, of(&text)),
                column("key", DataType::Int64, of(&number)),
                column("sum", DataType::Double, of(&|g| CellValue::Real(g.2))),
            ]);
            in_order(chunk.unwrap()).unwrap().into_table().unwrap()
        };
        let first = sent(&[0, 1, 2, 3, 4]);
        for by in [[4, 3, 2, 1, 0], [2, 0, 4, 1, 3], [1, 4, 0, 3, 2]] {
            assert_eq!(sent(&by).columns(), first.columns(), "{by:?}");
        }
        let cells = first.columns();
        for r in 0..groups.len() {
            let is = |g: &Group| {
                let text = g.0.map_or(CellValue::Null, |t| CellValue::Text(t.into()));
                cells[0].values[r] == text && cells[2].values[r] == CellValue::Real(g.2)
            };
            assert!(groups.iter().any(is), "row {r}");
        }
        // the first of two spellings that comes is the one kept
        let keep = |v: Vec<CellValue>| {
            let first = v.iter().find(|x| matches!(x, CellValue::Text(_))).cloned();
            v.iter().map(|_| first.clone().unwrap()).collect::<Vec<_>>()
        };
        let text = |t: &str| CellValue::Text(t.into());
        let one = whatever_came_first(vec![text("club"), text("Club")], keep);
        assert_eq!(one, whatever_came_first(vec![text("Club"), text("club")], keep));
    }

    /// A column coded by [`Coder`] holds the rows the same [`CodedColumn`] does as appending
    /// each chunk's values to it: the same distinct values in the same order and codes, also
    /// when a chunk of another shape (one value per row) comes after packed ones, with −0 and
    /// +0 apart and blanks.
    #[test]
    fn coded_chunks_are_the_appended_ones() {
        let mut seed = 0x2545_F491_4F6C_DD1D_u64;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for round in 0..200 {
            let mut chunks: Vec<Values> = Vec::new();
            for _ in 0..1 + next() % 4 {
                let n = (next() % 50) as usize;
                let with_blanks = next() % 2 == 0;
                let blank: Vec<bool> = if with_blanks {
                    (0..n).map(|_| next() % 5 == 0).collect()
                } else {
                    Vec::new()
                };
                let chunk = match (round % 4, next() % 5) {
                    (_, 0) => Values::Cells(
                        (0..n)
                            .map(|_| match next() % 3 {
                                0 => CellValue::Null,
                                1 => CellValue::Int((next() % 7) as i64),
                                _ => CellValue::Real(0.0),
                            })
                            .collect(),
                    ),
                    (0, _) => Values::Int {
                        // below and past the small numbers' table, negatives too
                        values: (0..n)
                            .map(|_| [-3, 0, 2, 65_535, 65_536, 1 << 40][(next() % 6) as usize])
                            .collect(),
                        blank,
                    },
                    (1, _) => Values::Decimal {
                        values: (0..n).map(|_| (next() % 7) as i64 * 10_000).collect(),
                        blank,
                    },
                    (2, _) => Values::Real {
                        values: (0..n)
                            .map(|_| [0.0, -0.0, 1.5, f64::NAN][(next() % 4) as usize])
                            .collect(),
                        blank,
                    },
                    _ => Values::DateTime {
                        values: (0..n).map(|_| (next() % 7) as f64).collect(),
                        blank,
                    },
                };
                chunks.push(chunk);
            }
            let mut expected = CodedColumn::default();
            for c in &chunks {
                c.clone().append_to(&mut expected).unwrap();
            }
            let first = ChunkColumn {
                name: "c".into(),
                data_type: DataType::Unknown,
                values: chunks[0].clone(),
            };
            let mut coder = Coder::new(&first);
            for c in chunks.clone() {
                coder.push(c).unwrap();
            }
            let Values::Coded(got) = coder.finish().unwrap().values else {
                panic!("not coded")
            };
            let bits =
                |c: &CodedColumn| -> Vec<String> { c.distinct().iter().map(|v| format!("{v:?}")).collect() };
            assert_eq!(bits(&got), bits(&expected), "{chunks:?}");
            assert_eq!(got.codes(), expected.codes(), "{chunks:?}");
        }
    }
}
