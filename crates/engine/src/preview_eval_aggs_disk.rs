//! Report-derived aggregations kept between sessions (`docs/dev/memory-and-files.md`, "Aggregations kept between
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
//!
//! It begins with the files the data came from: it goes once one of them has ([`crate::kept_here`]), and those of what
//! the same files held before go when it is written.

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use super::super::super::super::crc_file::{In, Out, with_its_crc};
use super::super::super::super::store::ColData;
use super::super::super::ColId;
use super::{AggTable, DistAgg, Grain, GrainSet, ReuseKey, SumVals, Sums, ValAgg, ValHist};
use crate::Session;
use crate::kept_here::{FACTS_EXT, Home, Kind, came_from, owner_only, private, used};

/// The file's first bytes.
const MAGIC: &[u8; 8] = b"BCAGGS\x00\x03";
/// Longest text of the head of a file, and most of them.
pub(in crate::preview) const MAX_FROM: usize = 1 << 16;
const MAX_FILES: usize = 16;

#[cfg(test)]
thread_local! {
    /// Tests: the cache folder for this thread (`None`: the session's).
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

/// The folder of session `s`; `None`: they are not kept.
pub(in crate::preview) fn dir(s: &Session) -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(d) = TEST_DIR.with(|d| d.borrow().clone()) {
        return Some(d);
    }
    s.kept_home().dir(Kind::Aggregations)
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
    let name = format!("{:08x}{:08x}{:016x}", h.finalize(), h2.finalize(), data);
    Kind::Aggregations.file(dir, &name)
}

/// The file of a fact's aggregations, and what writing it takes.
#[derive(Debug, Clone)]
pub(in crate::preview) struct Place {
    pub path: PathBuf,
    home: Home,
    /// The files the data came from ([`came_from`]).
    from: Vec<String>,
}

impl Place {
    /// The place of `fact` in `dir`: see [`file`].
    pub fn of(s: &Session, dir: &Path, data: u64, model_hash: u64, fact: &str) -> Self {
        Self {
            path: file(dir, data, model_hash, fact),
            home: s.kept_home(),
            from: came_from(s),
        }
    }

    /// The place of the facts of the columns ([`super::super::super::super::facts`]), kept with the aggregations.
    pub fn of_facts(s: &Session, dir: &Path, data: u64, model_hash: u64) -> Self {
        // (no table has an empty name)
        let mut place = Self::of(s, dir, data, model_hash, "");
        place.path.set_extension(FACTS_EXT);
        place
    }

