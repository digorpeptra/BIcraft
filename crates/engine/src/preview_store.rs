//! Table data for the viewer's data preview ([`super`]): columns decoded from a VertiPaq backup
//! (a PBIX `DataModel` or a PBIP `.pbi/cache.abf`) or loaded from partitions
//! (`bicraft_data::load_partition_opts`: M queries, DAX literal tables).
//!
//! Every column becomes a [`ColData`]: one code per row into a table of distinct values, code 0
//! being blank. Grouping then works on codes, and values are looked up once per distinct code.

use bicraft_env::seams::Seam;
use bicraft_model::NameCase;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::ops::Range;
use std::path::Path;
use std::sync::atomic::AtomicU64;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use bicraft_locale::collation::TextOrder;
use bicraft_model::{SemanticModel, Table};
use bicraft_scan::pool::{Looking as _, Once as _};
use bicraft_sqlite::Value as Sql;
use bicraft_vertipaq::system::TextStorage;
use bicraft_vertipaq::{
    CellValue, ColumnEncoding, EncodingKind, LogicalType, NULL_DATA_ID, Parts, decode_data_ids,
    distinct_ids_to_values, parse_dictionary, parse_idfmeta,
};

use crate::kept_here::Home;
use crate::write_memory::Loading;

#[path = "preview_store_cut.rs"]
mod cut;
#[cfg(test)]
pub(crate) use cut::stands_apart;
pub(crate) use cut::{CutPart, Cuts, Layout, Which};
#[path = "preview_store_fewrows.rs"]
mod fewrows;
pub(crate) use fewrows::{FEW_ROWS, Few};
#[path = "preview_store_index.rs"]
mod index;
pub(crate) use index::CodeIndex;
#[path = "preview_store_joins.rs"]
mod joins;
#[path = "preview_store_lazy.rs"]
mod lazy;
pub(crate) use lazy::LazyLimits;
#[path = "preview_store_known.rs"]
mod known;
pub(crate) use known::fuzz as fuzz_known;
#[path = "preview_store_names.rs"]
mod names;
#[path = "preview_store_part.rs"]
pub(super) mod part;
#[path = "preview_store_sought.rs"]
mod sought;
#[path = "preview_store_values.rs"]
mod values;
#[path = "preview_store_waiting.rs"]
mod waiting;
pub(crate) use part::StoredPart;
pub(crate) use sought::MOST as MOST_SOUGHT;
#[cfg(test)]
pub(crate) use values::SIZED;
pub(crate) use values::{ById, Decoded, Held, Kinds, Stated, Values};
#[cfg(test)]
pub(crate) use waiting::ALWAYS_BY_ROW;
pub(crate) use waiting::{ByRow, WaitingColumn, make_ready};

/// Why a column has no data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Miss {
    /// The session has no data for it (no backup, no literal partition…).
    Unavailable(String),
    /// Data exists but something failed (decoding, limits).
    Error(String),
}

/// One decoded column: `codes[row]` indexes `values`; `values[0]` is always blank.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ColData {
    pub codes: Codes,
    pub values: Values,
    /// What evaluations derive from the values, computed once per decoded column and shared by
    /// every query over the same data.
    pub derived: Derived,
}

/// The code of each row of a column: in memory, or kept compressed (the VertiPaq segments of a
/// stored column, read a block at a time by the storage engine; [`Codes::plain`] unpacks them
/// once for the evaluator paths that need one code per row).
pub(crate) enum Codes {
    Plain(Vec<u32>),
    Packed {
        packed: Box<bicraft_scan::Packed>,
        plain: OnceLock<Vec<u32>>,
        /// Some row has the blank code 0 (known when the column is read).
        blank: bool,
        /// `(a, b)`: every data id `i` from `FIRST_DATA_ID` on holds the value `a + b × i` (in
        /// units: Currency 1/10 000, whole numbers 1) and the ids below are blanks (a
        /// value-encoded column).
        affine: Option<(i64, i64)>,
        /// See [`Codes::origin`].
        origin: Option<u64>,
    },
}

/// Columns of backups met since the process started ([`ColumnLoc::id`]).
static COLUMNS: AtomicU64 = AtomicU64::new(0);

impl Codes {
    /// The column of the backup these are the codes of: read again, whole or segment by segment, it
    /// has the same codes (numbered in the order its rows meet its values). `None`: other data.
    pub fn origin(&self) -> Option<u64> {
        match self {
            Codes::Packed { origin, .. } => *origin,
            Codes::Plain(_) => None,
        }
    }

    /// The compressed segments, when the column is read from them (not unpacked).
    pub fn col_packed(&self) -> Option<&bicraft_scan::Packed> {
        match self {
            Codes::Packed { packed, plain, .. } if plain.get().is_none() => Some(packed.as_ref()),
            _ => None,
        }
    }

    /// The column's values as an affine function of its data ids, when they are
    /// ([`Codes::Packed`]), with the compressed segments.
    pub fn affine(&self) -> Option<(&bicraft_scan::Packed, i64, i64)> {
        match self {
            Codes::Packed {
                packed,
                plain,
                affine: Some((a, b)),
                ..
            } if plain.get().is_none() => Some((packed, *a, *b)),
            _ => None,
        }
    }

    /// Whether some row has the blank code 0, when known without reading the rows.
    pub fn known_blank(&self) -> Option<bool> {
        match self {
            Codes::Packed { blank, .. } => Some(*blank),
            Codes::Plain(_) => None,
        }
    }

    /// Whether some row has the blank code 0.
    pub fn holds_blank(&self) -> bool {
        match self {
            Codes::Packed { blank, .. } => *blank,
            Codes::Plain(codes) => codes.contains(&0),
        }
    }

    pub fn len(&self) -> usize {
        match self {
            Codes::Plain(v) => v.len(),
            Codes::Packed { packed, .. } => packed.rows(),
        }
    }

    /// The code of row `i`.
    pub fn get(&self, i: usize) -> Option<u32> {
        match self {
            Codes::Plain(v) => v.get(i).copied(),
            Codes::Packed { packed, plain, .. } => match plain.get() {
                Some(v) => v.get(i).copied(),
                None => (i < packed.rows()).then(|| packed.get(i)),
            },
        }
    }

    /// The codes as the storage engine's kernels read them.
    pub fn col(&self) -> bicraft_scan::Col<'_> {
        match self {
            Codes::Plain(v) => bicraft_scan::Col::Plain(v),
            Codes::Packed { packed, plain, .. } => match plain.get() {
                Some(v) => bicraft_scan::Col::Plain(v),
                None => bicraft_scan::Col::Packed(packed),
            },
        }
    }

    /// The codes for a reader that comes back at each request: unpacked once and kept for a table of
    /// [`KEPT_ROWS`] at most, else as [`Codes::col`] gives them.
    pub fn col_kept(&self) -> bicraft_scan::Col<'_> {
        match self.len() <= KEPT_ROWS.get() {
            true => bicraft_scan::Col::Plain(self.plain()),
            false => self.col(),
        }
    }

    /// One code per row (unpacked on first use for a compressed column).
    pub fn plain(&self) -> &[u32] {
        match self {
            Codes::Plain(v) => v,
            Codes::Packed { packed, plain, .. }
                if plain.get().is_none()
                    && !admitted(
                        packed.rows().saturating_mul(4),
                        "unpacking a column's codes (one per row)",
                    ) =>
            {
                // refused under the memory limit: no codes, and the evaluation fails (lot 5)
                &[]
            }
            Codes::Packed { packed, plain, .. } => plain.once(|| {
                UNPACKED.fetch_add(packed.rows(), std::sync::atomic::Ordering::Relaxed);
                let mut v = vec![0u32; packed.rows()];
                packed.fill(0, &mut v);
                v
            }),
        }
    }

    pub fn iter(&self) -> std::slice::Iter<'_, u32> {
        self.plain().iter()
    }

    pub fn contains(&self, x: &u32) -> bool {
        self.plain().contains(x)
    }
}

/// Rows of a table whose codes are unpacked to be read again: 4 MB a column.
const KEPT_ROWS: Seam = crate::preview::seam("store::KEPT_ROWS", 1 << 20, 64);

/// Rows of a segment of a loaded column.
pub(crate) const SEGMENT: Seam = crate::preview::seam("store::SEGMENT", 1 << 20, 48);

/// Rows of compressed columns unpacked to one code per row since the start (what the
/// micro-bench reports: evaluator paths that still need a plain column).
pub(crate) static UNPACKED: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Under a memory limit, where an evaluation on this thread reserves the codes it unpacks (lot 5):
/// the pool, the class, the reservations (held until the evaluation ends, then the codes are
/// counted with their column) and the first refusal (the evaluation then fails: no answer is
/// computed from codes that were not unpacked).
pub(crate) struct UnpackGate {
    pub pool: &'static bicraft_mem::Pool,
    pub class: bicraft_mem::Class,
    pub held: Vec<bicraft_mem::Reservation>,
    pub refused: Option<String>,
}

thread_local! {
    pub(crate) static UNPACK: std::cell::RefCell<Option<UnpackGate>> = const { std::cell::RefCell::new(None) };
}

/// Whether `what`, which makes `bytes` of a column, may be done now (always, outside an evaluation
/// under a limit).
fn admitted(bytes: usize, what: &str) -> bool {
    UNPACK.with(|u| {
        let Ok(mut g) = u.try_borrow_mut() else {
            return true;
        };
        let Some(gate) = g.as_mut() else {
            return true;
        };
        // (this evaluation already gives no answer)
        if gate.refused.is_some() {
            return false;
        }
        let mut r = gate.pool.empty(gate.class);
        match r.grow(bytes, None, &mut |_| 0) {
            Ok(()) => {
                gate.held.push(r);
                true
            }
            Err(e) => {
                gate.refused = Some(format!("{what} needs {}: {e}", bicraft_mem::size_text(bytes)));
                false
            }
        }
    })
}

/// Why codes that the evaluation going on needed were not unpacked, so far: what it made of them is no answer.
pub(crate) fn unpack_refused() -> Option<String> {
    UNPACK.with(|u| u.try_borrow().ok()?.as_ref()?.refused.clone())
}

impl Codes {
    /// One code per row, in a list of its own.
    fn copied(&self) -> Vec<u32> {
        match self {
            Codes::Plain(v) => v.clone(),
            Codes::Packed { packed, plain, .. } => plain.get().cloned().unwrap_or_else(|| {
                let mut v = vec![0u32; packed.rows()];
                packed.fill(0, &mut v);
                v
            }),
        }
    }

    /// The same codes kept compressed as VertiPaq would (data id = code + 3, blank 2): segments of
    /// `seg` rows, alternately bit-packed and hybrid RLE (runs of 8 equal codes and more), for
    /// tests and micro-benchmarks of the packed paths on synthetic data.
    #[cfg(test)]
    pub fn pack(col: &ColData, seg: usize) -> Codes {
        Self::pack_with(col, seg, 0)
    }

    /// [`Codes::pack`], value-encoding only columns of at least `value_card` distinct values (as
    /// VertiPaq hash-encodes keys and small sets of numbers).
    #[cfg(test)]
    pub fn pack_with(col: &ColData, seg: usize, value_card: usize) -> Codes {
        use bicraft_scan::{Ids, Run, SegData, Segment};
        let codes = col.codes.plain();
        // value-encoded as VertiPaq would a column of whole numbers or Currency in a small range
        // (data id = value - min + 3), else ids in the codes' order
        let units: Option<Vec<i64>> = col
            .values
            .iter()
            .skip(1)
            .map(|v| match v {
                CellValue::Int(x) | CellValue::Decimal(x) => Some(*x),
                _ => None,
            })
            .collect();
        // (lowest value, step): ids = (value - lowest) / step + 3, as VertiPaq's value encoding
        fn gcd(a: i64, b: i64) -> i64 {
            if b == 0 { a.abs() } else { gcd(b, a % b) }
        }
        let range = units.as_ref().filter(|u| u.len() >= value_card).and_then(|u| {
            let (lo, hi) = (*u.iter().min()?, *u.iter().max()?);
            let width = hi.checked_sub(lo)?;
            let step = u.iter().fold(0i64, |g, x| gcd(g, x - lo)).max(1);
            // (the value of id 0 is one too)
            lo.checked_sub(step.checked_mul(3)?)?;
            (width / step).checked_add(3)?.checked_mul(step)?;
            (width / step < (1 << 30) - 3).then_some((lo, step))
        });
        let id_of_code: Vec<u32> = (0..col.values.len())
            .map(|c| match (c, &units, range) {
                (0, _, _) => 2,
                (c, Some(u), Some((lo, step))) => {
                    ((u.get(c - 1).copied().unwrap_or(lo) - lo) / step + 3) as u32
                }
                (c, _, _) => c as u32 + 3,
            })
            .collect();
        let id = |c: u32| id_of_code.get(c as usize).copied().unwrap_or(2);
        let bits = |vals: &[u32], base: u32| {
            let max = vals.iter().map(|v| v - base).max().unwrap_or(0);
            let need = (32 - max.leading_zeros()).max(1);
            let w = [1u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 16, 21, 32]
                .into_iter()
                .find(|w| u32::from(*w) >= need)
                .unwrap_or(32);
            let per = 64 / usize::from(w);
            let words = vals
                .chunks(per)
                .map(|ch| {
                    ch.iter().enumerate().fold(0u64, |acc, (i, v)| {
                        acc | (u64::from(v - base) << (i * usize::from(w)))
                    })
                })
                .collect();
            Ids::Bits {
                width: w,
                base,
                words,
            }
        };
        let mut segs = Vec::new();
        for (k, chunk) in codes.chunks(seg.max(1)).enumerate() {
            let ids: Vec<u32> = chunk.iter().map(|c| id(*c)).collect();
            let min_id = ids.iter().copied().min().unwrap_or(2);
            let max_id = ids.iter().copied().max().unwrap_or(2);
            // runs of 8 rows or more over 90 % of the segment (sorted data): RLE as VertiPaq
            // would; else one segment in two
            let long: usize = ids
                .chunk_by(|a, b| a == b)
                .filter(|r| r.len() >= 8)
                .map(<[u32]>::len)
                .sum();
            let data = if k % 2 == 0 && long * 10 < ids.len() * 9 {
                SegData::Plain(bits(&ids, 2))
            } else {
                let mut runs: Vec<Run> = Vec::new();
                let mut sub = Vec::new();
                let mut i = 0;
                while i < ids.len() {
                    let mut j = i;
                    while j < ids.len() && ids.get(j) == ids.get(i) {
                        j += 1;
                    }
                    let (start, len) = (i as u32, (j - i) as u32);
                    if j - i >= 8 {
                        runs.push(Run {
                            start,
                            len,
                            id: ids.get(i).copied().unwrap_or(2),
                            packed: false,
                        });
                    } else {
                        match runs.last_mut() {
                            Some(r) if r.packed && r.start + r.len == start => r.len += len,
                            _ => runs.push(Run {
                                start,
                                len,
                                id: sub.len() as u32,
                                packed: true,
                            }),
                        }
                        sub.extend_from_slice(ids.get(i..j).unwrap_or(&[]));
                    }
                    i = j;
                }
                SegData::Rle {
                    runs,
                    sub: bits(&sub, 2),
                }
            };
            segs.push(Segment {
                rows: chunk.len(),
                data,
                min_id,
                max_id,
            });
        }
        // (the ids the rows hold, as a reader of the column finds them: the blank's among them)
        let blank = usize::from(!codes.contains(&0));
        let held = id_of_code.get(blank..).unwrap_or(&[]);
        let lut = bicraft_scan::IdTable::new(held, |k, _| (k + blank) as u32);
        Codes::Packed {
            packed: Box::new(bicraft_scan::Packed::with_ids(segs, lut)),
            plain: OnceLock::new(),
            blank: codes.contains(&0),
            affine: range.map(|(lo, step)| (lo - 3 * step, step)),
            origin: None,
        }
    }
}

impl Codes {
    /// The codes of a loaded column of many rows, of `values` values the blank among them, compressed as those of
    /// a stored column are, the data id of each code two more than it; `None`: too few rows for it.
    fn packed_of(codes: &bicraft_vertipaq::Codes, values: usize) -> Option<Codes> {
        Self::packed_by(codes.len(), values, |from, out| codes.copy_to(from, out))
    }

    /// [`Codes::packed_of`] of the `rows` codes that `read` gives from a row on.
    fn packed_by(rows: usize, values: usize, read: impl Fn(usize, &mut [u32]) + Sync) -> Option<Codes> {
        // (an id past the last there is: no load holds so many values)
        let end = Self::ids_end(values).filter(|_| rows > KEPT_ROWS.get())?;
        let segment = |k: usize| {
            let from = k.saturating_mul(SEGMENT.get());
            let mut ids = vec![0u32; SEGMENT.get().min(rows.saturating_sub(from))];
            read(from, &mut ids);
            for id in &mut ids {
                *id = id.wrapping_add(NULL_DATA_ID);
            }
            bicraft_scan::Segment::of_ids(&ids)
        };
        let segs = bicraft_scan::pool::map(rows.div_ceil(SEGMENT.get()), segment);
        let segs = segs.filter(|segs| segs.iter().all(|s| s.max_id < end))?;
        Some(Self::of_segments(segs, end))
    }

    /// The first data id past those of `values` codes ([`Codes::packed_of`]).
    fn ids_end(values: usize) -> Option<u32> {
        u32::try_from(values).ok()?.checked_add(NULL_DATA_ID)
    }

    /// The codes of `segs`, whose data ids are below `end` ([`Codes::packed_of`]).
    fn of_segments(segs: Vec<bicraft_scan::Segment>, end: u32) -> Codes {
        let blank = segs.iter().any(|s| s.min_id == NULL_DATA_ID);
        let lut = bicraft_scan::IdTable::following(NULL_DATA_ID, end as usize);
        Codes::Packed {
            packed: Box::new(bicraft_scan::Packed::with_ids(segs, lut)),
            plain: OnceLock::new(),
            blank,
            affine: None,
            origin: None,
        }
    }

    /// The segments of a column of `values` values compressed as a load does ([`Codes::packed_of`]); `None` when its
    /// codes are held another way.
    pub fn loaded_segments(&self, values: usize) -> Option<&[bicraft_scan::Segment]> {
        use bicraft_scan::{Ids, SegData};
        let Codes::Packed { packed, affine, .. } = self else {
            return None;
        };
        let end = Self::ids_end(values)? as usize;
        if affine.is_some() || packed.is_lazy() || packed.is_far() || packed.places() != end {
            return None;
        }
        let mut codes = packed.lut().iter().zip(0u32..);
        let made = |s: &bicraft_scan::Segment| {
            s.rows <= SEGMENT.get()
                && match &s.data {
                    SegData::Plain(Ids::Seq { first }) => *first == s.min_id,
                    SegData::Plain(Ids::Bits { base, .. }) => *base == s.min_id,
                    SegData::Rle { runs, .. } => runs.iter().all(|r| !r.packed),
                }
        };
        (codes.all(|(code, id)| *code == id.saturating_sub(NULL_DATA_ID))
            && packed.segments().iter().all(made))
        .then(|| packed.segments())
    }

    /// The codes of `values` values whose segments [`Codes::loaded_segments`] gave, read from a file; `None` when a
    /// segment's ids are not those it says, or are no value's.
    pub fn from_loaded_segments(segs: Vec<bicraft_scan::Segment>, values: usize) -> Option<Codes> {
        let end = Self::ids_end(values)?;
        if segs.iter().any(|s| s.min_id < NULL_DATA_ID || s.max_id >= end) {
            return None;
        }
        let codes = Self::of_segments(segs, end);
        let packed = codes.as_packed()?;
        let told = |(k, s): (usize, &bicraft_scan::Segment)| {
            let ends = |(lo, hi): (u32, u32), z: &(u32, u32)| (lo.min(z.0), hi.max(z.1));
            packed.zones(k).iter().fold((u32::MAX, 0), ends) == (s.min_id, s.max_id)
        };
        packed.segments().iter().enumerate().all(told).then_some(codes)
    }

    /// The compressed segments, when the column is kept so.
    pub fn as_packed(&self) -> Option<&bicraft_scan::Packed> {
        match self {
            Codes::Packed { packed, .. } => Some(packed),
            Codes::Plain(_) => None,
        }
    }
}

impl std::fmt::Debug for Codes {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl Clone for Codes {
    fn clone(&self) -> Self {
        match self {
            Codes::Plain(v) => Codes::Plain(v.clone()),
            Codes::Packed {
                packed,
                blank,
                affine,
                origin,
                ..
            } => Codes::Packed {
                packed: packed.clone(),
                plain: OnceLock::new(),
                blank: *blank,
                affine: *affine,
                origin: *origin,
            },
        }
    }
}

impl PartialEq for Codes {
    fn eq(&self, other: &Self) -> bool {
        self.plain() == other.plain()
    }
}

impl From<Vec<u32>> for Codes {
    fn from(v: Vec<u32>) -> Self {
        Codes::Plain(v)
    }
}

/// The per-code tables derived from a column's values ([`ColData::derived`]), which
/// `dax.clear_cache` drops (the decoded codes stay).
#[derive(Default)]
pub(crate) struct Derived(std::sync::RwLock<Arc<DerivedSet>>);

impl Derived {
    /// The current tables (filled on first use).
    pub fn get(&self) -> Arc<DerivedSet> {
        match self.0.read() {
            Ok(g) => Arc::clone(&g),
            Err(_) => Arc::default(),
        }
    }

    /// The current tables for a question whose texts are told apart as `keys` says: tables of its own, which nobody
    /// keeps, when those of the column are of another language. (The model's changed while the question runs.)
    pub fn get_for(&self, keys: &TextStorage) -> Arc<DerivedSet> {
        let held = self.get();
        if held.told_by.once(|| *keys) == keys {
            held
        } else {
            Arc::default()
        }
    }

    /// What is known of the whole column.
    pub fn facts(&self) -> Arc<super::facts::Facts> {
        Arc::clone(&self.get().facts)
    }

    /// The same, held before the column was made ready.
    pub fn set_facts(&self, facts: Arc<super::facts::Facts>) {
        self.replace(|old| DerivedSet { facts, ..old });
    }

    /// Drops what was computed from the rows (rows per code), as Analysis Services' ClearCache
    /// drops its caches; the tables of the dictionary (value index, sort ranks, per-code values),
    /// part of a column as the engine keeps it in memory, stay.
    pub fn clear(&self) {
        self.replace(|old| DerivedSet {
            counts: OnceLock::new(),
            firsts: OnceLock::new(),
            rows_of: OnceLock::new(),
            ..old
        });
    }

