//! `.dictionary` writer ([MS-XLDM] §2.3.2), the inverse of [`crate::parse_dictionary`].

use std::sync::atomic::{AtomicUsize, Ordering};

use super::huffman::limited_code_lengths;
use super::ids::Entries;
use super::{EncodeOptions, StringCompression};
use crate::Error;
use crate::dictionary::{
    CHARSET_MULTIPLE, CHARSET_SINGLE, INVALID_BIN_COUNT, PAGE_BEGIN_MARK, PAGE_END_MARK, XM_TYPE_LONG,
    XM_TYPE_REAL, XM_TYPE_STRING,
};
use crate::huffman::{BitWriter, HuffmanCode};

/// A written dictionary and the facts the metadata needs.
pub(super) struct Written {
    pub bytes: Vec<u8>,
    pub len: u64,
    /// 4 or 8 for long dictionaries, 8 for reals, `None` for strings.
    pub element_size: Option<u32>,
    /// Longest string in UTF-16 units.
    pub longest: u64,
    /// UTF-16 units stored, terminators included (uncompressed pages).
    pub used_chars: u64,
    /// Huffman-compressed pages and the sum of their buffer sizes in bytes.
    pub compressed_pages: u64,
    pub compressed_bytes: u64,
}

/// Hash headers Desktop writes: (algorithm, entry size, bin size, local entries).
const LONG_HASH: (i32, u32, u32, u32) = (-1, 8, 64, 6);
/// Long dictionaries with 8-byte elements (observed on engine-written columns of large values).
const WIDE_LONG_HASH: (i32, u32, u32, u32) = (-1, 16, 64, 3);
const REAL_HASH: (i32, u32, u32, u32) = (-1, 16, 64, 3);
const STRING_HASH: (i32, u32, u32, u32) = (0, 8, 64, 6);

fn header(out: &mut Vec<u8>, type_tag: i32, h: (i32, u32, u32, u32)) {
    out.extend_from_slice(&type_tag.to_le_bytes());
    out.extend_from_slice(&h.0.to_le_bytes());
    out.extend_from_slice(&h.1.to_le_bytes());
    out.extend_from_slice(&h.2.to_le_bytes());
    out.extend_from_slice(&h.3.to_le_bytes());
    out.extend_from_slice(&INVALID_BIN_COUNT.to_le_bytes());
}

