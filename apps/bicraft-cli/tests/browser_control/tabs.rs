//! What the documents of one page do that nobody looks at: a page behind another lets go of its event stream and
//! reads its document again when it is seen, a file in a tab behind is read again once somebody else saved it, and
//! a tab whose view a server lost, with its unsaved edits, opens the file again and offers them (G649); what its
//! person does meanwhile waits for the file, or says that it was not done (G1441).

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::editors::{APP, CUT, Line, OPENS_LATE, THERE, mcp, serve};
use super::embedding::http;
use super::{Page, TempDir, Which, driven, free_port};

/// Counts, in the page, the event streams of its documents that are open.
const COUNT: &str = "(() => {
  window.streams = 0; window.told = [];
  const Stream = window.EventSource;
  window.EventSource = class extends Stream {
    constructor(url, ...a) {
      super(url, ...a);
      if (/api\\/events/.test(url)) { this.there = true; window.streams++; window.told.push(Math.round(performance.now()) + ' opens ' + url.slice(-32)); }
    }
    close() { if (this.there) { this.there = false; window.streams--; window.told.push(Math.round(performance.now()) + ' closes ' + this.url.slice(-32)); } super.close(); }
  };
  return true;
})()";

/// The page is hidden behind another tab, or shown, as the browser tells it.
fn seen(page: &mut dyn Page, seen: bool) {
    let state = if seen { "visible" } else { "hidden" };
    page.eval(&format!(
        "Object.defineProperty(document, 'visibilityState', {{value: '{state}', configurable: true}}),
         document.dispatchEvent(new Event('visibilitychange')), true"
    ));
}

