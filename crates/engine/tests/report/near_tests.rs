//! In Power BI, the lines of BIcraft's visuals are read from anywhere in their plot (docs/formats/tooltips.md
//! "Near a point"): the packaged TypeScript of Line / Area+ and of the Spec visual, run under Node.

use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, has_node};
use crate::direction_tests::{VIEWS, node, plugins};
use crate::redraw_tests::PAGE;

/// What the pointer shows a third and two thirds of the way across the plot, then out of it, with the marks drawn
/// each time: `[texts of the tooltip, colours of its dots, guide lines, dots]`, and what a click there selects.
const CASES: &str = r##"
El.prototype.getBoundingClientRect = function () { return { left: 10, top: 20, width: +this.attrs.width || 1, height: +this.attrs.height || 1 }; };
function read(kind, cats, vals, objects, locale, contrast) {
  var root = new El("div"), host = makeHost(locale || "en-US", contrast), v = PLUGINS[kind].create({ element: root, host: host });
  host.cats = cats;
  host.tooltipService.move = function (o) { host.items = o.dataItems; };
  v.update({ dataViews: [dataView(cats, vals, objects)], viewport: { width: 600, height: 300 }, type: 2 });
  var svg = root.all("svg")[0], w = +svg.attrs.width, h = +svg.attrs.height;
  // (the texts of the axis at the left: the plot is right of them)
  function at(x, y, on) {
    host.items = null;
    fire(on || svg, "mousemove", { clientX: 10 + x * w, clientY: 20 + y * h });
    // (a drawing of their own, over the visual's: redraw_tests.rs)
    var g = root.all("svg").filter(function (c) { return c !== svg && c.attrs["pointer-events"] === "none" && c.all("line").length === 1; });
    var items = host.items || [];
    return { says: items.map(function (i) { return (i.header || "") + "|" + i.displayName + "|" + i.value; }), colors: items.map(function (i) { return i.color || null; }),
      guides: g.length, dots: g.length ? g[0].all("circle").map(function (c) { return c.attrs.fill; }) : [] };
  }
  var r = { first: at(0.35, 0.5), low: at(0.35, 0.8), last: at(0.8, 0.5), out: at(0.5, 0.999) };
  fire(svg, "click", { clientX: 10 + 0.35 * w, clientY: 20 + 0.5 * h });
  r.selected = host.sel.length;
  r.bar = svg.all("rect").concat(svg.all("path")).filter(function (e) { return "data-row" in e.attrs; }).slice(0, 1).map(function (e) { return at(0.35, 0.5, e).says; })[0] || null;
  return r;
}
var part = col("Part", "series", ["A", "B", "A", "B"]), out = {};
var two = [col("Month", "axis", ["Jan", "Jan", "Feb", "Feb"]), part], sales = [col("Sales", "value", [5, 7, 6, 8], "0")];
out.lines = read("linearea", two, sales);
out.turned = read("linearea", two, sales, { style: { direction: "rtl" } });
out.contrast = read("linearea", two, sales, {}, "en-US", true);
var days = [], of = [], v = [];
for (var i = 0; i < 4000; i++) { days.push(i); of.push(i % 2 ? "B" : "A"); v.push(i); }
out.many = read("linearea", [col("Day", "axis", days), col("Part", "series", of)], [col("Sales", "value", v, "0")]);
var line = JSON.stringify({ marks: [{ type: "line", y: "value", name: "Sales" }, { type: "line", y: "value.1", name: "Cost" }] });
var kinds = [col("Kind", "category", ["North", "South"])], costs = [col("Sales", "values", [3, 5], "0"), col("Cost", "values", [2, 1], "0")];
out.spec = read("spec", kinds, costs, { spec: { json: line } });
out.combo = read("spec", CASES.spec.cats, CASES.spec.vals, CASES.spec.objects);
require("fs").writeFileSync(process.argv[2], JSON.stringify(out));
"##;

#[test]
fn lines_are_read_from_anywhere_in_their_plot_in_power_bi() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the packaged visuals are not run (development check)");
        return;
    }
    let got = node("near", &format!("{DOM}{PAGE}{}{VIEWS}{CASES}", plugins()), None);
    let says = |k: &str, at: &str| got[k][at]["says"].clone();
    let (jan, feb) = (json!(["Jan|A|5", "|B|7"]), json!(["Feb|A|6", "|B|8"]));
    for (k, first, last) in [
        ("lines", &jan, &feb),
        ("turned", &feb, &jan),
        ("contrast", &jan, &feb),
    ] {
        assert_eq!((&says(k, "first"), &says(k, "last")), (first, last), "{k}: {got}");
        // at any height, with a line down the plot and a dot of each line's colour
        assert_eq!(says(k, "low"), *first, "{k}");
        let at = &got[k]["first"];
        assert_eq!(at["guides"], 1, "{k}");
        assert_eq!(at["dots"], at["colors"], "{k}");
        assert_eq!(got[k]["out"]["says"], json!([]), "{k}");
        assert_eq!(got[k]["out"]["guides"], 0, "{k}");
        // and a click keeps to the marks
        assert_eq!(got[k]["selected"], 0, "{k}");
    }
    assert_eq!(got["contrast"]["first"]["dots"], json!(["#FFFF00", "#FFFF00"]));
    // a line of thousands of points, drawn as one mark, is read between them as well
    let day = |at: &str| -> Option<i64> {
        let first: Value = says("many", at)[0].clone();
        first.as_str()?.split('|').next()?.replace(',', "").parse().ok()
    };
    let (a, b) = (day("first").unwrap(), day("last").unwrap());
    assert!(0 < a && a + 500 < b && b < 4_000, "{a} {b}");
    // the Spec visual's: each row's own tooltip; a bar under the pointer keeps its own
    assert_eq!(
        says("spec", "first"),
        json!(["|Kind|North", "|Sales|3", "|Cost|2"])
    );
    assert_eq!(got["spec"]["first"]["dots"].as_array().map(Vec::len), Some(2));
    assert_eq!(says("spec", "last")[0], "|Kind|South");
    assert_eq!(got["combo"]["first"]["guides"], 1, "{got}");
    assert!(
        got["combo"]["bar"][0]
            .as_str()
            .is_some_and(|s| s.contains("North"))
    );
}