    /// Drops the numbers per code and per row, which one pass over the values makes again.
    pub fn clear_numbers(&self) {
        self.replace(|old| DerivedSet {
            nums: OnceLock::new(),
            currency: OnceLock::new(),
            ints: OnceLock::new(),
            wholes: OnceLock::new(),
            adds_up: OnceLock::new(),
            sums: OnceLock::new(),
            by_value: OnceLock::new(),
            ends_by_row: OnceLock::new(),
            reals: OnceLock::new(),
            units: OnceLock::new(),
            real_rows: OnceLock::new(),
            flat: OnceLock::new(),
            cuts: Arc::default(),
            tells: Arc::default(),
            ..old
        });
    }

    /// Drops the numbers by row that serve beside those by code: a question that comes back makes them again.
    pub fn clear_rows(&self) {
        self.replace(|old| DerivedSet {
            real_rows: OnceLock::new(),
            real_asked: Arc::default(),
            ..old
        });
    }

    /// Bytes of the numbers [`Derived::clear_rows`] drops.
    pub fn rows_bytes(&self) -> usize {
        let held = self.get();
        held.real_rows
            .get()
            .map_or(0, |r| r.as_ref().map_or(0, |v| v.bytes()))
    }

    /// Replaces the first value's code (`last`: the last one's) (the model's language changed).
    pub fn set_end(&self, last: bool, end: End) {
        self.replace(|mut old| {
            let at = if last { &mut old.ends.1 } else { &mut old.ends.0 };
            *at = OnceLock::from(end);
            old
        });
    }

    /// Keeps the first codes of the column's order (`last`: of the order backwards).
    pub fn set_head(&self, last: bool, head: Arc<Head>) {
        self.replace(|mut old| {
            let at = if last { &mut old.heads.1 } else { &mut old.heads.0 };
            *at = OnceLock::from(head);
            old
        });
    }

    /// Keeps the first codes of the column's order in a visual (`last`: of the order backwards).
    pub fn set_shown_head(&self, last: bool, head: Arc<Head>) {
        self.replace(|mut old| {
            let at = if last {
                &mut old.shown_heads.1
            } else {
                &mut old.shown_heads.0
            };
            *at = OnceLock::from(head);
            old
        });
    }

    /// Replaces the sort ranks (the model's language changed).
    pub fn set_ranks(&self, ranks: Ranks) {
        self.replace(|old| DerivedSet {
            ranks: OnceLock::from(ranks),
            ..old
        });
    }

    /// Drops what tells its texts apart by the model's language, which may be another one now: `keys` tells them.
    pub fn leave_language(&self, keys: TextStorage) {
        self.replace(|old| DerivedSet {
            told_by: OnceLock::from(keys),
            index: OnceLock::new(),
            sought: Arc::default(),
            keys: OnceLock::new(),
            ..old
        });
    }

    fn replace(&self, with: impl FnOnce(DerivedSet) -> DerivedSet) {
        if let Ok(mut g) = self.0.write() {
            // (taken out: the numbers of a long column are copied only for a reader that still has them)
            *g = Arc::new(with(Arc::unwrap_or_clone(std::mem::take(&mut *g))));
        }
    }
}

/// The first codes of a column of texts in the order of `<` (`preview_eval_ranks.rs`).
#[derive(Debug)]
pub(crate) struct Head {
    /// The language whose order it is.
    pub lang: TextOrder,
    /// How many were asked for; it holds the values equal to the last one too.
    pub asked: usize,
    /// Each code, and whether its value is another than the one before it.
    pub codes: Vec<(u32, bool)>,
}

/// The place of each code of a column in the order of its values, and the code at each place.
pub(crate) type Places = Arc<(Vec<u32>, Vec<u32>)>;

/// A column's [`Places`] and ranks under the order of a model's language.
pub(crate) type Ranks = (TextOrder, Places, Option<Arc<Vec<u32>>>);

/// The code at one end of a column's order under a model's language; `None`: only blanks.
pub(crate) type End = (TextOrder, Option<u32>);

/// The numbers of a column by code, 8 bytes each, and what is known of them
/// (`preview_eval_vectors.rs`).
#[derive(Debug)]
pub(crate) struct Flat {
    /// The numbers are those of dates.
    pub date: bool,
    /// The bits of a double, or units of Currency (`cur`); one of each stands for a blank.
    pub bits: Vec<u64>,
    pub cur: bool,
    /// A code other than 0 is blank.
    pub blank: bool,
    /// Every value is a whole number (no Currency).
    pub whole: bool,
    /// The largest magnitude (infinite: not known).
    pub most: f64,
    /// The least value and the greatest (units for Currency).
    pub ends: (f64, f64),
}

/// The questions that came for something, the last one by its number.
#[derive(Debug, Default)]
pub(crate) struct Asked {
    last: u64,
    count: u32,
}

impl Asked {
    /// How many came, `question` with them.
    fn with(&mut self, question: u64) -> u32 {
        if self.last != question {
            self.last = question;
            self.count = self.count.saturating_add(1);
        }
        self.count
    }
}

/// See [`Derived`].
#[derive(Default, Clone)]
pub(crate) struct DerivedSet {
    /// How the three tables after it tell texts apart ([`Derived::get_for`]).
    told_by: OnceLock<TextStorage>,
    /// Value key → code.
    pub index: OnceLock<Arc<CodeIndex>>,
    /// The texts looked for without it.
    pub sought: Arc<sought::Sought>,
    /// Numeric value per code.
    pub nums: OnceLock<Arc<Vec<Option<f64>>>>,
    /// Sort rank per code, and the code of each rank; and, when some values sort as equal, the
    /// rank of each code among the different ones ([`super::column_places`]), under the order
    /// given first.
    pub ranks: OnceLock<Ranks>,
    /// The ranks and their codes as `MIN` and `MAX` read them, where NaN is among the values: after every number
    /// (`preview_eval_ranks.rs`). `None`: those of [`Self::ranks`].
    pub ends_ranks: OnceLock<Option<Places>>,
    /// Codes of the first and of the last value in the ranks' order (`preview_eval_ranks.rs`),
    /// under the order given first.
    pub ends: (OnceLock<End>, OnceLock<End>),
    /// The first codes in the order of `<`, and in that order backwards, when the first rows of a
    /// grouping were asked for.
    pub heads: (OnceLock<Arc<Head>>, OnceLock<Arc<Head>>),
    /// The first codes in the order of a visual, and in that order backwards (`preview_ranks_of_some.rs`): a visual refused for the
    /// time they took finds them when it is asked for again.
    pub shown_heads: (OnceLock<Arc<Head>>, OnceLock<Arc<Head>>),
    /// Groups ordered by this column without them.
    pub headless: Arc<std::sync::atomic::AtomicUsize>,
    /// Values compared to find the first or last of some rows without the ranks
    /// (`Engine::ends_by_comparing`).
    pub compared: Arc<std::sync::atomic::AtomicUsize>,
    /// Currency value per code (`None`: not a Currency column, or a value does not convert).
    pub currency: OnceLock<Option<Arc<Vec<Option<i64>>>>>,
    /// Whole-number value per code when every number is whole and a sum over every row stays
    /// exact in a double.
    pub ints: OnceLock<Option<Arc<Vec<Option<i64>>>>>,
    /// Whole number per code of a column of whole numbers, however large.
    pub wholes: OnceLock<Arc<Vec<Option<i64>>>>,
    /// Whether every number of `wholes` is one a sum over all the rows of which stays exact in a double.
    pub adds_up: OnceLock<bool>,
    /// The largest magnitude of those of `currency` or, for a column of whole numbers, of `ints`: what
    /// bounds its sums.
    pub largest: OnceLock<u64>,
    /// The same numbers by data id, as the sums of a compressed column whose values are not told by its
    /// ids add them.
    pub sums: OnceLock<bicraft_scan::ValueTable>,
    /// The same numbers, one a row, for a column of nearly as many values as rows; `None`: too far apart.
    pub by_value: OnceLock<Option<Arc<bicraft_scan::ByValue>>>,
    /// A question looked for the least or the greatest of its cells among the numbers of the rows: the next one has their order.
    pub ends_by_row: OnceLock<()>,
    /// The numbers of a column of doubles as its sums add them, by code or by row; `None`: they are too far
    /// apart for it.
    pub reals: OnceLock<Option<Arc<bicraft_scan::RealValues>>>,
    /// The units of a column of amounts as the sums of their squares read them ([`Derived::reals`]).
    pub units: OnceLock<Option<Arc<bicraft_scan::RealValues>>>,
    /// The same by row, for a column whose table by code no core's cache holds, made once questions come back to it; the
    /// first thing let go of when memory is short.
    pub real_rows: OnceLock<Option<Arc<bicraft_scan::RealValues>>>,
    /// The questions that added them up by code meanwhile.
    pub real_asked: Arc<Mutex<Asked>>,
    /// The values of a column of numbers as the vectors of row expressions read them.
    pub flat: OnceLock<Option<Arc<Flat>>>,
    /// Its values in parts, each with its own numbers by row, beside those of the whole.
    pub cuts: Arc<Cuts>,
    /// Rows per code over the whole column (what an aggregation without filter reads).
    pub counts: OnceLock<Option<Arc<Vec<u64>>>>,
    /// Values of the dictionary that are not blank.
    pub nonblank: OnceLock<usize>,
    /// Whether its numbers rise with their data ids ([`ColData::rising_ids`]).
    pub rising: OnceLock<bool>,
    /// The most its numbers are, either side of zero ([`ColData::extent`]).
    pub extent: OnceLock<Option<f64>>,
    /// The farthest of its numbers from zero, in units of Currency for Currency and decimal ones
    /// (`preview_eval_leading.rs`).
    pub farthest: OnceLock<u64>,
    /// The least and the greatest of its numbers, amounts as they are written (`preview_eval_leading.rs`).
    pub span: OnceLock<(f64, f64)>,
    /// How many different keys they have, at most ([`super::general`]'s `different_keys`).
    pub keys: OnceLock<usize>,
    /// The kinds of its values, blanks aside.
    pub kinds: OnceLock<Kinds>,
    /// Whether NaN is one of them.
    pub nan: OnceLock<bool>,
    /// First row of each code (`u32::MAX`: none), for columns of at most
    /// [`ColData::MAX_FIRST_ROWS`] codes.
    pub firsts: OnceLock<Option<Arc<Vec<u32>>>>,
    /// First row of every code (`u32::MAX`: none), read to the end ([`ColData::rows_of_codes`]).
    pub rows_of: OnceLock<Option<Arc<Vec<u32>>>>,
    /// What questions found of the whole column.
    pub facts: Arc<super::facts::Facts>,
    /// The columns of its table it tells.
    pub tells: Arc<super::facts::Tells>,
}

impl DerivedSet {
    /// How many questions added its numbers up by code, `question` with them.
    pub fn asked_by(&self, question: u64) -> u32 {
        let mut asked = self.real_asked.lock().unwrap_or_else(PoisonError::into_inner);
        asked.with(question)
    }
}

impl std::fmt::Debug for Derived {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Derived").finish_non_exhaustive()
    }
}

impl Clone for Derived {
    fn clone(&self) -> Self {
        Derived::default()
    }
}

impl PartialEq for Derived {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl ColData {
    /// Its data ids, where the values rise with them ([`ColData::rises`]).
    pub fn rising_ids(&self) -> Option<&bicraft_scan::Packed> {
        // (the ids of a loaded column follow its codes)
        self.codes.col_packed().filter(|p| !p.is_far() && self.rises())
    }

    /// The most that its numbers are, either side of zero: infinite where one is no finite number, told once for a column. `None`:
    /// a column of something else, or of several kinds.
    pub fn extent(&self) -> Option<f64> {
        *self.derived.get().extent.once(|| {
            fn most<N: values::Stated + Copy + Default>(
                values: &Values,
                size: impl Fn(N) -> f64 + Sync,
            ) -> Option<f64> {
                const PART: usize = 1 << 14;
                let part = |p: usize| {
                    let from = p.saturating_mul(PART).max(1);
                    let to = p.saturating_add(1).saturating_mul(PART).min(values.len());
                    let mut own = vec![N::default(); to.saturating_sub(from)];
                    let size = |x: &N| match size(*x) {
                        x if x.is_finite() => x,
                        _ => f64::INFINITY,
                    };
                    values
                        .numbers(from, &mut own)
                        .then(|| own.iter().map(size).fold(0f64, f64::max))
                };
                let parts = bicraft_scan::pool::map(values.len().div_ceil(PART), part)?;
                parts.into_iter().try_fold(0f64, |a, b| Some(a.max(b?)))
            }
            let kinds = self.held_kinds();
            // (the first code alone is that of the blank)
            if kinds.none() || self.values.blank_codes().iter().any(|b| *b > 0) {
                return None;
            }
            match kinds.all(Kinds::REAL) {
                true => most::<f64>(&self.values, f64::abs),
                false if kinds.all(Kinds::INT) => most::<i64>(&self.values, |x| x.unsigned_abs() as f64),
                false if kinds.all(Kinds::CURRENCY) => {
                    most::<i64>(&self.values, |x| x.unsigned_abs() as f64 / 10_000.0)
                }
                false => None,
            }
        })
    }

    /// Whether the values of a loaded column are numbers that rise with their codes, as those of a column that counts the rows do:
    /// told once for a column.
    pub fn rises(&self) -> bool {
        if !matches!(self.values.held(), values::Held::Numbers(_)) {
            return false;
        }
        *self.derived.get().rising.once(|| {
            fn all<N: values::Stated + Copy + Default + PartialOrd>(values: &Values, blank: usize) -> bool {
                const PART: usize = 1 << 14;
                // (those of a part, and the first of the next)
                let part = |p: usize| {
                    let from = p.saturating_mul(PART).max(blank);
                    let to = p.saturating_add(1).saturating_mul(PART).saturating_add(1);
                    let mut own = vec![N::default(); to.min(values.len()).saturating_sub(from)];
                    values.numbers(from, &mut own) && own.is_sorted_by(|a, b| a < b)
                };
                let parts = bicraft_scan::pool::map(values.len().div_ceil(PART), part);
                parts.is_some_and(|p| p.into_iter().all(|x| x))
            }
            let kinds = self.held_kinds();
            // (the first code alone is that of the blank)
            let blanks = self.values.blank_codes();
            if kinds.none() || blanks.iter().any(|b| *b > 0) {
                return false;
            }
            match kinds.all(Kinds::REAL) {
                true => all::<f64>(&self.values, 1),
                false if kinds.all(Kinds::INT) || kinds.all(Kinds::CURRENCY) => all::<i64>(&self.values, 1),
                false => false,
            }
        })
    }

    /// (some value is Currency, every value is Currency or blank, every value is a whole number
    /// or blank), computed once per column.
    pub fn kinds(&self) -> (bool, bool, bool) {
        let k = self.held_kinds();
        (k.any(Kinds::CURRENCY), k.all(Kinds::CURRENCY), k.all(Kinds::INT))
    }

    /// The value of a row told by its data id, of a column of Currency or of whole numbers on a line over their ids
    /// ([`Codes::affine`]).
    pub fn by_id(&self) -> Option<impl Fn(usize) -> CellValue + '_> {
        let (packed, a, b) = self.codes.affine()?;
        let (_, currency, whole) = self.kinds();
        if !currency && !whole {
            return None;
        }
        Some(move |row| match packed.get_id(row) {
            id if id < bicraft_vertipaq::FIRST_DATA_ID => CellValue::Null,
            // (every id the column holds was checked to give a number that fits)
            id => match a.saturating_add(b.saturating_mul(i64::from(id))) {
                x if currency => CellValue::Decimal(x),
                x => CellValue::Int(x),
            },
        })
    }

    /// Whether every value is a number (whole, Currency or real) or blank.
    pub fn only_numbers(&self) -> bool {
        self.held_kinds().numbers()
    }

    /// Whether every value is a decimal or a whole number, or blank.
    pub fn only_doubles(&self) -> bool {
        let k = self.held_kinds();
        k.numbers() && !k.any(Kinds::CURRENCY)
    }

    /// Whether every value is a decimal number or blank.
    pub fn only_reals(&self) -> bool {
        self.held_kinds().all(Kinds::REAL)
    }

    /// The codes of a blank, in order (no value is read).
    pub fn blank_codes(&self) -> Vec<usize> {
        match self.nonblank().saturating_add(1) == self.values.len() {
            true => vec![0],
            false => self.values.blank_codes(),
        }
    }

    fn held_kinds(&self) -> Kinds {
        *self.derived.get().kinds.once(|| self.values.kinds())
    }

    /// Whether NaN is one of its numbers, looked for once per column.
    pub fn holds_nan(&self) -> bool {
        const BLOCK: usize = 1 << 10;
        const BLOCKS: usize = 1 << 6;
        *self.derived.get().nan.once(|| {
            if !self.held_kinds().any(Kinds::REAL) {
                return false;
            }
            self.values.ready();
            let n = self.values.len();
            let block = |from: usize| {
                let mut read = [0f64; BLOCK];
                let read = read
                    .get_mut(..n.saturating_sub(from).min(BLOCK))
                    .unwrap_or(&mut []);
                match self.values.numbers(from, read) {
                    true => read.iter().any(|x| x.is_nan()),
                    false => (from..from.saturating_add(read.len()))
                        .any(|i| matches!(*self.values.cell(i), CellValue::Real(x) if x.is_nan())),
                }
            };
            let part = |t: usize| {
                let from = t.saturating_mul(BLOCKS * BLOCK);
                let to = from.saturating_add(BLOCKS * BLOCK).min(n);
                (from..to).step_by(BLOCK).any(block)
            };
            let tasks = n.div_ceil(BLOCKS * BLOCK);
            match bicraft_scan::pool::map(tasks, part) {
                Some(parts) => parts.contains(&true),
                None => (0..tasks).any(part),
            }
        })
    }

    /// The values that are not blank, counted once per column.
    pub fn nonblank(&self) -> usize {
        *self.derived.get().nonblank.once(|| self.values.present())
    }

    /// Codes up to which [`ColData::first_rows`] answers.
    pub const MAX_FIRST_ROWS: usize = 1 << 16;

    /// First row of each code (`u32::MAX`: the code has no row), read block by block from the
    /// top until every code is seen: a few blocks for a column of few values. `None` above
    /// [`ColData::MAX_FIRST_ROWS`] codes or past 2^32 rows.
    pub fn first_rows(&self) -> Option<Arc<Vec<u32>>> {
        self.derived
            .get()
            .firsts
            .once(|| {
                let card = self.values.len();
                let rows = self.codes.len();
                if card > Self::MAX_FIRST_ROWS || u32::try_from(rows).is_err() {
                    return None;
                }
                let mut first = vec![u32::MAX; card];
                // the codes some row holds: every code of a non-blank value, and code 0 when a
                // row is blank (unknown for an unpacked column: every code, read to the end)
                let mut left = match self.codes.known_blank() {
                    Some(blank) => self.values.present() + usize::from(blank),
                    None => card,
                };
                let col = self.codes.col();
                let mut buf = Vec::new();
                let mut at = 0usize;
                while at < rows && left > 0 {
                    let len = (rows - at).min(2048);
                    for (i, c) in col.block(at, len, &mut buf).iter().enumerate() {
                        if let Some(f) = first.get_mut(*c as usize)
                            && *f == u32::MAX
                        {
                            *f = u32::try_from(at + i).unwrap_or(u32::MAX);
                            left = left.saturating_sub(1);
                        }
                    }
                    at += len;
                }
                Some(Arc::new(first))
            })
            .clone()
    }

    /// First row of every code (`u32::MAX`: the code has no row), whatever the number of codes:
    /// one pass over the rows (stopping once every code that some row holds is met). What
    /// `RELATED` reads to go from a key code to the row of the one side. `None` past 2^32 rows.
    pub fn rows_of_codes(&self) -> Option<Arc<Vec<u32>>> {
        if self.values.len() <= Self::MAX_FIRST_ROWS {
            return self.first_rows();
        }
        self.derived
            .get()
            .rows_of
            .once(|| {
                let rows = self.codes.len();
                u32::try_from(rows).ok()?;
                let card = self.values.len();
                let mut first = vec![u32::MAX; card];
                let mut left = match self.codes.known_blank() {
                    Some(blank) => self.values.present() + usize::from(blank),
                    None => card,
                };
                let col = self.codes.col();
                let mut buf = Vec::new();
                let mut at = 0usize;
                while at < rows && left > 0 {
                    let len = (rows - at).min(2048);
                    for (i, c) in col.block(at, len, &mut buf).iter().enumerate() {
                        if let Some(f) = first.get_mut(*c as usize)
                            && *f == u32::MAX
                        {
                            *f = u32::try_from(at + i).unwrap_or(u32::MAX);
                            left = left.saturating_sub(1);
                        }
                    }
                    at += len;
                }
                Some(Arc::new(first))
            })
            .clone()
    }

    pub fn rows(&self) -> usize {
        self.codes.len()
    }

    /// The values row by row when the column's dictionary holds them so: a compressed column
    /// without a blank row and of as many values as rows (each on one row, and the codes numbered
    /// as the rows meet them). `None`: some row is blank or repeats a value, or it is not known.
    pub fn all_distinct(&self) -> Option<&[CellValue]> {
        if self.one_each() {
            self.values.get(1..)
        } else {
            None
        }
    }

    /// Whether [`ColData::all_distinct`] gives the values (none is read).
    pub fn one_each(&self) -> bool {
        self.codes.known_blank() == Some(false) && self.values.len().checked_sub(1) == Some(self.rows())
    }

    /// The first row whose value a row before it has, or that is blank (`true`), its codes alone being read.
    pub fn first_repeated(&self) -> Option<(usize, bool)> {
        if self.one_each() {
            return None;
        }
        let (col, rows) = (self.codes.col(), self.rows());
        let mut met = vec![0u64; self.values.len().div_ceil(64)];
        let (mut at, mut buf) = (0usize, Vec::new());
        while at < rows {
            let codes = col.block(at, (rows - at).min(2048), &mut buf);
            let row = codes.iter().position(|code| {
                let bit = 1u64 << (*code % 64);
                let new = met.get_mut(*code as usize / 64).is_some_and(|word| {
                    let new = *word & bit == 0;
                    *word |= bit;
                    new
                });
                *code == 0 || !new
            });
            if let Some(row) = row {
                return Some((at.saturating_add(row), codes.get(row) == Some(&0)));
            }
            at = at.saturating_add(2048);
        }
        None
    }

    /// Builds a column from per-row values, deduplicating them (texts case-insensitively).
    #[cfg(test)]
    pub fn from_values(values: Vec<CellValue>) -> Result<Self, Miss> {
        Self::build(values, Key::of)
    }

    /// Builds a column from values as the engine stores them (texts already deduplicated per the
    /// model's collation, see `crate::datasrc::stored_values`): distinct texts stay distinct.
    pub fn from_stored(values: Vec<CellValue>) -> Result<Self, Miss> {
        Self::build(values, stored_key)
    }

