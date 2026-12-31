//! A server refreshed for six weeks (G518): an outside scheduler calls `model.refresh` twice a day
//! on two workspaces of one server, a PBIP project and a PBIX file, while the server's own clock
//! is moved on (never the machine's). The weeks hold both changes of summer time, two ends of
//! month, and a source that hangs, is slow, refuses its password, renames a column, comes back empty; a
//! restart in the middle of a refresh; a file that cannot be written. After every refresh a reader reads the last
//! good rows and their date; at the end files, open handles and reserved memory are as they
//! were after the first days.
//!
//! One test in its binary on purpose: the clocks are the process's.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{Access, AuthConfig, Authenticator, Grant};
use bicraft_engine::{LocalClock, Session, set_local_clock, set_utc_clock};
use bicraft_locale::calendar::days_from_civil;
use bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
use bicraft_mcp::{HttpConfig, HttpServer};
use serde_json::{Value, json};
use tempdir::TempDir;

const HOUR: i64 = 3_600_000;
const DAYS: i64 = 42;

/// What the web source answers.
#[derive(Clone, Debug, PartialEq)]
enum Web {
    Value(i64),
    /// The request is read, nothing is ever answered.
    Hang,
    /// The password expired.
    Unauthorized,
}

/// Answers a request with what the source holds now.
fn reply(c: &mut TcpStream, now: &Web) {
    let (status, body) = match now {
        Web::Value(v) => ("200 OK", format!("Rate\n{v}\n")),
        Web::Unauthorized | Web::Hang => ("401 Unauthorized", String::new()),
    };
    let _ = c.write_all(
        format!(
            "HTTP/1.1 {status}\r\nContent-Type: text/csv\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    );
}

/// A small web source: one CSV of one row.
struct Source {
    addr: SocketAddr,
    now: Arc<Mutex<Web>>,
    hits: Arc<AtomicUsize>,
    /// The connections left without an answer.
    hung: Arc<Mutex<Vec<TcpStream>>>,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Source {
    fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let now = Arc::new(Mutex::new(Web::Value(0)));
        let (hits, stop) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicBool::new(false)));
        let hung = Arc::new(Mutex::new(Vec::new()));
        let waiting = Arc::clone(&hung);
        let (n, h, s) = (Arc::clone(&now), Arc::clone(&hits), Arc::clone(&stop));
        let thread = std::thread::spawn(move || {
            for conn in listener.incoming() {
                if s.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut c) = conn else { continue };
                let _ = c.set_read_timeout(Some(Duration::from_secs(2)));
                let (mut head, mut buf) = (Vec::new(), [0u8; 1024]);
                while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                    match c.read(&mut buf) {
                        Ok(k) if k > 0 => head.extend_from_slice(&buf[..k]),
                        _ => break,
                    }
                }
                if head.is_empty() {
                    continue;
                }
                h.fetch_add(1, Ordering::SeqCst);
                let answer = n.lock().unwrap().clone();
                match answer {
                    Web::Hang => waiting.lock().unwrap().push(c),
                    other => reply(&mut c, &other),
                }
            }
        });
        Self {
            addr,
            now,
            hits,
            hung,
            stop,
            thread: Some(thread),
        }
    }
    fn set(&self, w: Web) {
        *self.now.lock().unwrap() = w;
    }
    /// Answers the requests left waiting, and those to come, with `w`.
    fn release(&self, w: Web) {
        self.set(w.clone());
        for mut c in self.hung.lock().unwrap().drain(..) {
            reply(&mut c, &w);
        }
    }
    /// Waits for the first request.
    fn wait_for_a_request(&self) {
        let since = Instant::now();
        while self.hits.load(Ordering::SeqCst) == 0 {
            assert!(since.elapsed() < Duration::from_secs(60), "no request came");
            std::thread::sleep(Duration::from_millis(5));
        }
    }
    /// The requests received since the last call.
    fn taken(&self) -> usize {
        self.hits.swap(0, Ordering::SeqCst)
    }
}

impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn exec(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn m_path(p: &Path) -> String {
    // M text has no escape for a backslash
    p.display().to_string()
}

fn csv_query(file: &Path) -> String {
    format!(
        "let S = Csv.Document(File.Contents(\"{}\"), [Delimiter=\",\", Encoding=65001]), \
         P = Table.PromoteHeaders(S, [PromoteAllScalars=true]), \
         T = Table.TransformColumnTypes(P, {{{{\"Units\", Int64.Type}}}}) in T",
        m_path(file)
    )
}

fn write_units(ws: &Path, header: &str, v: i64) {
    std::fs::write(ws.join("data").join("units.csv"), format!("{header}\n{v}\n")).unwrap();
}

/// Workspace `ws`: a model whose tables read a CSV file, `web` web tables and the clock, saved
/// as `file`.
fn build(ws: &Path, file: &str, web: SocketAddr, webs: usize) {
    std::fs::create_dir_all(ws.join("data")).unwrap();
    write_units(ws, "Units", 0);
    let ws = ws.canonicalize().unwrap();
    let mut s = Session::new();
    exec(&mut s, "model.new", json!({"name": "Shop"}));
    // as many at once whatever the machine: the tables being read when a source refuses are each told
    exec(&mut s, "model.set", json!({"parallel_loading": 4}));
    exec(
        &mut s,
        "table.import",
        json!({"name": "Sales", "m": csv_query(&ws.join("data").join("units.csv")), "data_root": ws.join("data")}),
    );
    for i in 0..webs {
        exec(
            &mut s,
            "table.add",
            json!({"name": format!("Rates{i}"), "partition": {"source_type": "m", "expression": format!(
                "let S = Csv.Document(Web.Contents(\"http://{web}/\", [RelativePath=\"rates{i}.csv\", Timeout=#duration(0,0,0,5)]), [Delimiter=\",\", Encoding=65001]), \
                 P = Table.PromoteHeaders(S, [PromoteAllScalars=true]), \
                 T = Table.TransformColumnTypes(P, {{{{\"Rate\", Int64.Type}}}}) in T"
            )}}),
        );
        exec(
            &mut s,
            "column.add",
            json!({"table": format!("Rates{i}"), "name": "Rate", "data_type": "int64", "source_column": "Rate"}),
        );
    }
    exec(
        &mut s,
        "table.import",
        json!({"name": "Stamp", "m": "#table(type table [At = datetime], {{DateTime.LocalNow()}})"}),
    );
    let mut save = json!({"path": ws.join(file)});
    if file.ends_with(".pbix") {
        // its web tables are read by the first refresh
        save["empty_tables"] = json!(true);
    }
    exec(&mut s, "file.save_as", save);
}

struct Tokens {
    editor: String,
    reader: String,
}

fn start(root: &Path, t: &Tokens, web: SocketAddr) -> HttpServer {
    let mut auth = AuthConfig::default();
    let entries: Vec<Value> = [("ed", &t.editor), ("rd", &t.reader)]
        .iter()
        .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
        .collect();
    auth.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    for (g, access) in [("token:ed=a,b", Access::Editor), ("token:rd=a,b", Access::Reader)] {
        auth.acl.grants.push(Grant::parse_text_as(g, access).unwrap());
    }
    let config = HttpConfig {
        auth: Some(Arc::new(Authenticator::new(auth).unwrap())),
        allow_network: true,
        connect_near: vec![web],
        ..HttpConfig::default()
    };
    HttpServer::start("127.0.0.1:0".parse().unwrap(), root, config).unwrap()
}

/// Sends a tool call and gives the open connection.
fn send(addr: SocketAddr, token: &str, ws: &str, tool: &str, args: &Value) -> TcpStream {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": tool, "arguments": args, "_meta": {
            "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
    s.write_all(
        format!(
            "POST /w/{ws}/mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {token}\r\n\
             Content-Type: application/json\r\nAccept: application/json\r\n\
             MCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: {tool}\r\n\
             Content-Length: {}\r\n\r\n{body}",
            body.len()
        )
        .as_bytes(),
    )
    .unwrap();
    s
}

/// The tool's result object; `Err` when the server did not answer 200.
fn call(addr: SocketAddr, token: &str, ws: &str, tool: &str, args: Value) -> Result<Value, String> {
    let mut out = String::new();
    let _ = send(addr, token, ws, tool, &args).read_to_string(&mut out);
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    if !head.starts_with("HTTP/1.1 200") {
        return Err(out);
    }
    Ok(serde_json::from_str::<Value>(body).map_err(|e| format!("{e}: {body}"))?["result"].clone())
}

const CONNECT: [&str; 1] = ["web"];

fn refresh_args() -> Value {
    json!({"allow_connectors": CONNECT, "data_root": "data"})
}

fn refresh(addr: SocketAddr, t: &Tokens, ws: &str, extra: &[(&str, Value)]) -> Result<Value, String> {
    let mut args = refresh_args();
    for (k, v) in extra {
        args[*k] = v.clone();
    }
    let r = call(addr, &t.editor, ws, "refresh_model", args)?;
    if r["isError"] == json!(true) {
        return Err(r["structuredContent"]["error"]
            .as_str()
            .unwrap_or_default()
            .to_string());
    }
    Ok(r["structuredContent"].clone())
}

/// What a reader sees: the units, the rates' sum over the web tables, the local time of the
/// refresh, and when each table was refreshed (UTC), in days since 1899-12-30.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    units: Option<f64>,
    rates: Option<f64>,
    stamp: String,
    at: Vec<(String, String)>,
}

