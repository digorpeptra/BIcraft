//! Fuzz smoke test: mutated DuckDB files and `.wal` files must give `Err` or rows, never a
//! panic, a hang or an unbounded allocation. Mirrors the `duckdb_database` and `duckdb_wal`
//! cargo-fuzz targets (docs/fuzzing.md).

use std::path::PathBuf;

use bicraft_duckdb::Database;

/// Committed fixtures (made by `fixtures/make.sql`), smallest first: the ones small enough for
/// the cargo-fuzz corpus, which between them hold every catalog construct, uncompressed,
/// constant, RLE and dictionary segments, overflow strings, (in `alp`, the largest) ALP and
/// ALPRD segments of FLOAT and DOUBLE with deletes, and (in `nested`) ENUM, INTERVAL, UUID,
/// TIMESTAMP_NS and the nested LIST, STRUCT, MAP, ARRAY and UNION columns over two row groups,
/// (in `bitpacking128`) 128-bit BitPacking, (in `chimp`) Chimp and Patas segments, and (in
/// `storage68`) storage version 68 with DictFSST strings in its three modes and Empty NULL masks,
/// (in `roaring`) Roaring NULL masks and BOOLEANs in every container kind, and (in `moretypes`)
/// TIME_NS, TIME WITH TIME ZONE, BIT and BIGNUM columns, alone and nested, and GEOMETRY
/// statistics, (in `geometry`) GEOMETRY columns as well-known binary and as coordinates, and (in
/// `storage69`) storage version 69, DuckDB 2.0's own.
const FIXTURES: &[&str] = &[
    "newer",
    "constant",
    "rle",
    "dictionary",
    "strings",
    "alp",
    "nested",
    "bitpacking128",
    "chimp",
    "storage68",
    "storage69",
    "roaring",
    "zstd",
    "moretypes",
    "geometry",
];

/// Fixtures written without a checkpoint, or with one DuckDB was stopped in: a database and the
/// `.wal` next to it.
const WAL_FIXTURES: &[&str] = &[
    "walalter",
    "walusing",
    "walcast",
    "walfield",
    "walschema",
    "walstruct",
    "moretypes",
    "geometry64",
    "wal",
    "cpheader",
    "cptruncate",
    "v2",
];

/// A fixture database, gunzipped.
fn fixture(name: &str) -> Vec<u8> {
    gunzip(&format!("{name}.duckdb.gz"))
}

/// A fixture file, gunzipped (`gzip -9 -n` writes a 10-byte header and an 8-byte trailer).
fn gunzip(file: &str) -> Vec<u8> {
    let p = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests")
        .join("fixtures")
        .join(file);
    let gz = std::fs::read(p).unwrap();
    miniz_oxide::inflate::decompress_to_vec(&gz[10..gz.len() - 8]).unwrap()
}

/// DuckDB's checksum (docs/formats/duckdb.md): 5381, XOR each 64-bit word times a constant.
fn checksum(data: &[u8]) -> u64 {
    data.as_chunks::<8>().0.iter().fold(5381u64, |h, w| {
        h ^ u64::from_le_bytes(*w).wrapping_mul(0xbf58_476d_1ce4_e5b9)
    })
}

/// The input with every header and block checksum made right again, so that mutations reach
/// the catalog and the column decoders instead of stopping at a checksum.
fn with_checksums(data: &[u8]) -> Vec<u8> {
    let mut d = data.to_vec();
    if d.len() < 3 * 4096 {
        return d;
    }
    for at in [0, 4096, 8192] {
        let sum = checksum(&d[at + 8..at + 4096]);
        d[at..at + 8].copy_from_slice(&sum.to_le_bytes());
    }
    let alloc = u64::from_le_bytes(d[4096 + 40..4096 + 48].try_into().unwrap());
    let alloc = if (16384..=262_144).contains(&alloc) && alloc.is_power_of_two() {
        alloc as usize
    } else {
        262_144
    };
    let mut start = 3 * 4096;
    while start + alloc <= d.len() {
        let sum = checksum(&d[start + 8..start + alloc]);
        d[start..start + 8].copy_from_slice(&sum.to_le_bytes());
        start += alloc;
    }
    d
}