    /// The column of the rows of the codes `codes` of `values`, the blank's first.
    pub fn of_codes(codes: Vec<u32>, values: Values) -> Self {
        ColData {
            codes: Codes::Plain(codes),
            values,
            derived: Derived::default(),
        }
    }

    /// [`ColData::from_stored`] of rows that hold `values`, which are in the order the rows meet them: that of a row of the
    /// code `k` is at `place[k]`.
    pub fn from_met(values: Vec<CellValue>, codes: Arc<Vec<u32>>, place: &[u32]) -> Result<Self, Miss> {
        let each = Self::from_stored(values)?;
        let to = each.codes.plain();
        let of = |at: &u32| to.get(*at as usize).copied().unwrap_or(0);
        let to: Vec<u32> = place.iter().map(of).collect();
        // (rows numbered so already are not numbered again)
        let same = (0u32..)
            .zip(&to)
            .zip(place)
            .all(|((k, to), at)| k == *to || *at == u32::MAX);
        let mut codes = Arc::unwrap_or_clone(codes);
        if !same {
            // (where they are: a second list of as many rows costs more than the numbers)
            const PART: usize = 1 << 16;
            let all = bicraft_scan::pool::each(codes.chunks_mut(PART).collect(), |_, codes| {
                for k in codes {
                    *k = to.get(*k as usize).copied().unwrap_or(0);
                }
            });
            if !all {
                return Err(Miss::Error("internal: a column could not be numbered".into()));
            }
        }
        Ok(Self::of_codes(codes, each.values))
    }

    /// [`ColData::from_stored`] of the rows of `c` with each value replaced through `stored`
    /// (given the distinct values in first-occurrence order, it returns as many): the same
    /// column, built from the distinct values and the codes instead of one value per row
    /// (G141). `stored` must give each value what a per-row mapping gives the rows holding it
    /// (it may depend on which values came first, as text canonicalization does).
    pub fn from_coded(
        c: &bicraft_vertipaq::CodedColumn,
        stored: impl FnOnce(Vec<CellValue>) -> Vec<CellValue>,
    ) -> Result<Self, Miss> {
        let mapped = stored(c.distinct().to_vec());
        if mapped.len() != c.distinct().len() {
            return Err(Miss::Error(
                "a mapping of distinct values changed their count".into(),
            ));
        }
        let mut values = vec![CellValue::Null];
        // each distinct value's code in `values`, keyed as `from_stored` keys the rows
        let mut index: HashMap<Key, u32> = HashMap::new();
        let mut remap: Vec<u32> = Vec::with_capacity(mapped.len());
        for v in mapped {
            let Some(key) = stored_key(&v) else {
                remap.push(0);
                continue;
            };
            let next =
                u32::try_from(values.len()).map_err(|_| Miss::Error("too many distinct values".into()))?;
            let code = *index.entry(key).or_insert(next);
            if code == next {
                values.push(v);
            }
            remap.push(code);
        }
        let same = remap
            .iter()
            .enumerate()
            .all(|(i, code)| usize::try_from(*code).is_ok_and(|c| c == i));
        let codes = if same {
            c.codes().to_vec()
        } else {
            c.codes()
                .map_range(0, c.len(), |code| remap.get(code as usize).copied().unwrap_or(0))
        };
        Ok(ColData {
            codes: Codes::Plain(codes),
            values: values.into(),
            derived: Derived::default(),
        })
    }

    /// [`ColData::from_stored`] of a column that stays in the session, held as a load holds it.
    pub fn from_kept(values: Vec<CellValue>) -> Result<Self, Miss> {
        Self::from_stored(values).map(Self::into_loaded)
    }

    /// The same column, held as a load holds one of as many rows and values: its codes compressed, its values
    /// typed.
    pub fn into_loaded(self) -> Self {
        let values = self.values.len();
        let packed = match &self.codes {
            Codes::Plain(codes) => Codes::packed_by(codes.len(), values, |from, out| {
                if let Some(held) = codes.get(from..from.saturating_add(out.len())) {
                    out.copy_from_slice(held);
                }
            }),
            Codes::Packed { .. } => None,
        };
        ColData {
            codes: packed.unwrap_or(self.codes),
            values: self.values.into_loaded(),
            derived: self.derived,
        }
    }

    /// [`ColData::from_stored`] of the rows of `c`. Its distinct values are kept as they are when no
    /// two of them can be one value here ([`apart`]): no text is hashed, and those of a pool are shared, not
    /// copied.
    pub fn of_coded(c: &bicraft_vertipaq::CodedColumn) -> Result<Self, Miss> {
        let values = match (c.pool(), c.numbers()) {
            (Some(pool), _) => Values::pooled(pool),
            _ if !apart(c) => return Self::from_coded(c, |d| d).map(Self::into_loaded),
            (_, Some(numbers)) => Values::numbered(numbers.clone()),
            _ => Values::of_cells(c.distinct().to_vec()),
        };
        Ok(ColData {
            codes: Codes::packed_of(c.codes(), c.distinct_len()).unwrap_or_else(|| plain(c.codes())),
            values,
            derived: Derived::default(),
        })
    }

    /// [`ColData::of_coded`] of a column that is not kept: its values are moved.
    pub(in crate::preview) fn of_loaded(c: bicraft_vertipaq::CodedColumn) -> Result<Self, Miss> {
        Self::moved(c, |codes, values| {
            Codes::packed_of(&codes, values).unwrap_or_else(|| flat(codes))
        })
        // (one whose values had to be told apart one by one)
        .map(Self::into_loaded)
    }

    /// The column that `chunks` are of, loaded as [`ColData::of_loaded`] loads it, its texts stored as `storage` says.
    fn of_chunks(
        mut chunks: bicraft_vertipaq::ByChunks<'_>,
        storage: &bicraft_vertipaq::system::TextStorage,
    ) -> Result<Self, Miss> {
        // (each value once, in the order of the codes: what storing them makes one says the code each then has)
        let values = chunks.values().canonicalize(storage);
        let values = Self::of_loaded(values.map_err(|e| Miss::Error(e.to_string()))?)?;
        chunks.renumber(values.codes.plain());
        let read = |from: usize, out: &mut [u32]| chunks.fill(from, out);
        let codes = match Codes::packed_by(chunks.len(), values.values.len(), read) {
            Some(codes) => codes,
            None => {
                let mut all = vec![0u32; chunks.len()];
                chunks.fill(0, &mut all);
                Codes::Plain(all)
            }
        };
        Ok(ColData {
            codes,
            values: values.values,
            derived: Derived::default(),
        })
    }

    /// [`ColData::of_loaded`] of a column made by an evaluation, which reads its codes at once: they are not
    /// compressed.
    pub fn of_made(c: bicraft_vertipaq::CodedColumn) -> Result<Self, Miss> {
        Self::moved(c, |codes, _| flat(codes))
    }

    /// The column it was loaded from ([`ColData::of_loaded`]), as far as it tells its values apart.
    pub(in crate::preview) fn to_coded(
        &self,
    ) -> Result<bicraft_vertipaq::CodedColumn, bicraft_vertipaq::Error> {
        let values = match self.values.held() {
            Held::Texts(texts) => Parts::Texts(Arc::new(texts.clone())),
            Held::Numbers(numbers) => Parts::Numbers(numbers.clone()),
            Held::Cells => Parts::Cells(self.values.to_vec()),
        };
        bicraft_vertipaq::CodedColumn::of_parts(values, self.codes.copied())
    }

    fn moved(
        c: bicraft_vertipaq::CodedColumn,
        held: impl FnOnce(bicraft_vertipaq::Codes, usize) -> Codes,
    ) -> Result<Self, Miss> {
        if c.pool().is_none() && !apart(&c) {
            return Self::from_coded(&c, |d| d);
        }
        let count = c.distinct_len();
        let (values, codes) = c.into_parts();
        Ok(ColData {
            codes: held(codes, count),
            values: match values {
                Parts::Cells(cells) => Values::of_cells(cells),
                Parts::Texts(texts) => Values::pooled(&texts),
                Parts::Numbers(numbers) => Values::numbered(numbers),
            },
            derived: Derived::default(),
        })
    }

    fn build(rows: Vec<CellValue>, key_of: impl Fn(&CellValue) -> Option<Key>) -> Result<Self, Miss> {
        let mut codes: Vec<u32> = Vec::with_capacity(rows.len());
        let mut values = vec![CellValue::Null];
        let mut index: HashMap<Key, u32> = HashMap::new();
        for v in rows.into_iter().looking() {
            let Some(key) = key_of(&v) else {
                codes.push(0);
                continue;
            };
            let next =
                u32::try_from(values.len()).map_err(|_| Miss::Error("too many distinct values".into()))?;
            let code = *index.entry(key).or_insert(next);
            if code == next {
                values.push(v);
            }
            codes.push(code);
        }
        Ok(ColData {
            codes: Codes::Plain(codes),
            values: values.into(),
            derived: Derived::default(),
        })
    }
}

/// The codes of a column that is moved, one a row: not copied when they are kept so.
fn flat(codes: bicraft_vertipaq::Codes) -> Codes {
    codes.into_flat().map_or_else(|codes| plain(&codes), Codes::Plain)
}

/// The codes of a loaded column, four bytes a row, on every thread when they are many.
fn plain(codes: &bicraft_vertipaq::Codes) -> Codes {
    Codes::Plain(bicraft_scan::pool::filled(codes.len(), |from, out| {
        codes.copy_to(from, out);
    }))
}

/// Whether [`ColData::of_loaded`] surely keeps every distinct value of `column` as one of its own.
fn kept_apart(column: &bicraft_vertipaq::CodedColumn) -> bool {
    column.pool().is_some() || apart(column)
}

/// Whether the distinct values of a coded column (each once by kind and bits, the blank first) surely
/// have distinct [`stored_key`]s: they are of one kind, whose keys differ when its values do.
fn apart(column: &bicraft_vertipaq::CodedColumn) -> bool {
    match column.numbers() {
        Some(numbers) => !numbers.may_be_alike(),
        None => apart_among(column.values()),
    }
}

/// [`apart`] of the distinct values `all`, the blank first.
fn apart_among<'v>(all: impl Iterator<Item = bicraft_vertipaq::CellRef<'v>>) -> bool {
    use bicraft_vertipaq::CellRef;
    let mut values = all.skip(1).peekable();
    let first = values.peek().copied();
    let mut zeros = 0usize;
    values.all(|v| match (first, v) {
        (Some(CellRef::Text(_)), CellRef::Text(_))
        | (Some(CellRef::Int(_)), CellRef::Int(_))
        | (Some(CellRef::Bool(_)), CellRef::Bool(_)) => true,
        // −0 and +0 are one value
        (Some(CellRef::Real(_)), CellRef::Real(x)) | (Some(CellRef::DateTime(_)), CellRef::DateTime(x)) => {
            zeros += usize::from(x == 0.0);
            zeros < 2
        }
        // past about 3.5 billion, amounts come closer than their doubles may tell
        (Some(CellRef::Decimal(_)), CellRef::Decimal(n)) => n.unsigned_abs() < 1 << 45,
        _ => false,
    })
}

/// The key of a value as the engine stores it ([`ColData::from_stored`]): distinct texts stay
/// distinct.
fn stored_key(v: &CellValue) -> Option<Key> {
    match v {
        CellValue::Text(s) => Some(Key::Text(s.clone())),
        other => Key::of(other),
    }
}

/// A hashable form of a non-blank value. Numbers of every kind compare by value (an `Int64` key
/// matches a `Double` key holding the same number, a whole number or an amount no double tells apart only itself);
/// text compares case-insensitively ([`Key::of`]), as the model's culture stores it
/// ([`Key::related`]) or as DAX's `=` does.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum Key {
    Num(u64),
    /// A whole number no double holds (some past ±2^53): identifiers of 17 to 19 digits, two of
    /// which can have the same nearest double.
    Whole(i64),
    /// The units of an amount past a Currency that no double holds.
    Amount(Box<i128>),
    /// An amount, in ten-thousandths, that shares its nearest double with the amount that double gives back: some past 225
    /// billion.
    Units(i64),
    Text(String),
    Bool(bool),
    /// A relationship key: the stored-text identity of the model's culture.
    Related(bicraft_vertipaq::system::EquivalenceKey),
    /// A text as DAX's `=` compares it (`collation::equality_key`).
    Equal(Vec<u8>),
}

impl Key {
    pub fn of(v: &CellValue) -> Option<Key> {
        let num = |x: f64| {
            // +0.0 and -0.0 are the same key
            let x = if x == 0.0 { 0.0 } else { x };
            Some(Key::Num(x.to_bits()))
        };
        match v {
            CellValue::Null => None,
            CellValue::Int(n) if (*n as f64) as i128 != i128::from(*n) => Some(Key::Whole(*n)),
            CellValue::Int(n) => num(*n as f64),
            CellValue::Real(x) | CellValue::DateTime(x) => num(*x),
            CellValue::Decimal(n) => match super::currency::place(*n) {
                (x, 0) => num(x),
                _ => Some(Key::Units(*n)),
            },
            CellValue::Text(s) => Some(Key::Text(s.to_lowercase())),
            CellValue::Bool(b) => Some(Key::Bool(*b)),
        }
    }

    /// The key of a stored value at either end of a relationship: Analysis Services matches
    /// text keys as it identifies the values of a column (`keys`, see
    /// `crate::datasrc::relationship_keys`; en-US: `a` = `A` but `à` ≠ `À`), not by the
    /// case-insensitive comparison of [`Key::of`].
    pub fn related(v: &CellValue, keys: &bicraft_vertipaq::system::TextStorage) -> Option<Key> {
        match v {
            CellValue::Text(s) => Some(Key::Related(keys.equivalence_key(s))),
            other => Key::of(other),
        }
    }
}

/// Where a column's files are in the decompressed backup.
#[derive(Debug, Clone)]
struct ColumnLoc {
    /// Tells it from every other column read by this process ([`Codes::origin`]).
    id: u64,
    /// `(.idf, .idfmeta)` per partition, in partition order.
    parts: Vec<(Range<usize>, Range<usize>)>,
    dictionary: Option<Range<usize>>,
    /// What its first bytes say, once they were read: they are in a block of 2 MiB, and asked for by each question.
    head: Arc<Mutex<Option<bicraft_vertipaq::DictionaryHead>>>,
    encoding: ColumnEncoding,
}

/// A decompressed VertiPaq backup and the location of every user column in it.
#[derive(Debug, Clone)]
pub(crate) struct VertipaqStore {
    abf: Arc<std::sync::RwLock<Backing>>,
    /// Keyed by lower-cased (table, column).
    columns: HashMap<(String, String), ColumnLoc>,
    /// Lower-cased table name → row count (sum of the partitions' segment maps).
    tables: HashMap<String, u64>,
    /// Values of its columns that were needed and could not be read ([`Values::failure`]).
    unread: Arc<AtomicU64>,
    /// The database's compatibility level, when the backup was read by ranges.
    pub compatibility_level: Option<u32>,
    /// The stored names, and which are in use ([`VertipaqStore::following`]).
    names: names::Names,
    /// What columns not read whole gave ([`VertipaqStore::few_rows`]).
    given: fewrows::Given,
    /// Where its relationship indexes are.
    joins: joins::Shared,
}

/// Where a store's backup lives: decompressed in memory, compressed in memory and decompressed
/// where a column is read (`docs/dev/memory-and-files.md`, "Opening a PBIX"), or decompressed in a
/// temporary file read by positional reads (under a memory budget, `docs/dev/memory-and-files.md`, "The backup under
/// a limit").
#[derive(Debug, Clone)]
enum Backing {
    /// (shared with what reads it: a loop over a column's file starts outside the lock)
    Memory(Arc<Vec<u8>>),
    /// The part itself is in memory, or in the package file ([`part::FilePart`]).
    Compressed(
        Arc<bicraft_xpress9::RangedDataModel<'static>>,
        Option<part::FilePart>,
    ),
    File(Arc<SpillFile>),
}

/// The blocks of some columns decompressed together, held until this is dropped.
pub(crate) struct Ahead(
    Arc<bicraft_xpress9::RangedDataModel<'static>>,
    bicraft_xpress9::Awaited,
);

impl Ahead {
    fn of(ranged: &Arc<bicraft_xpress9::RangedDataModel<'static>>, files: &[Range<usize>]) -> Ahead {
        Ahead(Arc::clone(ranged), ranged.decode_ahead(files))
    }
}

impl Drop for Ahead {
    fn drop(&mut self) {
        self.0.read_ahead(std::mem::take(&mut self.1));
    }
}

/// A backup written to a temporary file. The file is deleted when the last store holding it is
/// dropped (and, on Windows, by the system when the handle closes, even after a crash; on Unix it
/// is unlinked as soon as it is created, the open handle keeping its data), also when writing it
/// fails half-way.
#[derive(Debug)]
pub(crate) struct SpillFile {
    file: Option<std::fs::File>,
    path: std::path::PathBuf,
    len: usize,
}

impl Drop for SpillFile {
    fn drop(&mut self) {
        drop(self.file.take());
        // already gone on Unix (unlinked) and Windows (deleted on close): best effort elsewhere
        let _ = std::fs::remove_file(&self.path);
        SPILLS_ALIVE.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
        crate::obs::spill_bytes_changed(self.len, 0);
    }
}

/// Temporary files of this process alive now (tests: every one goes, error paths included).
pub(crate) static SPILLS_ALIVE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

impl SpillFile {
    /// A new, empty temporary file in `dir` (`bicraft-backup-<pid>-<n>.abf`), removed by the
    /// system on close where it can be ([`bicraft_env::aside::unnamed`]).
    pub fn create(dir: &Path) -> std::io::Result<SpillFile> {
        let (file, path) = bicraft_env::aside::unnamed(dir, "bicraft-backup", ".abf")?;
        SPILLS_ALIVE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        Ok(SpillFile {
            file: Some(file),
            path,
            len: 0,
        })
    }

    /// Writes `bytes` at `at` (the file grows to cover them).
    pub fn write_at(&mut self, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::{Seek, SeekFrom, Write};
        let end = at
            .checked_add(u64::try_from(bytes.len()).unwrap_or(u64::MAX))
            .and_then(|e| usize::try_from(e).ok())
            .ok_or_else(|| std::io::Error::other("the temporary file is too large"))?;
        let f = self
            .file
            .as_mut()
            .ok_or_else(|| std::io::Error::other("the temporary file is closed"))?;
        f.seek(SeekFrom::Start(at))?;
        f.write_all(bytes)?;
        let len = self.len.max(end);
        crate::obs::spill_bytes_changed(self.len, len);
        self.len = len;
        Ok(())
    }

    /// Writes `bytes` at `at` through the shared handle (positional writes: several threads may
    /// write at once); the caller sets the length once done ([`SpillFile::set_len`]).
    pub fn write_shared(&self, at: u64, bytes: &[u8]) -> std::io::Result<()> {
        let f = self
            .file
            .as_ref()
            .ok_or_else(|| std::io::Error::other("the temporary file is closed"))?;
        bicraft_env::aside::write_all_at(f, at, bytes)
    }

    /// The bytes written by [`SpillFile::write_shared`].
    pub fn set_len(&mut self, len: usize) {
        crate::obs::spill_bytes_changed(self.len, len);
        self.len = len;
    }

    /// Reads `buf.len()` bytes at `at`, within what was written.
    pub fn read_at(&self, at: u64, buf: &mut [u8]) -> std::io::Result<()> {
        let end = at.checked_add(u64::try_from(buf.len()).unwrap_or(u64::MAX));
        if end.is_none_or(|e| e > self.len as u64) {
            return Err(std::io::Error::other("read past the end of the temporary file"));
        }
        let f = self
            .file
            .as_ref()
            .ok_or_else(|| std::io::Error::other("the temporary file is closed"))?;
        bicraft_opc::read_exact_at(f, at, buf)
    }
}