    /// Has `write` make the file, under a temporary name first, then keeps the folder within its size. An error leaves no
    /// file behind.
    pub fn put(&self, write: impl FnOnce(&Path) -> std::io::Result<()>) -> std::io::Result<()> {
        let path = &*self.path;
        path.parent()
            .and_then(|dir| self.home.ready(Kind::Aggregations, dir))
            .ok_or_else(|| std::io::Error::other("no folder"))?;
        // (a name of its own: two threads may keep the same file at once)
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let tmp = path.with_extension(format!(
            "tmp{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let r = write(&tmp).and_then(|()| std::fs::rename(&tmp, path));
        if r.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        r?;
        self.drop_outdated();
        self.home.tidy(Kind::Aggregations, path);
        Ok(())
    }

    /// Writes the head of the file: what it is, and the files the data came from.
    pub fn head(&self, w: &mut Out<impl Write>) -> std::io::Result<()> {
        head(w, &self.from)
    }

    /// Removes what was kept of other data of the same files: they were saved or refreshed since.
    fn drop_outdated(&self) {
        // (the name ends with the data's identity)
        let data = |p: &Path| Some(p.file_stem()?.to_str()?.get(16..)?.to_string());
        let (Some(dir), false) = (self.path.parent(), self.from.is_empty()) else {
            return;
        };
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension() == self.path.extension()
                && data(&p) != data(&self.path)
                && sources_of(&p).is_some_and(|f| f == self.from)
            {
                let _ = std::fs::remove_file(&p);
            }
        }
    }
}

/// The files the data of the file at `path` came from; `None` when it is not one of this form.
pub(crate) fn sources_of(path: &Path) -> Option<Vec<String>> {
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut r = In::new(std::io::BufReader::new(f), len, MAX_FROM);
    read_from(&mut r)
}

/// Reads the head of a file.
pub(in crate::preview) fn read_from(r: &mut In<impl Read>) -> Option<Vec<String>> {
    if r.array::<8>()? != *MAGIC {
        return None;
    }
    let n = r.count(8).filter(|n| *n <= MAX_FILES)?;
    (0..n).map(|_| r.str()).collect()
}

/// A column's model names (table, column).
pub(in crate::preview) type Names = (String, String);

/// What resolves a model column by its names: its id and its decoded data.
pub(in crate::preview) type Resolve<'r> = dyn FnMut(&str, &str) -> Option<(ColId, Arc<ColData>)> + 'r;

/// Writes the aggregations of a fact of `fact_rows` rows to `path` (through a temporary file),
/// then keeps the folder within its size. Errors leave no file behind.
pub(in crate::preview) fn save(
    place: &Place,
    fact_rows: usize,
    tables: &[(&ReuseKey, &AggTable)],
    names: &dyn Fn(ColId) -> Option<Names>,
) -> std::io::Result<()> {
    place.put(|tmp| write_file(tmp, place, fact_rows, tables, names))
}

fn write_file(
    path: &Path,
    place: &Place,
    fact_rows: usize,
    tables: &[(&ReuseKey, &AggTable)],
    names: &dyn Fn(ColId) -> Option<Names>,
) -> std::io::Result<()> {
    let f = std::io::BufWriter::with_capacity(1 << 20, owner_only().open(path)?);
    let most = place.home.most(Kind::Aggregations);
    let f = write_to(f, most, &place.from, fact_rows, tables, names)?;
    f.into_inner().map_err(|e| e.into_error())?.sync_all()
}

fn head(w: &mut Out<impl Write>, from: &[String]) -> std::io::Result<()> {
    w.bytes(MAGIC)?;
    let named = from.len() <= MAX_FILES && from.iter().all(|f| f.len() <= MAX_FROM);
    let from = if named { from } else { &[] };
    w.u64(from.len() as u64)?;
    for f in from {
        w.str(f)?;
    }
    Ok(())
}

fn write_to<W: Write>(
    f: W,
    most: u64,
    from: &[String],
    fact_rows: usize,
    tables: &[(&ReuseKey, &AggTable)],
    names: &dyn Fn(ColId) -> Option<Names>,
) -> std::io::Result<W> {
    let mut w = Out::new(f, most);
    let name = |c: ColId| names(c).ok_or_else(|| std::io::Error::other("unknown column"));
    head(&mut w, from)?;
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
            w.u64(g.card as u64)?;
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
            w.u64(v.card as u64)?;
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
            w.u64(d.card as u64)?;
            w.u64(d.words as u64)?;
            w.u64s(&d.bits)?;
        }
        w.str(&t.from)?;
        w.u64(t.build_ms.to_bits())?;
    }
    w.finish()
}

impl<W: Write> Out<W> {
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
    // a folder others may write in could hold sums no session of this user made
    if !private(path.parent()?) {
        return None;
    }
    let f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut r = In::new(std::io::BufReader::with_capacity(1 << 20, f), len, MAX_STR);
    let got = read_file(&mut r, fact_rows, resolve);
    if got.is_none() || !r.ends_well() {
        let _ = std::fs::remove_file(path);
        return None;
    }
    used(path);
    got
}

