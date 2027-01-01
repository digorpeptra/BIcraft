//! A report embedded in another site, from end to end (docs/dev/embedding.md): the guide's own page on
//! another host, whose small server asks BIcraft for the tokens, in each browser, over
//! `bicraft-cli serve` alone, over two replicas and behind the workspace controller's gateway.
//! Synthetic reports, made here. The pages are read, and the keys pressed, through the browser's own
//! protocol ([`Page`]).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bicraft_auth::tokens;
use serde_json::{Value, json};

use super::{Browser, CTRL, Kill, Page, SHIFT, TempDir, Which, driven, free_port, shots_dir, spawn};

const GUIDE: &str = include_str!("../../../../docs/server/embedding.md");
/// The server the guide's examples name.
const GUIDE_SERVER: &str = "https://bi.example.com";
pub const FILE: &str = "reports/sales.pbip";
pub const SECRET: &str = "the embedding tests' secret, long enough to sign tokens";
/// The app starting on a CPU that also draws its WebGL.
pub const START: Duration = Duration::from_secs(120);
pub const SOON: Duration = Duration::from_secs(30);

/// One request over a socket: the status, the head and the body.
pub fn http(at: &str, method: &str, path: &str, headers: &str, body: &str) -> (u16, String, String) {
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
pub struct Setup {
    pub tmp: TempDir,
    pub owner: String,
}

impl Setup {
    pub fn new(name: &str) -> Setup {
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
    pub fn serve(&self, site: &str, more: &[&str]) -> Option<(Kill, String)> {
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
pub fn ask_token(at: &str, bearer: &str, body: &Value) -> (u16, Value) {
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
pub struct Site {
    pub origin: String,
    page: Arc<Mutex<String>>,
    /// Asked for a token, as many times.
    asked: Arc<Mutex<Vec<Value>>>,
    back: Arc<Mutex<Box<dyn Fn() -> Value + Send>>>,
}

impl Site {
    pub fn start() -> Site {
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
    pub fn guide_page(&self, server: &str, query: &str) {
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
    pub fn asks(&self, at: &str, owner: &str, body: Value) {
        let (at, owner) = (at.to_string(), owner.to_string());
        *self.back.lock().unwrap() = Box::new(move || {
            let (status, answer) = ask_token(&at, &owner, &body);
            assert_eq!(status, 200, "{answer}");
            answer
        });
    }

    pub fn token(&self, n: usize) -> Value {
        self.asked.lock().unwrap()[n].clone()
    }

    /// How many tokens the page asked for.
    pub fn asked(&self) -> usize {
        self.asked.lock().unwrap().len()
    }
}

/// The browser on the site's page.
pub fn look(browser: &Browser, tmp: &TempDir, name: &str, site: &Site) -> Box<dyn Page> {
    browser.open(&tmp.join(name), &site.origin)
}

/// What the frame's report says in words.
const WORDS: &str = "document.getElementById('bicraft_words').textContent";
/// Whether the frame's words hold `text`.
pub fn says(text: &str) -> String {
    format!("{WORDS}.includes({})", json!(text))
}

/// The value the card shows, in words.
fn total(p: &mut dyn Page, value: &str) {
    let card = format!(
        "[...document.querySelectorAll('#bicraft_words section')].some(s => \
         s.querySelector('h2').textContent.includes('Card') && [...s.querySelectorAll('td')].some(c => c.textContent === {}))",
        json!(value)
    );
    p.wait_in_frame(&format!("the card at {value}"), &card, SOON);
}

/// Uses the control of the words named `name`, as a screen reader does.
pub fn using(p: &mut dyn Page, name: &str) {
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
pub fn the_guides_page_embeds_a_report(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("embed-guide");
    let site = Site::start();
    let Some((_server, at)) = set.serve(&site.origin, &[]) else {
        return;
    };
    site.guide_page(&at, "?page=Overview&tabs=1");
    // the shortest life the page renews before its end: it waits at least a minute
    let ask = json!({"file": FILE, "ttl_secs": 75, "model_roles": ["East"], "user": "ana@example.com"});
    site.asks(&at, &set.owner, ask);
    let mut p = look(&browser, &set.tmp, "profile", &site);
    let shots = shots_dir(&set.tmp, "embed-guide");

    p.wait_in_frame("the report in words", &says("Overview"), START);
    let started = Instant::now();
    total(&mut *p, "150");
    p.picture(&shots.join("1-report.png"));
    let words = p.in_frame(WORDS).as_str().unwrap().to_string();
    assert!(words.contains("Pears") && !words.contains("Plums"), "{words}");
    let href =
        p.in_frame("location.href + document.cookie + JSON.stringify({...sessionStorage, ...localStorage})");
    assert!(!href.as_str().unwrap().contains("bce_"), "{href}");

    using(&mut *p, "Pears");
    total(&mut *p, "50");
    using(&mut *p, "Details");
    p.wait_in_frame(
        "the second page",
        "document.querySelector('#bicraft_words h1').textContent.endsWith('Details')",
        SOON,
    );
    p.picture(&shots.join("2-page.png"));
    using(&mut *p, "Overview");
    total(&mut *p, "50");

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
    total(&mut *p, "50");
    using(&mut *p, "Pears");
    total(&mut *p, "150");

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
    site_eval(
        &mut *p,
        "fresh().then((t) => frame.contentWindow.postMessage({ type: 'bicraft-embed-token', token: t.token }, server))",
    );
    total(&mut *p, "150");
}

/// A site the server does not name shows nothing of the report, and its own page is told nothing.
pub fn a_site_that_is_not_allowed_shows_nothing(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("embed-stranger");
    let site = Site::start();
    let Some((_server, at)) = set.serve("https://intranet.example.com", &[]) else {
        return;
    };
    site.guide_page(&at, "?tabs=0");
    {
        let mut page = site.page.lock().unwrap();
        *page = page.replace(
            "<iframe",
            "<script>heard = []; addEventListener('message', (e) => heard.push(e.data))</script>\
             <iframe onload=\"loaded = true\"",
        );
    }
    site.asks(&at, &set.owner, json!({"file": FILE}));
    let mut p = look(&browser, &set.tmp, "profile", &site);
    let start = Instant::now();
    // the frame ended loading, on what the browser shows in the report's place
    while p.eval("Boolean(window.loaded)") != true
        || p.log()
            .is_some_and(|l| !l.iter().any(|l| l.contains("frame-ancestors")))
    {
        assert!(start.elapsed() < SOON, "the browser refused no framing");
        p.listen(Duration::from_millis(200));
    }
    p.listen(Duration::from_secs(2));
    let shown = p.in_frame("Boolean(document.getElementById('bicraft_canvas'))");
    assert_ne!(shown, true);
    site_eval(
        &mut *p,
        "frame.contentWindow.postMessage({ type: 'bicraft-embed-token', token: 'bce_x.y' }, '*')",
    );
    p.listen(Duration::from_secs(1));
    assert_eq!(p.eval("heard.length"), 0);
}

/// Two readers held to different roles, each on a replica of its own: each sees its rows, and an
/// owner who revokes a token at one replica ends the frame on the other.
pub fn two_replicas_show_each_reader_its_rows(which: Which) {
    let Some(browser) = driven(which) else { return };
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
    let mut e = look(&browser, &set.tmp, "east", &east);
    let mut w = look(&browser, &set.tmp, "west", &west);
    e.wait_in_frame("the East report", &says("Overview"), START);
    w.wait_in_frame("the West report", &says("Overview"), START);
    total(&mut *e, "150");
    total(&mut *w, "12");
    using(&mut *e, "Apples");
    total(&mut *e, "100");
    total(&mut *w, "12");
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
    total(&mut *e, "100");
}

/// The title the chart of [`write_report`] gets by itself in language `tag`, by the engine's phrases.
fn chart_title(tag: &str) -> String {
    let mut s = bicraft_engine::Session::new();
    s.ui_language = bicraft_engine::UiLanguage::parse(tag).unwrap();
    let by = s.snapshot()["ui"]["strings"]["title_by"].clone();
    let by = by.as_str().unwrap();
    by.replace("{v}", "Total").replace("{c}", "Product")
}

/// One report on one server, read side by side by a French and a Japanese reader, whose sites give their
/// languages, and by one whose site gives none, whose browser decides: each reads the visuals' words and
/// the page's in one language, and a token renewed in another language turns the open frame to it.
pub fn two_readers_in_two_languages_read_one_report(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("embed-languages");
    let (fr, ja) = (Site::start(), Site::start());
    let more = ["--embed-origin", &ja.origin, "--lang", "es"];
    let Some((_server, at)) = set.serve(&fr.origin, &more) else {
        return;
    };
    for (site, tag) in [(&fr, "fr-FR"), (&ja, "ja-JP")] {
        site.guide_page(&at, "?page=Overview&tabs=1");
        site.asks(&at, &set.owner, json!({"file": FILE, "lang": tag}));
    }
    let mut f = look(&browser, &set.tmp, "french", &fr);
    let mut j = look(&browser, &set.tmp, "japanese", &ja);
    let shots = shots_dir(&set.tmp, "embed-languages");
    f.wait_in_frame("the French title", &says(&chart_title("fr")), START);
    j.wait_in_frame("the Japanese title", &says(&chart_title("ja")), START);
    // the page's own words (its phrases other than French come in a file of their own, after the report)
    let in_words_of = |tag: &str| format!("document.getElementById('bicraft_words').lang === '{tag}'");
    for (p, name, tag) in [(&mut f, "french.png", "fr"), (&mut j, "japanese.png", "ja")] {
        p.wait_in_frame("the total", &says("162"), SOON);
        p.wait_in_frame("the page's language", &in_words_of(tag), SOON);
        p.picture(&shots.join(name));
    }
    let (f_words, j_words) = (f.in_frame(WORDS).to_string(), j.in_frame(WORDS).to_string());
    for other in ["ja", "en", "es"] {
        assert!(!f_words.contains(&chart_title(other)), "{other}: {f_words}");
    }
    for other in ["fr", "en", "es"] {
        assert!(!j_words.contains(&chart_title(other)), "{other}: {j_words}");
    }

    // the French reader's site turns to German: the same frame, its slicer as it was
    using(&mut *f, "Apples");
    f.wait_in_frame("the slicer", &says("105"), SOON);
    let (_, renewed) = ask_token(&at, &set.owner, &json!({"file": FILE, "lang": "de-DE"}));
    let message = json!({"type": "bicraft-embed-token", "token": renewed["token"]});
    site_eval(
        &mut *f,
        &format!(
            "document.querySelector('iframe').contentWindow.postMessage({message}, {})",
            json!(format!("http://{at}"))
        ),
    );
    f.wait_in_frame("the German title", &says(&chart_title("de")), SOON);
    f.wait_in_frame("the slicer kept", &says("105"), SOON);
    f.wait_in_frame("the page in German", &in_words_of("de"), SOON);
    assert!(j.in_frame(WORDS).to_string().contains(&chart_title("ja")));
}

/// The simple page and the app of one server, each opened in the language of its address, beside the
/// simple page of a browser in English.
pub fn the_pages_of_a_server_speak_their_readers_language(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("serve-languages");
    let listen = format!("127.0.0.1:{}", free_port());
    let root = set.path("root");
    let args = [
        "serve",
        "--root",
        &root,
        "--listen",
        &listen,
        "--drain-on-stdin-close",
    ];
    let Some(_server) = spawn(&args, &listen) else {
        return;
    };
    let open = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "run_command", "arguments": {"command": "file.open", "params": {"path": FILE}}, "_meta": {
            "io.modelcontextprotocol/protocolVersion": bicraft_mcp::http::HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}});
    let headers = "Content-Type: application/json\r\nAccept: application/json\r\n\
                   MCP-Protocol-Version: 2026-07-28\r\nMcp-Method: tools/call\r\nMcp-Name: run_command\r\n";
    let (status, _, text) = http(&listen, "POST", "/w/sales/mcp", headers, &open.to_string());
    assert_eq!(status, 200, "{text}");
    let shots = shots_dir(&set.tmp, "serve-languages");
    for (name, page, tag) in [
        ("simple-fr", "?ui=html&lang=fr", "fr"),
        ("simple-ja", "?ui=html&lang=ja-JP", "ja"),
        ("simple-browser", "?ui=html", "en"),
        ("app-ja", "app/?embed=1&lang=ja", "ja"),
    ] {
        let url = format!("http://{listen}/w/sales/view/{page}");
        let mut p = browser.open(&set.tmp.join(name), &url);
        // (a title too long for one line goes to a second where its categories start)
        let title = chart_title(tag);
        let end = title.strip_prefix("Total ").unwrap_or(&title);
        p.until(&format!(
            "document.body?.textContent.includes({}) === true",
            json!(end)
        ));
        p.picture(&shots.join(format!("{name}.png")));
    }
}

/// A frame allowed to export: its page as a PDF under its role, and a print; one that is not has
/// neither, and nothing is offered.
pub fn a_frame_exports_what_its_token_allows(which: Which) {
    let Some(browser) = driven(which) else { return };
    let set = Setup::new("embed-export");
    let site = Site::start();
    let Some((_server, at)) = set.serve(&site.origin, &[]) else {
        return;
    };
    let shots = shots_dir(&set.tmp, "embed-export");
    let files = set.tmp.join("profile").join("downloads");
    site.guide_page(&at, "?tabs=0");
    site.asks(
        &at,
        &set.owner,
        json!({"file": FILE, "model_roles": ["East"], "export": ["pdf"]}),
    );
    let mut p = look(&browser, &set.tmp, "profile", &site);
    p.wait_in_frame("the report", &says("Overview"), START);
    total(&mut *p, "150");
    p.picture(&shots.join("1-allowed.png"));
    site_eval(&mut *p, "frame.focus()");
    reach(&mut *p, "Export to PDF");
    press(&mut *p, "Enter", 13, 0);
    // the PDF the browser saves, taken away: another of its name may come
    let saved = |p: &mut dyn Page| {
        let start = Instant::now();
        loop {
            for f in std::fs::read_dir(&files).unwrap().flatten() {
                // a browser may take the name before it writes the file
                let is_pdf = f.path().extension().is_some_and(|x| x == "pdf");
                let bytes = std::fs::read(f.path()).unwrap_or_default();
                if is_pdf && !bytes.is_empty() {
                    std::fs::remove_file(f.path()).unwrap();
                    return bytes;
                }
            }
            assert!(start.elapsed() < SOON, "no PDF was saved");
            p.listen(Duration::from_millis(200));
        }
    };
    let pdf = saved(&mut *p);
    assert!(pdf.starts_with(b"%PDF-"), "{} bytes", pdf.len());
    p.wait_in_frame("what became of the PDF", &says("Downloaded: "), SOON);
    // Firefox shows a PDF it saved in a tab of its own
    p.listen(Duration::from_secs(1));
    p.close_others();
    // Print hands the browser a PDF in a frame of its own. The report's page tells of it: a headless
    // browser that prints may answer nothing more in the frame
    p.in_frame(
        "new MutationObserver(() => { const f = document.getElementById('bicraft-print-frame'); \
         if (f) parent.postMessage({printing: f.src}, '*') }).observe(document.body, {childList: true})",
    );
    site_eval(
        &mut *p,
        "(window.printing = '', addEventListener('message', (e) => printing ||= e.data.printing || ''), 0)",
    );
    reach(&mut *p, "Print");
    p.press("Enter", 13, 0);
    p.until("printing.startsWith('blob:')");
    if which == Which::WebKit && cfg!(target_os = "linux") {
        // WebKit refuses the page's own PDF its frame: it is saved for the reader to print
        assert!(saved(&mut *p).starts_with(b"%PDF-"));
    }
    // (a headless Chromium that prints answers nothing more in the frame)
    let printed = if which == Which::WebKit && cfg!(target_os = "linux") {
        "Downloaded: "
    } else {
        "print dialog: "
    };
    if which != Which::Chromium {
        p.wait_in_frame("what became of the print", &says(printed), SOON);
    }
    p.listen(Duration::from_secs(2));
    let refused = p.log().unwrap_or_default().iter();
    assert_eq!(
        refused.filter(|l| l.contains("Framing 'blob:")).count(),
        0,
        "{:?}",
        p.log()
    );

    site.asks(&at, &set.owner, json!({"file": FILE, "model_roles": ["East"]}));
    let mut p = look(&browser, &set.tmp, "profile-2", &site);
    p.wait_in_frame("the report again", &says("Overview"), START);
    p.picture(&shots.join("3-not-allowed.png"));
    site_eval(&mut *p, "frame.focus()");
    let heard = tabs(&mut *p, 12);
    assert!(!heard.iter().any(|h| h.contains("PDF")), "{heard:?}");
}

/// A server that has no room for one more view: the frame says so, and shows the report once there is.
pub fn a_frame_waits_for_room_on_the_server(which: Which) {
    let Some(browser) = driven(which) else { return };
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
    let mut p = look(&browser, &set.tmp, "profile", &site);
    p.wait_in_frame("the reason", &says("too many open files"), START);
    p.picture(&shots_dir(&set.tmp, "embed-room").join("1-full.png"));
    let headers = format!("{bearer}X-Bicraft-Token: {}\r\n", view["token"].as_str().unwrap());
    let close = format!("/w/sales/view/api/close?v={}", view["view"].as_str().unwrap());
    assert_eq!(http(&at, "POST", &close, &headers, "").0, 200);
    p.wait_in_frame("the report", &says("Overview"), SOON);
    total(&mut *p, "162");
}

/// Presses a key and leaves the frame the time to take it, as a hand does.
pub fn press(p: &mut dyn Page, key: &str, code: u32, modifiers: u8) {
    p.press(key, code, modifiers);
    p.listen(Duration::from_millis(250));
}

/// The value of an expression in the site's own page, which sees what that page's script declares (a
/// driver's script does not in every browser).
pub fn site_eval(p: &mut dyn Page, script: &str) -> Value {
    p.eval(&format!("window.eval({})", json!(script)))
}

/// What the keyboard's focus is said to be on, in the frame.
pub fn on(p: &mut dyn Page) -> String {
    p.in_frame("document.getElementById('bicraft_words_focus').textContent")
        .as_str()
        .unwrap_or_default()
        .to_string()
}

/// What is said at each of `n` presses of Tab.
fn tabs(p: &mut dyn Page, n: usize) -> Vec<String> {
    (0..n)
        .map(|_| {
            press(p, "Tab", 9, 0);
            on(p)
        })
        .collect()
}

/// Presses a key that moves the focus, and gives what it is said to be on then. A machine under load
/// says it later than the press takes; two stops may say the same.
pub fn moved(p: &mut dyn Page, key: &str, code: u32, modifiers: u8) -> String {
    let before = on(p);
    press(p, key, code, modifiers);
    let start = Instant::now();
    while on(p) == before && start.elapsed() < Duration::from_millis(1500) {
        p.listen(Duration::from_millis(100));
    }
    on(p)
}

/// Tab until the focus is on `name`.
pub fn reach(p: &mut dyn Page, name: &str) {
    let mut heard = Vec::new();
    for _ in 0..40 {
        heard.push(moved(p, "Tab", 9, 0));
        if heard.last().is_some_and(|h| h.contains(name)) {
            return;
        }
    }
    panic!("Tab never reached {name}: {heard:?}");
}

/// The keyboard alone: from the host page into the frame, to the slicer, an item picked, and out of
/// the frame again on the other side; and what the frame's accessibility tree says.
pub fn a_frame_is_worked_by_keyboard_alone(which: Which) {
    let Some(browser) = driven(which) else { return };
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
    let mut p = look(&browser, &set.tmp, "profile", &site);
    let shots = shots_dir(&set.tmp, "embed-keyboard");
    p.wait_in_frame("the report", &says("Overview"), START);
    total(&mut *p, "162");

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
    reach(&mut *p, "Product, Slicer");
    p.picture(&shots.join("1-slicer.png"));
    press(&mut *p, "ArrowRight", 39, CTRL);
    press(&mut *p, " ", 32, 0);
    total(&mut *p, "105");
    p.picture(&shots.join("2-picked.png"));
    press(&mut *p, "Escape", 27, 0);
    // the page tabs, then out of the frame, on the other side of it
    reach(&mut *p, "Details");
    press(&mut *p, "Enter", 13, 0);
    p.wait_in_frame(
        "the second page",
        "document.querySelector('#bicraft_words h1').textContent.endsWith('Details')",
        SOON,
    );
    out(&mut *p, 0, "after");
    // and back through it
    out(&mut *p, SHIFT, "before");
}

/// Tab (`modifiers` 0) or Shift+Tab until the focus is on the site's own button `id`.
fn out(p: &mut dyn Page, modifiers: u8, id: &str) {
    let mut heard = Vec::new();
    for _ in 0..20 {
        press(p, "Tab", 9, modifiers);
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
pub fn a_frame_wakes_a_workspace_that_sleeps(which: Which) {
    use bicraft_auth::acl::{Access, Acl, Grant};
    use bicraft_auth::{AuthConfig, Authenticator, embed::EmbedKey};
    use bicraft_controller::kube::Kube;
    use bicraft_controller::{Config, Controller, FakeKube, Gateway, GatewayConfig, Resource, Upstream};
    let Some(browser) = driven(which) else { return };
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
    let mut p = look(&browser, &set.tmp, "profile", &site);
    p.wait_in_frame(
        "the page that waits",
        "document.body.textContent.includes('Opening the report')",
        START,
    );
    p.wait_in_frame("the report", &says("Overview"), START);
    total(&mut *p, "150");
    using(&mut *p, "Pears");
    total(&mut *p, "50");

    using(&mut *p, "Details");
    let details = "document.querySelector('#bicraft_words h1').textContent.endsWith('Details')";
    p.wait_in_frame("the second page", details, SOON);

    // the pod stopped under the frame: its next try wakes another, which knows nothing of the
    // frame's view, and the report comes back by itself on the page it showed
    p.in_frame("(window.ended = false, new MutationObserver(() => { ended ||= document.body.textContent.includes('has ended') }).observe(document.body, {subtree: true, childList: true, characterData: true}))");
    p.in_frame("performance.clearResourceTimings()");
    // another view, then the page asked of it
    let back = "(() => { const asked = performance.getEntriesByType('resource').map(e => e.name); \
                const view = asked.findIndex(a => a.includes('/api/session')); \
                return view >= 0 && asked.slice(view).some(a => a.includes('/api/interact')); })()";
    ctl.set_awake("sales", false).unwrap();
    let start = Instant::now();
    while p.in_frame(back) != true {
        assert!(start.elapsed() < START, "the frame never opened another view");
        p.listen(Duration::from_millis(200));
    }
    p.listen(Duration::from_secs(1));
    p.wait_in_frame("the same page", details, SOON);
    // with what its reader had picked, one thing after the other
    using(&mut *p, "Overview");
    total(&mut *p, "50");
    using(&mut *p, "Apples");
    total(&mut *p, "150");
    using(&mut *p, "Pears");
    total(&mut *p, "100");
    assert_eq!(p.in_frame("ended"), false);
    stop.store(true, Ordering::SeqCst);
}
