//! `bicraft-cli serve` on the open internet, attacked over real sockets: requests that disagree with
//! themselves or dribble in, answers never taken, thousands of connections, paths outside the root in
//! every spelling, hostile names, files that swell, expressions that never end or fill the memory,
//! logins fixed or guessed, and requests another site makes. What each attack is met by, here or in
//! an older test: docs/dev/server-attacks.md.

#[path = "http_attack/limits.rs"]
mod limits;
#[path = "../../../testsupport/pace.rs"]
mod pace;
#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::io::{Cursor, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{Access, AuthConfig, Authenticator, Grant};
use bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
use bicraft_mcp::{HttpConfig, HttpServer};
use serde_json::{Value, json};
use tempdir::TempDir;
use zip::write::SimpleFileOptions;

const MODEL: &str = include_str!("../../engine/tests/table_functions/model.bim");
/// The memory limit of these tests' servers, as `serve` always sets one.
const MEMORY: usize = 512 << 20;

struct Fixture {
    dir: TempDir,
    server: HttpServer,
    addr: SocketAddr,
}

fn fixture(name: &str, config: HttpConfig) -> Fixture {
    bicraft_mem::set_limit(Some(MEMORY));
    let dir = TempDir::new(name);
    for ws in ["a", "b"] {
        std::fs::create_dir_all(dir.path().join(ws)).unwrap();
        std::fs::write(dir.path().join(ws).join("model.bim"), MODEL).unwrap();
    }
    std::fs::write(dir.path().join("secret.txt"), "the server's own").unwrap();
    std::fs::write(dir.path().join("b").join("other.txt"), "b's own").unwrap();
    let server = HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap();
    let addr = server.addr();
    Fixture { dir, server, addr }
}

#[derive(Debug)]
struct Response {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Response {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", self.text()))
    }
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

fn answer(mut s: TcpStream) -> Response {
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let split = out.windows(4).position(|w| w == b"\r\n\r\n").unwrap_or(out.len());
    let head = String::from_utf8_lossy(&out[..split]).into_owned();
    Response {
        status: head.split(' ').nth(1).and_then(|c| c.parse().ok()).unwrap_or(0),
        head,
        body: out.get(split + 4..).unwrap_or_default().to_vec(),
    }
}

fn send(addr: SocketAddr, bytes: &[u8]) -> Response {
    let mut s = TcpStream::connect(addr).unwrap();
    // (past what any answer takes: the times are `pace::within`'s to judge)
    s.set_read_timeout(Some(Duration::from_secs(280))).unwrap();
    // a server that refuses the head closes before a large body is sent
    let _ = s.write_all(bytes);
    answer(s)
}

/// A request with extra header lines (each ending in `\r\n`).
fn request(addr: SocketAddr, method: &str, path: &str, headers: &str, body: &[u8]) -> Response {
    let mut bytes = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{headers}Content-Length: {}\r\n\r\n",
        body.len()
    )
    .into_bytes();
    bytes.extend_from_slice(body);
    send(addr, &bytes)
}

fn call(addr: SocketAddr, headers: &str, tool: &str, args: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": tool, "arguments": args, "_meta": {
            "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let headers = format!(
        "Content-Type: application/json\r\nAccept: application/json\r\n\
         MCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: {tool}\r\n{headers}"
    );
    let r = request(addr, "POST", "/w/a/mcp", &headers, body.as_bytes());
    assert_eq!(r.status, 200, "{tool}: {}", r.text());
    r.json()["result"].clone()
}

fn run(addr: SocketAddr, headers: &str, command: &str, params: Value) -> Value {
    let r = call(
        addr,
        headers,
        "run_command",
        json!({"command": command, "params": params}),
    );
    assert_eq!(r["isError"], false, "{command}: {r}");
    r["structuredContent"].clone()
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        w.start_file(*name, SimpleFileOptions::default()).unwrap();
        w.write_all(data).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// Every file under the server's root, with its content's length.
fn everything(f: &Fixture) -> Vec<(String, u64)> {
    let mut out = Vec::new();
    let mut stack = vec![f.dir.path().to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                out.push((p.display().to_string(), p.metadata().unwrap().len()));
            }
        }
    }
    out.sort();
    out
}

