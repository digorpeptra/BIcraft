//! The scroll of the items without room in the bullet, the dumbbell, the box plot and the gauge's
//! small multiples (docs/formats/bicraft-visuals.md "The visuals"), as Power BI runs them: packaged, run
//! under Node with a stand-in host and document, scrolled by the wheel, a finger, the bar and the
//! keys of the bar and of the points. And what a picture drawn once shows of them. Prints a note and
//! passes when Node is not on the PATH.

use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, has_node};
use crate::direction_tests::{node, plugins};

const CASES: &str = r##"
var N = 40, NAMES = [], V = [], W = [];
for (var i = 0; i < N; i++) { NAMES.push("Item " + i); V.push(20 + i); W.push(50 + i % 7); }
var one = function (r) { return { cats: [col("Kind", "category", NAMES)], vals: [col("Sales", r[0], V), col("Goal", r[1], W)] }; };
var twice = NAMES.concat(NAMES);
var CASES = {
  bullet: one(["value", "target"]),
  upright: Object.assign(one(["value", "target"]), { kind: "bullet", objects: { style: { vertical: true } } }),
  dumbbell: one(["start", "end"]),
  box_plot: { cats: [col("Kind", "category", twice), col("Item", "sample", twice.map(String))], vals: [col("Sales", "value", V.concat(W))] },
  gauge: { cats: [col("Kind", "multiples", NAMES)], vals: [col("Sales", "value", V)] }
};
document.activeElement = null; document.on = {};
El.prototype.focus = function () { document.activeElement = this; };
document.addEventListener = function (t, f) { document.on[t] = f; };
document.removeEventListener = function (t) { delete document.on[t]; };
var out = {};
Object.keys(CASES).forEach(function (name) {
  ["ltr", "rtl"].forEach(function (direction) {
    var c = CASES[name], root = new El("div"), host = makeHost("en-US"); host.cats = c.cats;
    var v = PLUGINS[c.kind || name].create({ element: root, host: host });
    var objects = Object.assign({}, c.objects || {}); objects.style = Object.assign({ direction: direction }, objects.style || {});
    var view = dataView(c.cats, c.vals, objects), rtl = direction === "rtl";
    var size = function (w, h) { v.update({ dataViews: [view], viewport: { width: w, height: h } }); };
    size(300, 200);
    var box = root.children[0], svg = function () { return root.all("svg")[0]; };
    var bar = function () { return svg().querySelectorAll("[role=scrollbar]")[0]; };
    var points = function () { return svg().querySelectorAll("[tabindex]").filter(function (e) { return "data-row" in e.attrs; }); };
    var across = bar().attrs["aria-orientation"] === "horizontal";
    // the item a point stands for, by what a click on it selects
    var item = function (e) { fire(e, "click"); var id = host.sel[0]; return id ? parseInt(String((Array.isArray(id) ? id[0] : id).k).match(/Item (\d+)/)[1], 10) : -1; };
    var now = function () { return +bar().attrs["aria-valuenow"]; };
    var key = function (e, k) { var kept = 0; fire(e, "keydown", { key: k, altKey: false, preventDefault: function () { kept++; } }); return kept; };
    var state = function () {
      var l = points();
      return { now: now(), first: item(l[0]), last: item(l[l.length - 1]), says: bar().attrs["aria-valuetext"], line: svg().all("text").map(function (t) { return t.textContent; }).filter(function (t) { return / of 40$/.test(t); })[0] };
    };
    var r = { max: +bar().attrs["aria-valuemax"], start: state(), summary: svg().attrs["aria-label"], label: bar().attrs["aria-label"], place: [points()[0].attrs["aria-posinset"], points()[0].attrs["aria-setsize"]] };
    var kept = 0, wheel = function (y, by) { fire(box, "wheel", { clientX: 101, clientY: y, deltaX: 0, deltaY: by, deltaMode: 0, preventDefault: function () { kept++; } }); return [now(), kept]; };
    r.above = wheel(-20, 9999);
    r.wheel = wheel(90, 99999); r.end = state();
    r.past = wheel(90, 99999);
    // the bar's keys
    bar().focus();
    key(bar(), "Home"); r.home = now(); r.held = document.activeElement === bar();
    key(bar(), across && rtl ? "ArrowLeft" : across ? "ArrowRight" : "ArrowDown"); r.step = now();
    key(bar(), "PageDown"); r.page = now();
    key(bar(), "End"); r.last = now(); r.tab = key(bar(), "Tab");
    key(bar(), "Home");
    // a point's: past the last in view the next comes in
    var l = points(), at = l[l.length - 1], was = item(at);
    at.focus(); key(at, "ArrowDown"); r.next = [was, item(document.activeElement), now()];
    key(document.activeElement, "End"); r.point_end = [item(document.activeElement), now()];
    key(document.activeElement, "PageUp"); r.point_page = now();
    key(document.activeElement, "Home"); r.point_home = [item(document.activeElement), now()];
    r.point_tab = key(document.activeElement, "Tab");
    // the wheel keeps the focus on its item, else on the bar
    key(document.activeElement, "ArrowDown"); was = item(document.activeElement);
    wheel(90, +200); r.focus = [was, document.activeElement === bar() ? was : item(document.activeElement)];
    key(bar(), "Home");
    // a drag of the thumb to the other end and past it, then a press beside it
    var ends = across && rtl ? -1000 : 1000, thumb = svg().all("rect").filter(function (e) { return e.attrs.rx === "2.5"; }).pop();
    var x = across ? 1 + (+thumb.attrs.x) - (+bar().attrs.x) + 2 : 1, y = across ? 2 : 2 + (+thumb.attrs.y) - (+bar().attrs.y) + 2;
    fire(bar(), "mousedown", { clientX: x, clientY: y }); document.on.mousemove({ clientX: x + (across ? ends : 0), clientY: y + (across ? 0 : ends) }); document.on.mouseup();
    r.drag = now(); r.let_go = Object.keys(document.on).length;
    fire(bar(), "mousedown", { clientX: across && rtl ? 999 : 1, clientY: 2 }); r.beside = now();
    key(bar(), "Home");
    // a finger: the items follow it, on the element it touched though a drawing replaced it
    var finger = function (el, dx, dy) {
      var held = 0, from = { clientX: 120, clientY: 90 };
      fire(el, "touchstart", { touches: [from] });
      [0.5, 1].forEach(function (k) { (el.listeners.touchmove || []).slice().forEach(function (f) { f({ touches: [{ clientX: 120 + dx * k, clientY: 90 + dy * k }], preventDefault: function () { held++; } }); }); });
      var after = (el.listeners.touchmove || []).length;
      (el.listeners.touchend || []).slice().forEach(function (f) { f({}); });
      return [now(), held, after, (el.listeners.touchmove || []).length];
    };
    var fwd = across ? [rtl ? 100 : -100, 0] : [0, -100];
    r.finger = finger(points()[0], fwd[0], fwd[1]);
    key(bar(), "Home");
    r.finger_past = finger(points()[0], -fwd[0], -fwd[1]);
    r.finger_aside = finger(points()[0], fwd[1], fwd[0]);
    // a click gives the keys to the point, whichever of its marks is under it, and beside the points to the bar
    key(bar(), "Home"); host.sel = [];
    var other = svg().querySelectorAll("[data-row]").filter(function (e) { return e.attrs.tabindex === undefined; })[0];
    document.activeElement = null;
    if (other) { fire(other, "click"); r.click_row = document.activeElement ? document.activeElement.attrs["data-row"] === other.attrs["data-row"] : false; key(document.activeElement || other, "End"); r.click_mark = now(); }
    key(bar(), "Home"); document.activeElement = null;
    fire(svg(), "click"); r.click_bar = document.activeElement === bar(); key(document.activeElement || svg(), "End"); r.click_beside = now();
    size(6000, 5000); r.wide = bar() ? 1 : 0;
    out[name + "_" + direction] = r;
  });
});
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

