//! Fuzz smoke test (M7.3): mutated JSON-RPC lines must get a reply or be ignored, never panic,
//! hang or exhaust memory. Mirrors the `mcp_handle` cargo-fuzz target (docs/fuzzing.md). Also the
//! `http_request` target: request heads through the HTTP endpoint's parsing, routing and
//! authentication.
//!
//! Each input is a session: one message per line, on a fresh server. Messages that could touch
//! the file system (open/save/project tools and `file.*` / `project.*` commands, or any `path` /
//! `dir` argument) are dropped before they reach the server, so fuzzing never writes files.

use bicraft_mcp::{Server, handle};
use serde_json::{Value, json};

/// Substrings (ASCII case-insensitive, in any decoded JSON key or string) that mark a message
/// able to reach the file system. Shared with the fuzz target.
const FS_WORDS: &[&str] = &["open", "inspect", "save", "project", "file", "path", "dir"];

fn touches_fs(v: &Value) -> bool {
    let bad = |s: &str| {
        let s = s.to_ascii_lowercase();
        FS_WORDS.iter().any(|w| s.contains(w))
    };
    match v {
        Value::String(s) => bad(s),
        Value::Array(a) => a.iter().any(touches_fs),
        Value::Object(o) => o.iter().any(|(k, v)| bad(k) || touches_fs(v)),
        _ => false,
    }
}

/// Runs one session. Shared logic with the `mcp_handle` fuzz target.
fn session(data: &[u8]) {
    let text = String::from_utf8_lossy(data);
    let mut server = Server::new();
    for line in text.split('\n').take(64) {
        if let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && touches_fs(&v)
        {
            continue;
        }
        if let Some(reply) = handle(&mut server, line) {
            assert!(
                serde_json::from_str::<Value>(&reply).is_ok(),
                "reply is JSON: {reply}"
            );
        }
    }
}

fn call(id: i64, name: &str, args: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": {"name": name, "arguments": args}})
}

fn lines(msgs: &[Value]) -> Vec<u8> {
    msgs.iter()
        .map(Value::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        .into_bytes()
}

fn seeds() -> Vec<Vec<u8>> {
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": {"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "fuzz", "version": "0"}}});
    let initialized = json!({"jsonrpc": "2.0", "method": "notifications/initialized"});
    let model = vec![
        init.clone(),
        initialized.clone(),
        call(2, "new_model", json!({"name": "M"})),
        call(
            3,
            "add_table",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": "let x = 1 in x"}}),
        ),
        call(
            4,
            "add_column",
            json!({"table": "Sales", "name": "Amount", "data_type": "decimal"}),
        ),
        call(
            5,
            "add_column",
            json!({"table": "Sales", "name": "Qty", "data_type": "int64", "expression": "1"}),
        ),
        call(
            6,
            "add_measure",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        call(
            7,
            "set_measure",
            json!({"name": "Total", "new_name": "Total Sales", "update_report": true}),
        ),
        call(
            8,
            "validate_dax",
            json!({"expression": "CALCULATE([Total Sales], Sales[Qty] > 1)", "table": "Sales"}),
        ),
        call(9, "validate_model", json!({})),
        call(10, "model_summary", json!({})),
        call(
            11,
            "add_relationship",
            json!({"from": "Sales[Qty]", "to": "Sales[Amount]"}),
        ),
    ];
    let report = vec![
        init.clone(),
        call(2, "new_model", json!({"name": "M"})),
        call(3, "add_table", json!({"name": "T"})),
        call(
            4,
            "add_column",
            json!({"table": "T", "name": "C", "data_type": "string"}),
        ),
        call(
            5,
            "add_page",
            json!({"display_name": "Page 1", "width": 1280, "height": 720}),
        ),
        call(6, "report_summary", json!({})),
        call(
            7,
            "add_visual",
            json!({"page": "Page 1", "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 50,
            "fields": [{"role": "Values", "field": "T[C]"}]}),
        ),
        call(8, "validate_report", json!({})),
        call(
            9,
            "validate_dax_query",
            json!({"query": "EVALUATE SUMMARIZECOLUMNS(T[C]) ORDER BY T[C]"}),
        ),
    ];
    let commands = vec![
        init.clone(),
        json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}),
        call(3, "list_commands", json!({"filter": "measure"})),
        call(
            4,
            "run_command",
            json!({"command": "model.new", "params": {"name": "M"}}),
        ),
        call(
            5,
            "batch",
            json!({"commands": [
                {"command": "table.add", "params": {"name": "T"}},
                {"command": "column.add", "params": {"table": "T", "name": "C", "data_type": "int64"}},
                {"command": "measure.add", "params": {"table": "T", "name": "m", "expression": "SUM(T[C])"}},
                {"command": "measure.move", "params": {"name": "m", "table": "T"}},
                {"command": "role.add", "params": {"name": "R"}},
                {"command": "dax.validate", "params": {"expression": "1 +"}}
            ]}),
        ),
        json!([{"jsonrpc": "2.0", "id": 6, "method": "ping"}, {"jsonrpc": "2.0", "id": 7, "method": "nope"}]),
        json!({"jsonrpc": "2.0", "id": null, "method": "tools/call"}),
    ];
    vec![
        lines(&model),
        lines(&report),
        lines(&commands),
        b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}".to_vec(),
    ]
}