fn read(addr: SocketAddr, t: &Tokens, ws: &str, webs: usize) -> Result<Seen, String> {
    let rates: Vec<String> = (0..webs).map(|i| format!("SUM(Rates{i}[Rate])")).collect();
    let q = format!(
        "EVALUATE ROW(\"u\", SUM(Sales[Units]), \"r\", {}, \"s\", FORMAT(MAX(Stamp[At]), \"yyyy-mm-dd hh:nn\"))\n\
         EVALUATE SELECTCOLUMNS(INFO.PARTITIONS(), \"t\", [Name], \"at\", FORMAT([RefreshedTime], \"yyyy-mm-dd hh:nn\"))",
        rates.join(" + ")
    );
    let r = call(addr, &t.reader, ws, "evaluate_dax_query", json!({"query": q}))?;
    if r["isError"] == json!(true) {
        return Err(r.to_string());
    }
    let s = &r["structuredContent"];
    let row = &s["results"][0]["rows"][0];
    let mut at: Vec<(String, String)> = s["results"][1]["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|x| {
            (
                x["[t]"].as_str().unwrap_or_default().to_string(),
                x["[at]"].as_str().unwrap_or_default().to_string(),
            )
        })
        .collect();
    at.sort();
    Ok(Seen {
        units: row["[u]"].as_f64(),
        rates: row["[r]"].as_f64(),
        stamp: row["[s]"].as_str().unwrap_or_default().to_string(),
        at,
    })
}

/// Every file under `dir`, relative.
fn files(dir: &Path) -> Vec<String> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(at).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                out.push(p.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    let mut out = Vec::new();
    walk(dir, dir, &mut out);
    out.sort();
    out
}

/// Handles the process has open (Linux; 0 elsewhere).
fn handles() -> usize {
    std::fs::read_dir("/proc/self/fd").map_or(0, Iterator::count)
}

/// The simulated zone: UTC+1, but UTC from 7 February to 14 March 2027, as Morocco leaves and
/// takes back its summer time around Ramadan: both changes within the six weeks.
fn offset_at(unix_ms: i64) -> i32 {
    let at = |m, d| days_from_civil(2027, m, d) * 24 * HOUR;
    if (at(2, 7) + 2 * HOUR..at(3, 14) + 2 * HOUR).contains(&unix_ms) {
        0
    } else {
        60
    }
}

/// `yyyy-mm-dd hh:nn` of Unix milliseconds.
fn text(unix_ms: i64) -> String {
    let (y, m, d) = bicraft_locale::calendar::civil_from_days(unix_ms.div_euclid(24 * HOUR));
    let min = unix_ms.rem_euclid(24 * HOUR) / 60_000;
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", min / 60, min % 60)
}

/// A workspace of the simulation and what its readers must see.
struct Ws {
    id: &'static str,
    dir: PathBuf,
    file: &'static str,
    webs: usize,
    good: Option<Seen>,
}

impl Ws {
    /// What a whole refresh at `slot` shows.
    fn seen_at(&self, slot: i64, local: i64, utc: i64) -> Seen {
        let mut names: Vec<String> = (0..self.webs).map(|i| format!("Rates{i}")).collect();
        names.extend(["Sales".to_string(), "Stamp".to_string()]);
        names.sort();
        Seen {
            units: Some(slot as f64),
            rates: Some(slot as f64 * self.webs as f64),
            stamp: text(local),
            at: names.into_iter().map(|n| (n, text(utc))).collect(),
        }
    }
}