#[test]
fn items_scroll_by_wheel_finger_bar_and_keys_in_the_packaged_visuals() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the visuals' items are not scrolled (development check)");
        return;
    }
    let out = node("item-scroll", &format!("{DOM}{}{CASES}", plugins()), None);
    let mut errors = Vec::new();
    // the visuals whose points have several marks
    let mut others = 0;
    for (name, r) in out.as_object().unwrap() {
        let mut check = |what: &str, ok: bool| {
            if !ok {
                errors.push(format!("{name}: {what}: {r}"));
            }
        };
        let n = |v: &Value| v.as_i64().unwrap_or(-1);
        let max = n(&r["max"]);
        let (start, end) = (&r["start"], &r["end"]);
        let gauge = name.starts_with("gauge");
        let what = if gauge { "Small multiples" } else { "Categories" };
        let range = |s: &Value| format!("{what} {}–{} of 40", n(&s["first"]) + 1, n(&s["last"]) + 1);
        check("starts at the first", start["first"] == 0 && start["now"] == 0);
        check("the end shows the last", end["last"] == 39 && end["now"] == max);
        for s in [start, end] {
            check("the bar says which", s["says"] == json!(range(s)));
            check("the line says which", s["line"] == json!(range(s)));
        }
        let summary = r["summary"].as_str().unwrap();
        check("the drawing says which", summary.ends_with(&range(start)));
        let label = if name.starts_with("upright") || name.starts_with("box_plot") {
            "Scroll sideways"
        } else {
            "Scroll"
        };
        check("the bar is named", r["label"] == label);
        check(
            "a point says its place",
            gauge || r["place"] == json!(["1", "40"]),
        );
        check("a wheel elsewhere is the page's", r["above"] == json!([0, 0]));
        check("the wheel scrolls", r["wheel"] == json!([max, 1]));
        check("at its end the wheel is the page's", r["past"] == json!([max, 1]));
        check("Home and the focus", r["home"] == 0 && r["held"] == true);
        let shown = n(&start["last"]) + 1;
        check("an arrow, then a page", {
            let step = n(&r["step"]);
            step > 0 && step < shown.max(2) && n(&r["page"]) == (step + shown).min(max)
        });
        check("End", n(&r["last"]) == max);
        check("Tab leaves", r["tab"] == 0 && r["point_tab"] == 0);
        check("past the last point the next comes in", {
            n(&r["next"][1]) == n(&r["next"][0]) + 1 && n(&r["next"][2]) > 0
        });
        check("End on a point", r["point_end"] == json!([39, max]));
        check("End after a click on another of a point's marks", {
            r["click_mark"].is_null() || (n(&r["click_mark"]) == max && r["click_row"] == true)
        });
        check("End after a click beside the points", {
            n(&r["click_beside"]) == max && r["click_bar"] == true
        });
        others += usize::from(!r["click_mark"].is_null());
        check("Page Up on a point", n(&r["point_page"]) < max);
        check("Home on a point", r["point_home"] == json!([0, 0]));
        check("the wheel keeps the focus's item", r["focus"][0] == r["focus"][1]);
        check(
            "the thumb drags to the end",
            n(&r["drag"]) == max && r["let_go"] == 0,
        );
        check("a press beside the thumb pages back", n(&r["beside"]) < max);
        let f = |i: usize| n(&r["finger"][i]);
        check(
            "a finger scrolls",
            f(0) > 0 && f(1) == 2 && f(2) == 1 && f(3) == 0,
        );
        check("at the start a finger moves the page", {
            r["finger_past"] == json!([0, 0, 0, 0])
        });
        check(
            "a finger across moves the page",
            r["finger_aside"] == json!([0, 0, 0, 0]),
        );
        // (36 gauges are in view at most)
        check("no bar when all fit", r["wide"] == i64::from(gauge));
    }
    assert!(others > 0, "no point has two marks");
    assert!(errors.is_empty(), "{}", errors.join("\n"));
}