/// A request two servers could read differently is refused whole: nothing is written, and what
/// follows it is not taken for a second request.
#[test]
fn requests_that_disagree_with_themselves_write_nothing() {
    let f = fixture("attack-framing", HttpConfig::default());
    let before = everything(&f);
    let second = "PUT /w/a/files/second.txt HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 1\r\n\r\nx";
    let chunked = format!("5\r\nhello\r\n0\r\n\r\n{second}");
    for (why, headers, body) in [
        (
            "two lengths",
            "Content-Length: 5\r\nContent-Length: 6\r\n",
            "hello!",
        ),
        (
            "the same length twice",
            "Content-Length: 5\r\nContent-Length: 5\r\n",
            "hello",
        ),
        ("a list of lengths", "Content-Length: 5, 5\r\n", "hello"),
        ("a signed length", "Content-Length: +5\r\n", "hello"),
        ("a hexadecimal length", "Content-Length: 0x5\r\n", "hello"),
        (
            "a length over any number",
            "Content-Length: 99999999999999999999\r\n",
            "hello",
        ),
        ("no length", "", "hello"),
        ("chunks", "Transfer-Encoding: chunked\r\n", chunked.as_str()),
        (
            "chunks and a length",
            "Transfer-Encoding: chunked\r\nContent-Length: 5\r\n",
            chunked.as_str(),
        ),
        (
            "a length and chunks, spelled otherwise",
            "Content-Length: 5\r\ntRANSFER-eNCODING:\txchunked\r\n",
            chunked.as_str(),
        ),
        ("a space before the colon", "Content-Length : 5\r\n", "hello"),
        (
            "a folded header",
            "Content-Length: 5\r\nX-A: b\r\n c\r\n",
            "hello",
        ),
        (
            "two hosts",
            "Host: evil.example\r\nContent-Length: 5\r\n",
            "hello",
        ),
        (
            "a bare return",
            "Content-Length: 5\r\nX-A: b\rX-C: d\r\n",
            "hello",
        ),
        ("a NUL", "Content-Length: 5\r\nX-A: b\0\r\n", "hello"),
        (
            "more than it says",
            "Content-Length: 5\r\n",
            "helloPUT /w/a/files/second.txt HTTP/1.1",
        ),
        ("less than it says", "Content-Length: 50\r\n", "hello"),
    ] {
        let mut s = TcpStream::connect(f.addr).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
        let _ = s.write_all(
            format!("PUT /w/a/files/first.txt HTTP/1.1\r\nHost: 127.0.0.1\r\n{headers}\r\n{body}").as_bytes(),
        );
        let _ = s.shutdown(std::net::Shutdown::Write);
        let r = answer(s);
        assert!((400..=431).contains(&r.status), "{why}: {r:?}");
        assert_eq!(r.text().matches("HTTP/1.1 ").count(), 0, "{why}: two answers");
        assert_eq!(everything(&f), before, "{why}");
    }
    for line in [
        "PUT http://127.0.0.1/w/a/files/first.txt HTTP/1.1",
        "PUT /w/a/files/first.txt HTTP/2.0",
        "PUT /w/a/files/first.txt",
        "PUT  /w/a/files/first.txt HTTP/1.1",
        "PUT /w/a/files/first.txt HTTP/1.1 x",
        "PRI * HTTP/2.0",
    ] {
        let r = send(
            f.addr,
            format!("{line}\r\nHost: 127.0.0.1\r\nContent-Length: 1\r\n\r\nx").as_bytes(),
        );
        assert!(matches!(r.status, 400 | 505), "{line}: {r:?}");
    }
    assert_eq!(everything(&f), before);
}

