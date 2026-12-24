//! Pages, table b-tree traversal (rowid tables, and the index b-trees of `WITHOUT ROWID`
//! tables) and overflow chains.

use std::borrow::Cow;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::header::{HEADER_LEN, TextEncoding, be_u16, be_u32};
use crate::record::{Row, Value, decode_record, read_varint};
use crate::{Result, corrupt};

/// B-tree page type bytes.
const INDEX_INTERIOR: u8 = 0x02;
const TABLE_INTERIOR: u8 = 0x05;
const INDEX_LEAF: u8 = 0x0a;
const TABLE_LEAF: u8 = 0x0d;

/// Deepest b-tree we follow. Real trees stay far below this (SQLite itself caps cursors at 20
/// levels); anything deeper is treated as corruption.
const MAX_DEPTH: usize = 64;

/// Read access to the pages of a database image.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PageSource<'a> {
    pub bytes: &'a [u8],
    pub page_size: u32,
    pub usable_size: u32,
    pub page_count: u32,
    pub encoding: TextEncoding,
}

impl<'a> PageSource<'a> {
    /// The usable part of page `no` (1-based).
    pub(crate) fn page(&self, no: u32) -> Result<&'a [u8]> {
        if no == 0 || no > self.page_count {
            return Err(corrupt(format!("page {no} out of range 1..={}", self.page_count)));
        }
        let start = u64::from(no - 1) * u64::from(self.page_size);
        let end = start + u64::from(self.usable_size);
        let (start, end) = match (usize::try_from(start), usize::try_from(end)) {
            (Ok(s), Ok(e)) => (s, e),
            _ => return Err(corrupt(format!("page {no} beyond the address space"))),
        };
        self.bytes
            .get(start..end)
            .ok_or_else(|| corrupt(format!("page {no} is past the end of the file")))
    }
}

/// Pages already reached during one traversal: a page reached twice means a cycle or pages
/// shared between cells, both of which are corruption. This bounds every traversal by the
/// number of pages in the file.
pub(crate) struct Visited {
    /// Atomic, so that threads reading parts of one table share it.
    bits: Vec<AtomicU64>,
}

impl Visited {
    pub(crate) fn new(page_count: u32) -> Self {
        let words = (page_count as usize) / 64 + 1;
        Self {
            bits: (0..words).map(|_| AtomicU64::new(0)).collect(),
        }
    }

