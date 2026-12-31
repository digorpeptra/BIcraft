//! The reading direction of BIcraft's visuals (docs/dev/community-visuals.md "Reading
//! direction", G274): each packaged visual run under Node with a stand-in host and document (the
//! default drawn as before, right to left, the setting that follows the host's language, the
//! keys, the format pane), and the TypeScript mirror against the renderer's over every golden
//! case. The Node parts print a note and pass when Node is not on the PATH. The setting saved in a
//! report is in `own_visual_interactions_tests.rs`.

use bicraft_engine::{bvis as visuals, chart_pack as pack, spec_visual};
use bicraft_render::{bvis, chart_pack, spec};
use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, has_node, package_json, same};
use crate::tempdir::TempDir;

/// Runs `script` under Node and returns the JSON it writes to its first argument.
pub(crate) fn node(name: &str, script: &str, input: Option<&Value>) -> Value {
    let dir = TempDir::new(name);
    let (path, out, given) = (dir.join("run.js"), dir.join("out.json"), dir.join("in.json"));
    std::fs::write(&path, script).unwrap();
    std::fs::write(&given, input.unwrap_or(&Value::Null).to_string()).unwrap();
    let o = std::process::Command::new("node")
        .arg(&path)
        .arg(&out)
        .arg(&given)
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "node failed: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap()
}

/// Every packaged visual as `PLUGINS[kind]`.
pub(crate) fn plugins() -> String {
    let mut packages: Vec<(&str, &str, Vec<u8>)> = vec![(
        "spec",
        spec_visual::SPEC_GUID,
        spec_visual::package_bytes().unwrap(),
    )];
    for d in visuals::DEFS {
        packages.push((d.kind, d.guid, visuals::package_bytes(d.kind).unwrap()));
    }
    for d in pack::VISUALS {
        packages.push((d.kind, d.guid, pack::package_bytes(d).unwrap()));
    }
    let mut js = String::new();
    for (kind, guid, bytes) in packages {
        let pkg = package_json(guid, &bytes);
        js.push_str(pkg["content"]["js"].as_str().unwrap());
        js.push_str(&format!("\nPLUGINS[{kind:?}] = {guid}.default;\n"));
    }
    js
}