/// Heads sent a byte at a time end at their deadline, and connections past the caps are refused,
/// and the server then answers as before.
#[test]
fn thousands_of_connections_are_let_go() {
    let mut config = HttpConfig::default();
    config.head_limits.head_deadline = Duration::from_secs(3);
    let cap = config.max_connections_per_ip.unwrap();
    let f = fixture("attack-connections", config);
    let mut held = Vec::new();
    for i in 0..2_000 {
        let Ok(mut s) = TcpStream::connect(f.addr) else {
            continue;
        };
        let _ = s.write_all(b"GET /w/a/view/ HT");
        // (one being refused or let go counts for a moment)
        assert!(f.server.open_connections() < 2 * cap, "{i}");
        // those refused are closed on their side already
        held.push(s);
        if held.len() > 500 {
            held.remove(cap);
        }
    }
    let started = Instant::now();
    while f.server.open_connections() > 0 && started.elapsed() < Duration::from_secs(20) {
        for s in &mut held {
            let _ = s.write_all(b"T");
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(f.server.open_connections(), 0, "heads that never end held on");
    // (on a slow machine, connections the server has not taken yet are still waiting at its door: they
    // count, and are let go, only once it takes them)
    let mut status = 0;
    while status != 200 && started.elapsed() < Duration::from_secs(20) {
        status = request(f.addr, "GET", "/w/a/files/", "", b"").status;
        if status != 200 {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    assert_eq!(status, 200);
}

/// Paths that leave the workspace, however they are spelled, reach nothing on any route.
#[test]
fn no_spelling_of_a_path_leaves_the_workspace() {
    let f = fixture("attack-paths", HttpConfig::default());
    let before = everything(&f);
    let up = [
        "..",
        "%2e%2e",
        "%2E.",
        ".%2e",
        "%252e%252e",
        "%c0%ae%c0%ae",
        "%e0%80%ae%e0%80%ae",
        "%uff0e%uff0e",
        "%ef%bc%8e%ef%bc%8e",
        "...",
        "....",
        "..;",
        "..%00",
        "..%20",
        "..%0a",
        ".%09.",
    ];
    let slash = [
        "/",
        "//",
        "%2f",
        "%5c",
        "%255c",
        "%c0%af",
        "%e2%88%95",
        "%ef%bc%8f",
        "/./",
        "/x/%2e%2e/%2e%2e/",
    ];
    let mut tried = Vec::new();
    for u in up {
        for s in slash {
            tried.push(format!("{u}{s}secret.txt"));
            tried.push(format!("{u}{s}b{s}other.txt"));
        }
    }
    for root in [
        "%2f",
        "/",
        "%5c",
        "%5c%5c%3f%5c",
        "file:%2f%2f%2f",
        "C:%5c",
        "%5c%5c127.0.0.1%5cc$%5c",
        "~/",
        "%2fproc%2fself%2froot%2f",
    ] {
        let dir = f.dir.path().display().to_string();
        tried.push(format!("{root}{}/secret.txt", dir.trim_start_matches('/')));
        tried.push(format!("{root}etc/passwd"));
    }
    for path in &tried {
        for at in [
            "/w/a/files/",
            "/w/a/files/x/",
            "/w/a/view/app/",
            "/w/a/view/embed/",
            "/w/a/view/api/asset/",
            "/w/a/view/api/font/",
            "/w/a/view/api/download/",
            "/w/",
            "/",
        ] {
            let r = request(f.addr, "GET", &format!("{at}{path}"), "", b"");
            assert!((300..500).contains(&r.status), "{at}{path}: {r:?}");
            for secret in ["the server's own", "b's own", "root:"] {
                assert!(!r.text().contains(secret), "{at}{path}: {}", r.text());
            }
            assert!(
                !r.text().contains(&f.dir.path().display().to_string()),
                "{at}{path}: {}",
                r.text()
            );
        }
        for method in ["PUT", "DELETE", "POST"] {
            let to = format!("/w/a/files/{path}");
            // a name that is merely odd is a file of the workspace like another
            let _ = request(
                f.addr,
                method,
                &to,
                "Overwrite: T\r\nContent-Type: application/zip\r\n",
                b"x",
            );
        }
    }
    let inside = f.dir.path().join("a").display().to_string();
    let outside: Vec<_> = everything(&f)
        .into_iter()
        .filter(|(p, _)| !p.starts_with(&inside))
        .collect();
    let was: Vec<_> = before
        .into_iter()
        .filter(|(p, _)| !p.starts_with(&inside))
        .collect();
    assert_eq!(outside, was);
}

/// Names made to be read as something else: they break no header, no log line and no page, and a
/// name with a control character in it is no file's.
#[test]
fn hostile_names_stay_names() {
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&lines);
    let config = HttpConfig {
        log_format: bicraft_mcp::LogFormat::Json,
        log_sink: Some(bicraft_mcp::LogSink(Arc::new(move |l: &str| {
            sink.lock().unwrap().push(l.to_string())
        }))),
        ..HttpConfig::default()
    };
    let f = fixture("attack-names", config);
    let zip_type = "Content-Type: application/zip\r\n";
    for name in [
        "a\nb.txt",
        "a\r\nSet-Cookie: x=1.txt",
        "a\u{1b}[2J.txt",
        "d\n/x.txt",
        "a\u{7f}.txt",
    ] {
        let r = request(
            f.addr,
            "POST",
            "/w/a/files/",
            zip_type,
            &zip_of(&[("fine.txt", b"x"), (name, b"x")]),
        );
        assert_eq!(r.status, 400, "{name:?}: {}", r.text());
        let r = call(
            f.addr,
            "",
            "run_command",
            json!({"command": "theme.export", "params": {"path": name}}),
        );
        assert_eq!(r["isError"], true, "{name:?}: {r}");
        assert!(r.to_string().contains("control character"), "{name:?}: {r}");
    }
    let listed = request(f.addr, "GET", "/w/a/files/", "", b"").text();
    assert!(!listed.contains("fine.txt"), "{listed}");
    // allowed on this file system, and harmless
    let odd = "%22%3E%3Cimg%20src=x%20onerror=alert(1)%3E;%20filename=evil.html";
    if cfg!(not(windows)) {
        let page = b"<script>alert(1)</script>";
        assert_eq!(
            request(f.addr, "PUT", &format!("/w/a/files/{odd}"), "", page).status,
            201
        );
        let r = request(f.addr, "GET", &format!("/w/a/files/{odd}"), "", b"");
        assert_eq!(r.status, 200);
        let disposition = r.header("Content-Disposition").unwrap();
        assert!(
            disposition.starts_with("attachment; filename=\""),
            "{disposition}"
        );
        assert_eq!(disposition.matches('"').count(), 2, "{disposition}");
        assert!(!disposition.contains(['<', '>']), "{disposition}");
        assert_ne!(r.header("Content-Type").as_deref(), Some("text/html"));
        assert!(r.header("Content-Security-Policy").unwrap().contains("sandbox"));
        assert_eq!(r.header("X-Content-Type-Options").as_deref(), Some("nosniff"));
    }
    let _ = request(
        f.addr,
        "GET",
        "/w/a/%3Cscript%3E?x=%0aforged",
        "User-Agent: <script>forged\r\nReferer: forged\r\n",
        b"",
    );
    let lines = lines.lock().unwrap();
    assert!(!lines.is_empty());
    for l in lines.iter() {
        assert!(!l.contains(['\n', '\r']), "{l:?}");
        assert!(serde_json::from_str::<Value>(l).is_ok(), "{l}");
        assert!(
            !l.contains("forged") && !l.contains("script") && !l.contains("onerror"),
            "{l}"
        );
    }
}

/// Small files that decompress to more than the server's memory are refused by what they hold, not
/// by what they say.
#[test]
fn files_that_swell_are_refused() {
    let f = fixture("attack-swell", HttpConfig::default());
    let zeros = vec![b' '; MEMORY / 2];
    let pbix = zip_of(&[("Version", b"1\x00.\x002\x008\x00"), ("Report/Layout", &zeros)]);
    drop(zeros);
    // few bytes a value, many times as many in memory
    let bim = format!(
        r#"{{"name": "x", "model": {{"tables": [{}{{}}]}}}}"#,
        r#"{"name":"a"},"#.repeat(MEMORY / 256)
    );
    assert_eq!(
        request(f.addr, "PUT", "/w/a/files/many.bim", "", bim.as_bytes()).status,
        201
    );
    // (the same in the files of other programs)
    let vpax = zip_of(&[("DaxModel.json", b"{}"), ("Model.bim", bim.as_bytes())]);
    drop(bim);
    let cdm = format!(r#"{{"entities": [{}{{}}]}}"#, r#"{"a":1},"#.repeat(MEMORY / 128));
    for (path, bytes) in [("many.vpax", &vpax[..]), ("many.json", cdm.as_bytes())] {
        let to = format!("/w/a/files/{path}");
        assert_eq!(request(f.addr, "PUT", &to, "", bytes).status, 201, "{path}");
    }
    drop((vpax, cdm));
    assert!(pbix.len() < MEMORY / 200, "{}", pbix.len());
    assert_eq!(
        request(f.addr, "PUT", "/w/a/files/big.pbix", "", &pbix).status,
        201
    );
    for (tool, args) in [
        ("open_file", json!({"path": "big.pbix"})),
        ("open_file", json!({"path": "many.bim"})),
        ("open_file", json!({"path": "many.vpax"})),
        ("open_file", json!({"path": "many.json"})),
        (
            "run_command",
            json!({"command": "file.convert", "params": {"from": "big.pbix", "to": "big.pbip"}}),
        ),
    ] {
        let r = call(f.addr, "", tool, args);
        assert_eq!(r["isError"], true, "{r}");
        assert!(r.to_string().contains("limit"), "{r}");
    }
}

/// Expressions made to run for ever or to fill the memory end within the server's limits, with an
/// answer, and the server goes on.
#[test]
fn expressions_without_end_end() {
    let f = fixture(
        "attack-expressions",
        HttpConfig {
            max_dax_timeout_ms: 2_000,
            ..HttpConfig::default()
        },
    );
    let a = f.addr;
    call(a, "", "open_file", json!({"path": "model.bim"}));
    let within = |what: &str, most: u64, r: &dyn Fn() -> Value| {
        pace::within(Duration::from_secs(most), r).unwrap_or_else(|e| panic!("{what}: {e}"))
    };
    for dax in [
        r#"LEN(SUBSTITUTE(REPT("a", 1000000), "a", REPT("b", 1000000)))"#,
        r#"SEARCH(REPT("a", 400000) & "b", REPT("a", 900000), 1, 0)"#,
        r#"SEARCH("*" & REPT("a?", 200000) & "b", REPT("a", 900000), 1, 0)"#,
        r#"FIND(REPT("a", 400000) & "b", REPT("a", 900000), 1, 0)"#,
        r#"CONTAINSSTRING(REPT("a", 900000), REPT("a", 400000) & "b") * 1"#,
        r#"SUMX(GENERATESERIES(1, 100000), PATHCONTAINS(REPT("a|", 400000), "b") * 1)"#,
        r#"COUNTROWS(FILTER(SELECTCOLUMNS(GENERATESERIES(1, 100000), "t", REPT("a", 1000000) & [Value]), LEN([t]) > 1))"#,
        r#"VAR a = REPT("a", 1000000) VAR b = a & a & a & a VAR c = b & b & b & b VAR d = c & c & c & c VAR e = d & d & d & d VAR g = e & e & e & e VAR h = g & g & g & g RETURN LEN(h & h & h & h)"#,
        "SUMX(GENERATESERIES(1, 100000), SUMX(GENERATESERIES(1, 100000), [Value] * RAND()))",
    ] {
        within(dax, 20, &|| {
            call(
                a,
                "",
                "evaluate_dax_query",
                json!({"query": format!("EVALUATE ROW(\"x\", {dax})")}),
            )
        });
    }
    for (i, m) in [
        "List.Count(List.Accumulate({1..100}, {1}, (s, c) => s & s))",
        "Table.RowCount(Table.Join(Table.FromList({1..100000}, each {1}, {\"a\"}), \"a\", Table.FromList({1..100000}, each {1}, {\"b\"}), \"b\"))",
        "List.Count(List.Dates(#date(1, 1, 1), 1000000000, #duration(0, 0, 0, 1)))",
        "Binary.Length(Binary.FromList(List.Repeat({1}, 1000000000)))",
        "List.Count(List.Buffer(List.Transform({1..100000}, each Text.Repeat(\"a\", 1000000) & Text.From(_))))",
        "Text.Length(Text.Remove(Text.Repeat(\"a\", 1000000), List.Repeat({\"b\"}, 200000)))",
    ]
    .iter()
    .enumerate()
    {
        let r = within(m, 60, &|| {
            let m = format!("#table({{\"x\"}}, {{{{{m}}}}})");
            call(a, "", "run_command", json!({"command": "table.import", "params": {"name": format!("t{i}"), "m": m}}))
        });
        if i < 5 {
            assert_eq!(r["isError"], true, "{m}: {r}");
            assert!(r.to_string().contains("limit"), "{m}: {r}");
        }
    }
    let rule = json!([{"ID": "X", "Severity": 3, "Scope": "Measure", "Expression": "RegEx.IsMatch(Expression, \"(.(?=.*z))*(.{1000}){15}q\")"}]);
    run(
        a,
        "",
        "measure.add",
        json!({"table": "Sales", "name": "Long", "expression": format!("LEN(\"{}\")", "a".repeat(500_000))}),
    );
    let r = within("a pattern", 30, &|| {
        run(
            a,
            "",
            "model.analyze",
            json!({"rules": rule, "default_rules": false, "report_rules": false, "model_rules": false}),
        )
    });
    assert!(r.to_string().contains("steps"), "{r}");
    if let Some(peak) = bicraft_mem::process_peak_bytes() {
        assert!(peak < 4 * MEMORY as u64, "{peak} bytes at most");
    }
    assert_eq!(request(a, "GET", "/healthz", "", b"").status, 200);
}

fn signed_in(name: &str) -> (Fixture, String, String) {
    let (ed, rd) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [("ed", &ed), ("rd", &rd)]
        .iter()
        .map(|(n, t)| entry_json(n, &tokens::hash_token(t).unwrap(), &[], &[]))
        .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    for (g, access) in [("token:ed=a", Access::Editor), ("token:rd=a", Access::Reader)] {
        c.acl.grants.push(Grant::parse_text_as(g, access).unwrap());
    }
    let f = fixture(
        name,
        HttpConfig {
            auth: Some(Arc::new(Authenticator::new(c).unwrap())),
            max_viewers: 4,
            ..HttpConfig::default()
        },
    );
    (
        f,
        format!("Authorization: Bearer {ed}\r\n"),
        format!("Authorization: Bearer {rd}\r\n"),
    )
}

/// The login cookie is the server's own choice: one planted before the login is not taken up by it,
/// and the login's cookie opens one workspace's viewer only.
#[test]
fn a_planted_or_guessed_login_opens_nothing() {
    let (f, ed, _) = signed_in("attack-logins");
    let a = f.addr;
    let planted = "0123456789abcdef".repeat(4);
    let cookie = |v: &str| format!("Cookie: {}={v}\r\n", bicraft_mcp::http::VIEWER_COOKIE);
    let link = request(a, "POST", "/w/a/view/login", &ed, b"").json()["url"]
        .as_str()
        .unwrap()
        .to_string();
    let path = &link[link.find("/w/").unwrap()..];
    let r = request(a, "GET", path, &cookie(&planted), b"");
    assert_eq!(r.status, 303, "{r:?}");
    let set = r.header("Set-Cookie").unwrap();
    assert!(!set.contains(&planted), "{set}");
    assert_eq!(
        request(a, "GET", "/w/a/view/?ui=html", &cookie(&planted), b"").status,
        401
    );
    let own = set
        .split(';')
        .next()
        .unwrap()
        .split_once('=')
        .unwrap()
        .1
        .to_string();
    assert_eq!(
        request(a, "GET", "/w/a/view/?ui=html", &cookie(&own), b"").status,
        200
    );
    // the link once more, another workspace, a write, MCP, and values near the right one
    assert_eq!(request(a, "GET", path, "", b"").status, 404);
    assert_eq!(request(a, "GET", "/w/b/view/", &cookie(&own), b"").status, 401);
    assert_eq!(
        request(a, "PUT", "/w/a/files/x.txt", &cookie(&own), b"x").status,
        401
    );
    assert_eq!(request(a, "POST", "/w/a/mcp", &cookie(&own), b"{}").status, 401);
    let mut near = own.clone().into_bytes();
    near[63] = if near[63] == b'0' { b'1' } else { b'0' };
    let near = String::from_utf8(near).unwrap();
    for v in [
        near.as_str(),
        &own[..63],
        &own.to_uppercase(),
        "",
        &format!("{own}0"),
        &format!(" {own};x"),
    ] {
        if v == own {
            continue;
        }
        let r = request(a, "GET", "/w/a/view/?ui=html", &cookie(v), b"");
        assert!(r.status == 401 || v.trim_start().starts_with(&own), "{v}: {r:?}");
    }
}

/// What another site makes a signed-in browser ask for changes nothing: no view is made, so the
/// caller's own are not pushed out, no link, no file.
#[test]
fn another_site_makes_no_view_no_link_and_no_file() {
    let (f, ed, rd) = signed_in("attack-cross-site");
    let a = f.addr;
    let page = request(a, "GET", "/w/a/view/?ui=html", &rd, b"").text();
    let at = page.find("bicraft-view-id\" content=\"").unwrap() + "bicraft-view-id\" content=\"".len();
    let view = &page[at..at + 32];
    let state = format!("/w/a/view/api/state?v={view}");
    assert_eq!(request(a, "GET", &state, &rd, b"").status, 200);
    let evil = "Origin: https://evil.example\r\nSec-Fetch-Site: cross-site\r\n";
    for _ in 0..6 {
        for (method, path, headers) in [
            ("POST", "/w/a/view/api/session", format!("{rd}{evil}")),
            ("POST", "/w/a/view/login", format!("{rd}{evil}")),
            (
                "GET",
                "/w/a/view/?ui=html",
                format!("{rd}Sec-Fetch-Site: cross-site\r\nSec-Fetch-Dest: image\r\n"),
            ),
            (
                "GET",
                "/w/a/view/?ui=html",
                format!("{rd}Sec-Fetch-Site: cross-site\r\nSec-Fetch-Dest: iframe\r\n"),
            ),
        ] {
            let r = request(a, method, path, &headers, b"");
            assert_eq!(r.status, 403, "{method} {path}: {r:?}");
        }
    }
    assert_eq!(
        request(a, "GET", &state, &rd, b"").status,
        200,
        "the reader's view was pushed out"
    );
    let before = everything(&f);
    for (method, path, body) in [
        ("PUT", "/w/a/files/x.txt", &b"x"[..]),
        ("DELETE", "/w/a/files/model.bim", b""),
        ("POST", "/w/a/files/", b"PK"),
    ] {
        let r = request(
            a,
            method,
            path,
            &format!("{ed}{evil}Content-Type: application/zip\r\n"),
            body,
        );
        assert_eq!(r.status, 403, "{method}: {r:?}");
        // nor does the server tell a browser it may ask
        let r = request(
            a,
            "OPTIONS",
            path,
            &format!("{evil}Access-Control-Request-Method: {method}\r\n"),
            b"",
        );
        assert!(r.header("Access-Control-Allow-Origin").is_none(), "{r:?}");
        assert!(r.status >= 400, "{r:?}");
    }
    assert_eq!(everything(&f), before);
    // a link from another site still opens the viewer
    let link =
        format!("{rd}Sec-Fetch-Site: cross-site\r\nSec-Fetch-Dest: document\r\nSec-Fetch-Mode: navigate\r\n");
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", &link, b"").status, 200);
}

/// Texts of a file that a spreadsheet would run stay texts in an exported CSV: a value, a header, and
/// the number a hostile format string writes.
#[test]
fn exported_csv_holds_no_formula() {
    let f = fixture("attack-csv", HttpConfig::default());
    let a = f.addr;
    let m = r##"#table({"K", "N"}, {{"=cmd|' /C calc'!A0", 1}, {"#(tab)=1+1", 2}, {"#(cr,lf)@SUM(1)", 3}, {"-5", 4}, {"plain", 5}})"##;
    for (id, p) in [
        ("model.new", json!({"name": "Csv"})),
        (
            "table.add",
            json!({"name": "T", "partition": {"source_type": "m", "expression": m}}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "K", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "T", "name": "N", "data_type": "int64"}),
        ),
        (
            "measure.add",
            json!({"table": "T", "name": "=HYPERLINK(\"http://evil.example\")", "expression": "SUM(T[N])",
            "format_string": "\"=cmd|' /C calc'!A\"0"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(a, "", id, p);
    }
    let v = run(
        a,
        "",
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300, "fields": [
            {"role": "Values", "field": "T[K]"}, {"role": "Values", "field": "[=HYPERLINK(\"http://evil.example\")]"}]}),
    );
    let r = run(
        a,
        "",
        "visual.export_data",
        json!({"page": "Main", "visual": v["visual"], "format": "csv", "out": "out.csv"}),
    );
    let csv = std::fs::read_to_string(f.dir.path().join("a/out.csv")).unwrap_or_else(|e| panic!("{e}: {r}"));
    let data = cells_of(&csv);
    assert!(data.len() >= 6, "{csv}");
    for cell in data.iter().flatten() {
        let c = cell.trim_start_matches('\u{feff}');
        assert!(!c.starts_with(['=', '@', '\t', '\r', '\n']), "{c:?} in {csv}");
    }
}

/// The cells of a CSV text (RFC 4180).
fn cells_of(text: &str) -> Vec<Vec<String>> {
    let (mut rows, mut row, mut cell, mut quoted) = (Vec::new(), Vec::new(), String::new(), false);
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                cell.push('"');
            }
            '"' => quoted = !quoted,
            ',' if !quoted => row.push(std::mem::take(&mut cell)),
            '\r' if !quoted => {}
            '\n' if !quoted => {
                row.push(std::mem::take(&mut cell));
                rows.push(std::mem::take(&mut row));
            }
            c => cell.push(c),
        }
    }
    rows
}