    pub(crate) fn insert(&self, page: u32) -> Result<()> {
        let word = (page / 64) as usize;
        let bit = 1u64 << (page % 64);
        let slot = self
            .bits
            .get(word)
            .ok_or_else(|| corrupt(format!("page {page} out of range")))?;
        if slot.fetch_or(bit, Ordering::Relaxed) & bit != 0 {
            return Err(corrupt(format!(
                "page {page} is reached twice (cycle or shared page)"
            )));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy)]
struct PageHeader {
    kind: u8,
    n_cells: usize,
    right_child: u32,
    /// Offset of the cell pointer array within the page.
    cell_ptrs: usize,
}

fn page_header(page: &[u8], page_no: u32) -> Result<PageHeader> {
    let off = if page_no == 1 { HEADER_LEN } else { 0 };
    let kind = *page
        .get(off)
        .ok_or_else(|| corrupt(format!("page {page_no} has no b-tree header")))?;
    let interior = match kind {
        TABLE_INTERIOR | INDEX_INTERIOR => true,
        TABLE_LEAF | INDEX_LEAF => false,
        k => {
            return Err(corrupt(format!(
                "page {page_no} has invalid b-tree page type {k:#04x}"
            )));
        }
    };
    let n_cells = usize::from(be_u16(page, off + 3)?);
    let (right_child, hdr_len) = if interior {
        (be_u32(page, off + 8)?, 12)
    } else {
        (0, 8)
    };
    let cell_ptrs = off + hdr_len;
    if cell_ptrs + 2 * n_cells > page.len() {
        return Err(corrupt(format!(
            "page {page_no}: {n_cells} cells do not fit in the page"
        )));
    }
    Ok(PageHeader {
        kind,
        n_cells,
        right_child,
        cell_ptrs,
    })
}

fn cell_offset(page: &[u8], hdr: &PageHeader, i: usize, page_no: u32) -> Result<usize> {
    let off = usize::from(be_u16(page, hdr.cell_ptrs + 2 * i)?);
    if off < hdr.cell_ptrs + 2 * hdr.n_cells || off >= page.len() {
        return Err(corrupt(format!(
            "page {page_no}: cell pointer {off} outside the cell content area"
        )));
    }
    Ok(off)
}

/// How many payload bytes of a table-leaf cell are stored on the b-tree page itself.
fn local_payload(p: u64, usable: u32) -> u64 {
    local_payload_max(p, usable, u64::from(usable) - 35)
}

/// How many payload bytes of an index cell (leaf or interior) are stored on the page itself:
/// as a table leaf, with X = ((U-12)*64/255)-23.
fn index_local_payload(p: u64, usable: u32) -> u64 {
    let u = u64::from(usable);
    local_payload_max(p, usable, (u - 12) * 64 / 255 - 23)
}

fn local_payload_max(p: u64, usable: u32, max_local: u64) -> u64 {
    let u = u64::from(usable);
    if p <= max_local {
        return p;
    }
    let min_local = (u - 12) * 32 / 255 - 23;
    let k = min_local + (p - min_local) % (u - 4);
    if k <= max_local { k } else { min_local }
}

/// Assemble a cell payload of `total` bytes whose first bytes start at `start` on `page`.
fn read_payload<'p>(
    src: &PageSource<'_>,
    visited: &Visited,
    page: &'p [u8],
    page_no: u32,
    start: usize,
    total: u64,
    index: bool,
) -> Result<Cow<'p, [u8]>> {
    let usable = u64::from(src.usable_size);
    // An honest payload never needs more pages than the file has, which also caps allocation.
    if total > u64::from(src.page_count) * usable {
        return Err(corrupt(format!(
            "page {page_no}: payload of {total} bytes is larger than the file"
        )));
    }
    let local = if index {
        index_local_payload(total, src.usable_size)
    } else {
        local_payload(total, src.usable_size)
    };
    let local_usize = usize::try_from(local).map_err(|_| corrupt("payload size overflow"))?;
    let total_usize = usize::try_from(total).map_err(|_| corrupt("payload size overflow"))?;
    let local_end = start
        .checked_add(local_usize)
        .ok_or_else(|| corrupt("payload offset overflow"))?;
    let local_bytes = page
        .get(start..local_end)
        .ok_or_else(|| corrupt(format!("page {page_no}: cell payload runs past the page")))?;
    if local == total {
        return Ok(Cow::Borrowed(local_bytes));
    }
    let mut out = Vec::with_capacity(total_usize);
    out.extend_from_slice(local_bytes);
    let mut next = be_u32(page, local_end)?;
    let chunk = src.usable_size as usize - 4;
    while out.len() < total_usize {
        if next == 0 {
            return Err(corrupt(format!("page {page_no}: overflow chain ends early")));
        }
        visited.insert(next)?;
        let ov = src.page(next)?;
        let take = chunk.min(total_usize - out.len());
        let data = ov
            .get(4..4 + take)
            .ok_or_else(|| corrupt(format!("overflow page {next} too short")))?;
        out.extend_from_slice(data);
        next = be_u32(ov, 0)?;
    }
    Ok(Cow::Owned(out))
}

/// The leaf pages of the rowid table rooted at `root`, in rowid order.
pub(crate) fn table_leaves(src: &PageSource<'_>, root: u32, visited: &Visited) -> Result<Vec<u32>> {
    let mut leaves = Vec::new();
    // the pages still to visit, the next one last, each with its depth
    let mut todo = vec![(root, 0usize)];
    while let Some((page_no, depth)) = todo.pop() {
        if depth >= MAX_DEPTH {
            return Err(corrupt(format!("b-tree deeper than {MAX_DEPTH} levels")));
        }
        visited.insert(page_no)?;
        let page = src.page(page_no)?;
        let hdr = page_header(page, page_no)?;
        match hdr.kind {
            TABLE_LEAF => leaves.push(page_no),
            TABLE_INTERIOR => {
                todo.push((hdr.right_child, depth + 1));
                for i in (0..hdr.n_cells).rev() {
                    let off = cell_offset(page, &hdr, i, page_no)?;
                    todo.push((be_u32(page, off)?, depth + 1));
                }
            }
            _ => {
                return Err(corrupt(format!(
                    "page {page_no}: index page inside a table b-tree"
                )));
            }
        }
    }
    Ok(leaves)
}