pub(super) fn write(values: &Entries<'_>, options: &EncodeOptions) -> Result<Written, Error> {
    let mut out = Vec::new();
    match values {
        Entries::Long(v) => {
            let narrow = !options.wide_long_dictionary && v.iter().all(|&n| i32::try_from(n).is_ok());
            header(
                &mut out,
                XM_TYPE_LONG,
                if narrow { LONG_HASH } else { WIDE_LONG_HASH },
            );
            let size: u32 = if narrow { 4 } else { 8 };
            out.extend_from_slice(&(v.len() as u64).to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            for &n in v {
                if narrow {
                    out.extend_from_slice(&(n as i32).to_le_bytes());
                } else {
                    out.extend_from_slice(&n.to_le_bytes());
                }
            }
            Ok(numeric(out, v.len(), size))
        }
        Entries::Real(v) => {
            header(&mut out, XM_TYPE_REAL, REAL_HASH);
            out.extend_from_slice(&(v.len() as u64).to_le_bytes());
            out.extend_from_slice(&8u32.to_le_bytes());
            for r in v {
                out.extend_from_slice(&r.to_le_bytes());
            }
            Ok(numeric(out, v.len(), 8))
        }
        Entries::Text(v) => strings(out, v, options),
    }
}

fn numeric(bytes: Vec<u8>, len: usize, size: u32) -> Written {
    Written {
        bytes,
        len: len as u64,
        element_size: Some(size),
        longest: 0,
        used_chars: 0,
        compressed_pages: 0,
        compressed_bytes: 0,
    }
}

/// One page's strings as UTF-16 units, one after the other.
struct Page {
    units: Vec<u16>,
    /// Where each string ends in `units`.
    ends: Vec<usize>,
}

impl Page {
    fn of(strings: &[impl AsRef<str>]) -> Self {
        let mut page = Page {
            units: Vec::new(),
            ends: Vec::with_capacity(strings.len()),
        };
        for s in strings {
            let s = s.as_ref();
            if s.is_ascii() {
                page.units.extend(s.bytes().map(u16::from));
            } else {
                page.units.extend(s.encode_utf16());
            }
            page.ends.push(page.units.len());
        }
        page
    }

    fn strings(&self) -> impl Iterator<Item = &[u16]> {
        let starts = std::iter::once(0).chain(self.ends.iter().copied());
        let ranges = starts.zip(self.ends.iter().copied());
        ranges.map(|(from, to)| self.units.get(from..to).unwrap_or_default())
    }

    /// Its units and terminators.
    fn chars(&self) -> u64 {
        (self.units.len() as u64).saturating_add(self.ends.len() as u64)
    }
}

/// A page as it is written.
struct Store {
    /// The bytes between the marks.
    bytes: Vec<u8>,
    /// The record handle of each string.
    offsets: Vec<u32>,
    compressed: bool,
    /// [`Page::chars`].
    chars: u64,
}

/// Pages from which they are written on several threads (few in tests).
const PARALLEL_PAGES: usize = if cfg!(test) { 2 } else { 4 };

/// The stores of `pages` (each some of the column's strings), in order.
fn stores<S: AsRef<str> + Sync>(pages: &[&[S]], mode: StringCompression) -> Result<Vec<Store>, Error> {
    let one = |i: usize| page_store(&Page::of(pages.get(i).copied().unwrap_or_default()), mode);
    if pages.len() < PARALLEL_PAGES {
        return (0..pages.len()).map(one).collect();
    }
    on_threads(pages.len(), one).into_iter().collect()
}

/// The most threads some work is shared by.
const MOST_THREADS: usize = 16;

/// The threads some work is shared by. Asked of the system once: it reads several files for its answer.
pub(crate) fn threads() -> usize {
    static THREADS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    *THREADS.get_or_init(|| std::thread::available_parallelism().map_or(1, |n| n.get().min(MOST_THREADS)))
}

/// `one(i)` for each `i` in `0..n`, on several threads, in order.
pub(crate) fn on_threads<T: Send>(n: usize, one: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = threads();
    if n < 2 || threads < 2 {
        return (0..n).map(one).collect();
    }
    let next = AtomicUsize::new(0);
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= n {
                return done;
            }
            done.push((i, one(i)));
        }
    };
    let mut out: Vec<Option<T>> = (0..n).map(|_| None).collect();
    std::thread::scope(|s| {
        // (a thread that does not start leaves its work to the others)
        let handles: Vec<_> = (1..threads.min(n))
            .filter_map(|_| std::thread::Builder::new().spawn_scoped(s, work).ok())
            .collect();
        let mut done = work();
        for h in handles {
            done.extend(h.join().unwrap_or_default());
        }
        for (i, made) in done {
            if let Some(slot) = out.get_mut(i) {
                *slot = Some(made);
            }
        }
    });
    // (what a thread that stopped had made is made here)
    out.into_iter()
        .enumerate()
        .map(|(i, made)| made.unwrap_or_else(|| one(i)))
        .collect()
}

fn strings<S: AsRef<str> + Sync>(
    mut out: Vec<u8>,
    values: &[S],
    options: &EncodeOptions,
) -> Result<Written, Error> {
    header(&mut out, XM_TYPE_STRING, STRING_HASH);
    let limit = options.max_page_chars.clamp(1, u64::from(u32::MAX));
    // Split into pages by character count (terminators included).
    let mut starts: Vec<usize> = Vec::new();
    let mut chars_on_page = 0u64;
    let mut longest = 0u64;
    for (i, s) in values.iter().map(S::as_ref).enumerate() {
        let units = if s.is_ascii() {
            s.len()
        } else {
            s.encode_utf16().count()
        };
        longest = longest.max(units as u64);
        let need = units as u64 + 1;
        if starts.is_empty() || chars_on_page.saturating_add(need) > limit {
            starts.push(i);
            chars_on_page = 0;
        }
        chars_on_page = chars_on_page.saturating_add(need);
    }
    if u32::try_from(starts.len()).is_err() {
        return Err(Error::LimitExceeded(format!("{} dictionary pages", starts.len())));
    }
    let pages: Vec<&[S]> = starts
        .iter()
        .enumerate()
        .map(|(i, &from)| {
            let to = starts.get(i + 1).copied().unwrap_or(values.len());
            values.get(from..to).unwrap_or_default()
        })
        .collect();
    out.extend_from_slice(&(values.len() as u64).to_le_bytes());
    out.push(1); // store_compressed: Desktop writes 1 even without compressed pages
    out.extend_from_slice(&longest.to_le_bytes());
    out.extend_from_slice(&(pages.len() as u64).to_le_bytes());
    let mut handles: Vec<(u32, u32)> = Vec::with_capacity(values.len());
    let mut used_total = 0u64;
    let mut compressed_pages = 0u64;
    let mut compressed_bytes = 0u64;
    let stores = stores(&pages, options.string_compression)?;
    for (page_no, ((page, start), store)) in pages.iter().zip(&starts).zip(stores).enumerate() {
        let page_no = page_no as u32;
        // mask: 1 on compressed pages, 0 on plain ones (engine-written dictionaries)
        out.extend_from_slice(&u64::from(store.compressed).to_le_bytes());
        out.push(u8::from(page.iter().any(|s| s.as_ref().is_empty())));
        out.extend_from_slice(&(*start as u64).to_le_bytes());
        out.extend_from_slice(&(page.len() as u64).to_le_bytes());
        out.push(u8::from(store.compressed));
        out.extend_from_slice(&PAGE_BEGIN_MARK);
        out.extend_from_slice(&store.bytes);
        out.extend_from_slice(&PAGE_END_MARK);
        if store.compressed {
            // the store starts with total bits (u32), the character-set mode (u32) and the
            // buffer size (u64)
            let buffer = store
                .bytes
                .get(8..16)
                .and_then(|b| <[u8; 8]>::try_from(b).ok())
                .map_or(0, u64::from_le_bytes);
            compressed_pages += 1;
            compressed_bytes = compressed_bytes.saturating_add(buffer);
        } else {
            used_total += store.chars;
        }
        handles.extend(store.offsets.into_iter().map(|o| (o, page_no)));
    }
    out.extend_from_slice(&(handles.len() as u64).to_le_bytes());
    out.extend_from_slice(&8u32.to_le_bytes());
    for (offset, page) in handles {
        out.extend_from_slice(&offset.to_le_bytes());
        out.extend_from_slice(&page.to_le_bytes());
    }
    Ok(Written {
        bytes: out,
        len: values.len() as u64,
        element_size: None,
        longest,
        used_chars: used_total,
        compressed_pages,
        compressed_bytes,
    })
}