impl VertipaqStore {
    /// Moves the decompressed backup to a temporary file in `dir` and frees it from memory;
    /// columns are then read from the file. Every clone of the store shares the move. A file
    /// that cannot be written leaves the backup in memory (the error is returned; the store stays
    /// usable). Reads go on while the file is written; only the switch takes the lock.
    pub fn spill(&self, dir: &Path) -> Result<(), String> {
        let file = {
            let guard = self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner);
            let whole;
            let bytes = match &*guard {
                Backing::Memory(bytes) => bytes,
                Backing::Compressed(r, file) => {
                    whole = r.whole().map_err(|e| e.to_string())?;
                    file.as_ref().map_or(Ok(()), part::FilePart::settled)?;
                    &whole
                }
                Backing::File(_) => return Ok(()),
            };
            let written = (|| -> std::io::Result<SpillFile> {
                let mut f = SpillFile::create(dir)?;
                f.write_at(0, bytes)?;
                Ok(f)
            })();
            match written {
                Ok(f) => f,
                Err(e) => return Err(format!("cannot write the backup to {}: {e}", dir.display())),
            }
        };
        let mut guard = self
            .abf
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !matches!(&*guard, Backing::File(_)) {
            *guard = Backing::File(Arc::new(file));
        }
        Ok(())
    }

    /// Decompresses the `DataModel` part (or `cache.abf`) that `open` reads straight to a new
    /// temporary file in `dir` (`docs/dev/memory-and-files.md`, "The backup under a limit": neither the part
    /// nor the backup is
    /// held whole in memory) and indexes its columns from the file. Returns the store and the
    /// backup's `metadata.sqlitedb` (the model). On any error the file is removed.
    pub fn open_streamed<'a>(
        open: &mut dyn FnMut() -> Result<Box<dyn std::io::Read + Send + 'a>, String>,
        dir: &Path,
        max_bytes: usize,
    ) -> Result<(Self, Vec<u8>), String> {
        Self::open_streamed_in(open, dir, max_bytes, bicraft_mem::global())
    }

    /// [`VertipaqStore::open_streamed`] with its decompression buffers reserved in `pool` (lot 5):
    /// under a memory limit, on fewer threads (and smaller pieces) when the buffers would not fit in
    /// half of what is left, refused when even one thread does not fit.
    pub fn open_streamed_in<'a>(
        open: &mut dyn FnMut() -> Result<Box<dyn std::io::Read + Send + 'a>, String>,
        dir: &Path,
        max_bytes: usize,
        pool: &'static bicraft_mem::Pool,
    ) -> Result<(Self, Vec<u8>), String> {
        let (plan, bytes) = stream_plan(pool);
        let mut buffers = pool.empty(bicraft_mem::Class::Io);
        buffers.grow(bytes, None, &mut |_| 0).map_err(|e| {
            format!(
                "decompressing the stored data needs about {} of buffers: {e}",
                bicraft_mem::size_text(bytes)
            )
        })?;
        let mut file = SpillFile::create(dir)
            .map_err(|e| format!("cannot create a temporary file in {}: {e}", dir.display()))?;
        let mut opener = || open().map_err(bicraft_xpress9::Error::Read);
        let shared = &file;
        let sink = |at: u64, bytes: &[u8]| {
            shared
                .write_shared(at, bytes)
                .map_err(|e| bicraft_xpress9::Error::Write(e.to_string()))
        };
        let limit = u64::try_from(max_bytes).unwrap_or(u64::MAX);
        let written = match plan {
            Some((threads, piece)) => {
                bicraft_xpress9::decompress_datamodel_into_with(&mut opener, limit, threads, piece, &sink)
            }
            None => bicraft_xpress9::decompress_datamodel_into_lean(&mut opener, limit, &sink),
        }
        .map_err(|e| e.to_string())?;
        file.set_len(usize::try_from(written).map_err(|_| "the backup is too large".to_string())?);
        drop(buffers);
        Self::from_spill(file)
    }

    /// Indexes the columns of a backup already in a temporary file; also returns its
    /// `metadata.sqlitedb`.
    pub fn from_spill(file: SpillFile) -> Result<(Self, Vec<u8>), String> {
        let len = file.len;
        Self::from_ranges(Backing::File(Arc::new(file)), len)
    }

    /// Indexes the columns of the compressed `DataModel` `part`, in memory or left in the package
    /// file, decompressing only what the index and then each column read take; also returns the backup's
    /// `metadata.sqlitedb`. An error: the part is to be decompressed whole, which gives the store or
    /// says what is wrong with it. `home`: see [`super::open_ranged`].
    pub fn open_ranged(
        part: &bicraft_opc::Part,
        max_bytes: usize,
        home: Option<&Home>,
    ) -> Result<(Self, Vec<u8>), String> {
        let file = part::FilePart::open(part, home);
        let mut ranged = match &file {
            Some(file) => bicraft_xpress9::RangedDataModel::new(file.clone()),
            None => {
                let bytes = part.bytes().map_err(|e| e.to_string())?.into_owned();
                bicraft_xpress9::RangedDataModel::new(bytes)
            }
        }
        .map_err(|e| e.to_string())?;
        // (a small part of the memory there is)
        let room = bicraft_mem::holdable_bytes().map_or(0, |b| b / BLOCKS_PART);
        ranged.keep_at_most(usize::try_from(room).unwrap_or(usize::MAX));
        bicraft_env::timings::mark("store: blocks listed");
        let len = ranged.len();
        if len > max_bytes {
            return Err(format!(
                "the {len}-byte backup is over the {max_bytes}-byte limit"
            ));
        }
        // the header is first; last the metadata, then the directory of the files
        let ends = ranged.decode_ahead(&[0..1, len.saturating_sub(BACKUP_END)..len]);
        bicraft_env::timings::mark("store: ends decoded");
        let ranged = Arc::new(ranged);
        let store = Self::from_ranges(Backing::Compressed(Arc::clone(&ranged), file.clone()), len);
        ranged.read_ahead(ends);
        // (once the model is read, for which each read of the check would have the disk to itself first)
        if let Some(file) = &file {
            file.listed(ranged.heads());
            file.check(ranged.said_right());
        }
        store
    }

    /// The package was saved: a `DataModel` left in its file is where `part`, of the same bytes,
    /// says.
    pub fn rebind(&self, part: &bicraft_opc::Part) {
        if let Backing::Compressed(_, Some(file)) =
            &*self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner)
        {
            file.rebind(part);
        }
    }

    /// Indexes the columns of the backup of `len` bytes in `backing`.
    fn from_ranges(backing: Backing, len: usize) -> Result<(Self, Vec<u8>), String> {
        let abf = std::sync::RwLock::new(backing);
        let (index_of, sqlitedb) = bicraft_pbix::backup_index_at(&mut |at, n| {
            let outside = || bicraft_pbix::Error::Verify("backup range");
            let start = usize::try_from(at).map_err(|_| outside())?;
            let n = usize::try_from(n).map_err(|_| outside())?;
            let end = start.checked_add(n).ok_or_else(outside)?;
            read_unsettled(&abf, &(start..end), |b| Ok(b.into_owned())).map_err(|_| outside())
        })
        .map_err(|e| e.to_string())?;
        bicraft_env::timings::mark("store: metadata read");
        let (columns, tables, names, joins) = {
            let db = bicraft_sqlite::Database::from_bytes(&sqlitedb).map_err(|e| e.to_string())?;
            index(
                &|path| {
                    let e = index_of.entry(path)?;
                    let end = e.offset.checked_add(e.size)?;
                    (end <= len).then_some(e.offset..end)
                },
                &db,
            )?
        };
        bicraft_env::timings::mark("store: columns indexed");
        Ok((
            Self {
                abf: Arc::new(abf),
                columns,
                tables,
                unread: Arc::default(),
                compatibility_level: index_of.compatibility_level,
                names,
                given: Arc::default(),
                joins: Arc::new(joins),
            },
            sqlitedb,
        ))
    }

    /// Whether the backup is in memory, there compressed, or in a temporary file, and the bytes it
    /// takes.
    pub fn backing(&self) -> (&'static str, usize) {
        match &*self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Backing::Memory(b) => ("memory", b.len()),
            Backing::Compressed(r, _) => ("compressed", r.compressed_len()),
            Backing::File(f) => ("file", f.len),
        }
    }

    /// Bytes of the decompressed backup, wherever it is.
    pub fn backup_len(&self) -> usize {
        match &*self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Backing::Memory(b) => b.len(),
            Backing::Compressed(r, _) => r.len(),
            Backing::File(f) => f.len,
        }
    }

    /// Changes the bytes of a column's dictionary in the backup (tests: a damaged one).
    #[cfg(test)]
    pub fn change_dictionary(&self, table: &str, column: &str, change: impl FnOnce(&mut [u8])) {
        let len = self.backup_len();
        let loc = &self.columns[&(table.to_lowercase(), column.to_lowercase())];
        let mut whole = self.read(&(0..len), |b| Ok(b.to_vec())).unwrap();
        *loc.head.lock().unwrap() = None;
        change(&mut whole[loc.dictionary.clone().unwrap()]);
        *self.abf.write().unwrap() = Backing::Memory(Arc::new(whole));
    }

    /// Runs `f` on the backup's bytes at `r`: in memory, or read from the temporary file. A part left in the
    /// package file may still be read to check it: what is made of them goes through
    /// [`VertipaqStore::settled`] before it leaves the store.
    fn read<R>(&self, r: &Range<usize>, f: impl FnOnce(&[u8]) -> Result<R, Miss>) -> Result<R, Miss> {
        read_unsettled(&self.abf, r, |b| f(&b))
    }

    /// `made` once the part it was read from was checked; an error when the part is not right, whatever
    /// `made` is.
    fn settled<R>(&self, made: Result<R, Miss>) -> Result<R, Miss> {
        self.part_settled().map_err(Miss::Error)?;
        made
    }

    /// What is known to be wrong with the part left in the package file, or with the file: to ask before an answer
    /// made of it is given ([`part::FilePart::answerable`]).
    pub fn part_settled(&self) -> Result<(), String> {
        let (file, said_right) = match &*self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Backing::Compressed(ranged, Some(file)) => (file.clone(), ranged.said_right()),
            _ => return Ok(()),
        };
        file.answerable(said_right)
    }

    /// The part left in the package file while nobody read it whole yet; `Some(None)`: none is left there, or it is
    /// right; `None`: it is damaged.
    pub fn part_unchecked(&self) -> Option<Option<part::FilePart>> {
        let Some(file) = self.file_part() else {
            return Some(None);
        };
        match file.found() {
            None => Some(Some(file)),
            Some(right) => right.then_some(None),
        }
    }

    /// A question starts: the part left in the package file is not read meanwhile to check it.
    pub fn asked(&self) {
        if let Some(file) = self.file_part() {
            file.asked();
        }
    }

    fn file_part(&self) -> Option<part::FilePart> {
        match &*self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Backing::Compressed(_, file) => file.clone(),
            Backing::Memory(_) | Backing::File(_) => None,
        }
    }

    /// [`VertipaqStore::read`]'s bytes where they were decompressed; `None`: not a compressed backup, or not
    /// read this way ([`VertipaqStore::read`] gives them, or says why it cannot).
    fn pieces(&self, r: &Range<usize>) -> Option<bicraft_xpress9::Pieces> {
        let ranged = match &*self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Backing::Compressed(r, _) => Arc::clone(r),
            Backing::Memory(_) | Backing::File(_) => return None,
        };
        ranged.pieces(r.clone()).ok()
    }

    /// Decompresses together what the files of a column take in a compressed backup (its
    /// dictionary aside when it is read apart, [`Values::stored`]).
    fn decode_ahead(&self, loc: &ColumnLoc) -> Option<Ahead> {
        Some(Ahead::of(&self.compressed()?, &self.files_read(loc)))
    }

    /// The compressed backup, when the store has one.
    fn compressed(&self) -> Option<Arc<bicraft_xpress9::RangedDataModel<'static>>> {
        match &*self.abf.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Backing::Compressed(r, _) => Some(Arc::clone(r)),
            Backing::Memory(_) | Backing::File(_) => None,
        }
    }

    /// Where the files read with the column at `loc` are.
    fn files_read(&self, loc: &ColumnLoc) -> Vec<Range<usize>> {
        let files = loc.parts.iter().flat_map(|(idf, meta)| [idf, meta]);
        files.chain(self.read_with(loc)).cloned().collect()
    }

    /// The columns `wanted` of a compressed backup, those of large files first, by lots whose blocks are to be
    /// decompressed together ([`VertipaqStore::lot_ahead`]): of [`LOT`] bytes, or one column of more.
    pub fn lots(&self, wanted: &[(String, String)]) -> Vec<Vec<(String, String)>> {
        let size = |k: &(String, String)| self.column_file_bytes(&k.0, &k.1).unwrap_or(0);
        let mut wanted: Vec<_> = wanted.iter().map(|k| (size(k), k)).collect();
        wanted.sort_by_key(|(size, _)| std::cmp::Reverse(*size));
        let mut lots: Vec<Vec<(String, String)>> = Vec::new();
        let mut room = 0usize;
        for (size, key) in wanted {
            match lots.last_mut().filter(|_| size <= room) {
                Some(lot) => lot.push(key.clone()),
                None => {
                    lots.push(vec![key.clone()]);
                    room = LOT;
                }
            }
            room = room.saturating_sub(size);
        }
        lots
    }

    /// Decompresses together the blocks of the columns of a lot; `None`: the backup is not compressed.
    pub fn lot_ahead(&self, lot: &[(String, String)]) -> Option<Ahead> {
        let ranged = self.compressed()?;
        let files: Vec<Range<usize>> = lot.iter().flat_map(|k| self.files_of(k)).collect();
        Some(Ahead::of(&ranged, &files))
    }

    /// The compressed backup, and where the files of the first of the columns `wanted` are in it, a [`LOT`] of them;
    /// `None`: it is not compressed, or has none of them.
    #[allow(clippy::type_complexity)]
    pub fn lot_files(
        &self,
        wanted: &[(String, String)],
    ) -> Option<(Arc<bicraft_xpress9::RangedDataModel<'static>>, Vec<Range<usize>>)> {
        let ranged = self.compressed()?;
        let (mut files, mut room) = (Vec::new(), LOT);
        for own in wanted.iter().map(|k| self.files_of(k)) {
            let size: usize = own.iter().map(Range::len).sum();
            if size <= room {
                room -= size;
                files.extend(own);
            }
        }
        (!files.is_empty()).then_some((ranged, files))
    }

    /// Where the files read with a column are; none: no such stored column.
    fn files_of(&self, (table, column): &(String, String)) -> Vec<Range<usize>> {
        let loc = self.columns.get(&(table.to_lowercase(), column.to_lowercase()));
        loc.map(|loc| self.files_read(loc)).unwrap_or_default()
    }

    /// Bytes the codes of a column may take besides its files, with the ids they are found by, about, where they may be
    /// found later: [`VertipaqStore::column_with`] counts them before they are.
    pub fn codes_bytes(&self, table: &str, column: &str) -> usize {
        let key = (table.to_lowercase(), column.to_lowercase());
        let line = self
            .columns
            .get(&key)
            .is_some_and(|c| c.encoding.kind == EncodingKind::Value);
        let rows = self.row_count(table).and_then(|n| usize::try_from(n).ok());
        if line {
            rows.map_or(usize::MAX, |n| n.saturating_mul(16))
        } else {
            0
        }
    }

    /// Whether the backup is compressed: its columns are worth reading several at once.
    pub fn is_compressed(&self) -> bool {
        self.compressed().is_some()
    }

    /// Lets go of the blocks of a compressed backup kept from one read to the next, tens of MiB: a query
    /// has read its columns.
    pub fn forget_blocks(&self) {
        if let Ok(b) = self.abf.try_read()
            && let Backing::Compressed(r, _) = &*b
        {
            r.forget();
        }
    }

    /// Bytes of the blocks kept though no column is read: those that others lead back to, in a file whose blocks read one another
    /// ([`bicraft_xpress9::RangedDataModel::forget`]).
    pub fn blocks_bytes(&self) -> usize {
        self.compressed().map_or(0, |r| r.held_bytes())
    }

    /// Lets go of them: they are decompressed again for the next column.
    pub fn let_blocks_go(&self) {
        if let Some(r) = self.compressed() {
            r.let_go();
        }
    }

    /// What reading a column takes, about: its files, and the texts of a large dictionary, decoded
    /// beside its file, which is compressed.
    pub fn column_reading_bytes(&self, table: &str, column: &str) -> Option<usize> {
        let files = self.column_file_bytes(table, column)?;
        Some(files.saturating_add(self.dictionary_texts(table, column)))
    }

    /// What reading a column's values alone takes, about ([`VertipaqStore::column_reading_bytes`]).
    pub fn dictionary_reading_bytes(&self, table: &str, column: &str) -> Option<usize> {
        let file = self.dictionary_file_bytes(table, column)?;
        Some(file.saturating_add(self.dictionary_texts(table, column)))
    }

    /// Bytes of the texts of a large dictionary, about; 0 for a small one, or one of numbers.
    fn dictionary_texts(&self, table: &str, column: &str) -> usize {
        let file = self.dictionary_file_bytes(table, column).unwrap_or(0);
        let key = (table.to_lowercase(), column.to_lowercase());
        let texts = self
            .columns
            .get(&key)
            .is_some_and(|c| c.encoding.logical_type == Some(LogicalType::String));
        if texts && file >= LARGE_DICTIONARY {
            file.saturating_mul(2)
        } else {
            0
        }
    }

    /// The dictionary read with the column at `loc`; `None`: it has none, or its values are read when
    /// a query needs them ([`Values::stored`]).
    fn read_with<'l>(&self, loc: &'l ColumnLoc) -> Option<&'l Range<usize>> {
        let r = loc.dictionary.as_ref()?;
        // (each value takes a byte at least)
        let apart = values::keeps(r.len())
            && self
                .dictionary_head(loc)
                .is_some_and(|(_, h)| usize::try_from(h.len).is_ok_and(values::keeps));
        (!apart).then_some(r)
    }

    /// What tells a column of the backup once it is read ([`Codes::origin`]), known before.
    pub fn column_origin(&self, table: &str, column: &str) -> Option<u64> {
        let loc = self.columns.get(&(table.to_lowercase(), column.to_lowercase()))?;
        Some(loc.id)
    }

    /// Bytes of a column's files in the backup, nothing read to know them. `None`: no such stored
    /// column.
    pub fn column_stored_bytes(&self, table: &str, column: &str) -> Option<usize> {
        let loc = self.columns.get(&(table.to_lowercase(), column.to_lowercase()))?;
        let files = loc.parts.iter().map(|(idf, _)| idf).chain(&loc.dictionary);
        Some(files.map(Range::len).sum())
    }

    /// Bytes of a column's files in the backup that are read with it (segments, and the dictionary
    /// unless its values are read when a query needs them): a lower bound of what it takes once
    /// read, known before reading it. `None`: no such stored column.
    pub fn column_file_bytes(&self, table: &str, column: &str) -> Option<usize> {
        let loc = self.columns.get(&(table.to_lowercase(), column.to_lowercase()))?;
        let parts: usize = loc.parts.iter().map(|(idf, _)| idf.len()).sum();
        Some(parts.saturating_add(self.read_with(loc).map_or(0, Range::len)))
    }
}

pub(crate) type SqlRow = std::collections::BTreeMap<String, Sql>;

/// The rows of a table of the metadata database (none when it has no such table).
pub(crate) fn sql_rows(db: &bicraft_sqlite::Database, name: &str) -> Result<Vec<SqlRow>, String> {
    if db.table(name).is_none() {
        return Ok(Vec::new());
    }
    db.query_all(name).map_err(|e| format!("{name}: {e}"))
}

pub(crate) fn int(row: &SqlRow, col: &str) -> Option<i64> {
    match row.get(col)? {
        Sql::Integer(n) => Some(*n),
        Sql::Real(x) if x.fract() == 0.0 && x.abs() < 9.0e15 => Some(*x as i64),
        _ => None,
    }
}

fn real(row: &SqlRow, col: &str) -> Option<f64> {
    match row.get(col)? {
        Sql::Integer(n) => Some(*n as f64),
        Sql::Real(x) => Some(*x),
        _ => None,
    }
}

fn text<'r>(row: &'r SqlRow, col: &str) -> Option<&'r str> {
    match row.get(col)? {
        Sql::Text(s) if !s.is_empty() => Some(s),
        _ => None,
    }
}

pub(crate) fn by_id(rows: &[SqlRow]) -> HashMap<i64, &SqlRow> {
    rows.iter().filter_map(|r| Some((int(r, "ID")?, r))).collect()
}

impl VertipaqStore {
    /// Decompresses a `DataModel` part (or a `cache.abf`, same framing) and indexes its columns.
    pub fn open(part: &[u8], max_bytes: usize) -> Result<Self, String> {
        let abf_bytes = bicraft_xpress9::decompress_datamodel(part, max_bytes).map_err(|e| e.to_string())?;
        Self::from_backup(abf_bytes, max_bytes)
    }

    /// Indexes the columns of an already decompressed backup (refused over `max_bytes`, as
    /// [`VertipaqStore::open`] refuses to decompress one).
    pub fn from_backup(abf_bytes: Vec<u8>, max_bytes: usize) -> Result<Self, String> {
        if abf_bytes.len() > max_bytes {
            return Err(format!(
                "the {}-byte backup is over the {max_bytes}-byte limit",
                abf_bytes.len()
            ));
        }
        let (columns, tables, names, joins) = {
            let abf = bicraft_abf::Abf::parse(&abf_bytes).map_err(|e| e.to_string())?;
            let sqlitedb = abf
                .metadata_sqlitedb()
                .ok_or("the backup has no metadata.sqlitedb")?;
            let db = bicraft_sqlite::Database::from_bytes(sqlitedb).map_err(|e| e.to_string())?;
            index(
                &|path| {
                    let e = abf.entry(path)?;
                    Some(e.offset..e.offset.checked_add(e.size)?)
                },
                &db,
            )?
        };
        Ok(Self {
            abf: Arc::new(std::sync::RwLock::new(Backing::Memory(Arc::new(abf_bytes)))),
            columns,
            tables,
            unread: Arc::default(),
            compatibility_level: None,
            names,
            given: Arc::default(),
            joins: Arc::new(joins),
        })
    }