/// A run of rows of a `WITHOUT ROWID` table: a leaf page's, or the one that a cell of an interior
/// page holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    Leaf(u32),
    Cell(u32, usize),
}

/// The parts of the `WITHOUT ROWID` table rooted at `root`, in primary-key order: an interior
/// page's cell comes after its left child's rows and before the next child's.
pub(crate) fn index_parts(src: &PageSource<'_>, root: u32, visited: &Visited) -> Result<Vec<Part>> {
    enum Todo {
        Page(u32, usize),
        Cell(u32, usize),
    }
    let mut parts = Vec::new();
    // what is still to visit, the next one last
    let mut todo = vec![Todo::Page(root, 0)];
    while let Some(next) = todo.pop() {
        let (page_no, depth) = match next {
            Todo::Cell(page_no, i) => {
                parts.push(Part::Cell(page_no, i));
                continue;
            }
            Todo::Page(page_no, depth) => (page_no, depth),
        };
        if depth >= MAX_DEPTH {
            return Err(corrupt(format!("b-tree deeper than {MAX_DEPTH} levels")));
        }
        visited.insert(page_no)?;
        let page = src.page(page_no)?;
        let hdr = page_header(page, page_no)?;
        match hdr.kind {
            INDEX_LEAF => parts.push(Part::Leaf(page_no)),
            INDEX_INTERIOR => {
                todo.push(Todo::Page(hdr.right_child, depth + 1));
                for i in (0..hdr.n_cells).rev() {
                    let off = cell_offset(page, &hdr, i, page_no)?;
                    todo.push(Todo::Cell(page_no, i));
                    todo.push(Todo::Page(be_u32(page, off)?, depth + 1));
                }
            }
            _ => {
                return Err(corrupt(format!(
                    "page {page_no}: table page inside an index b-tree"
                )));
            }
        }
    }
    Ok(parts)
}

/// The payload of each row of one part of a `WITHOUT ROWID` table.
pub(crate) fn part_payloads(
    src: &PageSource<'_>,
    part: Part,
    visited: &Visited,
    mut each: impl FnMut(&[u8]) -> Result<()>,
) -> Result<()> {
    let (page_no, only) = match part {
        Part::Leaf(page_no) => (page_no, None),
        Part::Cell(page_no, i) => (page_no, Some(i)),
    };
    let page = src.page(page_no)?;
    let hdr = page_header(page, page_no)?;
    let cells = only.map_or(0..hdr.n_cells, |i| i..i.saturating_add(1));
    for i in cells {
        each(&index_cell(src, visited, page, page_no, &hdr, i)?)?;
    }
    Ok(())
}

/// The payload of cell `i` of an index page: a leaf cell is the payload size then the payload;
/// an interior cell has its 4-byte left child first.
fn index_cell<'p>(
    src: &PageSource<'_>,
    visited: &Visited,
    page: &'p [u8],
    page_no: u32,
    hdr: &PageHeader,
    i: usize,
) -> Result<Cow<'p, [u8]>> {
    let mut off = cell_offset(page, hdr, i, page_no)?;
    if hdr.kind == INDEX_INTERIOR {
        off += 4;
    }
    let (payload_len, n1) = read_varint(page, off)?;
    read_payload(src, visited, page, page_no, off + n1, payload_len, true)
}

