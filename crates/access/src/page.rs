//! Pages: their bytes by number, the row locations of data pages, and the usage maps that list
//! the pages a table owns (`docs/formats/access.md`, *Pages*, *Usage maps*).
//!
//! Role: parse access page

use crate::header::PAGE_SIZE;
use crate::{Result, malformed};

/// Page types (byte 0).
pub(crate) const DATA_PAGE: u8 = 0x01;
pub(crate) const TABLE_DEF_PAGE: u8 = 0x02;
const USAGE_MAP_PAGE: u8 = 0x05;

/// Row location flags.
const DELETED: u16 = 0x8000;
const OVERFLOW: u16 = 0x4000;
const OFFSET_MASK: u16 = 0x1FFF;

/// Where a data page's row count and row locations are.
const OFFSET_ROW_COUNT: usize = 12;
const OFFSET_ROWS: usize = 14;

/// How many overflow pointers a row may follow (the engine writes one).
const MAX_OVERFLOW_HOPS: usize = 8;

/// The file's whole pages.
#[derive(Clone, Copy)]
pub(crate) struct Pages<'a> {
    bytes: &'a [u8],
}

pub(crate) fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(
        b.get(at..at.checked_add(2)?)?.try_into().ok()?,
    ))
}

pub(crate) fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(
        b.get(at..at.checked_add(4)?)?.try_into().ok()?,
    ))
}

/// A row pointer: the row number in its low byte, the page in the three bytes above.
pub(crate) fn row_pointer(b: &[u8], at: usize) -> Option<(u32, usize)> {
    let v = u32_at(b, at)?;
    Some((v >> 8, (v & 0xFF) as usize))
}

impl<'a> Pages<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Pages { bytes }
    }

    /// How many whole pages the file holds.
    pub(crate) fn count(&self) -> usize {
        self.bytes.len() / PAGE_SIZE
    }

    pub(crate) fn get(&self, n: u32) -> Result<&'a [u8]> {
        let start = (n as usize).checked_mul(PAGE_SIZE);
        match start.and_then(|s| self.bytes.get(s..s.checked_add(PAGE_SIZE)?)) {
            Some(p) => Ok(p),
            None => malformed(format!("page {n} lies outside the file")),
        }
    }

    /// The bytes of row `r` of a page, flags removed, whatever the page's type (long values sit
    /// on data pages of their own).
    pub(crate) fn row(&self, page: u32, r: usize) -> Result<&'a [u8]> {
        let p = self.get(page)?;
        match row_bounds(p, r) {
            Some((start, end, _)) => Ok(p.get(start..end).unwrap_or_default()),
            None => malformed(format!("row {r} of page {page} does not exist")),
        }
    }

    /// The data of row `r` of a table's data page: `None` when it is deleted; an overflow row is
    /// followed to where its data is.
    pub(crate) fn data_row(&self, page: &'a [u8], r: usize) -> Result<Option<&'a [u8]>> {
        let Some((start, end, flags)) = row_bounds(page, r) else {
            return malformed("a row location lies outside its page");
        };
        if flags & DELETED != 0 {
            return Ok(None);
        }
        let mut row = page.get(start..end).unwrap_or_default();
        let mut overflow = flags & OVERFLOW != 0;
        let mut hops = 0;
        while overflow {
            hops += 1;
            if hops > MAX_OVERFLOW_HOPS {
                return malformed("overflow rows point to each other");
            }
            let Some((to_page, to_row)) = row_pointer(row, 0) else {
                return malformed("an overflow row is shorter than its pointer");
            };
            let p = self.get(to_page)?;
            // the rows an overflow points to are marked deleted: only the overflow flag counts
            let Some((s, e, f)) = row_bounds(p, to_row) else {
                return malformed("an overflow row points to no row");
            };
            row = p.get(s..e).unwrap_or_default();
            overflow = f & OVERFLOW != 0;
        }
        Ok(Some(row))
    }

    /// The pages a usage map lists, in ascending order, each within the file. `pointer` is the
    /// map's row: `(page, row)`.
    pub(crate) fn usage_map(&self, (page, r): (u32, usize)) -> Result<Vec<u32>> {
        let map = self.row(page, r)?;
        let count = self.count();
        let mut out = Vec::new();
        let mut add_bits = |bits: &[u8], first: usize| {
            for (i, byte) in bits.iter().enumerate() {
                if *byte == 0 {
                    continue;
                }
                for bit in 0..8 {
                    if byte & (1 << bit) == 0 {
                        continue;
                    }
                    let n = i
                        .checked_mul(8)
                        .and_then(|b| b.checked_add(bit))
                        .and_then(|b| b.checked_add(first));
                    match n {
                        Some(n) if n < count => out.push(n as u32),
                        // pages past the file's end are not read
                        _ => {}
                    }
                }
            }
        };
        match map.first() {
            // inline: the first page number, then a bitmap from it
            Some(0) => {
                let Some(start) = u32_at(map, 1) else {
                    return malformed("an inline usage map is shorter than its header");
                };
                add_bits(map.get(5..).unwrap_or_default(), start as usize);
            }
            // reference: the pages holding the bitmaps, each covering (4096 - 4) × 8 pages
            Some(1) => {
                let per_page = (PAGE_SIZE - 4) * 8;
                let refs = map.len().saturating_sub(1) / 4;
                for i in 0..refs {
                    let first = i.saturating_mul(per_page);
                    if first >= count {
                        break;
                    }
                    let map_page = u32_at(map, 1 + 4 * i).unwrap_or_default();
                    if map_page == 0 {
                        continue;
                    }
                    let p = self.get(map_page)?;
                    if p.first() != Some(&USAGE_MAP_PAGE) {
                        return malformed(format!("page {map_page} is not the usage map page a table names"));
                    }
                    add_bits(p.get(4..).unwrap_or_default(), first);
                }
            }
            _ => return malformed("a usage map has an unknown type"),
        }
        out.sort_unstable();
        out.dedup();
        Ok(out)
    }
}

/// How many rows a data page holds (0 for another page type).
pub(crate) fn row_count(page: &[u8]) -> usize {
    if page.first() != Some(&DATA_PAGE) {
        return 0;
    }
    let n = u16_at(page, OFFSET_ROW_COUNT).unwrap_or_default() as usize;
    // the locations must fit in the page
    n.min((PAGE_SIZE - OFFSET_ROWS) / 2)
}

/// Row `r`'s start, end and flags: a row ends where the row before it starts (the first one at
/// the page's end).
fn row_bounds(page: &[u8], r: usize) -> Option<(usize, usize, u16)> {
    if r >= row_count(page) {
        return None;
    }
    let loc = u16_at(page, OFFSET_ROWS + 2 * r)?;
    let start = (loc & OFFSET_MASK) as usize;
    let end = match r.checked_sub(1) {
        None => PAGE_SIZE,
        Some(prev) => (u16_at(page, OFFSET_ROWS + 2 * prev)? & OFFSET_MASK) as usize,
    };
    let table_end = OFFSET_ROWS + 2 * row_count(page);
    (start >= table_end && start <= end && end <= PAGE_SIZE).then_some((start, end, loc & !OFFSET_MASK))
}
