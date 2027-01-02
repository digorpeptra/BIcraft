//! The browser's side of `cargo xtask visuals-speed`: a page that stands for the host, runs the
//! packaged scripts on the data views Power BI would hand them, and sends back its measures.
//!
//! Role: measure visual

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use bicraft_engine::Session;
use serde_json::{Value, json};

use super::{Opts, drawn};

/// What is timed, in the order of the table: the script's own time for each change, then to the frame that shows it.
pub const TIMED: [&str; 11] = [
    "load",
    "first",
    "first, shown",
    "filter",
    "filter, shown",
    "filter, animated",
    "selection, shown",
    "size, shown",
    "setting, shown",
    "hover, shown",
    "same",
];

/// The longest a visual's measures may take.
const PATIENCE: Duration = Duration::from_secs(300);
/// The longest request read.
const MAX_BODY: usize = 256 << 20;

/// One visual over one number of rows, for the page.
pub struct Case {
    visual: String,
    points: usize,
    given: usize,
    package: Value,
    data: Value,
    /// Its settings, as the data view's `metadata.objects`.
    objects: Value,
}

/// What the page measured of a case.
pub struct Measured {
    pub visual: String,
    pub points: usize,
    pub given: usize,
    pub ms: Vec<Option<f64>>,
    pub made: String,
}

impl Case {
    /// The visual of `snap`, whose package the session's report holds.
    pub fn of(s: &Session, name: &str, points: usize, snap: &Value) -> Result<Case, String> {
        let v = &snap["report"]["pages"][0]["visuals"][0];
        let guid = v["type"].as_str().ok_or("no visual type")?;
        let path = format!("CustomVisuals/{guid}/resources/{guid}.pbiviz.json");
        let resources = s.report.as_ref().map(|r| r.resources.as_slice());
        let body = resources
            .unwrap_or_default()
            .iter()
            .find(|r| r.path.replace('\\', "/").eq_ignore_ascii_case(&path))
            .ok_or(format!("{path} is not in the report"))?;
        let package = serde_json::from_slice(&body.bytes).map_err(|e| format!("{path}: {e}"))?;
        let data = &v["data"];
        let mut objects = json!({"style": {"animation": false}});
        for (object, property, value) in drawn::way(name).1 {
            objects[*object][*property] = match *value {
                "true" => json!(true),
                v => json!(v),
            };
        }
        if v["spec"].is_object() {
            objects["spec"] = json!({"json": v["spec"].to_string()});
        }
        Ok(Case {
            visual: name.into(),
            points,
            given: data["rows"].as_array().map_or(0, Vec::len),
            package,
            objects,
            data: json!({"fields": v["fields"], "columns": data["columns"], "rows": data["rows"]}),
        })
    }

    fn json(&self) -> Value {
        json!({"visual": self.visual, "guid": self.package["visual"]["guid"], "js": self.package["content"]["js"],
               "objects": self.objects, "css": self.package["content"]["css"], "roles": self.package["capabilities"]["dataRoles"], "data": self.data})
    }
}