/// The payload of each cell of a table leaf page, with its rowid.
pub(crate) fn leaf_payloads<'a>(
    src: &PageSource<'a>,
    page_no: u32,
    visited: &Visited,
    mut each: impl FnMut(i64, &[u8]) -> Result<()>,
) -> Result<()> {
    let page = src.page(page_no)?;
    let hdr = page_header(page, page_no)?;
    if hdr.kind != TABLE_LEAF {
        return Err(corrupt(format!("page {page_no} is not a table leaf")));
    }
    for i in 0..hdr.n_cells {
        let (rowid, payload) = leaf_cell(src, visited, page, page_no, &hdr, i)?;
        each(rowid, &payload)?;
    }
    Ok(())
}

/// Cell `i` of a table leaf page: its rowid and payload.
fn leaf_cell<'p>(
    src: &PageSource<'_>,
    visited: &Visited,
    page: &'p [u8],
    page_no: u32,
    hdr: &PageHeader,
    i: usize,
) -> Result<(i64, Cow<'p, [u8]>)> {
    let off = cell_offset(page, hdr, i, page_no)?;
    let (payload_len, n1) = read_varint(page, off)?;
    let (rowid, n2) = read_varint(page, off + n1)?;
    let start = off + n1 + n2;
    let payload = read_payload(src, visited, page, page_no, start, payload_len, false)?;
    Ok((rowid as i64, payload))
}

/// How the values of a stored record map onto a table's declared columns.
#[derive(Debug, Clone, Default)]
pub(crate) struct RowLayout {
    /// For each declared column: `Some(index in the record)`, or `None` for a VIRTUAL generated
    /// column, which is not stored.
    pub storage: Vec<Option<usize>>,
    /// The `INTEGER PRIMARY KEY` column, which reads as the rowid.
    pub rowid_alias: Option<usize>,
    /// Columns with REAL affinity, whose stored integers read back as reals.
    pub real: Vec<bool>,
    /// Value of each declared column when a record is shorter than the table (columns added by
    /// `ALTER TABLE ... ADD COLUMN` after the row was written).
    pub defaults: Vec<Value>,
}

impl RowLayout {
    /// A layout for a table with `n` plain columns and no rowid alias.
    pub fn plain(n: usize) -> Self {
        Self {
            storage: (0..n).map(Some).collect(),
            rowid_alias: None,
            real: vec![false; n],
            defaults: vec![Value::Null; n],
        }
    }

    /// Whether the record's values are the declared columns, in order.
    fn in_order(&self) -> bool {
        self.storage.iter().enumerate().all(|(ci, s)| *s == Some(ci))
    }

    /// [`RowLayout::build`] of a layout [`RowLayout::in_order`]: the record itself, changed in place.
    fn build_in_order(&self, rowid: i64, mut record: Vec<Value>) -> Vec<Value> {
        for ci in record.len()..self.storage.len() {
            record.push(self.defaults.get(ci).cloned().unwrap_or(Value::Null));
        }
        if let Some(v) = self.rowid_alias.and_then(|ci| record.get_mut(ci)) {
            *v = Value::Integer(rowid);
        }
        for (v, _) in record.iter_mut().zip(&self.real).filter(|(_, real)| **real) {
            if let Value::Integer(i) = v {
                *v = Value::Real(*i as f64);
            }
        }
        record
    }

    fn build(&self, rowid: i64, record: Vec<Value>) -> Vec<Value> {
        let stored = self.storage.iter().filter(|s| s.is_some()).count();
        let mut record: Vec<Option<Value>> = record.into_iter().map(Some).collect();
        let mut values = Vec::with_capacity(self.storage.len().max(record.len()));
        for (ci, slot) in self.storage.iter().enumerate() {
            let v = if self.rowid_alias == Some(ci) {
                Value::Integer(rowid)
            } else {
                match slot {
                    None => Value::Null,
                    Some(s) => match record.get_mut(*s).and_then(Option::take) {
                        Some(v) => v,
                        None => self.defaults.get(ci).cloned().unwrap_or(Value::Null),
                    },
                }
            };
            let v = match v {
                Value::Integer(i) if self.real.get(ci).copied().unwrap_or(false) => Value::Real(i as f64),
                v => v,
            };
            values.push(v);
        }
        values.extend(record.into_iter().skip(stored).flatten());
        values
    }
}