/// The HTML viewer's picture and an export have no bar no one could use: they say in words how many
/// items they leave out.
#[test]
fn a_picture_drawn_once_counts_the_items_without_room() {
    let rows: Vec<Value> = (0..40).map(|i| json!([format!("Item {i}"), 20 + i])).collect();
    let visual = |name: &str, guid: &str, role: &str, more: Value| {
        let mut v = json!({"name": name, "type": guid, "x": 0, "y": 0, "width": 300, "height": 200,
            "data": {"status": "ok", "rows": rows, "columns": [
                {"name": "K", "role": role, "kind": "column", "data_type": "string"},
                {"name": "V", "role": "value", "kind": "measure"}]}});
        v.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        v
    };
    let gauge = bicraft_engine::chart_pack::find("gauge").unwrap().guid;
    let bullet = bicraft_engine::bvis::def("bullet").unwrap().guid;
    let options = json!({"kind": "gauge", "options": {}});
    for (v, left) in [
        (
            visual("g", gauge, "multiples", json!({"chart_pack": options})),
            "Small multiples not drawn: ",
        ),
        (
            visual(
                "b",
                bullet,
                "category",
                json!({"bicraft_visual": {"kind": "bullet", "options": {}}}),
            ),
            "Categories not drawn: ",
        ),
    ] {
        let mut snap = json!({"version": 1, "model": {"culture": "en-US", "tables": []},
            "report": {"pages": [{"name": "p", "width": 640, "height": 480, "visuals": [v]}]}});
        let none = std::collections::HashMap::new();
        let fonts = bicraft_render::FontBook::with(Vec::new(), true);
        let draw = |opts: &bicraft_render::RenderOptions| {
            bicraft_render::render_page(&snap, 0, &none, &fonts, opts).unwrap()
        };
        let bars = |img: &bicraft_render::PageImage| {
            let l = bicraft_render::hits::list_json(&img.hits);
            l.filter(|(h, _)| !h["scroll"].is_null()).count()
        };
        let live = draw(&bicraft_render::RenderOptions {
            hits: true,
            ..Default::default()
        });
        assert_eq!(bars(&live), 1, "{left}");
        let file = draw(&bicraft_render::RenderOptions::default());
        let notes = format!("{:?}", file.visuals);
        assert!(notes.contains(left), "{left}: {notes}");
        bicraft_engine::view_drawings::add_drawings(&mut snap, &none);
        let hits = &snap["report"]["pages"][0]["visuals"][0]["drawing"]["hits"];
        let l = hits.as_array().unwrap();
        assert!(
            !l.is_empty() && l.iter().all(|h| h["scroll"].is_null()),
            "{hits:?}"
        );
    }
}
