//! A report embedded in another site, from end to end (docs/embedding.md): the guide's own page on
//! another host, whose small server asks BIcraft for the tokens, in headless Chromium, over
//! `bicraft-cli serve` alone, over two replicas and behind the workspace controller's gateway.
//! Synthetic reports, made here. Chromium only (`BICRAFT_CHROMIUM`): the pages are read, and the
//! keys pressed, through its DevTools protocol.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_auth::tokens;
use serde_json::{Value, json};

use super::cdp::Page;
use super::{Kill, TempDir, chromium, free_port, shots_dir, skipped, spawn};

const GUIDE: &str = include_str!("../../../../docs/embedding.md");
/// The server the guide's examples name.
const GUIDE_SERVER: &str = "https://bi.example.com";
const FILE: &str = "reports/sales.pbip";
const SECRET: &str = "the embedding tests' secret, long enough to sign tokens";
/// The app starting on a CPU that also draws its WebGL.
const START: Duration = Duration::from_secs(120);
const SOON: Duration = Duration::from_secs(30);

fn chromium_exe() -> Option<PathBuf> {
    let exe = std::env::var_os("BICRAFT_CHROMIUM")
        .map(PathBuf::from)
        .filter(|p| p.is_file());
    if exe.is_none() {
        skipped("BICRAFT_CHROMIUM names no browser");
    }
    exe
}

