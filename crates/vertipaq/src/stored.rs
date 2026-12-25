//! A column's distinct values kept as the file stores them ([MS-XLDM] §2.3.2), each decoded when
//! it is read. A `.dictionary` of ten million texts is about 13 bytes a text in its file and 60
//! once every text is a string of its own, and most queries read none of them: they work on the
//! data ids. [`StoredDictionary::value`] gives what [`crate::parse_dictionary`] decodes, and
//! [`IdDecoder::value`] what [`crate::ids_to_values`] gives.
//! Role: read vertipaq value (incremental)

use std::ops::Range;

use crate::column::{CellValue, ColumnEncoding, EncodingKind, LogicalType, Scale, StorageType, convert};
use crate::cursor::Cursor;
use crate::dictionary::{
    PageInfo, PageStore, RecordHandle, XM_TYPE_LONG, XM_TYPE_REAL, XM_TYPE_STRING, bad_string, check_end,
    decode_string, read_header, read_raw_strings, record_handle,
};
use crate::huffman::HuffmanCode;
use crate::idf::{FIRST_DATA_ID, NULL_DATA_ID};
use crate::{Error, FileKind};

/// Bytes of a `.dictionary` that [`dictionary_head`] reads.
pub const DICTIONARY_HEAD_BYTES: usize = 36;

/// What the first bytes of a `.dictionary` say of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DictionaryHead {
    /// `XM_TYPE_*` tag.
    pub type_tag: i32,
    /// Number of values.
    pub len: u64,
}

/// Reads the head of a `.dictionary` from its first [`DICTIONARY_HEAD_BYTES`] bytes.
pub fn dictionary_head(bytes: &[u8]) -> Result<DictionaryHead, Error> {
    let mut c = Cursor::new(bytes, FileKind::Dictionary);
    let (type_tag, _) = read_header(&mut c)?;
    if !matches!(type_tag, XM_TYPE_LONG | XM_TYPE_REAL | XM_TYPE_STRING) {
        return Err(Error::Unsupported {
            kind: FileKind::Dictionary,
            message: format!("dictionary type {type_tag}"),
        });
    }
    let len = c.u64("value count")?;
    Ok(DictionaryHead { type_tag, len })
}

/// A `.dictionary` file whose values are decoded one at a time.
#[derive(Debug, Clone)]
pub struct StoredDictionary {
    bytes: Vec<u8>,
    len: usize,
    kind: Kind,
}

#[derive(Debug, Clone)]
enum Kind {
    /// Whole numbers of 4 bytes, or 8 (`wide`), from this byte on.
    Long {
        at: usize,
        wide: bool,
    },
    Real {
        at: usize,
    },
    /// The pages' stores, and where the record handles start.
    Text {
        pages: Vec<StoredPage>,
        handles: usize,
    },
}

#[derive(Debug, Clone)]
struct StoredPage {
    info: PageInfo,
    buffer: Range<usize>,
    code: Option<HuffmanCode>,
}