/// Reads the input as it is and with its checksums made right. Shared logic with the fuzz
/// target.
fn exercise(data: &[u8]) {
    read_all(data);
    read_all(&with_checksums(data));
}

/// Opens the file and reads every readable column of every table and view.
fn read_all(data: &[u8]) {
    if let Ok(db) = Database::open(data.to_vec()) {
        read_database(&db);
    }
}

fn read_database(db: &Database) {
    let _ = db.header();
    let _ = db.schemas();
    for view in db.views() {
        let _ = db.view_table(view);
    }
    for table in db.tables() {
        let columns: Vec<usize> = (0..table.columns.len())
            .filter(|&i| table.columns[i].unsupported.is_none())
            .collect();
        if let Ok(rows) = db.rows(table, &columns) {
            for row in rows {
                if row.is_err() {
                    break;
                }
            }
        }
        if let Ok(groups) = db.groups(table, &columns) {
            for g in 0..groups.len() {
                if groups.read(g).is_err() {
                    break;
                }
            }
        }
    }
}

#[test]
fn duckdb_database() {
    let seeds: Vec<Vec<u8>> = FIXTURES.iter().map(|f| fixture(f)).collect();
    let dict: &[&[u8]] = &[
        b"DUCK",
        b"\x40\x00\x00\x00\x00\x00\x00\x00",
        b"\xff\xff",
        b"\x64\x00",
        b"\xc8\x00",
        b"\xff\xff\xff\xff\xff\xff\xff\xff",
        b"\x01\x00\x00\x00\x00\x00\x00\x01",
        b"\x80\x80\x80\x80\x80\x80\x80\x80\x01",
    ];
    smoke::run("duckdb_database", &seeds, dict, 15000, exercise);
}

/// DuckDB's checksum of a `.wal` entry: the block checksum, then a hash of the 1 to 7 bytes past
/// the last 64-bit word (docs/formats/duckdb.md).
fn wal_checksum(data: &[u8]) -> u64 {
    const M: u64 = 0xc6a4_a793_5bd1_e995;
    let rest = data.as_chunks::<8>().1;
    let mut sum = checksum(data);
    if !rest.is_empty() {
        let mut h = 0xe17a_1465u64 ^ (rest.len() as u64).wrapping_mul(M);
        for (i, &b) in rest.iter().enumerate() {
            h ^= u64::from(b) << (8 * i);
        }
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        h = h.wrapping_mul(M);
        h ^= h >> 47;
        sum ^= h;
    }
    sum
}

/// The `.wal` with every entry's checksum made right again, so that mutations reach the entry
/// decoders: the version entry ends at the first `ff ff`, then each entry is a u64 size, a u64
/// checksum and its bytes.
fn wal_with_checksums(wal: &[u8]) -> Vec<u8> {
    let mut w = wal.to_vec();
    let Some(mut at) = w.windows(2).position(|p| p == [0xff, 0xff]).map(|p| p + 2) else {
        return w;
    };
    while at + 16 <= w.len() {
        let size = u64::from_le_bytes(w[at..at + 8].try_into().unwrap());
        let Some(end) = usize::try_from(size).ok().and_then(|s| (at + 16).checked_add(s)) else {
            break;
        };
        if end > w.len() {
            break;
        }
        let sum = wal_checksum(&w[at + 16..end]);
        w[at + 8..at + 16].copy_from_slice(&sum.to_le_bytes());
        at = end;
    }
    w
}

/// Input: frames `[wal, database]`. The database with its checksums made right, its `.wal`
/// replayed as it is and with its entry checksums made right, then every readable column of
/// every table read. Shared logic with the fuzz target.
fn exercise_wal(data: &[u8]) {
    let f = smoke::frames(data, 3);
    let database = with_checksums(f[2]);
    let logs = [
        (f[0].to_vec(), f[1].to_vec()),
        (wal_with_checksums(f[0]), wal_with_checksums(f[1])),
    ];
    for (wal, checkpoint) in logs {
        let Ok(mut db) = Database::open(database.clone()) else {
            return;
        };
        if db.replay_wal_with_checkpoint(&wal, &checkpoint).is_ok() {
            read_database(&db);
        }
    }
}