    /// How many times a value was needed and could not be read: an evaluation during which it
    /// changes gives no answer.
    pub fn unread_values(&self) -> u64 {
        self.unread.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Reads the stored tables and columns under new names: `tables` as (old, new), then
    /// `columns` as (table by its new name, old, new). For a save that renames objects and
    /// evaluates expressions over them.
    pub fn rename(&mut self, tables: &[(String, String)], columns: &[(String, String, String)]) {
        let lower = |s: &str| s.to_lowercase();
        // each is taken out before any is put back: two may exchange their names
        let mut out = Vec::new();
        for (old, new) in tables {
            let (old, new) = (lower(old), lower(new));
            let keys: Vec<(String, String)> =
                self.columns.keys().filter(|(t, _)| *t == old).cloned().collect();
            let columns: Vec<(String, ColumnLoc)> = keys
                .into_iter()
                .filter_map(|k| self.columns.remove(&k).map(|loc| (k.1, loc)))
                .collect();
            out.push((new, self.tables.remove(&old), columns));
        }
        for (new, rows, columns) in out {
            if let Some(rows) = rows {
                self.tables.insert(new.clone(), rows);
            }
            self.columns
                .extend(columns.into_iter().map(|(c, loc)| ((new.clone(), c), loc)));
        }
        let moved: Vec<((String, String), ColumnLoc)> = columns
            .iter()
            .filter_map(|(t, old, new)| {
                self.columns
                    .remove(&(lower(t), lower(old)))
                    .map(|loc| ((lower(t), lower(new)), loc))
            })
            .collect();
        self.columns.extend(moved);
    }

    /// The backup read under the names of an edited model ([`super::stored::View`]).
    pub fn viewed(&self, v: &super::stored::View) -> Self {
        let mut out = self.clone();
        // what goes by another name is taken out first: names may be exchanged
        let tables: Vec<(String, u64)> = v
            .tables
            .iter()
            .filter_map(|(old, new)| out.tables.remove(old).map(|rows| (new.clone(), rows)))
            .collect();
        for t in &v.other_tables {
            out.tables.remove(t);
        }
        out.tables.extend(tables);
        let renamed: HashMap<&str, &str> = v
            .tables
            .iter()
            .map(|(old, new)| (old.as_str(), new.as_str()))
            .collect();
        let of: HashMap<(&str, &str), &str> = v
            .columns
            .iter()
            .map(|(t, old, new)| ((t.as_str(), old.as_str()), new.as_str()))
            .collect();
        let gone = |t: &str| v.other_tables.iter().any(|x| x == t);
        let taken: HashSet<(&str, &str)> = of
            .iter()
            .map(|((t, _), new)| (*t, *new))
            .chain(v.other_columns.iter().map(|(t, c)| (t.as_str(), c.as_str())))
            .collect();
        let new_names: HashSet<&str> = renamed.values().copied().collect();
        out.columns = self
            .columns
            .iter()
            .filter_map(|((t, c), loc)| {
                let table = match renamed.get(t.as_str()) {
                    Some(new) => *new,
                    // another table has this name now
                    None if gone(t) || new_names.contains(t.as_str()) => return None,
                    None => t.as_str(),
                };
                let column = match of.get(&(table, c.as_str())) {
                    Some(new) => *new,
                    None if taken.contains(&(table, c.as_str())) => return None,
                    None => c.as_str(),
                };
                Some(((table.to_string(), column.to_string()), loc.clone()))
            })
            .collect();
        out
    }

    pub fn has_column(&self, table: &str, column: &str) -> bool {
        self.columns
            .contains_key(&(table.to_lowercase(), column.to_lowercase()))
    }

    pub fn has_table(&self, table: &str) -> bool {
        self.tables.contains_key(&table.to_lowercase())
    }

    pub fn row_count(&self, table: &str) -> Option<u64> {
        self.tables.get(&table.to_lowercase()).copied()
    }

    /// One column, kept compressed when the packed reader takes it, else decoded; tables over
    /// `max_rows` rows are refused.
    #[cfg(test)]
    pub fn column(&self, table: &str, column: &str, max_rows: usize) -> Result<ColData, Miss> {
        self.settled(self.column_unsettled(table, column, max_rows))
    }

    /// [`VertipaqStore::column`] while the part may still be read to check it: for a caller that asks
    /// [`VertipaqStore::part_settled`] before it gives anything made of the column.
    pub fn column_unsettled(&self, table: &str, column: &str, max_rows: usize) -> Result<ColData, Miss> {
        self.column_with(table, column, max_rows, false)
    }

    /// [`VertipaqStore::column_unsettled`], its codes maybe found when one is asked for (`later`): what they take is counted
    /// from the start ([`VertipaqStore::codes_bytes`]).
    pub fn column_with(
        &self,
        table: &str,
        column: &str,
        max_rows: usize,
        later: bool,
    ) -> Result<ColData, Miss> {
        match self.column_packed(table, column, max_rows, later)? {
            Some(c) => Ok(c),
            None => self.column_plain(table, column, max_rows),
        }
    }

    /// [`VertipaqStore::column`] kept compressed; `None`: a column the packed reader does not
    /// take (data ids out of the range its statistics give), read in full instead.
    fn column_packed(
        &self,
        table: &str,
        column: &str,
        max_rows: usize,
        later: bool,
    ) -> Result<Option<ColData>, Miss> {
        let key = (table.to_lowercase(), column.to_lowercase());
        let loc = self.columns.get(&key).ok_or_else(|| {
            Miss::Unavailable(format!(
                "no stored data for column '{table}'[{column}]: refresh the table to load it"
            ))
        })?;
        let limits = bicraft_vertipaq::Limits {
            max_rows: u64::try_from(max_rows).unwrap_or(u64::MAX),
            ..bicraft_vertipaq::Limits::default()
        };
        bicraft_env::timings::mark("column: starts");
        let ahead = self.decode_ahead(loc);
        bicraft_env::timings::mark("column: blocks decoded");
        // the segments of every partition, kept compressed
        let mut segs: Vec<bicraft_scan::Segment> = Vec::new();
        let mut rows_total = 0u64;
        for (idf, meta) in &loc.parts {
            let meta = self.read(meta, |b| parse_idfmeta(b).map_err(|e| Miss::Error(e.to_string())))?;
            let rows = meta.row_count().unwrap_or(u64::MAX);
            rows_total = rows_total.saturating_add(rows);
            if rows_total > limits.max_rows {
                return Err(Miss::Error(format!(
                    "table '{table}' has more than {max_rows} rows (preview limit)"
                )));
            }
            let pieces = self.pieces(idf);
            segs.extend(match &pieces {
                Some(pieces) => packed_segments_of(pieces, &meta)?,
                None => self.read(idf, |b| packed_segments(b, &meta))?,
            });
        }
        drop(ahead);
        bicraft_env::timings::mark("column: segments read");
        // distinct ids in first-seen order → codes 1.. (as the rows meet them)
        let (segs, met) = match self.numbered(loc, segs, later)? {
            Some(numbered) => numbered,
            None => return Ok(None),
        };
        bicraft_env::timings::mark("column: ids found");
        let (values, lut, blank, affine) = self.codes(loc, met)?;
        bicraft_env::timings::mark("column: values read");
        let packed = match lut {
            CodeTable::Made(table) => bicraft_scan::Packed::with_ids(segs, table),
            CodeTable::Later(numbering) => bicraft_scan::Packed::numbered_later(numbering),
        };
        Ok(Some(ColData {
            codes: Codes::Packed {
                packed: Box::new(packed),
                plain: OnceLock::new(),
                blank,
                affine,
                origin: Some(loc.id),
            },
            values,
            derived: Derived::default(),
        }))
    }

    /// The distinct ids of the column at `loc` and its segments, which are with them when they are found
    /// `later`: a sum of numbers on a line over their ids, or their order, reads the ids of the rows alone.
    #[allow(clippy::type_complexity)]
    fn numbered(
        &self,
        loc: &ColumnLoc,
        mut segs: Vec<bicraft_scan::Segment>,
        later: bool,
    ) -> Result<Option<(Vec<bicraft_scan::Segment>, Met)>, Miss> {
        let null = bicraft_vertipaq::NULL_DATA_ID;
        let first = bicraft_vertipaq::FIRST_DATA_ID;
        let rows = segs.iter().fold(0usize, |n, s| n.saturating_add(s.rows));
        let max_id = segs.iter().map(|s| s.max_id).max().unwrap_or(0);
        // (a dictionary made while the rows were read numbers its values as they meet them, however few they are)
        let hash = loc.encoding.kind == EncodingKind::Hash;
        let follows = hash && max_id >= FOLLOWED_FROM && bicraft_scan::may_follow(&segs, first);
        if rows >= values::STORED_FROM
            && max_id <= MAX_DATA_ID
            && (follows || (max_id as usize) >= rows / 16)
            && let Some(ends) = bicraft_scan::extents(&segs, null)
            && ends.values.0 >= first
            && ends.values.0 <= ends.values.1
            && ends.values.1 <= max_id
        {
            let (lo, hi) = ends.values;
            if follows && !ends.blank && lo == first && bicraft_scan::follow(&segs, first, &ends.segments) {
                exact_ranges(&mut segs, ends.segments.into_iter());
                return Ok(Some((segs, Met::Following { first, last: hi })));
            }
            let decoder = bicraft_vertipaq::IdDecoder::new(loc.encoding).ok();
            if later
                && let Some(decoder) = decoder
                && let Some(line) = decoder.linear(lo..=hi)
            {
                exact_ranges(&mut segs, ends.segments.iter().copied());
                match bicraft_scan::Numbering::of(segs, null, values::STORED_FROM) {
                    Ok(numbering) => {
                        let met = Met::Later {
                            numbering: Arc::new(numbering),
                            decoder,
                            line,
                            blank: ends.blank,
                        };
                        return Ok(Some((Vec::new(), met)));
                    }
                    Err(back) => segs = back,
                }
            }
        }
        Ok(first_seen_ids(&mut segs)?.map(|(ids, table)| (segs, Met::Each(ids, table))))
    }

    /// [`codes_of`] of the distinct data ids of the column at `loc`: its values are read now, or
    /// when a query needs them ([`Values::stored`]).
    fn codes(&self, loc: &ColumnLoc, met: Met) -> Result<ValuesOf, Miss> {
        let hash = loc.encoding.kind == EncodingKind::Hash;
        let made = |(values, lut, blank, affine): CodesOf| (values, CodeTable::Made(lut), blank, affine);
        let (distinct, table) = match met {
            Met::Each(distinct, table) => (distinct, table),
            Met::Later {
                numbering,
                blank,
                decoder,
                line,
            } => {
                let values = Values::later(&self.unread, decoder, &numbering, line, blank);
                return Ok((values, CodeTable::Later(numbering), blank, Some(line)));
            }
            Met::Following { first, last } => {
                let head = self.dictionary_head(loc);
                if let Some(values) =
                    Values::following(&self.abf, &self.unread, head, loc.encoding, (first, last))?
                {
                    let ids = (last as usize).saturating_add(1);
                    let table = bicraft_scan::IdTable::following(first.saturating_sub(1), ids);
                    return Ok((values, CodeTable::Made(table), false, None));
                }
                ((first..=last).collect(), None)
            }
        };
        if !values::keeps(distinct.len())
            && let Some(codes) = linear_codes(&distinct, loc.encoding)?
        {
            return Ok(made(codes));
        }
        let head = self.dictionary_head(loc);
        let distinct = if values::keeps(distinct.len()) {
            let lut = match table {
                Some(table) => table,
                None => lut_of(&distinct, |_, id| id == bicraft_vertipaq::NULL_DATA_ID)?,
            };
            match Values::stored(&self.abf, &self.unread, head, loc.encoding, distinct)? {
                Ok(values) => {
                    // a dictionary is not read to tell whether its values are a function of the ids
                    let affine = match (hash, values.linear()) {
                        (true, _) => None,
                        (_, Some(ab)) => Some(ab),
                        _ => affine_values(&values, &lut),
                    };
                    let blank = values.present().saturating_add(1) < values.len();
                    return Ok(made((values, lut, blank, affine)));
                }
                Err(distinct) => distinct,
            }
        } else {
            distinct
        };
        let dictionary = match (hash, &loc.dictionary) {
            (true, Some(r)) => {
                Some(self.read(r, |b| parse_dictionary(b).map_err(|e| Miss::Error(e.to_string())))?)
            }
            // A column holding only blanks has no `.dictionary`; `ids_to_values` refuses any
            // other id without one.
            _ => None,
        };
        codes_of(&distinct, dictionary, loc.encoding).map(made)
    }

    /// Where the dictionary of the column at `loc` is and what its first bytes say; `None` without
    /// one, or when they are not a dictionary's (its reader then says what is wrong).
    fn dictionary_head(&self, loc: &ColumnLoc) -> Option<(Range<usize>, bicraft_vertipaq::DictionaryHead)> {
        let r = loc.dictionary.as_ref()?;
        let kept = || loc.head.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(head) = *kept() {
            return Some((r.clone(), head));
        }
        let end = r.start.checked_add(bicraft_vertipaq::DICTIONARY_HEAD_BYTES)?;
        let head = self
            .read(&(r.start..end.min(r.end)), |b| {
                bicraft_vertipaq::dictionary_head(b).map_err(|e| Miss::Error(e.to_string()))
            })
            .ok()?;
        *kept() = Some(head);
        Some((r.clone(), head))
    }

    /// Decodes one column into one code per row, refusing tables over `max_rows` rows.
    fn column_plain(&self, table: &str, column: &str, max_rows: usize) -> Result<ColData, Miss> {
        let key = (table.to_lowercase(), column.to_lowercase());
        let loc = self.columns.get(&key).ok_or_else(|| {
            Miss::Unavailable(format!(
                "no stored data for column '{table}'[{column}]: refresh the table to load it"
            ))
        })?;
        let limits = bicraft_vertipaq::Limits {
            max_rows: u64::try_from(max_rows).unwrap_or(u64::MAX),
            ..bicraft_vertipaq::Limits::default()
        };
        let mut ids: Vec<u32> = Vec::new();
        for (idf, meta) in &loc.parts {
            let meta = self.read(meta, |b| parse_idfmeta(b).map_err(|e| Miss::Error(e.to_string())))?;
            let rows = meta.row_count().unwrap_or(u64::MAX);
            let total = u64::try_from(ids.len()).unwrap_or(u64::MAX).saturating_add(rows);
            if total > limits.max_rows {
                return Err(Miss::Error(format!(
                    "table '{table}' has more than {max_rows} rows (preview limit)"
                )));
            }
            let part = self.read(idf, |b| decode_parallel(b, &meta, &limits))?;
            ids.extend(part);
        }
        let dictionary = match (loc.encoding.kind, &loc.dictionary) {
            (EncodingKind::Hash, Some(r)) => {
                Some(self.read(r, |b| parse_dictionary(b).map_err(|e| Miss::Error(e.to_string())))?)
            }
            // A column holding only blanks has no `.dictionary`; `ids_to_values` refuses any
            // other id without one.
            _ => None,
        };
        // distinct ids in first-seen order → codes: data ids index the dictionary (or are value
        // offsets), so a table indexed by id does the numbering when they are dense enough
        let max_id = ids.iter().copied().max().unwrap_or(0) as usize;
        let mut distinct: Vec<u32> = Vec::new();
        let mut codes: Vec<u32> = Vec::with_capacity(ids.len());
        if max_id <= ids.len().saturating_mul(4).max(1 << 20) {
            let mut code_of: Vec<u32> = vec![0; max_id.saturating_add(1)];
            for id in ids {
                let Some(slot) = code_of.get_mut(id as usize) else {
                    return Err(Miss::Error("data id out of range".into()));
                };
                if *slot == 0 {
                    distinct.push(id);
                    *slot = u32::try_from(distinct.len())
                        .map_err(|_| Miss::Error("too many distinct values".into()))?;
                }
                codes.push(*slot);
            }
        } else {
            let mut code_of: HashMap<u32, u32> = HashMap::new();
            for id in ids {
                let next = u32::try_from(distinct.len())
                    .ok()
                    .and_then(|n| n.checked_add(1))
                    .ok_or_else(|| Miss::Error("too many distinct values".into()))?;
                let code = *code_of.entry(id).or_insert(next);
                if code == next {
                    distinct.push(id);
                }
                codes.push(code);
            }
        }
        let decoded = distinct_ids_to_values(&distinct, dictionary, loc.encoding)
            .map_err(|e| Miss::Error(e.to_string()))?;
        let mut values = Vec::with_capacity(decoded.len().saturating_add(1));
        values.push(CellValue::Null);
        values.extend(decoded);
        // blank ids (and values that decode to blank) all use code 0
        let blank: Vec<bool> = values.iter().map(|v| matches!(v, CellValue::Null)).collect();
        if blank.iter().skip(1).any(|b| *b) {
            for c in &mut codes {
                if blank.get(*c as usize).copied().unwrap_or(true) {
                    *c = 0;
                }
            }
        }
        Ok(ColData {
            codes: Codes::Plain(codes),
            values: values.into(),
            derived: Derived::default(),
        })
    }
}

/// `(a, b)` when every id from `FIRST_DATA_ID` on holds the whole-number or Currency value
/// `a + b × id` and every id below holds a blank (`lut`: the code of each id, 0 for a blank or an
/// id the column does not use).
fn affine_values(values: &Values, lut: &bicraft_scan::IdTable) -> Option<(i64, i64)> {
    let first = bicraft_vertipaq::FIRST_DATA_ID;
    if lut
        .iter()
        .take_while(|(id, _)| *id < first)
        .any(|(_, code)| code != 0)
    {
        return None;
    }
    let units = |v: &CellValue| match v {
        CellValue::Decimal(x) | CellValue::Int(x) => Some(*x),
        _ => None,
    };
    let mut want = None;
    // the value of each id used, of one kind (Currency or whole numbers)
    let mut points = lut.iter().filter(|(id, c)| *id >= first && *c != 0);
    let mut point = || -> Option<Option<(i64, i64)>> {
        let Some((id, code)) = points.next() else {
            return Some(None);
        };
        let v = values.cell(code as usize);
        let kind = std::mem::discriminant(v.as_ref());
        if *want.get_or_insert(kind) != kind {
            return None;
        }
        Some(Some((i64::from(id), units(&v)?)))
    };
    let (i1, x1) = point()??;
    let Some((i2, x2)) = point()? else {
        return Some((x1, 0));
    };
    let (dx, di) = (x2.checked_sub(x1)?, i2.checked_sub(i1)?);
    if di == 0 || dx % di != 0 {
        return None;
    }
    let b = dx / di;
    let a = x1.checked_sub(b.checked_mul(i1)?)?;
    // (numbers far apart: the products of the others are to fit as well)
    b.checked_mul(i2)?.checked_add(a)?;
    while let Some((id, x)) = point()? {
        if b.checked_mul(id).and_then(|y| y.checked_add(a)) != Some(x) {
            return None;
        }
    }
    Some((a, b))
}

/// One chunk of consecutive segments: its first-seen data ids (in row order across the chunk),
/// the set of those ids, and each segment's lowest and highest id.
type ChunkIds = (Vec<u32>, bicraft_scan::IdSet, Vec<(u32, u32)>);

/// The distinct data ids of a column, in the order the rows meet them.
enum Met {
    /// With the table of their codes when it was made ([`SeenIds`]).
    Each(Vec<u32>, Option<bicraft_scan::IdTable>),
    /// Every one from the first to the last, in this order.
    Following { first: u32, last: u32 },
    /// Found when a code is asked for: far apart, `(a, b)` making the value `a + b * id` of each but the blank one,
    /// which some row has (`blank`).
    Later {
        numbering: Arc<bicraft_scan::Numbering>,
        decoder: bicraft_vertipaq::IdDecoder,
        line: (i64, i64),
        blank: bool,
    },
}

/// The table of the codes of a column's data ids, or what it is found by.
enum CodeTable {
    Made(bicraft_scan::IdTable),
    Later(Arc<bicraft_scan::Numbering>),
}

/// [`CodesOf`], the table maybe found later.
type ValuesOf = (Values, CodeTable, bool, Option<(i64, i64)>);

/// The distinct data ids of a column in the order the rows meet them, and the table of their codes when it was made
/// with them, only the blank id's being 0.
type SeenIds = (Vec<u32>, Option<bicraft_scan::IdTable>);

/// Largest data id a packed column numbers with a table (beyond: a malformed column). Our own files give
/// whole numbers ids as far apart as they are: sizes in bytes from half a million to 1.4 billion.
const MAX_DATA_ID: u32 = i32::MAX.cast_unsigned();
/// The largest id from which it is told first whether the ids follow one another: the bits of fewer are in the nearest
/// cache, and their numbering waits for no memory.
const FOLLOWED_FROM: u32 = if cfg!(test) { 8 } else { 1 << 15 };

/// Bytes at the end of a backup decompressed together when it is opened: in most files the metadata and
/// the directory.
const BACKUP_END: usize = 512 << 10;

/// Bytes of the files of columns whose blocks are decompressed together, before any of them is read: they are held
/// beside the columns made of them.
const LOT: usize = 48 << 20;

/// The part of the memory there is that the blocks which others lead back to may take while they are kept.
const BLOCKS_PART: u64 = 32;

/// The dictionary file from which its texts are counted when it is about to be read.
const LARGE_DICTIONARY: usize = 16 << 20;

/// The lowest and the highest of `ids`.
fn id_range(ids: &[u32]) -> (u32, u32) {
    let (mut lo, mut hi) = (u32::MAX, 0u32);
    for id in ids {
        lo = lo.min(*id);
        hi = hi.max(*id);
    }
    (lo, hi)
}

/// The distinct data ids of the segments, in the order the rows first meet them.
///
/// The segments are cut into chunks of consecutive segments, one per thread; each chunk yields
/// its ids in first-seen order and their set ([`bicraft_scan::IdSet`], sized by the segments' statistics
/// or by the rows). The chunks are then joined in order: an id of chunk `k` is kept unless an earlier
/// chunk has it, the chunks filtered on several threads. Each segment's exact id range
/// replaces its statistics on the way (what segment skipping trusts). An id outside the
/// statistics, or ids too large: `None` (the column is decoded in full instead).
///
/// Ids that are many and far apart are found with the table of their codes ([`bicraft_scan::first_met`]), the
/// blank one's 0.
fn first_seen_ids(segs: &mut [bicraft_scan::Segment]) -> Result<Option<SeenIds>, Miss> {
    let max_id = segs.iter().map(|s| s.max_id).max().unwrap_or(0);
    if max_id > MAX_DATA_ID {
        return Ok(None);
    }
    if let Some(met) = bicraft_scan::first_met(segs, bicraft_vertipaq::NULL_DATA_ID, values::STORED_FROM) {
        if met.ranges.iter().any(|(lo, hi)| lo <= hi && *hi > max_id) {
            return Ok(None);
        }
        exact_ranges(segs, met.ranges.into_iter());
        return Ok(Some((met.ids, Some(met.table))));
    }
    let overflow = std::sync::atomic::AtomicBool::new(false);
    let words = (max_id as usize).saturating_add(1).div_ceil(64);
    let chunk_ids = |chunk: &[bicraft_scan::Segment]| -> ChunkIds {
        let rows = chunk.iter().fold(0usize, |n, s| n.saturating_add(s.rows));
        let mut seen = bicraft_scan::IdSet::new(max_id, rows);
        let mut out = Vec::new();
        let mut ranges = Vec::with_capacity(chunk.len());
        let mut buf = vec![0u32; 4096];
        let mut fresh = vec![0u32; buf.len()];
        // two ids with every one between them seen: a block within them holds no new one
        let mut all: Option<(u32, u32)> = None;
        for seg in chunk {
            let (mut lo, mut hi) = (u32::MAX, 0u32);
            let mut take = |ids: &bicraft_scan::Ids, from: usize, len: usize| {
                let mut at = 0usize;
                while at < len {
                    let n = (len - at).min(buf.len());
                    if let Some(b) = buf.get_mut(..n) {
                        ids.fill(from + at, b);
                        let (l, h) = id_range(b);
                        lo = lo.min(l);
                        hi = hi.max(h);
                        if h as usize / 64 >= words {
                            overflow.store(true, std::sync::atomic::Ordering::Relaxed);
                        } else if all.is_none_or(|(from, to)| l < from || h > to) {
                            seen.note_new(b, &mut fresh, &mut out);
                            if seen.all_met(l, h) {
                                all = Some((l, h));
                            }
                        }
                    }
                    at += n;
                }
            };
            match &seg.data {
                bicraft_scan::SegData::Plain(ids) => take(ids, 0, seg.rows),
                bicraft_scan::SegData::Rle { runs, sub } => {
                    for r in runs {
                        if r.packed {
                            take(sub, r.id as usize, r.len as usize);
                        } else {
                            take(&bicraft_scan::Ids::Seq { first: r.id }, 0, 1);
                        }
                    }
                }
            }
            ranges.push((lo, hi));
        }
        (out, seen, ranges)
    };
    let threads = bicraft_scan::configured_threads().min(segs.len()).max(1);
    let per = segs.len().div_ceil(threads).max(1);
    let mut chunks: Vec<ChunkIds> = if threads == 1 {
        vec![chunk_ids(segs)]
    } else {
        let parts: Vec<&[bicraft_scan::Segment]> = segs.chunks(per).collect();
        bicraft_scan::pool::map(parts.len(), |i| parts.get(i).map(|c| chunk_ids(c)))
            .ok_or_else(|| Miss::Error("a column reader failed".into()))?
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or_else(|| Miss::Error("a column reader failed".into()))?
    };
    if overflow.load(std::sync::atomic::Ordering::Relaxed) {
        return Ok(None);
    }
    exact_ranges(segs, chunks.iter().flat_map(|c| c.2.iter().copied()));
    if chunks.len() == 1 {
        return Ok(chunks.pop().map(|c| (c.0, None)));
    }
    let keep = |i: usize| -> Vec<u32> {
        let before = chunks.get(..i).unwrap_or(&[]);
        let new = |id: &u32| !before.iter().any(|c| c.1.has(*id));
        let ids = chunks.get(i).map_or(&[][..], |c| c.0.as_slice());
        ids.iter().copied().filter(new).collect()
    };
    let kept: Vec<Vec<u32>> = bicraft_scan::pool::map(chunks.len(), keep)
        .ok_or_else(|| Miss::Error("a column reader failed".into()))?;
    let mut distinct = Vec::with_capacity(kept.iter().map(Vec::len).sum());
    for k in kept {
        distinct.extend(k);
    }
    Ok(Some((distinct, None)))
}

/// Puts the lowest and the highest id of each segment in place of its statistics; the first above the second: it
/// has no row.
fn exact_ranges(segs: &mut [bicraft_scan::Segment], ranges: impl Iterator<Item = (u32, u32)>) {
    for (seg, (lo, hi)) in segs.iter_mut().zip(ranges) {
        if lo <= hi {
            seg.min_id = lo;
            seg.max_id = hi;
        }
    }
}

impl ColData {
    /// The rows `keep` of this column, kept compressed: its segments with those rows only (their
    /// data ids unchanged), and the values they hold, numbered as the rows first meet them.
    /// `None`: ids the packed reader does not take, or a worker failed.
    pub fn keep_packed(&self, keep: &bicraft_scan::RowSet) -> Result<Option<ColData>, Miss> {
        // (what is kept holds its values: one that cannot be read is an error, not a blank)
        self.values.read()?;
        let failures = bicraft_scan::lazy::load_failures();
        // (a plain column's data ids are its codes past those a blank may have)
        let shift = bicraft_vertipaq::NULL_DATA_ID;
        let packed = self.codes.col_packed();
        let segs = match packed {
            Some(p) => keep.segments_of(p),
            None => keep.segments_of_codes(self.codes.plain(), shift),
        };
        if bicraft_scan::lazy::load_failures() != failures {
            return Err(Miss::Error(
                "a segment of the stored data could not be read".into(),
            ));
        }
        let Some(mut segs) = segs else {
            return Ok(None);
        };
        let Some((ids, _)) = first_seen_ids(&mut segs)? else {
            return Ok(None);
        };
        let code_of = |id: u32| match packed {
            Some(p) => p.code_of(id),
            None => id.wrapping_sub(shift),
        };
        let mut codes = Vec::with_capacity(ids.len());
        let mut values = vec![CellValue::Null];
        let mut blank = false;
        for id in &ids {
            match self.values.cell(code_of(*id) as usize) {
                v if matches!(*v, CellValue::Null) => {
                    blank = true;
                    codes.push(0);
                }
                v => {
                    let code = u32::try_from(values.len());
                    codes.push(code.map_err(|_| Miss::Error("too many distinct values".into()))?);
                    values.push(v.into_owned());
                }
            }
        }
        let lut = bicraft_scan::IdTable::new(&ids, |k, _| codes.get(k).copied().unwrap_or(0));
        let affine = match &self.codes {
            Codes::Packed { affine, .. } if packed.is_some() => *affine,
            _ => None,
        };
        Ok(Some(ColData {
            codes: Codes::Packed {
                packed: Box::new(bicraft_scan::Packed::with_ids(segs, lut)),
                plain: OnceLock::new(),
                blank,
                affine,
                origin: None,
            },
            values: values.into(),
            derived: Derived::default(),
        }))
    }
}

/// The segments of one partition's `.idf`, kept compressed (the words copied out of the backup).
fn packed_segments(
    idf: &[u8],
    meta: &bicraft_vertipaq::ColumnMeta,
) -> Result<Vec<bicraft_scan::Segment>, Miss> {
    let err = |e: bicraft_vertipaq::Error| Miss::Error(e.to_string());
    let blocks = bicraft_vertipaq::split_idf(idf, meta).map_err(err)?;
    let one = parse_segment;
    let pairs: Vec<_> = meta.segments.iter().zip(&blocks).collect();
    // the words of each segment copied out of the backup on several threads
    if pairs.len() > 1 && bicraft_scan::configured_threads() > 1 {
        let done = bicraft_scan::pool::map(pairs.len(), |i| pairs.get(i).map(|(s, b)| one(s, b)))
            .ok_or_else(|| Miss::Error("a column reader failed".into()))?;
        return done
            .into_iter()
            .map(|r| r.unwrap_or_else(|| Err(Miss::Error("a column reader failed".into()))))
            .collect();
    }
    pairs.into_iter().map(|(s, b)| one(s, b)).collect()
}

/// [`packed_segments`] of an `.idf` in the pieces it was decompressed in: each segment's words are
/// copied from there, on several threads.
fn packed_segments_of(
    idf: &bicraft_xpress9::Pieces,
    meta: &bicraft_vertipaq::ColumnMeta,
) -> Result<Vec<bicraft_scan::Segment>, Miss> {
    let word = |at: u64| -> Option<u64> {
        let at = usize::try_from(at).ok()?;
        let bytes = idf.slices(at..at.checked_add(8)?)?.concat();
        bytes.first_chunk::<8>().map(|w| u64::from_le_bytes(*w))
    };
    let mut word = word;
    let places = bicraft_vertipaq::idf::locate_idf(idf.len() as u64, meta, &mut word)
        .map_err(|e| Miss::Error(e.to_string()))?;
    let slices = |r: &Range<u64>| -> Option<Vec<&[u8]>> {
        idf.slices(usize::try_from(r.start).ok()?..usize::try_from(r.end).ok()?)
    };
    let one = |i: usize| -> Option<Result<bicraft_scan::Segment, Miss>> {
        let (seg, (primary, sub)) = (meta.segments.get(i)?, places.get(i)?);
        let sub = match sub {
            Some(sub) => slices(sub)?,
            None => Vec::new(),
        };
        Some(parse_segment_of(seg, &slices(primary)?, &sub))
    };
    let failed = || Miss::Error("a column reader failed".into());
    bicraft_scan::pool::map(places.len(), one)
        .ok_or_else(failed)?
        .into_iter()
        .map(|r| r.unwrap_or_else(|| Err(failed())))
        .collect()
}

/// The little-endian words of `bytes`, which follow one another.
fn words_of(bytes: &[&[u8]]) -> Vec<u64> {
    let len: usize = bytes.iter().map(|b| b.len()).sum();
    let mut out = Vec::with_capacity(len / 8);
    // a word cut in two by the end of a slice
    let (mut cut, mut held) = ([0u8; 8], 0usize);
    for slice in bytes {
        let mut rest = *slice;
        while held > 0
            && let Some((b, after)) = rest.split_first()
        {
            if let Some(c) = cut.get_mut(held) {
                *c = *b;
            }
            rest = after;
            held += 1;
            if held == 8 {
                out.push(u64::from_le_bytes(cut));
                held = 0;
            }
        }
        let (words, tail) = rest.as_chunks::<8>();
        out.extend(words.iter().map(|w| u64::from_le_bytes(*w)));
        for (c, b) in cut.iter_mut().zip(tail) {
            *c = *b;
            held += 1;
        }
    }
    out
}

/// One segment of an `.idf`, its words copied out of the backup (`seg`: its `.idfmeta` entry).
fn parse_segment(
    seg: &bicraft_vertipaq::SegmentMeta,
    block: &bicraft_vertipaq::idf::IdfSegment<'_>,
) -> Result<bicraft_scan::Segment, Miss> {
    parse_segment_of(seg, &[block.primary], &[block.sub.unwrap_or(&[])])
}

/// [`parse_segment`] of blocks whose bytes are in slices that follow one another.
fn parse_segment_of(
    seg: &bicraft_vertipaq::SegmentMeta,
    primary: &[&[u8]],
    sub: &[&[u8]],
) -> Result<bicraft_scan::Segment, Miss> {
    use bicraft_scan::{Ids, Run, SegData, Segment};
    use bicraft_vertipaq::{Compression, InnerCompression};
    let bad = |m: &str| Miss::Error(format!("malformed column data: {m}"));
    let rows = usize::try_from(seg.records).map_err(|_| bad("segment rows"))?;
    // the statistics' id range (an id beyond it makes the column decoded in full)
    let min_id = seg.stats.min_data_id;
    let mut max_id = seg.stats.max_data_id.max(min_id);
    if seg.stats.has_nulls != 0 {
        max_id = max_id.max(bicraft_vertipaq::NULL_DATA_ID);
    }
    let compression = seg.compression().ok_or_else(|| bad("unknown compression"))?;
    let check_bits = |w: u8, n: usize, b: &[&[u8]]| -> Result<(), Miss> {
        let per = 64 / usize::from(w.max(1));
        let len: usize = b.iter().map(|b| b.len()).sum();
        if w == 0 || w > 32 || n.div_ceil(per) > len / 8 {
            return Err(bad("bit-packed segment is shorter than its rows"));
        }
        Ok(())
    };
    let data = match compression {
        Compression::NoSplit(w) => {
            check_bits(w, rows, primary)?;
            let base = u32::try_from(seg.base_id).map_err(|_| bad("segment base id"))?;
            SegData::Plain(Ids::Bits {
                width: w,
                base,
                words: words_of(primary),
            })
        }
        Compression::Xm123 => {
            max_id = max_id.max(min_id.saturating_add(u32::try_from(rows).unwrap_or(u32::MAX)));
            SegData::Plain(Ids::Seq { first: min_id })
        }
        Compression::HybridRle(inner) => {
            let packed_count = seg
                .sub_segment
                .map_or(Ok(0), |s| usize::try_from(s.records))
                .map_err(|_| bad("sub-segment record count"))?;
            let sub = match inner {
                InnerCompression::NoSplit(w) => {
                    check_bits(w, packed_count, sub)?;
                    let base = if seg.stats.has_nulls != 0 {
                        bicraft_vertipaq::NULL_DATA_ID
                    } else {
                        min_id
                    };
                    Ids::Bits {
                        width: w,
                        base,
                        words: words_of(sub),
                    }
                }
                InnerCompression::Xm123 => {
                    max_id =
                        max_id.max(min_id.saturating_add(u32::try_from(packed_count).unwrap_or(u32::MAX)));
                    Ids::Seq { first: min_id }
                }
            };
            let mut runs = Vec::new();
            let mut produced = 0usize;
            let entries = match primary {
                [one] => std::borrow::Cow::Borrowed(*one),
                more => std::borrow::Cow::Owned(more.concat()),
            };
            for e in bicraft_vertipaq::idf::rle_entries(&entries) {
                if produced == rows {
                    break;
                }
                let (len, id, packed) = match e {
                    bicraft_vertipaq::idf::RleEntry::Run { data_id, count } => (count, data_id, false),
                    bicraft_vertipaq::idf::RleEntry::BitPacked { offset, count } => {
                        let end = usize::try_from(offset)
                            .ok()
                            .and_then(|o| o.checked_add(count as usize));
                        if end.is_none_or(|e| e > packed_count) {
                            return Err(bad("RLE entry points past the bit-packed values"));
                        }
                        (count, u32::try_from(offset).map_err(|_| bad("RLE offset"))?, true)
                    }
                };
                let n = (len as usize).min(rows - produced);
                runs.push(Run {
                    start: u32::try_from(produced).map_err(|_| bad("segment rows"))?,
                    len: u32::try_from(n).map_err(|_| bad("run length"))?,
                    id,
                    packed,
                });
                produced += n;
            }
            if produced != rows {
                return Err(bad("RLE entries do not cover the segment"));
            }
            SegData::Rle { runs, sub }
        }
    };
    Ok(Segment {
        rows,
        data,
        min_id,
        max_id,
    })
}

/// The data ids of one partition, its segments decoded on several threads (each into its own
/// buffer, joined in order).
fn decode_parallel(
    idf: &[u8],
    meta: &bicraft_vertipaq::ColumnMeta,
    limits: &bicraft_vertipaq::Limits,
) -> Result<Vec<u32>, Miss> {
    let err = |e: bicraft_vertipaq::Error| Miss::Error(e.to_string());
    let threads = bicraft_scan::configured_threads().min(meta.segments.len());
    if threads <= 1 {
        return decode_data_ids(idf, meta, limits).map_err(err);
    }
    let blocks = bicraft_vertipaq::split_idf(idf, meta).map_err(err)?;
    let pairs: Vec<_> = meta.segments.iter().zip(&blocks).collect();
    let per = pairs.len().div_ceil(threads).max(1);
    let chunks: Vec<_> = pairs.chunks(per).collect();
    let parts: Vec<Result<Vec<u32>, Miss>> = bicraft_scan::pool::map(chunks.len(), |i| {
        let mut out = Vec::new();
        for (seg, block) in chunks.get(i).copied().unwrap_or_default() {
            bicraft_vertipaq::idf::decode_segment(seg, block, limits, &mut out).map_err(err)?;
        }
        Ok(out)
    })
    .ok_or_else(|| Miss::Error("a column decoder failed".into()))?;
    let mut out = Vec::new();
    for p in parts {
        out.extend(p?);
    }
    Ok(out)
}

/// What [`index`] finds: the columns, the rows of the tables, their names, and the relationship indexes.
type Indexed = (
    HashMap<(String, String), ColumnLoc>,
    HashMap<String, u64>,
    names::Names,
    joins::Joins,
);

/// Maps every user column to its files.
#[allow(clippy::type_complexity)]
fn index(
    entry: &dyn Fn(&str) -> Option<Range<usize>>,
    db: &bicraft_sqlite::Database,
) -> Result<Indexed, String> {
    let load = |name: &str| sql_rows(db, name);
    let tables = load("Table")?;
    let columns = load("Column")?;
    let column_storage = load("ColumnStorage")?;
    let dictionary_storage = load("DictionaryStorage")?;
    let column_partitions = load("ColumnPartitionStorage")?;
    let segment_storage = load("SegmentStorage")?;
    let partition_storage = load("PartitionStorage")?;
    let segment_maps = load("SegmentMapStorage")?;
    let partitions = load("Partition")?;
    let files = load("StorageFile")?;
    let folders = load("StorageFolder")?;

    let tables_by_id = by_id(&tables);
    let cs_by_id = by_id(&column_storage);
    let ds_by_id = by_id(&dictionary_storage);
    let ss_by_id = by_id(&segment_storage);
    let ps_by_id = by_id(&partition_storage);
    let sm_by_id = by_id(&segment_maps);
    let folders_by_id = by_id(&folders);
    let files_by_id = by_id(&files);

    // StorageFile id → byte range in the backup
    let file_range = |id: i64| -> Option<Range<usize>> {
        let f = files_by_id.get(&id)?;
        let name = text(f, "FileName")?;
        let folder = int(f, "StorageFolderID")
            .and_then(|fid| folders_by_id.get(&fid))
            .and_then(|r| text(r, "Path"))
            .unwrap_or("");
        let path = if folder.is_empty() {
            name.to_string()
        } else {
            format!("{folder}\\{name}")
        };
        entry(&path)
    };

    // column storage id → [(partition storage order key, idf file, idfmeta file)]
    let mut parts_of: HashMap<i64, Vec<((i64, i64), i64, i64)>> = HashMap::new();
    for cps in &column_partitions {
        let (Some(cs), Some(idf), Some(seg)) = (
            int(cps, "ColumnStorageID"),
            int(cps, "StorageFileID"),
            int(cps, "SegmentStorageID"),
        ) else {
            continue;
        };
        let Some(meta) = ss_by_id.get(&seg).and_then(|s| int(s, "StorageFileID")) else {
            continue;
        };
        let ps = int(cps, "PartitionStorageID").unwrap_or(0);
        let order = ps_by_id
            .get(&ps)
            .and_then(|p| int(p, "StoragePosition"))
            .unwrap_or(0);
        parts_of.entry(cs).or_default().push(((order, ps), idf, meta));
    }

    // table rows: the partitions' segment maps
    let mut rows_of_table: HashMap<i64, u64> = HashMap::new();
    for p in &partitions {
        let (Some(table), Some(ps)) = (int(p, "TableID"), int(p, "PartitionStorageID")) else {
            continue;
        };
        let records = ps_by_id
            .get(&ps)
            .and_then(|ps| int(ps, "SegmentMapStorageID"))
            .and_then(|sm| sm_by_id.get(&sm))
            .and_then(|sm| int(sm, "RecordCount"))
            .and_then(|n| u64::try_from(n).ok())
            .unwrap_or(0);
        let e = rows_of_table.entry(table).or_insert(0);
        *e = e.saturating_add(records);
    }

    let mut out = HashMap::new();
    let mut table_rows = HashMap::new();
    // the place of each column in the backup, by its `Column.ID`
    let mut ids: HashMap<i64, u64> = HashMap::new();
    for c in &columns {
        // Type 3: the row-number column
        if int(c, "Type") == Some(3) {
            continue;
        }
        let Some(table_id) = int(c, "TableID") else {
            continue;
        };
        let Some(table) = tables_by_id.get(&table_id) else {
            continue;
        };
        // system tables (H$/R$/U$ storage)
        if int(table, "SystemFlags").unwrap_or(0) & 1 != 0 {
            continue;
        }
        let Some(table_name) = text(table, "Name") else {
            continue;
        };
        let Some(name) = text(c, "ExplicitName").or_else(|| text(c, "InferredName")) else {
            continue;
        };
        let logical = int(c, "ExplicitDataType")
            .filter(|t| *t != 1)
            .or_else(|| int(c, "InferredDataType"))
            .and_then(LogicalType::from_code);
        let Some(cs_id) = int(c, "ColumnStorageID") else {
            continue;
        };
        let Some(cs) = cs_by_id.get(&cs_id) else {
            continue;
        };
        let Some(ds) = int(cs, "DictionaryStorageID").and_then(|d| ds_by_id.get(&d)) else {
            continue;
        };
        let encoding = ColumnEncoding::from_dictionary_storage(
            int(ds, "Type").unwrap_or(-1),
            int(ds, "DataType").unwrap_or(-1),
            int(ds, "BaseId").unwrap_or(0),
            real(ds, "Magnitude").unwrap_or(1.0),
        );
        let Ok(encoding) = encoding else {
            continue;
        };
        let encoding = encoding.with_logical_type(logical);
        let dictionary = int(ds, "StorageFileID").and_then(file_range);
        let mut parts = parts_of.remove(&cs_id).unwrap_or_default();
        parts.sort_by_key(|(order, _, _)| *order);
        let parts: Option<Vec<(Range<usize>, Range<usize>)>> = parts
            .into_iter()
            .map(|(_, idf, meta)| Some((file_range(idf)?, file_range(meta)?)))
            .collect();
        let Some(parts) = parts else {
            continue;
        };
        let tkey = table_name.to_lowercase();
        table_rows.insert(tkey.clone(), rows_of_table.get(&table_id).copied().unwrap_or(0));
        let id = COLUMNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        ids.extend(int(c, "ID").map(|c| (c, id)));
        out.insert(
            (tkey, name.to_lowercase()),
            ColumnLoc {
                id,
                parts,
                dictionary,
                head: Arc::default(),
                encoding,
            },
        );
    }
    let names = names::names(&tables, &columns, &out, &table_rows);
    // (a backup without them, or that says them another way, has its keys matched)
    let rows = |name: &str| load(name).unwrap_or_default();
    let told = joins::Told {
        models: &rows("Model"),
        relationships: &rows("Relationship"),
        storages: &rows("RelationshipStorage"),
        indexes: &rows("RelationshipIndexStorage"),
        columns: &columns,
    };
    let joins = told.joins(&ids, |cs| match parts_of.get(&cs)?.as_slice() {
        [(_, idf, meta)] => Some((file_range(*idf)?, file_range(*meta)?)),
        _ => None,
    });
    Ok((out, table_rows, names, joins))
}

/// A column a write or a refresh has put away already, read back when an expression first asks for it.
pub(crate) struct LateColumn {
    from: Put,
    data: OnceLock<Result<Arc<ColData>, Miss>>,
}

/// Where the rows of a [`LateColumn`] are.
enum Put {
    /// Among the encoded columns of a table, by its name.
    Encoded(Arc<bicraft_pbix::structural::EncodedTable>, String),
    /// As the data file of a project has them.
    Kept(bicraft_data::store::StoredColumn),
}

impl LateColumn {
    pub fn new(from: Arc<bicraft_pbix::structural::EncodedTable>, name: String) -> Self {
        LateColumn {
            from: Put::Encoded(from, name),
            data: OnceLock::new(),
        }
    }