/// One request over a socket: the status, the head and the body.
fn http(at: &str, method: &str, path: &str, headers: &str, body: &str) -> (u16, String, String) {
    let mut s = TcpStream::connect(at).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
    write!(
        s,
        "{method} {path} HTTP/1.1\r\nHost: {at}\r\nConnection: close\r\n{headers}Content-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
    let mut out = Vec::new();
    let _ = s.read_to_end(&mut out);
    let out = String::from_utf8_lossy(&out).into_owned();
    let status = out.get(9..12).and_then(|c| c.parse().ok()).unwrap_or(0);
    let (head, body) = out.split_once("\r\n\r\n").unwrap_or((&out, ""));
    (status, head.to_string(), body.to_string())
}

/// Writes the synthetic report in workspace `sales` of `root`: sales of three products in two
/// regions, a role for each region, a page with a slicer, a card and a chart, and a second page.
fn write_report(root: &Path) {
    let rows = r##"#table({"Region", "Product", "Amount"}, {{"East", "Apples", 100}, {"East", "Pears", 50}, {"West", "Apples", 5}, {"West", "Plums", 7}})"##;
    let column = |name: &str, ty: &str| {
        (
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        )
    };
    let role = |name: &str| {
        [
            ("role.add", json!({"name": name})),
            (
                "role.set_filter",
                json!({"role": name, "table": "Sales", "filter_expression": format!("[Region] = \"{name}\"")}),
            ),
        ]
    };
    let visual = |page: &str, kind: &str, x: u32, fields: Value| {
        (
            "visual.add",
            json!({"page": page, "visual_type": kind, "x": x, "y": 20, "width": 380, "height": 400, "fields": fields}),
        )
    };
    let folder = root.join("sales").join("reports");
    std::fs::create_dir_all(&folder).unwrap();
    let mut steps = vec![
        ("model.new", json!({"name": "Sales"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
        ),
        column("Region", "string"),
        column("Product", "string"),
        column("Amount", "double"),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
    ];
    steps.extend(role("East"));
    steps.extend(role("West"));
    steps.extend([
        ("report.new", json!({})),
        (
            "page.rename",
            json!({"page": "Page 1", "display_name": "Overview"}),
        ),
        ("page.add", json!({"display_name": "Details"})),
        visual(
            "Overview",
            "slicer",
            20,
            json!([{"role": "Values", "field": "Sales[Product]"}]),
        ),
        visual(
            "Overview",
            "card",
            420,
            json!([{"role": "Values", "field": "[Total]"}]),
        ),
        visual(
            "Overview",
            "barChart",
            820,
            json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
        ),
        visual(
            "Details",
            "tableEx",
            20,
            json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
        ),
        ("file.save_as", json!({"path": folder.join("sales.pbip")})),
    ]);
    let mut s = bicraft_engine::Session::new();
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// The files the servers of a test share.
struct Setup {
    tmp: TempDir,
    owner: String,
}

impl Setup {
    fn new(name: &str) -> Setup {
        let tmp = TempDir::new(name);
        write_report(&tmp.join("root"));
        std::fs::write(tmp.join("embed.secret"), SECRET).unwrap();
        let owner = tokens::generate().unwrap();
        let entry = tokens::entry_json("portal", &tokens::hash_token(&owner).unwrap(), &[], &[]);
        std::fs::write(tmp.join("tokens.json"), json!([entry]).to_string()).unwrap();
        Setup { tmp, owner }
    }

    fn path(&self, name: &str) -> String {
        self.tmp.join(name).to_string_lossy().into_owned()
    }

    /// `bicraft-cli serve` as the guide starts it, framed by `site`; its address.
    fn serve(&self, site: &str, more: &[&str]) -> Option<(Kill, String)> {
        let listen = format!("127.0.0.1:{}", free_port());
        let (root, tokens, secret) = (
            self.path("root"),
            self.path("tokens.json"),
            self.path("embed.secret"),
        );
        let mut args = vec![
            "serve",
            "--root",
            &root,
            "--listen",
            &listen,
            "--api-tokens",
            &tokens,
            "--owner-grant",
            "token:portal=sales",
            "--embed-origin",
            site,
            "--embed-secret-file",
            &secret,
            "--drain-on-stdin-close",
        ];
        args.extend(more);
        let server = spawn(&args, &listen)?;
        Some((server, listen))
    }
}

/// `POST …/embed-token` as `token`'s bearer: the answer of the server at `at`.
fn ask_token(at: &str, bearer: &str, body: &Value) -> (u16, Value) {
    let headers = format!("Authorization: Bearer {bearer}\r\nContent-Type: application/json\r\n");
    let (s, _, b) = http(
        at,
        "POST",
        "/w/sales/view/embed-token",
        &headers,
        &body.to_string(),
    );
    (s, serde_json::from_str(&b).unwrap_or(Value::Null))
}

/// The other site: `/` is its page, `/embed-token` what its back end answers. Its address is
/// `localhost`, the server's `127.0.0.1`: two sites to a browser, not two ports of one.
struct Site {
    origin: String,
    page: Arc<Mutex<String>>,
    /// Asked for a token, as many times.
    asked: Arc<Mutex<Vec<Value>>>,
    back: Arc<Mutex<Box<dyn Fn() -> Value + Send>>>,
}

impl Site {
    fn start() -> Site {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let site = Site {
            origin: format!("http://localhost:{}", l.local_addr().unwrap().port()),
            page: Arc::default(),
            asked: Arc::default(),
            back: Arc::new(Mutex::new(Box::new(|| Value::Null))),
        };
        let (page, asked, back) = (site.page.clone(), site.asked.clone(), site.back.clone());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let Ok(mut c) = c else { break };
                let mut first = String::new();
                let mut r = BufReader::new(&c);
                let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
                let _ = r.read_line(&mut first);
                let mut line = String::new();
                while r.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let (kind, body) = match first.split(' ').nth(1) {
                    Some("/") => ("text/html; charset=utf-8", page.lock().unwrap().clone()),
                    Some("/embed-token") => {
                        let t = (back.lock().unwrap())();
                        asked.lock().unwrap().push(t.clone());
                        ("application/json", t.to_string())
                    }
                    _ => ("text/plain", String::new()),
                };
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        site
    }

    /// The guide's complete page ("Renewal in the frame"), word for word but for the server's
    /// address, and `query` in place of its `tabs=0`.
    fn guide_page(&self, server: &str, query: &str) {
        let start = GUIDE
            .find("<!doctype html>")
            .expect("the guide has a complete page");
        let page = GUIDE[start..].split("```").next().unwrap();
        assert!(page.contains(GUIDE_SERVER) && page.contains("?tabs=0#token="));
        *self.page.lock().unwrap() = page
            .replace(GUIDE_SERVER, &format!("http://{server}"))
            .replace("?tabs=0#", &format!("{query}#"));
    }

    /// The back end asks the server at `at` for tokens as its owner, with `body`.
    fn asks(&self, at: &str, owner: &str, body: Value) {
        let (at, owner) = (at.to_string(), owner.to_string());
        *self.back.lock().unwrap() = Box::new(move || {
            let (status, answer) = ask_token(&at, &owner, &body);
            assert_eq!(status, 200, "{answer}");
            answer
        });
    }

    fn token(&self, n: usize) -> Value {
        self.asked.lock().unwrap()[n].clone()
    }
}

/// The browser on the site's page.
fn look(exe: &Path, tmp: &TempDir, name: &str, site: &Site) -> (Kill, Page) {
    let profile = tmp.join(name);
    std::fs::create_dir_all(&profile).unwrap();
    let more = [
        "--remote-debugging-port=0",
        "--lang=en-US",
        "--force-renderer-accessibility",
    ];
    let browser = chromium(exe, &profile, "about:blank", &more);
    let page = Page::open(&profile, &site.origin);
    (browser, page)
}

/// What the frame's report says in words.
const WORDS: &str = "document.getElementById('bicraft_words').textContent";
/// Whether the frame's words hold `text`.
fn says(text: &str) -> String {
    format!("{WORDS}.includes({})", json!(text))
}

/// The value the card shows, in words.
fn total(p: &mut Page, value: &str) {
    let card = format!(
        "[...document.querySelectorAll('#bicraft_words section')].some(s => \
         s.querySelector('h2').textContent.includes('Card') && [...s.querySelectorAll('td')].some(c => c.textContent === {}))",
        json!(value)
    );
    p.wait_in_frame(&format!("the card at {value}"), &card, SOON);
}

/// Uses the control of the words named `name`, as a screen reader does.
fn using(p: &mut Page, name: &str) {
    let click = format!(
        "(() => {{ const b = [...document.querySelectorAll('#bicraft_words button')].find(b => b.textContent.startsWith({})); \
         if (!b) return false; b.focus(); b.click(); return true; }})()",
        json!(name)
    );
    p.wait_in_frame(name, &click, SOON);
}

/// The guide's page from its first token to a revocation: the report under its role, its pages and
/// slicer, the token out of the address, the renewal the page does by itself, access ended by the
/// owner and given back.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn the_guides_page_embeds_a_report() {
    let Some(exe) = chromium_exe() else { return };
    let set = Setup::new("embed-guide");
    let site = Site::start();
    let Some((_server, at)) = set.serve(&site.origin, &[]) else {
        return;
    };
    site.guide_page(&at, "?page=Overview&tabs=1");
    // the shortest life the page renews before its end: it waits at least a minute
    let ask = json!({"file": FILE, "ttl_secs": 75, "model_roles": ["East"], "user": "ana@example.com"});
    site.asks(&at, &set.owner, ask);
    let (_browser, mut p) = look(&exe, &set.tmp, "profile", &site);
    let shots = shots_dir(&set.tmp, "embed-guide");

    p.wait_in_frame("the report in words", &says("Overview"), START);
    let started = Instant::now();
    total(&mut p, "150");
    p.picture(&shots.join("1-report.png"));
    let words = p.in_frame(WORDS).as_str().unwrap().to_string();
    assert!(words.contains("Pears") && !words.contains("Plums"), "{words}");
    let href =
        p.in_frame("location.href + document.cookie + JSON.stringify({...sessionStorage, ...localStorage})");
    assert!(!href.as_str().unwrap().contains("bce_"), "{href}");

    using(&mut p, "Pears");
    total(&mut p, "50");
    using(&mut p, "Details");
    p.wait_in_frame(
        "the second page",
        "document.querySelector('#bicraft_words h1').textContent.endsWith('Details')",
        SOON,
    );
    p.picture(&shots.join("2-page.png"));
    using(&mut p, "Overview");
    total(&mut p, "50");

    // past the first token's life and its leeway, the frame has the second and kept its slicer
    let first_life = Duration::from_secs(75 + 65);
    while started.elapsed() < first_life {
        p.listen(Duration::from_secs(1));
    }
    assert!(
        site.asked.lock().unwrap().len() >= 2,
        "the page renewed its token"
    );
    let old = site.token(0)["token"].as_str().unwrap().to_string();
    let bearer = format!("Authorization: Bearer {old}\r\n");
    assert_eq!(http(&at, "POST", "/w/sales/view/api/session", &bearer, "").0, 401);
    total(&mut p, "50");
    using(&mut p, "Pears");
    total(&mut p, "150");

    // every token given so far ended by the owner
    let headers = format!(
        "Authorization: Bearer {}\r\nContent-Type: application/json\r\n",
        set.owner
    );
    for t in site.asked.lock().unwrap().iter() {
        let body = json!({"id": t["id"]}).to_string();
        assert_eq!(
            http(&at, "POST", "/w/sales/view/embed-revoke", &headers, &body).0,
            200
        );
    }
    p.wait_in_frame("access ended", &says("access to this report has ended"), SOON);
    p.picture(&shots.join("3-ended.png"));
    let words = p.in_frame(WORDS).to_string();
    assert!(!words.contains("Pears") && !words.contains("150"), "{words}");
    // the page's next renewal, as the site would do it at once
    p.eval("fresh().then((t) => frame.contentWindow.postMessage({ type: 'bicraft-embed-token', token: t.token }, server))");
    total(&mut p, "150");
}

/// A site the server does not name shows nothing of the report, and its own page is told nothing.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn a_site_that_is_not_allowed_shows_nothing() {
    let Some(exe) = chromium_exe() else { return };
    let set = Setup::new("embed-stranger");
    let site = Site::start();
    let Some((_server, at)) = set.serve("https://intranet.example.com", &[]) else {
        return;
    };
    site.guide_page(&at, "?tabs=0");
    site.asks(&at, &set.owner, json!({"file": FILE}));
    let (_browser, mut p) = look(&exe, &set.tmp, "profile", &site);
    p.eval("window.heard = []; addEventListener('message', (e) => heard.push(e.data)); 1");
    let start = Instant::now();
    while !p.log.iter().any(|l| l.contains("frame-ancestors")) {
        assert!(start.elapsed() < SOON, "the browser refused no framing");
        p.listen(Duration::from_millis(200));
    }
    p.listen(Duration::from_secs(2));
    assert_eq!(
        p.in_frame("Boolean(document.getElementById('bicraft_canvas'))"),
        false
    );
    p.eval("frame.contentWindow.postMessage({ type: 'bicraft-embed-token', token: 'bce_x.y' }, '*')");
    p.listen(Duration::from_secs(1));
    assert_eq!(p.eval("heard.length"), 0);
}

/// Two readers held to different roles, each on a replica of its own: each sees its rows, and an
/// owner who revokes a token at one replica ends the frame on the other.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn two_replicas_show_each_reader_its_rows() {
    let Some(exe) = chromium_exe() else { return };
    let set = Setup::new("embed-replicas");
    let (east, west) = (Site::start(), Site::start());
    let logins = set.path("logins");
    std::fs::create_dir_all(&logins).unwrap();
    let origins = ["--viewer-logins-dir", &logins, "--embed-origin", &west.origin];
    let Some((_one, one)) = set.serve(&east.origin, &origins) else {
        return;
    };
    let (_two, two) = set.serve(&east.origin, &origins).unwrap();
    for (site, at, role) in [(&east, &one, "East"), (&west, &two, "West")] {
        site.guide_page(at, "?tabs=0");
        site.asks(at, &set.owner, json!({"file": FILE, "model_roles": [role]}));
    }
    let (_b1, mut e) = look(&exe, &set.tmp, "east", &east);
    let (_b2, mut w) = look(&exe, &set.tmp, "west", &west);
    e.wait_in_frame("the East report", &says("Overview"), START);
    w.wait_in_frame("the West report", &says("Overview"), START);
    total(&mut e, "150");
    total(&mut w, "12");
    using(&mut e, "Apples");
    total(&mut e, "100");
    total(&mut w, "12");
    let (e_words, w_words) = (e.in_frame(WORDS).to_string(), w.in_frame(WORDS).to_string());
    assert!(!e_words.contains("Plums") && !w_words.contains("Pears"));

    let headers = format!(
        "Authorization: Bearer {}\r\nContent-Type: application/json\r\n",
        set.owner
    );
    let body = json!({"id": west.token(0)["id"]}).to_string();
    assert_eq!(
        http(&one, "POST", "/w/sales/view/embed-revoke", &headers, &body).0,
        200
    );
    w.wait_in_frame(
        "the West frame ended",
        &says("access to this report has ended"),
        SOON,
    );
    total(&mut e, "100");
}

/// A frame allowed to export: its page as a PDF under its role, and a print; one that is not has
/// neither, and nothing is offered.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn a_frame_exports_what_its_token_allows() {
    let Some(exe) = chromium_exe() else { return };
    let set = Setup::new("embed-export");
    let site = Site::start();
    let Some((_server, at)) = set.serve(&site.origin, &[]) else {
        return;
    };
    let shots = shots_dir(&set.tmp, "embed-export");
    let files = set.tmp.join("downloads");
    std::fs::create_dir_all(&files).unwrap();
    site.guide_page(&at, "?tabs=0");
    site.asks(
        &at,
        &set.owner,
        json!({"file": FILE, "model_roles": ["East"], "export": ["pdf"]}),
    );
    let (_browser, mut p) = look(&exe, &set.tmp, "profile", &site);
    p.downloads(&files);
    p.wait_in_frame("the report", &says("Overview"), START);
    total(&mut p, "150");
    p.picture(&shots.join("1-allowed.png"));
    p.eval("frame.focus()");
    reach(&mut p, "Export to PDF");
    p.press("Enter", 13, 0);
    let start = Instant::now();
    let pdf = loop {
        let done = std::fs::read_dir(&files)
            .unwrap()
            .flatten()
            .find(|f| f.path().extension().is_some_and(|x| x == "pdf"));
        if let Some(f) = done {
            break std::fs::read(f.path()).unwrap();
        }
        p.picture(&shots.join("2-exporting.png"));
        assert!(start.elapsed() < SOON, "no PDF was saved");
        p.listen(Duration::from_millis(200));
    };
    assert!(pdf.starts_with(b"%PDF-"), "{} bytes", pdf.len());
    // Print hands the browser a PDF in a frame of its own
    reach(&mut p, "Print");
    p.press("Enter", 13, 0);
    p.wait_in_frame(
        "the PDF to print",
        "document.getElementById('bicraft-print-frame')?.src.startsWith('blob:')",
        SOON,
    );
    p.listen(Duration::from_secs(2));
    assert!(!p.log.iter().any(|l| l.contains("Framing 'blob:")), "{:?}", p.log);

    site.asks(&at, &set.owner, json!({"file": FILE, "model_roles": ["East"]}));
    let (_other, mut p) = look(&exe, &set.tmp, "profile-2", &site);
    p.wait_in_frame("the report again", &says("Overview"), START);
    p.picture(&shots.join("3-not-allowed.png"));
    p.eval("frame.focus()");
    let heard = tabs(&mut p, 12);
    assert!(!heard.iter().any(|h| h.contains("PDF")), "{heard:?}");
}