/// One page as it is written, compressed or not as `mode` says.
fn page_store(page: &Page, mode: StringCompression) -> Result<Store, Error> {
    let chars = page.chars();
    let packed = match mode {
        StringCompression::Never => None,
        StringCompression::LargePages if chars < super::COMPRESS_PAGE_UNITS => None,
        // a page of one distinct symbol stays plain (engine: 8 645 units of 'a' were not coded)
        StringCompression::LargePages => compressed(page, 2),
        StringCompression::WhenSmaller | StringCompression::Always => compressed(page, 1),
    };
    let store = |(bytes, offsets), compressed| Store {
        bytes,
        offsets,
        compressed,
        chars,
    };
    if let Some(c) = packed {
        if mode != StringCompression::WhenSmaller {
            return Ok(store(c, true));
        }
        let plain = uncompressed(page)?;
        let smaller = c.0.len() < plain.0.len();
        return Ok(store(if smaller { c } else { plain }, smaller));
    }
    Ok(store(uncompressed(page)?, false))
}

fn uncompressed(page: &Page) -> Result<(Vec<u8>, Vec<u32>), Error> {
    let used = page.chars();
    let mut out = Vec::new();
    out.extend_from_slice(&0u64.to_le_bytes()); // remaining characters
    out.extend_from_slice(&used.to_le_bytes());
    out.extend_from_slice(&used.saturating_mul(2).to_le_bytes());
    let mut offsets = Vec::with_capacity(page.ends.len());
    let mut at = 0u64;
    for s in page.strings() {
        offsets.push(u32::try_from(at).map_err(|_| too_large())?);
        for u in s {
            out.extend_from_slice(&u.to_le_bytes());
        }
        out.extend_from_slice(&[0, 0]);
        at += s.len() as u64 + 1;
    }
    Ok((out, offsets))
}

fn too_large() -> Error {
    Error::LimitExceeded("string page too large".into())
}