fn file(path: &std::path::Path) {
    let mut s = bicraft_engine::Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Own", "partition": {"source_type": "m", "expression": "#table({\"N\"}, {{1}})"}}),
        ),
        (
            "column.add",
            json!({"table": "Own", "name": "N", "data_type": "int64"}),
        ),
        ("report.new", json!({})),
        ("file.save_as", json!({"path": path})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// The page's requests, through the control channel.
struct Hand {
    at: String,
    token: String,
}

impl Hand {
    fn ask(&self, method: &str, params: &Value) -> Result<Value, String> {
        let headers = format!(
            "Content-Type: application/json\r\nX-Bicraft-Control: {}\r\n",
            self.token
        );
        let body = json!({"method": method, "params": params}).to_string();
        let (status, _, text) = http(&self.at, "POST", "/w/ws1/view/api/control", &headers, &body);
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{status} {e}: {text}"))?;
        match v["ok"] == true {
            true => Ok(v["result"].clone()),
            false => Err(v["error"].to_string()),
        }
    }

    /// Asks until it is done: the page may still be reading.
    fn does(&self, method: &str, params: Value) -> Value {
        let start = Instant::now();
        loop {
            match self.ask(method, &params) {
                Ok(v) => return v,
                Err(e) => assert!(
                    start.elapsed() < Duration::from_secs(90),
                    "{method} {params}: {e}"
                ),
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Waits until the window has nothing left to do.
    fn rests(&self) {
        self.does("ui.wait", json!({"timeout": 5000}));
    }

    /// The view of the document of file `name`.
    fn view(&self, name: &str) -> String {
        self.view_if_any(name)
            .unwrap_or_else(|| panic!("no document {name}"))
    }

    fn view_if_any(&self, name: &str) -> Option<String> {
        let headers = format!("X-Bicraft-Control: {}\r\n", self.token);
        let (_, _, text) = http(&self.at, "GET", "/w/ws1/view/api/control", &headers, "");
        let v: Value = serde_json::from_str(&text).unwrap();
        let pages = v
            .pointer("/result/pages")
            .unwrap_or(&v["pages"])
            .as_array()
            .unwrap()
            .clone();
        let mut docs = pages
            .iter()
            .flat_map(|p| p["docs"].as_array().cloned().unwrap_or_default());
        let doc = docs.find(|d| d.to_string().contains(name));
        Some(doc?["view"].as_str().unwrap().to_string())
    }
}

/// See the module docs.
pub fn documents_nobody_looks_at(which: Which) {
    let Some(exe) = driven(which) else {
        return;
    };
    let tmp = TempDir::new("browser-tabs");
    let root = tmp.path().join("root");
    for name in ["one.pbip", "two.pbip"] {
        file(&root.join("ws1").join(name));
    }
    let listen = format!("127.0.0.1:{}", free_port());
    let (ada, bob) = (Line::new(&listen, "ada"), Line::new(&listen, "bob"));
    let origins = [format!("http://{}", ada.at), format!("http://{}", bob.at)];
    let (control, recovery) = (tmp.path().join("control.json"), tmp.path().join("recovery"));
    let start = || serve(&root, &listen, &control, &recovery, &origins, &[]);
    let Some((server, token)) = start() else {
        return;
    };
    let mut page = exe.open(&tmp.path().join("profile"), &format!("{}{APP}", origins[0]));
    assert_eq!(page.eval(COUNT), true);
    let me = Hand {
        at: ada.at.clone(),
        token,
    };
    me.does("app.open", json!({"path": "one.pbip"}));
    me.rests();
    me.does("app.open", json!({"path": "two.pbip"}));
    me.rests();
    page.until("window.streams === 1");

    // left for another tab of the browser: no stream after a moment; seen again: one, and what is new
    seen(page.as_mut(), false);
    let since = Instant::now();
    while page.eval("window.streams === 0") != true {
        let told = page.eval("[document.visibilityState, performance.now(), ...window.told].join('\\n')");
        assert!(
            since.elapsed() < Duration::from_secs(30),
            "a stream is kept: {told}"
        );
        page.listen(Duration::from_millis(200));
    }
    page.listen(Duration::from_secs(1));
    let reads = |view: &str| {
        format!(
            "performance.getEntriesByType('resource').filter((r) => r.name.includes('api/state?v={view}')).length"
        )
    };
    let (one, two) = (me.view("one.pbip"), me.view("two.pbip"));
    let before = page.eval(&reads(&two)).as_u64().unwrap();
    seen(page.as_mut(), true);
    page.until(&format!("window.streams === 1 && {} > {before}", reads(&two)));

    // somebody else saves the file of the tab behind: it is read again there, no stream of its own
    let before = page.eval(&reads(&one)).as_u64().unwrap();
    let call = |view: &str, token: &str, command: &str, params: Value| {
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {
            "name": "run_command", "arguments": {"command": command, "params": params}, "_meta": {
                "io.modelcontextprotocol/protocolVersion": bicraft_mcp::http::HTTP_PROTOCOL_VERSION,
                "io.modelcontextprotocol/clientCapabilities": {}}}})
        .to_string();
        let headers = format!(
            "Content-Type: application/json\r\nAccept: application/json\r\nX-Bicraft-Token: {token}\r\n\
             MCP-Protocol-Version: {}\r\nMcp-Method: tools/call\r\nMcp-Name: run_command\r\n",
            bicraft_mcp::http::HTTP_PROTOCOL_VERSION
        );
        let (status, _, text) = http(
            &bob.at,
            "POST",
            &format!("/w/ws1/mcp/view/{view}"),
            &headers,
            &body,
        );
        assert!(
            status == 200 && text.contains("\"isError\":false"),
            "{command}: {status} {text}"
        );
    };
    let asked = json!({"file": "one.pbip"}).to_string();
    let json_type = "Content-Type: application/json\r\n";
    let (status, _, text) = http(&bob.at, "POST", "/w/ws1/view/api/session", json_type, &asked);
    assert_eq!(status, 200, "{text}");
    let theirs: Value = serde_json::from_str(&text).unwrap();
    let (view, key) = (
        theirs["view"].as_str().unwrap(),
        theirs["token"].as_str().unwrap(),
    );
    let measure = json!({"table": "Own", "name": "Theirs", "expression": "1"});
    call(view, key, "measure.add", measure);
    call(view, key, "file.save", json!({}));
    page.until(&format!("{} > {before} && window.streams === 1", reads(&one)));

    // the server ends with edits that are not saved, and another takes its place
    let mine = json!({"table": "Own", "name": "Mine", "expression": "2"});
    me.does("command", json!({"command": "measure.add", "params": mine}));
    me.rests();
    drop(server);
    page.listen(Duration::from_secs(1));
    let _server = start().expect("the server starts again");
    // (the window's own words are there for who asks for them)
    let asks = "document.querySelector('#bicraft_words_window button')?.click()";
    page.eval(asks);
    let words = "document.getElementById('bicraft_words').textContent";
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let said = page.eval(words).to_string();
        if said.contains("Recover unsaved changes") {
            break;
        }
        if Instant::now() > deadline {
            page.picture(&super::shots_dir(&tmp, "tabs").join("lost.png"));
            panic!("the edits are not offered: {said}");
        }
        page.listen(Duration::from_millis(300));
    }
}

/// Six windows of one server side by side, all of them seen: three of the app and three of the HTML page. A browser has
/// six connections to a server over HTTP/1.1: with a stream for each window none was left for a request, and every
/// window waited for ever. Now each learns what is new, and a request is answered.
pub fn six_windows_side_by_side(which: Which) {
    let Some(exe) = driven(which) else {
        return;
    };
    let tmp = TempDir::new("browser-six");
    let root = tmp.path().join("root");
    file(&root.join("ws1").join("one.pbip"));
    let listen = format!("127.0.0.1:{}", free_port());
    let line = Line::new(&listen, "ada");
    let at = format!("http://{}", line.at);
    let (control, recovery) = (tmp.path().join("control.json"), tmp.path().join("recovery"));
    let origins = std::slice::from_ref(&at);
    let Some((_server, _)) = serve(&root, &listen, &control, &recovery, origins, &[]) else {
        return;
    };
    let workspace = |command: &str, params: Value| {
        let args = json!({"command": command, "params": params});
        mcp(&listen, "ada", "run_command", args)
    };
    workspace("file.open", json!({"path": "one.pbip"}));
    let mut page = exe.open(&tmp.path().join("profile"), &format!("{at}{APP}"));
    let opened = page.eval(
        "(() => {
           const html = new URL('../?ui=html', location.href).href;
           const open = (u, i) => window.open(u, '_blank', `popup,width=420,height=320,left=${20 * i},top=${20 * i}`);
           window.all = [window, ...[location.href, location.href, html, html, html].map(open)];
           window.reads = () => window.all.map((w) => w.performance.getEntriesByType('resource')
             .filter((r) => r.name.includes('api/state') && r.responseEnd > 0).length);
           return window.all.every(Boolean);
         })()",
    );
    assert_eq!(opened, true, "the browser opened no window");
    page.until("window.reads().every((n) => n > 0)");
    // what each has read since it was opened, settled
    page.listen(Duration::from_secs(5));
    let held = "navigator.locks.query().then((q) => { window.held = q.held.filter((l) => l.name.startsWith('bicraft stream')).length; }), true";
    page.eval(held);
    page.until("window.held > 0");
    let held = page.eval("window.held").as_u64().unwrap();
    assert!(held <= 5, "{held} streams of six connections");
    page.eval("window.before = window.reads(), true");
    let measure = json!({"table": "Own", "name": "New", "expression": "1"});
    workspace("measure.add", measure);
    page.until("window.reads().every((n, i) => n > window.before[i])");
    page.eval("fetch('boot.js', {cache: 'no-store'}).then((r) => { window.answered = r.status; }), true");
    page.until("window.answered === 200");
    // one that is closed leaves its place to another
    page.eval("window.all.splice(1, 2).forEach((w) => w.close()), window.before = window.reads(), true");
    let measure = json!({"table": "Own", "name": "Newer", "expression": "1"});
    workspace("measure.add", measure);
    page.until("window.reads().every((n, i) => n > window.before[i])");
}