/// One data view a visual (`CASES`), each with its plugin's name.
pub(crate) const VIEWS: &str = r##"
var SPEC = JSON.stringify({ x: { title: "Kind" }, y: { title: "Amount" }, marks: [{ type: "bar", y: "value", name: "Sales" }, { type: "line", y: "value.1", name: "Cost" }] });
var K = ["North", "South", "\u05d0\u05d1 (12)"];
var DAYS = [new Date(2024, 0, 1), new Date(2024, 0, 2), new Date(2024, 0, 3)];
var CASES = {
  spec: { cats: [col("Kind", "category", K)], vals: [col("Sales", "values", [3, 5, 4]), col("Cost", "values", [2, 1, 3])], objects: { spec: { json: SPEC } } },
  histogram: { cats: [col("Score", "values", [1, 2, 2, 9])], vals: [], objects: { bins: { count: 4 } } },
  bullet: { cats: [col("Kind", "category", K)], vals: [col("Sales", "value", [60, 80, 30]), col("Goal", "target", [70, 70, 70])] },
  box_plot: { cats: [col("Kind", "category", ["North", "North", "South", "South"]), col("Item", "sample", ["a", "b", "a", "b"])], vals: [col("Sales", "value", [1, 4, 2, 8])] },
  dumbbell: { cats: [col("Kind", "category", K)], vals: [col("Before", "start", [10, 20, 30]), col("After", "end", [40, 50, 35])] },
  org: { cats: [col("Id", "id", ["a", "b", "c"]), col("Parent", "parent", [null, "a", "a"]), col("Label", "label", ["Root", "North", "South"])], vals: [col("Heads", "value", [1, 2, 3])] },
  venn: { cats: [col("Item", "item", ["1", "2", "2", "3"]), col("Set", "set", ["North", "North", "South", "South"])], vals: [] },
  map: { cats: [col("Place", "location", ["Paris", "Lyon"]), col("Part", "legend", ["North", "South"])], vals: [col("Sales", "value", [1, 3])] },
  ring: { cats: [col("Kind", "category", ["North", "South"])], vals: [col("Sales", "value", [3, 1])], objects: { labels: { place: "legend", figures: "none" } } },
  mekko: { cats: [col("Kind", "category", ["North", "North", "South"]), col("Part", "series", ["x1", "y1", "x1"])], vals: [col("Sales", "value", [1, 3, 2])] },
  calendar: { cats: [col("Day", "date", [new Date(2024, 0, 2), new Date(2024, 5, 3)], "yyyy-MM-dd")], vals: [col("Sales", "value", [7, 9])] },
  sankey: { cats: [col("From", "source", ["North", "North"]), col("To", "destination", ["South", "West"])], vals: [col("Flow", "weight", [1, 2])] },
  scatter: { cats: [col("Name", "details", ["p", "q", "r"]), col("Part", "legend", ["x1", "x1", "y1"])], vals: [col("Price", "x", [1, 2, 3]), col("Margin", "y", [3, 1, 2])] },
  linearea: { cats: [col("Day", "axis", DAYS, "yyyy-MM-dd")], vals: [col("Sales", "value", [5, 7, 6])] },
  waterfall: { cats: [col("Kind", "category", K)], vals: [col("Sales", "values", [10, -4, 6])] },
  gauge: { cats: [col("Day", "trend", DAYS, "yyyy-MM-dd")], vals: [col("Sales", "value", [50, 60, 72]), col("Goal", "target", [80, 80, 80]), col("Low", "min", [0, 0, 0]), col("High", "max", [100, 100, 100])] },
  card: { cats: [col("Kind", "category", K)], vals: [col("Sales", "values", [10, 4, 6])] },
  slicer: { cats: [col("Kind", "field", K)], vals: [], objects: { items: { mode: "buttons" } } },
  matrix: { cats: [], vals: [], matrix: true },
  gauge_bullet: { plugin: "gauge", cats: [], vals: [col("Sales", "value", [72]), col("Low", "min", [0]), col("High", "max", [100])], objects: { gauge: { style: "bullet" } } },
  waterfall_horizontal: { plugin: "waterfall", cats: [col("Kind", "category", K)], vals: [col("Sales", "values", [10, 4, 6])], objects: { waterfall: { orientation: "horizontal" } } }
};
// a matrix data view: K by two years
function matrixView(objects) {
  var kind = col("Kind", "Rows", []).source, year = col("Year", "Columns", []).source, sales = col("Sales", "Values", []).source;
  var rows = K.map(function (k, i) { return { level: 0, value: k, values: { 0: { value: 11 + i }, 1: { value: 21 + i } } }; });
  return { metadata: { columns: [kind, year, sales], objects: objects }, matrix: { valueSources: [sales],
    rows: { levels: [{ sources: [kind] }], root: { children: rows } },
    columns: { levels: [{ sources: [year] }], root: { children: [{ level: 0, value: 2024 }, { level: 0, value: 2025 }] } } } };
}
"##;