/// A server that has no room for one more view: the frame says so, and shows the report once there is.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn a_frame_waits_for_room_on_the_server() {
    let Some(exe) = chromium_exe() else { return };
    let set = Setup::new("embed-room");
    let site = Site::start();
    let Some((_server, at)) = set.serve(&site.origin, &["--max-views", "1"]) else {
        return;
    };
    let body = json!({"file": FILE});
    let (_, first) = ask_token(&at, &set.owner, &body);
    let bearer = format!("Authorization: Bearer {}\r\n", first["token"].as_str().unwrap());
    let (status, _, view) = http(&at, "POST", "/w/sales/view/api/session", &bearer, "");
    assert_eq!(status, 200, "{view}");
    let view: Value = serde_json::from_str(&view).unwrap();
    site.guide_page(&at, "?tabs=0");
    site.asks(&at, &set.owner, body);
    let (_browser, mut p) = look(&exe, &set.tmp, "profile", &site);
    p.wait_in_frame("the reason", &says("too many open files"), START);
    p.picture(&shots_dir(&set.tmp, "embed-room").join("1-full.png"));
    let headers = format!("{bearer}X-Bicraft-Token: {}\r\n", view["token"].as_str().unwrap());
    let close = format!("/w/sales/view/api/close?v={}", view["view"].as_str().unwrap());
    assert_eq!(http(&at, "POST", &close, &headers, "").0, 200);
    p.wait_in_frame("the report", &says("Overview"), SOON);
    total(&mut p, "162");
}

