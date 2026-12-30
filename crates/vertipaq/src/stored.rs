//! A column's distinct values kept as the file stores them ([MS-XLDM] §2.3.2), each decoded when
//! it is read. A `.dictionary` of ten million texts is about 13 bytes a text in its file and 60
//! once every text is a string of its own, and most queries read none of them: they work on the
//! data ids. [`StoredDictionary::value`] gives what [`crate::parse_dictionary`] decodes, and
//! [`IdDecoder::value`] what [`crate::ids_to_values`] gives.
//! Role: read vertipaq value (incremental)

use std::collections::HashMap;
use std::ops::Range;

use bicraft_env::aside::FileBytes;

use crate::column::{CellValue, ColumnEncoding, EncodingKind, LogicalType, Scale, StorageType, convert};
use crate::cursor::Cursor;
use crate::dictionary::{
    PAGE_END_MARK, PageInfo, PageStore, RecordHandle, XM_TYPE_LONG, XM_TYPE_REAL, XM_TYPE_STRING, bad_string,
    check_end, decode_string, read_header, read_page_head, read_raw_strings, record_handle,
};
use crate::encode::{on_threads, unwritten};
use crate::huffman::{FEW, HuffmanCode, Starts};
use crate::idf::{FIRST_DATA_ID, NULL_DATA_ID};
use crate::{Error, FileKind, TextPool};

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

    /// The file it was opened on.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Number of values.
    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// The numbers of its values as they are stored, each in eight bytes, and whether they are doubles
    /// (else whole numbers); `None`: texts, or numbers of four bytes.
    pub fn numbers(&self) -> Option<(&[[u8; 8]], bool)> {
        let (at, real) = match self.kind {
            Kind::Real { at } => (at, true),
            Kind::Long { at, wide: true } => (at, false),
            Kind::Long { wide: false, .. } | Kind::Text { .. } => return None,
        };
        let end = self.len.checked_mul(8)?.checked_add(at)?;
        Some((self.bytes.get(at..end)?.as_chunks().0, real))
    }

    /// The whole numbers of its values when it stores each in four bytes.
    pub fn short_numbers(&self) -> Option<&[[u8; 4]]> {
        let Kind::Long { at, wide: false } = self.kind else {
            return None;
        };
        let end = self.len.checked_mul(4)?.checked_add(at)?;
        Some(self.bytes.get(at..end)?.as_chunks().0)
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

    /// Whether the values are texts.
    pub fn is_text(&self) -> bool {
        matches!(self.kind, Kind::Text { .. })
    }

    /// Adds text `i` to `out`, a byte for each character, when all of them are ASCII; `false`: they are not, or
    /// there is no such text, and `out` is as it was.
    pub fn push_ascii(&self, i: usize, out: &mut Vec<u8>) -> Result<bool, Error> {
        self.push_ascii_start(i, usize::MAX, out)
    }

    /// [`StoredDictionary::push_ascii`] of the first `most` characters of the text: the others are not read, whatever
    /// they are.
    pub fn push_ascii_start(&self, i: usize, most: usize, out: &mut Vec<u8>) -> Result<bool, Error> {
        let Some((page, buffer, (offset, next), h)) = self.place(i)? else {
            return Ok(false);
        };
        let from = out.len();
        match (&page.info.store, &page.code) {
            (
                PageStore::Compressed {
                    total_bits, charset, ..
                },
                Some(code),
            ) => {
                let bits = (u64::from(offset), u64::from(next.unwrap_or(*total_bits)));
                // (two symbols for each character of a page of several sets)
                let most = if charset.is_some() {
                    most
                } else {
                    most.saturating_mul(2)
                };
                if let Err(m) = code.decode_onto(buffer, bits, most, out) {
                    out.truncate(from);
                    return Err(bad_string(h, m));
                }
                let read = out.get_mut(from..).unwrap_or(&mut []);
                match charset {
                    Some(0) => {}
                    Some(_) => read.fill(u8::MAX),
                    // (two bytes for each character)
                    None => {
                        let units = read.len() / 2;
                        for i in 0..units {
                            let unit = match read.get(2 * i..2 * i + 2) {
                                Some([low, 0]) => *low,
                                _ => u8::MAX,
                            };
                            if let Some(o) = read.get_mut(i) {
                                *o = unit;
                            }
                        }
                        out.truncate(from + units);
                    }
                }
            }
            (PageStore::Uncompressed { .. }, _) => {
                let rest = (offset as usize).checked_mul(2).and_then(|at| buffer.get(at..));
                let rest = rest.ok_or_else(|| bad_string(h, "character offset past the used characters"))?;
                let units = rest
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .take_while(|u| **u != [0, 0])
                    .take(most);
                // (a character past 255 reads as one that is no ASCII either)
                out.extend(units.map(|[low, high]| if *high == 0 { *low } else { u8::MAX }));
            }
            _ => return Ok(false),
        }
        let ascii = out.get(from..).is_some_and(<[u8]>::is_ascii);
        if !ascii {
            out.truncate(from);
        }
        Ok(ascii)
    }

    /// [`StoredDictionary::push_ascii_start`] of the texts from `from` on, `n` at most, with where each ends: how many
    /// were added before one that is not all ASCII there, or is told in another way.
    pub fn push_ascii_starts(
        &self,
        (from, n): (usize, usize),
        most: usize,
        out: &mut Vec<u8>,
        ends: &mut Vec<u32>,
    ) -> Result<usize, Error> {
        let Kind::Text { pages, handles } = &self.kind else {
            return Ok(0);
        };
        let n = n.min(self.len.saturating_sub(from));
        let at = |i: usize| word::<8>(&self.bytes, *handles, i).map(|b| record_handle(&b));
        if most > FEW {
            for k in 0..n {
                if !self.push_ascii_start(from.saturating_add(k), most, out)? {
                    return Ok(k);
                }
                ends.push(u32::try_from(out.len()).unwrap_or(u32::MAX));
            }
            return Ok(n);
        }
        let mut next = at(from);
        // (the page of the text before, with its code)
        let mut held: Option<(u32, &[u8], &HuffmanCode, u32)> = None;
        for k in 0..n {
            let i = from.saturating_add(k);
            let Some(h) = next else { return Ok(k) };
            next = match i.checked_add(1) {
                Some(i) if i < self.len => at(i),
                _ => None,
            };
            if held.is_none_or(|p| p.0 != h.page) {
                held = pages.get(h.page as usize).and_then(|page| {
                    let PageStore::Compressed {
                        total_bits,
                        charset: Some(0),
                        ..
                    } = &page.info.store
                    else {
                        return None;
                    };
                    let buffer = self.bytes.get(page.buffer.clone())?;
                    Some((h.page, buffer, page.code.as_ref()?, *total_bits))
                });
            }
            let few = held.and_then(|(page, buffer, code, total)| {
                let end = next.filter(|n| n.page == page).map_or(total, |n| n.offset);
                let mut some = [0u8; FEW + 1];
                let bits = (h.offset.into(), end.into());
                let (len, _) = code.decode_few(buffer, bits, most, &mut some)?;
                if !some.get(..len)?.is_ascii() {
                    return None;
                }
                // (as many bytes each time: a copy of so few is no call)
                let end = out.len() + len;
                out.extend_from_slice(&some);
                out.truncate(end);
                Some(())
            });
            if few.is_none() && !self.push_ascii_start(i, most, out)? {
                return Ok(k);
            }
            ends.push(u32::try_from(out.len()).unwrap_or(u32::MAX));
        }
        Ok(n)
    }

    /// The number that `seen` gives the first [`Beginnings::most`] characters of each of the texts from `from` on, `n`
    /// at most: how many were told before one that is not all ASCII there, or is told in another way.
    pub fn beginnings(
        &self,
        (from, n): (usize, usize),
        seen: &mut Beginnings,
        out: &mut Vec<u16>,
    ) -> Result<usize, Error> {
        let Kind::Text { pages, handles } = &self.kind else {
            return Ok(0);
        };
        let n = n.min(self.len.saturating_sub(from));
        let at = |i: usize| word::<8>(&self.bytes, *handles, i).map(|b| record_handle(&b));
        let mut next = at(from);
        let mut held: Option<(&[u8], &HuffmanCode, u32)> = None;
        let mut page = None;
        for k in 0..n {
            let i = from.saturating_add(k);
            let Some(h) = next else { return Ok(k) };
            next = match i.checked_add(1) {
                Some(i) if i < self.len => at(i),
                _ => None,
            };
            if page != Some(h.page) {
                page = Some(h.page);
                held = pages.get(h.page as usize).and_then(|page| {
                    let PageStore::Compressed {
                        total_bits,
                        charset: Some(0),
                        ..
                    } = &page.info.store
                    else {
                        return None;
                    };
                    let buffer = self.bytes.get(page.buffer.clone())?;
                    Some((buffer, page.code.as_ref()?, *total_bits))
                });
                // (a page read on from the texts before keeps its beginnings)
                if seen.page != page {
                    seen.page = page;
                    seen.starts.clear();
                }
            }
            let Some((buffer, code, total)) = held else {
                return Ok(k);
            };
            let end = next.filter(|n| n.page == h.page).map_or(total, |n| n.offset);
            let bits = (u64::from(h.offset), u64::from(end));
            if let Some(number) = seen.starts.met(buffer, bits) {
                out.push(number);
                continue;
            }
            let mut some = [0u8; FEW + 1];
            let Some((len, took)) = code.decode_few(buffer, bits, seen.most, &mut some) else {
                return Ok(k);
            };
            let Some(text) = some.get(..len).filter(|t| t.is_ascii()) else {
                return Ok(k);
            };
            let Some(number) = seen.number(text) else {
                return Ok(k);
            };
            if len == seen.most {
                seen.starts.note(buffer, bits, took, number);
            }
            out.push(number);
        }
        Ok(n)
    }

    /// Puts text `i` in place of what `out` holds, `symbols` a scratch: many texts are read without an
    /// allocation each. `false`: past the last, or not a dictionary of texts.
    pub fn text(&self, i: usize, symbols: &mut Vec<u8>, out: &mut String) -> Result<bool, Error> {
        let Some((page, buffer, at, h)) = self.place(i)? else {
            return Ok(false);
        };
        decode_string(&page.info, buffer, page.code.as_ref(), at, symbols, out)
            .map(|_| true)
            .map_err(|m| bad_string(h, m))
    }

    /// Whether [`StoredDictionary::text`] `i` is `text`; `symbols` and `held`: scratches.
    pub fn holds(
        &self,
        i: usize,
        text: &str,
        symbols: &mut Vec<u8>,
        held: &mut String,
    ) -> Result<bool, Error> {
        // (an ASCII text on a page of one character set has a symbol a byte: nothing to put together)
        if let Some((page, buffer, (offset, Some(next)), h)) = self.place(i)?
            && let (PageStore::Compressed { charset: Some(0), .. }, Some(code)) =
                (&page.info.store, &page.code)
            && text.is_ascii()
        {
            code.decode_into(buffer, u64::from(offset), u64::from(next), symbols)
                .map_err(|m| bad_string(h, m))?;
            return Ok(symbols == text.as_bytes());
        }
        Ok(self.text(i, symbols, held)? && held == text)
    }

    /// The page of text `i`, its store, where the text and the next one start in it, and its handle; `None`:
    /// past the last, or not a dictionary of texts.
    #[allow(clippy::type_complexity)]
    fn place(
        &self,
        i: usize,
    ) -> Result<Option<(&StoredPage, &[u8], (u32, Option<u32>), RecordHandle)>, Error> {
        let Kind::Text { pages, handles } = &self.kind else {
            return Ok(None);
        };
        let handle = |i: usize| {
            let i = Some(i).filter(|i| *i < self.len)?;
            word::<8>(&self.bytes, *handles, i).map(|b| record_handle(&b))
        };
        let Some(h) = handle(i) else {
            return Ok(None);
        };
        let next = i.checked_add(1).and_then(handle).filter(|n| n.page == h.page);
        let page = pages
            .get(h.page as usize)
            .ok_or_else(|| bad_string(h, "missing page"))?;
        let buffer = self.bytes.get(page.buffer.clone()).unwrap_or_default();
        Ok(Some((page, buffer, (h.offset, next.map(|n| n.offset)), h)))
    }
}