/// What each visual draws, in each direction and for two hosts' languages: its elements in
/// drawing order with their attributes, its format pane's row, and the point Left moves to.
const CASES: &str = r##"
var focused = null;
El.prototype.focus = function () { focused = this; };
function drawn(c, locale, direction) {
  var root = new El("div"); var host = makeHost(locale); host.cats = c.cats.length ? c.cats : undefined;
  var classes = {};
  var v = PLUGINS[c.plugin].create({ element: root, host: host });
  root.children[0].classList = { toggle: function (k, on) { classes[k] = !!on; }, add: function () {} };
  var objects = Object.assign({}, c.objects || {});
  if (direction) { objects.style = { direction: direction }; }
  v.update({ dataViews: [c.matrix ? matrixView(objects) : dataView(c.cats, c.vals, objects)], viewport: { width: 600, height: 300 } });
  var svg = root.all("svg")[0];
  var els = svg.children.filter(function (e) { return e.tagName !== "defs"; });
  var points = els.filter(function (e) { return e.attrs.tabindex === "0" && e.attrs.role !== "button"; });
  var moves = {};
  ["ArrowLeft", "ArrowRight", "ArrowUp", "ArrowDown"].forEach(function (key) {
    focused = null;
    if (points.length > 1) { fire(points[1], "keydown", { key: key }); }
    moves[key] = points.length > 1 ? points.indexOf(focused) - 1 : null;
  });
  fire(points[0], "mousemove");
  var tip = host.items; fire(points[0], "click");
  var style = v.getFormattingModel().cards.filter(function (k) { return k.uid === "style"; })[0];
  var rows = [].concat.apply([], style.groups.map(function (g) { return g.slices; })).filter(function (s) { return s.uid === "style_direction"; });
  return {
    // each gradient and shadow has an id of its own
    els: els.map(function (e) {
      ["fill", "filter"].forEach(function (k) { if (/^url/.test(e.attrs[k])) { e.attrs[k] = "url"; } });
      return { t: e.tagName, a: e.attrs, s: e.textContent };
    }),
    turned: !!classes["bicraft-rtl"], moves: moves, tip: tip, selected: host.sel.length,
    row: rows.map(function (s) { return [s.displayName, s.control.type, s.control.properties.value.value, s.control.properties.items.map(function (i) { return i.displayName; })]; })
  };
}
var out = {};
Object.keys(CASES).forEach(function (name) {
  var c = CASES[name]; c.plugin = c.plugin || name;
  out[name] = {
    unset: drawn(c, "en-US", ""), unset_ar: drawn(c, "ar-SA", ""), ltr: drawn(c, "ar-SA", "ltr"), auto_en: drawn(c, "en-US", "auto"),
    rtl: drawn(c, "en-US", "rtl"), auto_ar: drawn(c, "ar-SA", "auto"), auto_he: drawn(c, "he-IL", "auto"), fr: drawn(c, "fr-FR", "rtl")
  };
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

fn num(e: &Value, k: &str) -> f64 {
    e["a"][k].as_str().and_then(|s| s.parse().ok()).unwrap_or(0.0)
}

/// The left and right ends of a drawn element (a text's width is estimated).
fn span(e: &Value) -> (f64, f64) {
    match e["t"].as_str().unwrap() {
        "rect" => (num(e, "x"), num(e, "x") + num(e, "width")),
        "circle" => (num(e, "cx") - num(e, "r"), num(e, "cx") + num(e, "r")),
        "line" => (num(e, "x1").min(num(e, "x2")), num(e, "x1").max(num(e, "x2"))),
        "text" => {
            let w = e["s"].as_str().unwrap().chars().count() as f64 * num(e, "font-size") * 0.55;
            let x = num(e, "x");
            let rtl = e["a"]["direction"] == "rtl";
            match e["a"]["text-anchor"].as_str().unwrap() {
                "middle" => (x - w / 2.0, x + w / 2.0),
                "start" if !rtl => (x, x + w),
                "end" if rtl => (x, x + w),
                _ => (x - w, x),
            }
        }
        _ => {
            // a polygon, a polyline or a rounded bar's path (its commands' absolute x)
            let text = e["a"]["points"].as_str().map(str::to_string);
            let xs: Vec<f64> = match &text {
                Some(p) => p
                    .split(' ')
                    .filter_map(|q| q.split(',').next()?.parse().ok())
                    .collect(),
                None => e["a"]["d"]
                    .as_str()
                    .unwrap()
                    .split(['M', 'H'])
                    .skip(1)
                    .filter_map(|q| {
                        q.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-'))
                            .next()?
                            .parse()
                            .ok()
                    })
                    .collect(),
            };
            (
                xs.iter().copied().fold(f64::INFINITY, f64::min),
                xs.iter().copied().fold(f64::NEG_INFINITY, f64::max),
            )
        }
    }
}

/// The element `key` names: a text by what it says, or (`@…`) a data point by the start of its
/// accessible name, or (`#…`) the legend mark on the line of that text.
fn find<'a>(run: &'a Value, key: &str) -> Result<&'a Value, String> {
    let els = run["els"].as_array().unwrap();
    let found = if let Some(label) = key.strip_prefix('@') {
        els.iter().find(|e| {
            e["a"]["aria-label"]
                .as_str()
                .is_some_and(|l| l.starts_with(label))
        })
    } else if let Some(text) = key.strip_prefix('#') {
        let named = find(run, text)?;
        let y = num(named, "y");
        els.iter().find(|e| {
            let square = e["t"] == "rect"
                && num(e, "width") == 10.0
                && num(e, "height") == 10.0
                && (num(e, "y") + 5.0 - y).abs() < 1.0;
            let disc = e["t"] == "circle" && num(e, "r") == 5.0 && (num(e, "cy") - y).abs() < 1.0;
            (square || disc) && (span(e).0 - span(named).0).abs() < 60.0
        })
    } else {
        els.iter().find(|e| e["t"] == "text" && e["s"] == key)
    };
    found.ok_or_else(|| {
        let texts: Vec<&Value> = els
            .iter()
            .map(|e| {
                if e["t"] == "text" {
                    &e["s"]
                } else {
                    &e["a"]["aria-label"]
                }
            })
            .collect();
        format!("no `{key}` in {texts:?}")
    })
}

