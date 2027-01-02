//! Columns read in a few rows alone (docs/dev/column-store.md, "Lists of rows"): a list of a hundred rows is ordered by one
//! column and shows others, of which it needs a hundred ids and as many values. The blocks they are in are
//! decompressed; no segment is copied, no id is numbered, and no dictionary is opened.
//!
//! What a column gave is kept, for the same list asked again; other rows of it read the column whole
//! ([`VertipaqStore::few_rows`] gives `None`), which then answers every other list from memory.
//!
//! Role: read column value (incremental)

use bicraft_env::seams::Seam;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, PoisonError};

use bicraft_vertipaq::idf::IdfRanges;
use bicraft_vertipaq::{
    CellValue, ColumnMeta, EncodingKind, FIRST_DATA_ID, IdDecoder, NULL_DATA_ID, parse_idfmeta,
};

use super::{Ahead, ColumnLoc, VertipaqStore, read_unsettled, values};

/// Rows read alone, most.
pub(crate) const FEW_ROWS: Seam = Seam::new("store::fewrows::FEW_ROWS", 1 << 10);

/// The values that columns gave, by [`ColumnLoc::id`]: of these rows, ascending.
pub(super) type Given = Arc<Mutex<HashMap<u64, Arc<Few>>>>;

/// Some rows of a column, ascending, and the value of each.
#[derive(Debug)]
pub(crate) struct Few {
    rows: Vec<u32>,
    values: Vec<CellValue>,
}

impl Few {
    /// The value of row `row`; `None`: it is none of them.
    pub fn value(&self, row: u32) -> Option<&CellValue> {
        let at = self.rows.binary_search(&row).ok()?;
        self.values.get(at)
    }

    fn has(&self, rows: &[u32]) -> bool {
        rows.iter().all(|r| self.rows.binary_search(r).is_ok())
    }
}

/// A column being read: its segments with the rows asked for in each, counted from its start.
struct Reading<'l> {
    loc: &'l ColumnLoc,
    parts: Vec<Part>,
}

/// Bytes read of the backup, by where they are.
type Read = Vec<(Range<usize>, Vec<u8>)>;

struct Part {
    idf: Range<usize>,
    meta: ColumnMeta,
    rows: Vec<Vec<u64>>,
}

impl VertipaqStore {
    fn given(&self, id: u64) -> Option<Arc<Few>> {
        let given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
        given.get(&id).cloned()
    }

    /// Bytes of the dictionary of a column; 0 without one.
    pub fn dictionary_bytes(&self, table: &str, column: &str) -> usize {
        let loc = self.columns.get(&(table.to_lowercase(), column.to_lowercase()));
        loc.and_then(|l| l.dictionary.as_ref()).map_or(0, Range::len)
    }

