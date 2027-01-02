//! An update of a packaged visual keeps the elements that stand (G1361, docs/dev/community-visuals.md
//! "Updates that change the drawing"): whatever the updates before it, a visual shows what one just
//! made shows, and makes no element where the last drawing has one to change. Counted, not timed.
//! The visuals run under Node with a stand-in page; without Node the tests print a note and pass.

use serde_json::json;

use crate::chart_pack_tests::{DOM, has_node};
use crate::direction_tests::{VIEWS, node, plugins};

/// What a browser's elements have besides those of [`DOM`], an observer of the attributes written, and
/// the count of the elements made.
pub(crate) const PAGE: &str = r##"
var MADE = 0, WRITTEN = 0, WATCHED = [];
document.createElementNS = function (ns, t) { MADE++; return new El(t); };
El.prototype.cloneNode = function () { MADE++; var e = new El(this.tagName); e.attrs = Object.assign({}, this.attrs); return e; };
Object.defineProperty(El.prototype, "childNodes", { get: function () { return this.children; } });
Object.defineProperty(El.prototype, "lastChild", { get: function () { return this.children[this.children.length - 1] || null; } });
Object.defineProperty(El.prototype, "nextSibling", { get: function () { var l = this.parentNode ? this.parentNode.children : []; return l[l.indexOf(this) + 1] || null; } });
El.prototype.insertBefore = function (c, at) { var i = at ? this.children.indexOf(at) : -1; c.parentNode = this; this.children.splice(i < 0 ? this.children.length : i, 0, c); return c; };
El.prototype.replaceChild = function (c, old) { this.children[this.children.indexOf(old)] = c; c.parentNode = this; old.parentNode = null; return old; };
El.prototype.getAttributeNames = function () { return Object.keys(this.attrs); };
["setAttribute", "removeAttribute"].forEach(function (k) {
  var own = El.prototype[k];
  El.prototype[k] = function (a, b) {
    own.call(this, a, b); WRITTEN++;
    for (var i = 0; i < WATCHED.length; i++) { if (WATCHED[i].on && WATCHED[i].on.contains(this)) { WATCHED[i].records.push({ target: this }); } }
  };
});
window.MutationObserver = function () { this.on = null; this.records = []; WATCHED.push(this); };
window.MutationObserver.prototype = { observe: function (e) { this.on = e; }, disconnect: function () { this.on = null; }, takeRecords: function () { var l = this.records; this.records = []; return l; } };
function names(v) { return v.replace(/bc[0-9a-z]+-s?\d+-/g, "id-").replace(/bicraft-cut-\d+/g, "cut").replace(" bicraft-again", ""); }
function shown(e) {
  return [e.tagName, Object.keys(e.attrs).sort().map(function (k) { return k + "=" + names(e.attrs[k]); }), e.children.length ? "" : e.textContent, e.children.map(shown)];
}
function listeners(e) { return e.children.reduce(function (n, c) { return n + listeners(c); }, Object.keys(e.listeners).reduce(function (n, k) { return n + e.listeners[k].length; }, 0)); }
function part(l, keep) { return l.map(function (c) { return Object.assign({}, c, { values: c.values.filter(keep) }); }); }
function made(plugin) {
  var root = new El("div"), host = makeHost("en-US"); host.persistProperties = function () {}; host.launchUrl = function () {};
  return { root: root, host: host, v: PLUGINS[plugin].create({ element: root, host: host }) };
}
"##;

/// Each visual through a series of updates, plain, then with icons beside its values and images of one's own as
/// fills (`dressed`): after each, what it shows beside what a new one shows.
const SERIES: &str = r##"
var out = {};
var ICONS = { art: { sun: "M 2 2 L 22 2 L 12 20 Z", bolt: "M 12 2 L 20 12 L 4 22" }, of: { North: { icon: "bolt" }, South: { image: "dots" } }, others: { icon: "sun" }, rules: [{ "if": "over", n: 3, icon: "sun", color: "#1A7F37" }] };
var DRESS = { idIcons: { list: JSON.stringify(ICONS) }, idFills: { kind: "image", image1: "dots" },
  idImages: { image1: "data:image/png;name=dots;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGNgYGD4DwABBAEAHnOcQAAAAABJRU5ErkJggg==" } };
