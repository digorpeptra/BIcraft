//! The browser app left open for days, in the time of a test: files opened and closed in tabs, pages
//! turned, measures added, undone and saved, data read again, the theme changed, the network lost
//! and found again, from a seed. After each round the files are closed; from the middle of the day
//! on, neither the page (its memory, its event streams) nor the server (its threads, its open
//! files) holds more, no message is left, and the page draws nothing while nobody touches it.
//! `BICRAFT_DAY_ROUNDS` (6 by default) and `BICRAFT_DAY_SEED` as the desktop's
//! (`apps/bicraft-desktop/tests/long_day.rs`).

use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::editors::{APP, CUT, Line, THERE, serve};
use super::embedding::http;
use super::{TempDir, Which, driven, free_port};

/// As many as the window opens beside the workspace's own tab.
const FILES: u64 = 7;
/// How long the server keeps a document view nobody uses.
const VIEW_IDLE: Duration = Duration::from_secs(6);
const ACTS: usize = 25;

/// Counts, in the page, what it draws (the browser calls the app at each of its frames, drawn or
/// not) and the event streams it holds, and finds the
/// module's memory (the app's own instance: asked for again, the module gives the one that runs).
const COUNT: &str = "(() => {
  window.drawn = 0; window.streams = 0; window.held = null;
  for (const of of [window.WebGL2RenderingContext, window.GPUQueue]) {
    for (const call of Object.getOwnPropertyNames(of?.prototype ?? {}).filter((n) => /^(draw[AE]|submit$)/.test(n))) {
      const real = of.prototype[call];
      of.prototype[call] = function (...a) { window.drawn++; return real.apply(this, a); };
    }
  }
  window.frames_given = 0;
  const ask = window.requestAnimationFrame;
  window.requestAnimationFrame = (then) => ask((at) => { window.frames_given++; then(at); });
  const Stream = window.EventSource;
  window.EventSource = class extends Stream {
    constructor(...a) { super(...a); window.streams++; this.there = true; }
    close() { if (this.there) { this.there = false; window.streams--; } super.close(); }
  };
  const js = performance.getEntriesByType('resource').map((r) => r.name).find((n) => /bicraft_web\\.js/.test(n));
  import(js).then((m) => m.default()).then((w) => { window.held = w.memory; });
  return Boolean(js);
})()";