/// Frames a `.wal`, a `.wal.checkpoint` and their database as the `duckdb_wal` target reads them.
fn framed(wal: &[u8], checkpoint: &[u8], database: &[u8]) -> Vec<u8> {
    let mut out = (wal.len() as u32).to_le_bytes().to_vec();
    out.extend_from_slice(wal);
    out.extend_from_slice(&(checkpoint.len() as u32).to_le_bytes());
    out.extend_from_slice(checkpoint);
    out.extend_from_slice(database);
    out
}

/// The `.wal.checkpoint` the reader tests build for cpheader and cptruncate (see `checkpoint_log`
/// in tests/reader.rs): the database's `.wal` version entry with the checkpoint count raised by
/// one, then cpsrc's framed entries from the `skip`th on.
fn checkpoint_log(wal: &[u8], skip: usize) -> Vec<u8> {
    let head = wal.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    let mut out = wal[..head].to_vec();
    out[head - 3] += 1;
    let src = gunzip("cpsrc.duckdb.wal.gz");
    let mut at = src.windows(2).position(|w| w == [0xff, 0xff]).unwrap() + 2;
    for _ in 0..skip {
        at += 16 + u64::from_le_bytes(src[at..at + 8].try_into().unwrap()) as usize;
    }
    out.extend_from_slice(&src[at..]);
    out
}

#[test]
fn duckdb_wal() {
    // each fixture's database, its .wal, and the .wal.checkpoint the reader tests build for the
    // checkpoints DuckDB was stopped in (none for the others)
    let logs: Vec<(Vec<u8>, Vec<u8>, Vec<u8>)> = WAL_FIXTURES
        .iter()
        .map(|f| {
            let wal = gunzip(&format!("{f}.duckdb.wal.gz"));
            let checkpoint = match *f {
                "cpheader" => checkpoint_log(&wal, 0),
                "cptruncate" => checkpoint_log(&wal, 3),
                _ => Vec::new(),
            };
            (wal, checkpoint, fixture(f))
        })
        .collect();
    // the seeds replay: mutations start from logs that reach every entry decoder
    for (wal, checkpoint, database) in &logs {
        let mut db = Database::open(database.clone()).unwrap();
        db.replay_wal_with_checkpoint(wal, checkpoint)
            .unwrap_or_else(|e| assert!(e.to_string().contains("ALTER_INFO"), "{e}"));
    }
    let dict: &[&[u8]] = &[
        b"\xff\xff",
        b"\x64\x00",
        b"\x65\x00",
        b"\x66\x00",
        b"\x5a\x00",
        b"\x5b\x00",
        b"\x5c\x00",
        b"\x1a",
        b"\x1b",
        b"\x1c",
        b"\x1d",
        b"\x63",
        b"\x80\x80\x80\x80\x80\x80\x80\x80\x01",
        b"\xff\xff\xff\xff\xff\xff\xff\xff\x01",
    ];
    // the target's input, the database and its logs mutated together
    let seeds: Vec<Vec<u8>> = logs.iter().map(|(w, c, d)| framed(w, c, d)).collect();
    smoke::run("duckdb_wal", &seeds, dict, 3000, exercise_wal);
    // one log alone mutated, next to its own database, since most of a framed input is the
    // database (smoke only: no cargo-fuzz target, so no seeds to write; a reproducer is a log)
    if bicraft_env::var_os("BICRAFT_FUZZ_SEED_DIR").is_none() {
        for (name, (wal, checkpoint, database)) in WAL_FIXTURES.iter().zip(&logs) {
            if ["walschema", "walstruct", "wal"].contains(name) {
                smoke::run(
                    &format!("duckdb_wal_log_{name}"),
                    std::slice::from_ref(wal),
                    dict,
                    3000,
                    |w| exercise_wal(&framed(w, checkpoint, database)),
                );
            }
            if *name == "cpheader" {
                smoke::run(
                    "duckdb_wal_checkpoint_cpheader",
                    std::slice::from_ref(checkpoint),
                    dict,
                    3000,
                    |c| exercise_wal(&framed(wal, c, database)),
                );
            }
        }
    }
}