var ALL = {};
Object.keys(CASES).forEach(function (name) {
  var c = CASES[name], plugin = c.plugin || name;
  ALL[name] = Object.assign({}, c, { plugin: plugin });
  ALL[name + ", dressed"] = Object.assign({}, c, { plugin: plugin, objects: Object.assign({}, c.objects || {}, DRESS) });
});
Object.keys(ALL).forEach(function (name) {
  var c = ALL[name], plugin = c.plugin, r = out[name] = { differ: [], made: [], enters: [], icons: 0, images: 0 };
  function view(keep, objects) {
    objects = Object.assign({}, c.objects || {}, objects);
    if (c.matrix) { return matrixView(objects); }
    return dataView(part(c.cats, keep), part(c.vals, keep), objects);
  }
  var all = function () { return true; }, some = function (_, i) { return i !== 1; };
  var still = { style: { animation: false } };
  var steps = [
    ["first", view(all, still), 600, 300], ["another size", view(all, still), 520, 280], ["some rows", view(some, still), 520, 270], ["every row", view(all, still), 600, 300],
    ["entering", view(all), 600, 300], ["bold", view(all, { style: { preset: "bold" } }), 600, 300], ["turned", view(all, { style: { direction: "rtl", animation: false } }), 600, 300],
    ["bare", view(all, { idIcons: {}, idFills: {}, style: { animation: false } }), 600, 300],
    ["no field", { metadata: { columns: [] } }, 600, 300], ["again", view(all, still), 600, 300]
  ];
  var one = made(plugin);
  steps.forEach(function (s) {
    var options = { dataViews: [s[1]], viewport: { width: s[2], height: s[3] }, type: 2 };
    function enters() { return one.root.all("svg").map(function (e) { var c = String(e.attrs.class); return (/bicraft-anim/.test(c) ? "anim" : "") + (/bicraft-again/.test(c) ? " again" : ""); }).join(""); }
    var before = enters();
    MADE = 0; one.v.update(options); r.made.push(MADE); r.enters.push([before, enters()]);
    r.icons = Math.max(r.icons, one.root.all("svg").filter(function (e) { return e.attrs["aria-hidden"] === "true"; }).length);
    r.images = Math.max(r.images, one.root.all("image").length);
    var fresh = made(plugin); fresh.v.update(options);
    if (JSON.stringify(shown(one.root)) !== JSON.stringify(shown(fresh.root))) { r.differ.push([s[0], shown(one.root), shown(fresh.root)]); }
    if (listeners(one.root) !== listeners(fresh.root)) { r.differ.push([s[0] + ": listeners", listeners(one.root), listeners(fresh.root)]); }
    // a hover and a selection leave their marks on what the next update keeps
    var points = one.root.children[one.root.children.length - 1].all("svg").reduce(function (l, e) { return l.concat(e.children); }, []).filter(function (e) { return e.attrs["data-row"] !== undefined && e.attrs.role !== "button"; });
    if (points.length > 0) {
      fire(points[points.length - 1], "mousemove"); fire(points[0], "click"); one.host.sel = [];
    }
  });
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

#[test]
fn an_updated_visual_shows_what_a_new_one_shows() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the updates are not compared (development check)");
        return;
    }
    let got = node(
        "redraw",
        &format!("{DOM}{PAGE}{}{VIEWS}{SERIES}", plugins()),
        None,
    );
    let all = got.as_object().unwrap();
    assert!(all.len() >= 2 * 19, "{}", all.len());
    // an icon or an image that is not drawn proves nothing
    let with = |k: &str| all.values().filter(|r| r[k].as_u64() > Some(0)).count();
    assert!(
        with("icons") >= 10 && with("images") >= 10,
        "{} with icons, {} with images",
        with("icons"),
        with("images")
    );
    let mut errors = Vec::new();
    for (name, r) in all {
        for d in r["differ"].as_array().unwrap() {
            let (a, b) = (d[1].to_string(), d[2].to_string());
            let at = a.bytes().zip(b.bytes()).take_while(|(x, y)| x == y).count();
            let near = |s: &str| {
                let from = at.saturating_sub(60);
                s.chars().skip(from).take(160).collect::<String>()
            };
            errors.push(format!("{name}, {}:\n  {}\n  {}", d[0], near(&a), near(&b)));
        }
        // new data twice: the marks that stay enter each time, which a browser plays when the name changes
        for i in [4, 5] {
            let e = |k: usize| r["enters"][i][k].as_str().unwrap();
            if !e(1).contains("anim") || e(0) == e(1) {
                errors.push(format!(
                    "{name}, update {i}: enters as `{}` after `{}`",
                    e(1),
                    e(0)
                ));
            }
        }
        // the same marks at another size: the first drawing's elements serve (a map has other countries)
        let made = |i: usize| r["made"][i].as_u64().unwrap();
        if made(1) * 2 > made(0) {
            errors.push(format!(
                "{name}: {} elements made for another size, {} at first",
                made(1),
                made(0)
            ));
        }
    }
    assert!(
        errors.is_empty(),
        "{} errors\n{}",
        errors.len(),
        errors.join("\n")
    );
}

