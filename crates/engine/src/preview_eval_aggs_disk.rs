//! Report-derived aggregations kept between sessions (`docs/storage-engine.md`, "Kept between
//! sessions"): the aggregations built for one fact are written to one file of a per-user cache
//! folder, named by the identity of the data (the `DataModel` part's size and CRC-32, or the
//! project's data files), the model's structure (tables, columns, relationships: not its
//! measures) and language, the fact and this build of BIcraft; a later session over the same data and
//! structure reads them back instead of building them again.
//!
//! The file is ours and written whole (to a temporary name, then renamed); it is read as hostile
//! input all the same: every count is checked against the bytes left before anything is
//! allocated, every column must exist in the model with the dictionary size it was built with,
//! the finest aggregation's rows must add up to the fact's, and a CRC-32 of the whole file must
//! match. Any mismatch drops the file's content (the aggregations are then built again).

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::super::super::super::store::ColData;
use super::super::super::ColId;
use super::{AggTable, DistAgg, Grain, GrainSet, ReuseKey, SumVals, Sums, ValAgg, ValHist};

/// The file's first bytes.
const MAGIC: &[u8; 8] = b"BCAGGS\x00\x02";
/// Most bytes of the cache folder; the least recently used files go first beyond it.
const DEFAULT_MAX_BYTES: u64 = 8 << 30;