/// Huffman-compressed store; `None` when the page cannot be compressed (no characters, or
/// more than 2^32 bits) or has fewer than `least` distinct symbols (bytes of its units).
fn compressed(page: &Page, least: usize) -> Option<(Vec<u8>, Vec<u32>)> {
    // Single character set when every unit shares its high byte.
    let first_high = (page.units.first()? >> 8) as u8;
    let single = page.units.iter().all(|u| (u >> 8) as u8 == first_high);
    let mut freqs = [0u64; 256];
    let mut count = |b: u8| {
        if let Some(f) = freqs.get_mut(usize::from(b)) {
            *f += 1;
        }
    };
    for u in &page.units {
        let [low, high] = u.to_le_bytes();
        count(low);
        if !single {
            count(high);
        }
    }
    if freqs.iter().filter(|f| **f > 0).count() < least {
        return None;
    }
    let lengths = limited_code_lengths(&freqs);
    let code = HuffmanCode::from_lengths(&lengths).ok()?;
    let mut table = [(0u32, 0u8); 256];
    for (sym, slot) in table.iter_mut().enumerate() {
        if let Some(c) = code.codeword(sym as u8) {
            *slot = c;
        }
    }
    let codeword = |b: u8| table.get(usize::from(b)).copied().unwrap_or((0, 0));
    let mut w = BitWriter::new();
    let mut offsets = Vec::with_capacity(page.ends.len());
    for s in page.strings() {
        offsets.push(u32::try_from(w.bit_len()).ok()?);
        for u in s {
            let [low, high] = u.to_le_bytes();
            let (c, l) = codeword(low);
            w.push(c, l);
            if !single {
                let (c, l) = codeword(high);
                w.push(c, l);
            }
        }
    }
    let total_bits = u32::try_from(w.bit_len()).ok()?;
    let max_len = lengths.iter().copied().max().unwrap_or(0);
    let mut buffer = w.into_bytes();
    // The engine's buffer has room for one more 16-bit word than the bits need (121 pages).
    let words = usize::try_from(total_bits.div_ceil(16)).ok()?.checked_add(1)?;
    buffer.resize(words.checked_mul(2)?, 0);
    let mut out = Vec::new();
    out.extend_from_slice(&total_bits.to_le_bytes());
    out.extend_from_slice(&(if single { CHARSET_SINGLE } else { CHARSET_MULTIPLE }).to_le_bytes());
    out.extend_from_slice(&(buffer.len() as u64).to_le_bytes());
    if single {
        out.push(first_high);
    }
    out.extend_from_slice(&u32::from(max_len.min(12)).to_le_bytes());
    out.extend_from_slice(&code.encode_array());
    out.extend_from_slice(&(buffer.len() as u64).to_le_bytes());
    out.extend_from_slice(&buffer);
    Some((out, offsets))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DictionaryValues;

    /// A dictionary whose pages are written by several threads is the one written page after page,
    /// and reads back as its texts: every compression, texts of one or several character sets, empty
    /// ones, one longer than a page.
    #[test]
    fn pages_written_by_threads_are_those_written_in_turn() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) % n
        };
        let modes = [
            StringCompression::LargePages,
            StringCompression::Never,
            StringCompression::WhenSmaller,
            StringCompression::Always,
        ];
        for round in 0..60 {
            let letters = ["a", "abcdefgh ", "aé€😀z", "\u{416}\u{417}\u{418}"][round % 4];
            let letters: Vec<char> = letters.chars().collect();
            let values: Vec<String> = (0..below(4_000))
                .map(|_| {
                    let long = if below(500) == 0 { 9_000 } else { 12 };
                    (0..below(long))
                        .map(|_| letters[below(letters.len() as u64) as usize])
                        .collect()
                })
                .collect();
            let mode = modes[below(4) as usize];
            let options = EncodeOptions {
                max_page_chars: 1 + below(20_000),
                string_compression: mode,
                ..EncodeOptions::default()
            };
            let texts: Vec<&str> = values.iter().map(String::as_str).collect();
            let written = strings(Vec::new(), &texts, &options).unwrap();
            let read = crate::parse_dictionary(&written.bytes).unwrap();
            assert_eq!(read.values, DictionaryValues::Text(values.clone()));
            if let DictionaryValues::Text(t) = &read.values {
                assert!(
                    t.iter().all(|t| t.capacity() == t.len()),
                    "no text holds spare room"
                );
            }
            // a page is full when the next text would not fit, terminators counted
            let chars = |from: usize, to: usize| -> u64 {
                let units = |s: &String| s.encode_utf16().count() as u64 + 1;
                values[from..to].iter().map(units).sum()
            };
            for p in read.string_store.unwrap().pages {
                let from = p.start_index as usize;
                let to = from + p.string_count as usize;
                let limit = options.max_page_chars;
                assert!(to - from == 1 || chars(from, to) <= limit);
                assert!(to == values.len() || chars(from, to + 1) > limit);
            }
            // cut anywhere, the pages are those `page_store` gives one by one
            let pages: Vec<&[&str]> = texts.chunks(1 + below(700) as usize).collect();
            let together = stores(&pages, mode).unwrap();
            assert_eq!(together.len(), pages.len());
            for (page, store) in pages.iter().zip(together) {
                let alone = page_store(&Page::of(page), mode).unwrap();
                assert_eq!((store.bytes, store.offsets), (alone.bytes, alone.offsets));
                assert_eq!((store.compressed, store.chars), (alone.compressed, alone.chars));
            }
        }
    }
}
