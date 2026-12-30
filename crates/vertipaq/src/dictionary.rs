//! `.dictionary`: the distinct values of a hash-encoded column ([MS-XLDM] §2.3.2).
//!
//! Dictionary index `i` holds the value of data id [`FIRST_DATA_ID`]` + i`.

use std::sync::atomic::{AtomicUsize, Ordering};

use crate::cursor::Cursor;
use crate::encode::dictionary::on_threads;
use crate::huffman::HuffmanCode;
use crate::idf::FIRST_DATA_ID;
use crate::{Error, FileKind};

/// `XM_TYPE_LONG`.
pub const XM_TYPE_LONG: i32 = 0;
/// `XM_TYPE_REAL`.
pub const XM_TYPE_REAL: i32 = 1;
/// `XM_TYPE_STRING`.
pub const XM_TYPE_STRING: i32 = 2;
/// Hash bin count meaning "no hash table follows" (`XM_HASH_BIN_VECTOR_INVALID_BIN_COUNT`).
pub const INVALID_BIN_COUNT: u64 = u64::MAX;
/// Marker before each page's string store.
pub const PAGE_BEGIN_MARK: [u8; 4] = [0xDD, 0xCC, 0xBB, 0xAA];
/// Marker after each page's string store.
pub const PAGE_END_MARK: [u8; 4] = [0xCD, 0xAB, 0xCD, 0xAB];
/// Character-set mode id of single-character-set Huffman pages.
pub const CHARSET_SINGLE: u32 = 703_121;
/// Character-set mode id of multiple-character-set Huffman pages.
pub const CHARSET_MULTIPLE: u32 = 703_122;

/// Smallest possible page (header, marks, the smaller store header).
const MIN_PAGE_BYTES: usize = 26 + 4 + 24 + 4;

/// The five required hash elements that start every dictionary ([MS-XLDM] §2.3.3.1.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HashHeader {
    pub algorithm: i32,
    pub entry_size: u32,
    pub bin_size: u32,
    pub local_entry_count: u32,
    pub bin_count: u64,
}

/// The decoded values, in data-id order.
#[derive(Debug, Clone, PartialEq)]
pub enum DictionaryValues {
    Long(Vec<i64>),
    Real(Vec<f64>),
    Text(Vec<String>),
}

/// A parsed `.dictionary`.
#[derive(Debug, Clone, PartialEq)]
pub struct Dictionary {
    /// `XM_TYPE_*` tag.
    pub type_tag: i32,
    pub hash: HashHeader,
    /// Element size of a numeric vector (4 or 8), `None` for strings.
    pub element_size: Option<u32>,
    pub values: DictionaryValues,
    /// Store and page headers of a string dictionary.
    pub string_store: Option<StringStore>,
}

/// String-store header (§2.3.2.1.2.3) plus per-page headers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StringStore {
    pub string_count: u64,
    /// Observed 1 even when no page is compressed.
    pub store_compressed: u8,
    pub longest_string: u64,
    pub pages: Vec<PageInfo>,
    pub handles: Vec<RecordHandle>,
}

/// Header of one string page (§2.3.2.1.2.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageInfo {
    pub mask: u64,
    pub contains_nulls: u8,
    pub start_index: u64,
    pub string_count: u64,
    pub store: PageStore,
}

/// The two store variants of a page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PageStore {
    /// NUL-terminated UTF-16LE strings.
    Uncompressed {
        remaining_chars: u64,
        used_chars: u64,
        allocation_bytes: u64,
    },
    /// Huffman-coded strings.
    Compressed {
        total_bits: u32,
        charset_mode: u32,
        charset: Option<u8>,
        decode_bits: u32,
        encode_array: Vec<u8>,
        allocation_bytes: u64,
        buffer_bytes: u64,
    },
}

/// Record handle (§2.3.2.1.3.5): where one string starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecordHandle {
    /// Character offset (uncompressed page) or bit offset (compressed page).
    pub offset: u32,
    pub page: u32,
}