/// An update that fails leaves no drawing of the data before it under the new filters.
#[test]
fn an_update_that_fails_leaves_no_older_figures() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the failure is not tried (development check)");
        return;
    }
    let script = r##"
var out = {};
["spec", "bullet", "sankey", "card"].forEach(function (name) {
  var c = CASES[name], one = made(name), objects = Object.assign({}, c.objects || {});
  function update(o) { one.v.update({ dataViews: [dataView(c.cats, c.vals, o)], viewport: { width: 600, height: 300 }, type: 2 }); }
  update(objects); var before = one.root.all("svg").length, reads = 0, thrown = false;
  // read once to tell what changed, then again to draw
  var bad = Object.assign({}, objects); Object.defineProperty(bad, "style", { enumerable: true, get: function () { if (reads++ > 0) { throw new Error("no style"); } return {}; } });
  try { update(bad); } catch (e) { thrown = true; }
  var after = one.root.all("svg").length; update(objects);
  out[name] = [thrown, before, after, one.root.all("svg").length];
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;
    let got = node(
        "redraw-fails",
        &format!("{DOM}{PAGE}{}{VIEWS}{script}", plugins()),
        None,
    );
    for (name, r) in got.as_object().unwrap() {
        assert_eq!(*r, json!([true, 1, 0, 1]), "{name}");
    }
}

/// Ten times the points are ten times the marks, not ten times the elements of the page's other work: a
/// trend of thousands of points is one element, and past some hundreds of marks none enters on its own.
#[test]
fn thousands_of_points_do_not_enter_one_by_one() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the marks are not counted (development check)");
        return;
    }
    let script = r##"
function days(n) { var l = []; for (var i = 0; i < n; i++) { l.push(new Date(2000, 0, 1 + i)); } return l; }
function values(n, k) { return days(n).map(function (_, i) { return (i * k) % 101 + 1; }); }
function run(plugin, view) { var one = made(plugin); MADE = 0; one.v.update({ dataViews: [view], viewport: { width: 600, height: 300 }, type: 2 }); var svg = one.root.all("svg")[0];
  return { made: MADE, enters: / bicraft-anim/.test(svg.attrs.class), moving: svg.children.filter(function (e) { return /bicraft-(grow|fade)/.test(e.attrs.class || ""); }).length }; }
function gauge(n) { return run("gauge", dataView([col("Day", "trend", days(n), "yyyy-MM-dd")], [col("Sales", "value", values(n, 37))])); }
function scatter(n) { return run("scatter", dataView([col("Name", "details", values(n, 1).map(function (_, i) { return "p" + i; }))], [col("X", "x", values(n, 37)), col("Y", "y", values(n, 53))], { density: { mode: "off" } })); }
require("fs").writeFileSync(process.argv[2], JSON.stringify({ gauge: [gauge(50), gauge(5000)], scatter: [scatter(50), scatter(3000)] }));
"##;
    let got = node("redraw-many", &format!("{DOM}{PAGE}{}{script}", plugins()), None);
    let n = |k: &str, i: usize, f: &str| got[k][i][f].as_u64().unwrap();
    // fifty points: a line and a dot each; five thousand: one line
    assert!(n("gauge", 1, "made") < n("gauge", 0, "made"), "{got}");
    assert_eq!(got["scatter"][0]["enters"], json!(true), "{got}");
    assert_eq!(got["scatter"][1]["enters"], json!(false), "{got}");
    assert!(
        n("scatter", 1, "made") > 3000 && n("scatter", 1, "moving") == 0,
        "{got}"
    );
}

/// Ten thousand points are drawn again without an element made anew; one more is a heat map of some hundreds of
/// marks that add up to them, and a click under it draws each point.
#[test]
fn a_scatter_of_ten_thousand_points_is_changed_in_place_and_one_more_is_a_heat_map() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the marks are not counted (development check)");
        return;
    }
    let script = r##"