impl StoredDictionary {
    /// Checks the structure of the `.dictionary` file `bytes` and keeps it. `None`: a string
    /// dictionary whose strings do not follow each other in the order of their handles (none was
    /// met), which only [`crate::parse_dictionary`] reads. A string that cannot be decoded is an
    /// error when it is read.
    pub fn open(bytes: Vec<u8>) -> Result<Option<StoredDictionary>, Error> {
        let mut c = Cursor::new(&bytes, FileKind::Dictionary);
        let (type_tag, _) = read_header(&mut c)?;
        let (len, kind) = match type_tag {
            XM_TYPE_LONG | XM_TYPE_REAL => {
                let count = c.u64("value count")?;
                let size = c.u32("element size")?;
                let at = c.pos();
                c.take_array(count, usize::try_from(size).unwrap_or(usize::MAX), "values")?;
                let kind = match (type_tag, size) {
                    (XM_TYPE_LONG, 4) => Kind::Long { at, wide: false },
                    (XM_TYPE_LONG, 8) => Kind::Long { at, wide: true },
                    (XM_TYPE_REAL, 8) => Kind::Real { at },
                    _ => return Err(c.malformed(format!("element size {size} for type {type_tag}"))),
                };
                (count, kind)
            }
            XM_TYPE_STRING => {
                let raw = read_raw_strings(&mut c)?;
                let pages: Vec<StoredPage> = raw
                    .pages
                    .into_iter()
                    .zip(raw.data)
                    .map(|(info, d)| StoredPage {
                        info,
                        buffer: d.at..d.at.saturating_add(d.buffer.len()),
                        code: d.code,
                    })
                    .collect();
                if !in_order(&bytes, &pages, raw.handles) {
                    return Ok(None);
                }
                let handles = raw.handles_at;
                (raw.string_count, Kind::Text { pages, handles })
            }
            other => {
                return Err(Error::Unsupported {
                    kind: FileKind::Dictionary,
                    message: format!("dictionary type {other}"),
                });
            }
        };
        check_end(&c, &bytes)?;
        let len = usize::try_from(len).map_err(|_| Error::LimitExceeded("dictionary values".into()))?;
        Ok(Some(StoredDictionary { bytes, len, kind }))
    }

    /// Number of values.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Bytes it holds in memory.
    pub fn size(&self) -> usize {
        let pages = match &self.kind {
            // (a code's tables, about 5 KiB)
            Kind::Text { pages, .. } => pages.len().saturating_mul(5 << 10),
            Kind::Long { .. } | Kind::Real { .. } => 0,
        };
        self.bytes.capacity().saturating_add(pages)
    }

    /// Value `i` (that of data id [`FIRST_DATA_ID`]` + i`) before its conversion to the column's
    /// type; `None` past the last.
    pub fn value(&self, i: usize) -> Result<Option<CellValue>, Error> {
        if i >= self.len {
            return Ok(None);
        }
        Ok(match &self.kind {
            Kind::Long { at, wide: false } => {
                word::<4>(&self.bytes, *at, i).map(|b| CellValue::Int(i64::from(i32::from_le_bytes(b))))
            }
            Kind::Long { at, wide: true } => {
                word::<8>(&self.bytes, *at, i).map(|b| CellValue::Int(i64::from_le_bytes(b)))
            }
            Kind::Real { at } => {
                word::<8>(&self.bytes, *at, i).map(|b| CellValue::Real(f64::from_le_bytes(b)))
            }
            Kind::Text { .. } => {
                let mut text = String::new();
                self.text(i, &mut Vec::new(), &mut text)?
                    .then_some(CellValue::Text(text))
            }
        })
    }

    /// Puts text `i` in place of what `out` holds, `symbols` a scratch: many texts are read without an
    /// allocation each. `false`: past the last, or not a dictionary of texts.
    pub fn text(&self, i: usize, symbols: &mut Vec<u8>, out: &mut String) -> Result<bool, Error> {
        let Kind::Text { pages, handles } = &self.kind else {
            return Ok(false);
        };
        let handle = |i: usize| {
            let i = Some(i).filter(|i| *i < self.len)?;
            word::<8>(&self.bytes, *handles, i).map(|b| record_handle(&b))
        };
        let Some(h) = handle(i) else {
            return Ok(false);
        };
        let next = i.checked_add(1).and_then(handle).filter(|n| n.page == h.page);
        let page = pages
            .get(h.page as usize)
            .ok_or_else(|| bad_string(h, "missing page"))?;
        let buffer = self.bytes.get(page.buffer.clone()).unwrap_or_default();
        let at = (h.offset, next.map(|n| n.offset));
        decode_string(&page.info, buffer, page.code.as_ref(), at, symbols, out)
            .map(|_| true)
            .map_err(|m| bad_string(h, m))
    }
}