/// What happens at a slot (two a day, from 0).
fn fault(slot: i64) -> Option<&'static str> {
    Some(match slot {
        10 => "hang",
        14 => "slow",
        20..=23 => "password",
        30 => "renamed",
        36 => "empty",
        44 => "restart",
        54 if cfg!(target_os = "linux") => "blocked",
        60 => "partial",
        _ => return None,
    })
}

#[test]
fn six_weeks_of_refreshes_keep_readers_on_the_last_good_data() {
    let first = days_from_civil(2027, 2, 1) * 24 * HOUR;
    let clock = Arc::new(AtomicI64::new(first));
    let c = Arc::clone(&clock);
    set_utc_clock(Some(Arc::new(move || c.load(Ordering::SeqCst))));
    set_local_clock(LocalClock::Zone(Arc::new(|ms| Some(offset_at(ms)))));

    let dir = TempDir::new("weeks");
    let web = Source::start();
    let mut all = [
        Ws {
            id: "a",
            dir: dir.path().join("a"),
            file: "Shop.pbip",
            webs: 12,
            good: None,
        },
        Ws {
            id: "b",
            dir: dir.path().join("b"),
            file: "Shop.pbix",
            webs: 12,
            good: None,
        },
    ];
    for w in &all {
        build(&w.dir, w.file, web.addr, w.webs);
    }
    web.taken();
    let t = Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
    };
    let mut server = start(dir.path(), &t, web.addr);
    let open = |server: &HttpServer, all: &[Ws]| {
        for w in all {
            let r = call(
                server.addr(),
                &t.editor,
                w.id,
                "open_file",
                json!({"path": w.file, "data_root": "data"}),
            )
            .unwrap();
            assert_eq!(r["isError"], false, "{r}");
        }
    };
    open(&server, &all);

    let mut level: Option<(Vec<Vec<String>>, usize, usize)> = None;
    let mut wrong: Vec<String> = Vec::new();
    for slot in 0..DAYS * 2 {
        // the scheduler's local time: 06:00 and 18:00, whatever the season
        let local = first + slot / 2 * 24 * HOUR + if slot % 2 == 0 { 6 } else { 18 } * HOUR;
        let utc = [0, 60]
            .iter()
            .map(|m| local - i64::from(*m) * 60_000)
            .find(|u| u + i64::from(offset_at(*u)) * 60_000 == local)
            .unwrap();
        clock.store(utc, Ordering::SeqCst);
        let what = fault(slot);
        for w in &mut all {
            web.set(match what {
                Some("hang" | "slow" | "restart") => Web::Hang,
                Some("password") => Web::Unauthorized,
                _ => Web::Value(slot),
            });
            let at = format!("slot {slot} ({}, {what:?}), workspace {}", text(utc), w.id);
            match what {
                Some("empty") => std::fs::write(w.dir.join("data").join("units.csv"), "").unwrap(),
                Some("renamed") => write_units(&w.dir, "Quantity", slot),
                _ => write_units(&w.dir, "Units", slot),
            }
            let a = server.addr();
            let tmp = if w.file.ends_with(".pbip") {
                w.dir.join("Shop.SemanticModel/.pbi/bicraft-data.bin.bicraft-tmp")
            } else {
                w.dir.join("Shop.pbix.bicraft-tmp")
            };
            // the refresh cannot write its file: a folder has the name of the temporary one
            if what == Some("blocked") {
                std::fs::create_dir(&tmp).unwrap();
            }
            if what == Some("restart") {
                // the server goes while the source keeps the refresh waiting
                let running = send(a, &t.editor, w.id, "refresh_model", &refresh_args());
                web.wait_for_a_request();
                drop(running);
                std::thread::scope(|s| {
                    s.spawn(|| {
                        std::thread::sleep(Duration::from_millis(200));
                        web.release(Web::Unauthorized);
                    });
                    drop(server);
                });
                server = start(dir.path(), &t, web.addr);
                call(
                    server.addr(),
                    &t.editor,
                    w.id,
                    "open_file",
                    json!({"path": w.file, "data_root": "data"}),
                )
                .unwrap();
                let other = if w.id == "a" { "b" } else { "a" };
                let file = if w.id == "a" { "Shop.pbix" } else { "Shop.pbip" };
                call(
                    server.addr(),
                    &t.editor,
                    other,
                    "open_file",
                    json!({"path": file, "data_root": "data"}),
                )
                .unwrap();
            } else if matches!(what, Some("hang" | "slow")) {
                // a reader reads while the refresh waits for its source
                let running = send(a, &t.editor, w.id, "refresh_model", &refresh_args());
                web.wait_for_a_request();
                let seen = read(a, &t, w.id, w.webs);
                // the refresh still runs: the read did not wait for it
                running.set_read_timeout(Some(Duration::from_millis(1))).unwrap();
                let over = matches!(running.peek(&mut [0u8; 1]), Ok(n) if n > 0);
                if over || seen.as_ref().ok() != w.good.as_ref() {
                    wrong.push(format!("{at}: a reader waited ({over}) or read {seen:?}"));
                }
                running.set_read_timeout(Some(Duration::from_secs(90))).unwrap();
                match (what, w.id) {
                    // it answers in the end: the file is replaced beside the reader's copy of it
                    (Some("slow"), _) => {
                        web.release(Web::Value(slot));
                        w.good = Some(w.seen_at(slot, local, utc));
                    }
                    // the first workspace's refresh ends by its queries' own time limit
                    (_, "a") => {}
                    _ => web.release(Web::Unauthorized),
                }
                let mut out = String::new();
                let mut running = running;
                let _ = running.read_to_string(&mut out);
                if out.contains("nothing was refreshed") != (what == Some("hang")) {
                    wrong.push(format!("{at}: {out}"));
                }
            } else if what == Some("partial") {
                let r = refresh(a, &t, w.id, &[("tables", json!(["Sales"]))]);
                match r {
                    Err(e) => wrong.push(format!("{at}: {e}")),
                    Ok(_) => {
                        if let Some(g) = &mut w.good {
                            g.units = Some(slot as f64);
                            for (name, when) in &mut g.at {
                                if name == "Sales" {
                                    *when = text(utc);
                                }
                            }
                        }
                    }
                }
            } else {
                let r = refresh(a, &t, w.id, &[]);
                match (what, r) {
                    (None, Ok(_)) => {
                        w.good = Some(w.seen_at(slot, local, utc));
                    }
                    (None, Err(e)) => wrong.push(format!("{at}: {e}")),
                    (Some(_), Ok(v)) => wrong.push(format!("{at}: the refresh succeeded: {v}")),
                    (Some(f), Err(e)) => {
                        let says = match f {
                            "password" => "(401 ",
                            "blocked" => "folder",
                            _ => "Units",
                        };
                        if !e.contains(says) {
                            wrong.push(format!("{at}: the error does not say `{says}`: {e}"));
                        }
                        // said once, not once per table of the same source (the port may hold `401` too)
                        if f == "password" && e.matches("(401 ").count() > 4 {
                            wrong.push(format!("{at}: repeated: {e}"));
                        }
                    }
                }
            }
            if matches!(what, Some("password")) && web.hits.load(Ordering::SeqCst) > 8 {
                wrong.push(format!(
                    "{at}: {} requests with a refused password",
                    web.hits.load(Ordering::SeqCst)
                ));
            }
            web.taken();
            if what == Some("blocked") {
                std::fs::remove_dir(&tmp).unwrap();
            }
            if std::fs::symlink_metadata(&tmp).is_ok() {
                wrong.push(format!("{at}: the temporary file is left"));
                let _ = std::fs::remove_file(&tmp);
            }
            let seen = read(server.addr(), &t, w.id, w.webs);
            if seen.as_ref().ok() != w.good.as_ref() {
                wrong.push(format!("{at}: a reader read {seen:?}, not {:?}", w.good));
            }
        }
        let now = (
            all.iter().map(|w| files(&w.dir)).collect::<Vec<_>>(),
            handles(),
            bicraft_mem::stats().used,
        );
        if slot == 8 {
            level = Some(now);
        } else if slot == DAYS * 2 - 1
            && let Some((f, h, m)) = &level
        {
            if &now.0 != f {
                wrong.push(format!("files: {:?}, then {f:?}", now.0));
            }
            if now.1 > h + 8 {
                wrong.push(format!("open handles: {} after {h}", now.1));
            }
            if now.2 > m + m / 4 + (4 << 20) {
                wrong.push(format!("reserved memory: {} after {m}", now.2));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}