    pub fn of_kept(column: bicraft_data::store::StoredColumn) -> Self {
        LateColumn {
            from: Put::Kept(column),
            data: OnceLock::new(),
        }
    }

    pub fn data(&self) -> Result<Arc<ColData>, Miss> {
        let error = |e: String| Miss::Error(format!("cannot read an encoded column: {e}"));
        let read = || match &self.from {
            Put::Encoded(from, name) => {
                let values = from
                    .column(name)
                    .ok_or_else(|| error(format!("no column `{name}`")))?
                    .map_err(|e| error(e.to_string()))?;
                ColData::of_coded(&values).map(Arc::new)
            }
            Put::Kept(column) => {
                let rows = column.rows().map_err(|e| error(e.to_string()))?;
                ColData::of_coded(&rows).map(Arc::new)
            }
        };
        self.data.once(read).clone()
    }
}

/// How many rows each row of a table stands for, the source having sent its different rows and their number.
pub(crate) struct Repeats {
    /// Where the rows of each start, then how many there are.
    starts: Vec<usize>,
}

impl Repeats {
    /// Each count of `counts`, at least one; `None`: more than `most` rows in all.
    pub fn of(counts: impl Iterator<Item = usize>, most: usize) -> Option<Self> {
        let mut starts = vec![0usize];
        let mut end = 0usize;
        for n in counts {
            end = end.checked_add(n.max(1)).filter(|end| *end <= most)?;
            starts.push(end);
        }
        Some(Repeats { starts })
    }

    pub fn rows(&self) -> usize {
        self.starts.last().copied().unwrap_or(0)
    }