#[derive(Debug, Clone, Copy)]
struct Frame {
    page_no: u32,
    hdr: PageHeader,
    /// Next cell to visit; for interior pages `n_cells` means "the right child".
    next: usize,
}

/// Iterator over the rows of a rowid table, in rowid order, or of a `WITHOUT ROWID` table, in
/// primary-key order (its rows read with rowid 0).
///
/// Yields `Err` once and then stops if the file turns out to be malformed.
pub struct Rows<'a> {
    src: PageSource<'a>,
    layout: RowLayout,
    /// [`RowLayout::in_order`].
    in_order: bool,
    stack: Vec<Frame>,
    visited: Visited,
    failed: bool,
    /// Walks an index b-tree (a `WITHOUT ROWID` table), where every cell holds a row.
    index: bool,
}

impl std::fmt::Debug for Rows<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Rows")
            .field("depth", &self.stack.len())
            .field("failed", &self.failed)
            .finish()
    }
}

impl<'a> Rows<'a> {
    pub(crate) fn new(src: PageSource<'a>, root: u32, layout: RowLayout) -> Result<Self> {
        Self::start(src, root, layout, false)
    }

    /// The rows of a `WITHOUT ROWID` table rooted at `root` (an index b-tree whose keys are the
    /// records, `layout` mapping them to the declared columns).
    pub(crate) fn new_index(src: PageSource<'a>, root: u32, layout: RowLayout) -> Result<Self> {
        Self::start(src, root, layout, true)
    }

    fn build(&self, rowid: i64, record: Vec<Value>) -> Vec<Value> {
        if self.in_order {
            self.layout.build_in_order(rowid, record)
        } else {
            self.layout.build(rowid, record)
        }
    }

    fn start(src: PageSource<'a>, root: u32, layout: RowLayout, index: bool) -> Result<Self> {
        let mut rows = Self {
            src,
            in_order: layout.in_order(),
            layout,
            stack: Vec::new(),
            visited: Visited::new(src.page_count),
            failed: false,
            index,
        };
        rows.push(root)?;
        Ok(rows)
    }

    fn push(&mut self, page_no: u32) -> Result<()> {
        if self.stack.len() >= MAX_DEPTH {
            return Err(corrupt(format!("b-tree deeper than {MAX_DEPTH} levels")));
        }
        self.visited.insert(page_no)?;
        let page = self.src.page(page_no)?;
        let hdr = page_header(page, page_no)?;
        let table_page = hdr.kind == TABLE_INTERIOR || hdr.kind == TABLE_LEAF;
        if table_page == self.index {
            return Err(corrupt(if self.index {
                format!("page {page_no}: table page inside an index b-tree")
            } else {
                format!("page {page_no}: index page inside a table b-tree")
            }));
        }
        self.stack.push(Frame {
            page_no,
            hdr,
            next: 0,
        });
        Ok(())
    }

    fn leaf_row(&mut self, page_no: u32, hdr: &PageHeader, i: usize) -> Result<Row> {
        let page = self.src.page(page_no)?;
        let (rowid, payload) = leaf_cell(&self.src, &self.visited, page, page_no, hdr, i)?;
        let record = decode_record(&payload, self.src.encoding)?;
        Ok(Row {
            rowid,
            values: self.build(rowid, record),
        })
    }

    /// The row held by cell `i` of an index page.
    fn index_row(&mut self, page_no: u32, hdr: &PageHeader, i: usize) -> Result<Row> {
        let page = self.src.page(page_no)?;
        let payload = index_cell(&self.src, &self.visited, page, page_no, hdr, i)?;
        let record = decode_record(&payload, self.src.encoding)?;
        Ok(Row {
            rowid: 0,
            values: self.build(0, record),
        })
    }