/// For each visual, pairs whose first is wholly at the left of the second from left to right,
/// and wholly at its right from right to left.
const TURNED: &[(&str, &[(&str, &str)])] = &[
    // the value axis, the categories in order, the legend's mark beside its text and its items
    (
        "spec",
        &[
            ("0", "North"),
            ("North", "South"),
            ("#Sales", "Sales"),
            ("Sales", "Cost"),
        ],
    ),
    (
        "histogram",
        &[("@Score: 1 – 3", "@Score: 7 – 9"), ("0", "@Score: 1 – 3")],
    ),
    ("bullet", &[("North", "@Kind: North")]),
    ("box_plot", &[("North", "South"), ("0", "North")]),
    (
        "dumbbell",
        &[
            ("North", "@Kind: North"),
            ("#Before", "Before"),
            ("Before", "After"),
        ],
    ),
    ("org", &[("North", "South")]),
    ("venn", &[("North", "South")]),
    // (its legend turns, the world does not)
    ("map", &[("North", "South")]),
    // (its legend too; the parts still go clockwise)
    ("ring", &[("#North", "North")]),
    (
        "mekko",
        &[
            ("North", "South"),
            ("0%", "@Kind: North"),
            ("#x1", "x1"),
            ("x1", "y1"),
        ],
    ),
    (
        "calendar",
        &[
            ("Jan", "Feb"),
            ("Mon", "@Day: 2024-01-02"),
            ("@Day: 2024-01-02", "@Day: 2024-06-03"),
        ],
    ),
    ("sankey", &[("@Node: North", "@Node: South")]),
    (
        "scatter",
        &[("@Name: p", "@Name: r"), ("#x1", "x1"), ("x1", "y1")],
    ),
    ("linearea", &[("@Day: 2024-01-01", "@Day: 2024-01-03")]),
    (
        "waterfall",
        &[("@Kind: North", "@Kind: South"), ("0", "@Kind: North")],
    ),
    (
        "waterfall_horizontal",
        &[("North", "@Kind: North"), ("@Kind: North", "@Kind: South")],
    ),
    ("gauge", &[("@Day: 2024-01-01", "@Day: 2024-01-02")]),
    ("gauge_bullet", &[("0", "100")]),
    ("slicer", &[("North", "South")]),
    ("matrix", &[("North", "11"), ("11", "21"), ("2024", "2025")]),
    ("card", &[("North", "South"), ("@Kind: North", "@Kind: South")]),
];

