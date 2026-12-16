//! Fuzz smoke test: mutated backend message streams must give `Err` or messages, never a panic,
//! a hang or an unbounded allocation, read as PostgreSQL's and as Vertica's (its row
//! descriptions in both layouts). Mirrors the `pg_messages` cargo-fuzz target
//! (docs/fuzzing.md). IBM Netezza's messages are read as its connection reads them
//! (`netezza_messages`).

use bicraft_postgres::auth::Scram;
use bicraft_postgres::fake::{data_row, encode, error, row_description, vertica_row_description};
use bicraft_postgres::proto::{Backend, read_message};
use bicraft_postgres::types::{self, oid};

/// Reads every message of the stream; each `DataRow` is decoded against the last row
/// description, in both formats; SASL messages go through a SCRAM exchange; every message is
/// also parsed as a Vertica server's, with and without complex types. Shared logic with
/// the fuzz target.
fn exercise(data: &[u8]) {
    let mut rd = data;
    let mut fields = Vec::new();
    for _ in 0..10_000 {
        let Ok(m) = read_message(&mut rd, 1 << 20) else {
            break;
        };
        let _ = Backend::parse_vertica(&m, false);
        let _ = Backend::parse_vertica(&m, true);
        match Backend::parse(&m) {
            Ok(Backend::RowDescription(f)) => fields = f,
            Ok(Backend::DataRow(values)) => {
                for (v, f) in values.iter().zip(&fields) {
                    if let Some(b) = v {
                        let _ = types::decode(f.type_oid, 0, b);
                        let _ = types::decode(f.type_oid, 1, b);
                    }
                }
            }
            Ok(Backend::Auth(bicraft_postgres::proto::Auth::SaslContinue(d))) => {
                let mut s = Scram::with_nonce("abc");
                let _ = s.client_final(&d, "pw");
                let _ = s.verify(&d);
            }
            _ => {}
        }
    }
}

const TYPES: &[(&str, u32, &str)] = &[
    ("b", oid::BOOL, "t"),
    ("s", oid::INT2, "-7"),
    ("i", oid::INT4, "42"),
    ("l", oid::INT8, "-9000000000"),
    ("n", oid::NUMERIC, "-12345.6780"),
    ("f", oid::FLOAT4, "0.5"),
    ("d", oid::FLOAT8, "2.25"),
    ("t", oid::TEXT, "héllo"),
    ("v", oid::VARCHAR, "x"),
    ("c", oid::BPCHAR, "ab "),
    ("dt", oid::DATE, "2026-12-02"),
    ("ts", oid::TIMESTAMP, "2026-12-02 10:20:30.5"),
    ("tz", oid::TIMESTAMPTZ, "2026-12-02 10:20:30+00"),
    ("tm", oid::TIME, "10:20:30"),
    ("u", oid::UUID, "a0eebc99-9c0b-4ef8-bb6d-6bb9bd380a11"),
    ("by", oid::BYTEA, "\\x00ff"),
    ("j", oid::JSON, "{}"),
    ("jb", oid::JSONB, "{\"a\": 1}"),
];