/// What the keyboard's focus is said to be on, in the frame.
fn on(p: &mut Page) -> String {
    p.in_frame("document.getElementById('bicraft_words_focus').textContent")
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// What is said at each of `n` presses of Tab.
fn tabs(p: &mut Page, n: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            p.press("Tab", 9, 0);
            on(p)
        })
        .collect()
}

/// Tab until the focus is on `name`.
fn reach(p: &mut Page, name: &str) {
    let mut heard = Vec::new();
    for _ in 0..40 {
        p.press("Tab", 9, 0);
        heard.push(on(p));
        if heard.last().is_some_and(|h| h.contains(name)) {
            return;
        }
    }
    panic!("Tab never reached {name}: {heard:?}");
}

/// The keyboard alone: from the host page into the frame, to the slicer, an item picked, and out of
/// the frame again on the other side; and what the frame's accessibility tree says.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn a_frame_is_worked_by_keyboard_alone() {
    let Some(exe) = chromium_exe() else { return };
    let set = Setup::new("embed-keyboard");
    let site = Site::start();
    let Some((_server, at)) = set.serve(&site.origin, &[]) else {
        return;
    };
    site.guide_page(&at, "?tabs=1");
    {
        // something of the site before and after the frame, as a real page has
        let mut page = site.page.lock().unwrap();
        *page = page
            .replace("<iframe", "<button id=\"before\">Before</button><iframe")
            .replace("</iframe>", "</iframe><button id=\"after\">After</button>");
    }
    site.asks(&at, &set.owner, json!({"file": FILE}));
    let (_browser, mut p) = look(&exe, &set.tmp, "profile", &site);
    let shots = shots_dir(&set.tmp, "embed-keyboard");
    p.wait_in_frame("the report", &says("Overview"), START);
    total(&mut p, "162");

    // what a screen reader finds: the place of the keyboard's focus, then the report in words
    let tree = p.accessibility();
    for node in [
        "application \"Report page: Overview\"",
        "navigation \"Report pages\"",
        "button \"Details\"",
        "heading \"Report page: Overview\"",
        "heading \"Product, Slicer\"",
        "checkbox \"Pears\"",
        "table \"Total by Product, Stacked bar chart\"",
        "columnheader \"Product\"",
        "cell \"162\"",
    ] {
        assert!(tree.iter().any(|n| n == node), "{node}: {tree:#?}");
    }
    let title = p.eval("[...document.querySelectorAll('iframe')].every(f => f.title)");
    assert_eq!(title, true);

    // in from the page, to the slicer; an item picked there filters the card
    p.eval("document.getElementById('before').focus()");
    reach(&mut p, "Product, Slicer");
    p.picture(&shots.join("1-slicer.png"));
    p.press("ArrowRight", 39, 2);
    p.press(" ", 32, 0);
    total(&mut p, "105");
    p.picture(&shots.join("2-picked.png"));
    p.press("Escape", 27, 0);
    // the page tabs, then out of the frame, on the other side of it
    reach(&mut p, "Details");
    p.press("Enter", 13, 0);
    p.wait_in_frame(
        "the second page",
        "document.querySelector('#bicraft_words h1').textContent.endsWith('Details')",
        SOON,
    );
    out(&mut p, 0, "after");
    // and back through it
    out(&mut p, 8, "before");
}