// ------------------------------------------------------------------------------------------------
// Deterministic mutation engine. The same block is copied into every crate's `tests/fuzz_smoke.rs`
// (crates cannot share test code without a new crate); keep the copies identical. See
// docs/fuzzing.md.

#[allow(dead_code)]
mod smoke {
    use std::panic::{AssertUnwindSafe, catch_unwind};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    /// Slowest acceptable single input in a debug build: catches pathological slowness.
    const SLOW_INPUT: Duration = Duration::from_secs(3);
    /// No progress for this long is a hang: the watchdog saves the input and aborts the process.
    const HANG: Duration = Duration::from_secs(60);

    /// xorshift64: tiny, deterministic, good enough to pick mutations.
    pub struct Rng(u64);

    impl Rng {
        pub fn new(seed: u64) -> Self {
            Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
        }

        pub fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        pub fn below(&mut self, n: usize) -> usize {
            if n == 0 {
                0
            } else {
                (self.next() % n as u64) as usize
            }
        }
    }

    const INTERESTING: [u64; 16] = [
        0,
        1,
        2,
        0x7f,
        0x80,
        0xff,
        0x100,
        0x7fff,
        0x8000,
        0xffff,
        0x1_0000,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_ffff,
        0x7fff_ffff_ffff_ffff,
        u64::MAX,
    ];

    /// Applies 1–6 random mutations: bit flips, byte sets, truncation, insertion, deletion,
    /// interesting integers, splices and crossovers with other seeds, chunk copies and
    /// dictionary tokens.
    pub fn mutate(rng: &mut Rng, seeds: &[Vec<u8>], dict: &[&[u8]], data: &mut Vec<u8>, max_len: usize) {
        for _ in 0..1 + rng.below(6) {
            let len = data.len();
            match rng.below(11) {
                0 if len > 0 => {
                    let i = rng.below(len);
                    data[i] ^= 1 << rng.below(8);
                }
                1 if len > 0 => {
                    let i = rng.below(len);
                    data[i] = rng.next() as u8;
                }
                2 => data.truncate(rng.below(len + 1)),
                3 => {
                    let at = rng.below(len + 1);
                    let n = 1 + rng.below(16);
                    let bytes: Vec<u8> = (0..n).map(|_| rng.next() as u8).collect();
                    data.splice(at..at, bytes);
                }
                4 if len > 0 => {
                    let a = rng.below(len);
                    let b = (a + 1 + rng.below(64)).min(len);
                    data.drain(a..b);
                }
                5 if len > 0 => {
                    let bytes = INTERESTING[rng.below(INTERESTING.len())].to_le_bytes();
                    let width = [1usize, 2, 4, 8][rng.below(4)];
                    let at = rng.below(len);
                    for (k, b) in bytes.iter().take(width).enumerate() {
                        if let Some(slot) = data.get_mut(at + k) {
                            *slot = *b;
                        }
                    }
                }
                6 if !seeds.is_empty() => {
                    // Splice: overwrite a range with a slice of another seed.
                    let other = &seeds[rng.below(seeds.len())];
                    let from = rng.below(other.len() + 1);
                    let n = rng.below(other.len() - from + 1).min(256);
                    let at = rng.below(len + 1);
                    let end = (at + rng.below(256)).min(len);
                    data.splice(at..end, other[from..from + n].iter().copied());
                }
                7 if !seeds.is_empty() => {
                    // Crossover: our head, another seed's tail.
                    let other = &seeds[rng.below(seeds.len())];
                    data.truncate(rng.below(len + 1));
                    let from = rng.below(other.len() + 1);
                    data.extend_from_slice(&other[from..]);
                }
                8 if len > 1 => {
                    let a = rng.below(len);
                    let n = (1 + rng.below(64)).min(len - a);
                    let chunk = data[a..a + n].to_vec();
                    let at = rng.below(len + 1);
                    data.splice(at..at, chunk);
                }
                9 if !dict.is_empty() => {
                    let token = dict[rng.below(dict.len())];
                    let at = rng.below(len + 1);
                    data.splice(at..at, token.iter().copied());
                }
                10 if len > 0 => {
                    let i = rng.below(len);
                    data[i] = data[i].wrapping_add(rng.below(5) as u8).wrapping_sub(2);
                }
                _ => {}
            }
        }
        data.truncate(max_len);
    }