    /// The values of the columns `wanted` of a table in its rows `rows`. `None` for one that is to be read whole: it
    /// gave other rows before, or its file does not say them so (its reader then says what is wrong).
    pub fn few_rows(&self, wanted: &[(String, String)], rows: &[u32]) -> Vec<Option<Arc<Few>>> {
        let mut sorted = rows.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        let mut out: Vec<Option<Arc<Few>>> = vec![None; wanted.len()];
        let mut left: Vec<(usize, Reading<'_>)> = Vec::new();
        for (i, (table, column)) in wanted.iter().enumerate() {
            let Some(loc) = self.columns.get(&(table.to_lowercase(), column.to_lowercase())) else {
                continue;
            };
            match self.given(loc.id) {
                Some(few) if few.has(&sorted) => {
                    if let Some(out) = out.get_mut(i) {
                        *out = Some(few);
                    }
                }
                Some(_) => {}
                None => left.extend(self.reading(loc, &sorted).map(|r| (i, r))),
            }
        }
        if left.is_empty() || sorted.is_empty() || sorted.len() > FEW_ROWS.get() {
            return out;
        }
        let Some(ranged) = self.compressed() else {
            return out;
        };
        // the blocks of all of them at once, on every thread
        let files: Vec<Range<usize>> = left.iter().flat_map(|(_, r)| r.blocks()).collect();
        let ahead = Ahead::of(&ranged, &files);
        bicraft_env::timings::mark("few rows: blocks decoded");
        let mut read = files.clone();
        read.sort_unstable_by_key(|r| (r.start, r.end));
        read.dedup();
        let bytes = super::read_each_unsettled(&self.abf, &read).unwrap_or_default();
        let read: Read = read.into_iter().zip(bytes).collect();
        let ids: Vec<Option<Vec<u32>>> = left.iter().map(|(_, r)| self.ids(r, &read)).collect();
        drop(read);
        drop(ahead);
        for ((i, r), ids) in left.iter().zip(ids) {
            let few = ids.and_then(|ids| self.values_of(r.loc, &ids)).map(|values| {
                Arc::new(Few {
                    rows: sorted.clone(),
                    values,
                })
            });
            if let (Some(few), Some(out)) = (few, out.get_mut(*i)) {
                let mut given = self.given.lock().unwrap_or_else(PoisonError::into_inner);
                given.insert(r.loc.id, Arc::clone(&few));
                *out = Some(few);
            }
        }
        bicraft_env::timings::mark("few rows: values read");
        out
    }

    /// Where the rows `rows`, ascending, are in the segments of a column.
    fn reading<'l>(&self, loc: &'l ColumnLoc, rows: &[u32]) -> Option<Reading<'l>> {
        let mut left = rows.iter().map(|r| u64::from(*r)).peekable();
        let (mut parts, mut start) = (Vec::with_capacity(loc.parts.len()), 0u64);
        for (idf, meta) in &loc.parts {
            let meta = read_unsettled(&self.abf, meta, |b| {
                parse_idfmeta(&b).map_err(|e| super::Miss::Error(e.to_string()))
            })
            .ok()?;
            let mut of = Vec::with_capacity(meta.segments.len());
            for seg in &meta.segments {
                let end = start.checked_add(seg.records)?;
                let mut own = Vec::new();
                while let Some(r) = left.next_if(|r| *r < end) {
                    own.push(r.saturating_sub(start));
                }
                of.push(own);
                start = end;
            }
            parts.push(Part {
                idf: idf.clone(),
                meta,
                rows: of,
            });
        }
        left.peek().is_none().then_some(Reading { loc, parts })
    }

    /// The data ids of the rows of `r`; `read` holds the bytes most of them are in.
    fn ids(&self, r: &Reading<'_>, read: &Read) -> Option<Vec<u32>> {
        let mut out = Vec::new();
        for part in &r.parts {
            let bytes = |at: Range<u64>| -> Option<Vec<u8>> {
                let at = within(&part.idf, &at)?;
                let before = read.partition_point(|(r, _)| r.start <= at.start).checked_sub(1);
                if let Some((r, bytes)) = before.and_then(|i| read.get(i))
                    && at.end <= r.end
                {
                    return bytes
                        .get(at.start - r.start..at.end - r.start)
                        .map(<[u8]>::to_vec);
                }
                read_unsettled(&self.abf, &at, |b| Ok(b.into_owned())).ok()
            };
            let mut word = |at: u64| -> Option<u64> {
                let b = bytes(at..at.checked_add(8)?)?;
                b.first_chunk::<8>().map(|w| u64::from_le_bytes(*w))
            };
            let len = part.idf.len() as u64;
            let places: Vec<IdfRanges> =
                bicraft_vertipaq::idf::locate_idf(len, &part.meta, &mut word).ok()?;
            for ((seg, at), rows) in part.meta.segments.iter().zip(&places).zip(&part.rows) {
                if !rows.is_empty() {
                    let mut read = bytes;
                    out.extend(bicraft_vertipaq::row_ids(seg, at, rows, &mut read)?);
                }
            }
        }
        Some(out)
    }

    /// The value of each of the data ids `ids` of a column.
    fn values_of(&self, loc: &ColumnLoc, ids: &[u32]) -> Option<Vec<CellValue>> {
        let decoder = IdDecoder::new(loc.encoding).ok()?;
        if loc.encoding.kind != EncodingKind::Hash {
            return ids.iter().map(|id| decoder.value(*id, None).ok()).collect();
        }
        let mut places: Vec<usize> = Vec::with_capacity(ids.len());
        for id in ids.iter().filter(|id| **id != NULL_DATA_ID) {
            places.push(usize::try_from(id.checked_sub(FIRST_DATA_ID)?).ok()?);
        }
        places.sort_unstable();
        places.dedup();
        let known = match (&loc.dictionary, places.is_empty()) {
            (_, true) => Vec::new(),
            (Some(at), false) => values::some_of(&self.abf, at, &places, true)?,
            (None, false) => return None,
        };
        let logical = loc.encoding.logical_type;
        let value = |id: &u32| {
            let Some(place) = id.checked_sub(FIRST_DATA_ID) else {
                return Some(CellValue::Null);
            };
            let at = places.binary_search(&usize::try_from(place).ok()?).ok()?;
            Some(bicraft_vertipaq::convert(known.get(at)?.clone(), logical))
        };
        ids.iter().map(value).collect()
    }
}

/// The bytes `at` of the file `of` of the backup.
fn within(of: &Range<usize>, at: &Range<u64>) -> Option<Range<usize>> {
    let place = |n: u64| of.start.checked_add(usize::try_from(n).ok()?);
    let at = place(at.start)?..place(at.end)?;
    (at.start <= at.end && at.end <= of.end).then_some(at)
}

impl Reading<'_> {
    /// What is read of the segments, in the backup.
    fn blocks(&self) -> Vec<Range<usize>> {
        let mut out = Vec::new();
        for part in &self.parts {
            let objects = part.meta.data_objects.as_deref().unwrap_or_default();
            // (a file that does not say where its segments are is walked from its start)
            if objects.len() != part.meta.segments.len() {
                out.push(part.idf.clone());
                continue;
            }
            for ((seg, at), rows) in part.meta.segments.iter().zip(objects).zip(&part.rows) {
                let wanted = bicraft_vertipaq::wanted_of_rows(seg, at, rows).unwrap_or_default();
                out.extend(wanted.iter().filter_map(|r| within(&part.idf, r)));
            }
        }
        out
    }
}