/// Tab (`modifiers` 0) or Shift+Tab (8) until the focus is on the site's own button `id`.
fn out(p: &mut Page, modifiers: u32, id: &str) {
    let mut heard = Vec::new();
    for _ in 0..20 {
        p.press("Tab", 9, modifiers);
        if p.eval("document.activeElement.id") == json!(id) {
            return;
        }
        heard.push(on(p));
    }
    panic!("the keyboard is held in the frame: {heard:?}");
}

/// The workspace's pod, as the cluster would run it: `bicraft-cli serve` with the arguments and the
/// variables of the Deployment the controller wrote, started and stopped with its replicas.
fn cluster(set: &Setup, kube: Arc<bicraft_controller::FakeKube>, listen: String, stop: Arc<AtomicBool>) {
    use bicraft_controller::Resource::Deployment;
    let (root, secret) = (set.path("root"), set.path("embed.secret"));
    std::thread::spawn(move || {
        let mut pod: Option<Kill> = None;
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
            let Some(d) = kube.object(Deployment, "bws-sales") else {
                continue;
            };
            let wanted = d.pointer("/spec/replicas").and_then(Value::as_u64) == Some(1);
            if wanted && pod.is_none() {
                let c = &d["spec"]["template"]["spec"]["containers"][0];
                let mut args: Vec<String> = c["args"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|a| a.as_str().unwrap().to_string())
                    .collect();
                for (flag, value) in [("--root", &root), ("--listen", &listen)] {
                    let at = args.iter().position(|a| a == flag).unwrap();
                    args[at + 1] = value.clone();
                }
                let mut run = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"));
                run.arg("serve").args(args);
                for e in c["env"].as_array().unwrap() {
                    let name = e["name"].as_str().unwrap();
                    if let Some(v) = e["value"].as_str()
                        && !matches!(name, "TMPDIR" | "BICRAFT_SPILL_DIR")
                    {
                        run.env(
                            name,
                            if name == "BICRAFT_EMBED_SECRET_FILE" {
                                &secret
                            } else {
                                v
                            },
                        );
                    }
                }
                let child = run.stdin(Stdio::null()).stdout(Stdio::null()).spawn().unwrap();
                pod = Some(Kill(child));
                kube.set_status(Deployment, "bws-sales", json!({"readyReplicas": 1}));
            } else if !wanted && pod.is_some() {
                pod = None;
                kube.set_status(Deployment, "bws-sales", json!({"readyReplicas": 0}));
            }
        }
    });
}