    struct Watch {
        progress: AtomicU64,
        done: AtomicBool,
        input: Mutex<Vec<u8>>,
    }

    fn fnv(s: &str) -> u64 {
        s.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3)
        })
    }

    fn save(target: &str, kind: &str, input: &[u8]) -> PathBuf {
        let path = std::env::temp_dir().join(format!("bicraft-fuzz-smoke-{target}-{kind}.bin"));
        let _ = std::fs::write(&path, input);
        path
    }

    /// `BICRAFT_FUZZ_SEED_DIR=<dir>` writes the seeds to `<dir>/<target>/` (how the cargo-fuzz
    /// corpus under `fuzz/corpus/` is generated).
    fn dump_seeds(target: &str, seeds: &[Vec<u8>]) {
        let Some(dir) = bicraft_env::var_os("BICRAFT_FUZZ_SEED_DIR") else {
            return;
        };
        let dir = PathBuf::from(dir).join(target);
        std::fs::create_dir_all(&dir).unwrap();
        for (i, s) in seeds.iter().enumerate() {
            std::fs::write(dir.join(format!("seed-{i:03}")), s).unwrap();
        }
    }

    fn watchdog(target: &str, watch: &Watch) {
        let mut last = u64::MAX;
        let mut since = Instant::now();
        while !watch.done.load(Ordering::Relaxed) {
            std::thread::sleep(Duration::from_millis(50));
            let now = watch.progress.load(Ordering::Relaxed);
            if now != last {
                last = now;
                since = Instant::now();
            } else if since.elapsed() > HANG {
                let input = watch.input.lock().map(|g| g.clone()).unwrap_or_default();
                let path = save(target, "hang", &input);
                eprintln!(
                    "{target}: no progress for {HANG:?}; input saved to {}",
                    path.display()
                );
                std::process::exit(1);
            }
        }
    }

    /// Runs every seed, then `iters` mutated inputs, through `exercise`. Fails on a panic or on
    /// an input slower than [`SLOW_INPUT`]; the offending input is saved under the temp dir.
    /// `BICRAFT_FUZZ_SMOKE_ITERS` overrides `iters`.
    pub fn run(target: &str, seeds: &[Vec<u8>], dict: &[&[u8]], iters: usize, exercise: impl Fn(&[u8])) {
        assert!(!seeds.is_empty(), "{target}: no seeds");
        dump_seeds(target, seeds);
        // `BICRAFT_FUZZ_REPLAY=<file>` runs one saved input (a reproducer) and nothing else.
        if let Some(path) = bicraft_env::var_os("BICRAFT_FUZZ_REPLAY") {
            exercise(&std::fs::read(path).unwrap());
            return;
        }
        let iters = bicraft_env::var("BICRAFT_FUZZ_SMOKE_ITERS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(iters);
        let max_len = seeds.iter().map(Vec::len).max().unwrap_or(0) * 2 + 64;
        let watch = Arc::new(Watch {
            progress: AtomicU64::new(0),
            done: AtomicBool::new(false),
            input: Mutex::new(Vec::new()),
        });
        let dog = {
            let watch = Arc::clone(&watch);
            let target = target.to_string();
            std::thread::spawn(move || watchdog(&target, &watch))
        };
        let mut rng = Rng::new(fnv(target));
        let start = Instant::now();
        let mut slowest = (Duration::ZERO, Vec::new());
        for i in 0..seeds.len() + iters {
            let input = match seeds.get(i) {
                Some(seed) => seed.clone(),
                None => {
                    let mut data = seeds[rng.below(seeds.len())].clone();
                    mutate(&mut rng, seeds, dict, &mut data, max_len);
                    data
                }
            };
            if let Ok(mut slot) = watch.input.lock() {
                slot.clone_from(&input);
            }
            let t = Instant::now();
            let outcome = catch_unwind(AssertUnwindSafe(|| exercise(&input)));
            let took = t.elapsed();
            watch.progress.fetch_add(1, Ordering::Relaxed);
            if outcome.is_err() {
                watch.done.store(true, Ordering::Relaxed);
                let path = save(target, "crash", &input);
                panic!(
                    "{target}: input #{i} panicked; reproducer saved to {}",
                    path.display()
                );
            }
            if took > slowest.0 {
                slowest = (took, input);
            }
        }
        watch.done.store(true, Ordering::Relaxed);
        let _ = dog.join();
        eprintln!(
            "{target}: {} inputs in {:.2?}, slowest {:.2?}",
            seeds.len() + iters,
            start.elapsed(),
            slowest.0
        );
        if slowest.0 > SLOW_INPUT {
            let path = save(target, "slow", &slowest.1);
            panic!(
                "{target}: one input took {:.2?} (budget {SLOW_INPUT:?}); saved to {}",
                slowest.0,
                path.display()
            );
        }
    }

    /// Splits `data` into `n` frames; all but the last carry a u32 LE length prefix (clamped to
    /// what is left). The fuzz targets use the same framing.
    pub fn frames(data: &[u8], n: usize) -> Vec<&[u8]> {
        let mut out = Vec::with_capacity(n);
        let mut rest = data;
        for _ in 1..n {
            let (len, tail) = match rest.split_first_chunk::<4>() {
                Some((l, t)) => (u32::from_le_bytes(*l) as usize, t),
                None => (0, &[][..]),
            };
            let len = len.min(tail.len());
            out.push(&tail[..len]);
            rest = &tail[len..];
        }
        out.push(rest);
        out
    }

    /// The inverse of [`frames`].
    pub fn frame(parts: &[&[u8]]) -> Vec<u8> {
        let mut out = Vec::new();
        for (i, p) in parts.iter().enumerate() {
            if i + 1 < parts.len() {
                out.extend_from_slice(&(p.len() as u32).to_le_bytes());
            }
            out.extend_from_slice(p);
        }
        out
    }

    /// Documents as `[u16 LE name length][name][u32 LE data length][data]`, repeated (lengths
    /// clamped, at most 4096 documents). The fuzz targets use the same encoding.
    pub fn docs(mut data: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut out = Vec::new();
        while !data.is_empty() && out.len() < 4096 {
            let (n, rest) = match data.split_first_chunk::<2>() {
                Some((l, t)) => (usize::from(u16::from_le_bytes(*l)), t),
                None => (0, &[][..]),
            };
            let n = n.min(rest.len());
            let name = String::from_utf8_lossy(&rest[..n]).into_owned();
            let rest = &rest[n..];
            let (m, rest) = match rest.split_first_chunk::<4>() {
                Some((l, t)) => (u32::from_le_bytes(*l) as usize, t),
                None => (0, &[][..]),
            };
            let m = m.min(rest.len());
            out.push((name, rest[..m].to_vec()));
            data = &rest[m..];
        }
        out
    }

    /// The inverse of [`docs`].
    pub fn pack_docs(docs: &[(String, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (name, data) in docs {
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
        out
    }

    /// Reads every file under `dir` as `(path relative to dir with '/' separators, bytes)`,
    /// sorted by path.
    pub fn read_tree(dir: &std::path::Path) -> Vec<(String, Vec<u8>)> {
        fn walk(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, Vec<u8>)>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let rel = path
                        .strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    out.push((rel, std::fs::read(&path).unwrap()));
                }
            }
        }
        let mut out = Vec::new();
        walk(dir, dir, &mut out);
        out.sort();
        out
    }

    /// JSON-ish tokens for text formats.
    pub const JSON_DICT: &[&[u8]] = &[
        b"{",
        b"}",
        b"[",
        b"]",
        b"\"",
        b":",
        b",",
        b"null",
        b"true",
        b"-1",
        b"1e999",
        b"0.5",
        b"\\u0000",
        b"\\\"",
        b"{\"\":",
        b"[[[[",
        b"\"name\"",
        b"\"config\"",
        b"\"expression\"",
    ];
}