/// The page: a stand-in host, the data views, the measures.
const PAGE: &str = r##"<!DOCTYPE html><meta charset="utf-8"><title>visuals</title><style id="own"></style><body><script>
"use strict";
var made = { elements: 0, attributes: 0, removed: 0 };
var create = document.createElementNS.bind(document), set = Element.prototype.setAttribute;
document.createElementNS = function (ns, t) { made.elements++; return create(ns, t); };
Element.prototype.setAttribute = function (k, v) { made.attributes++; return set.call(this, k, v); };
var ticks = new MessageChannel(), waiting = null;
ticks.port1.onmessage = function () { var f = waiting; waiting = null; f(); };
// resolved once the frame that shows what was just done is made
function shown() { return new Promise(function (ok) { requestAnimationFrame(function () { waiting = ok; ticks.port2.postMessage(0); }); }); }
function rest() { return new Promise(function (ok) { setTimeout(ok, 30); }); }
// the last drawing painted too, which the browser does on other threads: a pointer that waits for it would be told its time
function settled() { return new Promise(function (ok) { setTimeout(ok, 150); }); }
function median(l) { l = l.slice().sort(function (a, b) { return a - b; }); return l[Math.floor(l.length / 2)]; }
function Id(k) { this.k = k; }
Id.prototype.equals = function (o) { return !!o && o.k === this.k; };
Id.prototype.getKey = function () { return this.k; };
Id.prototype.getSelector = function () { return { data: [this.k] }; };
var chosen = [], palette = ["#118DFF", "#12239E", "#E66C37", "#6B007B", "#E044A7", "#744EC2", "#D9B300", "#D64550"];
var host = {
  locale: "en-US", hostCapabilities: { allowInteractions: true },
  colorPalette: { isHighContrast: false, getColor: function (k) { return { value: palette[Number(k) % 8] || palette[0] }; } },
  createSelectionIdBuilder: function () {
    var p = [], b = { withCategory: function (c, i) { p.push(i); return b; }, withMeasure: function (m) { p.push(m); return b; },
      withMatrixNode: function (n) { p.push(n.identity ? n.identity.k : ""); return b; }, createSelectionId: function () { return new Id(p.join("|")); } };
    return b;
  },
  createSelectionManager: function () {
    return { select: function (id, multi) { chosen = Array.isArray(id) ? id : [id]; return Promise.resolve(chosen); }, clear: function () { chosen = []; return Promise.resolve([]); },
      getSelectionIds: function () { return chosen.slice(); }, registerOnSelectCallback: function () {}, showContextMenu: function () { return Promise.resolve(); }, toggleExpandCollapse: function () {} };
  },
  tooltipService: { enabled: function () { return true; }, show: function () {}, move: function () {}, hide: function () {} },
  persistProperties: function () {}, launchUrl: function () {}, eventService: { renderingStarted: function () {}, renderingFinished: function () {}, renderingFailed: function () {} }
};
function viewOf(c, rows, objects) {
  var kinds = {}; c.roles.forEach(function (r) { kinds[r.name] = r.kind; });
  var cols = c.data.fields.map(function (f, i) {
    var k = c.data.columns[i] || {}, roles = {}; roles[f.role] = true;
    var date = rows.length > 0 && typeof rows[0][i] === "string" && /^\d{4}-\d\d-\d\d(T|$)/.test(rows[0][i]);
    var measure = kinds[f.role] === "Measure" || !!f.measure;
    return { at: i, date: date, measure: measure, source: { displayName: k.name || f.name || f.role, queryName: "q" + i, roles: roles, format: date ? "d" : "", isMeasure: measure, type: { dateTime: date } } };
  });
  var sources = cols.map(function (k) { return k.source; });
  var view = { metadata: { columns: sources, objects: objects } };
  if (c.guid.indexOf("bicraftMatrix") === 0 || kinds.Rows) {
    var tops = [], names = [], at = new Map(), of = new Map();
    rows.forEach(function (r) {
      if (!of.has(r[1])) { of.set(r[1], names.length); names.push({ level: 0, value: r[1], identity: { k: "c" + r[1] } }); }
      if (!at.has(r[0])) { var n = { level: 0, value: r[0], identity: { k: "r" + r[0] }, values: {} }; at.set(r[0], n); tops.push(n); }
      at.get(r[0]).values[of.get(r[1])] = { value: r[2] };
    });
    view.matrix = { valueSources: [sources[2]], rows: { levels: [{ sources: [sources[0]] }], root: { children: tops } }, columns: { levels: [{ sources: [sources[1]] }], root: { children: names } } };
    return view;
  }
  cols.forEach(function (k) { k.values = rows.map(function (r) { return k.date && r[k.at] ? new Date(r[k.at].length > 10 ? r[k.at] : r[k.at] + "T00:00:00") : r[k.at]; }); });
  var part = function (measure) { return cols.filter(function (k) { return k.measure === measure; }).map(function (k) { return { source: k.source, values: k.values, identity: [] }; }); };
  view.categorical = { categories: part(false), values: part(true) };
  return view;
}
// what is drawn, whatever the order its attributes were written in
function canon(e) {
  return e.nodeName + Array.from(e.attributes || []).filter(function (a) { return a.value !== ""; }).map(function (a) { return " " + a.name + "=" + a.value.replace(/bicraft-cut-\d+/, "cut"); }).sort().join("") +
    "(" + (e.childNodes.length ? Array.from(e.childNodes).map(canon).join("") : e.nodeValue || "") + ")";
}
async function measure(c, runs) {
  document.getElementById("own").textContent = c.css;
  window.powerbi = { visuals: { plugins: {} } };
  var t = performance.now(); (0, eval)(c.js); var load = performance.now() - t;
  var plugin = window.powerbi.visuals.plugins[c.guid];
  chosen = [];
  var el = document.createElement("div"); el.style.cssText = "position:absolute;left:0;top:0;width:640px;height:360px;overflow:hidden"; document.body.appendChild(el);
  var v = plugin.create({ element: el, host: host });
  var size = { width: 640, height: 360 }, still = c.objects;
  function but(k, v) { var o = JSON.parse(JSON.stringify(c.objects)); if (v === undefined) { delete o.style[k]; } else { o.style[k] = v; } return o; }
  var all = viewOf(c, c.data.rows, still), half = viewOf(c, c.data.rows.filter(function (_, i) { return i % 2 === 0; }), still);
  async function change(view, port, type) { await rest(); var t = performance.now(); v.update({ dataViews: [view], viewport: port, type: type }); var own = performance.now() - t; await shown(); return [own, performance.now() - t]; }
  async function turns(views, ports, type) { var own = [], whole = []; for (var i = 1; i <= runs; i++) { var r = await change(views[i % views.length], ports[i % ports.length], type); own.push(r[0]); whole.push(r[1]); } await change(all, size, type); return [median(own), median(whole)]; }
  var counts = {}, first;
  made.elements = made.attributes = 0;
  first = await change(all, size, 2); counts.first = [made.elements, made.attributes];
  var svg = el.querySelector("svg.bicraft-look") || el.querySelector("svg"), picture = el.innerHTML, drawn = canon(el), texts = el.querySelectorAll("text").length;
  made.elements = made.attributes = 0; await change(half, size, 2); counts.filter = [made.elements, made.attributes]; await change(all, size, 2);
  var filter = await turns([all, half], [size], 2);
  // as the visual is by default: its marks enter again with new data
  var moving = [viewOf(c, c.data.rows, but("animation")), viewOf(c, c.data.rows.filter(function (_, i) { return i % 2 === 0; }), but("animation"))], lively = [];
  for (var a = 0; a < 3; a++) { lively.push((await change(moving[a % 2], size, 2))[1]); await new Promise(function (ok) { setTimeout(ok, 350); }); }
  await change(all, size, 2);
  var resized = await turns([all], [size, { width: 580, height: 360 }], 4);
  var other = viewOf(c, c.data.rows, but("rounded", false));
  var setting = await turns([all, other], [size], 2);
  var marks = Array.prototype.slice.call(el.querySelectorAll("[data-row]")), hover = [], pick = [];
  counts.selection = [0, 0];
  for (var i = 0; i < Math.max(runs, 8) && marks.length > 0; i++) {
    marks = Array.prototype.slice.call(el.querySelectorAll("[data-row]"));
    var m = marks[Math.floor((i * 0.37 % 1) * marks.length)], e = function (t) { return new MouseEvent(t, { bubbles: true, clientX: 50, clientY: 50 }); };
    await settled(); t = performance.now(); m.dispatchEvent(e("mousemove")); await shown(); hover.push(performance.now() - t);
    await rest(); made.elements = made.attributes = 0; t = performance.now(); m.dispatchEvent(e("click")); await Promise.resolve();
    // the host updates the visual after a selection, with the same data
    v.update({ dataViews: [all], viewport: size, type: 2 }); await shown(); pick.push(performance.now() - t); counts.selection = [made.elements, made.attributes];
    chosen = [];  v.update({ dataViews: [all], viewport: size, type: 2 });
  }
  Array.prototype.forEach.call(el.querySelectorAll("div"), function (d) { d.dispatchEvent(new MouseEvent("mouseleave")); });
  var same = [];
  for (i = 0; i < runs; i++) { await rest(); t = performance.now(); v.update({ dataViews: [all], viewport: size, type: 2 }); same.push(performance.now() - t); }
  if (canon(el) !== drawn) { throw new Error("after its updates the visual shows something else than at first"); }
  var after = el.innerHTML;
  document.body.removeChild(el);
  return { ms: [load, first[0], first[1], filter[0], filter[1], median(lively), pick.length ? median(pick) : null, resized[1], setting[1], hover.length ? median(hover) : null, median(same)],
    counts: counts, texts: texts, marks: marks.length, bytes: c.js.length, picture: picture, after: after };
}
(async function () {
  var n = Number(location.hash.slice(1).split("/")[0]), runs = Number(location.hash.split("/")[1]);
  for (var i = 0; i < n; i++) {
    var r;
    try { r = await measure(await (await fetch("/case/" + i)).json(), runs); } catch (e) { r = { error: String(e && e.stack || e) }; }
    await fetch("/done/" + i, { method: "POST", body: JSON.stringify(r) });
  }
})();
</script></body>"##;