/// Behind the workspace controller's gateway: a frame on a workspace that sleeps says so, wakes it
/// with its token and shows the report; the workspace stopped under it wakes again for it.
#[test]
#[ignore = "needs Chromium and the embedded browser app: BICRAFT_CHROMIUM (module docs)"]
fn a_frame_wakes_a_workspace_that_sleeps() {
    use bicraft_auth::acl::{Access, Acl, Grant};
    use bicraft_auth::{AuthConfig, Authenticator, embed::EmbedKey};
    use bicraft_controller::kube::Kube;
    use bicraft_controller::{Config, Controller, FakeKube, Gateway, GatewayConfig, Resource, Upstream};
    let Some(exe) = chromium_exe() else { return };
    let set = Setup::new("embed-asleep");
    let site = Site::start();
    let at = format!("127.0.0.1:{}", free_port());
    let config = json!({
        "image": "i", "namespace": "bi", "defaultClass": "s", "publicUrl": format!("http://{at}"),
        "classes": {"s": {"memoryLimitMiB": 1024, "cpu": 1, "spillSize": "1Gi", "volumeSize": "1Gi", "maxVolumeSize": "1Gi"}},
        "pod": {"embedOrigins": [site.origin], "embedSecret": {"name": "embed", "key": "secret"}},
    });
    let mut cfg = Config::from_json(&config.to_string()).unwrap();
    cfg.wake_timeout_seconds = 60;
    let kube = Arc::new(FakeKube::new());
    let object = json!({"metadata": {"name": "sales"}, "spec": {}});
    kube.create(Resource::Workspace, &object).unwrap();
    let ctl = Controller::new(cfg, kube.clone(), vec!["127.0.0.1/32".into()]);
    ctl.reconcile_all(Instant::now(), 0).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let pod = format!("127.0.0.1:{}", free_port());
    cluster(&set, kube, pod.clone(), stop.clone());
    let (c, s) = (ctl.clone(), stop.clone());
    std::thread::spawn(move || c.run(Duration::from_secs(1), &s));

    let mut auth = AuthConfig::default();
    let entry = tokens::entry_json("portal", &tokens::hash_token(&set.owner).unwrap(), &[], &[]);
    auth.add_tokens(tokens::parse(&json!([entry])).unwrap()).unwrap();
    auth.acl
        .grants
        .push(Grant::parse_text_as("token:portal=sales", Access::Owner).unwrap());
    auth.embed_key = Some(EmbedKey::new(SECRET.as_bytes()).unwrap());
    let upstream: Upstream = Arc::new(move |_: &str| pod.clone());
    let auth = Arc::new(Authenticator::new(auth).unwrap());
    let mut config = GatewayConfig::new(auth, Acl::default(), upstream);
    config.hosts = vec![at.clone()];
    let _gateway = Gateway::start(at.parse().unwrap(), ctl.clone(), config).unwrap();

    // the token is made with the secret alone: asking the workspace for it would wake it
    let secret = set.path("embed.secret");
    *site.back.lock().unwrap() = Box::new(move || {
        let out = Command::new(env!("CARGO_BIN_EXE_bicraft-cli"))
            .args(["serve", "token", "embed", "--workspace", "sales", "--file", FILE])
            .args(["--role", "East", "--secret-file", &secret])
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        json!({"token": String::from_utf8(out.stdout).unwrap().trim(), "expires_in": 3600})
    });
    site.guide_page(&at, "?tabs=1");
    assert!(!ctl.workspace("sales").unwrap().awake);
    let (_browser, mut p) = look(&exe, &set.tmp, "profile", &site);
    p.wait_in_frame(
        "the page that waits",
        "document.body.textContent.includes('Opening the report')",
        START,
    );
    p.wait_in_frame("the report", &says("Overview"), START);
    total(&mut p, "150");
    using(&mut p, "Pears");
    total(&mut p, "50");

    using(&mut p, "Details");
    let details = "document.querySelector('#bicraft_words h1').textContent.endsWith('Details')";
    p.wait_in_frame("the second page", details, SOON);

    // the pod stopped under the frame: its next try wakes another, which knows nothing of the
    // frame's view, and the report comes back by itself on the page it showed
    p.in_frame("window.ended = false; new MutationObserver(() => { ended ||= document.body.textContent.includes('has ended') }).observe(document.body, {subtree: true, childList: true, characterData: true})");
    let before = p.log.len();
    // another view, then the page asked of it
    let back = |p: &Page| {
        let mut asked = p.log[before..].iter();
        asked.any(|l| l.contains("/api/session")) && asked.any(|l| l.contains("/api/interact"))
    };
    ctl.set_awake("sales", false).unwrap();
    let start = Instant::now();
    while !back(&p) {
        assert!(start.elapsed() < START, "the frame never opened another view");
        p.listen(Duration::from_millis(200));
    }
    p.listen(Duration::from_secs(1));
    p.wait_in_frame("the same page", details, SOON);
    using(&mut p, "Overview");
    total(&mut p, "150");
    using(&mut p, "Apples");
    total(&mut p, "100");
    assert_eq!(p.in_frame("ended"), false);
    stop.store(true, Ordering::SeqCst);
}