impl Dictionary {
    /// Number of values.
    pub fn len(&self) -> usize {
        match &self.values {
            DictionaryValues::Long(v) => v.len(),
            DictionaryValues::Real(v) => v.len(),
            DictionaryValues::Text(v) => v.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Index of `data_id` in [`Dictionary::values`], if it is a value id in range.
    pub fn index_of(&self, data_id: u32) -> Option<usize> {
        let i = usize::try_from(data_id.checked_sub(FIRST_DATA_ID)?).ok()?;
        (i < self.len()).then_some(i)
    }
}

/// Reads the header every dictionary starts with: its type tag and its hash elements.
pub(crate) fn read_header(c: &mut Cursor<'_>) -> Result<(i32, HashHeader), Error> {
    let type_tag = c.i32("dictionary type")?;
    let hash = HashHeader {
        algorithm: c.i32("hash algorithm")?,
        entry_size: c.u32("hash entry size")?,
        bin_size: c.u32("hash bin size")?,
        local_entry_count: c.u32("local entry count")?,
        bin_count: c.u64("bin count")?,
    };
    if hash.bin_count != INVALID_BIN_COUNT {
        return Err(c.malformed("dictionary carries a hash table (bin count is not -1)"));
    }
    Ok((type_tag, hash))
}

/// Parses a `.dictionary` file and decodes all its values.
pub fn parse_dictionary(bytes: &[u8]) -> Result<Dictionary, Error> {
    let mut c = Cursor::new(bytes, FileKind::Dictionary);
    let (type_tag, hash) = read_header(&mut c)?;
    let (element_size, values, string_store) = match type_tag {
        XM_TYPE_LONG | XM_TYPE_REAL => {
            let count = c.u64("value count")?;
            let size = c.u32("element size")?;
            let data = c.take_array(count, usize::try_from(size).unwrap_or(usize::MAX), "values")?;
            let values = match (type_tag, size) {
                (XM_TYPE_LONG, 4) => DictionaryValues::Long(
                    data.as_chunks::<4>()
                        .0
                        .iter()
                        .map(|b| i64::from(i32::from_le_bytes(*b)))
                        .collect(),
                ),
                (XM_TYPE_LONG, 8) => {
                    DictionaryValues::Long(crate::cursor::words(data).map(|w| w as i64).collect())
                }
                (XM_TYPE_REAL, 8) => {
                    DictionaryValues::Real(crate::cursor::words(data).map(f64::from_bits).collect())
                }
                _ => return Err(c.malformed(format!("element size {size} for type {type_tag}"))),
            };
            (Some(size), values, None)
        }
        XM_TYPE_STRING => {
            let (store, strings) = read_strings(&mut c, bytes.len())?;
            (None, DictionaryValues::Text(strings), Some(store))
        }
        other => {
            return Err(Error::Unsupported {
                kind: FileKind::Dictionary,
                message: format!("dictionary type {other}"),
            });
        }
    };
    check_end(&c, bytes)?;
    Ok(Dictionary {
        type_tag,
        hash,
        element_size,
        values,
        string_store,
    })
}

/// Only zeros may follow what was read.
pub(crate) fn check_end(c: &Cursor<'_>, bytes: &[u8]) -> Result<(), Error> {
    if !bytes.get(c.pos()..).unwrap_or(&[]).iter().all(|&b| b == 0) {
        return Err(c.malformed("trailing bytes after the dictionary"));
    }
    Ok(())
}

/// Raw bytes of a page's store, kept for the decoding pass.
pub(crate) struct PageData<'a> {
    pub(crate) buffer: &'a [u8],
    /// Where `buffer` starts in the file.
    pub(crate) at: usize,
    pub(crate) code: Option<HuffmanCode>,
}

/// A string dictionary's stores as they are in the file, no string decoded yet.
pub(crate) struct RawStrings<'a> {
    pub(crate) string_count: u64,
    store_compressed: u8,
    longest_string: u64,
    pub(crate) pages: Vec<PageInfo>,
    pub(crate) data: Vec<PageData<'a>>,
    /// The record handles, 8 bytes each, and where they start in the file.
    pub(crate) handles: &'a [u8],
    pub(crate) handles_at: usize,
}

/// The record handle in its 8 bytes.
pub(crate) fn record_handle(h: &[u8; 8]) -> RecordHandle {
    RecordHandle {
        offset: u32::from_le_bytes([h[0], h[1], h[2], h[3]]),
        page: u32::from_le_bytes([h[4], h[5], h[6], h[7]]),
    }
}