function l(n, f) { var out = []; for (var i = 0; i < n; i++) { out.push(f(i)); } return out; }
function view(n, size) { return dataView([col("Name", "details", l(n, function (i) { return "p" + i; }))], [col("X", "x", l(n, function (i) { return i * 7919 % 1009; })), col("Y", "y", l(n, function (i) { return i * 104729 % 997; }))],
  { style: { animation: false }, markers: { size: size } }); }
function run(n) {
  var one = made("scatter"), out = { made: [] };
  function count(t) { return one.root.all(t).length; }
  [3, 4].forEach(function (size) { MADE = 0; one.v.update({ dataViews: [view(n, size)], viewport: { width: 600, height: 400 }, type: 2 }); out.made.push(MADE); });
  out.circles = count("circle"); out.cells = count("polygon");
  out.says = one.root.all("text").map(function (e) { return e.textContent; }).filter(function (s) { return /points/.test(s); });
  var way = one.root.all("text").filter(function (e) { return e.attrs.role === "button"; })[0];
  if (way) { fire(way, "click", {}); out.after = count("circle");
    out.back = one.root.all("text").filter(function (e) { return e.attrs.role === "button"; }).map(function (e) { return e.textContent; }); }
  return out;
}
require("fs").writeFileSync(process.argv[2], JSON.stringify([run(10000), run(10001)]));
"##;
    let got = node(
        "redraw-scatter",
        &format!("{DOM}{PAGE}{}{script}", plugins()),
        None,
    );
    let n = |i: usize, f: &str| got[i][f].as_u64().unwrap();
    assert_eq!(
        (n(0, "circles"), &got[0]["made"][1]),
        (10_000, &json!(0)),
        "{}",
        got[0]
    );
    assert!(got[0]["says"].as_array().unwrap().is_empty());
    assert!(
        n(1, "cells") > 100 && n(1, "cells") < 2_000 && n(1, "circles") < 300,
        "{}",
        got[1]
    );
    assert_eq!(
        got[1]["says"],
        json!(["Show the points", "Heat map of 10,001 points"])
    );
    assert_eq!(
        (n(1, "after"), &got[1]["back"]),
        (10_001, &json!(["Show the heat map"]))
    );
}

/// A filter takes its marks out of each visual's drawing, or puts them back, and leaves the others as they stand: writing on every
/// mark what the next one had takes longer than to draw them (G1511).
#[test]
fn a_filter_leaves_the_marks_that_stay_as_they_are() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the writes are not counted (development check)");
        return;
    }
    let script = r##"
function l(n, f) { var out = []; for (var i = 0; i < n; i++) { out.push(f(i)); } return out; }
var n = 1000, cats = [col("Name", "details", l(n, function (i) { return "p" + i; }))];
var vals = [col("X", "x", l(n, function (i) { return i * 7919 % 1009; })), col("Y", "y", l(n, function (i) { return i * 104729 % 997; }))];
var one = made("scatter"), out = [];
function run(keep) {
  MADE = WRITTEN = 0;
  one.v.update({ dataViews: [dataView(part(cats, keep), part(vals, keep), { style: { animation: false } })], viewport: { width: 600, height: 400 }, type: 2 });
  out.push({ made: MADE, written: WRITTEN, circles: one.root.all("circle").length });
}
// (the ends stay, so that the axes do)
function every() { return true; } function half(_, i) { return i % 2 === 0 || i < 3 || vals[0].values[i] > 990 || vals[1].values[i] > 980 || vals[0].values[i] < 20 || vals[1].values[i] < 20; }
run(every); run(half); run(every);
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;
    let got = node(
        "redraw-filter",
        &format!("{DOM}{PAGE}{}{script}", plugins()),
        None,
    );
    let n = |i: usize, f: &str| got[i][f].as_u64().unwrap();
    assert!(
        n(0, "circles") == 1000 && n(1, "circles") < 600 && n(2, "circles") == 1000,
        "{got}"
    );
    // nothing made where marks go, and those that come back alone; each that stays is told its new place, and little else
    assert!(n(1, "made") < 20 && n(1, "written") < 2 * 600, "{got}");
    assert!(n(2, "made") < 1000 - n(1, "circles") + 20, "{got}");
}

/// The pointer over a line's plot draws beside the visual's drawing, which stands as it is: in it, each move had the lines of
/// thousands of points painted again. The next drawing takes its marks away (G1511).
#[test]
fn a_pointer_over_lines_leaves_their_drawing_alone() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the pointer is not moved (development check)");
        return;
    }
    let script = r##"