    /// The next row of an index b-tree, in key order: B-tree (not B+tree) pages, so an interior
    /// page's cell `i` comes after its left child's rows and before the next child's. `next` of
    /// an interior frame counts steps: `2i` enters child `i`, `2i + 1` yields cell `i`, `2n`
    /// enters the right child.
    fn step_index(&mut self) -> Result<Option<Row>> {
        loop {
            let Some(frame) = self.stack.last_mut() else {
                return Ok(None);
            };
            let Frame { page_no, hdr, next } = *frame;
            if hdr.kind == INDEX_LEAF {
                if next < hdr.n_cells {
                    frame.next += 1;
                    return self.index_row(page_no, &hdr, next).map(Some);
                }
                self.stack.pop();
                continue;
            }
            let cells = hdr.n_cells.saturating_mul(2);
            if next > cells {
                self.stack.pop();
                continue;
            }
            frame.next += 1;
            if next == cells {
                self.push(hdr.right_child)?;
            } else if next % 2 == 1 {
                return self.index_row(page_no, &hdr, next / 2).map(Some);
            } else {
                let page = self.src.page(page_no)?;
                let off = cell_offset(page, &hdr, next / 2, page_no)?;
                let child = be_u32(page, off)?;
                self.push(child)?;
            }
        }
    }

    fn step(&mut self) -> Result<Option<Row>> {
        if self.index {
            return self.step_index();
        }
        loop {
            let Some(frame) = self.stack.last_mut() else {
                return Ok(None);
            };
            let Frame { page_no, hdr, next } = *frame;
            if hdr.kind == TABLE_LEAF {
                if next < hdr.n_cells {
                    frame.next += 1;
                    return self.leaf_row(page_no, &hdr, next).map(Some);
                }
                self.stack.pop();
                continue;
            }
            let child = if next < hdr.n_cells {
                let page = self.src.page(page_no)?;
                let off = cell_offset(page, &hdr, next, page_no)?;
                be_u32(page, off)?
            } else if next == hdr.n_cells {
                hdr.right_child
            } else {
                self.stack.pop();
                continue;
            };
            frame.next += 1;
            self.push(child)?;
        }
    }
}

impl Iterator for Rows<'_> {
    type Item = Result<Row>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.failed {
            return None;
        }
        match self.step() {
            Ok(Some(row)) => Some(Ok(row)),
            Ok(None) => None,
            Err(e) => {
                self.failed = true;
                self.stack.clear();
                Some(Err(e))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_payload_formula() {
        // usable 512: max local 477, min local 39
        assert_eq!(local_payload(477, 512), 477);
        assert_eq!(local_payload(478, 512), 39);
        assert_eq!(local_payload(39 + 508 + 100, 512), 139);
        assert_eq!(local_payload(39 + 508, 512), 39);
        // usable 65536
        assert_eq!(local_payload(65501, 65536), 65501);
        assert!(local_payload(70000, 65536) <= 65501);
    }

    /// A record changed in place gives the values the general mapping gives.
    #[test]
    fn records_in_order_are_mapped_in_place() {
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut below = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 20) % n
        };
        for _ in 0..5_000 {
            let n = below(5) as usize;
            let mut value = |i: i64| match below(3) {
                0 => Value::Integer(i),
                1 => Value::Real(0.5),
                _ => Value::Text("a".into()),
            };
            let record: Vec<Value> = (0..7).map(&mut value).collect();
            let defaults = (10..10 + n as i64).map(&mut value).collect();
            let record = record.into_iter().take(below(8) as usize).collect::<Vec<_>>();
            let layout = RowLayout {
                storage: (0..n).map(Some).collect(),
                rowid_alias: (n > 0 && below(2) == 0).then(|| below(n as u64) as usize),
                real: (0..n).map(|_| below(2) == 0).collect(),
                defaults,
            };
            assert!(layout.in_order());
            assert_eq!(
                layout.build_in_order(42, record.clone()),
                layout.build(42, record)
            );
        }
        let swapped = RowLayout {
            storage: vec![Some(1), Some(0)],
            ..RowLayout::plain(2)
        };
        assert!(!swapped.in_order());
    }

    #[test]
    fn visited_detects_repeat() {
        let v = Visited::new(10);
        v.insert(3).unwrap();
        assert!(v.insert(3).is_err());
        assert!(v.insert(10).is_ok());
        assert!(v.insert(10_000).is_err());
    }
}
