//! A few values of a `.dictionary` ([MS-XLDM] §2.3.2) without the rest of the file: a list of a hundred rows shows
//! a hundred texts of a column that may have ten million.
//! Role: read vertipaq value (incremental)
//!
//! A number is at a place its index gives. A text has a record handle, at the end of the file, which gives its page
//! and its place there; nothing says where a page is but the pages before it. Each page's header gives the index of
//! its first text and how many it has, and pages hold about as many characters: a page is looked for where its
//! index says it should be, then between those met, as in a sorted list.
//!
//! What is read tells its place itself (the marks around a page, its first index, a handle that says the same page as
//! the texts beside it), or nothing is told ([`some_values`] gives `None`), and the whole file is read instead, whose
//! reader says what is wrong with it.

use std::collections::BTreeMap;
use std::ops::Range;

use crate::column::CellValue;
use crate::cursor::Cursor;
use crate::dictionary::{
    PAGE_BEGIN_MARK, PAGE_END_MARK, PageInfo, PageStore, RecordHandle, XM_TYPE_LONG, XM_TYPE_REAL,
    XM_TYPE_STRING, decode_string, read_header, read_page_head, record_handle,
};
use crate::huffman::HuffmanCode;
use crate::{Error, FileKind};

/// Reads ranges of the file, in their order; `None`: not worth it, or they cannot be read.
pub type ReadSome<'r> = &'r mut dyn FnMut(&[Range<usize>]) -> Option<Vec<Vec<u8>>>;

/// Bytes of a numeric dictionary before its values.
const NUMBERS_AT: usize = 40;

/// Bytes of a dictionary of texts before its first page.
const PAGES_AT: usize = 53;

/// Bytes of a page's header up to its first mark, and those of the longest header of a store after the mark.
const PAGE_HEAD: usize = 26;
const STORE_HEAD: usize = 157;

/// Bytes read around the place where a page should start, going by its number.
const NEAR: usize = if cfg!(test) { 1 << 9 } else { 64 << 10 };

/// Bytes read around the place where a page not met so should start, going by the texts before it, at first: a page of texts takes some hundreds of KiB.
const AROUND: usize = if cfg!(test) { 1 << 10 } else { 512 << 10 };

/// Times pages are looked for before the whole file is read.
const ROUNDS: usize = 20;

/// A page met: where its header starts, its first text, how many it has, and what follows it.
#[derive(Debug, Clone)]
struct Page {
    at: usize,
    count: usize,
    info: PageInfo,
    code: Option<HuffmanCode>,
    /// The bytes of its texts.
    buffer: Range<usize>,
}

/// Where a text starts on its page and, when known, where it ends.
type Offsets = (u32, Option<u32>);

impl Page {
    /// Where the next page's header starts.
    fn end(&self) -> usize {
        self.buffer.end.saturating_add(PAGE_END_MARK.len())
    }
}

/// The values of the indices `wanted` (that of data id [`crate::FIRST_DATA_ID`]` + i`), each before its conversion to
/// the column's type, of a `.dictionary` of `size` bytes: what [`crate::StoredDictionary::value`] gives. `None`: they
/// are not to be told from a few bytes of this file, or `read` read none.
pub fn some_values(size: usize, wanted: &[usize], read: ReadSome<'_>) -> Option<Vec<CellValue>> {
    let head = 0..PAGES_AT.min(size);
    let first = read(std::slice::from_ref(&head))?;
    let first = first.first()?;
    let mut c = Cursor::new(first, FileKind::Dictionary);
    let (tag, _) = read_header(&mut c).ok()?;
    let count = usize::try_from(c.u64("value count").ok()?).ok()?;
    if wanted.iter().any(|i| *i >= count) {
        return None;
    }
    match tag {
        XM_TYPE_LONG | XM_TYPE_REAL => {
            let width = usize::try_from(c.u32("element size").ok()?).ok()?;
            numbers((tag, width), (size, count), wanted, read)
        }
        XM_TYPE_STRING => {
            c.take(9, "store head").ok()?;
            let pages = usize::try_from(c.u64("page count").ok()?).ok()?;
            texts((size, count, pages), wanted, read)
        }
        _ => None,
    }
}