/// Reads the header of a string page: what it says, its code, and the bytes of the store that follows.
pub(crate) fn read_page_head(c: &mut Cursor<'_>) -> Result<(PageInfo, Option<HuffmanCode>, u64), Error> {
    let mask = c.u64("page mask")?;
    let contains_nulls = c.u8("page contains nulls")?;
    let start_index = c.u64("page start index")?;
    let string_count = c.u64("page string count")?;
    let compressed = c.u8("page compressed flag")?;
    c.expect(&PAGE_BEGIN_MARK, "page begin mark")?;
    let (store, code, bytes) = match compressed {
        0 => {
            let remaining_chars = c.u64("remaining characters")?;
            let used_chars = c.u64("used characters")?;
            let allocation_bytes = c.u64("allocation size")?;
            if used_chars.checked_mul(2).is_none_or(|n| n > allocation_bytes) {
                return Err(c.malformed("used characters exceed the page allocation"));
            }
            let store = PageStore::Uncompressed {
                remaining_chars,
                used_chars,
                allocation_bytes,
            };
            (store, None, allocation_bytes)
        }
        1 => {
            let total_bits = c.u32("store total bits")?;
            let charset_mode = c.u32("character set mode")?;
            let allocation_bytes = c.u64("allocation size")?;
            let charset = match charset_mode {
                CHARSET_SINGLE => Some(c.u8("character set")?),
                CHARSET_MULTIPLE => None,
                other => {
                    return Err(Error::Unsupported {
                        kind: FileKind::Dictionary,
                        message: format!("character set mode {other}"),
                    });
                }
            };
            let decode_bits = c.u32("decode bits")?;
            let encode_array = c.take(128, "encode array")?;
            let code = HuffmanCode::from_encode_array(encode_array).map_err(|m| c.malformed(m))?;
            let buffer_bytes = c.u64("buffer size")?;
            if u64::from(total_bits) > buffer_bytes.saturating_mul(8) {
                return Err(c.malformed("store total bits exceed the buffer"));
            }
            let store = PageStore::Compressed {
                total_bits,
                charset_mode,
                charset,
                decode_bits,
                encode_array: encode_array.to_vec(),
                allocation_bytes,
                buffer_bytes,
            };
            (store, Some(code), buffer_bytes)
        }
        other => return Err(c.malformed(format!("page compressed flag {other}"))),
    };
    let info = PageInfo {
        mask,
        contains_nulls,
        start_index,
        string_count,
        store,
    };
    Ok((info, code, bytes))
}

/// Reads the pages and the record handles of a string dictionary (after its header).
pub(crate) fn read_raw_strings<'a>(c: &mut Cursor<'a>) -> Result<RawStrings<'a>, Error> {
    let string_count = c.u64("string count")?;
    let store_compressed = c.u8("store compressed flag")?;
    let longest_string = c.u64("longest string")?;
    let page_count = c.u64("page count")?;
    if usize::try_from(page_count).map_or(true, |n| n > c.remaining() / MIN_PAGE_BYTES) {
        return Err(c.malformed(format!("page count {page_count} exceeds the file size")));
    }
    let mut pages = Vec::new();
    let mut data = Vec::new();
    for _ in 0..page_count {
        let (info, code, bytes) = read_page_head(c)?;
        let at = c.pos();
        let buffer = match info.store {
            PageStore::Uncompressed { used_chars, .. } => {
                let buffer = c.take_array(bytes, 1, "character buffer")?;
                buffer.get(..(used_chars as usize) * 2).unwrap_or(buffer)
            }
            PageStore::Compressed { .. } => c.take_array(bytes, 1, "compressed strings")?,
        };
        c.expect(&PAGE_END_MARK, "page end mark")?;
        pages.push(info);
        data.push(PageData { buffer, at, code });
    }
    let handle_count = c.u64("record handle count")?;
    let handle_size = c.u32("record handle size")?;
    if handle_size != 8 {
        return Err(c.malformed(format!("record handle size {handle_size}")));
    }
    if handle_count != string_count {
        return Err(c.malformed(format!(
            "{handle_count} record handles for {string_count} strings"
        )));
    }
    let handles_at = c.pos();
    let handles = c.take_array(handle_count, 8, "record handles")?;
    Ok(RawStrings {
        string_count,
        store_compressed,
        longest_string,
        pages,
        data,
        handles,
        handles_at,
    })
}

fn read_strings(c: &mut Cursor<'_>, input_len: usize) -> Result<(StringStore, Vec<String>), Error> {
    let RawStrings {
        string_count,
        store_compressed,
        longest_string,
        pages,
        data,
        handles: raw,
        ..
    } = read_raw_strings(c)?;
    let handles: Vec<RecordHandle> = raw.as_chunks::<8>().0.iter().map(record_handle).collect();
    // Strings are stored in handle order, so a compressed string ends where the next
    // handle of the same page starts (equal offsets: an empty string).
    let mut next_on_page: Vec<Option<usize>> = vec![None; handles.len()];
    let mut last_on_page: Vec<Option<usize>> = vec![None; data.len()];
    for (k, h) in handles.iter().enumerate() {
        let page = h.page as usize;
        let last = last_on_page
            .get_mut(page)
            .ok_or_else(|| c.malformed(format!("record handle names missing page {}", h.page)))?;
        if let Some(prev) = *last
            && let Some(slot) = next_on_page.get_mut(prev)
        {
            *slot = Some(k);
        }
        *last = Some(k);
    }
    let strings = decode_strings(&handles, &next_on_page, (&pages, &data), input_len)?;
    let store = StringStore {
        string_count,
        store_compressed,
        longest_string,
        pages,
        handles,
    };
    Ok((store, strings))
}