/// Answers written with the fake server's builders: a result of every common type in both
/// formats, sign-in messages, an error.
fn seeds() -> Vec<Vec<u8>> {
    let columns: Vec<(String, u32)> = TYPES.iter().map(|(n, o, _)| (n.to_string(), *o)).collect();
    let mut out = Vec::new();
    for format in [0i16, 1] {
        let formats = vec![format; columns.len()];
        let mut s = row_description(&columns, &formats);
        let row: Vec<Option<Vec<u8>>> = TYPES
            .iter()
            .map(|(_, o, t)| Some(encode(*o, format, t)))
            .collect();
        s.extend(data_row(&row));
        s.extend(data_row(&vec![None; columns.len()]));
        s.extend_from_slice(b"C\0\0\0\x0dSELECT 2\0Z\0\0\0\x05I");
        out.push(s);
    }
    let mut sign_in = b"R\0\0\0\x0c\0\0\0\x05\x01\x02\x03\x04".to_vec();
    sign_in.extend_from_slice(b"R\0\0\0\x17\0\0\0\x0aSCRAM-SHA-256\0\0");
    let first = b"r=abcdef,s=QUJD,i=4096";
    sign_in.extend_from_slice(b"R");
    sign_in.extend_from_slice(&(8 + first.len() as i32).to_be_bytes());
    sign_in.extend_from_slice(&11i32.to_be_bytes());
    sign_in.extend_from_slice(first);
    sign_in.extend_from_slice(b"S\0\0\0\x19client_encoding\0UTF8\0K\0\0\0\x0c\0\0\0\x01\0\0\0\x02");
    sign_in.extend(error("FATAL", "28P01", "password authentication failed"));
    out.push(sign_in);
    // a Vertica answer: its row description, rows in text format, a SHA-512 sign-in request
    let mut vertica = vertica_row_description(&columns);
    let row: Vec<Option<Vec<u8>>> = TYPES.iter().map(|(_, o, t)| Some(encode(*o, 0, t))).collect();
    vertica.extend(data_row(&row));
    vertica.extend_from_slice(b"R\0\0\0\x20\0\x01\x02\0\x01\x02\x03\x04\0\0\0\x10");
    vertica.extend_from_slice(b"0123456789abcdef");
    out.push(vertica);
    out
}

#[test]
fn seeds_parse_and_decode() {
    for s in seeds() {
        exercise(&s);
        // every message of a seed frames and parses (the Vertica seed's as Vertica's)
        let mut rd = s.as_slice();
        while !rd.is_empty() {
            let m = read_message(&mut rd, 1 << 20).unwrap();
            Backend::parse(&m)
                .or_else(|_| Backend::parse_vertica(&m, false))
                .unwrap();
        }
    }
    // the seeds themselves read cleanly: every value of both rows decodes
    let s = &seeds()[1];
    let mut rd = s.as_slice();
    let Backend::RowDescription(fields) = Backend::parse(&read_message(&mut rd, 1 << 20).unwrap()).unwrap()
    else {
        panic!("no row description");
    };
    let Backend::DataRow(values) = Backend::parse(&read_message(&mut rd, 1 << 20).unwrap()).unwrap() else {
        panic!("no row");
    };
    for (v, f) in values.iter().zip(&fields) {
        types::decode(f.type_oid, 1, v.as_deref().unwrap()).unwrap();
    }
}

#[test]
fn pg_messages() {
    let seeds = seeds();
    let dict: &[&[u8]] = &[
        b"T",
        b"D",
        b"R",
        b"E",
        b"Z\0\0\0\x05I",
        b"\xFF\xFF\xFF\xFF",
        b"\x7F\xFF\xFF\xFF",
        b"\0\0\0\x0b",
        b"\0\0\x06\xa4",
        b"\0\0\0\x14",
        b"\xc0\0",
        b"\0\0\0\x0a",
    ];
    smoke::run("pg_messages", &seeds, dict, 20000, exercise);
}

/// Reads a stream of IBM Netezza's server messages as its connection does (tag, command number,
/// length, body; a binary row's record length after the length): each row description, record
/// description, binary record, text row and error is decoded, never panicking or hanging.
fn exercise_netezza(data: &[u8]) {
    use bicraft_postgres::nz_proto as nz;
    let mut rd = data;
    let mut fields = Vec::new();
    let mut desc: Option<nz::DbosDesc> = None;
    let take = |n: usize, rd: &mut &[u8]| -> Option<Vec<u8>> {
        let head = rd.get(..n)?.to_vec();
        *rd = rd.get(n..).unwrap_or_default();
        Some(head)
    };
    for _ in 0..10_000 {
        let Some(tag) = take(1, &mut rd) else { break };
        let Some(head) = take(8, &mut rd) else { break };
        let mut len = i32::from_be_bytes([head[4], head[5], head[6], head[7]]);
        if tag[0] == b'Y' {
            let Some(r) = take(4, &mut rd) else { break };
            len = i32::from_be_bytes([r[0], r[1], r[2], r[3]]);
        }
        let Ok(len) = usize::try_from(len) else { break };
        if len > 1 << 20 {
            break;
        }
        let Some(body) = take(len, &mut rd) else { break };
        match tag[0] {
            b'T' => fields = nz::row_description(&body).unwrap_or_default(),
            b'X' => desc = nz::dbos_description(&body).ok(),
            b'Y' => {
                if let Some(d) = &desc {
                    let _ = d.values(&body);
                }
            }
            b'D' => {
                let _ = nz::text_row(&body, fields.len(), &mut |v| {
                    if let Some(b) = v {
                        for f in &fields {
                            let _ = types::decode(nz::pg_type(f.type_oid), 0, b);
                        }
                    }
                });
            }
            _ => {
                let _ = nz::message_text(&body);
            }
        }
    }
}

