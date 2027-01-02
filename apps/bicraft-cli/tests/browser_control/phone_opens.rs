//! The first page on a phone (docs/dev/browser-app.md, "The first page on a phone"): the picture a server draws for its
//! reader stands where the app then draws the page, a finger that scrolls or touches it meanwhile is not lost,
//! and each reader's picture has their own figures. The app is held back until the test lets it go, so that
//! each moment is looked at whatever the machine's speed.

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::embedding::{SECRET, START, ask_token, http};
use super::{Page, TempDir, Which, cdp, driven, free_port, shots_dir, spawn};

const PHONE: (f64, f64) = (390.0, 844.0);
/// Room of the bar over the page and of the one under it (`crates/ui/src/phone.rs`, `phone_foot.rs`).
const BAR: f64 = 48.0;
/// The band that says roles are applied, two lines: written by the browser, then by the app.
const BAND: f64 = 46.0;
const FOOT: f64 = 58.0;
/// Chromium says a wrong size for the canvas under an emulated density: the app then works it out, as in Safari,
/// which says none. Holds the app's module until `letGo()`, once it is there.
const HELD: &str = "(() => { delete ResizeObserverEntry.prototype.devicePixelContentBoxSize; \
     const start = WebAssembly.instantiateStreaming; let go; \
     const gate = new Promise((ok) => { go = ok; }); window.letGo = () => go(true); \
     WebAssembly.instantiateStreaming = async (...a) => { const m = await start.apply(WebAssembly, a); await gate; return m; }; })()";
const SHOWN: &str = "document.querySelector('#bicraft_first img')?.naturalWidth > 0";
const APPS: &str = "!document.getElementById('bicraft_first') && !document.getElementById('bicraft_loading') \
     && !!document.querySelector('#bicraft_words_report h1') && !document.querySelector('#bicraft_words_report[aria-busy]')";