#[test]
fn every_visual_turns_and_is_drawn_as_before_until_it_does() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the visuals are not turned (development check)");
        return;
    }
    let got = node("direction", &format!("{DOM}{}{VIEWS}{CASES}", plugins()), None);
    let mut errors = Vec::new();
    for (name, pairs) in TURNED {
        let run = &got[*name];
        // a report that does not set it: nothing changes, whatever the host's language
        let unset = &run["unset"];
        assert_eq!(unset["turned"], false, "{name}");
        assert!(
            unset["els"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["a"]["direction"].is_null()),
            "{name}: a base direction without the setting"
        );
        for other in ["unset_ar", "ltr", "auto_en"] {
            assert_eq!(run[other]["els"], unset["els"], "{name}: {other}");
            assert_eq!(run[other]["moves"], unset["moves"], "{name}: {other}");
        }
        // the setting that follows the language is right to left for Arabic and Hebrew
        let rtl = &run["rtl"];
        assert_eq!(rtl["turned"], true, "{name}");
        for other in ["auto_ar", "auto_he"] {
            assert_eq!(run[other]["els"], rtl["els"], "{name}: {other}");
        }
        for (a, b) in *pairs {
            let ends = |run: &Value| Ok::<_, String>((span(find(run, a)?), span(find(run, b)?)));
            match (ends(unset), ends(rtl)) {
                (Ok(before), Ok(after)) => {
                    if before.0.1 > before.1.0 + 1.0 {
                        errors.push(format!("{name}: {a} not at the left of {b}: {before:?}"));
                    }
                    if after.0.0 < after.1.1 - 1.0 {
                        errors.push(format!("{name}: {a} not at the right of {b}: {after:?}"));
                    }
                }
                (Err(e), _) | (_, Err(e)) => errors.push(format!("{name}: {e}")),
            }
        }
        // every text keeps its letters and reads in its own direction
        let texts = |run: &Value| -> Vec<Value> {
            run["els"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|e| e["t"] == "text")
                .cloned()
                .collect()
        };
        for (p, q) in texts(unset).iter().zip(texts(rtl)) {
            let s = p["s"].as_str().unwrap();
            assert_eq!(q["s"], s, "{name}");
            let want = if s.starts_with('א') { "rtl" } else { "ltr" };
            assert_eq!(q["a"]["direction"], want, "{name}: {s}");
        }
        // Left goes where Right went, and nothing else changes for the reader
        let (was, now) = (&unset["moves"], &rtl["moves"]);
        assert_eq!(now["ArrowLeft"], was["ArrowRight"], "{name}");
        assert_eq!(now["ArrowRight"], was["ArrowLeft"], "{name}");
        assert_eq!(now["ArrowDown"], was["ArrowDown"], "{name}");
        assert_eq!(rtl["tip"], unset["tip"], "{name}");
        assert_eq!(rtl["selected"], unset["selected"], "{name}");
        // the format pane's row
        let row = |direction: &str| {
            json!([[
                "Reading direction",
                "Dropdown",
                direction,
                ["Left to right", "Right to left", "Follow the language"]
            ]])
        };
        assert_eq!(unset["row"], row("ltr"), "{name}");
        assert_eq!(rtl["row"], row("rtl"), "{name}");
        assert_eq!(run["auto_ar"]["row"], row("auto"), "{name}");
        assert_eq!(
            run["fr"]["row"],
            json!([[
                "Sens de lecture",
                "Dropdown",
                "rtl",
                ["De gauche à droite", "De droite à gauche", "Suivre la langue"]
            ]]),
            "{name}"
        );
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
    // the dial is read clockwise in every language: its ends stay where they are
    let gauge = &got["gauge"];
    for end in ["0", "100"] {
        assert_eq!(
            find(&gauge["rtl"], end).map(span),
            find(&gauge["unset"], end).map(span)
        );
    }
    let all: Vec<&str> = TURNED.iter().map(|t| t.0).collect();
    for k in chart_pack::KINDS.iter().chain(bvis::KINDS).chain(&["spec"]) {
        assert!(all.contains(k), "{k} is not turned here");
    }
}