/// Netezza answers written with the fake Netezza server's builders: a row description, a
/// record description and records of every type it writes, text rows, an error.
fn netezza_seeds() -> Vec<Vec<u8>> {
    use bicraft_postgres::fake::netezza::{self as nzfake, Col};
    let cols: Vec<(String, Col)> = [
        ("a", Col::Int1),
        ("b", Col::Int2),
        ("c", Col::Int4),
        ("d", Col::Int8),
        ("e", Col::Float8),
        ("f", Col::Bool),
        ("g", Col::Date),
        ("h", Col::Time),
        ("i", Col::Timestamp),
        ("j", Col::Numeric(9, 2)),
        ("k", Col::Numeric(18, 4)),
        ("l", Col::Numeric(38, 6)),
        ("m", Col::Char(3)),
        ("n", Col::Varchar),
        ("o", Col::NVarchar),
    ]
    .into_iter()
    .map(|(n, c)| (n.to_string(), c))
    .collect();
    let row: Vec<Option<String>> = [
        "-7",
        "300",
        "42",
        "-9000000000",
        "0.5",
        "t",
        "2026-12-02",
        "10:20:30",
        "2026-12-02 10:20:30.5",
        "-12.25",
        "12345.6789",
        "-1234567890123456789.123456",
        "ab",
        "héllo",
        "日本",
    ]
    .iter()
    .map(|t| Some(t.to_string()))
    .collect();
    let mut s = nzfake::frame(b'T', &nzfake::row_description(&cols));
    s.extend(nzfake::frame(b'X', &nzfake::dbos_description(&cols)));
    s.extend(nzfake::record_message(&nzfake::record(&cols, &row)));
    s.extend(nzfake::record_message(&nzfake::record(
        &cols,
        &vec![None; cols.len()],
    )));
    s.extend(nzfake::frame(b'D', &nzfake::text_row(&row)));
    s.extend(nzfake::frame(b'E', b"ERROR:  no\0"));
    s.extend(nzfake::frame(b'Z', &[]));
    vec![s]
}

#[test]
fn netezza_seeds_decode() {
    use bicraft_postgres::nz_proto as nz;
    let s = &netezza_seeds()[0];
    exercise_netezza(s);
    // the seed reads cleanly: the record description fits the row's, every record decodes
    let body = |at: usize| {
        let len = i32::from_be_bytes([s[at + 5], s[at + 6], s[at + 7], s[at + 8]]) as usize;
        (s[at + 9..at + 9 + len].to_vec(), at + 9 + len)
    };
    let (t, at) = body(0);
    let fields = nz::row_description(&t).unwrap();
    let (x, at) = body(at);
    let d = nz::dbos_description(&x).unwrap();
    assert_eq!(d.fields.len(), fields.len());
    let reclen = i32::from_be_bytes([s[at + 9], s[at + 10], s[at + 11], s[at + 12]]) as usize;
    let values = d.values(&s[at + 13..at + 13 + reclen]).unwrap();
    assert!(
        values
            .iter()
            .all(|v| *v != bicraft_data::connect::RemoteValue::Null)
    );
}

#[test]
fn netezza_messages() {
    let seeds = netezza_seeds();
    let dict: &[&[u8]] = &[
        b"T",
        b"X",
        b"Y",
        b"D",
        b"\xFF\xFF\xFF\xFF",
        b"\x7F\xFF\xFF\xFF",
        b"\0\0\x0f\xa0",
        b"\0\0\0\x10",
        b"\xff\xff",
    ];
    smoke::run("netezza_messages", &seeds, dict, 20000, exercise_netezza);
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
