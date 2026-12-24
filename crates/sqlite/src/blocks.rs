//! A table read by blocks of leaf pages (a `WITHOUT ROWID` table's interior rows with them), each by itself, so that several threads may read
//! one table, its values borrowed from the file's pages (docs/formats/sqlite.md, *Reading a large
//! table*).
//!
//! Role: parse sqlite table

use crate::btree::{
    PageSource, Part, RowLayout, Visited, index_parts, leaf_payloads, part_payloads, table_leaves,
};
use crate::record::{ValueRef, decode_refs};
use crate::{Result, corrupt};

/// The bytes of leaf pages a block holds, about: small enough that a few blocks keep every thread
/// busy, large enough that handing one over costs little.
const BLOCK_BYTES: usize = 4 << 20;

/// Where a table's rows are, in their order.
enum Pages {
    /// The leaf pages of a rowid table.
    Rowid(Vec<u32>),
    /// The leaf pages and interior cells of a `WITHOUT ROWID` table, about as many of each.
    Keyed(Vec<Part>),
}

impl Pages {
    fn len(&self) -> usize {
        match self {
            Pages::Rowid(p) => p.len(),
            Pages::Keyed(p) => p.len(),
        }
    }
}

/// A table's pages, in rowid or primary-key order, cut into blocks.
pub struct Blocks<'a> {
    src: PageSource<'a>,
    layout: RowLayout,
    pages: Pages,
    per_block: usize,
    /// The pages reached, shared by every thread: an overflow page belongs to one row.
    visited: Visited,
}

impl<'a> Blocks<'a> {
    pub(crate) fn new(src: PageSource<'a>, root: u32, layout: RowLayout) -> Result<Self> {
        let visited = Visited::new(src.page_count);
        let pages = Pages::Rowid(table_leaves(&src, root, &visited)?);
        Ok(Self::of(src, layout, pages, visited))
    }

    /// The blocks of a `WITHOUT ROWID` table, `layout` mapping its records to the declared
    /// columns.
    pub(crate) fn keyed(src: PageSource<'a>, root: u32, layout: RowLayout) -> Result<Self> {
        let visited = Visited::new(src.page_count);
        let pages = Pages::Keyed(index_parts(&src, root, &visited)?);
        Ok(Self::of(src, layout, pages, visited))
    }

    fn of(src: PageSource<'a>, layout: RowLayout, pages: Pages, visited: Visited) -> Self {
        let leaves = (BLOCK_BYTES / src.page_size.max(1) as usize).max(1);
        Self {
            src,
            layout,
            per_block: match pages {
                Pages::Rowid(_) => leaves,
                Pages::Keyed(_) => leaves.saturating_mul(2),
            },
            pages,
            visited,
        }
    }

    /// How many blocks there are.
    pub fn len(&self) -> usize {
        self.pages.len().div_ceil(self.per_block)
    }

    pub fn is_empty(&self) -> bool {
        self.pages.len() == 0
    }

    /// Hands every row of block `i` to `row`, one value per declared column in declaration order.
    /// A block is read once: its rows' overflow pages, reached a second time, would read as pages
    /// two rows share. `row` stops the block by giving false.
    pub fn read(&self, i: usize, mut row: impl FnMut(&[ValueRef<'_>]) -> bool) -> Result<()> {
        let from = i.saturating_mul(self.per_block);
        let to = from.saturating_add(self.per_block).min(self.pages.len());
        let past = || corrupt("a block past the table");
        let mut going = true;
        let mut one = |rowid: i64, payload: &[u8]| {
            if !going {
                return Ok(());
            }
            let mut record = Vec::with_capacity(self.layout.storage.len());
            decode_refs(payload, self.src.encoding, &mut record)?;
            going = row(&self.layout.place(rowid, record));
            Ok(())
        };
        match &self.pages {
            Pages::Rowid(leaves) => {
                for &page_no in leaves.get(from..to).ok_or_else(past)? {
                    leaf_payloads(&self.src, page_no, &self.visited, &mut one)?;
                }
            }
            Pages::Keyed(parts) => {
                for &part in parts.get(from..to).ok_or_else(past)? {
                    part_payloads(&self.src, part, &self.visited, |payload| one(0, payload))?;
                }
            }
        }
        Ok(())
    }
}

impl RowLayout {
    /// A stored record's values as the table's declared columns: the rowid, defaults of columns
    /// added since, integers of a REAL column as reals; values past the declared columns dropped.
    fn place<'r>(&'r self, rowid: i64, mut record: Vec<ValueRef<'r>>) -> Vec<ValueRef<'r>> {
        let in_order = self.storage.iter().enumerate().all(|(ci, s)| *s == Some(ci));
        if in_order {
            record.truncate(self.storage.len());
            let missing = self.defaults.iter().skip(record.len());
            record.extend(missing.map(ValueRef::from));
            if let Some(v) = self.rowid_alias.and_then(|ci| record.get_mut(ci)) {
                *v = ValueRef::Integer(rowid);
            }
            for (v, real) in record.iter_mut().zip(&self.real) {
                if let (ValueRef::Integer(i), true) = (&*v, *real) {
                    *v = ValueRef::Real(*i as f64);
                }
            }
            return record;
        }
        let mut out = Vec::with_capacity(self.storage.len());
        for (ci, slot) in self.storage.iter().enumerate() {
            let v = if self.rowid_alias == Some(ci) {
                ValueRef::Integer(rowid)
            } else {
                match slot.map(|s| record.get_mut(s).map(std::mem::take)) {
                    None => ValueRef::Null,
                    Some(Some(v)) => v,
                    Some(None) => self.defaults.get(ci).map(ValueRef::from).unwrap_or_default(),
                }
            };
            out.push(match v {
                ValueRef::Integer(i) if self.real.get(ci).copied().unwrap_or(false) => {
                    ValueRef::Real(i as f64)
                }
                v => v,
            });
        }
        out
    }
}
