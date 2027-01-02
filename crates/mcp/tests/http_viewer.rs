//! The live viewer of `bicraft-cli serve` over real sockets (docs/dev/web-deployment.md, "The pages on a server"; docs/dev/auth.md,
//! "The viewer in a browser"): the page and its private views, readers seeing saved files only
//! (also over MCP), a reader's private `file.open` keeping the editor's undo history, copies
//! reloaded on a save, an upload and an external change, the browser login and its logout (an
//! owner's for everyone), logins kept across a restart, CSRF, the trusted header, metrics and
//! logs without model data, the server's caps on DAX timeouts and batches, pages drawn in high
//! contrast for a view, and the viewer turned off.

#[path = "http_viewer/access.rs"]
mod access;
#[path = "http_viewer/drawings.rs"]
mod drawings;
#[path = "http_viewer/editors.rs"]
mod editors;
#[path = "http_viewer/embed.rs"]
mod embed;
#[path = "http_viewer/first.rs"]
mod first;
#[path = "http_viewer/held.rs"]
mod held;
#[path = "http_viewer/kept.rs"]
mod kept;
#[path = "http_viewer/language.rs"]
mod language;
#[path = "http_viewer/live.rs"]
mod live;
#[path = "http_viewer/replicas.rs"]
mod replicas;
#[path = "http_viewer/reports.rs"]
mod reports;
#[path = "http_viewer/rights.rs"]
mod rights;
#[path = "http_viewer/signed_out.rs"]
mod signed_out;
#[path = "http_viewer/table.rs"]
mod table;
#[path = "http_viewer/told.rs"]
mod told;
#[path = "http_viewer/unseen.rs"]
mod unseen;

use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::tempdir::TempDir;
use bicraft_auth::tokens::{self, entry_json};
use bicraft_auth::{Access, AuthConfig, Authenticator, Grant};
use bicraft_mcp::http::HTTP_PROTOCOL_VERSION;
use bicraft_mcp::{HttpConfig, HttpServer};
use bicraft_mcp::{LogFormat, LogSink};
use serde_json::{Value, json};

const MODEL: &str = include_str!("../../engine/tests/table_functions/model.bim");

struct Tokens {
    editor: String,
    reader: String,
    reader2: String,
}

fn tokens() -> Tokens {
    Tokens {
        editor: tokens::generate().unwrap(),
        reader: tokens::generate().unwrap(),
        reader2: tokens::generate().unwrap(),
    }
}

fn auth(t: &Tokens, proxy: bool) -> AuthConfig {
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [("ed", &t.editor), ("rd", &t.reader), ("rd2", &t.reader2)]
        .iter()
        .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
        .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    for (g, access) in [
        ("token:ed=a", Access::Editor),
        ("token:rd=a", Access::Reader),
        ("token:rd2=a", Access::Reader),
        ("user:ana=a", Access::Reader),
    ] {
        c.acl.grants.push(Grant::parse_text_as(g, access).unwrap());
    }
    if proxy {
        c.merge_json(
            &json!({"proxy": {"trusted": ["127.0.0.1/32", "::1/128"]}}),
            std::path::Path::new("."),
        )
        .unwrap();
    }
    c
}

fn config(t: &Tokens) -> HttpConfig {
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(auth(t, false)).unwrap())),
        ..HttpConfig::default()
    }
}

fn start(dir: &TempDir, config: HttpConfig) -> HttpServer {
    HttpServer::start("127.0.0.1:0".parse().unwrap(), dir.path(), config).unwrap()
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
        self.head.lines().find_map(|l| {
            let (n, v) = l.split_once(':')?;
            n.trim().eq_ignore_ascii_case(name).then(|| v.trim().to_string())
        })
    }
}

