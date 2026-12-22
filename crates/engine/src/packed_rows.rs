//! Rows of JSON values packed in one buffer, for a whole result kept in memory while windows are
//! cut from it (`visual_rows::Held`, G246): each value takes its own bytes and one of tag instead
//! of a `Value` (72 bytes on 64-bit systems), and a row is read back alone, exactly as it was.
//! Role: store row

use serde_json::Value;

/// Rows packed one after the other.
#[derive(Debug, Default)]
pub(crate) struct Packed {
    bytes: Vec<u8>,
    /// Where each row ends in `bytes`.
    ends: Vec<usize>,
    /// The values kept as they are (an object, an array inside a row), numbered.
    odd: Vec<Value>,
}

const NULL: u8 = 0;
const FALSE: u8 = 1;
const TRUE: u8 = 2;
const INT: u8 = 3;
const UINT: u8 = 4;
const REAL: u8 = 5;
const TEXT: u8 = 6;
const ROW: u8 = 7;
const ODD: u8 = 8;

impl Packed {
    /// `rows` packed, each freed once packed.
    pub(crate) fn of(rows: Vec<Value>) -> Packed {
        let mut p = Packed {
            ends: Vec::with_capacity(rows.len()),
            ..Packed::default()
        };
        for row in rows {
            match row {
                Value::Array(cells) if u32::try_from(cells.len()).is_ok() => {
                    p.head(ROW, cells.len());
                    for x in cells {
                        p.value(x);
                    }
                }
                x => p.value(x),
            }
            p.ends.push(p.bytes.len());
        }
        p.bytes.shrink_to_fit();
        p
    }

    /// A tag and a length (at most `u32::MAX`, checked by the callers).
    fn head(&mut self, tag: u8, n: usize) {
        self.bytes.push(tag);
        self.bytes
            .extend_from_slice(&u32::try_from(n).unwrap_or(u32::MAX).to_le_bytes());
    }

    fn value(&mut self, x: Value) {
        let mut word = |tag: u8, w: [u8; 8]| {
            self.bytes.push(tag);
            self.bytes.extend_from_slice(&w);
        };
        match &x {
            Value::Null => return self.bytes.push(NULL),
            Value::Bool(b) => return self.bytes.push(if *b { TRUE } else { FALSE }),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    return word(INT, i.to_le_bytes());
                }
                if let Some(u) = n.as_u64() {
                    return word(UINT, u.to_le_bytes());
                }
                if let Some(f) = n.as_f64() {
                    return word(REAL, f.to_le_bytes());
                }
            }
            Value::String(t) if u32::try_from(t.len()).is_ok() => {
                self.head(TEXT, t.len());
                return self.bytes.extend_from_slice(t.as_bytes());
            }
            _ => {}
        }
        self.head(ODD, self.odd.len());
        self.odd.push(x);
    }

    /// Rows held.
    pub(crate) fn len(&self) -> usize {
        self.ends.len()
    }

    /// The bytes held in memory.
    pub(crate) fn size(&self) -> usize {
        self.odd
            .iter()
            .map(crate::visual_rows::bytes)
            .fold(self.bytes.len(), usize::saturating_add)
            .saturating_add(self.ends.len().saturating_mul(size_of::<usize>()))
    }

    /// The bytes of row `i`.
    fn row(&self, i: usize) -> Option<Reader<'_>> {
        let from = match i.checked_sub(1) {
            Some(k) => *self.ends.get(k)?,
            None => 0,
        };
        Some(Reader {
            left: self.bytes.get(from..*self.ends.get(i)?)?,
            odd: &self.odd,
        })
    }

    /// Row `i`.
    pub(crate) fn get(&self, i: usize) -> Option<Value> {
        self.row(i)?.value()
    }

    /// The first cell of row `i`.
    pub(crate) fn first(&self, i: usize) -> Option<Value> {
        let mut r = self.row(i)?;
        if r.byte()? != ROW || r.length()? == 0 {
            return None;
        }
        r.value()
    }

    /// The rows `at`, in that order (null for a row not held).
    pub(crate) fn pick(&self, at: &[usize]) -> Value {
        Value::Array(at.iter().map(|i| self.get(*i).unwrap_or(Value::Null)).collect())
    }
}

/// What is left to read of a row.
struct Reader<'a> {
    left: &'a [u8],
    odd: &'a [Value],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (a, b) = self.left.split_at_checked(n)?;
        self.left = b;
        Some(a)
    }

    fn byte(&mut self) -> Option<u8> {
        self.take(1)?.first().copied()
    }

    fn length(&mut self) -> Option<usize> {
        usize::try_from(u32::from_le_bytes(self.take(4)?.try_into().ok()?)).ok()
    }

    fn word(&mut self) -> Option<[u8; 8]> {
        self.take(8)?.try_into().ok()
    }

    /// The next value; a row's cells are never rows ([`Packed::of`]).
    fn value(&mut self) -> Option<Value> {
        match self.byte()? {
            ROW => {
                let n = self.length()?;
                let mut cells = Vec::with_capacity(n.min(self.left.len()));
                for _ in 0..n {
                    let tag = self.byte()?;
                    cells.push(self.cell(tag)?);
                }
                Some(Value::Array(cells))
            }
            tag => self.cell(tag),
        }
    }

    fn cell(&mut self, tag: u8) -> Option<Value> {
        Some(match tag {
            NULL => Value::Null,
            FALSE => Value::Bool(false),
            TRUE => Value::Bool(true),
            INT => i64::from_le_bytes(self.word()?).into(),
            UINT => u64::from_le_bytes(self.word()?).into(),
            REAL => f64::from_le_bytes(self.word()?).into(),
            TEXT => {
                let n = self.length()?;
                std::str::from_utf8(self.take(n)?).ok()?.into()
            }
            ODD => {
                let i = self.length()?;
                self.odd.get(i)?.clone()
            }
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn a_packed_row_reads_back_as_it_was() {
        let rows = vec![
            json!([1, -7, u64::MAX, 0.1, 1.0, -0.0, "é\u{0}x", "", null, true, false]),
            json!([]),
            json!([{"a": [1, 2.5]}, [1, [2]], "after"]),
            json!("a row that is not one"),
            Value::Null,
            json!([5e-324, f64::MAX, i64::MIN]),
        ];
        let p = Packed::of(rows.clone());
        assert_eq!(p.len(), rows.len());
        let all: Vec<usize> = (0..rows.len()).collect();
        // compared as texts too: 1 and 1.0, 0.0 and -0.0 are told apart
        assert_eq!(p.pick(&all).to_string(), Value::Array(rows.clone()).to_string());
        assert_eq!(p.pick(&all), Value::Array(rows.clone()));
        assert_eq!(p.pick(&[5, 0, 99]), json!([rows[5], rows[0], null]));
        for (i, r) in rows.iter().enumerate() {
            assert_eq!(p.first(i).as_ref(), r.get(0), "{r}");
        }
        assert!(p.first(99).is_none() && p.get(99).is_none());
    }
}
