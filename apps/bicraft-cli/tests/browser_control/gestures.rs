//! What the hand waits for in the browser app (docs/ui-perf.md, "The browser app by gesture"): its start,
//! pages of 5, 30 and 100 visuals, a table of 100,000 rows under the wheel, the pointer over a page, the
//! views and the theme; and, when nobody touches it, that nothing is drawn. Then the same gestures for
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
/// memory, and gives `sweep`, which hands the canvas an event a frame.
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
  window.sweep = (n, wheel) => {
    const canvas = document.getElementById('bicraft_canvas');
    const r = canvas.getBoundingClientRect();
    const at = (k, of) => Math.min(k % of, of - k % of) / (of / 2);
    let k = 0;
    window.swept = false;
    const step = () => {
      const x = r.left + r.width * (wheel ? 0.35 : 0.2 + 0.4 * at(k, 90));
      const y = r.top + r.height * (wheel ? 0.5 : 0.3 + 0.4 * at(k, 37));
      const e = { clientX: x, clientY: y, bubbles: true, cancelable: true, pointerType: 'mouse' };
      canvas.dispatchEvent(new MouseEvent('mousemove', e));
      canvas.dispatchEvent(new PointerEvent('pointermove', e));
      if (wheel) canvas.dispatchEvent(new WheelEvent('wheel', { ...e, deltaY: wheel }));
      k++;
      if (k < n) next(step); else window.swept = true;
    };
    next(step);
    return true;
  };
  const js = performance.getEntriesByType('resource').map((r) => r.name).find((n) => /bicraft_web\\.js/.test(n));
  import(js).then((m) => m.default()).then((w) => { window.held = w.memory; });
  return Boolean(js);
})()";

/// A report of four pages: 5, 30 and 100 visuals, then a table of every row.
fn write_report(path: &std::path::Path) {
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
    for n in [5i64, 30, 100] {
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
    run("file.save_as", json!({"path": path}));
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

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v.get(v.len() / 2).copied().unwrap_or(0.0)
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

    /// An event a frame for `n` frames, the pointer's or the wheel's; what each frame cost the app.
    fn sweep(&mut self, n: usize, wheel: i32) -> Vec<f64> {
        self.page.eval("window.costs = []");
        self.page.eval(&format!("window.sweep({n}, {wheel})"));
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
    write_report(&root.join("ws1").join("gestures.pbip"));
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
    for page in ["30 visuals", "100 visuals", "Rows"] {
        let first = hand.set(&json!({"page": page}));
        tell(&format!("{page}: the first time"), first);
    }
    for page in ["5 visuals", "30 visuals", "100 visuals", "Rows"] {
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
    hand.set(&json!({"view": "report", "theme": "light", "page": "Rows"}));
    let turned = hand.sweep(120, 100);
    assert!(!turned.is_empty(), "the wheel drew nothing");
    tell("a table of 100,000 rows: a frame of the wheel", median(turned));
    hand.rests("the wheel");
    for page in ["30 visuals", "100 visuals"] {
        hand.set(&json!({"page": page}));
        let over = hand.sweep(120, 0);
        assert!(!over.is_empty(), "the pointer drew nothing");
        tell(&format!("{page}: a frame of the pointer"), median(over));
        hand.rests("the pointer");
    }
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
                hand.sweep(60, if page == "Rows" { 100 } else { 0 });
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