fn send(addr: SocketAddr, bytes: &[u8]) -> Response {
    let mut s = TcpStream::connect(addr).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    s.write_all(bytes).unwrap();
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

/// A request with extra header lines (each ending in `\r\n`). The answer's end can come before the server
/// counts its connection out: a refusal for too many connections is asked again, for ten seconds at most.
fn request(addr: SocketAddr, method: &str, path: &str, headers: &str, body: &[u8]) -> Response {
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{headers}Content-Length: {}\r\n\r\n",
        body.len()
    );
    let mut bytes = req.into_bytes();
    bytes.extend_from_slice(body);
    let start = std::time::Instant::now();
    loop {
        let r = send(addr, &bytes);
        let refused = r.status == 503 && r.text().contains("too many connections");
        if !refused || start.elapsed() > Duration::from_secs(10) {
            return r;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn bearer(token: &str) -> String {
    format!("Authorization: Bearer {token}\r\n")
}

fn call(addr: SocketAddr, token: &str, tool: &str, args: Value) -> Value {
    call_as(addr, &bearer(token), tool, args)
}

/// A tool call made by the identity of `auth` (its request headers).
fn call_as(addr: SocketAddr, auth: &str, tool: &str, args: Value) -> Value {
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": tool, "arguments": args, "_meta": {
            "io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let headers = format!(
        "Content-Type: application/json\r\nAccept: application/json\r\n\
         MCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\nMcp-Method: tools/call\r\nMcp-Name: {tool}\r\n{auth}"
    );
    let r = request(addr, "POST", "/w/a/mcp", &headers, body.as_bytes());
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()["result"].clone()
}

fn ok(addr: SocketAddr, token: &str, tool: &str, args: Value) -> Value {
    let r = call(addr, token, tool, args.clone());
    assert_eq!(r["isError"], false, "{tool} {args}: {r}");
    r["structuredContent"].clone()
}

fn run(addr: SocketAddr, token: &str, command: &str, params: Value) -> Value {
    ok(
        addr,
        token,
        "run_command",
        json!({"command": command, "params": params}),
    )
}

/// The value of a one-measure DAX query over MCP.
fn measure(addr: SocketAddr, token: &str, name: &str) -> f64 {
    let r = ok(
        addr,
        token,
        "evaluate_dax_query",
        json!({"query": format!("EVALUATE ROW(\"v\", [{name}])")}),
    );
    r["results"][0]["rows"][0]["[v]"].as_f64().unwrap_or(f64::NAN)
}

/// A page: its view id and interaction token (from the page's meta slots).
struct Page {
    vid: String,
    token: String,
}

fn meta(html: &str, name: &str) -> String {
    let needle = format!(r#"<meta name="{name}" content=""#);
    let at = html.find(&needle).unwrap_or_else(|| panic!("no {name}")) + needle.len();
    html[at..].split('"').next().unwrap().to_string()
}

fn page(addr: SocketAddr, auth: &str) -> Page {
    let r = request(addr, "GET", "/w/a/view/?ui=html", auth, b"");
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.header("content-security-policy").is_some());
    let html = r.text();
    assert!(html.contains(r#"<meta name="bicraft-download" content="1">"#));
    // never the open-in-Desktop token on a server
    assert!(html.contains(r#"<meta name="bicraft-open-token" content="">"#));
    Page {
        vid: meta(&html, "bicraft-view-id"),
        token: meta(&html, "bicraft-interact-token"),
    }
}

fn state(addr: SocketAddr, auth: &str, p: &Page) -> Value {
    let r = request(
        addr,
        "GET",
        &format!("/w/a/view/api/state?v={}", p.vid),
        auth,
        b"",
    );
    assert_eq!(r.status, 200, "{}", r.text());
    r.json()
}

fn interact(addr: SocketAddr, auth: &str, p: &Page, action: &Value) -> Response {
    let body = action.to_string();
    let headers = format!(
        "{auth}Origin: http://127.0.0.1\r\nSec-Fetch-Site: same-origin\r\nX-Bicraft-Token: {}\r\n\
         Content-Type: application/json\r\n",
        p.token
    );
    request(
        addr,
        "POST",
        &format!("/w/a/view/api/interact?v={}", p.vid),
        &headers,
        body.as_bytes(),
    )
}

/// The first value of visual `name` in a snapshot, waiting out visuals left without data.
fn card(addr: SocketAddr, auth: &str, p: &Page, name: &str) -> Value {
    for _ in 0..100 {
        let snap = state(addr, auth, p);
        let pages = snap
            .pointer("/report/pages")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let v = pages
            .iter()
            .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
            .find(|v| v["name"] == name)
            .unwrap_or_else(|| panic!("no visual {name}: {snap}"));
        if !v["data"].is_null() {
            return v["data"]["rows"][0][0].clone();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("visual {name} never got its data")
}

/// Builds and saves `shop.pbip` (Sales by Category, a slicer and a card) as the editor; returns
/// the slicer's and the card's names.
fn shop(addr: SocketAddr, ed: &str) -> (String, String) {
    let sales = r#"#table({"Category", "Amount"}, {{"Wheels", 100}, {"Wheels", 50}, {"Toys", 5}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Main"})),
    ] {
        run(addr, ed, id, p);
    }
    let add = |ty: &str, field: &str| -> String {
        run(
            addr,
            ed,
            "visual.add",
            json!({"page": "Main", "visual_type": ty, "x": 0, "y": 0, "width": 100, "height": 100,
                   "fields": [{"role": "Values", "field": field}]}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let slicer = add("slicer", "Sales[Category]");
    let card = add("card", "[Total]");
    run(addr, ed, "file.save_as", json!({"path": "shop.pbip"}));
    (slicer, card)
}

fn workspace(name: &str) -> TempDir {
    let dir = TempDir::new(name);
    std::fs::create_dir_all(dir.path().join("a")).unwrap();
    std::fs::write(dir.path().join("a").join("model.bim"), MODEL).unwrap();
    dir
}

/// G73: `GET …/api/contrast/<page>?v=<view>` draws the page of the view's own snapshot (its
/// slicer included) in high contrast, as `bicraft-cli view` does; the image goes to that view
/// only, and every text the page draws in its own colours is still drawn.
#[test]
fn a_views_page_is_drawn_in_high_contrast() {
    let t = tokens();
    let dir = workspace("viewer-contrast");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (rd, rd2) = (bearer(&t.reader), bearer(&t.reader2));
    let (slicer, card_name) = shop(a, &t.editor);
    let p = page(a, &rd);
    let r = interact(
        a,
        &rd,
        &p,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(card(a, &rd, &p, &card_name), json!(5));
    let snap = state(a, &rd, &p);
    // the page holding the slicer and the card (report.new made a first, empty one)
    let main = snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .position(|p| p["display_name"] == "Main")
        .unwrap();

    let contrast =
        |auth: &str, path: &str| request(a, "GET", &format!("/w/a/view/api/contrast/{path}"), auth, b"");
    let r = contrast(&rd, &format!("{main}?v={}", p.vid));
    assert_eq!(r.status, 200, "{}", r.text());
    let body = r.json();
    assert!(body["hits"].is_array());
    let id = body["asset"].as_str().unwrap().to_string();
    let png = request(
        a,
        "GET",
        &format!("/w/a/view/api/asset/{id}?v={}", p.vid),
        &rd,
        b"",
    );
    assert_eq!(png.status, 200, "{}", png.text());
    assert_eq!(png.header("content-type").as_deref(), Some("image/png"));
    // the browser keeps it, a cache between them does not
    let kept = png.header("cache-control").unwrap_or_default();
    assert!(kept.contains("private") && !kept.contains("public"), "{kept}");
    // another identity gets neither the drawing nor the view
    let other = request(
        a,
        "GET",
        &format!("/w/a/view/api/asset/{id}?v={}", p.vid),
        &rd2,
        b"",
    );
    assert_eq!(other.status, 404);
    assert_eq!(contrast(&rd2, &format!("{main}?v={}", p.vid)).status, 404);
    assert_eq!(contrast(&rd, &format!("9?v={}", p.vid)).status, 404);
    assert_eq!(contrast(&rd, &format!("x?v={}", p.vid)).status, 400);

    // the picture is the view's snapshot drawn in high contrast, not in its own colours
    let draw = |hc: bool, text_dump: bool| {
        let opts = bicraft_render::RenderOptions {
            scale: 2.0,
            system_fonts: true,
            hits: true,
            high_contrast: hc,
            text_dump,
            ..bicraft_render::RenderOptions::default()
        };
        let fonts = bicraft_render::FontBook::with(Vec::new(), true);
        let none = std::collections::HashMap::<String, Vec<u8>>::new();
        bicraft_render::render_page(&snap, main, &none, &fonts, &opts).unwrap()
    };
    assert_eq!(png.body, draw(true, false).png);
    assert_ne!(png.body, draw(false, false).png);
    // every text the page draws (the card's filtered value, the slicer's items) is still drawn
    let texts = |hc: bool| -> Vec<String> {
        let mut t: Vec<String> = draw(hc, true).texts.into_iter().map(|r| r.text).collect();
        t.sort();
        t
    };
    let own = texts(false);
    assert!(own.iter().any(|t| t == "5"), "{own:?}");
    assert_eq!(texts(true), own);
}

/// G51: `GET …/api/drawn/<page>?v=<view>` (report-page tooltips) draws the page of the view's own
/// snapshot in its own colours, as `bicraft-cli view` does; the image goes to that view only, and
/// the view's high-contrast drawing stays served beside it.
#[test]
fn a_views_tooltip_page_is_drawn_in_its_own_colours() {
    let t = tokens();
    let dir = workspace("viewer-drawn");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (rd, rd2) = (bearer(&t.reader), bearer(&t.reader2));
    let (slicer, card_name) = shop(a, &t.editor);
    let p = page(a, &rd);
    let r = interact(
        a,
        &rd,
        &p,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(card(a, &rd, &p, &card_name), json!(5));
    let snap = state(a, &rd, &p);
    let main = snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .position(|p| p["display_name"] == "Main")
        .unwrap();

    let get = |auth: &str, path: &str| request(a, "GET", &format!("/w/a/view/api/{path}"), auth, b"");
    let asset_of = |r: &Response| r.json()["asset"].as_str().unwrap().to_string();
    let hc = get(&rd, &format!("contrast/{main}?v={}", p.vid));
    assert_eq!(hc.status, 200, "{}", hc.text());
    let r = get(&rd, &format!("drawn/{main}?v={}", p.vid));
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.json()["hits"].is_array());
    let (id, hc_id) = (asset_of(&r), asset_of(&hc));
    assert_ne!(id, hc_id);
    let png = get(&rd, &format!("asset/{id}?v={}", p.vid));
    assert_eq!(png.status, 200, "{}", png.text());
    assert_eq!(png.header("content-type").as_deref(), Some("image/png"));
    // the high-contrast drawing of the same view is still served
    assert_eq!(get(&rd, &format!("asset/{hc_id}?v={}", p.vid)).status, 200);
    // another identity gets neither the drawing nor the view
    assert_eq!(get(&rd2, &format!("asset/{id}?v={}", p.vid)).status, 404);
    assert_eq!(get(&rd2, &format!("drawn/{main}?v={}", p.vid)).status, 404);
    assert_eq!(get(&rd, &format!("drawn/9?v={}", p.vid)).status, 404);
    assert_eq!(get(&rd, &format!("drawn/x?v={}", p.vid)).status, 400);
    // #35: the reader's scroll positions (`s`) reach the drawing, checked as hostile input
    let sl = snap["report"]["pages"][main]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .position(|v| v["name"] == slicer)
        .unwrap();
    let scrolled = get(&rd, &format!("contrast/{main}?v={}&s={sl}.2", p.vid));
    assert_eq!(scrolled.status, 200, "{}", scrolled.text());
    assert_eq!(
        get(&rd, &format!("contrast/{main}?v={}&s=9999.1", p.vid)).status,
        400
    );

    // the picture is the view's filtered snapshot drawn in its own colours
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
        bicraft_render::render_page(&snap, main, &none, &fonts, &opts).unwrap()
    };
    assert_eq!(png.body, draw(false).png);
    assert_ne!(png.body, draw(true).png);
}

/// Two interactions of one view at the same time, as a browser sends a slicer's click and a page
/// tab's: both hold.
#[test]
fn a_views_interactions_at_the_same_time_all_hold() {
    let t = tokens();
    let dir = workspace("viewer-interact-turns");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let rd = bearer(&t.reader);
    let (slicer, card_name) = shop(a, &t.editor);
    let p = page(a, &rd);
    let snap = state(a, &rd, &p);
    let pages: Vec<Value> = snap["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["name"].clone())
        .collect();
    let all = card(a, &rd, &p, &card_name);
    for turn in 0..40 {
        let toggle = json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"});
        let go = json!({"action": "page", "page": pages[turn % 2]});
        std::thread::scope(|s| {
            for action in [&toggle, &go] {
                let (rd, p) = (&rd, &p);
                s.spawn(move || {
                    let r = interact(a, rd, p, action);
                    assert_eq!(r.status, 200, "{}", r.text());
                });
            }
        });
        let snap = state(a, &rd, &p);
        assert_eq!(snap["report"]["active_page"], pages[turn % 2], "turn {turn}");
        let filtered = card(a, &rd, &p, &card_name) != all;
        assert_eq!(filtered, turn % 2 == 0, "turn {turn}");
    }
}

#[test]
fn private_views_and_readers_see_saved_files() {
    let t = tokens();
    let dir = workspace("viewer-private");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (ed, rd, rd2) = (bearer(&t.editor), bearer(&t.reader), bearer(&t.reader2));
    let (slicer, card_name) = shop(a, &t.editor);

    // the page: /view redirects to /view/; the open-in-Desktop route does not exist on a server
    let r = request(a, "GET", "/w/a/view", &rd, b"");
    assert_eq!(r.status, 308);
    assert_eq!(r.header("location").as_deref(), Some("/w/a/view/"));
    let r1 = page(a, &rd);
    let r2 = page(a, &rd2);
    let e1 = page(a, &ed);
    assert_ne!(r1.vid, r2.vid);
    let r = request(a, "POST", "/w/a/view/api/open-in-desktop", &rd, b"");
    assert_eq!(r.status, 404);

    // everybody starts on the saved file; a reader is served by the clean editor session
    assert_eq!(card(a, &rd, &r1, &card_name), json!(155));
    let snap = state(a, &rd, &r1);
    assert_eq!(snap["view"]["role"], "reader");
    assert_eq!(snap["view"]["session"], "editor");
    assert_eq!(
        snap["source"]["path"], "shop.pbip",
        "workspace-relative paths only"
    );
    assert!(
        snap["source"]["download"]["path"].is_null(),
        "a project downloads file by file"
    );

    // reader 1's slicer changes reader 1's view only (nor the editor's, nor the session's)
    let r = interact(
        a,
        &rd,
        &r1,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["result"]["changed"], true);
    assert_eq!(card(a, &rd, &r1, &card_name), json!(5));
    assert_eq!(card(a, &rd2, &r2, &card_name), json!(155));
    assert_eq!(card(a, &ed, &e1, &card_name), json!(155));
    assert_eq!(run(a, &t.editor, "view.interactions", json!({}))["seq"], 0);
    // another identity cannot use reader 1's view
    let r = request(a, "GET", &format!("/w/a/view/api/state?v={}", r1.vid), &rd2, b"");
    assert_eq!(r.status, 404);

    // the editor edits without saving: the editor sees it, readers keep the saved values (from a
    // read-only copy), over MCP too
    run(
        a,
        &t.editor,
        "measure.set",
        json!({"name": "Total", "expression": "SUM(Sales[Amount]) * 2"}),
    );
    assert_eq!(card(a, &ed, &e1, &card_name), json!(310));
    assert_eq!(card(a, &rd2, &r2, &card_name), json!(155));
    assert_eq!(
        card(a, &rd, &r1, &card_name),
        json!(5),
        "reader 1 keeps its slicer"
    );
    assert_eq!(state(a, &rd2, &r2)["view"]["session"], "copy");
    assert_eq!(measure(a, &t.reader, "Total"), 155.0);
    assert_eq!(measure(a, &t.editor, "Total"), 310.0);
    let metrics = server.metrics_text();
    assert!(metrics.contains("bicraft_viewer_copies_open 1"), "{metrics}");
    assert!(metrics.contains("bicraft_viewer_copy_loads_total 1"), "{metrics}");

    // the editor saves: readers see the new values on their next call
    ok(a, &t.editor, "save", json!({}));
    assert_eq!(card(a, &rd2, &r2, &card_name), json!(310));
    assert_eq!(measure(a, &t.reader, "Total"), 310.0);
    assert_eq!(state(a, &rd2, &r2)["view"]["session"], "editor");

    // nothing a viewer did wrote a file, and the editor's history is intact
    let history = run(a, &t.editor, "edit.history", json!({}));
    assert!(history.to_string().contains("measure.set"), "{history}");
}

/// A server that closes no idle workspace still gives back what it kept for the readers of a quiet one: the copy of
/// the saved file and the pages nobody has open, without waiting for a request.
#[test]
fn a_quiet_workspace_keeps_no_copy_for_its_readers() {
    let t = tokens();
    let dir = workspace("viewer-quiet");
    let clock = bicraft_mcp::http::IdleClock::default();
    let quiet = HttpConfig {
        idle_clock: Some(clock.clone()),
        ..config(&t)
    };
    assert_eq!(quiet.idle_timeout, None);
    let server = start(&dir, quiet);
    let a = server.addr();
    ok(a, &t.editor, "open_file", json!({"path": "model.bim"}));
    run(
        a,
        &t.editor,
        "measure.add",
        json!({"table": "Sales", "name": "Unsaved", "expression": "1"}),
    );
    ok(a, &t.reader, "model_summary", json!({}));
    let says = |line: &str| server.metrics_text().contains(line);
    assert!(says("bicraft_viewer_copies_open 1"), "{}", server.metrics_text());
    clock.advance(Duration::from_secs(3600));
    let end = std::time::Instant::now() + Duration::from_secs(20);
    while !says("bicraft_viewer_copies_open 0") {
        assert!(
            std::time::Instant::now() < end,
            "the copy stays: {}",
            server.metrics_text()
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    // (the session stays: nobody asked for it to be closed, and it has unsaved edits)
    assert!(says("bicraft_workspaces_open 1"));
    let history = run(a, &t.editor, "edit.history", json!({}));
    assert!(history.to_string().contains("measure.add"), "{history}");
}

#[test]
fn a_readers_file_open_is_private_and_keeps_the_editors_history() {
    let t = tokens();
    let dir = workspace("viewer-open");
    std::fs::write(dir.path().join("a").join("other.bim"), MODEL).unwrap();
    let server = start(&dir, config(&t));
    let a = server.addr();
    ok(a, &t.editor, "open_file", json!({"path": "model.bim"}));
    ok(
        a,
        &t.editor,
        "add_measure",
        json!({"table": "Product", "name": "Draft", "expression": "1"}),
    );
    let before = run(a, &t.editor, "edit.history", json!({}));

    // the reader opens another file, then the editor's file: allowed (private), unsaved edits
    // stay invisible to the reader
    let r = ok(a, &t.reader, "open_file", json!({"path": "other.bim"}));
    assert_eq!(r["private"], true, "{r}");
    assert_eq!(r["path"], "other.bim");
    ok(a, &t.reader, "open_file", json!({"path": "model.bim"}));
    let summary = ok(a, &t.reader, "model_summary", json!({})).to_string();
    assert!(
        summary.contains("Avg Price") && !summary.contains("Draft"),
        "{summary}"
    );
    // a reader's open inside a batch is refused (it runs as a call of its own)
    let r = call(
        a,
        &t.reader,
        "batch",
        json!({"commands": [{"command": "file.open", "params": {"path": "model.bim"}}]}),
    );
    assert_eq!(r["isError"], true);
    // a path leaving the workspace is refused like any tool path
    let r = call(a, &t.reader, "open_file", json!({"path": "../x.bim"}));
    assert_eq!(r["isError"], true, "{r}");

    // the editor's session, draft and undo history are untouched
    assert_eq!(run(a, &t.editor, "edit.history", json!({})), before);
    assert!(
        ok(a, &t.editor, "model_summary", json!({}))
            .to_string()
            .contains("Draft")
    );
    run(a, &t.editor, "edit.undo", json!({}));
    assert!(
        !ok(a, &t.editor, "model_summary", json!({}))
            .to_string()
            .contains("Draft")
    );
}

#[test]
fn copies_reload_when_the_saved_file_changes() {
    let t = tokens();
    let dir = workspace("viewer-reload");
    let server = start(&dir, config(&t));
    let a = server.addr();
    ok(a, &t.reader, "open_file", json!({"path": "model.bim"}));
    let probe = r#"EVALUATE ROW("v", 1)"#;
    let _ = probe;
    let has = |name: &str| {
        ok(a, &t.reader, "model_summary", json!({}))
            .to_string()
            .contains(name)
    };
    assert!(!has("Uploaded"));

    // an upload over the file (through the server): the reader's copy is reloaded
    let changed = MODEL.replacen(
        "\"measures\": [",
        "\"measures\": [{\"name\": \"Uploaded\", \"expression\": \"1\"},",
        1,
    );
    assert_ne!(changed, MODEL, "the fixture has a measures list");
    let r = request(
        a,
        "PUT",
        "/w/a/files/model.bim",
        &format!("{}Overwrite: T\r\n", bearer(&t.editor)),
        changed.as_bytes(),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(has("Uploaded"));

    // an external change (another process wrote the file): the fingerprint differs
    let external = MODEL.replacen(
        "\"measures\": [",
        "\"measures\": [{\"name\": \"External\", \"expression\": \"2\"},",
        1,
    );
    std::thread::sleep(Duration::from_millis(20));
    std::fs::write(dir.path().join("a").join("model.bim"), external).unwrap();
    assert!(has("External") && !has("Uploaded"));
    let metrics = server.metrics_text();
    assert!(metrics.contains("bicraft_viewer_copy_loads_total 3"), "{metrics}");
}

#[test]
fn copies_are_capped_and_evicted() {
    let t = tokens();
    let dir = workspace("viewer-cap");
    std::fs::write(dir.path().join("a").join("other.bim"), MODEL).unwrap();
    let server = start(&dir, config(&t));
    let a = server.addr();
    // two readers on two files with one copy slot: the unused copy makes room
    ok(a, &t.reader, "open_file", json!({"path": "model.bim"}));
    ok(a, &t.reader2, "open_file", json!({"path": "other.bim"}));
    ok(a, &t.reader, "model_summary", json!({}));
    ok(a, &t.reader2, "model_summary", json!({}));
    let metrics = server.metrics_text();
    assert!(metrics.contains("bicraft_viewer_copies_open 1"), "{metrics}");
    assert!(metrics.contains("bicraft_viewer_copy_loads_total 4"), "{metrics}");
}

#[test]
fn browser_login_with_a_one_time_url() {
    let t = tokens();
    let dir = workspace("viewer-login");
    std::fs::create_dir_all(dir.path().join("b")).unwrap();
    let server = start(&dir, config(&t));
    let a = server.addr();
    // without credentials: 401; a login needs a bearer credential
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", "", b"").status, 401);
    assert_eq!(request(a, "POST", "/w/a/view/login", "", b"").status, 401);
    let r = request(a, "POST", "/w/a/view/login", &bearer(&t.reader), b"");
    assert_eq!(r.status, 200, "{}", r.text());
    let url = r.json()["url"].as_str().unwrap().to_string();
    let path = url.split_once("127.0.0.1").unwrap().1;
    let path = &path[path.find('/').unwrap()..];
    assert!(path.starts_with("/w/a/view/login/"), "{path}");
    // the code buys a cookie once
    let r = request(a, "GET", path, "", b"");
    assert_eq!(r.status, 303, "{}", r.text());
    assert_eq!(r.header("location").as_deref(), Some("/w/a/view/"));
    let set = r.header("set-cookie").unwrap();
    assert!(
        set.contains("HttpOnly") && set.contains("SameSite=Lax") && set.contains("Path=/w/a/"),
        "{set}"
    );
    assert!(!set.contains("Secure"), "plain http test server");
    let sid = set.split(';').next().unwrap().to_string();
    assert_eq!(request(a, "GET", path, "", b"").status, 404, "single use");
    let cookie = format!("Cookie: {sid}\r\n");
    let p = page(a, &cookie);
    assert_eq!(state(a, &cookie, &p)["view"]["role"], "reader");
    // the cookie reads files (the download link), never writes them
    assert_eq!(
        request(a, "GET", "/w/a/files/model.bim", &cookie, b"").status,
        200
    );
    assert_eq!(request(a, "PUT", "/w/a/files/x.txt", &cookie, b"x").status, 401);
    assert_eq!(
        request(a, "DELETE", "/w/a/files/model.bim", &cookie, b"").status,
        401
    );
    // nor the MCP endpoint, nor another workspace
    let body = b"{}";
    assert_eq!(
        request(
            a,
            "POST",
            "/w/a/mcp",
            &format!("{cookie}Content-Type: application/json\r\n"),
            body
        )
        .status,
        401
    );
    assert_eq!(request(a, "GET", "/w/b/view/?ui=html", &cookie, b"").status, 401);
    // a forged or malformed cookie
    let forged = format!("Cookie: bicraft_view={}\r\n", "a".repeat(64));
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", &forged, b"").status, 401);
    assert_eq!(
        request(a, "GET", "/w/a/view/?ui=html", "Cookie: bicraft_view=x\r\n", b"").status,
        401
    );
    // a stale or foreign code
    assert_eq!(
        request(a, "GET", &format!("/w/a/view/login/{}", "0".repeat(64)), "", b"").status,
        404
    );
    let r = request(a, "POST", "/w/b/view/login", &bearer(&t.reader), b"");
    assert_eq!(r.status, 404, "no grant on b");
}

#[test]
fn csrf_and_origin_checks_on_interactions() {
    let t = tokens();
    let dir = workspace("viewer-csrf");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let rd = bearer(&t.reader);
    shop(a, &t.editor);
    let p = page(a, &rd);
    let path = format!("/w/a/view/api/interact?v={}", p.vid);
    let body = br#"{"action":"reset"}"#;
    for (why, headers) in [
        ("no token", format!("{rd}Content-Type: application/json\r\n")),
        (
            "wrong token",
            format!(
                "{rd}X-Bicraft-Token: {}\r\nContent-Type: application/json\r\n",
                "0".repeat(32)
            ),
        ),
        (
            "foreign origin",
            format!(
                "{rd}Origin: http://evil.example\r\nX-Bicraft-Token: {}\r\nContent-Type: application/json\r\n",
                p.token
            ),
        ),
        (
            "cross-site",
            format!(
                "{rd}Sec-Fetch-Site: cross-site\r\nX-Bicraft-Token: {}\r\nContent-Type: application/json\r\n",
                p.token
            ),
        ),
    ] {
        let r = request(a, "POST", &path, &headers, body);
        assert_eq!(r.status, 403, "{why}: {}", r.text());
    }
    let ok_headers = format!(
        "{rd}Origin: http://127.0.0.1\r\nSec-Fetch-Site: same-origin\r\nX-Bicraft-Token: {}\r\n\
         Content-Type: application/json\r\n",
        p.token
    );
    assert_eq!(request(a, "POST", &path, &ok_headers, body).status, 200);
    // body checks
    let r = request(
        a,
        "POST",
        &path,
        &ok_headers.replace("application/json", "text/plain"),
        body,
    );
    assert_eq!(r.status, 415);
    assert_eq!(request(a, "POST", &path, &ok_headers, b"[1]").status, 400);
    let big = vec![b' '; 70 * 1024];
    assert_eq!(request(a, "POST", &path, &ok_headers, &big).status, 413);
    // a bad action is the engine's error, the view unchanged
    let r = interact(a, &rd, &p, &json!({"action": "nope"}));
    assert_eq!(r.status, 400);
    // GET only on the read routes, POST only on interact
    assert_eq!(request(a, "POST", "/w/a/view/api/state", &rd, b"").status, 405);
    assert_eq!(request(a, "GET", &path, &rd, b"").status, 405);
    // a Host outside the allow-list
    let r = send(
        a,
        format!("GET /w/a/view/ HTTP/1.1\r\nHost: evil.example\r\n{rd}\r\n").as_bytes(),
    );
    assert_eq!(r.status, 403);
}

#[test]
fn trusted_header_and_no_authentication() {
    let t = tokens();
    let dir = workspace("viewer-proxy");
    let server = start(
        &dir,
        HttpConfig {
            auth: Some(Arc::new(Authenticator::new(auth(&t, true)).unwrap())),
            // a gateway in front rewrites Host: the public origin is an allowed origin
            allowed_origins: vec!["https://gw.example".into()],
            ..HttpConfig::default()
        },
    );
    let a = server.addr();
    let ana = "X-Forwarded-User: ana\r\n";
    let p = page(a, ana);
    assert_eq!(state(a, ana, &p)["view"]["role"], "reader");
    let body = br#"{"action":"reset"}"#;
    for (origin, expected) in [("https://gw.example", 200), ("https://evil.example", 403)] {
        let headers = format!(
            "{ana}Origin: {origin}\r\nX-Bicraft-Token: {}\r\nContent-Type: application/json\r\n",
            p.token
        );
        let path = format!("/w/a/view/api/interact?v={}", p.vid);
        assert_eq!(
            request(a, "POST", &path, &headers, body).status,
            expected,
            "{origin}"
        );
    }
    // someone without a grant: 404 like a missing workspace
    assert_eq!(
        request(a, "GET", "/w/a/view/?ui=html", "X-Forwarded-User: bob\r\n", b"").status,
        404
    );
    drop(server);

    // a loopback server without authentication: every caller is an editor
    let server = start(&dir, HttpConfig::default());
    let a = server.addr();
    let p = page(a, "");
    let snap = state(a, "", &p);
    assert_eq!(snap["view"]["role"], "editor");
    // no login on a server without authentication
    assert_eq!(request(a, "POST", "/w/a/view/login", "", b"").status, 404);
    // unknown routes and workspaces
    assert_eq!(request(a, "GET", "/w/a/view/nope", "", b"").status, 404);
    assert_eq!(request(a, "GET", "/w/zz/view/?ui=html", "", b"").status, 404);
}

#[test]
fn events_logs_and_metrics_carry_no_model_data() {
    let t = tokens();
    let dir = workspace("viewer-obs");
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink_lines = Arc::clone(&lines);
    let sink = LogSink(Arc::new(move |l: &str| {
        sink_lines.lock().unwrap().push(l.to_string())
    }));
    let mut c = config(&t);
    c.log_format = LogFormat::Json;
    c.log_sink = Some(sink);
    let server = start(&dir, c);
    let a = server.addr();
    let rd = bearer(&t.reader);
    let (slicer, card_name) = shop(a, &t.editor);
    let p = page(a, &rd);
    assert_eq!(card(a, &rd, &p, &card_name), json!(155));
    // the event stream sends a first event at once
    let mut s = TcpStream::connect(a).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    s.write_all(
        format!(
            "GET /w/a/view/api/events?v={} HTTP/1.1\r\nHost: 127.0.0.1\r\n{rd}\r\n",
            p.vid
        )
        .as_bytes(),
    )
    .unwrap();
    let mut got = Vec::new();
    let mut buf = [0u8; 4096];
    while !String::from_utf8_lossy(&got).contains("event: snapshot") {
        let n = s.read(&mut buf).unwrap();
        assert!(n > 0, "stream closed");
        got.extend_from_slice(&buf[..n]);
    }
    assert!(String::from_utf8_lossy(&got).contains("text/event-stream"));
    drop(s);
    let r = interact(
        a,
        &rd,
        &p,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200);
    let metrics = server.metrics_text();
    assert!(metrics.contains(r#"route="view""#), "{metrics}");
    assert!(
        metrics.contains("bicraft_viewer_interactions_total 1"),
        "{metrics}"
    );
    assert!(metrics.contains("bicraft_viewer_pages_total 1"), "{metrics}");
    // (a request is logged once it is answered)
    for _ in 0..1000 {
        let logged = |view: &str| lines.lock().unwrap().iter().any(|l| l.contains(view));
        if logged(r#""view":"interact""#) && logged(r#""view":"state""#) {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let lines = lines.lock().unwrap().clone();
    let views: Vec<&String> = lines.iter().filter(|l| l.contains(r#""route":"view""#)).collect();
    assert!(
        views.iter().any(|l| l.contains(r#""view":"interact""#)),
        "{lines:?}"
    );
    assert!(views.iter().any(|l| l.contains(r#""view":"state""#)), "{lines:?}");
    for l in &lines {
        for secret in ["Toys", "Wheels", "Total", "shop.pbip", "Amount", &t.reader] {
            assert!(!l.contains(secret), "{secret} in {l}");
        }
    }
}

#[test]
fn the_viewer_can_be_turned_off() {
    let dir = workspace("viewer-off");
    let server = start(
        &dir,
        HttpConfig {
            viewer: false,
            ..HttpConfig::default()
        },
    );
    assert_eq!(
        request(server.addr(), "GET", "/w/a/view/?ui=html", "", b"").status,
        404
    );
}

/// `POST …/view/api/session`: a native client's view (bicraft-desktop), with the same checks as
/// the page, bearer credentials only.
fn session(addr: SocketAddr, auth: &str) -> Response {
    request(addr, "POST", "/w/a/view/api/session", auth, b"")
}

#[test]
fn native_clients_get_a_view_without_the_page() {
    let t = tokens();
    let dir = workspace("viewer-session");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (ed, rd) = (bearer(&t.editor), bearer(&t.reader));
    let (slicer, card_name) = shop(a, &t.editor);

    // no credentials, a wrong token, GET: refused; another workspace looks missing
    assert_eq!(session(a, "").status, 401);
    assert_eq!(session(a, &bearer(&"x".repeat(43))).status, 401);
    assert_eq!(request(a, "GET", "/w/a/view/api/session", &rd, b"").status, 405);
    assert_eq!(request(a, "POST", "/w/b/view/api/session", &rd, b"").status, 404);

    // a reader and an editor each get a view, their role and an interaction token
    let r = session(a, &rd);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let j = r.json();
    assert_eq!(j["version"], 1);
    assert_eq!(j["access"], "reader");
    let rv = Page {
        vid: j["view"].as_str().unwrap().to_string(),
        token: j["token"].as_str().unwrap().to_string(),
    };
    assert_eq!(rv.vid.len(), 32);
    assert_eq!(session(a, &ed).json()["access"], "editor");

    // the view works like a page's: state, a slicer click on this view only
    assert_eq!(card(a, &rd, &rv, &card_name), json!(155));
    let r = interact(
        a,
        &rd,
        &rv,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(card(a, &rd, &rv, &card_name), json!(5));
    // a native client sends no Origin: the token alone is checked
    let body = json!({"action": "reset"}).to_string();
    let headers = format!(
        "{rd}X-Bicraft-Token: {}\r\nContent-Type: application/json\r\n",
        rv.token
    );
    let r = request(
        a,
        "POST",
        &format!("/w/a/view/api/interact?v={}", rv.vid),
        &headers,
        body.as_bytes(),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    let headers = format!(
        "{rd}X-Bicraft-Token: {}\r\nContent-Type: application/json\r\n",
        "0".repeat(32)
    );
    let r = request(
        a,
        "POST",
        &format!("/w/a/view/api/interact?v={}", rv.vid),
        &headers,
        body.as_bytes(),
    );
    assert_eq!(r.status, 403);

    // the browser cookie cannot mint a view (a cross-site form would)
    let r = request(a, "POST", "/w/a/view/login", &rd, b"");
    let url = r.json()["url"].as_str().unwrap().to_string();
    let path = url.split_once("127.0.0.1").unwrap().1;
    let path = &path[path.find('/').unwrap()..];
    let set = request(a, "GET", path, "", b"").header("set-cookie").unwrap();
    let cookie = format!("Cookie: {}\r\n", set.split(';').next().unwrap());
    assert_eq!(session(a, &cookie).status, 401);
}

/// `…/view/app/`: the browser build of the egui app (docs/dev/browser-app.md, "Serving"), with the page's checks and
/// its own private view; its files under `app/`. In a build without the app (no
/// `BICRAFT_WEBUI_DIR`), the routes answer 404 and say so.
#[test]
fn the_browser_app_gets_its_own_view() {
    let t = tokens();
    let dir = workspace("viewer-app");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let rd = bearer(&t.reader);
    let (_slicer, card_name) = shop(a, &t.editor);

    // the page's checks: credentials, the workspace ACL, GET only
    assert_eq!(request(a, "GET", "/w/a/view/app/", "", b"").status, 401);
    assert_eq!(request(a, "GET", "/w/b/view/app/", &rd, b"").status, 404);
    let r = request(a, "GET", "/w/a/view/app", &rd, b"");
    assert_eq!(r.status, 308);
    assert_eq!(r.header("location").as_deref(), Some("/w/a/view/app/"));

    let r = request(a, "GET", "/w/a/view/app/", &rd, b"");
    if !bicraft_view::webui::available() {
        assert_eq!(r.status, 404);
        assert!(r.text().contains("without the browser app"), "{}", r.text());
        assert_eq!(
            request(a, "GET", "/w/a/view/app/bicraft_web_bg.wasm", &rd, b"").status,
            404
        );
        // the HTML page is the viewer
        assert_eq!(request(a, "GET", "/w/a/view/", &rd, b"").status, 200);
        assert_eq!(server.view_page_url("a"), server.view_url("a"));
        return;
    }
    // the app is the viewer: the address leads to it, once the caller is known
    assert_eq!(server.view_page_url("a"), format!("{}app/", server.view_url("a")));
    assert_eq!(request(a, "GET", "/w/a/view/", "", b"").status, 401);
    let to = request(a, "GET", "/w/a/view/", &rd, b"");
    assert_eq!(to.status, 303);
    assert_eq!(to.header("location").as_deref(), Some("/w/a/view/app/"));
    let html = workspace("viewer-html");
    let mut old = config(&t);
    old.viewer_html = true;
    let old = start(&html, old);
    assert_eq!(
        request(old.addr(), "GET", "/w/a/view/", &rd, b"").status,
        200,
        "--ui html"
    );
    drop(old);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(
        r.header("content-security-policy").as_deref(),
        Some(bicraft_view::webui::APP_CONTENT_SECURITY_POLICY)
    );
    assert_eq!(r.header("cache-control").as_deref(), Some("no-store"));
    let html = r.text();
    let p = Page {
        vid: meta(&html, "bicraft-view-id"),
        token: meta(&html, "bicraft-interact-token"),
    };
    assert_eq!((p.vid.len(), p.token.len()), (32, 32));
    // never the open-in-Desktop token on a server
    assert!(html.contains(r#"<meta name="bicraft-open-token" content="">"#));
    // the view works as the HTML page's does (the app sends the same requests)
    assert_eq!(card(a, &rd, &p, &card_name), json!(155));
    let r = interact(a, &rd, &p, &json!({"action": "reset"}));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(request(a, "POST", "/w/a/view/app/", &rd, b"").status, 405);

    // the files: gzip when accepted, revalidated by entity tag, inflated otherwise
    let boot = request(a, "GET", "/w/a/view/app/boot.js", &rd, b"");
    assert_eq!(boot.status, 200);
    assert!(
        boot.header("content-type")
            .unwrap()
            .starts_with("text/javascript")
    );
    let gz = request(
        a,
        "GET",
        "/w/a/view/app/bicraft_web_bg.wasm",
        &format!("{rd}Accept-Encoding: gzip\r\n"),
        b"",
    );
    assert_eq!(gz.status, 200);
    assert_eq!(gz.header("content-type").as_deref(), Some("application/wasm"));
    assert_eq!(gz.header("content-encoding").as_deref(), Some("gzip"));
    assert_eq!(gz.header("cache-control").as_deref(), Some("no-cache"));
    let etag = gz.header("etag").unwrap();
    // smaller for a browser that takes Brotli too, and kept for good at the address the page gives
    let (_, named) = html.split_once("bicraft_web_bg.wasm?h=").unwrap();
    let named = named.split('"').next().unwrap();
    let br = request(
        a,
        "GET",
        &format!("/w/a/view/app/bicraft_web_bg.wasm?h={named}"),
        &format!("{rd}Accept-Encoding: gzip, br\r\n"),
        b"",
    );
    assert_ne!(br.header("content-encoding"), None);
    assert!(br.body.len() <= gz.body.len());
    assert!(br.header("cache-control").unwrap().contains("immutable"));
    let again = request(
        a,
        "GET",
        "/w/a/view/app/bicraft_web_bg.wasm",
        &format!("{rd}Accept-Encoding: gzip\r\nIf-None-Match: {etag}\r\n"),
        b"",
    );
    assert_eq!(again.status, 304);
    let raw = request(a, "GET", "/w/a/view/app/bicraft_web_bg.wasm", &rd, b"");
    assert!(raw.header("content-encoding").is_none());
    assert!(raw.body.starts_with(b"\0asm"));
    let js = request(a, "GET", "/w/a/view/app/bicraft_web.js", &rd, b"");
    assert_eq!(js.status, 200);
    assert_ne!(request(a, "GET", "/w/a/view/app/../mcp", &rd, b"").status, 200);
    assert_eq!(request(a, "GET", "/w/a/view/app/other.js", &rd, b"").status, 404);
}

/// `GET …/api/download/<id>?v=<view>` of an export answer, with the view's token.
fn fetch_export(addr: SocketAddr, auth: &str, p: &Page, url: &str) -> Response {
    let headers = format!(
        "{auth}Sec-Fetch-Site: same-origin\r\nX-Bicraft-Token: {}\r\n",
        p.token
    );
    request(
        addr,
        "GET",
        &format!("/w/a/view/{url}?v={}", p.vid),
        &headers,
        b"",
    )
}

/// The page a reader sees comes without waiting for the others, which the next state brings with the
/// checks, as the page's event stream asks for it.
#[test]
fn the_page_shown_comes_before_the_others() {
    let t = tokens();
    let dir = workspace("viewer-first");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let ed = bearer(&t.editor);
    let (_, card_name) = shop(a, &t.editor);
    run(a, &t.editor, "page.add", json!({"display_name": "Second"}));
    let added = run(
        a,
        &t.editor,
        "visual.add",
        json!({"page": "Second", "visual_type": "card", "x": 10, "y": 10, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "Min(Sales[Amount])"}]}),
    );
    let other = added["visual"].as_str().unwrap().to_string();
    let p = page(a, &ed);
    let turn = |to: &str| {
        let r = interact(a, &ed, &p, &json!({"action": "page", "page": to}));
        assert_eq!(r.status, 200, "{}", r.text());
    };
    turn("Main");
    let first = state(a, &ed, &p);
    assert_eq!(card_value(&first, &card_name), json!(155));
    assert!(card_value(&first, &other).is_null(), "{other} was waited for");
    let next = state(a, &ed, &p);
    assert_eq!(card_value(&next, &card_name), json!(155));
    assert!(!card_value(&next, &other).is_null());
    assert!(
        next["validation"].get("pending").is_none(),
        "{}",
        next["validation"]
    );
    // turned to, that page is the one shown
    turn("Second");
    assert_eq!(card_value(&state(a, &ed, &p), &other), card_value(&next, &other));
}

/// Readers behind one proxy: their pages' event streams, open as long as the pages are, leave its
/// address the connections their requests need.
#[test]
fn open_pages_leave_their_address_its_connections() {
    let t = tokens();
    let dir = workspace("viewer-streams");
    let server = start(
        &dir,
        HttpConfig {
            max_connections_per_ip: Some(3),
            ..config(&t)
        },
    );
    let a = server.addr();
    let rd = bearer(&t.reader);
    let (_, card_name) = shop(a, &t.editor);
    let pages: Vec<Page> = (0..6).map(|_| page(a, &rd)).collect();
    let streams: Vec<TcpStream> = pages
        .iter()
        .map(|p| {
            let mut s = TcpStream::connect(a).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
            let path = format!("/w/a/view/api/events?v={}", p.vid);
            s.write_all(format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\n{rd}\r\n").as_bytes())
                .unwrap();
            let mut head = [0u8; 12];
            s.read_exact(&mut head).unwrap();
            assert_eq!(&head, b"HTTP/1.1 200");
            s
        })
        .collect();
    assert_eq!(card(a, &rd, &pages[0], &card_name), json!(155));
    drop(streams);
}

/// A reader's export stays offered whatever the others export meanwhile.
#[test]
fn an_export_waits_for_its_reader_while_others_export() {
    let t = tokens();
    let dir = workspace("viewer-exports");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (rd, rd2) = (bearer(&t.reader), bearer(&t.reader2));
    let (_, card_name) = shop(a, &t.editor);
    let export = json!({"action": "export_data", "page": "Main", "visual": card_name, "format": "csv"});
    let ask = |auth: &str, p: &Page| {
        let r = interact(a, auth, p, &export);
        assert_eq!(r.status, 200, "{}", r.text());
        r.json()["result"]["download"].as_str().unwrap().to_string()
    };
    let (p, other) = (page(a, &rd), page(a, &rd2));
    let mine = ask(&rd, &p);
    let theirs: Vec<String> = (0..12).map(|_| ask(&rd2, &other)).collect();
    assert_eq!(fetch_export(a, &rd, &p, &mine).status, 200);
    // the other view keeps its last ones
    assert_eq!(fetch_export(a, &rd2, &other, &theirs[11]).status, 200);
    assert_eq!(fetch_export(a, &rd2, &other, &theirs[0]).status, 404);
}

/// The files of workspace `a`, by relative path, with their sizes.
fn files(dir: &TempDir) -> Vec<(String, u64)> {
    fn walk(root: &std::path::Path, at: &std::path::Path, out: &mut Vec<(String, u64)>) {
        for e in std::fs::read_dir(at).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else {
                let rel = p.strip_prefix(root).unwrap().display().to_string();
                out.push((rel, e.metadata().unwrap().len()));
            }
        }
    }
    let mut out = Vec::new();
    let root = dir.path().join("a");
    walk(&root, &root, &mut out);
    out.sort();
    out
}

#[test]
fn readers_export_data_and_pdf_from_their_own_view_within_the_policy() {
    let t = tokens();
    let dir = workspace("viewer-export");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (rd, rd2) = (bearer(&t.reader), bearer(&t.reader2));
    let (_, card_name) = shop(a, &t.editor);
    run(a, &t.editor, "role.add", json!({"name": "Toys"}));
    run(
        a,
        &t.editor,
        "role.set_filter",
        json!({"role": "Toys", "table": "Sales", "filter_expression": "[Category] = \"Toys\""}),
    );
    ok(a, &t.editor, "save", json!({}));
    let before = files(&dir);
    let r1 = page(a, &rd);
    let r2 = page(a, &rd2);
    let export = json!({"action": "export_data", "page": "Main", "visual": card_name, "format": "csv"});

    // a reader exports the visual's data from the page and fetches it from its own view
    let r = interact(a, &rd, &r1, &export);
    assert_eq!(r.status, 200, "{}", r.text());
    let res = r.json()["result"].clone();
    assert_eq!(res["name"], "data.csv");
    assert!(res.get("data").is_none() && res.get("path").is_none(), "{res}");
    let url = res["download"].as_str().unwrap().to_string();
    assert!(url.starts_with("api/download/"), "{url}");
    let f = fetch_export(a, &rd, &r1, &url);
    assert_eq!(f.status, 200, "{}", f.text());
    assert!(f.header("content-disposition").unwrap().starts_with("attachment"));
    assert!(f.text().contains("155"), "{}", f.text());

    // only that view gets it, with its token
    let id = url.trim_start_matches("api/download/");
    assert_eq!(
        fetch_export(a, &rd2, &r2, &url).status,
        404,
        "another reader's view"
    );
    let r = request(a, "GET", &format!("/w/a/view/{url}?v={}", r1.vid), &rd2, b"");
    assert_eq!(r.status, 404, "another identity with the view id");
    let r = request(a, "GET", &format!("/w/a/view/{url}?v={}", r1.vid), &rd, b"");
    assert_eq!(r.status, 403, "no token");
    let bad = format!("api/download/{}", &id[..31]);
    assert_eq!(fetch_export(a, &rd, &r1, &bad).status, 400);
    let r = request(a, "POST", &format!("/w/a/view/{url}?v={}", r1.vid), &rd, b"");
    assert_eq!(r.status, 405);

    // the export follows the view's View as (the role's rows only); the other view is unchanged
    let r = interact(a, &rd, &r1, &json!({"action": "view_as", "roles": ["Toys"]}));
    assert_eq!(r.status, 200, "{}", r.text());
    let r = interact(a, &rd, &r1, &export);
    let url = r.json()["result"]["download"].as_str().unwrap().to_string();
    let csv = fetch_export(a, &rd, &r1, &url).text();
    assert!(csv.contains('5') && !csv.contains("155"), "{csv}");
    let r = interact(a, &rd2, &r2, &export);
    let url2 = r.json()["result"]["download"].as_str().unwrap().to_string();
    assert!(fetch_export(a, &rd2, &r2, &url2).text().contains("155"));

    // the page's Export to PDF
    let r = interact(a, &rd, &r1, &json!({"action": "export_pdf", "page": "Main"}));
    assert_eq!(r.status, 200, "{}", r.text());
    let res = r.json()["result"].clone();
    assert!(res["name"].as_str().unwrap().ends_with(".pdf"), "{res}");
    let f = fetch_export(a, &rd, &r1, res["download"].as_str().unwrap());
    assert_eq!(f.header("content-type").as_deref(), Some("application/pdf"));
    assert!(f.body.starts_with(b"%PDF-"));

    // over MCP a reader exports without `out` (the file in the answer), never into the workspace
    let r = run(a, &t.reader, "visual.export_data", json!({"visual": card_name}));
    assert!(
        r["data"].as_str().unwrap().starts_with("77u/"),
        "a UTF-8 BOM first: {r}"
    );
    let r = call(
        a,
        &t.reader,
        "run_command",
        json!({"command": "report.export_pdf", "params": {"out": "x.pdf"}}),
    );
    assert_eq!(r["isError"], true, "{r}");
    assert!(r.to_string().contains("not available to a reader"), "{r}");
    assert_eq!(files(&dir), before, "no export wrote into the workspace");

    // the report's Export data setting holds on the page for every role
    run(a, &t.editor, "report.settings", json!({"export_data": "None"}));
    ok(a, &t.editor, "save", json!({}));
    let r = interact(a, &rd2, &r2, &export);
    assert_eq!(r.status, 400, "{}", r.text());
    assert!(r.text().contains("does not allow exporting"), "{}", r.text());
    let e1 = page(a, &bearer(&t.editor));
    let r = interact(a, &bearer(&t.editor), &e1, &export);
    assert_eq!(r.status, 400, "{}", r.text());
}

/// G53: the browser app's exports (`…/view/app/`, whose view takes the page's requests) go
/// through the same route with the app's own choices: an XLSX of the visual, a PDF of a range
/// or of pages by name, archival and in high contrast; a reader gets the files, the workspace
/// gets nothing, and a malformed choice is refused with its reason.
#[test]
fn the_browser_apps_exports_reach_readers_as_downloads() {
    let t = tokens();
    let dir = workspace("viewer-app-export");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let rd = bearer(&t.reader);
    let (_, card_name) = shop(a, &t.editor);
    ok(a, &t.editor, "save", json!({}));
    let before = files(&dir);
    let p = page(a, &rd);

    // Export data as the app's dialog sends it: kind and format chosen
    let r = interact(
        a,
        &rd,
        &p,
        &json!({"action": "export_data", "page": "Main", "visual": card_name,
                "kind": "summarized", "format": "xlsx"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    let res = r.json()["result"].clone();
    assert!(res["name"].as_str().unwrap().ends_with(".xlsx"), "{res}");
    let f = fetch_export(a, &rd, &p, res["download"].as_str().unwrap());
    assert_eq!(f.status, 200, "{}", f.text());
    assert!(f.body.starts_with(b"PK"), "an XLSX package");

    // Export to PDF as the app's File › Export sends it: a range, or pages by name, with options
    for pages in [json!("1-2"), json!(["Main"])] {
        let r = interact(
            a,
            &rd,
            &p,
            &json!({"action": "export_pdf", "pages": pages, "hidden": false,
                    "pdf_a": true, "high_contrast": true}),
        );
        assert_eq!(r.status, 200, "{pages}: {}", r.text());
        let res = r.json()["result"].clone();
        assert_eq!(res["conformance"]["pdf_a"], "2b", "{res}");
        let f = fetch_export(a, &rd, &p, res["download"].as_str().unwrap());
        assert!(f.body.starts_with(b"%PDF-"), "{pages}");
    }
    for (bad, why) in [
        (json!({"action": "export_pdf", "pages": 5}), "pages"),
        (json!({"action": "export_pdf", "pages": "x"}), "pages"),
        (json!({"action": "export_pdf", "pdf_a": "yes"}), "pdf_a"),
    ] {
        let r = interact(a, &rd, &p, &bad);
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
        assert!(r.text().contains(why), "{bad}: {}", r.text());
    }
    assert_eq!(files(&dir), before, "no export wrote into the workspace");
}

/// G53: a reader whose grant names model roles exports only the rows those roles keep, from the
/// app or the page alike (the same route).
#[test]
fn a_readers_export_keeps_to_its_model_roles() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-model-roles-export");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    let before = files(&dir);
    let export = json!({"action": "export_data", "page": "Main", "visual": card_name,
                        "kind": "summarized", "format": "csv"});
    for (who, kept, not) in [
        (&t.reader, "150", "162"),
        (&t.reader2, "12", "162"),
        (&t.editor, "162", "150"),
    ] {
        let auth = bearer(who);
        let p = page(a, &auth);
        let r = interact(a, &auth, &p, &export);
        assert_eq!(r.status, 200, "{}", r.text());
        let csv = fetch_export(a, &auth, &p, r.json()["result"]["download"].as_str().unwrap()).text();
        assert!(csv.contains(kept) && !csv.contains(not), "{kept}: {csv}");
    }
    assert_eq!(files(&dir), before, "no export wrote into the workspace");
}

/// G53: the browser app's other File › Export tasks go through the same route: Render to PNG of
/// the page shown, Print (the PDF the browser prints), Document the model as one file and Convert
/// of the saved file (a project as a ZIP of its folder); a reader gets each file, the workspace
/// gets nothing, and a malformed choice is refused with its reason.
#[test]
fn the_browser_apps_other_exports_reach_readers_as_downloads() {
    let t = tokens();
    let dir = workspace("viewer-app-other-exports");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let rd = bearer(&t.reader);
    shop(a, &t.editor);
    let before = files(&dir);
    let p = page(a, &rd);
    let get = |action: Value| -> (Value, Response) {
        let r = interact(a, &rd, &p, &action);
        assert_eq!(r.status, 200, "{action}: {}", r.text());
        let res = r.json()["result"].clone();
        assert!(res.get("data").is_none() && res.get("path").is_none(), "{res}");
        let f = fetch_export(a, &rd, &p, res["download"].as_str().unwrap());
        assert_eq!(f.status, 200, "{action}: {}", f.text());
        assert!(f.header("content-disposition").unwrap().starts_with("attachment"));
        (res, f)
    };

    // Render to PNG: the page as the view shows it
    let (res, f) = get(json!({"action": "export_png", "page": "Main"}));
    assert_eq!(res["name"], "Main.png");
    assert_eq!(f.header("content-type").as_deref(), Some("image/png"));
    assert!(f.body.starts_with(b"\x89PNG"), "a PNG");

    // Print: the PDF of the pages picked, which the browser prints
    let (res, f) = get(json!({"action": "print", "pages": "all", "hidden": false}));
    assert!(res["name"].as_str().unwrap().ends_with(".pdf"), "{res}");
    assert!(f.body.starts_with(b"%PDF-"));

    // Document the model, in each one-file format
    for (format, magic) in [
        ("html", &b"<!DOCTYPE html>"[..]),
        ("markdown", b"#"),
        ("xlsx", b"PK"),
    ] {
        let (res, f) = get(
            json!({"action": "document", "format": format, "include_usage": true,
                                  "include_hidden": true, "m_source": "redact"}),
        );
        assert_eq!(res["counts"]["measures"], 1, "{format}: {res}");
        assert!(f.body.starts_with(magic), "{format}");
        if format == "markdown" {
            assert!(f.text().contains("Total"), "{}", f.text());
        }
    }

    // Convert the saved file; a project comes as a ZIP of its folder
    for (format, ext) in [("pbix", "pbix"), ("pbit", "pbit"), ("pbip-tmdl", "zip")] {
        let (res, f) = get(json!({"action": "convert", "format": format}));
        assert_eq!(res["name"], format!("shop.{ext}"), "{res}");
        assert!(f.body.starts_with(b"PK"), "{format}");
        assert!(
            !res.to_string().contains("bicraft-view-convert"),
            "no temporary path: {res}"
        );
        if ext == "zip" {
            let names = String::from_utf8_lossy(&f.body).to_string();
            assert!(
                names.contains("shop.pbip") && names.contains("shop.SemanticModel/"),
                "{format}"
            );
        }
    }

    for (bad, why) in [
        (json!({"action": "export_png"}), "page"),
        (json!({"action": "export_png", "page": "Nope"}), "Nope"),
        (json!({"action": "document", "format": "pdf"}), "format"),
        (json!({"action": "convert", "format": "bim"}), "format"),
    ] {
        let r = interact(a, &rd, &p, &bad);
        assert_eq!(r.status, 400, "{bad}: {}", r.text());
        assert!(r.text().contains(why), "{bad}: {}", r.text());
    }
    assert_eq!(files(&dir), before, "no export wrote into the workspace");
}

/// The entries of a ZIP download, by name, decompressed.
fn zip_entries(bytes: &[u8]) -> Vec<(String, Vec<u8>)> {
    use std::io::Read as _;
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut data = Vec::new();
            f.read_to_end(&mut data).unwrap();
            (f.name().unwrap().to_string(), data)
        })
        .collect()
}

/// G53: the browser app's Redact a copy is a download too: the server redacts the view's saved
/// file in a session of its own under its temporary folder (a project comes as a ZIP of its
/// folder); a reader without model roles and an editor get it, no secret the redaction removes
/// is left in any entry, the answer names no path, and the workspace is unchanged.
#[test]
fn the_browser_apps_redacted_copy_reaches_readers_as_a_download() {
    let t = tokens();
    let dir = workspace("viewer-app-redact");
    let server = start(&dir, config(&t));
    let a = server.addr();
    shop(a, &t.editor);
    let remote = r#"let S = Sql.Database("param-secret-host.corp", "WarehouseSecretDb"), W = Web.Contents("https://secret-corp.example/sales.csv") in S"#;
    run(
        a,
        &t.editor,
        "expression.add",
        json!({"name": "Remote", "expression": remote}),
    );
    run(a, &t.editor, "file.save", json!({}));
    let secrets = [
        "param-secret-host.corp",
        "WarehouseSecretDb",
        "secret-corp.example",
    ];
    // the saved project holds them: the checks below are not vacuous
    let saved: Vec<u8> = files(&dir)
        .iter()
        .flat_map(|(rel, _)| std::fs::read(dir.path().join("a").join(rel)).unwrap())
        .collect();
    let saved = String::from_utf8_lossy(&saved);
    assert!(
        secrets.iter().all(|s| saved.contains(s)),
        "the saved file holds the secrets"
    );
    let before = files(&dir);
    for who in [&t.reader, &t.editor] {
        let auth = bearer(who);
        let p = page(a, &auth);
        let r = interact(a, &auth, &p, &json!({"action": "redact", "data": true}));
        assert_eq!(r.status, 200, "{}", r.text());
        let res = r.json()["result"].clone();
        assert_eq!(res["name"], "shop-redacted.zip", "{res}");
        assert_eq!(res["verified"], false, "{res}");
        assert!(res["left_out"].to_string().contains("queries"), "{res}");
        assert!(res["check"]["unchecked"].is_array(), "{res}");
        let shown = res.to_string();
        for s in secrets {
            assert!(!shown.contains(s), "{s} in the answer: {shown}");
        }
        assert!(
            res.get("from").is_none()
                && res.get("out").is_none()
                && !shown.contains("bicraft-view-convert")
                && !shown.contains("viewer-app-redact"),
            "no path: {shown}"
        );
        let f = fetch_export(a, &auth, &p, res["download"].as_str().unwrap());
        assert_eq!(f.status, 200, "{}", f.text());
        assert!(f.header("content-disposition").unwrap().starts_with("attachment"));
        let entries = zip_entries(&f.body);
        assert!(
            entries.iter().any(|(n, _)| n == "shop-redacted.pbip")
                && entries
                    .iter()
                    .any(|(n, _)| n.starts_with("shop-redacted.SemanticModel/")),
            "{:?}",
            entries.iter().map(|e| &e.0).collect::<Vec<_>>()
        );
        for (name, data) in &entries {
            let text = String::from_utf8_lossy(data);
            for s in secrets {
                assert!(!text.contains(s), "{s} in {name}");
            }
        }
    }
    let bad = interact(
        a,
        &bearer(&t.reader),
        &page(a, &bearer(&t.reader)),
        &json!({"action": "redact", "data": "yes"}),
    );
    assert_eq!(bad.status, 400, "{}", bad.text());
    assert!(bad.text().contains("`data`"), "{}", bad.text());
    assert_eq!(
        files(&dir),
        before,
        "the redacted copy was not written into the workspace"
    );
}

/// Everything a PDF says, as text: its raw bytes, and what our reader decodes from it (the
/// content streams inflated, each page's text mapped through its fonts' `ToUnicode` tables, the
/// title, the outline, the structure tree's titles, alternate texts and text, the XMP metadata),
/// so a name drawn in a compressed stream as glyph codes is found too.
fn pdf_text(bytes: &[u8]) -> String {
    let info = bicraft_render::pdf_read::inspect(bytes).unwrap();
    let mut out = vec![String::from_utf8_lossy(bytes).into_owned()];
    for p in &info.pages {
        out.push(p.text.clone());
        out.push(p.untagged_text.clone());
    }
    out.extend(info.title.clone());
    out.extend(info.conformance.xmp.clone());
    out.extend(info.outline.iter().map(|o| o.title.clone()));
    for n in &info.structure {
        out.extend(n.title.clone());
        out.extend(n.alt.clone());
        out.push(n.text.clone());
    }
    out.join("\n")
}

/// G53: a reader whose grant names model roles gets no model documentation, no converted file and
/// no redacted copy (each holds the objects and rows its roles hide), with the reason; its PNG and
/// Print PDF are drawn through its roles and name none of the objects their object security
/// hides, the PDF read as text through our reader ([`pdf_text`]), not only as raw bytes. The
/// editor gets the documentation, which names them.
#[test]
fn a_reader_under_model_roles_gets_no_export_holding_what_its_roles_hide() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-model-roles-other-exports");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    ols_shop(a, &t.editor);
    let before = files(&dir);
    let ols = "X-Forwarded-User: olga\r\nX-Forwarded-Groups: ols\r\n";
    let leaks = ["Secret", "Emails Twice", "USERPRINCIPALNAME", "ana@example.com"];
    let p = page(a, ols);
    for refused in [
        json!({"action": "document", "format": "html"}),
        json!({"action": "document", "format": "markdown"}),
        json!({"action": "convert", "format": "pbix"}),
        json!({"action": "convert", "format": "pbip-tmdl"}),
        json!({"action": "redact"}),
        json!({"action": "redact", "data": true}),
    ] {
        let r = interact(a, ols, &p, &refused);
        assert_eq!(r.status, 400, "{refused}: {}", r.text());
        assert!(
            r.text().contains("model roles apply to you"),
            "{refused}: {}",
            r.text()
        );
        assert!(r.json()["result"].is_null(), "no file offered: {}", r.text());
    }
    for allowed in [
        json!({"action": "export_png", "page": "Main"}),
        json!({"action": "print", "pages": "all"}),
    ] {
        let r = interact(a, ols, &p, &allowed);
        assert_eq!(r.status, 200, "{allowed}: {}", r.text());
        let f = fetch_export(a, ols, &p, r.json()["result"]["download"].as_str().unwrap());
        assert_eq!(f.status, 200, "{allowed}: {}", f.text());
        let body = if f.body.starts_with(b"%PDF-") {
            let text = pdf_text(&f.body);
            // the decoded text holds what the page shows: the check below reads the drawn text
            assert!(text.contains("Main") && text.contains("162"), "{text}");
            text
        } else {
            String::from_utf8_lossy(&f.body).into_owned()
        };
        let text = format!("{}{body}", r.text());
        for leak in leaks {
            assert!(!text.contains(leak), "{leak} in {allowed}");
        }
    }

    // the editor's documentation names them: the checks above are not vacuous
    let ed = bearer(&t.editor);
    let pe = page(a, &ed);
    let r = interact(a, &ed, &pe, &json!({"action": "document", "format": "markdown"}));
    assert_eq!(r.status, 200, "{}", r.text());
    let doc = fetch_export(a, &ed, &pe, r.json()["result"]["download"].as_str().unwrap()).text();
    assert!(doc.contains("Secret") && doc.contains("Emails Twice"), "{doc}");
    assert_eq!(files(&dir), before, "no export wrote into the workspace");
}

/// A browser login of `who` (a bearer header) on workspace `a`: the `Cookie:` header line.
fn login_cookie(a: SocketAddr, who: &str) -> String {
    let r = request(a, "POST", "/w/a/view/login", who, b"");
    assert_eq!(r.status, 200, "{}", r.text());
    let url = r.json()["url"].as_str().unwrap().to_string();
    let path = url.split_once("127.0.0.1").unwrap().1;
    let path = &path[path.find('/').unwrap()..];
    let r = request(a, "GET", path, "", b"");
    assert_eq!(r.status, 303, "{}", r.text());
    let set = r.header("set-cookie").unwrap();
    format!("Cookie: {}\r\n", set.split(';').next().unwrap())
}

/// `POST …/api/logout` from page `p` with the page's token and same-origin headers.
fn logout(a: SocketAddr, auth: &str, p: &Page, body: &[u8]) -> Response {
    let headers = format!(
        "{auth}Origin: http://127.0.0.1\r\nSec-Fetch-Site: same-origin\r\nX-Bicraft-Token: {}\r\n\
         Content-Type: application/json\r\n",
        p.token
    );
    request(
        a,
        "POST",
        &format!("/w/a/view/api/logout?v={}", p.vid),
        &headers,
        body,
    )
}

#[test]
fn logout_ends_the_browser_login() {
    let t = tokens();
    let dir = workspace("viewer-logout");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let cookie = login_cookie(a, &bearer(&t.reader));
    let other = login_cookie(a, &bearer(&t.reader));
    let p = page(a, &cookie);
    // CSRF: the page's token is required, like every POST route
    let no_token = format!("{cookie}Origin: http://127.0.0.1\r\nContent-Type: application/json\r\n");
    let r = request(
        a,
        "POST",
        &format!("/w/a/view/api/logout?v={}", p.vid),
        &no_token,
        b"",
    );
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(
        request(a, "GET", "/w/a/view/api/logout", &cookie, b"").status,
        405
    );
    let r = logout(a, &cookie, &p, b"");
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json(), json!({"ok": true, "ended": 1}));
    let clear = r.header("set-cookie").unwrap();
    assert!(
        clear.starts_with("bicraft_view=;") && clear.contains("Max-Age=0") && clear.contains("Path=/w/a/"),
        "{clear}"
    );
    // the login is over on the server too: the old cookie no longer opens anything
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", &cookie, b"").status, 401);
    assert_eq!(
        request(a, "GET", "/w/a/files/model.bim", &cookie, b"").status,
        401
    );
    // another browser's login stays
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", &other, b"").status, 200);
    // signed in another way (a bearer token): nothing of the server's to end
    let rd = bearer(&t.reader);
    let p = page(a, &rd);
    assert_eq!(logout(a, &rd, &p, b"").json()["ended"], 0);
    // only an owner ends everybody's logins
    let p = page(a, &other);
    let r = logout(a, &other, &p, br#"{"all": true}"#);
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", &other, b"").status, 200);
}

#[test]
fn an_owner_ends_every_login_of_the_workspace() {
    let t = tokens();
    let dir = workspace("viewer-owner");
    let mut c = auth(&t, false);
    c.acl
        .grants
        .push(Grant::parse_text_as("token:ed=a", Access::Owner).unwrap());
    let config = HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        ..HttpConfig::default()
    };
    let server = start(&dir, config);
    let a = server.addr();
    let (ed, rd) = (bearer(&t.editor), bearer(&t.reader));
    let (one, two) = (login_cookie(a, &rd), login_cookie(a, &rd));
    // an owner works as an editor everywhere
    assert_eq!(session(a, &ed).json()["access"], "owner");
    run(a, &t.editor, "file.open", json!({"path": "model.bim"}));
    let p = page(a, &ed);
    let r = logout(a, &ed, &p, br#"{"all": true}"#);
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(r.json()["ended"], 2);
    for cookie in [&one, &two] {
        assert_eq!(request(a, "GET", "/w/a/view/?ui=html", cookie, b"").status, 401);
    }
    assert_eq!(
        request(a, "POST", "/w/a/view/login", &rd, b"").status,
        200,
        "a new login works"
    );
}

#[test]
fn logins_are_kept_across_a_restart_only_when_asked() {
    let t = tokens();
    let dir = workspace("viewer-keep");
    let keep = TempDir::new("viewer-keep-logins");
    let kept = || HttpConfig {
        logins_dir: Some(keep.path().to_path_buf()),
        ..config(&t)
    };
    let server = start(&dir, kept());
    let cookie = login_cookie(server.addr(), &bearer(&t.reader));
    let ended = login_cookie(server.addr(), &bearer(&t.reader));
    let p = page(server.addr(), &ended);
    assert_eq!(logout(server.addr(), &ended, &p, b"").status, 200);
    drop(server);
    // hashed, never the cookie value; readable by the owner only
    let file = keep.path().join("viewer-logins.json");
    let text = std::fs::read_to_string(&file).unwrap();
    let value = cookie.trim().trim_start_matches("Cookie: bicraft_view=");
    assert_eq!(value.len(), 64);
    assert!(!text.contains(value), "{text}");
    assert_eq!(text.matches("\"sha256\"").count(), 1, "the ended login is gone");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // the next run takes the login back; the ended one stays ended
    let server = start(&dir, kept());
    assert_eq!(
        request(server.addr(), "GET", "/w/a/view/?ui=html", &cookie, b"").status,
        200
    );
    assert_eq!(
        request(server.addr(), "GET", "/w/a/view/?ui=html", &ended, b"").status,
        401
    );
    drop(server);
    // a login kept from a token whose secret changed meanwhile is over
    let rotated = tokens();
    let server = start(
        &dir,
        HttpConfig {
            logins_dir: Some(keep.path().to_path_buf()),
            ..config(&rotated)
        },
    );
    assert_eq!(
        request(server.addr(), "GET", "/w/a/view/?ui=html", &cookie, b"").status,
        401
    );
    drop(server);
    // without the setting, a restart logs everyone out (the default)
    let server = start(&dir, config(&t));
    assert_eq!(
        request(server.addr(), "GET", "/w/a/view/?ui=html", &cookie, b"").status,
        401
    );
    drop(server);
    // a damaged file starts with no login rather than failing
    std::fs::write(&file, "not json").unwrap();
    let server = start(&dir, kept());
    assert_eq!(
        request(server.addr(), "GET", "/w/a/view/?ui=html", &cookie, b"").status,
        401
    );
}

#[test]
fn server_caps_on_dax_timeouts_and_batches() {
    let t = tokens();
    let dir = workspace("viewer-caps");
    let caps = HttpConfig {
        max_dax_timeout_ms: 5_000,
        max_batch_steps: 2,
        ..config(&t)
    };
    let server = start(&dir, caps);
    let a = server.addr();
    run(a, &t.editor, "file.open", json!({"path": "model.bim"}));
    let query = |timeout: u64| {
        call(
            a,
            &t.editor,
            "run_command",
            json!({"command": "dax.evaluate", "params": {"query": "EVALUATE ROW(\"v\", 1)", "timeout_ms": timeout}}),
        )
    };
    assert_eq!(query(5_000)["isError"], false, "at the cap");
    let r = query(5_001);
    assert_eq!(r["isError"], true);
    assert!(r.to_string().contains("cap of 5000 ms"), "{r}");
    // the convenience tool goes through the same check
    let r = call(
        a,
        &t.editor,
        "evaluate_dax_query",
        json!({"query": "EVALUATE ROW(\"v\", 1)", "timeout_ms": 600_000}),
    );
    assert_eq!(r["isError"], true, "{r}");
    let step = json!({"command": "model.summary"});
    let r = call(a, &t.editor, "batch", json!({"commands": [step, step, step]}));
    assert_eq!(r["isError"], true);
    assert!(r.to_string().contains("cap of 2"), "{r}");
    assert_eq!(
        call(a, &t.editor, "batch", json!({"commands": [step, step]}))["isError"],
        false
    );
}

#[test]
fn a_login_ends_with_the_api_token_it_came_from() {
    let t = tokens();
    let dir = workspace("viewer-revoked");
    let files = TempDir::new("viewer-revoked-tokens");
    let file = files.path().join("tokens.json");
    let write = |list: &[(&str, &str)]| {
        let entries: Vec<Value> = list
            .iter()
            .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
            .collect();
        std::fs::write(&file, json!({ "tokens": entries }).to_string()).unwrap();
    };
    write(&[("rd", &t.reader), ("rd2", &t.reader2)]);
    let mut c = AuthConfig::default();
    c.add_tokens_file(&file).unwrap();
    for g in ["token:rd=a", "token:rd2=a"] {
        c.acl
            .grants
            .push(Grant::parse_text_as(g, Access::Reader).unwrap());
    }
    let auth = Arc::new(Authenticator::new(c).unwrap());
    let server = start(
        &dir,
        HttpConfig {
            auth: Some(Arc::clone(&auth)),
            ..HttpConfig::default()
        },
    );
    let a = server.addr();
    let rd = login_cookie(a, &bearer(&t.reader));
    let rd2 = login_cookie(a, &bearer(&t.reader2));
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", &rd, b"").status, 200);
    // `rd` leaked: it is rotated (same name, a new secret), and `rd2` is removed
    let fresh = tokens::generate().unwrap();
    write(&[("rd", &fresh)]);
    assert_eq!(auth.reload_tokens().unwrap(), Some(1));
    assert_eq!(
        request(a, "GET", "/w/a/view/?ui=html", &rd, b"").status,
        401,
        "rotated"
    );
    assert_eq!(request(a, "GET", "/w/a/files/model.bim", &rd, b"").status, 401);
    assert_eq!(
        request(a, "GET", "/w/a/view/?ui=html", &rd2, b"").status,
        401,
        "removed"
    );
    // the new secret logs in again
    let again = login_cookie(a, &bearer(&fresh));
    assert_eq!(request(a, "GET", "/w/a/view/?ui=html", &again, b"").status, 200);
}

/// Viewer reads waiting for the workspace's session are not tool calls: they must not take the
/// tool-call queue's places (`--queue`), or a few busy viewers lock agents out with 503 while no
/// tool call runs (docs/dev/web-deployment.md "The line at the session").
#[test]
fn waiting_viewer_reads_leave_the_tool_call_queue_to_tool_calls() {
    // minutes of evaluation without a budget: its timeout ends it
    const LONG: &str = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 100000), \
                        SUMX(GENERATESERIES(1, 100000), [Value] * RAND())))";
    let dir = workspace("viewer-queue");
    let server = start(
        &dir,
        HttpConfig {
            queue_per_workspace: 2,
            max_concurrent_reads: 1,
            ..HttpConfig::default()
        },
    );
    let a = server.addr();
    ok(a, "", "open_file", json!({"path": "model.bim"}));
    let pages: Vec<Page> = (0..3).map(|_| page(a, "")).collect();
    std::thread::scope(|s| {
        // a long query holds the only read place: one tool call in the queue
        let long = s.spawn(|| {
            call(
                a,
                "",
                "evaluate_dax_query",
                json!({"query": LONG, "timeout_ms": 4000}),
            )
        });
        let started = std::time::Instant::now();
        while !server.metrics_text().contains("\nbicraft_concurrent_reads 1") {
            assert!(
                started.elapsed() < Duration::from_secs(30),
                "the long query never ran"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        // three viewers wait behind it
        let viewers: Vec<_> = pages.iter().map(|p| s.spawn(move || state(a, "", p))).collect();
        std::thread::sleep(Duration::from_millis(500));
        // the second tool call has a place: it waits and runs (`call` asserts 200, not 503)
        let r = call(a, "", "list_commands", json!({}));
        assert_eq!(r["isError"], false, "{r}");
        assert_eq!(
            long.join().unwrap()["isError"],
            true,
            "the long query ends on its budget"
        );
        // and the viewers get their snapshots (`state` asserts 200)
        for v in viewers {
            v.join().unwrap();
        }
    });
}

/// Readers behind a query that holds the only place: one waits, the next is refused at once and told to
/// come back, and one who leaves gives its place in line up; nothing is evaluated for it.
#[test]
fn a_full_line_refuses_and_a_reader_who_leaves_makes_room() {
    // minutes of evaluation: it ends when its client leaves
    const LONG: &str = "EVALUATE ROW(\"x\", SUMX(GENERATESERIES(1, 100000), \
                        SUMX(GENERATESERIES(1, 100000), [Value] * RAND())))";
    let dir = workspace("viewer-line");
    let logged: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&logged);
    let server = start(
        &dir,
        HttpConfig {
            max_concurrent_reads: 1,
            max_waiting_reads: 1,
            log_format: LogFormat::Json,
            log_sink: Some(LogSink(Arc::new(move |l: &str| {
                sink.lock().unwrap().push(l.to_string());
            }))),
            ..HttpConfig::default()
        },
    );
    let a = server.addr();
    ok(a, "", "open_file", json!({"path": "model.bim"}));
    let (p, q) = (page(a, ""), page(a, ""));
    let until = |what: &str, done: &dyn Fn() -> bool| {
        let started = std::time::Instant::now();
        while !done() {
            assert!(started.elapsed() < Duration::from_secs(60), "{what}");
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // sends a request and leaves its connection open
    let ask = |head: String| {
        let mut s = TcpStream::connect(a).unwrap();
        s.write_all(head.as_bytes()).unwrap();
        s
    };
    let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "evaluate_dax_query", "arguments": {"query": LONG, "timeout_ms": 600_000},
        "_meta": {"io.modelcontextprotocol/protocolVersion": HTTP_PROTOCOL_VERSION,
                  "io.modelcontextprotocol/clientCapabilities": {}}}})
    .to_string();
    let long = ask(format!(
        "POST /w/a/mcp HTTP/1.1\r\nHost: {a}\r\nContent-Type: application/json\r\n\
         Accept: application/json, text/event-stream\r\nMCP-Protocol-Version: {HTTP_PROTOCOL_VERSION}\r\n\
         Mcp-Method: tools/call\r\nMcp-Name: evaluate_dax_query\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    ));
    let shows = |what: &str| server.metrics_text().contains(&format!("\n{what}"));
    until("the long query never ran", &|| {
        shows("bicraft_concurrent_reads 1")
    });
    let get = |p: &Page| {
        format!(
            "GET /w/a/view/api/state?v={} HTTP/1.1\r\nHost: {a}\r\n\r\n",
            p.vid
        )
    };
    let state_of = |p: &Page| request(a, "GET", &format!("/w/a/view/api/state?v={}", p.vid), "", b"");
    let first = ask(get(&p));
    until("the first never waited", &|| {
        shows("bicraft_viewer_reads_waiting 1")
    });
    // the line holds one: whoever comes next is refused
    let r = state_of(&q);
    assert_eq!(r.status, 503);
    assert!(r.header("retry-after").is_some());
    assert!(r.text().contains("too many readers"), "{}", r.text());
    // the first leaves: its place is free, nothing was evaluated for it, and the next one waits
    drop(first);
    until("the reader who left kept its place", &|| {
        shows("bicraft_viewer_reads_waiting 0")
    });
    until("its request ended otherwise", &|| {
        let log = logged.lock().unwrap();
        log.iter()
            .any(|l| l.contains("cancelled") && l.contains("\"state\""))
    });
    std::thread::scope(|sc| {
        let next = sc.spawn(|| state_of(&q));
        until("the next never waited", &|| {
            shows("bicraft_viewer_reads_waiting 1")
        });
        // the long query ends when its client leaves
        drop(long);
        assert_eq!(next.join().unwrap().status, 200);
    });
}

/// `bicraft_viewer_snapshots_total`: (built, kept).
fn snapshots(server: &HttpServer) -> (u64, u64) {
    let text = server.metrics_text();
    let count = |source: &str| -> u64 {
        let line = format!("bicraft_viewer_snapshots_total{{source=\"{source}\"}} ");
        text.lines()
            .find_map(|l| l.strip_prefix(line.as_str()))
            .unwrap_or_else(|| panic!("no {line} in {text}"))
            .parse()
            .unwrap()
    };
    (count("built"), count("kept"))
}

/// The first value of visual `name` in a snapshot, or null while it waits for its data.
fn card_value(snap: &Value, name: &str) -> Value {
    let pages = snap["report"]["pages"].as_array().cloned().unwrap_or_default();
    pages
        .iter()
        .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
        .find(|v| v["name"] == name)
        .map_or(Value::Null, |v| v["data"]["rows"][0][0].clone())
}

#[test]
fn an_unchanged_view_is_answered_from_its_kept_snapshot() {
    let t = tokens();
    let dir = workspace("viewer-kept");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let ed = bearer(&t.editor);
    let (slicer, card_name) = shop(a, &t.editor);
    let p = page(a, &ed);
    // built until the visuals have their data
    let mut built = Value::Null;
    for _ in 0..100 {
        built = state(a, &ed, &p);
        if !card_value(&built, &card_name).is_null() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(card_value(&built, &card_name), json!(155));
    let (b0, k0) = snapshots(&server);
    // nothing changed: the same bytes, not built again
    assert_eq!(state(a, &ed, &p), built);
    assert_eq!(snapshots(&server), (b0, k0 + 1));
    // a read-only call changes the last command only
    measure(a, &t.editor, "Total");
    let mut after = state(a, &ed, &p);
    assert_eq!(snapshots(&server), (b0, k0 + 2));
    assert_ne!(after["last_command"], built["last_command"]);
    assert_eq!(after["last_command"]["id"], "dax.evaluate", "{after}");
    after["last_command"] = built["last_command"].clone();
    assert_eq!(after, built);
    // the view's own interaction, then an edit: built again, with what changed
    let r = interact(
        a,
        &ed,
        &p,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200);
    assert_eq!(card(a, &ed, &p, &card_name), json!(5));
    let (b1, _) = snapshots(&server);
    assert!(b1 > b0);
    run(
        a,
        &t.editor,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount]) * 2"}),
    );
    assert_eq!(card(a, &ed, &p, &card_name), json!(10));
    assert!(snapshots(&server).0 > b1);
}

/// The data of visual `name` in a view's snapshot, waiting out visuals left without data.
fn visual_data(addr: SocketAddr, auth: &str, p: &Page, name: &str) -> Value {
    for _ in 0..100 {
        let snap = state(addr, auth, p);
        let data = snap["report"]["pages"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .flat_map(|p| p["visuals"].as_array().cloned().unwrap_or_default())
            .find(|v| v["name"] == name)
            .map_or(Value::Null, |v| v["data"].clone());
        if !data.is_null() && data["pending"] != true {
            return data;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("visual {name} never got its data")
}

/// Readers by API token (`re`: East, `rw`: West, `rme`: Mine, `rg`: a role the model lacks), an
/// editor, and proxy identities whose groups give them roles (docs/dev/auth.md, "Model roles").
fn roles_config(t: &Tokens, rme: &str, rg: &str) -> HttpConfig {
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [
        ("ed", &t.editor),
        ("re", &t.reader),
        ("rw", &t.reader2),
        ("rme", &rme.to_string()),
        ("rg", &rg.to_string()),
    ]
    .iter()
    .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
    .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    let reader = |subject: &str, roles: &[&str]| json!({"subject": subject, "workspaces": ["a"], "access": "reader", "model_roles": roles});
    c.merge_json(
        &json!({
            "proxy": {"trusted": ["127.0.0.1/32", "::1/128"]},
            "acl": [
                {"subject": "token:ed", "workspaces": ["a"], "access": "editor"},
                reader("token:re", &["East"]),
                reader("token:rw", &["West"]),
                reader("token:rme", &["Mine"]),
                reader("token:rg", &["Ghost"]),
                reader("group:east", &["East"]),
                reader("group:west", &["West"]),
                reader("group:both", &["east", "West"]),
                reader("group:ols", &["Ols"]),
            ],
        }),
        std::path::Path::new("."),
    )
    .unwrap();
    HttpConfig {
        auth: Some(Arc::new(Authenticator::new(c).unwrap())),
        ..HttpConfig::default()
    }
}

/// Builds and saves `roles.pbip` as the editor: Sales by region with a card of [Total] (162 in
/// all: East 150, West 12) and roles East, West and Mine (`[Email] = USERPRINCIPALNAME()`).
fn roles_shop(addr: SocketAddr, ed: &str) -> String {
    let sales = r#"#table({"Region", "Amount", "Email"}, {{"East", 100, "rme"}, {"East", 50, "ana@example.com"}, {"West", 5, "x"}, {"West", 7, "rme"}})"#;
    let mut steps = vec![
        ("model.new", json!({"name": "Roles"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
    ];
    for (name, ty) in [("Region", "string"), ("Amount", "double"), ("Email", "string")] {
        steps.push((
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        ));
    }
    steps.push((
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    ));
    for (role, filter) in [
        ("East", r#"[Region] = "East""#),
        ("West", r#"[Region] = "West""#),
        ("Mine", "[Email] = USERPRINCIPALNAME()"),
    ] {
        steps.push(("role.add", json!({"name": role})));
        steps.push((
            "role.set_filter",
            json!({"role": role, "table": "Sales", "filter_expression": filter}),
        ));
    }
    steps.push(("report.new", json!({})));
    steps.push(("page.add", json!({"display_name": "Main"})));
    for (id, p) in steps {
        run(addr, ed, id, p);
    }
    let card = run(
        addr,
        ed,
        "visual.add",
        json!({"page": "Main", "visual_type": "card", "x": 0, "y": 0, "width": 100, "height": 100,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    run(addr, ed, "file.save_as", json!({"path": "roles.pbip"}));
    card
}

/// [`roles_shop`] with a role `Tenant` that keeps the region `CUSTOMDATA()` names.
fn tenant_shop(addr: SocketAddr, ed: &str) -> String {
    let card = roles_shop(addr, ed);
    run(addr, ed, "role.add", json!({"name": "Tenant"}));
    run(
        addr,
        ed,
        "role.set_filter",
        json!({"role": "Tenant", "table": "Sales", "filter_expression": "[Region] = CUSTOMDATA()"}),
    );
    run(addr, ed, "file.save", json!({}));
    card
}

#[test]
fn model_roles_hold_for_readers_and_view_as_only_narrows() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-model-roles");
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let sink = Arc::clone(&lines);
    let server = start(
        &dir,
        HttpConfig {
            log_sink: Some(bicraft_mcp::LogSink(Arc::new(move |l: &str| {
                sink.lock().unwrap().push(l.to_string())
            }))),
            ..roles_config(&t, &rme, &rg)
        },
    );
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    let (ed, re, rw) = (bearer(&t.editor), bearer(&t.reader), bearer(&t.reader2));

    // two readers with different roles see different values, the editor everything
    let (pe, pw, ped) = (page(a, &re), page(a, &rw), page(a, &ed));
    assert_eq!(card(a, &re, &pe, &card_name), json!(150));
    assert_eq!(card(a, &rw, &pw, &card_name), json!(12));
    assert_eq!(card(a, &ed, &ped, &card_name), json!(162));
    assert_eq!(card(a, &re, &pe, &card_name), json!(150), "again, after West");
    let snap = state(a, &re, &pe);
    assert_eq!(snap["view"]["model_roles"], json!(["East"]));
    assert!(snap["source"]["download"]["path"].is_null());
    assert!(state(a, &ed, &ped)["view"].get("model_roles").is_none());
    // over MCP too: dax.evaluate and table.rows read through the roles
    assert_eq!(measure(a, &t.reader, "Total"), 150.0);
    assert_eq!(measure(a, &t.reader2, "Total"), 12.0);
    assert_eq!(measure(a, &t.editor, "Total"), 162.0);
    let rows = run(a, &t.reader2, "table.rows", json!({"table": "Sales"}));
    assert!(!rows.to_string().contains("East"), "{rows}");
    // what could read data or metadata outside the roles is refused, the files too
    let r = call(a, &t.reader, "model_summary", json!({}));
    assert_eq!(r["isError"], true, "{r}");
    assert!(r.to_string().contains("model roles"), "{r}");
    for path in ["/w/a/files/", "/w/a/files/roles.pbip/"] {
        let r = request(a, "GET", path, &re, b"");
        assert_eq!(r.status, 403, "{path}: {}", r.text());
    }

    // View as cannot lift the roles: stopping it keeps them, another role or user is refused
    let r = interact(a, &re, &pe, &json!({"action": "view_as", "roles": null}));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(card(a, &re, &pe, &card_name), json!(150));
    for action in [
        json!({"action": "view_as", "roles": ["West"]}),
        json!({"action": "view_as", "roles": ["East"], "user": "rme"}),
    ] {
        let r = interact(a, &re, &pe, &action);
        assert_ne!(r.status, 200, "{action}");
        assert!(r.text().contains("View as"), "{action}: {}", r.text());
    }
    assert_eq!(card(a, &re, &pe, &card_name), json!(150));
    // a reader in two roles sees both, and View as narrows to one of them
    let both = "X-Forwarded-User: ana\r\nX-Forwarded-Email: ana@example.com\r\nX-Forwarded-Groups: both\r\n";
    let pb = page(a, both);
    assert_eq!(card(a, both, &pb, &card_name), json!(162));
    let r = interact(a, both, &pb, &json!({"action": "view_as", "roles": ["East"]}));
    assert_eq!(r.status, 200, "{}", r.text());
    assert_eq!(card(a, both, &pb, &card_name), json!(150));

    // USERPRINCIPALNAME() is the signed-in identity: a token's name, else an email
    let pm = page(a, &bearer(&rme));
    assert_eq!(card(a, &bearer(&rme), &pm, &card_name), json!(107));
    assert_eq!(measure(a, &rme, "Total"), 107.0);

    // a role the model does not have: nothing shown, with the reason
    let pg = page(a, &bearer(&rg));
    let snap = state(a, &bearer(&rg), &pg);
    let why = &snap["view"]["roles_refused"];
    assert!(why.as_str().is_some_and(|w| w.contains("Ghost")), "{why}");
    // said once, over a report without its pages: no visual, so none says it
    assert_eq!(snap["report"]["pages"], json!([]), "{snap}");
    assert_eq!(
        snap.to_string().matches("Ghost").count(),
        2,
        "the roles and why: {snap}"
    );
    assert!(state(a, &re, &pe)["view"].get("roles_refused").is_none());
    let told = |role: &str| {
        let lines = lines.lock().unwrap();
        let held = format!("held to model role `{role}` are shown nothing");
        lines.iter().any(|l| l.contains(&held))
    };
    assert!(told("Ghost") && !told("East"), "{:?}", lines.lock().unwrap());
    // and as soon as the file is opened, before any reader comes
    lines.lock().unwrap().clear();
    run(a, &t.editor, "file.open", json!({"path": "roles.pbip"}));
    assert!(told("Ghost") && !told("East"), "{:?}", lines.lock().unwrap());
    let r = call(
        a,
        &rg,
        "evaluate_dax_query",
        json!({"query": "EVALUATE ROW(\"v\", [Total])"}),
    );
    assert_eq!(r["isError"], true, "{r}");
    assert!(r.to_string().contains("Ghost"), "{r}");
}

/// Model roles named in a reader grant's text (`--reader-grant`, `BICRAFT_AUTH_READER_GRANTS`)
/// hold as the configuration file's: over the viewer and MCP, whatever other grant matches the
/// reader, and a role the model lacks shows nothing.
#[test]
fn model_roles_named_on_the_command_line_hold_for_their_readers() {
    use bicraft_auth::acl::{Access, Grant};
    let t = tokens();
    let ghost = tokens::generate().unwrap();
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [
        ("ed", &t.editor),
        ("re", &t.reader),
        ("rw", &t.reader2),
        ("rg", &ghost),
    ]
    .iter()
    .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
    .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    c.acl.grants.push(Grant::parse_text("token:ed=a").unwrap());
    for g in [
        "*=a",
        "token:re=a:east",
        "token:rw=a:East,West",
        "token:rg=a:East,Ghost",
    ] {
        c.acl
            .grants
            .push(Grant::parse_text_as(g, Access::Reader).unwrap());
    }
    let dir = workspace("viewer-text-roles");
    let server = start(
        &dir,
        HttpConfig {
            auth: Some(Arc::new(Authenticator::new(c).unwrap())),
            ..HttpConfig::default()
        },
    );
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    for (token, total) in [(&t.reader, 150.0), (&t.reader2, 162.0)] {
        let auth = bearer(token);
        assert_eq!(card(a, &auth, &page(a, &auth), &card_name).as_f64(), Some(total));
        assert_eq!(measure(a, token, "Total"), total);
        // what holds every row is refused
        assert_eq!(request(a, "GET", "/w/a/files/", &auth, b"").status, 403);
    }
    let auth = bearer(&ghost);
    let snap = state(a, &auth, &page(a, &auth));
    assert!(snap["view"]["roles_refused"].is_string(), "{snap}");
    assert_eq!(snap["report"]["pages"], json!([]), "{snap}");
    let r = call(
        a,
        &ghost,
        "evaluate_dax_query",
        json!({"query": "EVALUATE ROW(\"v\", [Total])"}),
    );
    assert_eq!(r["isError"], true, "{r}");
}

/// `CUSTOMDATA()` from the configuration file's grants: two readers that differ by it alone see
/// their own rows, one without any sees none, and a reader two grants give different texts to is
/// refused, over the viewer and MCP, without either text in the answer.
#[test]
fn custom_data_of_a_grant_filters_its_readers() {
    let t = tokens();
    let both = tokens::generate().unwrap();
    let mut c = AuthConfig::default();
    let entries: Vec<Value> = [
        ("ed", &t.editor),
        ("re", &t.reader),
        ("rw", &t.reader2),
        ("rb", &both),
    ]
    .iter()
    .map(|(name, token)| entry_json(name, &tokens::hash_token(token).unwrap(), &[], &[]))
    .collect();
    c.add_tokens(tokens::parse(&Value::Array(entries)).unwrap())
        .unwrap();
    for g in [
        json!({"subject": "token:ed", "workspaces": "*", "access": "editor"}),
        json!({"subject": "token:re", "workspaces": "*", "access": "reader", "model_roles": ["Tenant"], "custom_data": "East"}),
        json!({"subject": "token:rw", "workspaces": "*", "access": "reader", "model_roles": ["Tenant"], "custom_data": "West"}),
        json!({"subject": "token:rb", "workspaces": "*", "access": "reader", "model_roles": ["Tenant"], "custom_data": "East"}),
        json!({"subject": "token:rb", "workspaces": ["a"], "access": "reader", "model_roles": ["Tenant"], "custom_data": "West"}),
    ] {
        c.acl
            .grants
            .push(bicraft_auth::acl::Grant::parse_json(&g).unwrap());
    }
    let dir = workspace("viewer-custom-data");
    let server = start(
        &dir,
        HttpConfig {
            auth: Some(Arc::new(Authenticator::new(c).unwrap())),
            ..HttpConfig::default()
        },
    );
    let a = server.addr();
    let card_name = tenant_shop(a, &t.editor);
    let (re, rw) = (bearer(&t.reader), bearer(&t.reader2));
    let (pe, pw) = (page(a, &re), page(a, &rw));
    for _ in 0..2 {
        assert_eq!(card(a, &re, &pe, &card_name).as_f64(), Some(150.0));
        assert_eq!(card(a, &rw, &pw, &card_name).as_f64(), Some(12.0));
        assert_eq!(measure(a, &t.reader, "Total"), 150.0);
        assert_eq!(measure(a, &t.reader2, "Total"), 12.0);
    }
    let rb = bearer(&both);
    let init = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}).to_string();
    let json_type = format!("{rb}Content-Type: application/json\r\n");
    for r in [
        request(a, "GET", "/w/a/view/?ui=html", &rb, b""),
        session(a, &rb),
        request(a, "POST", "/w/a/mcp", &json_type, init.as_bytes()),
    ] {
        assert_eq!(r.status, 403, "{}", r.text());
        assert!(!r.text().contains("East") && !r.text().contains("West"));
    }
}

/// The value of the unlabelled series `name` in a scrape (`None` when it is missing).
fn metric(text: &str, name: &str) -> Option<f64> {
    text.lines()
        .find_map(|l| l.strip_prefix(name)?.strip_prefix(' ')?.trim().parse().ok())
}

#[test]
fn metrics_count_the_secured_states_of_readers_under_model_roles() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-model-roles-metrics");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    // the figures are the process' (other tests' sessions too): compared before and after
    let before = server.metrics_text();
    let built = |m: &str| metric(m, "bicraft_secured_state_builds_total");
    let b0 = built(&before).unwrap_or_else(|| panic!("no builds counter: {before}"));
    let (re, rw) = (bearer(&t.reader), bearer(&t.reader2));
    let (pe, pw) = (page(a, &re), page(a, &rw));
    assert_eq!(card(a, &re, &pe, &card_name), json!(150));
    assert_eq!(card(a, &rw, &pw, &card_name), json!(12));
    let after = server.metrics_text();
    let b1 = built(&after).unwrap_or_default();
    assert!(b1 >= b0 + 2.0, "two readers' roles built {b0} -> {b1}: {after}");
    let states = metric(&after, "bicraft_secured_states").unwrap_or_default();
    assert!(states >= 2.0, "{after}");
    let bytes = metric(&after, "bicraft_secured_state_bytes").unwrap_or_default();
    assert!(bytes > 0.0, "{after}");
    assert!(
        metric(&after, "bicraft_secured_state_evictions_total").is_some(),
        "{after}"
    );
}

#[test]
fn kept_snapshots_key_by_the_callers_model_roles() {
    let t = tokens();
    let dir = workspace("viewer-model-roles-kept");
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    let card_name = roles_shop(a, &t.editor);
    // one proxy user whose groups change between requests: the same view, other roles
    let east = "X-Forwarded-User: bob\r\nX-Forwarded-Groups: east\r\n";
    let west = "X-Forwarded-User: bob\r\nX-Forwarded-Groups: west\r\n";
    let p = page(a, east);
    assert_eq!(card(a, east, &p, &card_name), json!(150));
    // kept for East (the same bytes again), never served to West
    let kept = state(a, east, &p);
    assert_eq!(state(a, east, &p), kept);
    assert_eq!(card(a, west, &p, &card_name), json!(12));
    assert_eq!(card(a, east, &p, &card_name), json!(150));
}

/// A server as the workspace controller runs it: readers named by its gateway, which says their
/// model roles, user and custom data in a header of its own (docs/dev/kubernetes.md, "The gateway").
fn gateway_pod(dir: &TempDir, t: &Tokens, trusted: &str) -> HttpServer {
    let mut c = auth(t, false);
    c.merge_json(
        &json!({"proxy": {"trusted": [trusted]}}),
        std::path::Path::new("."),
    )
    .unwrap();
    c.proxy.as_mut().unwrap().scope_header = Some("X-Scope".into());
    for (g, access) in [
        ("group:gw-editor=a", Access::Editor),
        ("group:gw-reader=a", Access::Reader),
    ] {
        c.acl.grants.push(Grant::parse_text_as(g, access).unwrap());
    }
    start(
        dir,
        HttpConfig {
            auth: Some(Arc::new(Authenticator::new(c).unwrap())),
            ..HttpConfig::default()
        },
    )
}

/// The gateway's headers for bob in `group`, with `scope` (workspace, role, user, custom data).
fn from_gateway(group: &str, scope: Option<(&str, &str, &str, Option<&str>)>) -> String {
    let scope = scope
        .map(|(ws, role, user, custom_data)| {
            let s = bicraft_auth::GatewayScope {
                workspace: ws.into(),
                roles: (!role.is_empty()).then(|| role.to_string()).into_iter().collect(),
                user: user.into(),
                custom_data: custom_data.map(str::to_string),
            };
            format!("X-Scope: {}\r\n", s.encode().unwrap())
        })
        .unwrap_or_default();
    format!("X-Forwarded-User: token:bob\r\nX-Forwarded-Groups: {group}\r\n{scope}")
}

#[test]
fn a_gateways_scope_holds_a_reader_and_an_open_view_follows_it() {
    let t = tokens();
    let dir = workspace("viewer-gateway-scope");
    let server = gateway_pod(&dir, &t, "127.0.0.1");
    let a = server.addr();
    let card_name = tenant_shop(a, &t.editor);
    let ready = request(a, "GET", "/readyz", "", b"");
    assert_eq!(
        ready.header(bicraft_auth::scope::ENFORCES_HEADER).as_deref(),
        Some(bicraft_auth::scope::ENFORCES_SCOPE)
    );

    // the same view as its reader's roles, user or custom data change: each its own data, twice
    let scoped = |role, user, data| from_gateway("sales-team", Some(("a", role, user, data)));
    let east = scoped("Tenant", "u", Some("East"));
    let p = page(a, &east);
    for _ in 0..2 {
        for (who, total) in [
            (&east, 150.0),
            (&scoped("Tenant", "u", Some("West")), 12.0),
            (&scoped("West", "u", None), 12.0),
            (&scoped("Mine", "rme", None), 107.0),
            (&scoped("Mine", "ana@example.com", None), 50.0),
            (&from_gateway("gw-reader", Some(("a", "", "", None))), 162.0),
        ] {
            assert_eq!(card(a, who, &p, &card_name).as_f64(), Some(total), "{who}");
        }
    }
    assert_eq!(request(a, "GET", "/w/a/files/", &east, b"").status, 403);

    // never unrestricted: what is missing or at odds closes the workspace, the rest is a 400
    let path = format!("/w/a/view/api/state?v={}", p.vid);
    let user = "X-Forwarded-User: token:bob\r\nX-Forwarded-Groups: gw-reader\r\n";
    let value = east.split("X-Scope: ").nth(1).unwrap().trim();
    for (headers, status) in [
        (from_gateway("gw-reader", None), 404),
        (from_gateway("gw-reader", Some(("b", "West", "u", None))), 404),
        (from_gateway("gw-editor", Some(("a", "West", "u", None))), 404),
        (format!("{user}X-Scope: \r\n"), 400),
        (format!("{user}X-Scope: West\r\n"), 400),
        (format!("{user}X-Scope: {}\r\n", "A".repeat(9000)), 400),
        (format!("{east}X-Scope: {value}\r\n"), 400),
        (format!("X-Scope: {value}\r\n"), 400),
        (format!("{}X-Scope: {value}\r\n", bearer(&t.reader)), 400),
    ] {
        for path in [path.as_str(), "/w/a/view/", "/w/a/files/model.bim"] {
            let r = request(a, "GET", path, &headers, b"");
            assert_eq!(r.status, status, "{path} {headers}: {}", r.text());
        }
        let r = request(a, "POST", "/w/a/mcp", &headers, b"{}");
        assert_eq!(r.status, status, "mcp {headers}: {}", r.text());
    }

    // from any address but the gateway's, the headers are refused; no scope read, none advertised
    let other = workspace("viewer-gateway-scope-peer");
    let far = gateway_pod(&other, &t, "10.0.0.7");
    assert_eq!(
        request(far.addr(), "GET", "/w/a/view/?ui=html", &east, b"").status,
        400
    );
    let plain = workspace("viewer-gateway-scope-plain");
    let plain = start(&plain, config(&t));
    let ready = request(plain.addr(), "GET", "/readyz", "", b"");
    assert_eq!(ready.status, 200);
    assert!(ready.header(bicraft_auth::scope::ENFORCES_HEADER).is_none());
}

/// A document view opened as an editor is that editor's session, unsaved edits and all: once its
/// caller is a reader held by roles, the view is refused, over its MCP endpoint and the viewer.
#[test]
fn a_document_view_opened_as_an_editor_closes_to_a_reader() {
    let t = tokens();
    let dir = workspace("viewer-gateway-downgrade");
    let server = gateway_pod(&dir, &t, "127.0.0.1");
    let a = server.addr();
    roles_shop(a, &t.editor);
    let editor = from_gateway("gw-editor", None);
    let body = json!({"file": "roles.pbip"}).to_string();
    let json_type = "Content-Type: application/json\r\n";
    let r = request(
        a,
        "POST",
        "/w/a/view/api/session",
        &format!("{editor}{json_type}"),
        body.as_bytes(),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    let p = Page {
        vid: r.json()["view"].as_str().unwrap().to_string(),
        token: r.json()["token"].as_str().unwrap().to_string(),
    };
    assert_eq!(state(a, &editor, &p)["view"]["role"], "editor");
    let west = from_gateway("sales-team", Some(("a", "West", "u", None)));
    let r = request(a, "GET", &format!("/w/a/view/api/state?v={}", p.vid), &west, b"");
    assert_eq!(r.status, 403, "{}", r.text());
    let r = interact(a, &west, &p, &json!({"action": "reset"}));
    assert_eq!(r.status, 403, "{}", r.text());
    assert_eq!(state(a, &editor, &p)["view"]["role"], "editor");
}

/// Adds to `roles.pbip` (`roles_shop`) a table `Secret`, measures over Sales[Email] (`Emails`,
/// and `Emails Twice` through it) and a role `Ols` that hides `Secret` and Sales[Email]
/// (object-level security, no row filter); returns the card of [Emails].
fn ols_shop(addr: SocketAddr, ed: &str) -> String {
    roles_shop(addr, ed);
    let secret = r#"#table({"Code"}, {{"k1"}})"#;
    for (id, p) in [
        (
            "table.add",
            json!({"name": "Secret", "partition": {"source_type": "m", "expression": secret}}),
        ),
        (
            "column.add",
            json!({"table": "Secret", "name": "Code", "data_type": "string"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Emails", "expression": "DISTINCTCOUNT(Sales[Email])"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Emails Twice", "expression": "[Emails] * 2"}),
        ),
        ("role.add", json!({"name": "Ols"})),
        (
            "role.set_permission",
            json!({"role": "Ols", "table": "Secret", "metadata_permission": "none"}),
        ),
        (
            "role.set_permission",
            json!({"role": "Ols", "table": "Sales", "column": "Email", "metadata_permission": "none"}),
        ),
    ] {
        run(addr, ed, id, p);
    }
    let card = run(
        addr,
        ed,
        "visual.add",
        json!({"page": "Main", "visual_type": "card", "x": 120, "y": 0, "width": 100, "height": 100,
               "fields": [{"role": "Values", "field": "[Emails]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    run(addr, ed, "file.save", json!({}));
    card
}

/// [`ols_shop`] with objects computed from the hidden `Sales[Email]` (a calculated column, a
/// calculation item, a user-defined function and a measure calling it, a translation of the
/// column) beside ones that are not, a table visual showing the column and one filtered on it.
/// Returns the names of those two visuals.
fn ols_derived_shop(addr: SocketAddr, ed: &str) -> (String, String) {
    ols_shop(addr, ed);
    for (id, p) in [
        (
            "column.add",
            json!({"table": "Sales", "name": "Domain", "data_type": "string", "expression": "RIGHT(Sales[Email], 3)"}),
        ),
        ("calculation_group.add", json!({"name": "Mail Calc"})),
        (
            "calculation_item.add",
            json!({"group": "Mail Calc", "name": "Mailed", "expression": "CALCULATE(SELECTEDMEASURE(), Sales[Email] <> \"x\")"}),
        ),
        (
            "calculation_item.add",
            json!({"group": "Mail Calc", "name": "Plain", "expression": "SELECTEDMEASURE()"}),
        ),
        (
            "function.add",
            json!({"name": "MailCount", "expression": "() => DISTINCTCOUNT(Sales[Email])"}),
        ),
        (
            "function.add",
            json!({"name": "Doubled", "expression": "(x) => x * 2"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "ViaFn", "expression": "MailCount()"}),
        ),
        ("culture.add", json!({"name": "fr-FR"})),
        (
            "translation.set",
            json!({"culture": "fr-FR", "object": {"table": "Sales", "column": "Email"}, "property": "caption", "value": "Courriel"}),
        ),
    ] {
        run(addr, ed, id, p);
    }
    let table = |x: u32, fields: Value| {
        run(
            addr,
            ed,
            "visual.add",
            json!({"page": "Main", "visual_type": "tableEx", "x": x, "y": 200, "width": 100, "height": 100, "fields": fields}),
        )["visual"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let shows = table(
        0,
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "Sales[Email]"}]),
    );
    let filtered = table(
        200,
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    run(
        addr,
        ed,
        "visual.filter",
        json!({"page": "Main", "visual": filtered, "field": "Sales[Email]", "not_in": ["x"]}),
    );
    run(addr, ed, "file.save", json!({}));
    (shows, filtered)
}

/// The snapshot's visual `name`.
fn snapshot_visual(snap: &Value, name: &str) -> Value {
    snap["report"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["visuals"].as_array().into_iter().flatten())
        .find(|v| v["name"] == name)
        .cloned()
        .unwrap_or(Value::Null)
}

/// The names and texts of `leaks` found anywhere in `text`.
fn leaked<'a>(text: &str, leaks: &[&'a str]) -> Vec<&'a str> {
    leaks.iter().copied().filter(|l| text.contains(l)).collect()
}

#[test]
fn model_roles_hide_what_is_computed_from_a_hidden_column() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-model-roles-derived");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    let (shows, filtered) = ols_derived_shop(a, &t.editor);
    let ols = "X-Forwarded-User: olga\r\nX-Forwarded-Groups: ols\r\n";
    let dax = |auth: &str, query: &str| call_as(a, auth, "evaluate_dax_query", json!({"query": query}));
    // the hidden column, what is computed from it, their texts and the column's caption
    let leaks = [
        "Email",
        "Domain",
        "Mailed",
        "MailCount",
        "ViaFn",
        "Courriel",
        "RIGHT(",
        "SELECTEDMEASURE(), Sales",
    ];

    // the reader's snapshot names none of them anywhere, and keeps what does not read the column
    let p = page(a, ols);
    let data = visual_data(a, ols, &p, &shows);
    assert_eq!(data["status"], "error", "{data}");
    assert!(data.to_string().contains("object-level security"), "{data}");
    let snap = state(a, ols, &p);
    let text = snap.to_string();
    assert_eq!(leaked(&text, &leaks), Vec::<&str>::new(), "{text}");
    assert!(text.contains("Plain") && text.contains("Doubled"), "{text}");
    // the table showing the column keeps its place with the error, no field; the filter on it
    // is not sent
    let v = snapshot_visual(&snap, &shows);
    assert_eq!(v["fields"], json!([]), "{v}");
    assert_eq!(
        (v["x"].as_f64(), v["y"].as_f64()),
        (Some(0.0), Some(200.0)),
        "{v}"
    );
    let f = snapshot_visual(&snap, &filtered);
    assert_eq!(f["filters"], json!([]), "{f}");
    assert!(f["fields"].as_array().is_some_and(|x| x.len() == 2), "{f}");

    // the INFO functions BIcraft evaluates list none of them; reading them errors without naming
    // the column
    for q in [
        "EVALUATE INFO.COLUMNS()",
        "EVALUATE INFO.MEASURES()",
        "EVALUATE INFO.VIEW.COLUMNS()",
        "EVALUATE INFO.VIEW.MEASURES()",
        "EVALUATE ROW(\"v\", [ViaFn])",
        "EVALUATE VALUES(Sales[Domain])",
    ] {
        let r = dax(ols, q).to_string();
        // the last two queries name what they read
        let named = if q.contains("INFO.") {
            &leaks[..]
        } else {
            &leaks[..1]
        };
        assert_eq!(leaked(&r, named), Vec::<&str>::new(), "{q}: {r}");
    }
    // also once the editor's evaluation computed the calculated column on the data as stored
    let r = dax(&bearer(&t.editor), "EVALUATE VALUES(Sales[Domain])");
    assert_eq!(r["isError"], false, "{r}");
    let r = dax(ols, "EVALUATE VALUES(Sales[Domain])");
    assert_eq!(r["isError"], true, "{r}");

    // the editor still sees every object and every text (a calculated column's in INFO.COLUMNS)
    let ed = bearer(&t.editor);
    let snap = state(a, &ed, &page(a, &ed));
    let text = snap.to_string();
    for l in [
        "Email",
        "Domain",
        "Mailed",
        "MailCount",
        "ViaFn",
        "SELECTEDMEASURE(), Sales",
    ] {
        assert!(text.contains(l), "{l} missing from the editor's snapshot");
    }
    let info = dax(&ed, "EVALUATE INFO.MEASURES()").to_string();
    assert!(info.contains("MailCount"), "{info}");
    let info = dax(&ed, "EVALUATE INFO.COLUMNS()").to_string();
    assert!(info.contains("RIGHT("), "{info}");
}

#[test]
fn model_roles_hide_hidden_names_in_bookmarks_queries_and_calculated_tables() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-model-roles-bookmarks");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    let ed = bearer(&t.editor);
    ols_derived_shop(a, &t.editor);
    let contacts = r#"let Source = Sales, Picked = Table.SelectColumns(Source, {"Email"}) in Picked"#;
    let steps = [
        // a shared expression naming the hidden column, one that does not
        (
            "expression.add",
            json!({"name": "Contacts", "expression": contacts}),
        ),
        (
            "expression.add",
            json!({"name": "Threshold", "expression": "5 meta [IsParameterQuery=true, Type=\"Number\", IsParameterQueryRequired=true]"}),
        ),
        // annotations naming the hidden column and the hidden table
        (
            "table.set_annotation",
            json!({"table": "Sales", "name": "Keyed", "value": "on Email"}),
        ),
        (
            "model.set_annotation",
            json!({"name": "Audit", "value": "Secret loaded"}),
        ),
        // a calculated table computed from the hidden column
        (
            "table.add",
            json!({"name": "MailCopy", "partition": {"source_type": "calculated",
                   "expression": "SELECTCOLUMNS(Sales, \"Addr\", Sales[Email])"}}),
        ),
        // a bookmark of the page filtered on the hidden column, the page then unfiltered
        (
            "page.filter",
            json!({"page": "Main", "field": "Sales[Email]", "not_in": ["zz"]}),
        ),
        // (a bookmark holds the page shown)
        ("page.set_active", json!({"page": "Main"})),
        ("bookmark.capture", json!({"display_name": "Mailing"})),
        ("page.clear_filters", json!({"page": "Main"})),
        // a chart drilling from the region to the hidden column
        (
            "visual.add",
            json!({"page": "Main", "visual_type": "clusteredColumnChart", "x": 400, "y": 200,
                   "width": 100, "height": 100, "fields": [{"role": "Category", "field": "Sales[Region]"},
                   {"role": "Category", "field": "Sales[Email]"}, {"role": "Y", "field": "[Total]"}]}),
        ),
        // the calculated table's rows, as stored
        ("model.refresh", json!({})),
        ("file.save", json!({})),
    ];
    for (id, p) in steps {
        run(a, &t.editor, id, p);
    }
    let ols = "X-Forwarded-User: olga\r\nX-Forwarded-Groups: ols\r\n";
    let dax = |auth: &str, query: &str| call_as(a, auth, "evaluate_dax_query", json!({"query": query}));
    let leaks = ["Email", "Contacts", "SelectColumns", "MailCopy", "Addr", "Secret"];

    // the bookmark applies for the reader; its answer names no hidden object
    let p = page(a, ols);
    let r = interact(a, ols, &p, &json!({"action": "bookmark", "bookmark": "Mailing"}));
    assert_eq!(r.status, 200, "{}", r.text());
    assert!(r.json()["result"]["bookmark"].is_string(), "{}", r.text());
    assert_eq!(leaked(&r.text(), &leaks), Vec::<&str>::new(), "{}", r.text());
    // nor does the snapshot after it; the parameter not naming it stays
    let snap = state(a, ols, &p);
    let text = snap.to_string();
    assert_eq!(leaked(&text, &leaks), Vec::<&str>::new(), "{text}");
    assert!(text.contains("Threshold"), "{text}");

    // INFO lists no hidden name (a kept table's query text included); the calculated table
    // computed from the hidden column cannot be read
    for q in [
        "EVALUATE INFO.PARTITIONS()",
        "EVALUATE INFO.TABLES()",
        "EVALUATE INFO.MODEL()",
    ] {
        let r = dax(ols, q).to_string();
        assert_eq!(leaked(&r, &leaks), Vec::<&str>::new(), "{q}: {r}");
    }
    let r = dax(ols, "EVALUATE MailCopy");
    assert_eq!(r["isError"], true, "{r}");
    assert!(!r.to_string().contains("ana@example.com"), "{r}");

    // the editor sees every one of them
    let r = dax(&ed, "EVALUATE MailCopy");
    assert_eq!(r["isError"], false, "{r}");
    assert!(r.to_string().contains("ana@example.com"), "{r}");
    let info = dax(&ed, "EVALUATE INFO.PARTITIONS()").to_string();
    assert!(info.contains("Email") && info.contains("MailCopy"), "{info}");
    let pe = page(a, &ed);
    let r = interact(a, &ed, &pe, &json!({"action": "bookmark", "bookmark": "Mailing"}));
    assert!(r.text().contains("Email"), "{}", r.text());
    let text = state(a, &ed, &pe).to_string();
    assert!(text.contains("SelectColumns"), "{text}");
}

/// The names of the snapshot model's tables, of a table's columns and of its measures.
fn model_names(snap: &Value, table: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let names = |v: &Value| -> Vec<String> {
        v.as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| x["name"].as_str().map(str::to_string))
            .collect()
    };
    let tables = &snap["model"]["tables"];
    let t = tables
        .as_array()
        .into_iter()
        .flatten()
        .find(|t| t["name"] == table)
        .cloned()
        .unwrap_or(Value::Null);
    (names(tables), names(&t["columns"]), names(&t["measures"]))
}

#[test]
fn model_roles_hide_the_metadata_their_object_security_hides() {
    let t = tokens();
    let (rme, rg) = (tokens::generate().unwrap(), tokens::generate().unwrap());
    let dir = workspace("viewer-model-roles-metadata");
    let server = start(&dir, roles_config(&t, &rme, &rg));
    let a = server.addr();
    let emails = ols_shop(a, &t.editor);
    let ols = "X-Forwarded-User: olga\r\nX-Forwarded-Groups: ols\r\n";
    let dax = |auth: &str, query: &str| call_as(a, auth, "evaluate_dax_query", json!({"query": query}));

    // the reader's snapshot: no hidden table or column, no measure over them, no role at all
    let p = page(a, ols);
    let data = visual_data(a, ols, &p, &emails);
    assert!(data["rows"].is_null(), "{data}");
    assert!(data.to_string().contains("object-level security"), "{data}");
    let snap = state(a, ols, &p);
    let (tables, columns, measures) = model_names(&snap, "Sales");
    assert!(
        tables.contains(&"Sales".to_string()) && !tables.contains(&"Secret".to_string()),
        "{tables:?}"
    );
    assert!(
        columns.contains(&"Region".to_string()) && !columns.contains(&"Email".to_string()),
        "{columns:?}"
    );
    assert_eq!(measures, ["Total"], "{measures:?}");
    assert_eq!(snap["model"]["roles"], json!([]));
    assert_eq!(snap["model"]["security"], json!([]));
    let text = snap.to_string();
    for leak in ["USERPRINCIPALNAME", "Secret", "Emails Twice"] {
        assert!(!text.contains(leak), "{leak} in the reader's snapshot");
    }

    // INFO functions over MCP list the same reduced model; the hidden measure errors
    let info = dax(ols, "EVALUATE INFO.TABLES()").to_string();
    assert!(info.contains("Sales") && !info.contains("Secret"), "{info}");
    let info = dax(ols, "EVALUATE INFO.COLUMNS()").to_string();
    assert!(info.contains("Region") && !info.contains("\"Email\""), "{info}");
    let info = dax(ols, "EVALUATE INFO.MEASURES()").to_string();
    assert!(info.contains("Total") && !info.contains("Emails"), "{info}");
    let r = dax(ols, "EVALUATE ROW(\"v\", [Emails])");
    assert_eq!(r["isError"], true, "{r}");

    // the editor still sees every object and every role
    let ed = bearer(&t.editor);
    let pe = page(a, &ed);
    let snap = state(a, &ed, &pe);
    let (tables, columns, measures) = model_names(&snap, "Sales");
    assert!(tables.contains(&"Secret".to_string()), "{tables:?}");
    assert!(columns.contains(&"Email".to_string()), "{columns:?}");
    assert!(measures.contains(&"Emails Twice".to_string()), "{measures:?}");
    assert!(snap["model"]["roles"].as_array().is_some_and(|r| r.len() == 4));
    assert!(snap.to_string().contains("USERPRINCIPALNAME"));
    let info = dax(&ed, "EVALUATE INFO.TABLES()").to_string();
    assert!(info.contains("Secret"), "{info}");
}

/// #35: a window of a visual's rows read from a reader's view (`view.interact {action: "rows"}`,
/// the browser app's `visual.rows` on a server) follows that reader's slicers, not the session's
/// nor another reader's, and changes nothing the view shows.
#[test]
fn readers_read_the_rows_of_their_own_view() {
    let t = tokens();
    let dir = workspace("viewer-rows");
    let server = start(&dir, config(&t));
    let a = server.addr();
    let (rd, rd2) = (bearer(&t.reader), bearer(&t.reader2));
    let (slicer, _) = shop(a, &t.editor);
    let table = run(
        a,
        &t.editor,
        "visual.add",
        json!({"page": "Main", "visual_type": "tableEx", "x": 0, "y": 120, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "Sales[Category]"}, {"role": "Values", "field": "[Total]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    ok(a, &t.editor, "save", json!({}));
    let (r1, r2) = (page(a, &rd), page(a, &rd2));
    let r = interact(
        a,
        &rd,
        &r1,
        &json!({"action": "slicer_toggle", "page": "Main", "visual": slicer, "value": "Toys"}),
    );
    assert_eq!(r.status, 200, "{}", r.text());
    let rows = |auth: &str, p: &Page| -> Value {
        let r = interact(
            a,
            auth,
            p,
            &json!({"action": "rows", "page": "Main", "visual": table, "offset": 0}),
        );
        assert_eq!(r.status, 200, "{}", r.text());
        let j = r.json();
        assert_eq!(j["result"]["changed"], false, "{j}");
        j["result"]["rows"]["data"]["rows"].clone()
    };
    assert_eq!(rows(&rd, &r1), json!([["Toys", 5]]));
    assert_eq!(rows(&rd2, &r2), json!([["Toys", 5], ["Wheels", 150]]));
    // reader 1 again, after reader 2: its own window still
    assert_eq!(rows(&rd, &r1), json!([["Toys", 5]]));
    // the session's own state is untouched
    assert_eq!(run(a, &t.editor, "view.interactions", json!({}))["seq"], 0);
}