    /// Writes to `out` what `code` gives each row from row `from` on (the row it stands for, whether it is the first).
    fn read(&self, from: usize, out: &mut [u32], code: impl Fn(usize, bool) -> u32) {
        // the last start at or before `from`
        let mut at = self.starts.partition_point(|s| *s <= from).saturating_sub(1);
        let mut row = from;
        let mut rest = out;
        while !rest.is_empty() {
            let (Some(start), Some(end)) = (self.starts.get(at), self.starts.get(at.saturating_add(1)))
            else {
                return;
            };
            let n = end.saturating_sub(row).min(rest.len());
            let (now, later) = rest.split_at_mut(n);
            now.fill(code(at, false));
            if row == *start
                && let Some(first) = now.first_mut()
            {
                *first = code(at, true);
            }
            (rest, row, at) = (later, *end, at.saturating_add(1));
        }
    }
}

impl ColData {
    /// The column with each row as many times as `by` says; `once`: blank but the first time.
    pub fn repeated(&self, by: &Repeats, once: bool) -> ColData {
        let read = |from: usize, out: &mut [u32]| {
            by.read(from, out, |row, first| match once && !first {
                true => 0,
                false => self.codes.get(row).unwrap_or(0),
            });
        };
        let codes = Codes::packed_by(by.rows(), self.values.len(), read).unwrap_or_else(|| {
            let mut codes = vec![0; by.rows()];
            read(0, &mut codes);
            Codes::Plain(codes)
        });
        ColData {
            codes,
            values: self.values.clone(),
            derived: Derived::default(),
        }
    }
}

/// A table loaded from literal partitions.
#[derive(Debug)]
pub(crate) struct LiteralTable {
    pub rows: usize,
    /// Lower-cased column name → data.
    pub columns: HashMap<String, Arc<ColData>>,
    /// Those an import read, made ready when a question first reads them, by lower-cased name.
    pub waiting: HashMap<String, Arc<WaitingColumn>>,
    /// The background makes them ready.
    pub readied: std::sync::atomic::AtomicBool,
    /// Its bytes against the memory limit, once a session keeps it ([`LiteralTable::keep_in`]).
    held: OnceLock<bicraft_mem::Reservation>,
}

impl LiteralTable {
    pub fn of(rows: usize, columns: HashMap<String, Arc<ColData>>) -> Self {
        LiteralTable {
            rows,
            columns,
            waiting: HashMap::new(),
            readied: std::sync::atomic::AtomicBool::new(false),
            held: OnceLock::new(),
        }
    }

    /// The column of lower-cased name `name`, made ready if it waits.
    pub fn column(&self, name: &str) -> Option<Result<Arc<ColData>, Miss>> {
        match self.columns.get(name) {
            Some(c) => Some(Ok(Arc::clone(c))),
            None => self.waiting.get(name).map(|c| c.data()),
        }
    }

    /// Its columns that are ready.
    pub fn ready(&self) -> impl Iterator<Item = &Arc<ColData>> {
        let waiting = self.waiting.values().filter_map(|c| c.ready());
        self.columns.values().chain(waiting)
    }

    /// The table of columns that are held elsewhere, and counted there.
    pub fn shared(
        rows: usize,
        waiting: HashMap<String, Arc<WaitingColumn>>,
        pool: &'static bicraft_mem::Pool,
    ) -> Self {
        let table = LiteralTable {
            waiting,
            ..Self::of(rows, HashMap::new())
        };
        table.held.once(|| pool.empty(bicraft_mem::Class::Kept));
        table
    }

    /// The same table, every column ready.
    pub fn whole(&self) -> Result<LiteralTable, Miss> {
        let mut columns = self.columns.clone();
        for (name, c) in &self.waiting {
            columns.insert(name.clone(), c.data()?);
        }
        Ok(LiteralTable::of(self.rows, columns))
    }

    /// Bytes counted against the memory limit.
    pub fn held_bytes(&self) -> usize {
        self.held.get().map_or(0, bicraft_mem::Reservation::bytes)
    }

    /// Counts what its columns hold in `pool` as long as it is kept: whatever is asked for after it has the
    /// rest. It is there already, and is not refused here ([`load_columns`] is, while its rows come).
    pub fn keep_in(&self, pool: &'static bicraft_mem::Pool, class: bicraft_mem::Class) {
        if pool.limit().is_some() {
            let bytes = self.columns.values().map(|c| super::memory::base_bytes(c));
            let bytes = bytes.chain(self.waiting.values().map(|c| c.bytes()));
            let bytes = bytes.fold(0, usize::saturating_add);
            self.held.once(|| {
                let mut held = pool.empty(class);
                held.set(bytes);
                held
            });
        }
    }
}

/// Fingerprint of what [`load_literal`] reads, to know when to reload.
pub(crate) fn literal_key(t: &Table) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    t.name.hash(&mut h);
    for p in &t.partitions {
        p.source_type.hash(&mut h);
        p.expression.hash(&mut h);
    }
    for c in &t.columns {
        c.name.hash(&mut h);
        c.source_column.hash(&mut h);
        c.expression.hash(&mut h);
        std::mem::discriminant(&c.data_type).hash(&mut h);
    }
    h.finish()
}

/// Loads a table from its partitions, all concatenated: M queries through bicraft's Power Query
/// evaluator (the model's culture and shared queries; files only under `root`), DAX literal
/// tables. Text comes out as Analysis Services stores it (`crate::datasrc::stored_values`).
/// `trace` records what the queries read.
pub(crate) fn load_literal(
    t: &Table,
    model: &SemanticModel,
    from: &Sources<'_>,
) -> Result<LiteralTable, Miss> {
    load_columns(t, model, None, from)
}

/// How the partitions of a table are read.
#[derive(Clone, Copy)]
pub(crate) struct Sources<'a> {
    pub privacy: &'a crate::source_settings::UserPrivacy,
    pub root: Option<&'a Path>,
    pub max_rows: usize,
    pub trace: Option<&'a bicraft_data::stamp::Trace>,
    /// The memory limit the rows are held against.
    pub pool: &'static bicraft_mem::Pool,
}

/// [`load_literal`] keeping the column `only` when one is named: the others are read, with their
/// errors, and dropped chunk by chunk.
pub(crate) fn load_columns(
    t: &Table,
    model: &SemanticModel,
    only: Option<&str>,
    from: &Sources<'_>,
) -> Result<LiteralTable, Miss> {
    let Sources {
        privacy,
        root,
        max_rows,
        trace,
        pool,
    } = *from;
    if t.partitions.is_empty() {
        return Err(Miss::Unavailable(format!(
            "table '{}' has no partition to load",
            t.name
        )));
    }
    let limits = bicraft_data::Limits {
        max_rows,
        ..bicraft_data::Limits::default()
    };
    let mut merged: crate::pbix_struct::Cols = Vec::new();
    let mut rows = 0usize;
    let mut imported = false;
    // the partitions read so far, against the memory limit
    let mut counted = Loading::to_be_asked(pool);
    for p in &t.partitions {
        let expr = p.expression.as_deref().unwrap_or_default();
        imported |= p.source_type.eq_ignore_ascii_case("m");
        let mut opts = crate::datasrc::source_options(Some(model), privacy, &t.name, expr, root, limits);
        opts.trace = trace.cloned();
        opts.currencies = crate::datasrc::currencies(&t.columns);
        let loading = Loading::to_be_asked(pool);
        let more = load_rows(p, &t.columns, only, &opts, &mut merged, loading).map_err(|e| {
            let text = crate::datasrc::describe(&e, root);
            match e {
                bicraft_data::Error::UnsupportedSource(_) | bicraft_data::Error::ExternalSource(_) => {
                    Miss::Unavailable(format!("table '{}': {text}", t.name))
                }
                _ => Miss::Error(format!("table '{}': {text}", t.name)),
            }
        })?;
        rows = rows
            .checked_add(more)
            .filter(|r| *r <= max_rows)
            .ok_or_else(|| Miss::Error(format!("table '{}' has more than {max_rows} rows", t.name)))?;
        counted
            .holds(&merged)
            .map_err(|e| Miss::Error(format!("table '{}': {e}", t.name)))?;
    }
    literal_table(model, imported, rows, merged).map_err(|e| match e {
        Miss::Error(why) => Miss::Error(format!("table '{}': {why}", t.name)),
        e => e,
    })
}

/// The table of the rows an import read ([`crate::read_rows`]), its columns as loading it gives them once a
/// question reads them ([`WaitingColumn`]).
pub(crate) fn read_table(model: &SemanticModel, read: crate::read_rows::Read) -> Result<LiteralTable, Miss> {
    let rows = read.rows;
    let storage = crate::datasrc::text_storage(model, true);
    let mut table = LiteralTable::of(rows, HashMap::new());
    for (name, column) in read.into_columns() {
        if column.len() != rows {
            return Err(Miss::Error(format!("partitions disagree on column '{name}'")));
        }
        let waiting = Arc::new(WaitingColumn::new(column, storage));
        table.waiting.insert(name.to_lowercase(), waiting);
    }
    Ok(table)
}

/// One column of the rows an import read, as loading its table gives it.
pub(crate) fn imported_column(
    model: &SemanticModel,
    column: bicraft_vertipaq::CodedColumn,
) -> Result<ColData, Miss> {
    let column = column.canonicalize(&crate::datasrc::text_storage(model, true));
    ColData::of_loaded(column.map_err(|e| Miss::Error(e.to_string()))?)
}

/// `rows` rows as the evaluator reads them; `imported`: they come from a query.
fn literal_table(
    model: &SemanticModel,
    imported: bool,
    rows: usize,
    merged: crate::pbix_struct::Cols,
) -> Result<LiteralTable, Miss> {
    let storage = crate::datasrc::text_storage(model, imported);
    let (mut names, mut given) = (Vec::new(), Vec::new());
    for (name, values) in merged {
        if values.len() != rows {
            return Err(Miss::Error(format!("partitions disagree on column '{name}'")));
        }
        names.push(name.to_lowercase());
        given.push(std::sync::Mutex::new(Some(values)));
    }
    let made = bicraft_scan::pool::map(given.len(), |i| {
        let mut values = given.get(i)?.lock().unwrap_or_else(PoisonError::into_inner);
        let values = values.take()?.canonicalize(&storage);
        let values = values.map_err(|e| Miss::Error(e.to_string()));
        Some(values.and_then(ColData::of_loaded).map(Arc::new))
    });
    let failed = || Miss::Error("a column could not be stored".into());
    let mut columns = HashMap::new();
    for (name, data) in names.into_iter().zip(made.ok_or_else(failed)?) {
        columns.insert(name, data.ok_or_else(failed)??);
    }
    Ok(LiteralTable::of(rows, columns))
}

/// Adds the rows of the partition `p`, mapped onto `columns` (then the one named `only`), to `all`,
/// and gives their count: what
/// [`bicraft_data::load_partition_opts`] loads, its errors included. A query a fast path streams is
/// taken chunk by chunk, never as a value per cell.
fn load_rows(
    p: &bicraft_model::Partition,
    columns: &[bicraft_model::Column],
    only: Option<&str>,
    opts: &bicraft_data::SourceOptions,
    all: &mut crate::pbix_struct::Cols,
    mut loading: Loading,
) -> Result<usize, bicraft_data::Error> {
    use bicraft_data::m::Chunked;
    use bicraft_data::{Chunk, Error};
    let pool = loading.pool();
    // rows already mapped onto the columns
    let add = |chunk: Chunk, all: &mut crate::pbix_struct::GrowingCols| -> Result<usize, Error> {
        let rows = chunk.row_count();
        let values = chunk
            .into_columns()
            .into_iter()
            .filter(|c| only.is_none_or(|n| c.name.same_name(n)))
            .map(|c| (c.name, c.values));
        crate::pbix_struct::append_values(all, values.collect(), pool).map_err(Error::LimitExceeded)?;
        Ok(rows)
    };
    let mapped = |chunk: Chunk, all: &mut crate::pbix_struct::GrowingCols| {
        add(bicraft_data::conform_chunk(chunk, columns)?, all)
    };
    let numbered = |own: crate::pbix_struct::GrowingCols| {
        crate::pbix_struct::finished(own, pool).map_err(Error::LimitExceeded)
    };
    let mut own: crate::pbix_struct::GrowingCols = Vec::new();
    if let Some(expr) = p.expression.as_deref()
        && p.source_type.eq_ignore_ascii_case("m")
    {
        // a chunk that does not fit the columns: the rows are then loaded whole, for the error
        // that names the first of them
        let mut rows = Ok(0usize);
        // no memory for them: nothing more is read
        let mut short: Option<String> = None;
        let mut sink = |chunk: Chunk| {
            let read = chunk.read();
            if let Ok(n) = &mut rows {
                match mapped(chunk, &mut own) {
                    Ok(more) => {
                        *n = n.saturating_add(more);
                        loading.grown(*n, &own, read).map_err(|why| {
                            short = Some(why.clone());
                            Error::LimitExceeded(why)
                        })?;
                    }
                    Err(e) => rows = Err(e),
                }
            }
            Ok(())
        };
        let made = bicraft_data::m::load_m_chunks(expr, opts, &mut sink);
        if let Some(why) = short {
            return Err(Error::LimitExceeded(why));
        }
        match made? {
            Chunked::Streamed { columns, rows: 0 } => rows = mapped(columns.into(), &mut own),
            Chunked::Streamed { .. } => {}
            Chunked::Whole(chunk) => {
                own.clear();
                rows = mapped(chunk, &mut own);
            }
        }
        if let Ok(rows) = rows {
            return join(all, numbered(own)?).map(|()| rows);
        }
        own.clear();
    }
    let read = bicraft_data::load_partition_opts(p, columns, opts)?;
    let rows = add(read.into(), &mut own)?;
    join(all, numbered(own)?).map(|()| rows)
}

/// Adds a partition's columns after those of the partitions before it.
fn join(
    all: &mut crate::pbix_struct::Cols,
    more: crate::pbix_struct::Cols,
) -> Result<(), bicraft_data::Error> {
    for (name, values) in more {
        match all.iter_mut().find(|(n, _)| *n == name) {
            Some((_, held)) => held
                .append(&values)
                .map_err(|e| bicraft_data::Error::LimitExceeded(e.to_string()))?,
            None => all.push((name, values)),
        }
    }
    Ok(())
}

/// A table of `model` by name (exact, then case-insensitive).
pub(crate) fn model_table<'m>(model: &'m SemanticModel, name: &str) -> Option<&'m Table> {
    model
        .tables
        .iter()
        .find(|t| t.name == name)
        .or_else(|| model.tables.iter().find(|t| t.name.same_name(name)))
}

/// The table of `model` whose name is `lower` in lower case, as what is kept of a table is keyed: of the letters,
/// [`model_table`] takes only those of ASCII for one in both cases.
pub(crate) fn keyed_table<'m>(model: &'m SemanticModel, lower: &str) -> Option<&'m Table> {
    match lower.is_ascii() {
        true => model_table(model, lower),
        false => model.tables.iter().find(|t| t.name.to_lowercase() == lower),
    }
}

