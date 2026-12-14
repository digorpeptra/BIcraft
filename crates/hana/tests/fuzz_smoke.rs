//! Fuzz smoke test: mutated SAP HANA reply streams must give `Err` or values, never a panic, a
//! hang or an unbounded allocation. Every message is read with the size cap the connection uses,
//! then each part through its parser: result-set metadata, rows of the columns described so far
//! (every value decoder), errors, field lists, the server's sign-in data and its proof, option
//! lists. Mirrors the `hana_replies` cargo-fuzz target (docs/fuzzing.md).

use bicraft_hana::auth::{self, SCRAMPBKDF2SHA256, SCRAMSHA256, ServerData};
use bicraft_hana::fake::{Col, metadata_part, rows_part};
use bicraft_hana::proto::{
    self, Head, OptValue, Part, Rd, ServerError, attr, function, option, part, segment,
};
use bicraft_hana::types::{self, Meta, code};
use bicraft_hana::{cesu, types::decimal};

/// Reads every message of the stream and every part of each. Shared logic with the fuzz target.
fn exercise(data: &[u8]) {
    let mut rd = data;
    let mut meta: Vec<Meta> = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = proto::read(&mut rd, 1 << 20) else {
            break;
        };
        for p in &m.parts {
            match p.kind {
                part::RESULT_SET_METADATA => {
                    if let Ok(cols) = types::metadata(&p.data, p.args) {
                        meta = cols;
                    }
                }
                part::RESULT_SET if !meta.is_empty() => {
                    let mut r = Rd::new(&p.data);
                    for _ in 0..p.args {
                        if types::row(&mut r, &meta, 1 << 16).is_err() {
                            break;
                        }
                    }
                }
                part::ERROR => {
                    let _ = proto::parse_errors(&p.data, p.args);
                }
                part::AUTHENTICATION => {
                    for method in [SCRAMSHA256, SCRAMPBKDF2SHA256] {
                        let _ = auth::reply_proof(method, &p.data);
                    }
                    if let Ok(f) = proto::parse_fields(&p.data) {
                        for x in f {
                            for method in [SCRAMSHA256, SCRAMPBKDF2SHA256] {
                                let _ = auth::server_data(method, x);
                            }
                        }
                    }
                }
                part::CONNECT_OPTIONS => {
                    let _ = proto::parse_options(&p.data, p.args);
                }
                _ => {
                    let _ = cesu::decode(&p.data);
                    if let Ok(b) = <[u8; 16]>::try_from(p.data.get(..16).unwrap_or_default()) {
                        let _ = decimal(&b);
                    }
                }
            }
        }
    }
}

/// Every type the connector reads, with a value and a null.
fn columns() -> Vec<Col> {
    [
        code::TINYINT,
        code::SMALLINT,
        code::INT,
        code::BIGINT,
        code::DECIMAL,
        code::REAL,
        code::DOUBLE,
        code::NVARCHAR,
        code::VARBINARY,
        code::DATE,
        code::TIME,
        code::TIMESTAMP,
        code::LONGDATE,
        code::SECONDDATE,
        code::DAYDATE,
        code::SECONDTIME,
        code::BOOLEAN,
    ]
    .iter()
    .enumerate()
    .map(|(i, c)| Col::new(&format!("C{i}"), *c))
    .collect()
}

fn values() -> Vec<Option<String>> {
    [
        "7",
        "-3",
        "123456",
        "-9000000000",
        "-12.345",
        "1.5",
        "0.25",
        "Zoë 😀",
        "00ff10",
        "2026-12-13",
        "23:59:58.999",
        "2000-02-29 01:02:03.004",
        "2026-12-02 13:45:30.250",
        "1999-12-31 23:59:59",
        "0001-01-01",
        "12:00:00",
        "true",
    ]
    .iter()
    .map(|s| Some(s.to_string()))
    .collect()
}