fn numbers(
    head: (i32, usize),
    (size, count): (usize, usize),
    wanted: &[usize],
    read: ReadSome<'_>,
) -> Option<Vec<CellValue>> {
    let all = NumberPlaces::new(head, size, count)?;
    let place = |i: &usize| all.bytes(*i..i.checked_add(1)?);
    let places: Vec<_> = wanted.iter().map(place).collect::<Option<_>>()?;
    let bytes = read(&places)?;
    (bytes.len() == wanted.len()).then_some(())?;
    bytes.iter().map(|b| all.values(b).next()).collect()
}

/// Where the numbers of a `.dictionary` of numbers are in the file, one after the other in the order of their data
/// ids: they can be read some at a time.
#[derive(Debug, Clone, Copy)]
pub struct NumberPlaces {
    tag: i32,
    width: usize,
    count: usize,
}

impl NumberPlaces {
    /// Bytes at the start of a file that tell them.
    pub const HEAD: usize = PAGES_AT;

    /// Those of a file of `size` bytes that starts with `head`; `None`: it is not one of numbers, or is not whole.
    pub fn of(head: &[u8], size: usize) -> Option<NumberPlaces> {
        let mut c = Cursor::new(head, FileKind::Dictionary);
        let (tag, _) = read_header(&mut c).ok()?;
        let count = usize::try_from(c.u64("value count").ok()?).ok()?;
        let width = usize::try_from(c.u32("element size").ok()?).ok()?;
        Self::new((tag, width), size, count)
    }

    fn new((tag, width): (i32, usize), size: usize, count: usize) -> Option<NumberPlaces> {
        let known = matches!((tag, width), (XM_TYPE_LONG, 4 | 8) | (XM_TYPE_REAL, 8));
        (known && count.checked_mul(width)?.checked_add(NUMBERS_AT)? <= size).then_some(NumberPlaces {
            tag,
            width,
            count,
        })
    }

    /// How many numbers there are.
    pub fn count(&self) -> usize {
        self.count
    }

    /// The bytes of the numbers `places`.
    pub fn bytes(&self, places: Range<usize>) -> Option<Range<usize>> {
        let at = |place: usize| place.checked_mul(self.width)?.checked_add(NUMBERS_AT);
        (places.end <= self.count).then_some(at(places.start)?..at(places.end)?)
    }

    /// The numbers that `bytes` are, each before its conversion to the column's type.
    pub fn values<'b>(&self, bytes: &'b [u8]) -> impl Iterator<Item = CellValue> + 'b {
        let (tag, width) = (self.tag, self.width);
        bytes.chunks_exact(width.max(1)).filter_map(move |b| {
            Some(match (tag, width) {
                (XM_TYPE_LONG, 4) => CellValue::Int(i32::from_le_bytes(*b.first_chunk()?).into()),
                (XM_TYPE_LONG, _) => CellValue::Int(i64::from_le_bytes(*b.first_chunk()?)),
                _ => CellValue::Real(f64::from_le_bytes(*b.first_chunk()?)),
            })
        })
    }
}