/// A browser that is stopped when it is no longer needed.
struct Browser(Child);

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn request(c: &TcpStream) -> std::io::Result<(String, Vec<u8>)> {
    let mut r = BufReader::new(c);
    let mut line = String::new();
    r.read_line(&mut line)?;
    let path = line.split(' ').nth(1).unwrap_or("/").to_string();
    let mut length = 0usize;
    loop {
        let mut h = String::new();
        if r.read_line(&mut h)? == 0 || h.trim().is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':')
            && k.eq_ignore_ascii_case("content-length")
        {
            length = v.trim().parse().unwrap_or(0);
        }
    }
    let mut body = vec![0; length.min(MAX_BODY)];
    r.read_exact(&mut body)?;
    Ok((path, body))
}

fn answer(mut c: &TcpStream, kind: &str, body: &[u8]) -> std::io::Result<()> {
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    c.write_all(head.as_bytes())?;
    c.write_all(body)
}

/// Runs the cases one after the other in `browser`, a Chromium.
pub fn run(browser: &Path, cases: &[Case], opts: &Opts) -> Result<Vec<Measured>, String> {
    let said = |e: std::io::Error| format!("the page's server: {e}");
    if let Some(dir) = &opts.snapshots {
        let put = |name: &str, text: &str| std::fs::write(dir.join(name), text).map_err(said);
        put("page.html", PAGE)?;
        for c in cases {
            let name = c.visual.replace(", ", "-");
            put(&format!("case-{name}-{}.json", c.points), &c.json().to_string())?;
        }
    }
    let server = TcpListener::bind(("127.0.0.1", 0)).map_err(said)?;
    server.set_nonblocking(true).map_err(said)?;
    let address = server.local_addr().map_err(said)?;
    let profile = bicraft_env::scratch::Scratch::new("visuals-speed").map_err(said)?;
    let child = Command::new(browser)
        .args(["--headless", "--no-sandbox", "--disable-gpu", "--no-first-run"])
        .args([
            "--disable-frame-rate-limit",
            "--disable-gpu-vsync",
            "--mute-audio",
        ])
        .args([
            "--disable-extensions",
            "--disable-component-update",
            "--disable-background-networking",
        ])
        .arg(format!("--user-data-dir={}", profile.path().display()))
        .arg("--remote-debugging-port=0")
        .arg(format!("http://{address}/#{}/{}", cases.len(), opts.runs))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{}: {e}", browser.display()))?;
    let browser = Browser(child);
    let out = serve(&server, cases, opts);
    drop(browser);
    out
}

