//! End-to-end tests of the viewer's HTTP server over raw TCP.

#[path = "../../../testsupport/tempdir.rs"]
mod tempdir;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use bicraft_view::ViewHandle;
use serde_json::{Value, json};
use tempdir::TempDir;

fn start() -> ViewHandle {
    bicraft_view::start("127.0.0.1:0".parse().unwrap()).unwrap()
}

fn connect(addr: SocketAddr) -> TcpStream {
    let s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
    s
}

fn read_all(s: &mut TcpStream) -> Vec<u8> {
    let mut out = Vec::new();
    let mut buf = [0u8; 16384];
    loop {
        match s.read(&mut buf) {
            Ok(0) | Err(_) => return out,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
}

struct Response {
    status: u16,
    head: String,
    body: Vec<u8>,
}

impl Response {
    fn header(&self, name: &str) -> Option<String> {
        self.head.lines().skip(1).find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

fn parse(raw: &[u8]) -> Response {
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .expect("response head");
    let head = String::from_utf8(raw[..split].to_vec()).unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    Response {
        status,
        head,
        body: raw[split + 4..].to_vec(),
    }
}

fn send(addr: SocketAddr, request: &[u8]) -> Response {
    let mut s = connect(addr);
    s.write_all(request).unwrap();
    parse(&read_all(&mut s))
}

fn get(addr: SocketAddr, path: &str) -> Response {
    send(
        addr,
        format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n\r\n", addr.port()).as_bytes(),
    )
}

/// Reads from an open stream until `needle` appears; returns everything read so far.
fn read_until(s: &mut TcpStream, seen: &mut Vec<u8>, needle: &str) -> String {
    let deadline = Instant::now() + Duration::from_secs(10);
    let mut buf = [0u8; 65536];
    loop {
        let text = String::from_utf8_lossy(seen).into_owned();
        if text.contains(needle) {
            return text;
        }
        assert!(
            Instant::now() < deadline,
            "timed out waiting for {needle:?}; got {text:?}"
        );
        match s.read(&mut buf) {
            Ok(0) => panic!("stream closed before {needle:?}; got {text:?}"),
            Ok(n) => seen.extend_from_slice(&buf[..n]),
            Err(e) => panic!("read error {e} before {needle:?}; got {text:?}"),
        }
    }
}

fn subscribe(addr: SocketAddr) -> (TcpStream, Vec<u8>) {
    let mut s = connect(addr);
    s.write_all(
        format!(
            "GET /api/events HTTP/1.1\r\nHost: localhost:{}\r\nAccept: text/event-stream\r\n\r\n",
            addr.port()
        )
        .as_bytes(),
    )
    .unwrap();
    let mut seen = Vec::new();
    read_until(&mut s, &mut seen, "event: snapshot");
    (s, seen)
}

#[test]
fn handle_is_send_and_sync() {
    fn check<T: Send + Sync>() {}
    check::<ViewHandle>();
}

#[test]
fn serves_the_page() {
    let view = start();
    assert!(view.url().starts_with("http://127.0.0.1:"));
    let r = get(view.addr(), "/?ui=html");
    assert_eq!(r.status, 200);
    assert!(r.header("content-type").unwrap().starts_with("text/html"));
    assert_eq!(r.header("content-length").unwrap(), r.body.len().to_string());
    assert!(r.header("content-security-policy").is_some());
    assert!(r.header("access-control-allow-origin").is_none());
    let text = r.text();
    assert!(text.starts_with("<!doctype html>"));
    assert!(text.contains("'api/events'"));
    assert_eq!(get(view.addr(), "/?x=1&ui=html").status, 200);
}

#[test]
fn state_returns_the_latest_snapshot() {
    let view = start();
    let r = get(view.addr(), "/api/state");
    assert_eq!(r.status, 200);
    assert_eq!(r.text(), "null");
    let snap =
        json!({ "version": 1, "revision": 3, "model": null, "report": { "pages": [] }, "extra": "ünïcode" });
    view.publish(snap.clone());
    let r = get(view.addr(), "/api/state");
    assert_eq!(r.status, 200);
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert!(r.header("content-type").unwrap().starts_with("application/json"));
    assert_eq!(serde_json::from_slice::<Value>(&r.body).unwrap(), snap);
    view.publish(json!({ "revision": 4 }));
    assert_eq!(
        serde_json::from_slice::<Value>(&get(view.addr(), "/api/state").body).unwrap(),
        json!({ "revision": 4 })
    );
}

/// Pages that were closed leave their places to others at once.
#[test]
fn a_closed_page_gives_its_stream_back_at_once() {
    let view = start();
    let addr = view.addr();
    let full: Vec<_> = (0..64)
        .map_while(|_| {
            let mut s = connect(addr);
            let asked = format!(
                "GET /api/events HTTP/1.1\r\nHost: localhost:{}\r\n\r\n",
                addr.port()
            );
            s.write_all(asked.as_bytes()).unwrap();
            let mut head = [0u8; 12];
            s.read_exact(&mut head).unwrap();
            (&head == b"HTTP/1.1 200").then_some(s)
        })
        .collect();
    assert!(full.len() < 64, "no limit was met");
    let gone = Instant::now();
    drop(full);
    loop {
        let asked = format!(
            "GET /api/events HTTP/1.1\r\nHost: localhost:{}\r\n\r\n",
            addr.port()
        );
        let mut s = connect(addr);
        s.write_all(asked.as_bytes()).unwrap();
        let mut head = [0u8; 12];
        s.read_exact(&mut head).unwrap();
        if &head == b"HTTP/1.1 200" {
            break;
        }
        assert!(
            gone.elapsed() < Duration::from_secs(8),
            "the places are still taken"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn sse_delivers_published_snapshots() {
    let view = start();
    let (mut s, mut seen) = subscribe(view.addr());
    let head = read_until(&mut s, &mut seen, "\"seq\":0");
    assert!(head.starts_with("HTTP/1.1 200"));
    assert!(
        head.to_ascii_lowercase()
            .contains("content-type: text/event-stream")
    );
    assert!(head.contains("\"snapshot\":null"));

    view.publish(json!({ "version": 1, "revision": 7, "report": null }));
    let text = read_until(&mut s, &mut seen, "\"revision\":7,\"seq\":1");
    assert!(text.contains(
        "data: {\"revision\":7,\"seq\":1,\"snapshot\":{\"version\":1,\"revision\":7,\"report\":null}}\n\n"
    ));

    view.publish(json!({ "revision": 8 }));
    read_until(&mut s, &mut seen, "\"revision\":8,\"seq\":2");
}

#[test]
fn sse_references_large_snapshots() {
    let view = start();
    let (mut s, mut seen) = subscribe(view.addr());
    let big = "x".repeat(1_200_000);
    view.publish(json!({ "revision": 9, "blob": big }));
    let text = read_until(&mut s, &mut seen, "\"revision\":9,\"seq\":1}");
    assert!(!text.contains("xxxx"));
    let state: Value = serde_json::from_slice(&get(view.addr(), "/api/state").body).unwrap();
    assert_eq!(state["blob"].as_str().map(str::len), Some(1_200_000));
}

#[test]
fn unknown_paths_and_methods() {
    let view = start();
    let addr = view.addr();
    assert_eq!(get(addr, "/nope").status, 404);
    assert_eq!(get(addr, "/api/state/x").status, 404);
    for method in ["POST", "PUT", "DELETE", "OPTIONS", "HEAD"] {
        let r = send(
            addr,
            format!("{method} /api/state HTTP/1.1\r\nHost: localhost\r\nContent-Length: 5\r\n\r\nhello")
                .as_bytes(),
        );
        assert_eq!(r.status, 405, "{method}");
        assert_eq!(r.header("allow").as_deref(), Some("GET"));
    }
}

#[test]
fn host_header_is_checked() {
    let view = start();
    let addr = view.addr();
    let with_host = |host: &str| {
        send(
            addr,
            format!("GET /api/state HTTP/1.1\r\nHost: {host}\r\n\r\n").as_bytes(),
        )
        .status
    };
    assert_eq!(with_host(&format!("localhost:{}", addr.port())), 200);
    assert_eq!(with_host("127.0.0.1"), 200);
    assert_eq!(with_host("[::1]:80"), 200);
    assert_eq!(with_host("evil.example"), 403);
    assert_eq!(with_host(&format!("evil.example:{}", addr.port())), 403);
    assert_eq!(with_host("localhost.evil.example"), 403);
    assert_eq!(with_host("192.168.1.10"), 403);
    assert_eq!(send(addr, b"GET / HTTP/1.1\r\n\r\n").status, 400);
    assert_eq!(
        send(addr, b"GET /api/events HTTP/1.1\r\nHost: evil.example\r\n\r\n").status,
        403
    );
}

#[test]
fn malformed_and_oversized_requests() {
    let view = start();
    let addr = view.addr();
    assert_eq!(send(addr, b"\x00\x01\x02\xff garbage\r\n\r\n").status, 400);
    assert_eq!(send(addr, b"GET\r\n\r\n").status, 400);
    assert_eq!(
        send(addr, b"GET / HTTP/2.0\r\nHost: localhost\r\n\r\n").status,
        505
    );
    assert_eq!(
        send(addr, b"GET / HTTP/1.1\r\nHost localhost\r\n\r\n").status,
        400
    );
    assert_eq!(
        send(addr, b"GET / HTTP/1.1\r\nHost: a\r\nHost: localhost\r\n\r\n").status,
        400
    );
    let long_target = format!("GET /{} HTTP/1.1\r\nHost: localhost\r\n\r\n", "a".repeat(3000));
    assert_eq!(send(addr, long_target.as_bytes()).status, 414);
    let huge = format!(
        "GET / HTTP/1.1\r\nHost: localhost\r\nX-Big: {}\r\n\r\n",
        "b".repeat(20_000)
    );
    assert_eq!(send(addr, huge.as_bytes()).status, 431);
    let mut many = String::from("GET / HTTP/1.1\r\nHost: localhost\r\n");
    for i in 0..100 {
        many.push_str(&format!("X-{i}: 1\r\n"));
    }
    many.push_str("\r\n");
    assert_eq!(send(addr, many.as_bytes()).status, 431);
    // Peer that hangs up mid-request.
    {
        let mut s = connect(addr);
        s.write_all(b"GET / HT").unwrap();
    }
    // Lenient bare-LF request still parses.
    assert_eq!(
        send(addr, b"GET /?ui=html HTTP/1.1\nHost: localhost\n\n").status,
        200
    );
    assert_eq!(get(addr, "/?ui=html").status, 200);
}

#[test]
fn slow_clients_time_out() {
    let view = start();
    let addr = view.addr();
    let started = Instant::now();
    let mut s = connect(addr);
    s.write_all(b"GET / HTTP/1.1\r\nHost: local").unwrap();
    let r = parse(&read_all(&mut s));
    assert_eq!(r.status, 408);
    assert!(started.elapsed() < Duration::from_secs(12));
    assert_eq!(get(addr, "/?ui=html").status, 200);
}

#[test]
fn many_connections_do_not_block_publish() {
    let view = start();
    let addr = view.addr();
    let payload = "p".repeat(300_000);
    let publish = || {
        let started = Instant::now();
        for revision in 0..30 {
            view.publish(json!({ "revision": revision, "payload": payload }));
        }
        started.elapsed()
    };
    // what publishing costs on this machine, with nobody there
    let alone = publish();
    // Idle connections (more than the cap) and SSE subscribers that never read.
    let idle: Vec<TcpStream> = (0..100).map(|_| connect(addr)).collect();
    let mut stalled = Vec::new();
    for _ in 0..40 {
        let mut s = connect(addr);
        s.write_all(b"GET /api/events HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        stalled.push(s);
    }
    // Waiting for one of them costs the server's write timeout (10 s) and more.
    let took = publish();
    assert!(
        took < Duration::from_secs(3) + alone * 4,
        "publish blocked for {took:?} ({alone:?} with nobody there)"
    );
    drop(idle);
    drop(stalled);
    // Slots free up once the server notices the hang-ups.
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let mut s = connect(addr);
        let ok = s
            .write_all(
                format!(
                    "GET /api/state HTTP/1.1\r\nHost: localhost:{}\r\n\r\n",
                    addr.port()
                )
                .as_bytes(),
            )
            .is_ok();
        let raw = read_all(&mut s);
        if ok && raw.starts_with(b"HTTP/1.1 200") {
            let body: Value = serde_json::from_slice(&parse(&raw).body).unwrap();
            assert_eq!(body["revision"], 29);
            break;
        }
        assert!(Instant::now() < deadline, "server did not recover");
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn publish_from_many_threads() {
    let view = std::sync::Arc::new(start());
    let (mut s, mut seen) = subscribe(view.addr());
    let threads: Vec<_> = (0..8)
        .map(|t| {
            let view = std::sync::Arc::clone(&view);
            std::thread::spawn(move || {
                for i in 0..50 {
                    view.publish(json!({ "thread": t, "i": i }));
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    // 400 publishes; the subscriber eventually sees the last sequence number.
    read_until(&mut s, &mut seen, "\"seq\":400");
}

#[test]
fn drop_stops_the_server() {
    let view = start();
    let addr = view.addr();
    let (mut s, mut seen) = subscribe(addr);
    read_until(&mut s, &mut seen, "\"seq\":0");
    let started = Instant::now();
    drop(view);
    assert!(started.elapsed() < Duration::from_secs(2));
    // The SSE stream ends.
    let rest = read_all(&mut s);
    assert!(!String::from_utf8_lossy(&rest).contains("event: snapshot"));
    assert!(started.elapsed() < Duration::from_secs(5));
    // Nothing listens any more.
    assert!(TcpStream::connect_timeout(&addr, Duration::from_secs(3)).is_err());
}

#[test]
fn refuses_non_loopback_addresses() {
    let err = bicraft_view::start("0.0.0.0:0".parse().unwrap()).err().unwrap();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    // IPv6 loopback is allowed (it may still fail to bind where IPv6 is disabled).
    if let Err(e) = bicraft_view::start("[::1]:0".parse().unwrap()) {
        assert_ne!(e.kind(), std::io::ErrorKind::InvalidInput);
    }
}

// ---------------------------------------------------------------------------------------------
// /api/asset/<id>

const PNG_ID: &str = "0123456789abcdef0123456789abcdef";
const SVG_ID: &str = "fedcba9876543210fedcba9876543210";

fn asset(id: &str, mime: &str, bytes: &[u8]) -> bicraft_view::Asset {
    bicraft_view::Asset {
        id: id.into(),
        mime: mime.into(),
        bytes: bytes.into(),
    }
}

fn with_assets() -> ViewHandle {
    let view = start();
    let accepted = view.publish_with_assets(
        json!({"revision": 1}),
        [
            asset(PNG_ID, "image/png", b"\x89PNG\r\n\x1a\nfake"),
            asset(
                SVG_ID,
                "IMAGE/SVG+XML",
                b"<svg xmlns='http://www.w3.org/2000/svg'><script>alert(1)</script></svg>",
            ),
        ],
    );
    assert_eq!(accepted, 2);
    view
}

#[test]
fn assets_are_served_with_safe_headers() {
    let view = with_assets();
    let addr = view.addr();
    let r = get(addr, &format!("/api/asset/{PNG_ID}"));
    assert_eq!(r.status, 200);
    assert_eq!(r.body, b"\x89PNG\r\n\x1a\nfake");
    assert_eq!(r.header("content-type").as_deref(), Some("image/png"));
    assert_eq!(r.header("x-content-type-options").as_deref(), Some("nosniff"));
    assert_eq!(
        r.header("cross-origin-resource-policy").as_deref(),
        Some("same-origin")
    );
    assert!(r.header("cache-control").unwrap().contains("immutable"));
    assert_eq!(r.header("etag"), Some(format!("\"{PNG_ID}\"")));
    assert!(r.header("access-control-allow-origin").is_none());
    // SVG keeps its canonical type and is sandboxed when opened as a document.
    let r = get(addr, &format!("/api/asset/{SVG_ID}"));
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-type").as_deref(), Some("image/svg+xml"));
    let csp = r.header("content-security-policy").unwrap();
    assert!(
        csp.contains("sandbox") && csp.contains("default-src 'none'"),
        "{csp}"
    );
    assert!(!csp.contains("script-src"));
    // Query strings are ignored; revalidation answers 304 without a body.
    assert_eq!(get(addr, &format!("/api/asset/{PNG_ID}?v=2")).status, 200);
    let r = send(
        addr,
        format!("GET /api/asset/{PNG_ID} HTTP/1.1\r\nHost: localhost\r\nIf-None-Match: \"{PNG_ID}\"\r\n\r\n")
            .as_bytes(),
    );
    assert_eq!(r.status, 304);
    assert!(r.body.is_empty());
    // The page may load same-origin images.
    let page = get(addr, "/?ui=html");
    assert!(
        page.header("content-security-policy")
            .unwrap()
            .contains("img-src data: 'self'")
    );
}

/// `GET /api/font/…` answers fonts made for the characters asked, 404 without fonts to answer
/// from, and takes nothing but languages and characters: no file is reachable.
#[test]
fn fonts_are_answered_for_characters_only() {
    use bicraft_render::{face_server, fallback};
    let guard = TempDir::new("view-fonts");
    let dir = guard.path().to_path_buf();
    let font = fallback::stand_in("Yu Gothic UI", &['\u{4e2d}'], 'W').unwrap();
    std::fs::write(dir.join("yu.ttf"), &font).unwrap();
    std::fs::write(dir.join("secret.txt"), "secret").unwrap();
    let view = bicraft_view::start_with(
        "127.0.0.1:0".parse().unwrap(),
        bicraft_view::ViewOptions {
            faces: Some(std::sync::Arc::new(face_server::FaceServer::new(
                vec![dir.clone()],
                false,
            ))),
            ..Default::default()
        },
    )
    .unwrap();
    let r = get(view.addr(), "/api/font/ja-JP/4e2d");
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("application/octet-stream")
    );
    let answer = face_server::decode(&r.body).unwrap();
    assert_eq!(answer.len(), 1);
    assert_eq!(answer[0].1, ['\u{4e2d}']);
    assert!(r.body.len() < font.len(), "the font is cut down");
    for bad in [
        "/api/font/",
        "/api/font/-",
        "/api/font/-/yu.ttf",
        "/api/font/-/../secret.txt",
        "/api/font/../secret.txt",
        "/api/font/%2e%2e/secret.txt",
        "/api/font/-/%2e%2e%2fsecret.txt",
    ] {
        let r = get(view.addr(), bad);
        assert_eq!(r.status, 400, "{bad}");
        assert!(!r.text().contains("secret"), "{bad}");
    }
    let r = send(
        view.addr(),
        b"GET /api/font/-/4e2d HTTP/1.1\r\nHost: evil.example\r\n\r\n",
    );
    assert_eq!(r.status, 403);
    // a viewer without fonts to answer from
    assert_eq!(get(start().addr(), "/api/font/ja-JP/4e2d").status, 404);
}

#[test]
fn asset_ids_methods_and_hosts_are_checked() {
    let view = with_assets();
    let addr = view.addr();
    for bad in [
        "/api/asset/",
        "/api/asset/xyz",
        "/api/asset/0123456789ABCDEF0123456789ABCDEF",
        "/api/asset/0123456789abcde",
        "/api/asset/../state",
        "/api/asset/%2e%2e%2fstate",
        "/api/asset/0123456789abcdef0123456789abcdef/x",
        "/api/asset/0123456789abcdef0123456789abcdef.png",
    ] {
        assert_eq!(get(addr, bad).status, 400, "{bad}");
    }
    let long = "a".repeat(65);
    assert_eq!(get(addr, &format!("/api/asset/{long}")).status, 400);
    // Well-formed but unknown.
    assert_eq!(get(addr, &format!("/api/asset/{}", "0".repeat(32))).status, 404);
    for method in ["POST", "PUT", "DELETE", "HEAD"] {
        let r = send(
            addr,
            format!("{method} /api/asset/{PNG_ID} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes(),
        );
        assert_eq!(r.status, 405, "{method}");
    }
    let r = send(
        addr,
        format!("GET /api/asset/{PNG_ID} HTTP/1.1\r\nHost: evil.example\r\n\r\n").as_bytes(),
    );
    assert_eq!(r.status, 403);
    assert!(r.body.starts_with(b"403"));
    assert_eq!(
        send(
            addr,
            format!("GET /api/asset/{PNG_ID} HTTP/1.1\r\n\r\n").as_bytes()
        )
        .status,
        400
    );
}

#[test]
fn assets_are_filtered_and_capped() {
    let view = start();
    let big = vec![0u8; bicraft_view::MAX_ASSET_BYTES + 1];
    let accepted = view.publish_assets([
        asset(PNG_ID, "image/png", b"x"),
        // duplicate id: the first one wins
        asset(PNG_ID, "image/png", b"y"),
        asset("1111111111111111", "text/html", b"<script></script>"),
        asset("2222222222222222", "application/octet-stream", b"x"),
        asset("3333333333333333", "image/svg+xml; charset=utf-8", b"<svg/>"),
        asset("BAD-ID-0000000000", "image/png", b"x"),
        asset("4444444444444444", "image/jpeg", &big),
        asset("5555555555555555", "image/webp", b"RIFF"),
        asset("6666666666666666", "image/gif", b"GIF89a"),
    ]);
    assert_eq!(accepted, 3);
    let addr = view.addr();
    assert_eq!(get(addr, &format!("/api/asset/{PNG_ID}")).body, b"x");
    for (id, status) in [
        ("1111111111111111", 404),
        ("2222222222222222", 404),
        ("3333333333333333", 404),
        ("4444444444444444", 404),
        ("5555555555555555", 200),
        ("6666666666666666", 200),
    ] {
        assert_eq!(get(addr, &format!("/api/asset/{id}")).status, status, "{id}");
    }
    // The total is capped too: 9 assets of 16 MiB exceed 128 MiB.
    let chunk: std::sync::Arc<[u8]> = vec![1u8; bicraft_view::MAX_ASSET_BYTES].into();
    let many = (0..9).map(|i| bicraft_view::Asset {
        id: format!("{i:032x}"),
        mime: "image/png".into(),
        bytes: chunk.clone(),
    });
    assert_eq!(view.publish_assets(many), 8);
    // A new publish replaces the previous set.
    assert_eq!(get(addr, &format!("/api/asset/{PNG_ID}")).status, 404);
    assert_eq!(view.publish_assets([]), 0);
    assert_eq!(get(addr, &format!("/api/asset/{:032x}", 0)).status, 404);
}

#[test]
fn snapshot_and_assets_publish_together() {
    let view = start();
    view.publish_with_assets(json!({"revision": 7}), [asset(PNG_ID, "image/png", b"p")]);
    let addr = view.addr();
    assert_eq!(get(addr, "/api/state").text(), "{\"revision\":7}");
    assert_eq!(get(addr, &format!("/api/asset/{PNG_ID}")).body, b"p");
}

// ---------------------------------------------------------------------------------------------
// POST /api/open-in-desktop (the "Open in Power BI Desktop" button)

type Opened = std::sync::Arc<std::sync::Mutex<Vec<std::path::PathBuf>>>;

/// A viewer whose opener records the paths instead of launching anything.
fn with_opener(fail: Option<&'static str>) -> (ViewHandle, Opened) {
    let seen: Opened = Default::default();
    let log = std::sync::Arc::clone(&seen);
    let opener: bicraft_view::Opener = std::sync::Arc::new(move |p: &std::path::Path| {
        log.lock().unwrap().push(p.to_path_buf());
        fail.map_or(Ok(()), |e| Err(e.to_string()))
    });
    let options = bicraft_view::ViewOptions {
        opener: Some(opener),
        ..Default::default()
    };
    let view = bicraft_view::start_with("127.0.0.1:0".parse().unwrap(), options).unwrap();
    (view, seen)
}

/// A POST to the route with optional extra headers and body.
fn post_open(addr: SocketAddr, target: &str, headers: &[(&str, &str)], body: &str) -> Response {
    let mut req = format!(
        "POST {target} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nContent-Length: {}\r\n",
        addr.port(),
        body.len()
    );
    for (n, v) in headers {
        req.push_str(&format!("{n}: {v}\r\n"));
    }
    req.push_str("\r\n");
    req.push_str(body);
    send(addr, req.as_bytes())
}

fn json_body(r: &Response) -> Value {
    serde_json::from_slice(&r.body).unwrap()
}

#[test]
fn the_page_carries_the_token_only_when_enabled() {
    let plain = start();
    assert!(plain.open_token().is_none());
    let page = get(plain.addr(), "/?ui=html").text();
    assert!(page.contains(r#"<meta name="bicraft-open-token" content="">"#));
    let r = post_open(
        plain.addr(),
        "/api/open-in-desktop",
        &[("X-Bicraft-Token", "x")],
        "",
    );
    assert_eq!(r.status, 404);

    let (view, _) = with_opener(None);
    let token = view.open_token().unwrap().to_string();
    assert_eq!(token.len(), 32);
    let r = get(view.addr(), "/?ui=html");
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    assert!(
        r.text()
            .contains(&format!(r#"<meta name="bicraft-open-token" content="{token}">"#))
    );
    // another run has another token
    let (other, _) = with_opener(None);
    assert_ne!(other.open_token().unwrap(), token);
}

#[test]
fn open_requires_the_token_and_this_origin() {
    let (view, seen) = with_opener(None);
    let addr = view.addr();
    let file = std::path::PathBuf::from("C:/work/Shop.pbix");
    view.set_open_target(Some(file.clone()), false);
    let token = view.open_token().unwrap().to_string();
    let origin = format!("http://127.0.0.1:{}", addr.port());
    let foreign = [
        vec![],
        vec![("X-Bicraft-Token", "0123456789abcdef0123456789abcdef")],
        vec![("X-Bicraft-Token", "")],
        vec![
            ("X-Bicraft-Token", token.as_str()),
            ("Origin", "http://evil.example"),
        ],
        vec![("X-Bicraft-Token", token.as_str()), ("Origin", "null")],
        vec![
            ("X-Bicraft-Token", token.as_str()),
            ("Origin", "http://127.0.0.1:1"),
        ],
        vec![
            ("X-Bicraft-Token", token.as_str()),
            ("Sec-Fetch-Site", "cross-site"),
        ],
        vec![
            ("X-Bicraft-Token", token.as_str()),
            ("Sec-Fetch-Site", "same-site"),
        ],
        // the token in the query string or body does not count
    ];
    for headers in &foreign {
        let r = post_open(addr, "/api/open-in-desktop", headers, "");
        assert_eq!(r.status, 403, "{headers:?}");
        assert_eq!(json_body(&r)["ok"], false);
    }
    let r = post_open(addr, &format!("/api/open-in-desktop?token={token}"), &[], &token);
    assert_eq!(r.status, 403);
    // a simple cross-site form post (no custom header possible) is refused
    let r = post_open(
        addr,
        "/api/open-in-desktop",
        &[
            ("Origin", "http://evil.example"),
            ("Content-Type", "application/x-www-form-urlencoded"),
        ],
        "path=C%3A%2Fevil.exe",
    );
    assert_eq!(r.status, 403);
    // other methods
    let r = get(addr, "/api/open-in-desktop");
    assert_eq!(r.status, 405);
    assert_eq!(r.header("allow").as_deref(), Some("POST"));
    // a foreign Host is refused before anything else (DNS rebinding)
    let r = send(
        addr,
        format!(
            "POST /api/open-in-desktop HTTP/1.1\r\nHost: evil.example\r\nX-Bicraft-Token: {token}\r\n\r\n"
        )
        .as_bytes(),
    );
    assert_eq!(r.status, 403);
    assert!(seen.lock().unwrap().is_empty(), "nothing opened");

    // the page's own request: token, same Origin, same-origin fetch; a path in the request is ignored
    let ok = post_open(
        addr,
        "/api/open-in-desktop?path=C:/Windows/notepad.exe",
        &[
            ("X-Bicraft-Token", token.as_str()),
            ("Origin", origin.as_str()),
            ("Sec-Fetch-Site", "same-origin"),
        ],
        r#"{"path":"C:/Windows/notepad.exe"}"#,
    );
    assert_eq!(ok.status, 200, "{}", ok.text());
    let body = json_body(&ok);
    assert_eq!(body["ok"], true);
    assert_eq!(body["unsaved"], false);
    assert_eq!(*seen.lock().unwrap(), vec![file]);
}

#[test]
fn open_states_no_file_unsaved_cooldown_and_errors() {
    let (view, seen) = with_opener(None);
    let addr = view.addr();
    let token = view.open_token().unwrap().to_string();
    let h = [("X-Bicraft-Token", token.as_str())];
    // nothing saved yet
    let r = post_open(addr, "/api/open-in-desktop", &h, "");
    assert_eq!(r.status, 409);
    assert!(json_body(&r)["error"].as_str().unwrap().contains("save"));
    view.set_open_target(None, true);
    assert_eq!(post_open(addr, "/api/open-in-desktop", &h, "").status, 409);
    assert!(seen.lock().unwrap().is_empty());
    // unsaved edits are reported back
    view.set_open_target(Some("x/Shop.pbip".into()), true);
    let r = post_open(addr, "/api/open-in-desktop", &h, "");
    assert_eq!(r.status, 200);
    assert_eq!(json_body(&r)["unsaved"], true);
    // a second click right away does not start a second Desktop
    let r = post_open(addr, "/api/open-in-desktop", &h, "");
    assert_eq!(r.status, 429);
    assert_eq!(seen.lock().unwrap().len(), 1);

    // the opener's error reaches the page, and does not hold the cooldown
    let (view, seen) = with_opener(Some("no application is registered for .pbix files"));
    let token = view.open_token().unwrap().to_string();
    let h = [("X-Bicraft-Token", token.as_str())];
    view.set_open_target(Some("Shop.pbix".into()), false);
    for _ in 0..2 {
        let r = post_open(view.addr(), "/api/open-in-desktop", &h, "");
        assert_eq!(r.status, 500);
        assert!(
            json_body(&r)["error"]
                .as_str()
                .unwrap()
                .contains("no application")
        );
    }
    assert_eq!(seen.lock().unwrap().len(), 2);
}

/// A viewer with interactions, and a front-end thread that answers each action with
/// `{echo: action}` (or an error for `{"action": "fail"}`) until the handle is dropped.
fn with_interactions() -> std::sync::Arc<ViewHandle> {
    let options = bicraft_view::ViewOptions {
        interactions: true,
        ..Default::default()
    };
    let view =
        std::sync::Arc::new(bicraft_view::start_with("127.0.0.1:0".parse().unwrap(), options).unwrap());
    let weak = std::sync::Arc::downgrade(&view);
    std::thread::spawn(move || {
        while let Some(v) = weak.upgrade() {
            if let Some(i) = v.next_interaction(Duration::from_millis(50)) {
                let result = if i.action["action"] == "fail" {
                    Err("no such action".to_string())
                } else {
                    Ok(json!({"echo": i.action.clone()}))
                };
                i.respond(result);
            }
        }
    });
    view
}

#[test]
fn interactions_need_the_token_this_origin_and_a_json_body() {
    // disabled by default: no token in the page, 404
    let plain = start();
    assert!(plain.interact_token().is_none());
    assert!(
        get(plain.addr(), "/?ui=html")
            .text()
            .contains(r#"<meta name="bicraft-interact-token" content="">"#)
    );
    let r = post_open(
        plain.addr(),
        "/api/interact",
        &[("Content-Type", "application/json")],
        "{}",
    );
    assert_eq!(r.status, 404);

    let view = with_interactions();
    let addr = view.addr();
    let token = view.interact_token().unwrap().to_string();
    assert!(view.open_token().is_none(), "the open button stays off");
    assert!(get(addr, "/?ui=html").text().contains(&format!(
        r#"<meta name="bicraft-interact-token" content="{token}">"#
    )));
    let json_type = ("Content-Type", "application/json");
    let tok = ("X-Bicraft-Token", token.as_str());
    for headers in [
        vec![json_type],
        vec![json_type, ("X-Bicraft-Token", "0123456789abcdef0123456789abcdef")],
        vec![json_type, tok, ("Origin", "http://evil.example")],
        vec![json_type, tok, ("Sec-Fetch-Site", "cross-site")],
    ] {
        let r = post_open(addr, "/api/interact", &headers, r#"{"action":"page"}"#);
        assert_eq!(r.status, 403, "{headers:?}");
    }
    // a form post or a text body is refused, so is a non-object, an oversized or truncated body
    let r = post_open(
        addr,
        "/api/interact",
        &[tok, ("Content-Type", "text/plain")],
        "{}",
    );
    assert_eq!(r.status, 415);
    let r = post_open(addr, "/api/interact", &[tok, json_type], "[1]");
    assert_eq!(r.status, 400);
    let r = post_open(addr, "/api/interact", &[tok, json_type], "{not json");
    assert_eq!(r.status, 400);
    let big = format!(r#"{{"x":"{}"}}"#, "a".repeat(70 * 1024));
    let r = post_open(addr, "/api/interact", &[tok, json_type], &big);
    assert_eq!(r.status, 413);
    let r = send(
        addr,
        format!(
            "POST /api/interact HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nX-Bicraft-Token: {token}\r\n\
             Content-Type: application/json\r\nTransfer-Encoding: chunked\r\n\r\n2\r\n{{}}\r\n0\r\n\r\n",
            addr.port()
        )
        .as_bytes(),
    );
    assert_eq!(r.status, 411);
    let r = get(addr, "/api/interact");
    assert_eq!(r.status, 405);

    // the page's own request reaches the front end; its answer is the response
    let origin = format!("http://127.0.0.1:{}", addr.port());
    let headers = [
        tok,
        json_type,
        ("Origin", origin.as_str()),
        ("Sec-Fetch-Site", "same-origin"),
    ];
    let ok = post_open(
        addr,
        "/api/interact",
        &headers,
        r#"{"action":"page","page":"P1"}"#,
    );
    assert_eq!(ok.status, 200, "{}", ok.text());
    assert_eq!(
        json_body(&ok),
        json!({"ok": true, "result": {"echo": {"action": "page", "page": "P1"}}})
    );
    let bad = post_open(addr, "/api/interact", &headers, r#"{"action":"fail"}"#);
    assert_eq!(bad.status, 400);
    assert_eq!(json_body(&bad), json!({"ok": false, "error": "no such action"}));
}

/// `/app/`: the browser build of the egui app (docs/dev/browser-app.md, "Serving") with the page's tokens, its files,
/// or 404 in a build without it.
#[test]
fn serves_the_browser_app() {
    let view = bicraft_view::start_with(
        "127.0.0.1:0".parse().unwrap(),
        bicraft_view::ViewOptions {
            interactions: true,
            ..Default::default()
        },
    )
    .unwrap();
    let a = view.addr();
    let r = get(a, "/app");
    assert_eq!(r.status, 308);
    assert_eq!(r.header("location").as_deref(), Some("/app/"));
    let r = get(a, "/app/");
    if !bicraft_view::webui::available() {
        assert_eq!(r.status, 404);
        assert!(r.text().contains("without the browser app"));
        assert_eq!(get(a, "/app/bicraft_web.js").status, 404);
        // the HTML page is the viewer
        assert_eq!(get(a, "/").status, 200);
        assert_eq!(view.page_url(), view.url());
        return;
    }
    // the app is the viewer: the address leads to it, and to the page it replaced when asked
    assert_eq!(view.page_url(), format!("{}app/", view.url()));
    let to = get(a, "/");
    assert_eq!(to.status, 303);
    assert_eq!(to.header("location").as_deref(), Some("/app/"));
    assert_eq!(to.header("cache-control").as_deref(), Some("no-store"));
    assert!(get(a, "/?ui=html").text().contains("bicraft-download"));
    let page = bicraft_view::start_with(
        "127.0.0.1:0".parse().unwrap(),
        bicraft_view::ViewOptions {
            html: true,
            ..Default::default()
        },
    )
    .unwrap();
    assert_eq!(get(page.addr(), "/").status, 200, "--ui html");
    assert_eq!(page.page_url(), page.url());
    assert_eq!(r.status, 200);
    assert_eq!(
        r.header("content-security-policy").as_deref(),
        Some(bicraft_view::webui::APP_CONTENT_SECURITY_POLICY)
    );
    let html = r.text();
    let token = view.interact_token().unwrap();
    assert!(html.contains(&format!(
        r#"<meta name="bicraft-interact-token" content="{token}">"#
    )));
    assert!(html.contains(r#"<meta name="bicraft-view-id" content="">"#));
    assert_eq!(get(a, "/app/index.html").text(), html);
    let r = send(
        a,
        format!(
            "GET /app/bicraft_web_bg.wasm HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAccept-Encoding: gzip\r\n\r\n",
            a.port()
        )
        .as_bytes(),
    );
    assert_eq!(r.status, 200);
    assert_eq!(r.header("content-encoding").as_deref(), Some("gzip"));
    let etag = r.header("etag").unwrap();
    let r = send(
        a,
        format!(
            "GET /app/bicraft_web_bg.wasm HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nIf-None-Match: {etag}\r\n\r\n",
            a.port()
        )
        .as_bytes(),
    );
    assert_eq!(r.status, 304);
    let r = get(a, "/app/bicraft_web_bg.wasm");
    assert!(r.body.starts_with(b"\0asm") && r.header("content-encoding").is_none());
    assert_eq!(get(a, "/app/boot.js").status, 200);
    assert_eq!(get(a, "/app/nope.js").status, 404);
}

#[test]
fn offered_downloads_need_the_token_and_are_attachments() {
    // without interactions nothing is offered
    assert!(start().offer_download("a.csv", b"x".to_vec()).is_none());
    let view = with_interactions();
    let a = view.addr();
    let token = view.interact_token().unwrap().to_string();
    assert!(view.offer_download("a.exe", b"MZ".to_vec()).is_none());
    let url = view
        .offer_download("Sales: \"by\" région.csv", b"Region,Total\r\n".to_vec())
        .unwrap();
    assert!(url.starts_with("api/download/"), "{url}");
    let fetch = |path: &str, tok: Option<&str>| {
        let t = tok
            .map(|t| format!("X-Bicraft-Token: {t}\r\n"))
            .unwrap_or_default();
        send(
            a,
            format!("GET /{path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{t}\r\n", a.port()).as_bytes(),
        )
    };
    // the token is required, the right one
    assert_eq!(fetch(&url, None).status, 403);
    assert_eq!(fetch(&url, Some(&"0".repeat(32))).status, 403);
    let r = fetch(&url, Some(&token));
    assert_eq!(r.status, 200, "{}", r.head);
    assert_eq!(r.body, b"Region,Total\r\n");
    assert_eq!(
        r.header("content-type").as_deref(),
        Some("text/csv; charset=utf-8")
    );
    let cd = r.header("content-disposition").unwrap();
    assert!(cd.starts_with("attachment; filename=\""), "{cd}");
    assert!(!cd.contains('é') && !cd[22..cd.len() - 1].contains('"'), "{cd}");
    assert!(cd.ends_with(".csv\""), "{cd}");
    // an unknown or malformed id
    assert_eq!(
        fetch(&format!("api/download/{}", "a".repeat(32)), Some(&token)).status,
        404
    );
    assert_eq!(fetch("api/download/../state", Some(&token)).status, 400);
    // the oldest of more than eight goes
    for i in 0..8 {
        view.offer_download(&format!("f{i}.pdf"), b"%PDF".to_vec())
            .unwrap();
    }
    assert_eq!(fetch(&url, Some(&token)).status, 404);
}

/// `GET /api/contrast/<page>`: the page of the latest snapshot drawn by the renderer in high
/// contrast (the same image as `render_page` with `high_contrast`, not the plain one), served at
/// its asset id, with the hit map; a missing page or a bad index is refused.
#[test]
fn pages_are_drawn_in_high_contrast() {
    let snap = json!({
        "revision": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Overview", "width": 400, "height": 300,
            "visuals": [{"name": "t1", "type": "textbox", "x": 20, "y": 20, "width": 300, "height": 40,
                "text": {"paragraphs": [{"runs": [{"text": "Sales overview", "font_size": 18}]}]}}]}]}
    });
    let view = start();
    let addr = view.addr();
    // nothing published yet: no page to draw
    assert_eq!(get(addr, "/api/contrast/0").status, 404);
    view.publish(snap.clone());
    let r = get(addr, "/api/contrast/0");
    assert_eq!(r.status, 200, "{}", r.text());
    let body = json_body(&r);
    assert_eq!(
        (body["width"].as_f64(), body["height"].as_f64()),
        (Some(400.0), Some(300.0))
    );
    assert!(body["hits"].is_array());
    let id = body["asset"].as_str().unwrap();
    let png = get(addr, &format!("/api/asset/{id}"));
    assert_eq!(png.status, 200);
    assert_eq!(png.header("content-type").as_deref(), Some("image/png"));
    let draw = |hc: bool| {
        let opts = bicraft_render::RenderOptions {
            scale: 2.0,
            system_fonts: true,
            hits: true,
            high_contrast: hc,
            ..bicraft_render::RenderOptions::default()
        };
        let fonts = bicraft_render::FontBook::with(Vec::new(), true);
        let none = std::collections::HashMap::<String, Vec<u8>>::new();
        bicraft_render::render_page(&snap, 0, &none, &fonts, &opts)
            .unwrap()
            .png
    };
    assert_eq!(png.body, draw(true));
    assert_ne!(png.body, draw(false));
    // drawn once per snapshot: the same answer again
    assert_eq!(json_body(&get(addr, "/api/contrast/0"))["asset"], body["asset"]);
    assert_eq!(get(addr, "/api/contrast/1").status, 404);
    assert_eq!(get(addr, "/api/contrast/x").status, 400);
    assert_eq!(get(addr, "/api/contrast/-1").status, 400);
    // G51: `GET /api/drawn/<page>` draws the same page in its own colours (page.html's
    // report-page tooltips), at an asset id of its own
    let own = get(addr, "/api/drawn/0");
    assert_eq!(own.status, 200, "{}", own.text());
    let own_id = json_body(&own)["asset"].as_str().unwrap().to_string();
    assert_ne!(own_id, id);
    let own_png = get(addr, &format!("/api/asset/{own_id}"));
    assert_eq!(own_png.status, 200);
    assert_eq!(own_png.body, draw(false));
    assert_eq!(get(addr, "/api/drawn/1").status, 404);
    assert_eq!(get(addr, "/api/drawn/x").status, 400);
}

/// #35, G175: a drawing route draws the page from the reader's scroll positions (the query's
/// `s`, `<visual index>.<first>[.<across>[.<legend>]]` joined by `-`), its hit map carries the scroll bar's
/// region and each slicer item's check, a drawing is kept per position, and malformed or
/// out-of-range positions are refused.
#[test]
fn drawn_pages_scroll_from_the_readers_positions() {
    let rows: Vec<Value> = (0..30).map(|i| json!([format!("A{i:02}")])).collect();
    let stack: Vec<Value> = (0..30).map(|i| json!(["k", format!("A{i:02}"), 1])).collect();
    let snap = json!({
        "revision": 1,
        "model": {"culture": "en-US", "tables": []},
        "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Overview", "width": 400, "height": 300,
            "visuals": [{"name": "s", "type": "slicer", "x": 10, "y": 10, "width": 200, "height": 150,
                "slicer": {"mode": "list"},
                "data": {"status": "ok", "columns": [{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}], "rows": rows},
                "fields": [{"role": "Values", "kind": "column", "table": "Sales", "name": "Region"}]},
                {"name": "c", "type": "columnChart", "x": 10, "y": 170, "width": 300, "height": 120,
                "data": {"status": "ok", "columns": [
                    {"name": "K", "role": "Category", "kind": "column", "data_type": "string"},
                    {"name": "S", "role": "Series", "kind": "column", "data_type": "string"},
                    {"name": "V", "role": "Y", "kind": "measure"}], "rows": stack}}]}]}
    });
    let view = start();
    let addr = view.addr();
    view.publish(snap);
    // the scroll bar's region and the first item drawn, from a drawing's hits
    let drawn = |path: &str| {
        let r = get(addr, path);
        assert_eq!(r.status, 200, "{path}: {}", r.text());
        let body = json_body(&r);
        let hits = body["hits"].as_array().cloned().unwrap_or_default();
        let bar = hits
            .iter()
            .find_map(|h| h.get("scroll").cloned())
            .unwrap_or(Value::Null);
        let item = hits
            .iter()
            .find_map(|h| h.get("check").cloned())
            .unwrap_or(Value::Null);
        (body["asset"].as_str().unwrap_or_default().to_string(), bar, item)
    };
    let (top_id, bar, item) = drawn("/api/contrast/0");
    assert_eq!(
        (bar["key"].as_str(), bar["first"].as_u64(), bar["count"].as_u64()),
        (Some("s"), Some(0), Some(30)),
        "{bar}"
    );
    assert_eq!(
        (
            item["label"].as_str(),
            item["index"].as_u64(),
            item["count"].as_u64()
        ),
        (Some("A00"), Some(0), Some(30)),
        "{item}"
    );
    let (moved_id, bar, item) = drawn("/api/contrast/0?s=0.10");
    assert_eq!(bar["first"].as_u64(), Some(10), "{bar}");
    assert_eq!(
        (item["label"].as_str(), item["index"].as_u64()),
        (Some("A10"), Some(10)),
        "{item}"
    );
    assert_ne!(moved_id, top_id);
    assert_ne!(
        get(addr, &format!("/api/asset/{moved_id}")).body,
        get(addr, &format!("/api/asset/{top_id}")).body
    );
    // kept per position; a position past the end shows the last items
    assert_eq!(drawn("/api/contrast/0?s=0.10").0, moved_id);
    assert_eq!(drawn("/api/contrast/0").0, top_id);
    let (_, end, _) = drawn("/api/contrast/0?s=0.999999");
    assert!(
        end["first"].as_u64() > Some(10) && end["first"].as_u64() < Some(30),
        "{end}"
    );
    // the tooltip route takes them too
    assert_eq!(drawn("/api/drawn/0?s=0.10").1["first"].as_u64(), Some(10));
    // each region names its visual (page.html cuts one visual out of the page)
    let body = json_body(&get(addr, "/api/drawn/0"));
    let named = |v: &str| {
        let hits = body["hits"].as_array().unwrap();
        hits.iter().filter(|h| h["visual"] == v).count()
    };
    assert!(named("s") > 0 && named("c") > 0, "{body}");
    assert_eq!(named("s") + named("c"), body["hits"].as_array().unwrap().len());
    // the fourth part is a legend's position
    let legend = |path: &str| {
        let hits = json_body(&get(addr, path))["hits"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        hits.iter()
            .find(|h| h["scroll"]["unit"] == "entries")
            .and_then(|h| h["scroll"]["first"].as_u64())
    };
    assert_eq!(legend("/api/contrast/0"), Some(0));
    assert_eq!(legend("/api/contrast/0?s=1.0.0.5"), Some(5));
    // hostile positions
    let many = vec!["0.1"; 65].join("-");
    for bad in [
        "2.1",
        "0.x",
        "0.",
        "0.1.2.x",
        "0.1.2.3.4",
        "0.2000000001",
        "0.10000000000",
        "0.-1",
        "x",
        &many,
    ] {
        assert_eq!(
            get(addr, &format!("/api/contrast/0?s={bad}")).status,
            400,
            "{bad}"
        );
    }
}