fn texts(
    (size, count, pages): (usize, usize, usize),
    wanted: &[usize],
    read: ReadSome<'_>,
) -> Option<Vec<CellValue>> {
    // (their number and size are before the handles, which end the file)
    let handles = size.checked_sub(count.checked_mul(8)?)?;
    let end = handles.checked_sub(12).filter(|e| *e >= PAGES_AT)?;
    let mut found = Pages {
        end,
        count,
        met: BTreeMap::new(),
    };
    // the handles, each with the next one's
    let mut places = Vec::with_capacity(wanted.len().saturating_mul(2).saturating_add(1));
    places.push(end..handles);
    for i in wanted {
        let at = handles.checked_add(i.checked_mul(8)?)?;
        places.push(at..at.checked_add(16)?.min(size));
    }
    let bytes = read(&places)?;
    let mut said = Cursor::new(bytes.first()?, FileKind::Dictionary);
    let same = said.u64("handles").ok()? == count as u64 && said.u32("handle size").ok()? == 8;
    same.then_some(())?;
    let handle = |b: &Vec<u8>| {
        let (own, next) = b.split_first_chunk::<8>()?;
        Some((record_handle(own), next.first_chunk::<8>().map(record_handle)))
    };
    let of: Vec<(RecordHandle, Option<RecordHandle>)> =
        bytes.get(1..)?.iter().map(handle).collect::<Option<_>>()?;
    // the pages where their numbers say
    let numbered: Vec<(usize, usize)> = wanted
        .iter()
        .zip(&of)
        .map(|(i, h)| (*i, h.0.page as usize))
        .collect();
    let places = found.by_number(&numbered, pages);
    for (at, bytes) in places.iter().zip(read(&places)?) {
        found.note(at.start, &bytes);
    }
    for round in 0.. {
        let left: Vec<usize> = wanted
            .iter()
            .copied()
            .filter(|i| found.of(*i).is_none())
            .collect();
        if left.is_empty() {
            break;
        }
        if round >= ROUNDS {
            return None;
        }
        let places = found.looked_at(&left, round);
        for (at, bytes) in places.iter().zip(read(&places)?) {
            found.note(at.start, &bytes);
        }
    }
    // the bytes of each text
    let mut places = Vec::with_capacity(wanted.len());
    let mut at = Vec::with_capacity(wanted.len());
    for (i, (h, next)) in wanted.iter().zip(&of) {
        let (start, page) = found.of(*i)?;
        // (a text's page is known by its index: the one its handle says has the same number for the texts beside it)
        let last = i.checked_add(1)? == start.checked_add(page.count)?;
        let next = next.filter(|n| n.page == h.page);
        if (h.page as usize) >= pages || next.is_some() == last {
            return None;
        }
        let (bytes, offsets) = page.place(h.offset, next.map(|n| n.offset))?;
        places.push(bytes);
        at.push((page, offsets));
    }
    let bytes = read(&places)?;
    (bytes.len() == at.len()).then_some(())?;
    let (mut symbols, mut text) = (Vec::new(), String::new());
    let mut out = Vec::with_capacity(at.len());
    for (bytes, (page, offsets)) in bytes.iter().zip(at) {
        decode_string(
            &page.info,
            bytes,
            page.code.as_ref(),
            offsets,
            &mut symbols,
            &mut text,
        )
        .ok()?;
        out.push(CellValue::Text(text.clone()));
    }
    Some(out)
}

impl Page {
    /// The bytes that hold the text at `offset`, up to `next`, the one after it on the page; and the same two in them.
    fn place(&self, offset: u32, next: Option<u32>) -> Option<(Range<usize>, Offsets)> {
        let (from, to, first, end) = match self.info.store {
            PageStore::Compressed { total_bits, .. } => {
                let end = next.unwrap_or(total_bits);
                // (words of 16 bits; eight bytes are read at once)
                let word = offset / 16;
                let to = (end as usize).div_ceil(16).checked_mul(2)?.checked_add(8)?;
                ((word as usize).checked_mul(2)?, to, word * 16, Some(end))
            }
            PageStore::Uncompressed { used_chars, .. } => {
                let used = usize::try_from(used_chars).ok()?;
                let end = next.map_or(used, |n| n as usize).min(used);
                (
                    (offset as usize).checked_mul(2)?,
                    end.checked_mul(2)?,
                    offset,
                    next,
                )
            }
        };
        let from = self.buffer.start.checked_add(from)?;
        let to = self.buffer.start.checked_add(to)?.min(self.buffer.end);
        // (one that ends before it starts, or starts after its page)
        let whole = from <= to && end.is_none_or(|e| offset <= e);
        whole.then(|| (from..to, (offset - first, end.map(|e| e - first))))
    }
}