/// Sales by region and shop, a role for each region, on a page longer than a phone.
fn write_report(root: &Path) {
    let rows: Vec<String> = (0..12)
        .map(|i| {
            format!(
                r#"{{"{}", "Shop {i:02}", {}}}"#,
                ["East", "West"][i % 2],
                100 + i * i
            )
        })
        .collect();
    let rows = format!(
        r##"#table({{"Region", "Shop", "Amount"}}, {{{}}})"##,
        rows.join(", ")
    );
    let mut s = bicraft_engine::Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Shops"}));
    run(
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, ty) in [("Region", "string"), ("Shop", "string"), ("Amount", "int64")] {
        run(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    run(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    for region in ["East", "West"] {
        run("role.add", json!({"name": region}));
        let only = format!("[Region] = \"{region}\"");
        run(
            "role.set_filter",
            json!({"role": region, "table": "Sales", "filter_expression": only}),
        );
    }
    run("report.new", json!({}));
    for (kind, x, y, w, h, fields) in [
        ("card", 40, 20, 300, 140, vec![("Values", "[Total]")]),
        ("slicer", 800, 20, 300, 300, vec![("Values", "Sales[Shop]")]),
        (
            "clusteredBarChart",
            40,
            180,
            700,
            250,
            vec![("Category", "Sales[Shop]"), ("Y", "[Total]")],
        ),
        (
            "tableEx",
            40,
            440,
            700,
            260,
            vec![("Values", "Sales[Shop]"), ("Values", "[Total]")],
        ),
    ] {
        let fields: Vec<Value> = fields
            .iter()
            .map(|(role, field)| json!({"role": role, "field": field}))
            .collect();
        run(
            "visual.add",
            json!({"page": "Page 1", "visual_type": kind, "x": x, "y": y, "width": w, "height": h, "fields": fields}),
        );
    }
    let file = root.join("sales").join("shops.pbip");
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    run("file.save_as", json!({"path": file}));
}

fn until(p: &mut cdp::Tab, what: &str, script: &str) {
    let start = Instant::now();
    while p.eval(script) != true {
        assert!(start.elapsed() < START, "{what}: never\n{:#?}", p.log());
        p.listen(Duration::from_millis(100));
    }
}

/// How much of the page's own room two pictures of the screen differ by: the share of the pixels another
/// colour by more than an eye passes over, one row of the screen up or down let through (a half pixel rounded).
fn differ(p: &mut cdp::Tab, a: &str, b: &str, screen: (f64, f64), foot: f64) -> f64 {
    let script = format!(
        "(async () => {{ let rows = 1; const read = async (t) => {{ const i = new Image(); i.src = 'data:image/png;base64,' + t; await i.decode(); \
         const c = document.createElement('canvas'); c.width = i.width; c.height = i.height; const g = c.getContext('2d'); g.drawImage(i, 0, 0); \
         const k = i.width / {w}; rows = Math.floor(({h} - {BAR} - {BAND} - {foot}) * k); return g.getImageData(0, Math.ceil(({BAR} + {BAND}) * k), i.width, Math.floor(({h} - {BAR} - {BAND} - {foot}) * k)).data; }}; \
         const [a, b] = [await read('{a}'), await read('{b}')]; const row = a.length / rows; let least = 1; \
         for (const by of [-row, 0, row]) {{ let n = 0; \
         for (let i = row; i < a.length - row; i += 4) {{ const j = i + by; \
         if (Math.max(Math.abs(a[i] - b[j]), Math.abs(a[i + 1] - b[j + 1]), Math.abs(a[i + 2] - b[j + 2])) > 48) n++; }} \
         least = Math.min(least, 4 * n / a.length); }} return least; }})()",
        w = screen.0,
        h = screen.1,
    );
    p.eval(&script).as_f64().unwrap()
}

/// See the module docs.
pub fn a_phone_reads_the_page_before_the_app_is_there(which: Which) {
    let Some(browser) = driven(which) else { return };
    let tmp = TempDir::new("browser-phone-opens");
    write_report(&tmp.join("root"));
    std::fs::write(tmp.join("embed.secret"), SECRET).unwrap();
    let mut entries = Vec::new();
    let mut token = |name: &str| {
        let t = bicraft_auth::tokens::generate().unwrap();
        let hash = bicraft_auth::tokens::hash_token(&t).unwrap();
        entries.push(bicraft_auth::tokens::entry_json(name, &hash, &[], &[]));
        t
    };
    let (east, west, owner) = (token("east"), token("west"), token("owner"));
    std::fs::write(tmp.join("tokens.json"), json!(entries).to_string()).unwrap();
    let path = |name: &str| tmp.join(name).to_string_lossy().into_owned();
    let listen = format!("127.0.0.1:{}", free_port());
    let site = format!("http://{listen}");
    let args = [
        "serve",
        "--root",
        &path("root"),
        "--listen",
        &listen,
        "--api-tokens",
        &path("tokens.json"),
        "--reader-grant",
        "token:east=sales:East",
        "--reader-grant",
        "token:west=sales:West",
        "--owner-grant",
        "token:owner=sales",
        "--embed-origin",
        &site,
        "--embed-secret-file",
        &path("embed.secret"),
        "--drain-on-stdin-close",
    ];
    let Some(_server) = spawn(&args, &listen) else {
        return;
    };
    // the readers of a workspace see the file its owner opened
    let open = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
        "name": "run_command", "arguments": {"command": "file.open", "params": {"path": "shops.pbip"}}, "_meta": {
            "io.modelcontextprotocol/protocolVersion": bicraft_mcp::http::HTTP_PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientCapabilities": {}}}});
    let headers = format!(
        "Content-Type: application/json\r\nAccept: application/json\r\nMCP-Protocol-Version: {}\r\n\
         Mcp-Method: tools/call\r\nMcp-Name: run_command\r\nAuthorization: Bearer {owner}\r\n",
        bicraft_mcp::http::HTTP_PROTOCOL_VERSION
    );
    let (status, _, text) = http(&listen, "POST", "/w/sales/mcp", &headers, &open.to_string());
    assert_eq!(status, 200, "{text}");
    let shots = shots_dir(&tmp, "phone-opens");
    let mut figures = Vec::new();
    for (name, auth) in [("east", &east), ("west", &west)] {
        let mut page = browser.open(&tmp.join(name), "about:blank");
        let Some(p) = page.hand() else {
            eprintln!("note: no finger is driven in this browser; skipped");
            return;
        };
        p.as_a_phone(PHONE, 2.0, HELD);
        let bearer = format!("Authorization: Bearer {auth}\r\n");
        let (status, _, body) = http(&listen, "POST", "/w/sales/view/login", &bearer, "");
        assert_eq!(status, 200, "{body}");
        let login: Value = serde_json::from_str(&body).unwrap();
        p.go(login["url"].as_str().unwrap());

        // the page is there to be read and scrolled while the app is not
        until(p, "the picture", SHOWN);
        assert_eq!(
            p.eval("!!document.querySelector('#bicraft_first .wait')"),
            true,
            "it says it is loading"
        );
        let words = p.eval("document.getElementById('bicraft_words_report').textContent");
        figures.push(words.as_str().unwrap().to_string());
        p.eval("document.querySelector('#bicraft_first .page').scrollTop = 120");
        let before = p.seen();
        p.picture(&shots.join(format!("{name}-1-picture.png")));
        p.eval("letGo()");
        until(p, "the app in its place", APPS);
        p.listen(Duration::from_secs(2));
        let after = p.seen();
        p.picture(&shots.join(format!("{name}-2-app.png")));
        let moved = differ(p, &before, &after, PHONE, FOOT);
        assert!(moved < 0.01, "{name}: {:.2} % of the page moved", moved * 100.0);

        // a touch on a visual of the picture opens it once the app is there
        p.eval("location.reload()");
        until(p, "the picture again", SHOWN);
        let at = (PHONE.0 / 2.0, PHONE.1 * 0.6);
        p.finger("touchStart", at);
        std::thread::sleep(Duration::from_millis(60));
        p.finger("touchEnd", at);
        until(
            p,
            "the touch felt",
            "!!document.querySelector('#bicraft_first .touch')",
        );
        let sent = |p: &cdp::Tab| {
            let log = p.log().unwrap_or_default();
            log.iter()
                .filter(|l| l.starts_with("\"POST\"") && l.contains("/api/interact"))
                .count()
        };
        let asked = sent(p);
        p.eval("letGo()");
        until(p, "the app in its place again", APPS);
        let start = Instant::now();
        while sent(p) == asked && start.elapsed() < Duration::from_secs(20) {
            p.listen(Duration::from_millis(100));
        }
        p.listen(Duration::from_secs(1));
        assert_eq!(sent(p) - asked, 1, "the touch acts once");
        p.picture(&shots.join(format!("{name}-3-touched.png")));
    }
    // held on its side, the phone shows the page whole, where the app then draws it
    let mut page = browser.open(&tmp.join("lying"), "about:blank");
    let Some(p) = page.hand() else { return };
    let lying = (PHONE.1, PHONE.0);
    p.as_a_phone(lying, 2.0, HELD);
    let bearer = format!("Authorization: Bearer {east}\r\n");
    let (status, _, body) = http(&listen, "POST", "/w/sales/view/login", &bearer, "");
    assert_eq!(status, 200, "{body}");
    let login: Value = serde_json::from_str(&body).unwrap();
    p.go(login["url"].as_str().unwrap());
    until(p, "the picture on its side", SHOWN);
    let before = p.seen();
    p.picture(&shots.join("lying-1-picture.png"));
    p.eval("letGo()");
    until(p, "the app on its side", APPS);
    p.listen(Duration::from_secs(2));
    let after = p.seen();
    p.picture(&shots.join("lying-2-app.png"));
    let moved = differ(p, &before, &after, lying, 0.0);
    assert!(
        moved < 0.01,
        "{:.2} % of the page on its side moved",
        moved * 100.0
    );

    // East: 100, 104, 116, 136, 164, 200; West: 101, 109, 125, 149, 181, 221
    let [east_words, west_words] = &figures[..] else {
        unreachable!()
    };
    assert!(east_words.contains("820") && !east_words.contains("886") && !east_words.contains("Shop 01"));
    assert!(west_words.contains("886") && !west_words.contains("820") && !west_words.contains("Shop 02"));

    // a frame: its token alone opens it, and the token leaves the address as before
    let (status, t) = ask_token(
        &listen,
        &owner,
        &json!({"file": "shops.pbip", "model_roles": ["East"]}),
    );
    assert_eq!(status, 200, "{t}");
    let mut page = browser.open(&tmp.join("frame"), "about:blank");
    let Some(p) = page.hand() else { return };
    p.as_a_phone(PHONE, 2.0, HELD);
    p.go(&format!(
        "{site}/w/sales/view/embed/#token={}",
        t["token"].as_str().unwrap()
    ));
    until(p, "the frame's picture", SHOWN);
    p.picture(&shots.join("frame-1-picture.png"));
    p.eval("letGo()");
    until(p, "the app in the frame", APPS);
    assert_eq!(p.eval("location.hash"), "");
    p.listen(Duration::from_secs(1));
    p.picture(&shots.join("frame-2-app.png"));
    let sessions = p
        .log()
        .unwrap_or_default()
        .iter()
        .filter(|l| l.contains("/api/session"))
        .count();
    assert_eq!(sessions, 1, "one view, the one the picture was drawn for");
}