fn serve(server: &TcpListener, cases: &[Case], opts: &Opts) -> Result<Vec<Measured>, String> {
    let mut out = Vec::new();
    let mut since = Instant::now();
    while out.len() < cases.len() {
        let Ok((c, _)) = server.accept() else {
            if since.elapsed() > PATIENCE {
                let name = cases.get(out.len()).map_or("", |c| c.visual.as_str());
                return Err(format!("{name}: the browser gave no answer"));
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        };
        let _ = c.set_nonblocking(false);
        let _ = c.set_read_timeout(Some(Duration::from_secs(20)));
        // (a connection the browser opened ahead and gave up)
        let Ok((path, body)) = request(&c) else { continue };
        let at = |p: &str| path.strip_prefix(p).and_then(|n| n.parse::<usize>().ok());
        let sent = if let Some(case) = at("/case/").and_then(|i| cases.get(i)) {
            answer(&c, "application/json", case.json().to_string().as_bytes())
        } else if let Some(case) = at("/done/").and_then(|i| cases.get(i)) {
            let r: Value = serde_json::from_slice(&body).map_err(|e| format!("{}: {e}", case.visual))?;
            out.push(measured(case, &r, opts)?);
            since = Instant::now();
            answer(&c, "text/plain", b"")
        } else {
            answer(&c, "text/html; charset=utf-8", PAGE.as_bytes())
        };
        // (the page asks again, or the time runs out)
        let _ = sent;
    }
    Ok(out)
}

fn measured(case: &Case, r: &Value, opts: &Opts) -> Result<Measured, String> {
    if let Some(e) = r["error"].as_str() {
        return Err(format!("{} over {} rows: {e}", case.visual, case.points));
    }
    if let Some(dir) = &opts.pictures {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        for (part, name) in [("picture", "svg"), ("after", "after.svg")] {
            let file = dir.join(format!(
                "{}-{}.{name}",
                case.visual.replace(", ", "-"),
                case.points
            ));
            std::fs::write(&file, r[part].as_str().unwrap_or_default())
                .map_err(|e| format!("{}: {e}", file.display()))?;
        }
    }
    let counts = |k: &str| format!("{}/{}", r["counts"][k][0], r["counts"][k][1]);
    Ok(Measured {
        visual: case.visual.clone(),
        points: case.points,
        given: case.given,
        ms: r["ms"]
            .as_array()
            .into_iter()
            .flatten()
            .map(Value::as_f64)
            .collect(),
        made: format!(
            "{} marks, {} texts; elements/attributes: first {}, filter {}, selection {}; script {} bytes",
            r["marks"],
            r["texts"],
            counts("first"),
            counts("filter"),
            counts("selection"),
            r["bytes"]
        ),
    })
}