/// The pages met so far, by the index of their first text.
struct Pages {
    /// Where the pages end, and the texts there are.
    end: usize,
    count: usize,
    met: BTreeMap<usize, Page>,
}

impl Pages {
    /// The page of text `i`, when it was met, and its first text.
    fn of(&self, i: usize) -> Option<(usize, &Page)> {
        let (start, page) = self.met.range(..=i).next_back()?;
        (i - start < page.count).then_some((*start, page))
    }

    /// Where to look for the pages of the texts `wanted`, in order, no byte twice; further around each `round`.
    fn looked_at(&self, wanted: &[usize], round: usize) -> Vec<Range<usize>> {
        let reach = AROUND << round.min(3);
        let mut places: Vec<Range<usize>> = wanted
            .iter()
            .map(|i| self.around(*i, reach, round % 2 == 1))
            .collect();
        joined(&mut places)
    }

    /// Where the pages of some texts should start, given the number of each: pages hold as many characters, so take about
    /// as many bytes, but for the last. How full that one is, the numbers tell: page `p` has text `i` when each has between
    /// `i / (p + 1)` and `i / p` texts.
    fn by_number(&self, numbered: &[(usize, usize)], pages: usize) -> Vec<Range<usize>> {
        let (mut least, mut most) = (0f64, f64::INFINITY);
        let last = (self.count.saturating_sub(1), pages.saturating_sub(1));
        for (i, page) in numbered.iter().chain([&last]) {
            least = least.max(*i as f64 / (*page as f64 + 1.0));
            most = most.min(*i as f64 / *page as f64);
        }
        // (texts of unlike lengths may leave nothing between the two)
        let each = if most.is_finite() {
            least.midpoint(most)
        } else {
            least
        };
        let pages = (self.count as f64 / each.max(1.0)).max(1.0);
        let bytes = self.end.saturating_sub(PAGES_AT) as f64 / pages;
        let place = |(_, page): &(usize, usize)| {
            let start = PAGES_AT
                .saturating_add((bytes * *page as f64) as usize)
                .min(self.end);
            start.saturating_sub(NEAR / 2).max(PAGES_AT)..start.saturating_add(NEAR / 2).min(self.end)
        };
        joined(&mut numbered.iter().map(place).collect())
    }

    /// `reach` bytes where the header of the page of text `i` may be, between the pages met before and after it: where its
    /// share of the texts says, or half-way (`halved`), where the texts of one end are the longest.
    fn around(&self, i: usize, reach: usize, halved: bool) -> Range<usize> {
        let before = self.met.range(..=i).next_back();
        let after = self.met.range(i..).next();
        let (low, first) = before.map_or((PAGES_AT, 0), |(s, p)| (p.end(), s.saturating_add(p.count)));
        let (high, last) = after.map_or((self.end, self.count), |(s, p)| (p.at, *s));
        let bytes = high.saturating_sub(low);
        if bytes <= reach {
            return low..high.max(low);
        }
        let share = match halved {
            true => 0.5,
            false => i.saturating_sub(first) as f64 / last.saturating_sub(first).max(1) as f64,
        };
        // (the header is before the text, a page away at most)
        let before = low.saturating_add((bytes as f64 * share) as usize);
        let from = before.saturating_sub(reach / 4 * 3).clamp(low, high - reach);
        from..from.saturating_add(reach)
    }

