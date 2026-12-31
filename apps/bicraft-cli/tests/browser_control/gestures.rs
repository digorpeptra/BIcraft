//! What the hand waits for in the browser app (docs/dev/checks.md, "The window by gesture, and the browser app"):
//! its start,
//! pages of 5, 20, 30 and 100 visuals, a table of 100,000 rows and a slicer under the wheel, the pointer over
//! a page, a visual resized, the page zoomed, the views and the theme; and, when nobody touches it, that
//! nothing is drawn. A gesture of many frames tells its median frame and the slowest of twenty. Then the same gestures for
//! `BICRAFT_GESTURE_MINUTES` (none by default), the module's memory told every minute.
//!
//! `BICRAFT_GESTURE_OUT=FILE` saves the measures as `cargo xtask ui-speed` reads them. `BICRAFT_BROWSER_CLI=PATH`
//! (`super::cli`) measures another build of `bicraft-cli` with the same gestures.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::editors::{APP, Line, serve};
use super::embedding::http;
use super::{Page, TempDir, Which, driven, free_port};

/// Rows of the table and of the charts.
const ROWS: usize = 100_000;
/// Times each gesture is made; the median is told.
const TIMES: usize = 5;

/// Counts the page's frames that draw and the time of the app's own code in each, finds the module's
/// memory, and gives `sweep`, which hands the canvas an event a frame: the pointer over it, the wheel
/// turned (`wheel`) at a point (`at`), or a drag from there and back (`drag`, how far).
const WATCH: &str = "(() => {
  window.drawn = 0; window.costs = []; window.held = null; window.swept = true;
  for (const of of [window.WebGL2RenderingContext, window.GPUQueue]) {
    for (const call of Object.getOwnPropertyNames(of?.prototype ?? {}).filter((n) => /^(draw[AE]|submit$)/.test(n))) {
      const real = of.prototype[call];
      of.prototype[call] = function (...a) { window.drawn++; return real.apply(this, a); };
    }
  }
  const next = window.requestAnimationFrame.bind(window);
  window.requestAnimationFrame = (f) => next((t) => {
    const before = window.drawn, start = performance.now();
    f(t);
    if (window.drawn > before) window.costs.push(performance.now() - start);
  });
  window.sweep = (n, { wheel = 0, at = null, drag = null }) => {
    const canvas = document.getElementById('bicraft_canvas');
    const r = canvas.getBoundingClientRect();
    const swing = (k, of) => Math.min(k % of, of - k % of) / (of / 2);
    let k = 0;
    window.swept = false;
    const send = (kind, e) => {
      canvas.dispatchEvent(new MouseEvent('mouse' + kind, e));
      canvas.dispatchEvent(new PointerEvent('pointer' + kind, e));
    };
    const step = () => {
      const go = drag ? swing(Math.max(k - 3, 0), 60) : 0;
      const x = at ? at[0] + (drag ? drag[0] * go : 0) : r.left + r.width * (0.2 + 0.4 * swing(k, 90));
      const y = at ? at[1] + (drag ? drag[1] * go : 0) : r.top + r.height * (0.3 + 0.4 * swing(k, 37));
      const e = { clientX: x, clientY: y, bubbles: true, cancelable: true, pointerType: 'mouse',
                  pointerId: 1, isPrimary: true, button: 0, buttons: drag && k > 2 ? 1 : 0 };
      send('move', e);
      if (drag && k === 2) send('down', { ...e, buttons: 1 });
      if (wheel) canvas.dispatchEvent(new WheelEvent('wheel', { ...e, deltaY: wheel }));
      k++;
      if (k < n) next(step); else { if (drag) send('up', e); window.swept = true; }
    };
    next(step);
    return true;
  };
  const js = performance.getEntriesByType('resource').map((r) => r.name).find((n) => /bicraft_web\\.js/.test(n));
  import(js).then((m) => m.default()).then((w) => { window.held = w.memory; });
  return Boolean(js);
})()";