thread_local! {
    /// Whether the evaluation on this thread asks whether the part is right before it answers ([`Settling`]).
    static SETTLING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// While it is held, the values of a column are read on this thread without waiting until the whole part was checked: for an
/// evaluation that waits for it once, before it gives its answer ([`VertipaqStore::part_settled`]).
pub(crate) struct Settling(bool);

impl Settling {
    pub fn begin() -> Settling {
        Settling(SETTLING.replace(true))
    }
}

impl Drop for Settling {
    fn drop(&mut self) {
        SETTLING.set(self.0);
    }
}

/// Runs `f` on the backup's bytes at `r`: in memory, decompressed from there, or read from the
/// temporary file. Nothing is given before a part left in the package file was checked, unless that is asked at the
/// end ([`Settling`]).
fn read_backing<R>(
    abf: &std::sync::RwLock<Backing>,
    r: &Range<usize>,
    f: impl FnOnce(std::borrow::Cow<'_, [u8]>) -> Result<R, Miss>,
) -> Result<R, Miss> {
    let file = match &*abf.read().unwrap_or_else(std::sync::PoisonError::into_inner) {
        Backing::Compressed(ranged, Some(file)) => Some((Arc::clone(ranged), file.clone())),
        _ => None,
    };
    read_unsettled(abf, r, |b| {
        if let Some((ranged, file)) = file.as_ref().filter(|_| !SETTLING.get()) {
            file.answerable(ranged.said_right()).map_err(Miss::Error)?;
        }
        f(b)
    })
}

/// [`read_backing`] while a part left in the package file may still be read to check it: for what
/// is shown before any value. `f` runs outside the lock: the loop it may start would hold up a spill that waits for
/// the lock, which holds up the tasks that read a segment, whose workers the loop may wait for (G863).
fn read_unsettled<R>(
    abf: &std::sync::RwLock<Backing>,
    r: &Range<usize>,
    f: impl FnOnce(std::borrow::Cow<'_, [u8]>) -> Result<R, Miss>,
) -> Result<R, Miss> {
    use std::borrow::Cow;
    let outside = || Miss::Error("column file outside the backup".into());
    let backing = abf
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    let file = match backing {
        Backing::Memory(b) => return f(Cow::Borrowed(b.get(r.clone()).ok_or_else(outside)?)),
        Backing::File(file) => file,
        Backing::Compressed(ranged, file) => {
            if r.start > r.end || r.end > ranged.len() {
                return Err(outside());
            }
            if let Ok(bytes) = ranged.read(r.clone()) {
                return f(Cow::Owned(bytes));
            }
            // blocks the fast decoder does not vouch for: the whole backup, by the reference one
            let whole = ranged.whole().map_err(|e| Miss::Error(e.to_string()))?;
            file.map_or(Ok(()), |f| f.settled()).map_err(Miss::Error)?;
            let answer = f(Cow::Borrowed(whole.get(r.clone()).ok_or_else(outside)?));
            *abf.write().unwrap_or_else(std::sync::PoisonError::into_inner) =
                Backing::Memory(Arc::new(whole));
            return answer;
        }
    };
    if r.start > r.end || r.end > file.len {
        return Err(outside());
    }
    let mut buf: Vec<u8> = Vec::new();
    buf.try_reserve_exact(r.end - r.start)
        .map_err(|_| Miss::Error("not enough memory to read a column".into()))?;
    buf.resize(r.end - r.start, 0);
    file.read_at(r.start as u64, &mut buf)
        .map_err(|e| Miss::Error(format!("cannot read the backup's temporary file: {e}")))?;
    f(Cow::Owned(buf))
}

/// [`read_unsettled`] of each of `ranges`, short ones: in a compressed backup, what leads from them to the blocks
/// before is followed once ([`bicraft_xpress9::RangedDataModel::read_each`]).
fn read_each_unsettled(abf: &std::sync::RwLock<Backing>, ranges: &[Range<usize>]) -> Option<Vec<Vec<u8>>> {
    let backing = abf
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone();
    if let Backing::Compressed(ranged, _) = &backing
        && let Ok(all) = ranged.read_each(ranges)
    {
        return Some(all);
    }
    // (another backing, or blocks to decode another way: which says what is wrong)
    let one = |r: &Range<usize>| read_unsettled(abf, r, |b| Ok(b.into_owned())).ok();
    ranges.iter().map(one).collect()
}

/// A column's values in code order (code 0 blank), the code of each data id, whether some row is
/// blank, and the values as an affine function of the ids ([`Codes::Packed`]).
type CodesOf = (Values, bicraft_scan::IdTable, bool, Option<(i64, i64)>);

/// The code of each data id: those of `distinct` are numbered from 1 in that order, and `blank`
/// (given an id's code and itself) says which hold a blank, whose code is 0.
fn lut_of(
    distinct: &[u32],
    blank: impl Fn(usize, u32) -> bool + Sync,
) -> Result<bicraft_scan::IdTable, Miss> {
    if u32::try_from(distinct.len()).is_err() {
        return Err(Miss::Error("too many distinct values".into()));
    }
    // blank ids (and values that decode to blank) all use code 0
    Ok(bicraft_scan::IdTable::new(distinct, |k, id| {
        let code = k.saturating_add(1);
        match u32::try_from(code) {
            Ok(c) if !blank(code, id) => c,
            _ => 0,
        }
    }))
}

/// [`codes_of`] of a column whose values are whole numbers or fixed decimals on a line over its ids
/// ([`bicraft_vertipaq::IdDecoder::linear`]): computed, neither decoded one by one nor compared.
/// `None`: another column.
fn linear_codes(distinct: &[u32], encoding: ColumnEncoding) -> Result<Option<CodesOf>, Miss> {
    let present = || {
        distinct
            .iter()
            .filter(|id| **id != bicraft_vertipaq::NULL_DATA_ID)
    };
    let (Some(lo), Some(hi)) = (present().min(), present().max()) else {
        return Ok(None);
    };
    let decoder = bicraft_vertipaq::IdDecoder::new(encoding).ok();
    let Some((a, b)) = decoder.and_then(|d| d.linear(*lo..=*hi)) else {
        return Ok(None);
    };
    let decimal = encoding.logical_type == Some(LogicalType::Decimal);
    let value = |id: &u32| match (*id, a.saturating_add(b.saturating_mul(i64::from(*id)))) {
        (bicraft_vertipaq::NULL_DATA_ID, _) => CellValue::Null,
        (_, x) if decimal => CellValue::Decimal(x),
        (_, x) => CellValue::Int(x),
    };
    let mut values = Vec::with_capacity(distinct.len().saturating_add(1));
    values.push(CellValue::Null);
    values.extend(distinct.iter().map(value));
    let lut = lut_of(distinct, |_, id| id == bicraft_vertipaq::NULL_DATA_ID)?;
    let blank = distinct.contains(&bicraft_vertipaq::NULL_DATA_ID);
    Ok(Some((Values::from(values), lut, blank, Some((a, b)))))
}

/// The values and codes of a column from its distinct data ids in first-seen order, its values
/// decoded now.
fn codes_of(
    distinct: &[u32],
    dictionary: Option<bicraft_vertipaq::Dictionary>,
    encoding: ColumnEncoding,
) -> Result<CodesOf, Miss> {
    let decoded =
        distinct_ids_to_values(distinct, dictionary, encoding).map_err(|e| Miss::Error(e.to_string()))?;
    let mut values = Vec::with_capacity(decoded.len().saturating_add(1));
    values.push(CellValue::Null);
    values.extend(decoded);
    let values = Values::from(values);
    let lut = lut_of(distinct, |code, _| values.is_blank(code))?;
    let blank = distinct.iter().any(|id| lut.code(*id) == 0);
    // (a value of the dictionary that is a blank is no number)
    let numbers = (1usize..)
        .zip(distinct)
        .all(|(code, id)| *id < bicraft_vertipaq::FIRST_DATA_ID || !values.is_blank(code));
    let affine = if numbers {
        affine_values(&values, &lut)
    } else {
        None
    };
    Ok((values, lut, blank, affine))
}

/// How a streamed decompression runs under `pool`'s limit (lot 5), with the bytes of its buffers:
/// `Some((threads, piece))` for the parallel decoder (the defaults without a limit; under one, as
/// many threads as fit in half of what is left, with 1 MiB pieces when 8 MiB do not fit), `None`
/// for the lean reference decoder when not even one thread's buffers fit.
fn stream_plan(pool: &bicraft_mem::Pool) -> (Option<(usize, usize)>, usize) {
    let piece = bicraft_xpress9::STREAM_PIECE;
    let Some(limit) = pool.limit() else {
        return (Some((0, piece)), 0);
    };
    let room = limit.saturating_sub(pool.stats().used) / 2;
    let auto = bicraft_env::threads::processors();
    for t in (1..=auto).rev() {
        let b = bicraft_xpress9::stream_buffer_bytes(t, piece);
        if b <= room {
            return (Some((t, piece)), b);
        }
    }
    let small = 1 << 20;
    let b = bicraft_xpress9::stream_buffer_bytes(1, small);
    if b <= room {
        return (Some((1, small)), b);
    }
    (None, bicraft_xpress9::LEAN_BUFFER_BYTES)
}

#[cfg(test)]
mod coded_tests {
    use super::*;
    use bicraft_model::DataType;
    use bicraft_vertipaq::system::TextStorage;

    /// What reads a file of the backup runs outside its lock: a loop there would keep a spill waiting, and the
    /// spill the readers after it.
    #[test]
    fn a_file_of_the_backup_is_read_outside_its_lock() {
        let abf = std::sync::RwLock::new(Backing::Memory(Arc::new(vec![1, 2, 3, 4])));
        let read = read_unsettled(&abf, &(1..3), |b| Ok((b.to_vec(), abf.try_write().is_ok())));
        assert_eq!(read, Ok((vec![2, 3], true)));
    }

    /// A column of numbers on a line gets the codes and values its ids decode to, blanks among them.
    #[test]
    fn numbers_too_far_apart_for_their_line_are_not_read_by_it() {
        // (the line is `a + b * id`: `b * 3` holds in 64 bits, `b * 4` does not)
        let far = 1_234_567_890_123_456_781;
        let values = Values::from(vec![CellValue::Null, CellValue::Int(-far), CellValue::Int(far)]);
        let lut = lut_of(&[3, 4], |_, _| false).unwrap();
        assert_eq!(affine_values(&values, &lut), None);
    }

    #[test]
    fn linear_codes_are_the_decoded_ones() {
        use bicraft_vertipaq::{NULL_DATA_ID, StorageType};
        let ids: Vec<u32> = (0..900u32).map(|i| 3 + i * 619 % 5_000).collect();
        let with_blank = [&ids[..40], &[NULL_DATA_ID], &ids[40..]].concat();
        let encoding = |logical, magnitude| ColumnEncoding {
            kind: EncodingKind::Value,
            storage_type: StorageType::Long,
            base_id: -70,
            magnitude,
            logical_type: Some(logical),
        };
        for (logical, magnitude) in [(LogicalType::Int64, 1.0), (LogicalType::Decimal, 0.01)] {
            let e = encoding(logical, magnitude);
            for ids in [&ids, &with_blank] {
                let made = linear_codes(ids, e).unwrap().unwrap();
                let decoded = codes_of(ids, None, e).unwrap();
                assert_eq!((&made.0, &made.1, made.2), (&decoded.0, &decoded.1, decoded.2));
                assert_eq!(made.3, decoded.3, "on the line");
            }
        }
        let real = encoding(LogicalType::Double, 1.0);
        assert!(linear_codes(&ids, real).unwrap().is_none());
        assert!(
            linear_codes(&[NULL_DATA_ID], encoding(LogicalType::Int64, 1.0))
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn words_cut_by_the_pieces_are_the_words() {
        let bytes: Vec<u8> = (0..200u32).map(|i| (i * 37 % 251) as u8).collect();
        let want: Vec<u64> = bytes
            .chunks(8)
            .map(|w| u64::from_le_bytes(w.try_into().unwrap()))
            .collect();
        for (a, b, c) in [
            (0, 0, 0),
            (8, 16, 160),
            (3, 4, 5),
            (1, 9, 199),
            (63, 64, 65),
            (5, 13, 200),
        ] {
            let cut = [&bytes[..a], &bytes[a..b], &bytes[b..c], &bytes[c..]];
            assert_eq!(words_of(&cut), want, "{a} {b} {c}");
        }
        assert_eq!(words_of(&[&bytes[..11], &bytes[11..15]]), want[..1]);
    }

    /// The distinct ids of random segments (few values and many, sorted, scattered, in runs, at
    /// the ends of the bitmaps' words) are those met row by row, in that order, and each segment
    /// gets its exact range; an id past the statistics is found.
    #[test]
    fn distinct_ids_are_those_the_rows_meet() {
        use bicraft_scan::{Ids, Run, SegData, Segment};
        let mut r = 0x1D5u64;
        let mut next = |n: u32| {
            r = r
                .wrapping_mul(0x5851_F42D_4C95_7F2D)
                .wrapping_add(0x14057B7EF767814F);
            u32::try_from((r >> 33) % u64::from(n.max(1))).unwrap()
        };
        for case in 0..60 {
            let mut segs = Vec::new();
            let mut rows: Vec<u32> = Vec::new();
            let mut ranges = Vec::new();
            for _ in 0..1 + next(7) {
                let n = 1 + next([90, 5_000, 30_000][case % 3]);
                let first = next(200);
                let most = [3, 64, 1_900, 200_000][next(4) as usize];
                let spread = 1 + next(most);
                let ids: Vec<u32> = match next(3) {
                    0 => (0..n).map(|_| first + next(spread)).collect(),
                    1 => (0..n).map(|i| first + i * (spread - 1) / n).collect(),
                    _ => (0..n).map(|i| first + (i / 700 * 13) % spread).collect(),
                };
                let (lo, hi) = (*ids.iter().min().unwrap(), *ids.iter().max().unwrap());
                let data = if next(4) == 0 {
                    let runs = ids.chunk_by(|a, b| a == b).scan(0, |at, run| {
                        let len = u32::try_from(run.len()).unwrap();
                        let start = std::mem::replace(at, *at + len);
                        let (id, packed) = (run[0], false);
                        Some(Run {
                            start,
                            len,
                            id,
                            packed,
                        })
                    });
                    let sub = Ids::Seq { first: 0 };
                    SegData::Rle {
                        runs: runs.collect(),
                        sub,
                    }
                } else {
                    let width = 20u8;
                    let pack = |c: &[u32]| {
                        let ids = c.iter().rev();
                        ids.fold(0u64, |w, id| (w << width) | u64::from(id - lo))
                    };
                    let words = ids.chunks(64 / usize::from(width)).map(pack).collect();
                    SegData::Plain(Ids::Bits {
                        width,
                        base: lo,
                        words,
                    })
                };
                ranges.push((lo, hi));
                rows.extend(&ids);
                // (statistics may be wider than the ids)
                let (min_id, max_id) = (lo.saturating_sub(next(3)), hi + next(100));
                segs.push(Segment {
                    rows: ids.len(),
                    data,
                    min_id,
                    max_id,
                });
            }
            let mut met = std::collections::HashSet::new();
            let want: Vec<u32> = rows.iter().copied().filter(|id| met.insert(*id)).collect();
            assert!(
                first_seen_ids(&mut segs).unwrap() == Some((want, None)),
                "case {case}"
            );
            let exact: Vec<_> = segs.iter().map(|s| (s.min_id, s.max_id)).collect();
            assert_eq!(exact, ranges, "case {case}");
            let highest = ranges.iter().map(|r| r.1).max().unwrap();
            if highest >= 64 {
                for s in &mut segs {
                    s.max_id = highest / 64 * 64 - 1;
                }
                assert!(first_seen_ids(&mut segs).unwrap().is_none(), "case {case}");
            }
        }
    }

    /// G141: a column built from its distinct values and codes is the column built row by row,
    /// where the stored values merge values the coded column keeps apart (an `Int` and a `Real`
    /// of the same number, −0 and +0, whole numbers past 2^53 as doubles, texts canonicalized to
    /// their first spelling) or turn a value blank.
    #[test]
    fn a_column_from_its_codes_is_the_column_from_its_rows() {
        let pool = [
            CellValue::Null,
            CellValue::Int(0),
            CellValue::Int(5),
            CellValue::Real(5.0),
            CellValue::Real(0.0),
            CellValue::Real(-0.0),
            CellValue::Int(9_007_199_254_740_992),
            CellValue::Int(9_007_199_254_740_993),
            CellValue::Decimal(50_000),
            CellValue::Decimal(9_007_199_254_740_992_001),
            CellValue::Decimal(9_007_199_254_740_992_002),
            CellValue::Text("a".into()),
            CellValue::Text("A".into()),
            CellValue::Text("a ".into()),
            CellValue::Text("é".into()),
            CellValue::Text("É".into()),
            CellValue::Bool(true),
        ];
        let storage = TextStorage::for_culture("en-US", true);
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        for round in 0..300 {
            let n = 1 + round % 40;
            let rows: Vec<CellValue> = (0..n)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    pool[(seed % pool.len() as u64) as usize].clone()
                })
                .collect();
            // the stored values: zeros blank (a count's), text canonicalized
            let stored = |mut values: Vec<CellValue>| {
                if round % 2 == 0 {
                    for v in &mut values {
                        if matches!(v, CellValue::Int(0)) || matches!(v, CellValue::Real(x) if *x == 0.0) {
                            *v = CellValue::Null;
                        }
                    }
                }
                storage.canonicalize(&values)
            };
            let by_rows = ColData::from_stored(stored(rows.clone())).unwrap();
            let coded = bicraft_vertipaq::CodedColumn::from_values(rows.clone()).unwrap();
            let by_codes = ColData::from_coded(&coded, stored).unwrap();
            assert_eq!(by_codes.values, by_rows.values, "{rows:?}");
            assert_eq!(by_codes.codes.plain(), by_rows.codes.plain(), "{rows:?}");
            // values of one kind too, which are not compared
            let kind = std::mem::discriminant(&pool[1 + round % (pool.len() - 1)]);
            let one: Vec<CellValue> = rows
                .iter()
                .filter(|v| {
                    round % 3 == 0 || matches!(v, CellValue::Null) || std::mem::discriminant(*v) == kind
                })
                .cloned()
                .collect();
            let coded = bicraft_vertipaq::CodedColumn::from_values(one.clone()).unwrap();
            let (whole, by_rows) = (
                ColData::of_coded(&coded).unwrap(),
                ColData::from_stored(one).unwrap(),
            );
            assert_eq!(
                format!("{:?}", whole.values),
                format!("{:?}", by_rows.values),
                "{coded:?}"
            );
            assert_eq!(whole.codes.plain(), by_rows.codes.plain(), "{coded:?}");
        }
    }

    /// G844: a loaded column of many rows is held compressed, its numbers in eight bytes each, and reads as the
    /// one built row by row: codes, values, blanks, and the numbers by code and by data id.
    #[test]
    fn a_loaded_column_of_many_rows_is_held_compressed_and_reads_the_same() {
        let rows = 5_000i64;
        type Kind = (&'static str, fn(i64) -> CellValue);
        let kinds: [Kind; 6] = [
            ("keys", |i| CellValue::Int(7_000 + 3 * i)),
            ("runs", |i| CellValue::Int(i / 100)),
            ("amounts", |i| match i % 7 {
                0 => CellValue::Null,
                _ => CellValue::Decimal(i * 7_919 % 4_001),
            }),
            ("moments", |i| CellValue::DateTime((i * 31 % 2_003) as f64 / 8.0)),
            ("doubles", |i| CellValue::Real((i * 17 % 1_009) as f64 / 3.0)),
            ("names", |i| CellValue::Text(format!("n{}", i * 13 % 3_001))),
        ];
        for (name, cell) in kinds {
            let cells: Vec<CellValue> = (0..rows).map(cell).collect();
            let coded = bicraft_vertipaq::CodedColumn::from_values(cells.clone()).unwrap();
            let plain = ColData::from_stored(cells).unwrap();
            let few = bicraft_vertipaq::CodedColumn::from_values(vec![cell(1); 10]).unwrap();
            assert!(
                ColData::of_loaded(few).unwrap().codes.col_packed().is_none(),
                "{name}"
            );
            for held in [
                ColData::of_coded(&coded).unwrap(),
                ColData::of_loaded(coded).unwrap(),
            ] {
                let packed = held
                    .codes
                    .col_packed()
                    .unwrap_or_else(|| panic!("{name} is not packed"));
                let segments = packed.bytes() - packed.places() * 4;
                assert!(segments < plain.codes.len() * 2, "{name}: {segments}");
                assert_eq!(held.codes.known_blank(), Some(name == "amounts"));
                assert_eq!(held.values, plain.values, "{name}");
                assert_eq!(held.kinds(), plain.kinds(), "{name}");
                let numbers = |c: &ColData| {
                    let (mut whole, mut real) = (vec![-1i64; 300], vec![-1.0f64; 300]);
                    let read = (c.values.numbers(3, &mut whole), c.values.numbers(3, &mut real));
                    (read, read.0.then_some(whole), read.1.then_some(real))
                };
                // (the few values of the runs are cells in both)
                if name != "names" {
                    assert_eq!(numbers(&held), numbers(&plain), "{name}");
                }
                if let Some(ById::Wholes(all)) = held.values.numbers_by_id() {
                    let id = packed.get_id(50) as usize - 3;
                    let code = held.codes.get(50).unwrap() as usize;
                    let at_id = CellValue::Int(i64::from_le_bytes(all[id]));
                    assert!(name == "amounts" || *held.values.cell(code) == at_id, "{name}");
                }
                assert_eq!(held.codes.plain(), plain.codes.plain(), "{name}");
            }
        }
    }

    /// G236: a table never saved is loaded chunk by chunk into coded columns, and is the one its
    /// partitions loaded whole make: the same columns, or the same error.
    #[test]
    fn an_unsaved_table_loaded_by_chunks_is_the_one_loaded_whole() {
        let dir = crate::tempdir::TempDir::new("store-unsaved");
        // over 64 Ki rows, so that a worksheet's or a file's rows come in several chunks
        let mut csv = String::from("Key,City,Amount,Odd\n");
        for i in 0..70_000 {
            let odd = if i == 69_000 {
                "x".to_string()
            } else {
                i.to_string()
            };
            csv.push_str(&format!(
                "{i},{} {},{}.5,{odd}\n",
                ["Lyon", "LYON", "Nice "][i % 3],
                i % 50,
                i % 7
            ));
        }
        std::fs::write(dir.join("rows.csv"), csv).unwrap();
        let read = |types: &str| {
            format!(
                "let Source = Csv.Document(File.Contents(\"rows.csv\"), [Delimiter = \",\", Encoding = 65001]), \
                 Headers = Table.PromoteHeaders(Source), Typed = Table.TransformColumnTypes(Headers, \
                 {{{{\"Key\", Int64.Type}}, {{\"Amount\", type number}}{types}}}) in Typed"
            )
        };
        let partition = |kind: &str, m: &str| bicraft_model::Partition {
            name: "p".into(),
            source_type: kind.into(),
            expression: Some(m.into()),
            ..Default::default()
        };
        let column = |name: &str, data_type: DataType| bicraft_model::Column {
            name: name.into(),
            data_type,
            ..Default::default()
        };
        let text = [column("Key", DataType::Int64), column("City", DataType::String)];
        // the text of row 69,001 is no number; the one of an amount in the first chunk no integer
        let fails = [column("Odd", DataType::Int64), column("Amount", DataType::Int64)];
        let renamed = [bicraft_model::Column {
            source_column: Some("Value".into()),
            ..column("Key", DataType::Int64)
        }];
        let computed = [bicraft_model::Column {
            expression: Some("1".into()),
            ..column("One", DataType::Int64)
        }];
        let missing = [column("Key", DataType::Int64), column("None", DataType::String)];
        // a binary column of the query is left out of the load: the model's is blank, of the same rows
        let bytes = [column("Raw", DataType::Binary), column("Key", DataType::Int64)];
        let raw = read("").replace(
            " in Typed",
            ", Raw = Table.AddColumn(Typed, \"Raw\", each #binary({1, 2}), type binary) in Raw",
        );
        let literal = "#table(type table [Key = Int64.Type, City = text], {{-1, \"lyon 0\"}, {null, null}})";
        let empty = "#table(type table [Key = Int64.Type, City = text], {})";
        let cases: Vec<(Vec<bicraft_model::Partition>, &[bicraft_model::Column], usize)> = vec![
            (vec![partition("m", &read(""))], &text, 1_000_000),
            (
                vec![partition("m", literal), partition("m", &read(""))],
                &text,
                1_000_000,
            ),
            (vec![partition("m", empty)], &text, 10),
            (
                vec![partition("calculated", "DATATABLE(\"Key\", INTEGER, {{1}})")],
                &text[..1],
                10,
            ),
            (vec![partition("calculated", "{1, 2}")], &renamed, 10),
            (vec![partition("m", &read(""))], &computed, 1_000_000),
            (vec![partition("m", &read(""))], &fails, 1_000_000),
            (
                vec![partition("m", &read(", {\"Odd\", Int64.Type}"))],
                &fails[..1],
                1_000_000,
            ),
            (vec![partition("m", &read(""))], &missing, 1_000_000),
            (vec![partition("m", &read(""))], &text, 69_999),
            (vec![partition("m", &raw)], &bytes, 1_000_000),
            (vec![partition("m", literal), partition("m", literal)], &text, 3),
            (vec![partition("m", "Sql.Database(\"a\", \"b\")")], &text, 10),
            (vec![], &text, 10),
        ];
        let model = SemanticModel::default();
        let privacy = crate::source_settings::UserPrivacy::default();
        let mut loaded = 0;
        for (partitions, columns, max_rows) in cases {
            let t = Table {
                name: "T".into(),
                columns: columns.to_vec(),
                partitions,
                ..Default::default()
            };
            let show = |r: Result<LiteralTable, Miss>| {
                r.map(|t| {
                    let mut columns: Vec<_> = t.columns.into_iter().collect();
                    columns.sort_by(|a, b| a.0.cmp(&b.0));
                    // (the values, whichever way they are held)
                    let of = |(n, c): (String, Arc<ColData>)| {
                        let values: Vec<CellValue> = c.values.cells().map(|v| v.into_owned()).collect();
                        (n, values, c.codes.plain().to_vec())
                    };
                    (t.rows, columns.into_iter().map(of).collect::<Vec<_>>())
                })
            };
            let from = Sources {
                privacy: &privacy,
                root: Some(&dir),
                max_rows,
                trace: None,
                pool: bicraft_mem::global(),
            };
            let got = show(load_literal(&t, &model, &from));
            let want = show(loaded_whole(&t, &model, &privacy, Some(&dir), max_rows));
            loaded += usize::from(got.is_ok());
            // one column alone is the table's
            let one = show(load_columns(&t, &model, Some("KEY"), &from));
            let of_all = want.clone().map(|(n, mut all)| {
                all.retain(|c| c.0 == "key");
                (n, all)
            });
            assert!(format!("{one:?}") == format!("{of_all:?}"), "{one:.300?}");
            let brief: String = format!("{:?} {want:.200?}", t.partitions)
                .chars()
                .take(900)
                .collect();
            assert!(format!("{got:?}") == format!("{want:?}"), "{got:.300?}\n{brief}");
        }
        assert_eq!(loaded, 8);
    }

    /// The table of its partitions' rows, one value per cell.
    fn loaded_whole(
        t: &Table,
        model: &SemanticModel,
        privacy: &crate::source_settings::UserPrivacy,
        root: Option<&Path>,
        max_rows: usize,
    ) -> Result<LiteralTable, Miss> {
        let limits = bicraft_data::Limits {
            max_rows,
            ..bicraft_data::Limits::default()
        };
        if t.partitions.is_empty() {
            let from = Sources {
                privacy,
                root,
                max_rows,
                trace: None,
                pool: bicraft_mem::global(),
            };
            return load_literal(t, model, &from);
        }
        let mut merged: Vec<(String, Vec<CellValue>)> = Vec::new();
        let mut rows = 0;
        for p in &t.partitions {
            let expr = p.expression.as_deref().unwrap();
            let opts = crate::datasrc::source_options(Some(model), privacy, &t.name, expr, root, limits);
            let data = bicraft_data::load_partition_opts(p, &t.columns, &opts).map_err(|e| {
                let text = format!("table 'T': {}", crate::datasrc::describe(&e, root));
                match e {
                    bicraft_data::Error::UnsupportedSource(_) | bicraft_data::Error::ExternalSource(_) => {
                        Miss::Unavailable(text)
                    }
                    _ => Miss::Error(text),
                }
            })?;
            rows += data.row_count();
            if rows > max_rows {
                return Err(Miss::Error(format!("table 'T' has more than {max_rows} rows")));
            }
            for c in data.into_columns() {
                match merged.iter_mut().find(|(n, _)| *n == c.name) {
                    Some((_, values)) => values.extend(c.values),
                    None => merged.push((c.name, c.values)),
                }
            }
        }
        let imported = t.partitions[0].source_type == "m";
        let mut columns = HashMap::new();
        for (name, values) in merged {
            let values = crate::datasrc::stored_values(model, imported, &values);
            columns.insert(name.to_lowercase(), Arc::new(ColData::from_stored(values)?));
        }
        Ok(LiteralTable::of(rows, columns))
    }

    /// G236: a compressed column whose dictionary is given for its rows holds exactly them, and
    /// the "one" side check says the same of both; a column with a blank or repeated row never is.
    #[test]
    fn a_dictionary_given_for_the_rows_is_the_rows() {
        use crate::relationship_set::check_unique;
        let keys = crate::datasrc::member_keys(None);
        let mut seed = 0x9E37_79B9_7F4A_7C15_u64;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as usize
        };
        let (mut given, mut read) = (0, 0);
        for round in 0..2_000 {
            let pool = 1 + next(60);
            let rows: Vec<CellValue> = (0..next(9))
                .map(|_| match (round % 3, next(pool)) {
                    (0, k) => CellValue::Int(k as i64 * 7),
                    (_, 0) => CellValue::Null,
                    // `a…` and `A…`: apart in the dictionary, one key of a relationship
                    (1, k) => CellValue::Text(format!("{}{}", if k % 2 == 0 { "a" } else { "A" }, k / 2)),
                    (_, k) => CellValue::Decimal(k as i64),
                })
                .collect();
            let plain = ColData::from_stored(rows.clone()).unwrap();
            assert!(plain.all_distinct().is_none());
            let packed = ColData {
                codes: Codes::pack(&plain, 3),
                values: plain.values.clone(),
                derived: Derived::default(),
            };
            match packed.all_distinct() {
                Some(values) => {
                    assert_eq!(values, rows, "{rows:?}");
                    assert_eq!(check_unique(values, &keys), check_unique(&rows, &keys));
                    given += 1;
                }
                None => {
                    assert!(plain.values.len() <= rows.len(), "{rows:?}");
                    read += 1;
                }
            }
        }
        assert!(given > 300 && read > 300, "{given} given, {read} read");
    }
}