    /// Notes the pages whose headers are whole in `bytes`, which start at `at` of the file.
    fn note(&mut self, at: usize, bytes: &[u8]) {
        let mut from = 0usize;
        while let Some(rest) = bytes.get(from..)
            && let Some(mark) = rest.windows(4).position(|w| w == PAGE_BEGIN_MARK)
        {
            let mark = from.saturating_add(mark);
            from = mark.saturating_add(1);
            let Some(head) = mark.checked_sub(PAGE_HEAD) else {
                continue;
            };
            let place = at.saturating_add(head);
            // (the first page is after the head of the file, every other after the mark that ends one)
            let after = match head.checked_sub(4) {
                Some(b) => bytes.get(b..head) == Some(&PAGE_END_MARK),
                None => place == PAGES_AT || self.met.values().any(|p| p.end() == place),
            };
            if !after && place != PAGES_AT {
                continue;
            }
            let end = head.saturating_add(PAGE_HEAD + 4 + STORE_HEAD).min(bytes.len());
            let Some((start, page)) = bytes.get(head..end).and_then(|b| page_of(place, b).ok()) else {
                continue;
            };
            if page.end() <= self.end && start.saturating_add(page.count) <= self.count {
                from = from.max(page.buffer.end.saturating_sub(at));
                self.met.insert(start, page);
            }
        }
    }
}

/// The places in order, no byte twice.
fn joined(places: &mut Vec<Range<usize>>) -> Vec<Range<usize>> {
    places.sort_by_key(|r| r.start);
    let mut out: Vec<Range<usize>> = Vec::with_capacity(places.len());
    for r in places.drain(..) {
        match out.last_mut() {
            Some(last) if r.start <= last.end => last.end = last.end.max(r.end),
            _ => out.push(r),
        }
    }
    out
}

/// The page whose header, at `at` of the file, `bytes` starts with, and its first text.
fn page_of(at: usize, bytes: &[u8]) -> Result<(usize, Page), Error> {
    let mut c = Cursor::new(bytes, FileKind::Dictionary);
    let (info, code, bytes) = read_page_head(&mut c)?;
    let whole = |n: u64| usize::try_from(n).map_err(|_| Error::LimitExceeded("dictionary page".into()));
    let from = at.saturating_add(c.pos());
    let page = Page {
        at,
        count: whole(info.string_count)?,
        code,
        buffer: from..from.saturating_add(whole(bytes)?),
        info,
    };
    Ok((whole(page.info.start_index)?, page))
}