fn number(var: &str, default: u64) -> u64 {
    std::env::var(var)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

fn write_file(path: &Path) {
    let rows = "#table({\"Region\", \"Qty\"}, List.Transform({1..2000}, each {\"Region \" & Text.From(Number.Mod(_, 40)), _}))";
    let mut s = bicraft_engine::Session::new();
    let mut steps = vec![
        ("model.new", json!({"name": "Day"})),
        (
            "table.add",
            json!({"name": "Own", "partition": {"source_type": "m", "expression": rows}}),
        ),
        (
            "column.add",
            json!({"table": "Own", "name": "Region", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Own", "name": "Qty", "data_type": "int64"}),
        ),
        (
            "measure.add",
            json!({"table": "Own", "name": "Units", "expression": "SUM(Own[Qty])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Two"})),
        ("page.add", json!({"display_name": "Three"})),
    ];
    for page in ["Two", "Three"] {
        for (ty, x, roles) in [
            ("clusteredColumnChart", 20, ["Category", "Y"]),
            ("tableEx", 440, ["Values", "Values"]),
        ] {
            steps.push((
                "visual.add",
                json!({"page": page, "visual_type": ty, "x": x, "y": 20, "width": 400, "height": 600, "fields": [
                    {"role": roles[0], "field": "Own[Region]"}, {"role": roles[1], "field": "[Units]"}]}),
            ));
        }
    }
    steps.push(("file.save_as", json!({"path": path})));
    for (id, p) in steps {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
}

/// The page's person, who acts through its control channel as its buttons do.
struct Reader {
    line: Line,
    control: String,
    dice: u64,
    made: usize,
    log: Vec<String>,
}

impl Reader {
    fn roll(&mut self, n: u64) -> u64 {
        self.dice ^= self.dice << 13;
        self.dice ^= self.dice >> 7;
        self.dice ^= self.dice << 17;
        self.dice % n
    }

    fn ask(&self, method: &str, params: Value) -> Result<Value, String> {
        let headers = format!(
            "Content-Type: application/json\r\nX-Bicraft-Control: {}\r\n",
            self.control
        );
        let body = json!({"method": method, "params": params}).to_string();
        let (status, _, text) = http(&self.line.at, "POST", "/w/ws1/view/api/control", &headers, &body);
        let v: Value = serde_json::from_str(&text).map_err(|e| format!("{status} {e}: {text}"))?;
        match v["ok"] == true {
            true => Ok(v["result"].clone()),
            false => Err(v["error"].to_string()),
        }
    }

    fn call(&self, method: &str, params: Value) -> Value {
        let r = self.ask(method, params.clone());
        r.unwrap_or_else(|e| {
            let shows = self.ask("ui.inspect", json!({}));
            panic!(
                "{method} {params}: {e}, after {:?}; the window: {shows:?}",
                self.last()
            )
        })
    }

    fn last(&self) -> &[String] {
        &self.log[self.log.len().saturating_sub(10)..]
    }

    fn command(&self, id: &str, params: Value) {
        self.call("command", json!({"command": id, "params": params}));
    }

    /// Waits until the window is idle and says of no trouble; what it shows.
    fn rests(&self) -> Value {
        let start = Instant::now();
        loop {
            let s = self.ask("ui.wait", json!({"timeout": 50}));
            match s {
                Ok(s) if s["error"].is_null() => return s,
                s => assert!(
                    start.elapsed() < Duration::from_secs(60),
                    "left: {s:?}, after {:?}",
                    self.last()
                ),
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn act(&mut self) {
        let docs = self.call("ui.inspect", json!({}))["docs"]
            .as_array()
            .map_or(0, Vec::len);
        // the first tab is the workspace's session, which no file is open in
        let kind = if docs < 2 { 0 } else { self.roll(20) };
        self.log.push(format!("{kind}"));
        match kind {
            0..=3 => {
                let path = format!("day{}.pbip", self.roll(FILES));
                self.call("app.open", json!({"path": path}));
            }
            4..=8 => {
                let page = ["Two", "Three"][self.roll(2) as usize];
                self.on_a_file();
                self.call("ui.set", json!({"page": page}));
            }
            9..=12 => {
                self.on_a_file();
                self.made += 1;
                let name = format!("Day {}", self.made);
                self.command(
                    "measure.add",
                    json!({"table": "Own", "name": name, "expression": "[Units] + 1"}),
                );
                if kind == 9 {
                    // (the button is there once the page has the snapshot that follows the measure)
                    let start = Instant::now();
                    let undo = json!({"command": "edit.undo", "params": {}});
                    while let Err(e) = self.ask("command", undo.clone()) {
                        assert!(start.elapsed() < Duration::from_secs(20), "undo: {e}");
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
            13 => {
                self.on_a_file();
                self.command("model.refresh", json!({}));
            }
            14 | 15 => {
                let theme = ["light", "dark", "high-contrast"][self.roll(3) as usize];
                self.call("ui.set", json!({"theme": theme}));
            }
            16 => {
                self.on_a_file();
                let view = ["data", "model", "query", "report"][self.roll(4) as usize];
                self.call("ui.set", json!({"view": view}));
            }
            17 => {
                self.line.becomes(CUT);
                std::thread::sleep(Duration::from_millis(1500));
                self.line.becomes(THERE);
                self.rests();
            }
            _ => self.close(),
        }
        self.rests();
    }

    /// Shows a file's tab when the workspace's own is shown.
    fn on_a_file(&self) {
        if self.call("ui.inspect", json!({}))["activeDoc"] == 0 {
            self.call("ui.set", json!({"doc": 1}));
        }
    }

    /// Saves the file shown and closes its tab.
    fn close(&self) {
        self.on_a_file();
        self.command("file.save", json!({}));
        self.rests();
        let s = self.call("ui.close", json!({"what": "document"}));
        assert_eq!(s["confirm"], false, "a saved file asked before it closed");
    }
}

/// The entries of a folder of `/proc` (0 where there is none: not compared there).
fn entries(pid: u32, dir: &str) -> u64 {
    std::fs::read_dir(format!("/proc/{pid}/{dir}")).map_or(0, |d| d.count() as u64)
}

/// The day, see the module docs.
pub fn a_page_open_for_days(which: Which) {
    let rounds = number("BICRAFT_DAY_ROUNDS", 6) as usize;
    let Some(exe) = driven(which) else {
        return;
    };
    let tmp = TempDir::new("browser-day");
    let root = tmp.path().join("root");
    for i in 0..FILES {
        write_file(&root.join("ws1").join(format!("day{i}.pbip")));
    }
    let listen = format!("127.0.0.1:{}", free_port());
    let line = Line::new(&listen, "ada");
    let at = format!("http://{}", line.at);
    let (control, recovery) = (tmp.path().join("control.json"), tmp.path().join("recovery"));
    let origins = std::slice::from_ref(&at);
    let idle = VIEW_IDLE.as_secs().to_string();
    let Some((server, token)) = serve(
        &root,
        &listen,
        &control,
        &recovery,
        origins,
        &["--view-idle", &idle],
    ) else {
        return;
    };
    let mut page = exe.open(&tmp.path().join("profile"), &format!("{at}{APP}"));
    let mut me = Reader {
        line,
        control: token,
        dice: number("BICRAFT_DAY_SEED", 0xDA75) | 1,
        made: 0,
        log: Vec::new(),
    };
    let start = Instant::now();
    while let Err(e) = me.ask("ui.wait", json!({"timeout": 50})) {
        assert!(start.elapsed() < Duration::from_secs(180), "never connected: {e}");
        std::thread::sleep(Duration::from_millis(300));
    }
    assert_eq!(page.eval(COUNT), true, "the app's module was not found");
    page.until("window.held !== null");
    let mut held: Vec<[u64; 5]> = Vec::new();
    for round in 0..rounds {
        for _ in 0..ACTS {
            me.act();
        }
        while me.rests()["docs"].as_array().map_or(0, Vec::len) > 1 {
            me.close();
        }
        me.call("ui.set", json!({"theme": "light", "backstage": "home"}));
        assert_eq!(me.rests()["status"], "", "after {:?}", me.last());
        // nobody touches it: a frame or two end what was under way, then none
        let still = Instant::now();
        loop {
            page.listen(Duration::from_secs(1));
            let count = |page: &mut dyn super::Page, what: &str| page.eval(what).as_u64().unwrap_or(0);
            let before = count(page.as_mut(), "window.drawn");
            let frames = count(page.as_mut(), "window.frames_given");
            page.listen(Duration::from_secs(3));
            let more = count(page.as_mut(), "window.drawn") - before;
            if more == 0 {
                // (the browser has sixty a second)
                let frames = count(page.as_mut(), "window.frames_given") - frames;
                assert!(frames < 90, "{frames} frames in 3 s with nothing to draw");
                break;
            }
            assert!(
                still.elapsed() < Duration::from_secs(40),
                "{more} calls to draw in 3 s with nobody there, after {:?}",
                me.last()
            );
        }
        // a stream the page closed goes when the server next writes to it
        let pid = server.0.id();
        let gone = Instant::now();
        let fewest = held.iter().map(|h| h[3]).min().unwrap_or(0);
        while entries(pid, "task") > fewest && gone.elapsed() < Duration::from_secs(20) {
            std::thread::sleep(Duration::from_millis(500));
        }
        let n = |v: Value| v.as_i64().unwrap_or(0).max(0) as u64;
        let now = [
            n(page.eval("window.held.buffer.byteLength")) >> 20,
            n(page.eval("performance.memory ? performance.memory.usedJSHeapSize : 0")) >> 20,
            n(page.eval("window.streams + 10")),
            entries(pid, "task"),
            entries(pid, "fd"),
        ];
        eprintln!(
            "round {round}: module {} MiB, scripts {} MiB, streams {}, server's threads {}, files {}",
            now[0],
            now[1],
            now[2] as i64 - 10,
            now[3],
            now[4]
        );
        held.push(now);
    }
    assert!(
        page.eval("window.drawn").as_u64() > Some(0),
        "nothing drawn was counted"
    );
    // every tab open: the page still answers, and the tabs behind keep their views on the server
    let views = || {
        let headers = format!("X-Bicraft-Control: {}\r\n", me.control);
        let (status, _, text) = http(&me.line.at, "GET", "/w/ws1/view/api/control", &headers, "");
        assert_eq!(status, 200, "{text}");
        let v: Value = serde_json::from_str(&text).unwrap();
        let pages = v
            .pointer("/result/pages")
            .unwrap_or(&v["pages"])
            .as_array()
            .cloned()
            .unwrap_or_default();
        let docs = pages
            .iter()
            .flat_map(|p| p["docs"].as_array().cloned().unwrap_or_default());
        let ids: std::collections::BTreeSet<String> = docs.map(|d| d["view"].to_string()).collect();
        ids
    };
    for i in 0..FILES {
        me.call("app.open", json!({"path": format!("day{i}.pbip")}));
        me.rests();
    }
    let before = views();
    assert_eq!(before.len() as u64, FILES);
    // (the server takes a closed stream for open until it writes to it, every 15 seconds, and the
    // proxy between them passes that on at the second time)
    page.listen(VIEW_IDLE * 3 + Duration::from_secs(45));
    assert_eq!(views(), before, "a tab behind lost its view");
    for doc in 1..=FILES {
        me.call("ui.set", json!({"doc": doc, "page": "Two"}));
        me.rests();
    }
    let (first, last) = (held[rounds / 2], held[rounds - 1]);
    for (i, what, room) in [
        (0, "the module's memory (MiB)", first[0] / 5 + 8),
        (2, "event streams", 0),
        (3, "the server's threads", 3),
        (4, "the server's open files", 3),
    ] {
        let all: Vec<u64> = held.iter().map(|h| h[i]).collect();
        assert!(last[i] <= first[i] + room, "{what}: {all:?}");
    }
}