/// A report of six pages: 5, 20, 30 and 100 visuals, then a table of every row and a slicer of 500
/// members. The name of the first of the 20 visuals.
fn write_report(path: &std::path::Path) -> String {
    let rows = format!(
        "let n = List.Numbers(1, {ROWS}) in Table.FromColumns({{n, List.Transform(n, each \"Product \" & \
         Text.From(Number.Mod(_ * 7, 500))), List.Transform(n, each \"Region \" & Text.From(Number.Mod(_, 12))), \
         List.Transform(n, each Number.Mod(_ * 37, 1000))}}, {{\"Id\", \"Product\", \"Region\", \"Amount\"}})"
    );
    let mut s = bicraft_engine::Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Gestures"}));
    run(
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, ty) in [
        ("Id", "int64"),
        ("Product", "string"),
        ("Region", "string"),
        ("Amount", "int64"),
    ] {
        run(
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    run(
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run("report.new", json!({}));
    let kinds = [
        ("card", vec![("Values", "[Total]")]),
        (
            "clusteredColumnChart",
            vec![("Category", "Sales[Region]"), ("Y", "[Total]")],
        ),
        (
            "tableEx",
            vec![("Values", "Sales[Product]"), ("Values", "[Total]")],
        ),
        (
            "lineChart",
            vec![("Category", "Sales[Product]"), ("Y", "[Total]")],
        ),
        ("slicer", vec![("Values", "Sales[Region]")]),
        (
            "pivotTable",
            vec![("Rows", "Sales[Region]"), ("Values", "[Total]")],
        ),
    ];
    for n in [5i64, 20, 30, 100] {
        let page = format!("{n} visuals");
        run("page.add", json!({"display_name": page}));
        let columns = (n as f64).sqrt().ceil() as i64;
        let lines = (n + columns - 1) / columns;
        let (w, h) = (1280 / columns, 720 / lines);
        for (k, (ty, fields)) in (0..n).zip(kinds.iter().cycle()) {
            let fields: Vec<Value> = fields
                .iter()
                .map(|(role, field)| json!({"role": role, "field": field}))
                .collect();
            run(
                "visual.add",
                json!({"page": page, "visual_type": ty, "x": k % columns * w + 2, "y": k / columns * h + 2,
                       "width": w - 4, "height": h - 4, "fields": fields}),
            );
        }
    }
    run("page.add", json!({"display_name": "Rows"}));
    run(
        "visual.add",
        json!({"page": "Rows", "visual_type": "tableEx", "x": 10, "y": 10, "width": 1260, "height": 700,
               "fields": [{"role": "Values", "field": "Sales[Id]"}, {"role": "Values", "field": "Sales[Product]"},
                          {"role": "Values", "field": "[Total]"}]}),
    );
    run("page.add", json!({"display_name": "Slicer"}));
    run(
        "visual.add",
        json!({"page": "Slicer", "visual_type": "slicer", "x": 10, "y": 10, "width": 400, "height": 700,
               "fields": [{"role": "Values", "field": "Sales[Product]"}]}),
    );
    run("file.save_as", json!({"path": path}));
    let report = s.report.as_ref().expect("the report just written");
    let twenty = report.pages.iter().find(|p| p.display_name == "20 visuals");
    twenty.expect("its page").visuals[0].name.clone()
}

/// Asks the page's window through the server.
fn ask(at: &str, token: &str, method: &str, params: &Value) -> Result<Value, String> {
    let headers = format!("Content-Type: application/json\r\nX-Bicraft-Control: {token}\r\n");
    let body = json!({"method": method, "params": params}).to_string();
    let (status, _, text) = http(at, "POST", "/w/ws1/view/api/control", &headers, &body);
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("{status} {e}: {text}"))?;
    match v["ok"] == true {
        true => Ok(v["result"].clone()),
        false => Err(format!("{method} {params}: {}", v["error"])),
    }
}

fn median(v: Vec<f64>) -> f64 {
    slower_than(v, 0.5)
}

/// The value that a share `of` of `v` does not pass.
fn slower_than(mut v: Vec<f64>, of: f64) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get((v.len() as f64 * of) as usize).copied().unwrap_or(0.0)
}

struct Hand {
    page: Box<dyn Page>,
    at: String,
    token: String,
}

impl Hand {
    /// Switches what a click would, and waits until it is on screen; in milliseconds.
    fn set(&self, what: &Value) -> f64 {
        let t = Instant::now();
        ask(&self.at, &self.token, "ui.set", what).unwrap();
        let s = ask(&self.at, &self.token, "ui.wait", &json!({"timeout": 50})).unwrap();
        assert!(s["error"].is_null(), "{what}: {s}");
        t.elapsed().as_secs_f64() * 1000.0
    }

    /// Where the point (`x`, `y`) of the page shown is in the browser's window, and the page's zoom.
    fn at(&self, x: f64, y: f64) -> (f64, f64, f64) {
        let s = ask(&self.at, &self.token, "ui.inspect", &json!({})).unwrap();
        let of = |k: &str| s["pageAt"][k].as_f64().expect("the page is placed");
        let zoom = of("zoom");
        (of("x") + x * zoom, of("y") + y * zoom, zoom)
    }

    /// An event a frame for `n` frames, as `sweep` of [`WATCH`] takes them; what each frame cost the app.
    fn sweep(&mut self, n: usize, how: &Value) -> Vec<f64> {
        self.page.eval("window.costs = []");
        self.page.eval(&format!("window.sweep({n}, {how})"));
        self.page.until("window.swept");
        let costs = self.page.eval("window.costs");
        let costs = costs.as_array().cloned().unwrap_or_default();
        costs.iter().filter_map(Value::as_f64).collect()
    }

    fn memory(&mut self) -> [f64; 2] {
        [
            "window.held.buffer.byteLength",
            "performance.memory ? performance.memory.usedJSHeapSize : 0",
        ]
        .map(|s| self.page.eval(s).as_f64().unwrap_or(0.0) / 1_048_576.0)
    }

    /// Draws nothing, once what was under way has ended.
    fn rests(&mut self, after: &str) {
        let still = Instant::now();
        loop {
            self.page.listen(Duration::from_secs(1));
            let before = self.page.eval("window.drawn").as_u64();
            self.page.listen(Duration::from_secs(3));
            if self.page.eval("window.drawn").as_u64() == before {
                return;
            }
            assert!(
                still.elapsed() < Duration::from_secs(40),
                "it goes on drawing with nobody there, after {after}"
            );
        }
    }
}

/// The gestures, see the module docs.
pub fn the_page_by_gesture(which: Which) {
    let Some(exe) = driven(which) else { return };
    let tmp = TempDir::new("browser-gestures");
    let root = tmp.path().join("root");
    let first = write_report(&root.join("ws1").join("gestures.pbip"));
    let listen = format!("127.0.0.1:{}", free_port());
    let line = Line::new(&listen, "ada");
    let url = format!("http://{}", line.at);
    let (control, recovery) = (tmp.path().join("control.json"), tmp.path().join("recovery"));
    let origins = std::slice::from_ref(&url);
    let Some((_server, token)) = serve(&root, &listen, &control, &recovery, origins, &[]) else {
        return;
    };
    let mut told: Vec<(String, f64)> = Vec::new();
    let mut tell = |what: &str, v: f64| {
        eprintln!("{what:<44} {v:>9.1}");
        told.push((what.to_string(), v));
    };

    let t = Instant::now();
    let page = exe.open(&tmp.path().join("profile"), &format!("{url}{APP}"));
    let mut hand = Hand {
        page,
        at: line.at.clone(),
        token: token.clone(),
    };
    while let Err(e) = ask(&hand.at, &token, "ui.inspect", &json!({})) {
        assert!(t.elapsed() < Duration::from_secs(120), "never connected: {e}");
        std::thread::sleep(Duration::from_millis(20));
    }
    tell(
        "start: the browser opened to an answer",
        t.elapsed().as_secs_f64() * 1000.0,
    );
    ask(&hand.at, &token, "ui.wait", &json!({"timeout": 50})).unwrap();
    tell("start: the page at rest", t.elapsed().as_secs_f64() * 1000.0);
    assert_eq!(hand.page.eval(WATCH), true, "the app's module was not found");
    hand.page.until("window.held !== null");

    let t = Instant::now();
    ask(&hand.at, &token, "app.open", &json!({"path": "gestures.pbip"})).unwrap();
    hand.set(&json!({"page": "5 visuals"}));
    tell(
        "a report opened, its page of 5 visuals",
        t.elapsed().as_secs_f64() * 1000.0,
    );
    for page in ["20 visuals", "30 visuals", "100 visuals", "Rows", "Slicer"] {
        let first = hand.set(&json!({"page": page}));
        tell(&format!("{page}: the first time"), first);
    }
    for page in ["5 visuals", "20 visuals", "30 visuals", "100 visuals", "Rows"] {
        let again = (0..TIMES).map(|_| {
            hand.set(&json!({"page": if page == "5 visuals" { "Rows" } else { "5 visuals" }}));
            hand.set(&json!({"page": page}))
        });
        tell(&format!("{page}: again"), median(again.collect()));
    }
    let views = [
        ("the Data view", json!({"view": "data"})),
        ("the Model view", json!({"view": "model"})),
        ("the dark theme", json!({"theme": "dark"})),
    ];
    for (what, set) in &views {
        let times = (0..TIMES).map(|_| {
            hand.set(&json!({"view": "report", "theme": "light"}));
            hand.set(set)
        });
        tell(what, median(times.collect()));
    }
    hand.set(&json!({"view": "report", "theme": "light"}));
    let mut frames = |hand: &mut Hand, what: &str, how: &Value| {
        let costs = hand.sweep(120, how);
        assert!(!costs.is_empty(), "{what}: nothing was drawn");
        tell(&format!("{what}: a frame"), median(costs.clone()));
        tell(
            &format!("{what}: the slowest of twenty"),
            slower_than(costs, 0.95),
        );
        hand.rests(what);
    };
    for (page, what) in [
        ("Rows", "a table of 100,000 rows under the wheel"),
        ("Slicer", "a slicer of 500 members under the wheel"),
    ] {
        hand.set(&json!({"page": page}));
        let (x, y, _) = hand.at(200.0, 400.0);
        frames(&mut hand, what, &json!({"wheel": 100, "at": [x, y]}));
    }
    for page in ["20 visuals", "30 visuals", "100 visuals"] {
        hand.set(&json!({"page": page}));
        frames(&mut hand, &format!("{page} under the pointer"), &json!({}));
    }
    // the first visual of twenty, by its corner: 252 by 176 at (2, 2)
    hand.set(&json!({"page": "20 visuals"}));
    hand.set(&json!({"visual": first}));
    let (x, y, _) = hand.at(254.0, 178.0);
    frames(
        &mut hand,
        "one of 20 visuals resized",
        &json!({"at": [x, y], "drag": [150, 100]}),
    );
    hand.set(&json!({"page": "Rows"}));
    let zoom = hand.at(0.0, 0.0).2;
    // the slider of the status bar, on the right of the window's last line
    let end = hand.page.eval("[window.innerWidth, window.innerHeight]");
    let (x, y) = (end[0].as_f64().unwrap() - 110.0, end[1].as_f64().unwrap() - 12.0);
    frames(
        &mut hand,
        "the page zoomed by its slider",
        &json!({"at": [x, y], "drag": [14, 0]}),
    );
    assert!(
        (hand.at(0.0, 0.0).2 - zoom).abs() > 0.01,
        "the zoom stayed {zoom}"
    );
    let [module, scripts] = hand.memory();
    tell("the module's memory (MiB)", module);
    tell("the scripts' memory (MiB)", scripts);

    let minutes = std::env::var("BICRAFT_GESTURE_MINUTES").ok();
    let minutes: u64 = minutes.and_then(|v| v.parse().ok()).unwrap_or(0);
    let start = Instant::now();
    for minute in 1..=minutes {
        while start.elapsed() < Duration::from_secs(60 * minute) {
            for page in ["5 visuals", "30 visuals", "Rows", "100 visuals"] {
                hand.set(&json!({"page": page}));
                let (turned, still) = (json!({"wheel": 100, "at": [600, 450]}), json!({}));
                hand.sweep(60, if page == "Rows" { &turned } else { &still });
            }
            for (_, set) in &views {
                hand.set(set);
            }
            hand.set(&json!({"view": "report", "theme": "light"}));
        }
        let [module, scripts] = hand.memory();
        eprintln!("minute {minute}: module {module:.1} MiB, scripts {scripts:.1} MiB");
        if minute == minutes {
            tell("the module's memory at the end (MiB)", module);
            tell("the scripts' memory at the end (MiB)", scripts);
            hand.rests("the last minute");
        }
    }
    if let Some(path) = std::env::var_os("BICRAFT_GESTURE_OUT") {
        let measures: serde_json::Map<String, Value> =
            told.iter().map(|(k, v)| (k.clone(), json!(v))).collect();
        let doc = json!({"run": "browser", "measures": measures});
        std::fs::write(&path, doc.to_string()).unwrap();
    }
}