#[cfg(test)]
#[allow(clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::encode::dictionary_file;
    use crate::{DictionaryValues, EncodeOptions, StoredDictionary, StringCompression};

    /// Pseudo-random numbers below `n` (xorshift).
    fn draws(mut seed: u64) -> impl FnMut(usize) -> usize {
        move |n| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) as usize % n.max(1)
        }
    }

    /// [`some_values`] of a file in memory, and the bytes it read.
    fn told(file: &[u8], wanted: &[usize]) -> (Option<Vec<CellValue>>, usize) {
        let mut bytes = 0;
        let mut read = |places: &[Range<usize>]| {
            bytes += places.iter().map(Range::len).sum::<usize>();
            places
                .iter()
                .map(|r| file.get(r.clone()).map(<[u8]>::to_vec))
                .collect()
        };
        (some_values(file.len(), wanted, &mut read), bytes)
    }

    /// Dictionaries of many pages: numbers of each width, texts of one character set and of several, empty ones,
    /// short pages and long, plain and compressed.
    fn files() -> Vec<Vec<u8>> {
        let mut below = draws(0x2545_f491_4f6c_dd1d);
        let mut files = Vec::new();
        for round in 0..24usize {
            let n = 1 + below(4_000);
            let letters = ["ab", "abcdefgh ", "a\u{e9}\u{20ac}\u{1f600}z", "\u{416}\u{417}"][round / 4 % 4];
            let letters: Vec<char> = letters.chars().collect();
            let values = match round % 4 {
                0 => DictionaryValues::Long((0..n).map(|_| below(1 << 20) as i64 - 4_000).collect()),
                1 => DictionaryValues::Real((0..n).map(|_| below(1 << 30) as f64 / 7.0).collect()),
                2 => DictionaryValues::Long((0..n).map(|_| below(1 << 30) as i64 * 1_024 + 5).collect()),
                _ => {
                    // (the longest at the end: no page is where its texts' share of the file says)
                    let mut text = |i: usize| {
                        let len = below(3 + i * 40 / n);
                        (0..len).map(|_| letters[below(letters.len())]).collect()
                    };
                    DictionaryValues::Text((0..n).map(&mut text).collect())
                }
            };
            for string_compression in [StringCompression::Never, StringCompression::Always] {
                let options = EncodeOptions {
                    max_page_chars: 41 + below(3_000) as u64,
                    string_compression,
                    ..EncodeOptions::default()
                };
                files.push(dictionary_file(&values, &options));
            }
        }
        files
    }

    fn some_of(n: usize, below: &mut impl FnMut(usize) -> usize) -> Vec<usize> {
        let mut wanted: Vec<usize> = (0..1 + below(12)).map(|_| below(n)).collect();
        wanted.extend([0, n - 1]);
        wanted
    }

    #[test]
    fn a_few_values_are_those_of_the_whole_file() {
        let mut below = draws(77);
        let (mut texts, mut fewer) = (0, 0);
        for file in files() {
            let whole = StoredDictionary::open(file.clone()).unwrap().unwrap();
            for _ in 0..8 {
                let wanted = some_of(whole.len(), &mut below);
                let (got, bytes) = told(&file, &wanted);
                let want: Vec<CellValue> = wanted.iter().map(|i| whole.value(*i).unwrap().unwrap()).collect();
                assert_eq!(got, Some(want));
                texts += usize::from(whole.is_text());
                fewer += usize::from(bytes < file.len() / 2);
            }
            assert_eq!(told(&file, &[whole.len()]).0, None, "past the last");
        }
        assert!(texts > 50 && fewer > 50, "{texts} {fewer}");
    }

    /// Texts alike in length: the page of each is found at once by its number, the last one hardly begun, whatever the size of
    /// a page beside what is read of it.
    #[test]
    fn pages_as_long_as_one_another_are_found_at_once() {
        for string_compression in [StringCompression::Never, StringCompression::Always] {
            let options = EncodeOptions {
                max_page_chars: 900,
                string_compression,
                ..EncodeOptions::default()
            };
            let texts = (0..40_300u64)
                .map(|i| format!("{:08}", i * 7_919 % 90_000_049))
                .collect();
            let file = dictionary_file(&DictionaryValues::Text(texts), &options);
            let mut below = draws(9);
            let wanted: Vec<usize> = (0..60).map(|_| below(40_300)).collect();
            let mut calls = 0;
            let mut read = |places: &[Range<usize>]| {
                calls += 1;
                let bytes = |r: &Range<usize>| file.get(r.clone()).map(<[u8]>::to_vec);
                places.iter().map(bytes).collect()
            };
            assert!(some_values(file.len(), &wanted, &mut read).is_some());
            // (the head, the handles, the pages, the texts)
            assert_eq!(calls, 4, "{string_compression:?}");
        }
    }

    /// Damaged and cut files: a value, or none; never a panic nor a long search.
    #[test]
    fn hostile_files_tell_nothing_or_a_value() {
        let mut below = draws(5);
        let mut refused = 0;
        for file in files() {
            let n = StoredDictionary::open(file.clone()).unwrap().unwrap().len();
            for round in 0..60 {
                let mut bad = file.clone();
                let wanted = some_of(n, &mut below);
                match round % 3 {
                    0 => bad.truncate(below(file.len())),
                    1 => {
                        let at = below(file.len());
                        bad[at] ^= 1 << below(8);
                    }
                    _ => {
                        let at = below(file.len().min(300));
                        let end = (at + 8).min(bad.len());
                        bad[at..end].fill([0, 0xFF][below(2)]);
                    }
                }
                let (got, bytes) = told(&bad, &wanted);
                refused += usize::from(got.is_none());
                assert!(bytes <= (ROUNDS + 3) * (file.len() + 100 * AROUND), "{bytes}");
            }
        }
        assert!(refused > 100, "{refused}");
    }
}