/// The error of a string that cannot be decoded.
pub(crate) fn bad_string(h: RecordHandle, m: &str) -> Error {
    Error::Malformed {
        kind: FileKind::Dictionary,
        offset: 0,
        message: format!("string at page {} offset {}: {m}", h.page, h.offset),
    }
}

/// Strings decoded by one thread at a time.
#[cfg(not(test))]
const SHARE: usize = 1 << 14;
#[cfg(test)]
const SHARE: usize = 1 << 8;

/// The string of each handle, on several threads for a column of many texts.
fn decode_strings(
    handles: &[RecordHandle],
    next_on_page: &[Option<usize>],
    (pages, data): (&[PageInfo], &[PageData<'_>]),
    input_len: usize,
) -> Result<Vec<String>, Error> {
    let malformed = |message: String| Error::Malformed {
        kind: FileKind::Dictionary,
        offset: 0,
        message,
    };
    // Decoded output is bounded by the input: codes are at least 1 bit long (the engine gives a
    // dominant symbol a 1-bit code), so at most 8 symbols per compressed byte.
    let budget = AtomicUsize::new(input_len.saturating_mul(8).saturating_add(1024));
    let share = |from: usize| -> Result<Vec<String>, Error> {
        let shared = handles.iter().zip(next_on_page).skip(from).take(SHARE);
        let mut strings = Vec::with_capacity(shared.len());
        let (mut symbols, mut text) = (Vec::new(), String::new());
        for (h, next) in shared {
            let (Some(info), Some(page)) = (pages.get(h.page as usize), data.get(h.page as usize)) else {
                return Err(malformed("record handle names a missing page".into()));
            };
            let next = next.and_then(|n| handles.get(n)).map(|n| n.offset);
            let at = (h.offset, next);
            let code = page.code.as_ref();
            let len = decode_string(info, page.buffer, code, at, &mut symbols, &mut text)
                .map_err(|m| bad_string(*h, m))?;
            budget
                .try_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(len))
                .map_err(|_| Error::LimitExceeded("decoded strings exceed the input bound".into()))?;
            // (its own memory is the text's length, the one decoded into doubles)
            strings.push(text.as_str().to_owned());
        }
        Ok(strings)
    };
    let parts = on_threads(handles.len().div_ceil(SHARE), |i| share(i.saturating_mul(SHARE)));
    let mut strings = Vec::with_capacity(handles.len());
    for part in parts {
        strings.append(&mut part?);
    }
    Ok(strings)
}

/// Puts in `out` the string starting at `offset` in `buffer`, the store of page `info` (`code`: its
/// Huffman code), and returns its length in UTF-16 code units; `next` is the offset of the following
/// string on the same page, `symbols` a scratch.
pub(crate) fn decode_string(
    info: &PageInfo,
    buffer: &[u8],
    code: Option<&HuffmanCode>,
    (offset, next): (u32, Option<u32>),
    symbols: &mut Vec<u8>,
    out: &mut String,
) -> Result<usize, &'static str> {
    out.clear();
    match (&info.store, code) {
        (PageStore::Uncompressed { .. }, _) => {
            let start = (offset as usize)
                .checked_mul(2)
                .filter(|&s| s <= buffer.len())
                .ok_or("character offset past the used characters")?;
            let rest = buffer.get(start..).unwrap_or(&[]);
            let units = rest.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b));
            Ok(push_units(units.take_while(|&u| u != 0), out))
        }
        (
            PageStore::Compressed {
                total_bits, charset, ..
            },
            Some(code),
        ) => {
            let end = next.unwrap_or(*total_bits);
            code.decode_into(buffer, u64::from(offset), u64::from(end), symbols)?;
            Ok(match charset {
                Some(0) if symbols.is_ascii() => {
                    out.push_str(std::str::from_utf8(symbols).map_err(|_| "not a text")?);
                    symbols.len()
                }
                Some(cs) => {
                    let high = u16::from(*cs) << 8;
                    push_units(symbols.iter().map(|&b| high | u16::from(b)), out)
                }
                None => {
                    let units = symbols.as_chunks::<2>().0.iter();
                    push_units(units.map(|b| u16::from_le_bytes(*b)), out)
                }
            })
        }
        (PageStore::Compressed { .. }, None) => Err("compressed page without a code"),
    }
}

/// Appends UTF-16 `units` to `out` (U+FFFD for a surrogate alone); how many they are.
fn push_units(units: impl Iterator<Item = u16>, out: &mut String) -> usize {
    let mut n = 0usize;
    let counted = units.inspect(|_| n = n.saturating_add(1));
    out.extend(char::decode_utf16(counted).map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER)));
    n
}