var c = CASES.linearea, one = made("linearea");
function update(w) { one.v.update({ dataViews: [dataView(c.cats, c.vals, c.objects || {})], viewport: { width: w, height: 300 }, type: 2 }); }
update(600);
var pack = one.root.children[one.root.children.length - 1], svg = pack.children[0], before = JSON.stringify(shown(svg)), out = {};
svg.getBoundingClientRect = function () { return { left: 0, top: 0, width: 600, height: 300 }; };
fire(svg, "mousemove", { clientX: 300, clientY: 150 });
out.same = JSON.stringify(shown(svg)) === before; out.beside = pack.children.length - 1;
out.lines = pack.children.slice(1).reduce(function (n, e) { return n + e.all("line").length; }, 0); out.dots = pack.children.slice(1).reduce(function (n, e) { return n + e.all("circle").length; }, 0);
fire(svg, "mousemove", { clientX: 200, clientY: 150 }); out.again = pack.children.length - 1;
MADE = 0; update(580); out.after = pack.children.length; out.made = MADE;
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;
    let got = node(
        "redraw-pointer",
        &format!("{DOM}{PAGE}{}{VIEWS}{script}", plugins()),
        None,
    );
    assert_eq!(
        (
            &got["same"],
            &got["beside"],
            &got["lines"],
            &got["again"],
            &got["after"]
        ),
        (&json!(true), &json!(1), &json!(1), &json!(1), &json!(1)),
        "{got}"
    );
    assert!(got["dots"].as_u64() > Some(0), "{got}");
}

/// The zone that had no room as set is said in Power BI's Format pane, on its card, until it has it (G1273).
#[test]
fn a_zone_without_room_is_said_on_its_card() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the format pane is not read (development check)");
        return;
    }
    let script = r##"
var out = {};
Object.keys(CASES).forEach(function (name) {
  var c = CASES[name], one = made(c.plugin || name);
  var zones = { idChartZone: { x: 0, y: 0, width: 4, height: 4 } }, objects = Object.assign({}, c.objects || {}, zones);
  var view = c.matrix ? matrixView(objects) : dataView(c.cats, c.vals, objects), plain = c.matrix ? matrixView(c.objects || {}) : dataView(c.cats, c.vals, c.objects || {});
  function says(v) {
    one.v.update({ dataViews: [v], viewport: { width: 300, height: 200 }, type: 2 });
    return one.v.getFormattingModel().cards.filter(function (c) { return /not enough room/.test(c.displayName); }).map(function (c) { return c.displayName; });
  }
  out[name] = [says(view), says(plain)];
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;
    let got = node(
        "zones-lost",
        &format!("{DOM}{PAGE}{}{VIEWS}{script}", plugins()),
        None,
    );
    for (name, r) in got.as_object().unwrap() {
        let said = r[0].as_array().unwrap();
        assert!(
            said.contains(&json!("Chart zone (not enough room)")),
            "{name}: {r}"
        );
        assert_eq!(r[1], json!([]), "{name}, once it has the room");
    }
}

/// While a visual's question runs, or once it failed, the host gives no column: no visual then asks for fields
/// it may have, first or after a drawing, whatever form the empty update takes (G1016).
#[test]
fn a_visual_without_data_asks_for_no_field_it_may_have() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the empty updates are not tried (development check)");
        return;
    }
    let script = r##"
var out = {};
Object.keys(CASES).forEach(function (name) {
  var c = CASES[name], one = made(c.plugin || name), full = c.matrix ? matrixView(c.objects || {}) : dataView(c.cats, c.vals, c.objects || {});
  function says(views) { one.v.update({ dataViews: views, viewport: { width: 600, height: 300 }, type: 2 }); return one.root.all("p").map(function (p) { return p.textContent; }).join("|"); }
  out[name] = [says([{ metadata: { columns: [] } }]), says(undefined), says([full]), says([{ metadata: { columns: [] } }]), says([]), says([undefined])];
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;
    let got = node(
        "redraw-empty",
        &format!("{DOM}{PAGE}{}{VIEWS}{script}", plugins()),
        None,
    );
    let all = got.as_object().unwrap();
    assert!(all.len() >= 19, "{}", all.len());
    for (name, r) in all {
        for (i, text) in r.as_array().unwrap().iter().enumerate() {
            let text = text.as_str().unwrap();
            assert!(!text.contains("Add "), "{name}, update {i}: {text}");
            // (with its data it draws, and says nothing)
            assert_eq!(
                text.contains("No data yet."),
                i != 2,
                "{name}, update {i}: {text}"
            );
        }
    }
}