thread_local! {
    /// Tests: the cache folder for this thread (`None`: none, the default under `cfg(test)`).
    static TEST_DIR: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
thread_local! {
    /// Tests: the identity of the data of this thread's sessions (their data is built in memory).
    static TEST_IDENTITY: std::cell::Cell<Option<u64>> = const { std::cell::Cell::new(None) };
}

/// Tests: the cache folder of this thread's sessions and the identity of their data (`None`:
/// aggregations are not kept).
#[cfg(test)]
pub(crate) fn set_test_dir(dir: Option<PathBuf>, identity: Option<u64>) {
    TEST_DIR.with(|d| *d.borrow_mut() = dir);
    TEST_IDENTITY.with(|d| d.set(identity));
}

/// Tests: the identity [`set_test_dir`] gave.
#[cfg(test)]
pub(crate) fn test_identity() -> Option<u64> {
    TEST_IDENTITY.with(std::cell::Cell::get)
}

/// The cache folder: `BICRAFT_AGG_CACHE` (`off` / `0`: none), else
/// `%LOCALAPPDATA%\bicraft\aggregations` on Windows, `~/Library/Caches/BIcraft/aggregations` on
/// macOS, `$XDG_CACHE_HOME/bicraft/aggregations` (else `~/.cache/bicraft/aggregations`) elsewhere.
/// Tests use their own folder or none.
pub(in crate::preview) fn dir() -> Option<PathBuf> {
    if cfg!(test) {
        return TEST_DIR.with(|d| d.borrow().clone());
    }
    if let Some(v) = bicraft_env::var_os("BICRAFT_AGG_CACHE").filter(|v| !v.is_empty()) {
        let off = v
            .to_str()
            .is_some_and(|t| matches!(t.trim(), "0" | "off" | "false" | "OFF" | "FALSE"));
        return (!off).then(|| PathBuf::from(v));
    }
    bicraft_env::app_dir(bicraft_env::Folder::Cache).map(|b| b.join("aggregations"))
}

/// Most bytes of the cache folder (`BICRAFT_AGG_CACHE_MAX_MB`, default 8 GiB).
fn max_bytes() -> u64 {
    bicraft_env::var("BICRAFT_AGG_CACHE_MAX_MB")
        .ok()
        .and_then(|v| v.trim().parse::<u64>().ok())
        .map_or(DEFAULT_MAX_BYTES, |mb| mb.saturating_mul(1 << 20))
}

/// The file of a fact's aggregations: its name is a hash of the data's identity, the model's
/// structure, the fact and this build (a new version of BIcraft builds them again).
pub(in crate::preview) fn file(dir: &Path, data: u64, model_hash: u64, fact: &str) -> PathBuf {
    let mut h = crc32fast::Hasher::new();
    let mut h2 = crc32fast::Hasher::new_with_initial(0x9E37_79B9);
    for part in [
        &data.to_le_bytes()[..],
        &model_hash.to_le_bytes()[..],
        fact.as_bytes(),
        env!("CARGO_PKG_VERSION").as_bytes(),
        MAGIC,
    ] {
        h.update(part);
        h.update(&[0xff]);
        h2.update(part);
        h2.update(&[0xfe]);
    }
    dir.join(format!(
        "{:08x}{:08x}{:016x}.aggs",
        h.finalize(),
        h2.finalize(),
        data
    ))
}

/// A column's model names (table, column).
pub(in crate::preview) type Names = (String, String);

/// What resolves a model column by its names: its id and its decoded data.
pub(in crate::preview) type Resolve<'r> = dyn FnMut(&str, &str) -> Option<(ColId, Arc<ColData>)> + 'r;

/// Writes the aggregations of a fact of `fact_rows` rows to `path` (through a temporary file),
/// then keeps the folder within its size. Errors leave no file behind.
pub(in crate::preview) fn save(
    path: &Path,
    fact_rows: usize,
    tables: &[(&ReuseKey, &AggTable)],
    names: &dyn Fn(ColId) -> Option<Names>,
) -> std::io::Result<()> {
    let Some(folder) = path.parent() else {
        return Err(std::io::Error::other("no folder"));
    };
    std::fs::create_dir_all(folder)?;
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    let r = write_file(&tmp, fact_rows, tables, names).and_then(|()| std::fs::rename(&tmp, path));
    if r.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    r?;
    trim(folder, path);
    Ok(())
}

fn write_file(
    path: &Path,
    fact_rows: usize,
    tables: &[(&ReuseKey, &AggTable)],
    names: &dyn Fn(ColId) -> Option<Names>,
) -> std::io::Result<()> {
    let f = std::fs::File::create(path)?;
    let mut w = Out {
        w: std::io::BufWriter::with_capacity(1 << 20, f),
        crc: crc32fast::Hasher::new(),
    };
    let name = |c: ColId| names(c).ok_or_else(|| std::io::Error::other("unknown column"));
    w.bytes(MAGIC)?;
    w.u64(fact_rows as u64)?;
    w.u64(tables.len() as u64)?;
    for (key, t) in tables {
        // the reuse key: grain set, values, distinct columns
        w.u64(key.1.len() as u64)?;
        for (f, xs) in &key.1 {
            w.names(&name(*f)?)?;
            w.u64(xs.len() as u64)?;
            for x in xs {
                w.names(&name(*x)?)?;
            }
        }
        for set in [&key.2, &key.3] {
            w.u64(set.len() as u64)?;
            for c in set {
                w.names(&name(*c)?)?;
            }
        }
        let rows = t.rows();
        w.u64(rows as u64)?;
        w.u64(t.grain.len() as u64)?;
        for g in &t.grain {
            w.names(&name(g.col)?)?;
            w.str(&g.label)?;
            w.u64(g.by.len() as u64)?;
            for b in &g.by {
                w.str(b)?;
            }
            w.u64(g.data.values.len() as u64)?;
            w.u64(g.classes as u64)?;
            w.u32s(&g.class)?;
            match &g.code_of {
                Some(v) => {
                    w.u64(1)?;
                    w.u32s(v)?;
                }
                None => w.u64(0)?,
            }
        }
        for k in &t.keys {
            w.u32s(k)?;
        }
        w.u64s(&t.count)?;
        w.u64(t.values.len() as u64)?;
        for v in &t.values {
            w.names(&name(v.col)?)?;
            w.str(&v.label)?;
            w.u64(v.data.values.len() as u64)?;
            w.u64s(&v.nonblank)?;
            match &v.sums {
                None => w.u64(0)?,
                Some(s) => {
                    w.u64(1 + u64::from(s.currency))?;
                    match &s.sums {
                        SumVals::Narrow(x) => {
                            w.u64(0)?;
                            w.u64s(&x.iter().map(|v| *v as u64).collect::<Vec<_>>())?;
                        }
                        SumVals::Wide(x) => {
                            w.u64(1)?;
                            let mut lo = Vec::with_capacity(x.len());
                            let mut hi = Vec::with_capacity(x.len());
                            for v in x {
                                let u = *v as u128;
                                lo.push(u as u64);
                                hi.push((u >> 64) as u64);
                            }
                            w.u64s(&lo)?;
                            w.u64s(&hi)?;
                        }
                    }
                    match &s.counts {
                        Some(c) => {
                            w.u64(1)?;
                            w.u64s(c)?;
                        }
                        None => w.u64(0)?,
                    }
                }
            }
            w.u32s(&v.min)?;
            w.u32s(&v.max)?;
            match &v.hist {
                Some(h) => {
                    w.u64(1)?;
                    w.u64s(&h.start)?;
                    w.u32s(&h.codes)?;
                    w.u64s(&h.rows)?;
                }
                None => w.u64(0)?,
            }
        }
        w.u64(t.spread.len() as u64)?;
        for c in &t.spread {
            w.names(&name(*c)?)?;
        }
        w.u64(t.distinct.len() as u64)?;
        for d in &t.distinct {
            w.names(&name(d.col)?)?;
            match d.when {
                Some(x) => {
                    w.u64(1)?;
                    w.names(&name(x)?)?;
                }
                None => w.u64(0)?,
            }
            w.str(&d.label)?;
            w.u64(d.data.values.len() as u64)?;
            w.u64(d.words as u64)?;
            w.u64s(&d.bits)?;
        }
        w.str(&t.from)?;
        w.u64(t.build_ms.to_bits())?;
    }
    let crc = w.crc.clone().finalize();
    w.w.write_all(&crc.to_le_bytes())?;
    let f = w.w.into_inner().map_err(|e| e.into_error())?;
    f.sync_all()
}

/// Keeps the folder within [`max_bytes`]: the least recently used `.aggs` files go first (never
/// `keep`), with temporary files a crashed writer left.
fn trim(folder: &Path, keep: &Path) {
    let Ok(rd) = std::fs::read_dir(folder) else {
        return;
    };
    let mut files: Vec<(std::time::SystemTime, u64, PathBuf)> = rd
        .filter_map(Result::ok)
        .filter_map(|e| {
            let p = e.path();
            let m = e.metadata().ok()?;
            let ext = p.extension()?.to_str()?.to_string();
            if !m.is_file() || (ext != "aggs" && !ext.starts_with("tmp")) {
                return None;
            }
            let t = m.modified().unwrap_or(std::time::UNIX_EPOCH);
            Some((t, m.len(), p))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).fold(0, u64::saturating_add);
    let max = max_bytes();
    files.sort();
    let old = std::time::SystemTime::now()
        .checked_sub(std::time::Duration::from_secs(24 * 3600))
        .unwrap_or(std::time::UNIX_EPOCH);
    for (t, len, p) in files {
        if p == keep {
            continue;
        }
        let stale_tmp = p
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.starts_with("tmp"))
            && t < old;
        if (total > max || stale_tmp) && std::fs::remove_file(&p).is_ok() {
            total = total.saturating_sub(len);
        }
    }
}

struct Out<W: Write> {
    w: W,
    crc: crc32fast::Hasher,
}

impl<W: Write> Out<W> {
    fn bytes(&mut self, b: &[u8]) -> std::io::Result<()> {
        self.crc.update(b);
        self.w.write_all(b)
    }

    fn u64(&mut self, v: u64) -> std::io::Result<()> {
        self.bytes(&v.to_le_bytes())
    }

    fn str(&mut self, s: &str) -> std::io::Result<()> {
        self.u64(s.len() as u64)?;
        self.bytes(s.as_bytes())
    }

    fn names(&mut self, n: &Names) -> std::io::Result<()> {
        self.str(&n.0)?;
        self.str(&n.1)
    }

    fn u32s(&mut self, v: &[u32]) -> std::io::Result<()> {
        self.u64(v.len() as u64)?;
        let mut buf = Vec::with_capacity(v.len().min(1 << 16) * 4);
        for chunk in v.chunks(1 << 16) {
            buf.clear();
            for x in chunk {
                buf.extend_from_slice(&x.to_le_bytes());
            }
            self.bytes(&buf)?;
        }
        Ok(())
    }

    fn u64s(&mut self, v: &[u64]) -> std::io::Result<()> {
        self.u64(v.len() as u64)?;
        let mut buf = Vec::with_capacity(v.len().min(1 << 16) * 8);
        for chunk in v.chunks(1 << 16) {
            buf.clear();
            for x in chunk {
                buf.extend_from_slice(&x.to_le_bytes());
            }
            self.bytes(&buf)?;
        }
        Ok(())
    }
}

/// Reads the aggregations kept at `path` for a fact of `fact_rows` rows, resolving their columns
/// with `resolve`; `None` when there is no such file or it does not match (see the module docs).
/// A file that does not match is removed.
pub(in crate::preview) fn load(
    path: &Path,
    fact_rows: usize,
    resolve: &mut Resolve<'_>,
) -> Option<Vec<(ReuseKey, AggTable)>> {
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut r = In {
        r: std::io::BufReader::with_capacity(1 << 20, f),
        crc: crc32fast::Hasher::new(),
        left: len.checked_sub(4)?,
    };
    let got = read_file(&mut r, fact_rows, resolve);
    let ok = got.is_some() && r.left == 0 && {
        let want = r.crc.clone().finalize();
        let mut tail = [0u8; 4];
        r.r.read_exact(&mut tail).is_ok() && u32::from_le_bytes(tail) == want
    };
    if !ok {
        let _ = std::fs::remove_file(path);
        return None;
    }
    // used now: the folder's trimming keeps it longest
    if let Ok(f) = std::fs::File::options().append(true).open(path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    got
}

fn read_file(
    r: &mut In<impl Read>,
    fact_rows: usize,
    resolve: &mut Resolve<'_>,
) -> Option<Vec<(ReuseKey, AggTable)>> {
    let mut magic = [0u8; 8];
    r.bytes(&mut magic)?;
    if &magic != MAGIC || r.usize()? != fact_rows {
        return None;
    }
    let n = r.count(1)?;
    let mut out = Vec::with_capacity(n);
    for _ in 0..n {
        let mut set = GrainSet::new();
        for _ in 0..r.count(1)? {
            let (f, _) = read_col(r, resolve)?;
            let mut xs = BTreeSet::new();
            for _ in 0..r.count(1)? {
                xs.insert(read_col(r, resolve)?.0);
            }
            set.insert(f, xs);
        }
        let mut sets = [BTreeSet::new(), BTreeSet::new()];
        for s in &mut sets {
            for _ in 0..r.count(1)? {
                s.insert(read_col(r, resolve)?.0);
            }
        }
        let [values_set, distinct_set] = sets;
        let rows = r.usize()?;
        let mut grain = Vec::new();
        for _ in 0..r.count(1)? {
            let (id, data) = read_col(r, resolve)?;
            let label = r.str()?;
            let mut by = Vec::new();
            for _ in 0..r.count(1)? {
                by.push(r.str()?);
            }
            let card = r.usize()?;
            if data.values.len() != card {
                return None;
            }
            let classes = r.usize()?;
            let class = r.u32s()?;
            if class.len() != card || class.iter().any(|k| *k as usize >= classes.max(1)) {
                return None;
            }
            let code_of = match r.usize()? {
                0 => None,
                1 => {
                    let v = r.u32s()?;
                    if v.len() != classes || v.iter().any(|k| *k as usize >= card.max(1)) {
                        return None;
                    }
                    Some(v)
                }
                _ => return None,
            };
            grain.push(Grain {
                col: id,
                label,
                by,
                data,
                class: Arc::new(class),
                classes,
                code_of,
            });
        }
        let mut keys = Vec::with_capacity(grain.len());
        for g in &grain {
            let k = r.u32s()?;
            if k.len() != rows || k.iter().any(|x| *x as usize >= g.classes.max(1)) {
                return None;
            }
            keys.push(k);
        }
        let count = r.u64s()?;
        if count.len() != rows {
            return None;
        }
        let mut values = Vec::new();
        for _ in 0..r.count(1)? {
            let (id, data) = read_col(r, resolve)?;
            let label = r.str()?;
            let card = r.usize()?;
            if data.values.len() != card {
                return None;
            }
            let nonblank = r.u64s()?;
            let sums = match r.usize()? {
                0 => None,
                k @ (1 | 2) => {
                    let sums = match r.usize()? {
                        0 => SumVals::Narrow(r.u64s()?.into_iter().map(|v| v as i64).collect()),
                        1 => {
                            let lo = r.u64s()?;
                            let hi = r.u64s()?;
                            if lo.len() != hi.len() {
                                return None;
                            }
                            SumVals::Wide(
                                lo.iter()
                                    .zip(&hi)
                                    .map(|(l, h)| ((u128::from(*h) << 64) | u128::from(*l)) as i128)
                                    .collect(),
                            )
                        }
                        _ => return None,
                    };
                    let counts = match r.usize()? {
                        0 => None,
                        1 => Some(r.u64s()?),
                        _ => return None,
                    };
                    let n_sums = match &sums {
                        SumVals::Narrow(v) => v.len(),
                        SumVals::Wide(v) => v.len(),
                    };
                    if n_sums != rows || counts.as_ref().is_some_and(|c| c.len() != rows) {
                        return None;
                    }
                    Some(Sums {
                        currency: k == 2,
                        sums,
                        counts,
                    })
                }
                _ => return None,
            };
            let min = r.u32s()?;
            let max = r.u32s()?;
            let in_dict = |v: &[u32]| v.iter().all(|x| (*x as usize) < card.max(1));
            if nonblank.len() != rows
                || min.len() != rows
                || max.len() != rows
                || !in_dict(&min)
                || !in_dict(&max)
            {
                return None;
            }
            let hist = match r.usize()? {
                0 => None,
                1 => {
                    let h = ValHist {
                        start: r.u64s()?,
                        codes: r.u32s()?,
                        rows: r.u64s()?,
                    };
                    if !hist_holds(&h, &count, card) {
                        return None;
                    }
                    Some(h)
                }
                _ => return None,
            };
            values.push(ValAgg {
                col: id,
                label,
                data,
                nonblank,
                sums,
                min,
                max,
                hist,
            });
        }
        let mut spread = BTreeSet::new();
        for _ in 0..r.count(1)? {
            spread.insert(read_col(r, resolve)?.0);
        }
        if !spread.is_subset(&values_set) {
            return None;
        }
        let mut distinct = Vec::new();
        for _ in 0..r.count(1)? {
            let (id, data) = read_col(r, resolve)?;
            let when = match r.usize()? {
                0 => None,
                1 => Some(read_col(r, resolve)?.0),
                _ => return None,
            };
            let label = r.str()?;
            let card = r.usize()?;
            let words = r.usize()?;
            if data.values.len() != card || words != card.max(1).div_ceil(64) {
                return None;
            }
            let bits = r.u64s()?;
            if Some(bits.len()) != rows.checked_mul(words) {
                return None;
            }
            distinct.push(DistAgg {
                col: id,
                when,
                label,
                data,
                words,
                bits,
            });
        }
        let from = r.str()?;
        let build_ms = f64::from_bits(r.u64()?);
        // what the reuse key says is what the table holds
        let holds = grain.iter().all(|g| set.contains_key(&g.col))
            && grain.len() == set.len()
            && values.iter().map(|v| v.col).collect::<BTreeSet<_>>() == values_set
            && distinct
                .iter()
                .filter(|v| v.when.is_none())
                .map(|v| v.col)
                .collect::<BTreeSet<_>>()
                == distinct_set;
        let when: BTreeSet<(ColId, ColId)> = distinct
            .iter()
            .filter_map(|v| v.when.map(|w| (v.col, w)))
            .collect();
        if !holds {
            return None;
        }
        out.push((
            (String::new(), set, values_set, distinct_set),
            AggTable {
                grain,
                keys,
                count,
                values,
                distinct,
                spread,
                when,
                from,
                build_ms,
                id: 0,
            },
        ));
    }
    // every aggregation covers the whole fact
    if out
        .iter()
        .any(|(_, t)| t.count.iter().fold(0u64, |a, x| a.saturating_add(*x)) != fact_rows as u64)
    {
        return None;
    }
    Some(out)
}

/// Whether rows per code read back are well formed: one range per row, increasing codes of the
/// dictionary (`card` codes), positive counts adding up to each row's fact rows.
fn hist_holds(h: &ValHist, count: &[u64], card: usize) -> bool {
    if h.start.len() != count.len().saturating_add(1)
        || h.codes.len() != h.rows.len()
        || h.start.first() != Some(&0)
        || h.start.last().copied() != Some(h.codes.len() as u64)
    {
        return false;
    }
    for (r, want) in count.iter().enumerate() {
        let (Some(a), Some(b)) = (h.start.get(r), h.start.get(r.saturating_add(1))) else {
            return false;
        };
        if a > b {
            return false;
        }
        let (codes, rows) = h.row(r);
        let increasing = codes.windows(2).all(|w| w.first() < w.last());
        let in_dict = codes.iter().all(|c| (*c as usize) < card.max(1));
        let total = rows
            .iter()
            .try_fold(0u64, |s, k| if *k == 0 { None } else { s.checked_add(*k) });
        if !increasing || !in_dict || total != Some(*want) {
            return false;
        }
    }
    true
}

/// A column's names, resolved in the model.
fn read_col(r: &mut In<impl Read>, resolve: &mut Resolve<'_>) -> Option<(ColId, Arc<ColData>)> {
    let t = r.str()?;
    let c = r.str()?;
    resolve(&t, &c)
}

struct In<R: Read> {
    r: R,
    crc: crc32fast::Hasher,
    /// Bytes left before the CRC.
    left: u64,
}

/// Longest name read.
const MAX_STR: usize = 1 << 16;

impl<R: Read> In<R> {
    fn bytes(&mut self, b: &mut [u8]) -> Option<()> {
        self.left = self.left.checked_sub(b.len() as u64)?;
        self.r.read_exact(b).ok()?;
        self.crc.update(b);
        Some(())
    }

    fn u64(&mut self) -> Option<u64> {
        let mut b = [0u8; 8];
        self.bytes(&mut b)?;
        Some(u64::from_le_bytes(b))
    }

    fn usize(&mut self) -> Option<usize> {
        usize::try_from(self.u64()?).ok()
    }

    /// A count of items of at least `size` bytes each, checked against the bytes left.
    fn count(&mut self, size: u64) -> Option<usize> {
        let n = self.u64()?;
        if n.checked_mul(size)? > self.left {
            return None;
        }
        usize::try_from(n).ok()
    }

    fn str(&mut self) -> Option<String> {
        let n = self.count(1)?;
        if n > MAX_STR {
            return None;
        }
        let mut b = vec![0u8; n];
        self.bytes(&mut b)?;
        String::from_utf8(b).ok()
    }

    fn raw(&mut self, size: u64) -> Option<Vec<u8>> {
        let n = self.count(size)?;
        let mut b = vec![0u8; n.checked_mul(usize::try_from(size).ok()?)?];
        self.bytes(&mut b)?;
        Some(b)
    }

    fn u32s(&mut self) -> Option<Vec<u32>> {
        let b = self.raw(4)?;
        Some(
            b.as_chunks::<4>()
                .0
                .iter()
                .map(|c| u32::from_le_bytes(*c))
                .collect(),
        )
    }

    fn u64s(&mut self) -> Option<Vec<u64>> {
        let b = self.raw(8)?;
        Some(
            b.as_chunks::<8>()
                .0
                .iter()
                .map(|c| u64::from_le_bytes(*c))
                .collect(),
        )
    }
}