/// Every golden case turned, by the TypeScript and by the renderer: the same drawing, and not
/// the one from left to right.
#[test]
fn the_renderer_turns_every_layout_as_the_typescript_does() {
    let mut input = Vec::new();
    let mut want = Vec::new();
    let mut changed = 0;
    let mut add = |family: &str, kind: &str, name: &str, given: Value, plain: Value, turned: Value| {
        changed += usize::from(plain != turned);
        input.push(json!({"family": family, "kind": kind, "input": given}));
        want.push((name.to_string(), turned));
    };
    let of_pack = crate::chart_pack_tests::cases()
        .into_iter()
        .chain(crate::waterfall_gauge_tests::cases());
    for (i, (name, kind, plain, w, h)) in of_pack.enumerate() {
        let mut data = plain.clone();
        if !data["options"].is_object() {
            data["options"] = json!({});
        }
        // half of them through the language
        data["options"]["styleDirection"] = json!(if i % 2 == 0 { "rtl" } else { "auto" });
        data["locale"] = json!("ar-SA");
        let draw = |v: &Value| chart_pack::layout(kind, v, w, h).json();
        let given = json!({"data": data, "w": w, "h": h});
        add("pack", kind, name, given, draw(&plain), draw(&data));
    }
    for (name, kind, data, opts, w, h) in crate::bvis_tests::cases() {
        let mut turned = if opts.is_object() { opts.clone() } else { json!({}) };
        if !turned["style"].is_object() {
            turned["style"] = json!({});
        }
        turned["style"]["direction"] = json!("rtl");
        let draw = |o: &Value| bvis::layout_json(kind, &bvis::Data::from_json(&data), o, w, h);
        let given = json!({"data": data, "opts": turned, "w": w, "h": h});
        add("bvis", kind, name, given, draw(&opts), draw(&turned));
    }
    for (name, given, data, w, h) in crate::spec_visual_tests::cases() {
        let mut turned = given.clone();
        if spec::parse(&given).is_err() {
            continue;
        }
        if !turned["style"].is_object() {
            turned["style"] = json!({});
        }
        turned["style"]["direction"] = json!("rtl");
        let draw = |s: &Value| {
            let d = spec::SpecData::from_json(&data);
            let (_, hits) = spec::layout_hits(&spec::parse(s).unwrap(), &d, w, h, &Value::Null);
            let at: Vec<Value> = hits
                .iter()
                .filter_map(|h| h.at)
                .map(|(x, y)| json!([x, y]))
                .collect();
            json!([spec::layout_json(&spec::parse(s).unwrap(), &d, w, h), at])
        };
        let input = json!({"data": data, "spec": turned, "w": w, "h": h});
        add("spec", "spec", name, input, draw(&given), draw(&turned));
    }
    assert!(
        changed * 10 > want.len() * 9,
        "{changed} of {} cases turned",
        want.len()
    );
    if !has_node() {
        eprintln!("note: node is not on the PATH; the TypeScript mirror is not compared (development check)");
        return;
    }
    let mut js = format!(
        "var fs = require('fs'); var P = {}\nvar S = {}\nvar B = {{}};\n",
        pack::layout_script().unwrap(),
        spec_visual::layout_script().unwrap()
    );
    for d in visuals::DEFS {
        js.push_str(&format!(
            "B[{:?}] = {}\n",
            d.kind,
            visuals::layout_script(d.kind).unwrap()
        ));
    }
    js.push_str(
        "var out = JSON.parse(fs.readFileSync(process.argv[3], 'utf8')).map(function (c) {
           var i = c.input;
           if (c.family === 'pack') { var o = P.layout(c.kind, i.data, i.w, i.h); return { prims: o.prims, hits: o.hits, legend: o.legend }; }
           if (c.family === 'bvis') { var M = B[c.kind]; return M.turn(M.layoutSaid(M.layout, M.dataFromJson(i.data), i.opts, i.w, i.h, { units: [], hits: [] }), i.opts, '', i.w); }
           var hits = [];
           var prims = S.layout(S.parse(i.spec), S.dataFromJson(i.data), i.w, i.h, hits);
           return [prims, hits.filter(function (h) { return typeof h.x === 'number'; }).map(function (h) { return [h.x, h.y]; })];
         });
         fs.writeFileSync(process.argv[2], JSON.stringify(out));\n",
    );
    let got = node("direction-golden", &js, Some(&Value::Array(input)));
    let errors: Vec<String> = want
        .iter()
        .zip(got.as_array().unwrap())
        .filter_map(|((name, want), ts)| same(ts, want, name).err())
        .collect();
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}