/// Whether `file`, a `.dictionary` written here, holds `texts` in their order. It is read a page at a time from where it
/// is ([`FileBytes`]), a page a thread: a file set aside is never whole in memory.
pub fn dictionary_holds(file: &FileBytes, texts: &TextPool) -> Result<bool, Error> {
    let read = |range: Range<usize>| file.read_range(range).map_err(unwritten);
    let upto = |at: usize, n: usize| at..at.saturating_add(n).min(file.len());
    let head = read(upto(0, TEXTS_HEAD))?;
    let mut c = Cursor::new(&head, FileKind::Dictionary);
    let (type_tag, _) = read_header(&mut c)?;
    let (count, _, _) = (
        c.u64("string count")?,
        c.u8("store compressed flag")?,
        c.u64("longest string")?,
    );
    let pages = c.u64("page count")?;
    if type_tag != XM_TYPE_STRING || count != texts.len() as u64 {
        return Ok(false);
    }
    // where each page is, one after the other: its texts, its store and what says how it is read
    let (mut at, mut first, mut found) = (c.pos(), 0usize, Vec::new());
    for _ in 0..pages {
        let head = read(upto(at, PAGE_HEAD))?;
        let mut c = Cursor::new(&head, FileKind::Dictionary);
        let (info, code, bytes) = read_page_head(&mut c)?;
        let from = at.saturating_add(c.pos());
        let end = usize::try_from(bytes).ok().and_then(|n| from.checked_add(n));
        let end = end.ok_or_else(|| c.malformed("page size"))?;
        at = end.saturating_add(PAGE_END_MARK.len());
        let here = usize::try_from(info.string_count).unwrap_or(usize::MAX);
        if info.start_index != first as u64 || *read(end..at)? != PAGE_END_MARK {
            return Ok(false);
        }
        found.push((first, here, from..end, info, code));
        first = first.saturating_add(here);
    }
    // the record handles: as many as texts, and nothing after them
    let head = read(upto(at, HANDLES_HEAD))?;
    let mut c = Cursor::new(&head, FileKind::Dictionary);
    let handles = (c.u64("record handle count")?, c.u32("record handle size")?);
    let handles_at = at.saturating_add(HANDLES_HEAD);
    let end = texts.len().checked_mul(8).and_then(|n| n.checked_add(handles_at));
    if handles != (count, 8) || first != texts.len() || end != Some(file.len()) {
        return Ok(false);
    }
    let same = on_threads(found.len(), |p| {
        let Some((first, count, store, info, code)) = found.get(p) else {
            return Ok(false);
        };
        let from = handles_at.saturating_add(first.saturating_mul(8));
        let handles = read(from..from.saturating_add(count.saturating_mul(8)))?;
        let mut bytes = read(store.clone())?.into_owned();
        let buffer = match info.store {
            PageStore::Uncompressed { used_chars, .. } => {
                let used = usize::try_from(used_chars).ok().and_then(|n| n.checked_mul(2));
                0..used.unwrap_or(usize::MAX).min(bytes.len())
            }
            PageStore::Compressed { .. } => 0..bytes.len(),
        };
        // the page by itself, the only one of its dictionary
        let handles_at = bytes.len();
        for h in handles.as_chunks::<8>().0 {
            let h = record_handle(h);
            if h.page as usize != p {
                return Ok(false);
            }
            bytes.extend_from_slice(&h.offset.to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        let pages = vec![StoredPage {
            info: info.clone(),
            buffer,
            code: code.clone(),
        }];
        if !in_order(&bytes, &pages, bytes.get(handles_at..).unwrap_or_default()) {
            return Ok(false);
        }
        let page = StoredDictionary {
            bytes,
            len: *count,
            kind: Kind::Text {
                pages,
                handles: handles_at,
            },
        };
        let (mut symbols, mut text) = (Vec::new(), String::new());
        for i in 0..*count {
            let given = texts.get(first.saturating_add(i)).unwrap_or_default();
            if !page.holds(i, given, &mut symbols, &mut text)? {
                return Ok(false);
            }
        }
        Ok(true)
    });
    same.into_iter().try_fold(true, |all, one| Ok(all && one?))
}

/// Bytes read for what precedes the first page of a dictionary of texts.
const TEXTS_HEAD: usize = 64;
/// Bytes read for what precedes the store of a page, its code included.
const PAGE_HEAD: usize = 512;
/// The count and the size of the record handles.
const HANDLES_HEAD: usize = 12;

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

/// The different beginnings of some texts, numbered from 1 as they are met.
pub struct Beginnings {
    most: usize,
    texts: Vec<Box<[u8]>>,
    numbers: HashMap<Box<[u8]>, u16>,
    /// More of them are not numbered.
    room: usize,
    page: Option<u32>,
    starts: Starts,
}

impl Beginnings {
    /// Those of `most` characters, [`FEW`] at most, no more than `room` different ones.
    pub fn new(most: usize, room: usize) -> Beginnings {
        Beginnings {
            most: most.min(FEW),
            texts: Vec::new(),
            numbers: HashMap::new(),
            room: room.min(usize::from(u16::MAX) - 1),
            page: None,
            starts: Starts::new(),
        }
    }

    /// The characters of each: one shorter than asked for is a whole text.
    pub fn texts(&self) -> &[Box<[u8]>] {
        &self.texts
    }

    /// The number of `text`; `None`: there are too many.
    pub fn number(&mut self, text: &[u8]) -> Option<u16> {
        if let Some(k) = self.numbers.get(text) {
            return Some(*k);
        }
        if self.texts.len() >= self.room {
            return None;
        }
        self.texts.push(text.into());
        let k = u16::try_from(self.texts.len()).ok()?;
        self.numbers.insert(text.into(), k);
        Some(k)
    }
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
                    // (added to what is there, and nothing when some character is not ASCII)
                    let mut all = b"before".to_vec();
                    let i = id.wrapping_sub(FIRST_DATA_ID) as usize;
                    let pushed = stored.push_ascii(i, &mut all).unwrap();
                    assert_eq!(pushed, read && text.is_ascii(), "id {id}: {text:?}");
                    let want = if pushed { text.as_str() } else { "" };
                    assert_eq!(all, format!("before{want}").into_bytes(), "id {id}");
                    // (its first characters alone, whatever comes after them)
                    for most in [0, 1, 3, 9] {
                        let mut some = b"before".to_vec();
                        let start: String = text.chars().take(most).collect();
                        let pushed = stored.push_ascii_start(i, most, &mut some).unwrap();
                        assert_eq!(pushed, read && start.is_ascii(), "id {id}: {text:?} {most}");
                        let want = if pushed { start.as_str() } else { "" };
                        assert_eq!(some, format!("before{want}").into_bytes(), "id {id} {most}");
                    }
                }
            }
        }
    }

    /// The starts of many texts read together are those read one by one, up to a text that is not ASCII there.
    #[test]
    fn starts_read_together_are_those_read_one_by_one() {
        let (mut met, mut told) = (0, 0);
        for bytes in samples() {
            let Some(stored) = StoredDictionary::open(bytes)
                .unwrap()
                .filter(StoredDictionary::is_text)
            else {
                continue;
            };
            for most in [0, 1, 3, 4, 9, 16, 17, usize::MAX] {
                let (mut all, mut ends, mut at) = (Vec::new(), Vec::new(), 0);
                while at < stored.len() {
                    let n = stored
                        .push_ascii_starts((at, stored.len()), most, &mut all, &mut ends)
                        .unwrap();
                    at += n;
                    met += n;
                    if at < stored.len() {
                        assert!(
                            !stored.push_ascii_start(at, most, &mut Vec::new()).unwrap(),
                            "{at}"
                        );
                        ends.push(all.len() as u32);
                        at += 1;
                    }
                }
                assert_eq!(ends.len(), stored.len());
                // (and numbered by their beginnings, a few or many at once)
                if most <= FEW {
                    let mut seen = Beginnings::new(most, 1 << 12);
                    let (mut numbers, mut at) = (Vec::new(), 0);
                    while at < stored.len() {
                        let n = stored.beginnings((at, 7 + at), &mut seen, &mut numbers).unwrap();
                        at += n;
                        if n == 0 {
                            numbers.push(0);
                            at += 1;
                        }
                    }
                    for (i, k) in numbers.iter().enumerate().filter(|(_, k)| **k != 0) {
                        let mut own = Vec::new();
                        assert!(stored.push_ascii_start(i, most, &mut own).unwrap());
                        assert_eq!(&*seen.texts()[usize::from(*k) - 1], own.as_slice(), "{i} {most}");
                        told += 1;
                    }
                }
                let mut from = 0;
                for (i, end) in ends.iter().enumerate() {
                    let mut own = Vec::new();
                    stored.push_ascii_start(i, most, &mut own).unwrap();
                    assert_eq!(all.get(from..*end as usize), Some(own.as_slice()), "{i} {most}");
                    from = *end as usize;
                }
            }
        }
        assert!(met > 100 && told > 100, "{met} {told}");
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

    /// A dictionary read a page at a time is that of its texts, in memory and set aside, and of no others; a
    /// damaged one is another one or an error.
    #[test]
    fn a_dictionary_read_by_pages_holds_its_texts() {
        let dir = crate::tempdir::TempDir::new("dictionary-pages");
        let aside = bicraft_env::aside::SetAside::new(dir.to_path_buf(), 0);
        let mut next = draws(17);
        for (count, wide) in [(70_000usize, false), (9_000, true), (3, false)] {
            let texts: Vec<String> = (0..count)
                .map(|i| match wide && i % 5 == 0 {
                    true => format!("é{i} \u{4e00}{}", next(1000)),
                    false => format!("text {i} {}", next(1 << 40)),
                })
                .collect();
            let cells = texts.iter().map(|t| CellValue::Text(t.clone())).collect();
            let column = crate::CodedColumn::from_values(cells).unwrap();
            let pool = TextPool::of_column(&column).unwrap();
            for string_compression in [StringCompression::WhenSmaller, StringCompression::Never] {
                let options = EncodeOptions {
                    string_compression,
                    max_page_chars: 40_000,
                    ..EncodeOptions::default()
                };
                let file_of =
                    |texts: &[String]| dictionary_file(&DictionaryValues::Text(texts.to_vec()), &options);
                let file = file_of(&texts);
                assert!(dictionary_holds(&file.clone().into(), &pool).unwrap());
                let there = aside.keep(file.clone());
                assert_eq!(there.is_aside(), file.len() > 256 << 10);
                assert!(dictionary_holds(&there, &pool).unwrap());
                let mut others = texts.clone();
                others[count / 2].push('x');
                assert!(!dictionary_holds(&file_of(&others).into(), &pool).unwrap());
                assert!(!dictionary_holds(&file_of(&texts[1..]).into(), &pool).unwrap());
                for _ in 0..40 {
                    let mut bad = file.clone();
                    let at = next(bad.len() as u64) as usize;
                    bad[at] ^= 1 << next(8);
                    // (what says nothing of the texts may change: they are then the same)
                    if let Ok(true) = dictionary_holds(&bad.clone().into(), &pool) {
                        let read = StoredDictionary::open(bad).unwrap().unwrap();
                        let of = |i: usize| read.value(i).unwrap();
                        assert!((0..count).all(|i| of(i) == Some(CellValue::Text(texts[i].clone()))));
                    }
                    let mut cut = file.clone();
                    cut.truncate(next(file.len() as u64) as usize);
                    assert!(!matches!(dictionary_holds(&cut.into(), &pool), Ok(true)));
                }
            }
        }
    }
}