/// The `N` bytes of element `i` of the array that starts at `at`.
fn word<const N: usize>(bytes: &[u8], at: usize, i: usize) -> Option<[u8; N]> {
    let start = i.checked_mul(N)?.checked_add(at)?;
    bytes.get(start..)?.first_chunk::<N>().copied()
}

/// Whether the strings of `pages` follow each other in the order of their record handles, each
/// ending before the next one starts: then the handle after a string's says where it ends, and
/// decoding every string once reads each page once.
fn in_order(bytes: &[u8], pages: &[StoredPage], handles: &[u8]) -> bool {
    let mut last: Option<RecordHandle> = None;
    for h in handles.as_chunks::<8>().0 {
        let h = record_handle(h);
        let Some(page) = pages.get(h.page as usize) else {
            return false;
        };
        let after = match last {
            None => true,
            Some(l) if l.page < h.page => true,
            Some(l) if l.page > h.page => false,
            Some(l) => match page.info.store {
                PageStore::Compressed { .. } => l.offset <= h.offset,
                // the string before ends with its terminator, at the latest just before this one
                PageStore::Uncompressed { .. } => {
                    let end = (h.offset as usize)
                        .checked_sub(1)
                        .and_then(|u| u.checked_mul(2)?.checked_add(page.buffer.start));
                    l.offset < h.offset
                        && end.is_some_and(|e| {
                            e < page.buffer.end && bytes.get(e..e.saturating_add(2)) == Some(&[0, 0])
                        })
                }
            },
        };
        if !after {
            return false;
        }
        last = Some(h);
    }
    true
}

/// The values of a column's data ids, decoded one at a time as [`crate::ids_to_values`] decodes
/// them.
#[derive(Debug, Clone)]
pub struct IdDecoder {
    encoding: ColumnEncoding,
    /// Of a value-encoded column.
    scale: Option<Scale>,
}

impl IdDecoder {
    pub fn new(encoding: ColumnEncoding) -> Result<IdDecoder, Error> {
        let scale = match encoding.kind {
            EncodingKind::Value => Some(Scale::new(encoding.magnitude)?),
            EncodingKind::Hash | EncodingKind::Raw => None,
        };
        Ok(IdDecoder { encoding, scale })
    }

    pub fn encoding(&self) -> ColumnEncoding {
        self.encoding
    }

    /// The value of data id `id`, a text of `dictionary`, in place of what `out` holds
    /// ([`StoredDictionary::text`]); `false`: another value, which [`IdDecoder::value`] gives.
    pub fn text(
        &self,
        id: u32,
        dictionary: &StoredDictionary,
        symbols: &mut Vec<u8>,
        out: &mut String,
    ) -> Result<bool, Error> {
        match id
            .checked_sub(FIRST_DATA_ID)
            .and_then(|i| usize::try_from(i).ok())
        {
            Some(i) if self.encoding.kind == EncodingKind::Hash => dictionary.text(i, symbols, out),
            _ => Ok(false),
        }
    }

    /// `(a, b)` when every data id of `ids` holds the whole number or fixed decimal `a + b * id`: the
    /// ids of a value-encoded column whose scale is a whole number. `None`: another column, an id that
    /// is not a value's among them, or a value that does not fit.
    pub fn linear(&self, ids: std::ops::RangeInclusive<u32>) -> Option<(i64, i64)> {
        let whole = matches!(
            self.encoding.logical_type,
            None | Some(LogicalType::Int64 | LogicalType::Decimal)
        );
        let (lo, hi) = ids.into_inner();
        if self.encoding.kind != EncodingKind::Value
            || self.encoding.storage_type == StorageType::Real
            || !whole
            || lo < FIRST_DATA_ID
            || hi < lo
        {
            return None;
        }
        let b = self.scale.as_ref()?.whole()?;
        // (the values between two that fit do)
        for id in [lo, hi] {
            i64::from(id).checked_add(self.encoding.base_id)?.checked_mul(b)?;
        }
        Some((self.encoding.base_id.checked_mul(b)?, b))
    }

