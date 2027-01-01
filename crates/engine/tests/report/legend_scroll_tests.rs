//! The legends of BIcraft's visuals that scroll (docs/dev/render.md "Legends",
//! G315), as Power BI runs them: a chart pack visual, the dumbbell and the Spec visual, packaged and
//! run under Node with a stand-in host and document, scrolled by the wheel, the keys and the bar.
//! And the legend each layout says is out of view, in the TypeScript as in the Rust. Both print a
//! note and pass when Node is not on the PATH.

use bicraft_render::{bvis, spec};
use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, has_node, same};
use crate::direction_tests::{node, plugins};

const CASES: &str = r##"
var NAMES = []; for (var i = 0; i < 12; i++) { NAMES.push("Name " + String.fromCharCode(65 + i) + " of a long item"); }
var SPEC = JSON.stringify({ marks: [{ type: "bar", y: "value", color: { field: "category" } }] });
var long = "of a rather long name that needs room";
var CASES = {
  mekko: { cats: [col("Kind", "category", NAMES.map(function () { return "a"; })), col("Part", "series", NAMES)], vals: [col("Sales", "value", NAMES.map(function () { return 10; }))] },
  spec: { cats: [col("Kind", "category", NAMES)], vals: [col("Sales", "values", NAMES.map(function () { return 10; }))], objects: { spec: { json: SPEC } } },
  dumbbell: { cats: [col("Kind", "category", ["k"])], vals: [col("Name A " + long, "start", [1]), col("Name L " + long, "end", [5])] }
};
// the focus, and the listeners a drag puts on the document
document.activeElement = null; document.on = {};
El.prototype.focus = function () { document.activeElement = this; };
document.addEventListener = function (t, f) { document.on[t] = f; };
document.removeEventListener = function (t) { delete document.on[t]; };
var out = {};
Object.keys(CASES).forEach(function (kind) {
  ["ltr", "rtl"].forEach(function (direction) {
    var c = CASES[kind], root = new El("div"), host = makeHost("fr-FR"); host.cats = c.cats;
    var v = PLUGINS[kind].create({ element: root, host: host });
    var view = dataView(c.cats, c.vals, Object.assign({ style: { direction: direction } }, c.objects || {}));
    v.update({ dataViews: [view], viewport: { width: 300, height: 220 } });
    var svg = function () { return root.all("svg")[0]; };
    var bar = function () { return svg().all("rect").filter(function (e) { return e.attrs.role === "scrollbar"; })[0]; };
    // the legend's names: those in its row
    var state = function () {
      var b = bar(), y = +b.attrs.y;
      var row = svg().all("text").filter(function (t) { return Math.abs(+t.attrs.y - y) < 14; }).map(function (t) { return t.textContent; });
      return { now: +b.attrs["aria-valuenow"], max: +b.attrs["aria-valuemax"], names: row, label: b.attrs["aria-label"], says: b.attrs["aria-valuetext"], selected: host.sel.length };
    };
    var r = { start: state() };
    var over = { clientX: 1 + 150, clientY: 2 + (+bar().attrs.y) - 6, deltaX: 0, deltaMode: 0 };
    // a wheel elsewhere is the page's
    var kept = 0; fire(root.children[0], "wheel", Object.assign({}, over, { clientY: 200, deltaY: 5000, preventDefault: function () { kept++; } }));
    r.elsewhere = [state().now, kept];
    fire(root.children[0], "wheel", Object.assign({}, over, { deltaY: 5000, preventDefault: function () { kept++; } }));
    r.wheel = state(); r.taken = kept;
    // at its end the wheel is the page's again
    fire(root.children[0], "wheel", Object.assign({}, over, { deltaY: 5000, preventDefault: function () { kept++; } }));
    r.past = [state().now, kept];
    fire(svg().children.filter(function (e) { return e.attrs["data-row"] !== undefined; })[0], "click");
    var chosen = host.sel.length;
    bar().focus();
    fire(bar(), "keydown", { key: "Home" }); r.home = state();
    r.focus = document.activeElement === bar();
    fire(bar(), "keydown", { key: direction === "rtl" ? "ArrowLeft" : "ArrowRight" }); r.arrow = state().now;
    fire(bar(), "keydown", { key: "Home" });
    // a drag of the thumb to the other end, then a click on the bar, which selects nothing
    var thumb = svg().all("rect").filter(function (e) { return e.attrs["pointer-events"] === "none" && e.attrs.y === bar().attrs.y; })[0];
    var x = 1 + (+thumb.attrs.x) - (+bar().attrs.x) + 2, far = direction === "rtl" ? -1000 : 1000;
    fire(bar(), "mousedown", { clientX: x }); document.on.mousemove({ clientX: x + far }); document.on.mouseup();
    fire(bar(), "click"); r.drag = state(); r.kept = host.sel.length === chosen && chosen > 0; r.let_go = Object.keys(document.on).length;
    // new data that fits its row: no bar
    v.update({ dataViews: [view], viewport: { width: 3000, height: 220 } });
    r.wide = bar() ? 1 : 0;
    out[kind + "_" + direction] = r;
  });
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

#[test]
fn legends_scroll_by_wheel_keys_and_drag_in_the_packaged_visuals() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the visuals' legends are not scrolled (development check)");
        return;
    }
    let out = node("legend-scroll", &format!("{DOM}{}{CASES}", plugins()), None);
    let mut errors = Vec::new();
    for (name, r) in out.as_object().unwrap() {
        let mut check = |what: &str, ok: bool| {
            if !ok {
                errors.push(format!("{name}: {what}: {r}"));
            }
        };
        let count = if name.starts_with("dumbbell") { 2 } else { 12 };
        let shows = |s: &Value, t: &str| {
            s["names"]
                .as_array()
                .unwrap()
                .iter()
                .any(|n| n.as_str().unwrap().starts_with(t))
        };
        let marked = |s: &Value| {
            let l = s["names"].as_array().unwrap();
            let n = l
                .iter()
                .filter(|n| n.as_str().unwrap().starts_with("Name"))
                .count();
            l.contains(&json!(format!("+{}", count - n)))
        };
        let (start, end) = (&r["start"], &r["wheel"]);
        check(
            "starts at the first",
            shows(start, "Name A") && !shows(start, "Name L") && marked(start),
        );
        check("the bar is named", start["label"] == "Faire défiler la légende");
        check(
            "says how many",
            start["says"].as_str().unwrap().ends_with(&format!("/ {count}")),
        );
        check("a wheel elsewhere", r["elsewhere"] == json!([0, 0]));
        check(
            "the wheel goes to the last",
            shows(end, "Name L") && !shows(end, "Name A") && marked(end) && end["now"] == end["max"],
        );
        check("the wheel is the legend's", r["taken"] == 1);
        check(
            "at its end the wheel is the page's",
            r["past"] == json!([end["max"], 1]),
        );
        check("Home goes back", r["home"]["names"] == start["names"]);
        check("the bar keeps the focus", r["focus"] == true);
        check("an arrow moves by one", r["arrow"] == 1);
        check("the thumb drags to the last", r["drag"]["names"] == end["names"]);
        check(
            "the bar leaves the selection and lets go",
            r["kept"] == true && r["let_go"] == 0,
        );
        check("no bar when all fit", r["wide"] == 0);
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The dumbbell's and the Spec visual's legend out of view: their golden files hold primitives only
/// (the chart pack's holds its legends).
#[test]
fn the_typescript_legends_match_the_rust_ones() {
    if !has_node() {
        eprintln!(
            "note: node is not on the PATH; the TypeScript legends are not compared (development check)"
        );
        return;
    }
    let data = json!({"columns": [
        {"role": "category", "name": "K", "values": ["a", "b"]},
        {"role": "start", "name": "The first of two rather long names", "values": [1, 2]},
        {"role": "end", "name": "The second of two rather long names", "values": [4, 3]}]});
    let cats: Vec<String> = (0..9)
        .map(|i| format!("Category {}", "é".repeat(1 + i * 7 % 11)))
        .collect();
    let spec_of = |more: Value| {
        let mut s = json!({"marks": [{"type": "bar", "color": {"field": "category"}}]});
        s.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        s
    };
    let mut cases = Vec::new();
    for first in [0, 1, 4, 99] {
        for style in [json!({}), json!({"direction": "rtl"})] {
            cases.push(json!({"kind": "dumbbell", "data": data, "w": 260, "h": 160,
                "opts": {"style": style, "$legendFirst": first}}));
            let rows =
                json!({"categories": cats, "values": [[1, 2, 3, 4, 5, 6, 7, 8, 9]], "legendFirst": first});
            cases.push(json!({"kind": "spec", "spec": spec_of(json!({"style": style})), "data": rows, "w": 320, "h": 200}));
            // Japanese characters are twice as wide as Latin ones
            let wide: Vec<String> = ["東京都", "大阪府", "北海道", "福岡県"]
                .map(|p| format!("{p}の売上高"))
                .to_vec();
            let wide = json!({"categories": wide, "values": [[1, 2, 3, 4]], "legendFirst": first});
            cases.push(json!({"kind": "spec", "spec": spec_of(json!({"style": style})), "data": wide, "w": 400, "h": 200}));
            // in a column at one side, with the title that stays
            let side = json!({"style": style, "legendPosition": "right", "legendTitle": {"show": true, "text": "Kinds"}});
            cases.push(json!({"kind": "spec", "spec": spec_of(side), "data": rows, "w": 320, "h": 110}));
            let mut panels = rows.clone();
            panels["facets"] = json!(["x", "x", "x", "x", "y", "y", "y", "y", "y"]);
            let below = json!({"style": style, "legendPosition": "bottom", "text": {"legend": {"size": 14}}});
            cases.push(json!({"kind": "spec", "spec": spec_of(below), "data": panels, "w": 320, "h": 260}));
        }
    }
    let script = format!(
        "var D = {};\nvar S = {};\n\
         var fs = require('fs'), cases = JSON.parse(fs.readFileSync(process.argv[3], 'utf8'));\n\
         fs.writeFileSync(process.argv[2], JSON.stringify(cases.map(function (c) {{\n\
           if (c.kind === 'spec') {{ var e = {{}}; var p = S.layout(S.parse(c.spec), S.dataFromJson(c.data), c.w, c.h, undefined, undefined, e); return {{ prims: p, legend: e.legend || null }}; }}\n\
           var o = {{ units: [], hits: [] }}, d = D.dataFromJson(c.data), q = D.turn(D.layoutSaid(D.layout, d, c.opts, c.w, c.h, o), c.opts, '', c.w, o);\n\
           return {{ prims: q, legend: o.legend || null }};\n\
         }})));\n",
        bicraft_engine::bvis::layout_script("dumbbell").unwrap(),
        bicraft_engine::spec_visual::layout_script().unwrap()
    );
    let got = node("legend-match", &script, Some(&json!(cases)));
    let mut errors = Vec::new();
    for (i, c) in cases.iter().enumerate() {
        let (w, h) = (c["w"].as_f64().unwrap(), c["h"].as_f64().unwrap());
        let (prims, view) = if c["kind"] == "spec" {
            let s = spec::parse(&c["spec"]).unwrap();
            let theme = bicraft_render::look::theme_json(&[]);
            let (p, _, l) = spec::layout_scrolled(&s, &spec::SpecData::from_json(&c["data"]), w, h, &theme);
            (p, l)
        } else {
            let d = bvis::Data::from_json(&c["data"]);
            let (p, u) = bvis::layout_units("dumbbell", &d, &c["opts"], w, h).unwrap();
            (p, u.legend)
        };
        let want = json!({"prims": prims.iter().map(spec::Prim::json).collect::<Vec<_>>(),
                          "legend": view.map(|l| l.json())});
        if want["legend"].is_null() {
            errors.push(format!("case {i}: every entry fits"));
        }
        if let Err(e) = same(&got[i], &want, &format!("case {i}")) {
            errors.push(e);
        }
    }
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// A legend at one side with more entries than its column holds scrolls down in Power BI: the wheel over it, the keys,
/// and the thumb dragged down; its bar says that it stands (G1273, G315).
#[test]
fn a_legend_in_a_column_scrolls_down_in_the_packaged_visuals() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the visuals' legends are not scrolled (development check)");
        return;
    }
    let script = r##"
var NAMES = []; for (var i = 0; i < 20; i++) { NAMES.push("Kind " + String.fromCharCode(65 + i)); }
var SPEC = JSON.stringify({ marks: [{ type: "bar", y: "value", color: { field: "category" } }] });
var one = NAMES.map(function () { return "a"; }), sales = [col("Sales", "value", NAMES.map(function () { return 10; }))];
var CASES = {
  mekko: { cats: [col("Kind", "category", one), col("Part", "series", NAMES)], vals: sales, objects: { legend: { position: "Right" } } },
  "mekko, zone": { cats: [col("Kind", "category", one), col("Part", "series", NAMES)], vals: sales, objects: { idLegendZone: { side: "right", size: 30 } } },
  spec: { cats: [col("Kind", "category", NAMES)], vals: [col("Sales", "values", NAMES.map(function () { return 10; }))], objects: { spec: { json: SPEC }, legend: { position: "Right" } } }
};
document.activeElement = null; document.on = {};
El.prototype.focus = function () { document.activeElement = this; };
document.addEventListener = function (t, f) { document.on[t] = f; };
document.removeEventListener = function (t) { delete document.on[t]; };
var out = {};
Object.keys(CASES).forEach(function (name) {
  ["ltr", "rtl"].forEach(function (direction) {
    var c = CASES[name], root = new El("div"), host = makeHost("en-US"); host.cats = c.cats;
    var v = PLUGINS[name.split(",")[0]].create({ element: root, host: host });
    var view = dataView(c.cats, c.vals, Object.assign({ style: { direction: direction } }, c.objects));
    v.update({ dataViews: [view], viewport: { width: 500, height: 260 } });
    var svg = function () { return root.all("svg")[0]; };
    var bar = function () { return svg().all("rect").filter(function (e) { return e.attrs.role === "scrollbar"; })[0]; };
    var shown = function () { var b = bar(); return svg().all("text").filter(function (t) { return /^Kind [A-Z]$/.test(t.textContent) && Math.abs(+t.attrs.x - b.attrs.x) < (/zone/.test(name) ? 170 : 70); }).map(function (t) { return t.textContent; }); };
    var r = out[name + " " + direction] = { bar: bar() ? 1 : 0 };
    if (!bar()) { return; }
    r.stands = [bar().attrs["aria-orientation"], +bar().attrs.height > 4 * +bar().attrs.width];
    r.first = shown()[0];
    var entry = svg().all("text").filter(function (t) { return t.textContent === "Kind B"; })[0], over = { clientX: 1 + (+entry.attrs.x), clientY: 2 + (+bar().attrs.y) + 20, deltaX: 0, deltaMode: 0, preventDefault: function () {} };
    fire(root.children[0], "wheel", Object.assign({}, over, { deltaY: 5000 })); r.wheel = shown().pop();
    bar().focus(); fire(bar(), "keydown", { key: "Home" }); fire(bar(), "keydown", { key: "ArrowDown" }); r.down = shown()[0];
    fire(bar(), "keydown", { key: "Home" });
    var thumb = svg().all("rect").filter(function (e) { return e.attrs["pointer-events"] === "none" && e.attrs.x === bar().attrs.x; })[0];
    var y = 2 + (+thumb.attrs.y) - (+bar().attrs.y) + 1;
    fire(bar(), "mousedown", { clientX: 1, clientY: y }); document.on.mousemove({ clientX: 1, clientY: y + 1000 }); document.on.mouseup(); r.drag = shown().pop();
  });
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;
    let got = node("legend-column", &format!("{DOM}{}{script}", plugins()), None);
    let want = json!({"bar": 1, "stands": ["vertical", true], "first": "Kind A", "wheel": "Kind T", "down": "Kind B", "drag": "Kind T"});
    assert_eq!(got.as_object().unwrap().len(), 6);
    for (name, r) in got.as_object().unwrap() {
        assert_eq!(r, &want, "{name}");
    }
}

/// The HTML viewer shows BIcraft's visuals as a picture drawn once: a legend out of room says how many
/// entries are out of view and names them, without a scroll bar no one could use.
#[test]
fn a_picture_drawn_once_counts_the_entries_out_of_view_without_a_bar() {
    let guid = bicraft_engine::chart_pack::find("mekko").unwrap().guid;
    let rows: Vec<Value> = (0..12)
        .map(|i| json!(["a", format!("Series number {i}"), 10]))
        .collect();
    let visual = json!({"name": "v", "type": guid, "x": 0, "y": 0, "width": 300, "height": 220,
        "chart_pack": {"kind": "mekko", "options": {}},
        "data": {"status": "ok", "rows": rows, "columns": [
            {"name": "K", "role": "category", "kind": "column", "data_type": "string"},
            {"name": "S", "role": "series", "kind": "column", "data_type": "string"},
            {"name": "V", "role": "value", "kind": "measure"}]}});
    let mut snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
        "report": {"pages": [{"name": "p", "width": 640, "height": 480, "visuals": [visual]}]}});
    bicraft_engine::view_drawings::add_drawings(&mut snap, &std::collections::HashMap::new());
    let hits = snap["report"]["pages"][0]["visuals"][0]["drawing"]["hits"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(hits.iter().all(|h| h["scroll"].is_null()), "{hits:?}");
    let last = json!(["", "Series number 11"]);
    assert!(
        hits.iter()
            .any(|h| h["tip"].as_array().is_some_and(|t| t.contains(&last))),
        "{hits:?}"
    );
}