/// A page whose network was cut longer than the server keeps its view opens the file again once it is back. Until it
/// is open, an edit, an undo or a save of its tab went to the session the workspace shares, which had no file, or
/// another one (G1441). Each now waits for the file; one that would save it without the edits the view held is not done,
/// and says so.
pub fn what_is_done_while_a_file_opens_again(which: Which) {
    let Some(exe) = driven(which) else {
        return;
    };
    let tmp = TempDir::new("browser-opens-again");
    let root = tmp.path().join("root");
    for name in ["mine.pbip", "other.pbip"] {
        let folder = name.trim_end_matches(".pbip");
        file(&root.join("ws1").join(folder).join(name));
    }
    let listen = format!("127.0.0.1:{}", free_port());
    let line = Line::new(&listen, "ada");
    let at = format!("http://{}", line.at);
    let (control, recovery) = (tmp.path().join("control.json"), tmp.path().join("recovery"));
    let Some((_server, token)) = serve(
        &root,
        &listen,
        &control,
        &recovery,
        std::slice::from_ref(&at),
        &["--view-idle", "2"],
    ) else {
        return;
    };
    // the workspace's session has another file open
    let workspace = |command: &str, params: Value| {
        mcp(
            &listen,
            "ada",
            "run_command",
            json!({"command": command, "params": params}),
        )
    };
    workspace("file.open", json!({"path": "other/other.pbip"}));
    let mut page = exe.open(&tmp.path().join("profile"), &format!("{at}{APP}"));
    let me = Hand {
        at: line.at.clone(),
        token,
    };
    me.does("app.open", json!({"path": "mine/mine.pbip"}));
    me.rests();
    // the tab's view goes while the network is cut; the page asks for another, which waits
    let loses_its_view = || {
        let (view, late) = (me.view("mine.pbip"), line.late());
        line.becomes(CUT);
        let start = Instant::now();
        while me.view_if_any("mine.pbip").as_ref() == Some(&view) {
            assert!(start.elapsed() < Duration::from_secs(90), "the view stays");
            std::thread::sleep(Duration::from_millis(300));
        }
        line.turns(OPENS_LATE);
        while line.late() == late {
            assert!(start.elapsed() < Duration::from_secs(120), "never opened again");
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let does = |id: &str, params: Value| me.does("command", json!({"command": id, "params": params}));
    let measure = |name: &str| json!({"table": "Own", "name": name, "expression": "2"});
    let saved = || {
        let folder = root.join("ws1").join("mine").join("mine.SemanticModel");
        let tables = folder.join("definition").join("tables").join("Own.tmdl");
        std::fs::read_to_string(tables).unwrap()
    };
    let others = || workspace("model.summary", json!({})).to_string();

    // nothing unsaved: what is asked meanwhile is done on the file once it is there
    loses_its_view();
    std::thread::scope(|s| {
        let asked = s.spawn(|| does("measure.add", measure("Meanwhile")));
        page.listen(Duration::from_secs(1));
        assert!(!others().contains("Meanwhile"), "the edit went to another file");
        line.turns(THERE);
        asked.join().unwrap();
    });
    me.rests();
    does("file.save", json!({}));
    me.rests();
    assert!(saved().contains("Meanwhile"), "{}", saved());
    assert!(!others().contains("Meanwhile"));

    // edits that are not saved: a save is not done without them, and says it
    does("measure.add", measure("Unsaved"));
    me.rests();
    loses_its_view();
    std::thread::scope(|s| {
        let asked = s.spawn(|| me.ask("command", &json!({"command": "file.save", "params": {}})));
        page.listen(Duration::from_secs(1));
        line.turns(THERE);
        let said = format!("{:?}", asked.join().unwrap());
        assert!(said.contains("recover the edits"), "{said}");
    });
    page.eval("document.querySelector('#bicraft_words_window button')?.click()");
    page.until("document.getElementById('bicraft_words').textContent.includes('Recover unsaved changes')");
    assert!(!saved().contains("Unsaved"));
}