    /// The value of data id `id`. `dictionary`: that of a hash-encoded column (none is needed for
    /// the blank id).
    pub fn value(&self, id: u32, dictionary: Option<&StoredDictionary>) -> Result<CellValue, Error> {
        let v = match (self.encoding.kind, &self.scale) {
            (EncodingKind::Raw, _) => return Ok(CellValue::Int(i64::from(id))),
            _ if id == NULL_DATA_ID => return Ok(CellValue::Null),
            (EncodingKind::Hash, _) => {
                let d = dictionary.ok_or(Error::MissingDictionary)?;
                id.checked_sub(FIRST_DATA_ID)
                    .and_then(|i| usize::try_from(i).ok())
                    .map_or(Ok(None), |i| d.value(i))?
                    .ok_or(Error::DataIdOutOfRange { id, len: d.len() })?
            }
            (EncodingKind::Value, scale) => {
                let n = i64::from(id)
                    .checked_add(self.encoding.base_id)
                    .ok_or(Error::ValueOverflow { id })?;
                match scale {
                    Some(s) => s.apply(n, self.encoding.storage_type, id)?,
                    None => return Err(Error::ValueOverflow { id }),
                }
            }
        };
        Ok(convert(v, self.encoding.logical_type))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::dictionary_file;
    use crate::{
        DictionaryValues, EncodeOptions, LogicalType, StorageType, StringCompression, ids_to_values,
        parse_dictionary,
    };

    /// Pseudo-random numbers below `n` (xorshift).
    fn draws(mut seed: u64) -> impl FnMut(u64) -> u64 {
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) % n
        }
    }

    /// Dictionaries of every kind: whole numbers of 4 and 8 bytes, reals, texts of one or several
    /// character sets, empty ones, plain and compressed pages.
    fn samples() -> Vec<Vec<u8>> {
        let mut below = draws(0x2545_f491_4f6c_dd1d);
        let mut out = Vec::new();
        for round in 0..24usize {
            let n = below(300);
            let values = match round % 4 {
                0 => DictionaryValues::Long((0..n).map(|_| below(1 << 20) as i64 - 4_000).collect()),
                1 => DictionaryValues::Long((0..n).map(|_| below(1 << 40) as i64 - 9_000_000_000).collect()),
                2 => DictionaryValues::Real((0..n).map(|_| below(1 << 30) as f64 / 7.0 - 1e6).collect()),
                _ => {
                    let letters =
                        ["ab", "abcdefgh ", "a\u{e9}\u{20ac}\u{1f600}z", "\u{416}\u{417}"][round / 4 % 4];
                    let letters: Vec<char> = letters.chars().collect();
                    DictionaryValues::Text(
                        (0..n)
                            .map(|_| {
                                (0..below(14))
                                    .map(|_| letters[below(letters.len() as u64) as usize])
                                    .collect()
                            })
                            .collect(),
                    )
                }
            };
            for string_compression in [StringCompression::Never, StringCompression::Always] {
                let options = EncodeOptions {
                    max_page_chars: 1 + below(900),
                    string_compression,
                    ..EncodeOptions::default()
                };
                out.push(dictionary_file(&values, &options));
            }
        }
        out
    }

    fn hash_encoding(tag: i32, logical: Option<LogicalType>) -> ColumnEncoding {
        ColumnEncoding::hash(match tag {
            XM_TYPE_LONG => StorageType::Long,
            XM_TYPE_REAL => StorageType::Real,
            _ => StorageType::String,
        })
        .with_logical_type(logical)
    }

    /// Bit for bit (a NaN equals itself).
    fn same(a: &CellValue, b: &CellValue) -> bool {
        match (a, b) {
            (CellValue::Real(x), CellValue::Real(y)) | (CellValue::DateTime(x), CellValue::DateTime(y)) => {
                x.to_bits() == y.to_bits()
            }
            _ => a == b,
        }
    }

    /// Read one at a time, the values are those of the dictionary decoded whole, whatever type
    /// the column has; ids past the last and the blank id are what they are there.
    #[test]
    fn values_read_one_at_a_time_are_those_decoded_whole() {
        for bytes in samples() {
            let whole = parse_dictionary(&bytes).unwrap();
            let head = dictionary_head(&bytes[..DICTIONARY_HEAD_BYTES]).unwrap();
            assert_eq!((head.type_tag, head.len), (whole.type_tag, whole.len() as u64));
            let stored = StoredDictionary::open(bytes.clone()).unwrap().unwrap();
            assert_eq!(stored.len(), whole.len());
            assert!(stored.size() >= bytes.len());
            // the memory every text is read in
            let (mut symbols, mut text) = (Vec::new(), String::new());
            for logical in [
                None,
                Some(LogicalType::DateTime),
                Some(LogicalType::Decimal),
                Some(LogicalType::Double),
                Some(LogicalType::Boolean),
            ] {
                let encoding = hash_encoding(whole.type_tag, logical);
                let one = IdDecoder::new(encoding).unwrap();
                let last = whole.len() as u32 + FIRST_DATA_ID;
                for id in 0..last + 3 {
                    let all = ids_to_values(&[id], Some(&whole), encoding).map(|v| v[0].clone());
                    let got = one.value(id, Some(&stored));
                    match (&all, &got) {
                        (Ok(a), Ok(b)) => assert!(same(a, b), "id {id}: {a:?} {b:?}"),
                        _ => assert_eq!(all, got, "id {id}"),
                    }
                    let read = one.text(id, &stored, &mut symbols, &mut text).unwrap();
                    let is_text = matches!(got, Ok(CellValue::Text(_)));
                    assert_eq!(read, is_text, "id {id}: {got:?}");
                    if read {
                        assert_eq!(CellValue::Text(text.clone()), got.unwrap(), "id {id}");
                    }
                }
            }
        }
    }

    /// Ids without a dictionary: value-encoded and raw columns.
    #[test]
    fn arithmetic_values_are_those_of_the_ids_together() {
        let ids: Vec<u32> = (0..40).chain([1 << 20, u32::MAX]).collect();
        for (base, magnitude) in [(-2, 1.0), (7, 0.01), (0, 4.0), (-5, 3.0), (i64::MAX - 5, 1.0)] {
            for storage in [StorageType::Long, StorageType::Real] {
                for encoding in [
                    ColumnEncoding::value(base, magnitude, storage),
                    ColumnEncoding::raw(),
                ] {
                    let encoding = encoding.with_logical_type(Some(LogicalType::Decimal));
                    let one = IdDecoder::new(encoding).unwrap();
                    for id in &ids {
                        let all = ids_to_values(&[*id], None, encoding).map(|v| v[0].clone());
                        assert_eq!(one.value(*id, None), all, "{encoding:?} {id}");
                    }
                }
            }
        }
        assert!(IdDecoder::new(ColumnEncoding::value(0, 0.0, StorageType::Long)).is_err());
    }

    /// A damaged file never gives another value than the whole reader: refused when it is opened or
    /// when the value is read, else the same; and the values are never more than the file can hold.
    #[test]
    fn damaged_dictionaries_give_the_same_values_or_an_error() {
        let mut below = draws(0x9e37_79b9_7f4a_7c15);
        let (mut opened, mut refused, mut handed_back) = (0, 0, 0);
        for bytes in samples() {
            for _ in 0..60 {
                let mut bad = bytes.clone();
                for _ in 0..1 + below(3) {
                    let at = below(bad.len() as u64) as usize;
                    bad[at] = below(256) as u8;
                }
                if below(4) == 0 {
                    bad.truncate(below(bad.len() as u64 + 1) as usize);
                }
                let whole = parse_dictionary(&bad);
                let stored = match StoredDictionary::open(bad.clone()) {
                    Err(_) => {
                        assert!(whole.is_err(), "refused, and read whole");
                        refused += 1;
                        continue;
                    }
                    Ok(None) => {
                        handed_back += 1;
                        continue;
                    }
                    Ok(Some(s)) => s,
                };
                opened += 1;
                let values: Vec<Result<Option<CellValue>, Error>> =
                    (0..stored.len()).map(|i| stored.value(i)).collect();
                let units: usize = values
                    .iter()
                    .map(|v| match v {
                        Ok(Some(CellValue::Text(t))) => t.chars().count(),
                        _ => 0,
                    })
                    .sum();
                assert!(
                    units <= bad.len() * 8,
                    "{units} characters of {} bytes",
                    bad.len()
                );
                match whole {
                    Ok(w) => {
                        let ids: Vec<u32> = (0..w.len() as u32).map(|i| i + FIRST_DATA_ID).collect();
                        let all = ids_to_values(&ids, Some(&w), hash_encoding(w.type_tag, None)).unwrap();
                        assert_eq!(all.len(), values.len());
                        for (a, b) in all.iter().zip(&values) {
                            assert!(b.as_ref().is_ok_and(|b| b.as_ref().is_some_and(|b| same(a, b))));
                        }
                    }
                    Err(_) => assert!(
                        values.iter().any(Result::is_err),
                        "a file the whole reader refuses gives every value"
                    ),
                }
            }
        }
        assert!(
            opened > 500 && refused > 200 && handed_back > 20,
            "{opened} {refused} {handed_back}"
        );
    }

    /// What a scale of whole numbers says of a range of ids is what each id's value is; it says nothing
    /// of a range in which a value does not fit, nor of other columns.
    #[test]
    fn linear_values_are_the_values() {
        let encoding = |storage, logical, base_id, magnitude| ColumnEncoding {
            kind: EncodingKind::Value,
            storage_type: storage,
            base_id,
            magnitude,
            logical_type: Some(logical),
        };
        let units = |v| match v {
            CellValue::Int(x) | CellValue::Decimal(x) => x,
            v => panic!("{v:?}"),
        };
        use LogicalType::{DateTime, Decimal, Double, Int64};
        for (logical, base, magnitude) in [
            (Int64, -2, 1.0),
            (Decimal, 498, 0.01),
            (Decimal, 7, 1e-4),
            (Int64, i64::MAX - 1_000, 1.0),
            (Int64, i64::MIN / 10, 0.1),
        ] {
            let d = IdDecoder::new(encoding(StorageType::Long, logical, base, magnitude)).unwrap();
            let (a, b) = d.linear(3..=900).unwrap();
            for id in 3..=900u32 {
                assert_eq!(a + b * i64::from(id), units(d.value(id, None).unwrap()), "{id}");
            }
            assert_eq!(d.linear(2..=900), None, "the blank id");
            let (first, last) = (900, 3);
            assert_eq!(d.linear(first..=last), None);
        }
        let none = |storage, logical, base, magnitude| {
            let d = IdDecoder::new(encoding(storage, logical, base, magnitude)).unwrap();
            assert_eq!(
                d.linear(3..=900),
                None,
                "{storage:?} {logical:?} {base} {magnitude}"
            );
        };
        none(StorageType::Long, Int64, i64::MAX - 500, 1.0);
        none(StorageType::Long, Decimal, i64::MAX / 50, 0.01);
        none(StorageType::Long, Decimal, 0, 3.0);
        none(StorageType::Long, Double, 0, 1.0);
        none(StorageType::Long, DateTime, 0, 1.0);
        none(StorageType::Real, Int64, 0, 1.0);
    }
}