fn read_file(
    r: &mut In<impl Read>,
    fact_rows: usize,
    resolve: &mut Resolve<'_>,
) -> Option<Vec<(ReuseKey, AggTable)>> {
    read_from(r)?;
    if r.usize()? != fact_rows {
        return None;
    }
    let n = r.count(1)?;
    // (a table takes far more room than the byte a count that lies has for it: grown as they are read)
    let mut out = Vec::new();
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
            // (whoever reads the aggregation makes room for each class)
            let classes = r.usize().filter(|k| *k <= card.max(1))?;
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
                card,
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
                card: data.values.len(),
                reals: super::of_reals(&data),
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
                card,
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

/// The rows of the fact [`fuzz`] reads aggregations of.
const FUZZED_ROWS: usize = 1_000;

/// The columns of that fact: a key of 5 values, one of 70, and whole numbers.
fn fuzzed() -> Vec<(&'static str, Arc<ColData>)> {
    let column = |n: i64| {
        let of = |i: i64| bicraft_vertipaq::CellValue::Int(i % n);
        ColData::from_kept((0..FUZZED_ROWS as i64).map(of).collect()).ok()
    };
    [("few", 5), ("many", 70), ("amount", 90)]
        .into_iter()
        .filter_map(|(name, n)| Some((name, Arc::new(column(n)?))))
        .collect()
}

/// The fuzzers' entry ([`crate::fuzz`]): `data` as a file, as it is and with the CRC-32 it should have.
pub(crate) fn fuzz(data: &[u8]) {
    let columns = fuzzed();
    let mut resolve = |t: &str, c: &str| {
        let i = columns.iter().position(|(name, _)| t == "Fact" && *name == c)?;
        Some((i, Arc::clone(&columns.get(i)?.1)))
    };
    let names = |c: ColId| Some(("Fact".to_string(), columns.get(c)?.0.to_string()));
    for bytes in [data, &with_its_crc(data)] {
        let mut read = |bytes: &[u8]| {
            let mut r = In::new(bytes, bytes.len() as u64, MAX_STR);
            read_file(&mut r, FUZZED_ROWS, &mut resolve).filter(|_| r.ends_well())
        };
        let Some(tables) = read(bytes) else { continue };
        for (_, t) in &tables {
            assert!(t.grain.iter().all(|g| g.classes <= g.card.max(1)));
            assert!(t.keys.iter().all(|k| k.len() == t.rows()));
        }
        // written, it reads back as itself
        let write = |tables: &[(ReuseKey, AggTable)]| {
            let tables: Vec<_> = tables.iter().map(|(k, t)| (k, t)).collect();
            write_to(Vec::new(), u64::MAX, &[], FUZZED_ROWS, &tables, &names).unwrap_or_default()
        };
        let written = write(&tables);
        assert!(read(&written).is_some_and(|again| write(&again) == written));
    }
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

/// Longest name read.
const MAX_STR: usize = 1 << 16;

impl<R: Read> In<R> {
    fn usize(&mut self) -> Option<usize> {
        usize::try_from(self.u64()?).ok()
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A file of two aggregations with every part one may have.
    pub(crate) fn seed() -> Vec<u8> {
        let columns = fuzzed();
        let data = |c: ColId| Arc::clone(&columns[c].1);
        let card = |c: ColId| data(c).values.len();
        let grain = |c: ColId, classes: usize| Grain {
            col: c,
            label: format!("'Fact'[{}]", columns[c].0),
            by: vec!["'Dim'[Group]".into()],
            card: data(c).values.len(),
            class: Arc::new((0..card(c)).map(|i| (i % classes) as u32).collect()),
            classes,
            code_of: (classes == card(c)).then(|| (0..classes as u32).collect()),
        };
        let count = vec![400u64, 300, 200, 100];
        let value = |wide: bool, hist: bool| ValAgg {
            col: 2,
            label: "'Fact'[amount]".into(),
            card: data(2).values.len(),
            reals: super::super::of_reals(&data(2)),
            nonblank: vec![400, 299, 200, 0],
            sums: Some(Sums {
                currency: wide,
                sums: match wide {
                    true => SumVals::Wide(vec![1 << 90, -5, 0, i128::MIN]),
                    false => SumVals::Narrow(vec![1, -5, 0, i64::MIN]),
                },
                counts: wide.then(|| vec![400, 298, 200, 0]),
            }),
            min: vec![1, 2, 3, 0],
            max: vec![4, 5, 6, 0],
            hist: hist.then(|| ValHist {
                start: vec![0, 2, 3, 4, 5],
                codes: vec![1, 4, 2, 3, 0],
                rows: vec![300, 100, 300, 200, 100],
            }),
        };
        let distinct = |when: Option<ColId>| {
            let words = card(1).div_ceil(64);
            DistAgg {
                col: 1,
                when,
                label: "'Fact'[many]".into(),
                card: data(1).values.len(),
                words,
                bits: vec![0x5a; 4 * words],
            }
        };
        let table = |grain: Vec<Grain>, v: ValAgg, d: Vec<DistAgg>| AggTable {
            keys: grain.iter().map(|_| vec![0, 1, 2, 0]).collect(),
            grain,
            count: count.clone(),
            spread: v.hist.iter().map(|_| v.col).collect(),
            values: vec![v],
            when: d.iter().filter_map(|d| d.when.map(|w| (d.col, w))).collect(),
            distinct: d,
            from: "the fact".into(),
            build_ms: 1.5,
            id: 0,
        };
        let tables = [
            table(
                vec![grain(0, card(0)), grain(1, 3)],
                value(true, true),
                vec![distinct(None), distinct(Some(2))],
            ),
            table(vec![grain(1, card(1))], value(false, false), Vec::new()),
        ];
        let key = |t: &AggTable| -> ReuseKey {
            let grain = t.grain.iter().map(|g| (g.col, BTreeSet::from([g.col]))).collect();
            let distinct = t
                .distinct
                .iter()
                .filter(|d| d.when.is_none())
                .map(|d| d.col)
                .collect();
            (
                String::new(),
                grain,
                t.values.iter().map(|v| v.col).collect(),
                distinct,
            )
        };
        let keys = tables.each_ref().map(key);
        let kept: Vec<_> = keys.iter().zip(&tables).collect();
        let names = |c: ColId| Some(("Fact".to_string(), columns[c].0.to_string()));
        write_to(Vec::new(), u64::MAX, &[], FUZZED_ROWS, &kept, &names).unwrap()
    }

    fn read(bytes: &[u8], len: u64) -> Option<usize> {
        let columns = fuzzed();
        let mut resolve = |_: &str, c: &str| {
            let i = columns.iter().position(|(name, _)| *name == c)?;
            Some((i, Arc::clone(&columns[i].1)))
        };
        let mut r = In::new(bytes, len, MAX_STR);
        let tables = read_file(&mut r, FUZZED_ROWS, &mut resolve)?;
        r.ends_well().then_some(tables.len())
    }

    /// How many aggregations a large file says it has is a number of eight bytes: one that lies takes no memory for
    /// aggregations that are not there.
    #[test]
    fn a_count_that_lies_makes_no_room() {
        let mut file = MAGIC.to_vec();
        for n in [0, FUZZED_ROWS as u64, 1 << 40] {
            file.extend_from_slice(&n.to_le_bytes());
        }
        assert_eq!(read(&file, 1 << 41), None);
    }

    /// The classes of a grain are at most the values of its column, whatever the file says: who reads the aggregation
    /// makes room for each.
    #[test]
    fn classes_no_value_has_are_refused() {
        let good = seed();
        assert_eq!(read(&good, good.len() as u64), Some(2));
        // (the grain of three classes: its number of values, then theirs)
        let said = [71u64, 3].map(u64::to_le_bytes).concat();
        let at = good.windows(16).position(|w| w == said).unwrap() + 8;
        let mut lying = good.clone();
        lying[at..at + 8].copy_from_slice(&(1u64 << 60).to_le_bytes());
        let lying = with_its_crc(&lying);
        assert_eq!(read(&lying, lying.len() as u64), None);
    }
}