/// A plausible reply stream: a sign-in answer, a connect answer, a result set over two
/// messages, an error.
fn seeds() -> Vec<Vec<u8>> {
    let reply = |f: u16| Head::Reply {
        kind: segment::REPLY,
        function: f,
    };
    let cols = columns();
    let rows = vec![values(), vec![None; cols.len()]];
    let server = auth::server_data_fields(&ServerData {
        salt: vec![1; 16],
        challenge: vec![2; 48],
        iterations: Some(15_000),
    })
    .unwrap();
    let auth_part = Part::new(
        part::AUTHENTICATION,
        1,
        proto::fields(&[SCRAMPBKDF2SHA256.as_bytes(), &server]).unwrap(),
    );
    let options = Part::new(
        part::CONNECT_OPTIONS,
        2,
        proto::options(&[
            (option::CLIENT_LOCALE, OptValue::Text("en_US".into())),
            (option::DATA_FORMAT_VERSION2, OptValue::Int(4)),
        ]),
    );
    let error = proto::error_part(&[ServerError {
        code: 259,
        position: 14,
        level: 1,
        state: "HY000".into(),
        text: "invalid table name".into(),
    }]);
    let proof = proto::fields(&[&[0x11; 32]]).unwrap();
    let connect_part = Part::new(
        part::AUTHENTICATION,
        1,
        proto::fields(&[SCRAMPBKDF2SHA256.as_bytes(), &proof]).unwrap(),
    );
    let mut stream = Vec::new();
    stream.extend(proto::encode(0, 0, reply(function::NIL), &[auth_part]).unwrap());
    stream.extend(proto::encode(9, 1, reply(function::CONNECT), &[connect_part, options]).unwrap());
    stream.extend(
        proto::encode(
            9,
            2,
            reply(function::SELECT),
            &[
                metadata_part(&cols),
                Part::new(part::RESULT_SET_ID, 1, 5u64.to_le_bytes().to_vec()),
                rows_part(&cols, &rows, 0).unwrap(),
            ],
        )
        .unwrap(),
    );
    stream.extend(
        proto::encode(
            9,
            3,
            reply(function::FETCH),
            &[rows_part(&cols, &rows, attr::LAST_PACKET).unwrap()],
        )
        .unwrap(),
    );
    let err = Head::Reply {
        kind: segment::ERROR,
        function: function::NIL,
    };
    stream.extend(proto::encode(9, 4, err, &[error]).unwrap());

    // decimals at the ends of decimal128's exponent range and past it (each once rendered as
    // thousands of digits or misread)
    let dec = [Col::new("D", code::DECIMAL)];
    let mut values = Vec::new();
    for biased in [0u128, 12_287, 12_288, 0x3FFF] {
        values.extend_from_slice(&(7u128 | (biased << 113)).to_le_bytes());
    }
    let mut decimals = Part::new(part::RESULT_SET, 4, values);
    decimals.attributes = attr::LAST_PACKET;
    let edges = proto::encode(
        9,
        2,
        reply(function::SELECT),
        &[
            metadata_part(&dec),
            Part::new(part::RESULT_SET_ID, 1, 6u64.to_le_bytes().to_vec()),
            decimals,
        ],
    )
    .unwrap();

    // headers that claim huge lengths and counts
    let mut huge = vec![0u8; 32];
    huge[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut counts = vec![0u8; 32];
    counts[12..16].copy_from_slice(&64u32.to_le_bytes());
    counts[20..22].copy_from_slice(&i16::MAX.to_le_bytes());
    counts.extend([0xFF; 64]);
    vec![stream, edges, huge, counts]
}

#[test]
fn the_seed_stream_reads_whole() {
    let seed = &seeds()[0];
    let mut rd = seed.as_slice();
    let mut messages = 0;
    let mut meta = Vec::new();
    let mut rows = 0;
    while let Ok(m) = proto::read(&mut rd, 1 << 20) {
        messages += 1;
        if let Some(p) = m.part(part::RESULT_SET_METADATA) {
            meta = types::metadata(&p.data, p.args).unwrap();
        }
        if let Some(p) = m.part(part::RESULT_SET) {
            let mut r = Rd::new(&p.data);
            for _ in 0..p.args {
                types::row(&mut r, &meta, 1 << 16).unwrap();
                rows += 1;
            }
            assert_eq!(r.rest(), 0);
        }
    }
    assert_eq!((messages, rows, meta.len()), (5, 4, columns().len()));
}

#[test]
fn hana_replies() {
    let seeds = seeds();
    let dict: &[&[u8]] = &[
        b"\xff\xff\xff\xff",
        b"\xf6",
        b"\xf7",
        b"\x30",
        b"\x21",
        b"\x05",
        b"\x06",
        b"\x70",
        b"\x80\x80",
        SCRAMSHA256.as_bytes(),
        SCRAMPBKDF2SHA256.as_bytes(),
    ];
    smoke::run("hana_replies", &seeds, dict, 20000, exercise);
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