#[test]
fn mcp_handle() {
    let mut dict = smoke::JSON_DICT.to_vec();
    dict.extend_from_slice(&[
        &b"\n"[..],
        b"\"method\":\"tools/call\"",
        b"\"arguments\":{}",
        b"\"id\":",
        b"\"force\":true",
    ]);
    smoke::run("mcp_handle", &seeds(), &dict, 2000, session);
}

// ------------------------------------------------------------------------------------------------
// http_request: one request head through the HTTP endpoint's parsing, routing and authentication
// (`bicraft_mcp::http::fuzz_request`, the `http_request` cargo-fuzz target)

/// Shared logic with the `http_request` fuzz target: a head that parses has a rooted path, at
/// most the server's header count, and no control byte (a tab aside) in any header value.
fn exercise_head(data: &[u8]) {
    if let Some(head) = bicraft_mcp::http::fuzz_request(data) {
        assert!(head.path.starts_with('/'), "{head:?}");
        assert!(head.headers.len() <= 64, "{head:?}");
        for (name, value) in &head.headers {
            assert!(
                !value.bytes().any(|b| b < b' ' && b != b'\t'),
                "a control byte passed in {name}: {value:?}"
            );
        }
    }
}

fn http_seeds() -> Vec<Vec<u8>> {
    let token = bicraft_mcp::http::FUZZ_TOKEN;
    let cookie = "0123456789abcdef".repeat(4);
    vec![
        format!(
            "POST /w/a/mcp HTTP/1.1\r\nHost: localhost:7878\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json, text/event-stream\r\n\
             MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\n\
             Mcp-Name: =?base64?bGlzdF9jb21tYW5kcw==?=\r\nContent-Length: 2\r\n\r\n{{}}"
        ),
        "GET /w/a/files/dir/Ventes%20%C3%A9t%C3%A9.pbix HTTP/1.1\r\nHost: localhost\r\n\
         X-Forwarded-User: ana\r\nX-Forwarded-Email: ana@example.com\r\nX-Forwarded-Groups: bi,ops\r\n\r\n"
            .to_string(),
        format!(
            "GET /w/a/view/api/state?v=0123456789abcdef0123456789abcdef HTTP/1.1\r\nHost: localhost\r\n\
             Cookie: theme=dark; bicraft_view={cookie}\r\nSec-Fetch-Site: same-origin\r\n\r\n"
        ),
        "POST /w/a/mcp/view/0123456789abcdef0123456789abcdef HTTP/1.0\nHost: [::1]\n\
         Authorization: Bearer eyJhbGciOiJIUzI1NiJ9.eyJpc3MiOiJodHRwczovL2lzc3Vlci5leGFtcGxlIn0.c2ln\n\n"
            .to_string(),
        "PUT /w/a/files/..%2F..%2Fetc%2Fpasswd HTTP/1.1\r\nHost: localhost\r\nOverwrite: T\r\n\
         Content-Length: 0\r\n\r\n"
            .to_string(),
        "GET /.well-known/oauth-protected-resource/w/a/mcp HTTP/1.1\r\nHost: localhost\r\n\r\n".to_string(),
    ]
    .into_iter()
    .map(String::into_bytes)
    .collect()
}

#[test]
fn http_request() {
    let dict: &[&[u8]] = &[
        b"\r\n",
        b"\n",
        b": ",
        b"\r",
        b"\0",
        b"\t",
        b"%2F",
        b"%00",
        b"%C3%A9",
        b"..",
        b"\\",
        b"Bearer ",
        b"Basic ",
        b"Content-Length: ",
        b"Transfer-Encoding: chunked",
        b"Host: localhost",
        b"Cookie: bicraft_view=",
        b"X-Forwarded-User: ",
        b"=?base64?",
        b"?=",
        b"/w/a/",
        b"files/",
        b"view/",
        b"/mcp",
        b"HTTP/1.1",
    ];
    smoke::run("http_request", &http_seeds(), dict, 20_000, exercise_head);
}

#[test]
fn fs_messages_are_filtered() {
    for name in ["open_file", "inspect_file", "save", "save_as", "new_project"] {
        assert!(touches_fs(&call(1, name, json!({}))));
    }
    assert!(touches_fs(&call(
        1,
        "run_command",
        json!({"command": "FILE.SAVE_AS"})
    )));
    assert!(touches_fs(&json!([{"params": {"x": {"Path": "a"}}}])));
    assert!(!touches_fs(&call(1, "add_page", json!({"display_name": "P"}))));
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
