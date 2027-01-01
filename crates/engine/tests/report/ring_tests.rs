//! BIcraft Ring (docs/formats/chart-pack.md "Ring"): the renderer's drawing against the packaged
//! TypeScript's in every place of its labels, wide and narrow, light and dark, turned and
//! highlighted; its selection, tooltips and keyboard under Node; and a ring saved and opened again.

use bicraft_engine::Session;
use bicraft_engine::chart_pack::{find, layout_script, package_bytes};
use bicraft_render::chart_pack;
use serde_json::{Value, json};

use crate::chart_pack_tests::{DOM, has_node, package_json};
use crate::tempdir::TempDir;
use crate::visual_languages_tests::{compare, node};

type Case = (String, &'static str, Value, f64, f64);

fn case(name: &str, rows: Value, options: Value) -> Case {
    let input = json!({"rows": rows, "names": ["Channel", "Sales", "Region", "Year"], "formats": ["", "#,0"],
        "options": options, "lang": "en", "locale": "en-US", "theme": {"colors": []}});
    (format!("ring_{name}"), "ring", input, 460.0, 300.0)
}

fn shares() -> Value {
    json!([
        ["Shops", 460],
        ["Web", 340],
        ["Export", 201.5],
        ["Fairs", 90],
        ["Phone", 41],
        ["Post", 3]
    ])
}

/// Sales of each channel by region, and by year: a ring around the ring, and small multiples.
fn split(years: &[&str]) -> Value {
    let mut l = Vec::new();
    for (i, c) in ["Shops", "Web", "Export", "Fairs", "Phone"].iter().enumerate() {
        for (j, r) in ["North", "South", "Islands"].iter().enumerate().take(3 - i % 2) {
            let v = (i * 31 + j * 47) % 83 + 9 * (5 - i);
            match years {
                [] => l.push(json!([c, v, r])),
                _ => l.extend(
                    years
                        .iter()
                        .enumerate()
                        .map(|(y, n)| json!([c, v + y * (i + 3), r, n])),
                ),
            }
        }
    }
    Value::Array(l)
}

/// The same without regions.
fn by_year(years: usize) -> Value {
    let of = |y: usize| {
        let skipped = move |i: &usize| (i + y) % 7 != 6;
        (0..6).filter(skipped).map(move |i| {
            json!([
                format!("Channel {i}"),
                (i * 37 + y * 11) % 41 + 3,
                null,
                format!("{}", 2000 + y)
            ])
        })
    };
    (0..years).flat_map(of).collect()
}

/// Every case, wide, then dark and narrow.
pub(crate) fn cases() -> Vec<Case> {
    let many: Value = (0..40)
        .map(|i| json!([format!("Channel {i}"), (i * 37) % 23 + 1]))
        .collect();
    let mut l = vec![
        case("plain", shares(), json!({})),
        case("pie", shares(), json!({"innerRadius": 0, "gap": 6})),
        case(
            "thin",
            shares(),
            json!({"innerRadius": 88, "corner": 100, "gap": 4, "startAngle": 300}),
        ),
        case(
            "inside",
            shares(),
            json!({"labelPlace": "inside", "innerRadius": 40}),
        ),
        case(
            "inside_pie",
            shares(),
            json!({"labelPlace": "inside", "innerRadius": 0, "legendPosition": "Top"}),
        ),
        case(
            "legend",
            shares(),
            json!({"labelPlace": "legend", "corner": 50, "legendTitleShow": true}),
        ),
        case(
            "legend_left",
            shares(),
            json!({"labelPlace": "legend", "legendPosition": "Left", "middleFigure": "largest"}),
        ),
        case(
            "both",
            shares(),
            json!({"labelFigures": "both", "sort": "data", "color2": "#AA3377", "partFill": "#0E9F84"}),
        ),
        case(
            "names",
            shares(),
            json!({"labelFigures": "none", "middleText": "all of it"}),
        ),
        case("many", many.clone(), json!({})),
        case("many_24", many, json!({"maxParts": 24, "stylePreset": "bold"})),
        case("one", json!([["Shops", 5]]), json!({})),
        case(
            "one_pie",
            json!([["Shops", 5], ["Web", 0]]),
            json!({"innerRadius": 0, "corner": 100}),
        ),
        case(
            "negative",
            json!([["Shops", 5], ["Web", -2], [null, 3], ["Shops", 4]]),
            json!({}),
        ),
        case(
            "largest_numbers",
            json!([["Shops", 8e307], ["Web", 4e307], ["Export", 4e307]]),
            json!({}),
        ),
        case("nothing", json!([["Shops", -5], ["Web", null]]), json!({})),
        case(
            "minimal",
            shares(),
            json!({"stylePreset": "minimal", "styleCard": true, "fontSize": 14}),
        ),
        case(
            "off",
            shares(),
            json!({"showLabels": false, "middle": false, "innerRadius": 2}),
        ),
        case("around", split(&[]), json!({})),
        case(
            "around_inside",
            split(&[]),
            json!({"labelPlace": "inside", "labelFigures": "both", "maxParts": 3, "innerRadius": 20}),
        ),
        case(
            "around_legend",
            split(&[]),
            json!({"labelPlace": "legend", "corner": 40, "gap": 3, "sort": "data"}),
        ),
        case("years", by_year(4), json!({})),
        case(
            "years_six",
            by_year(6),
            json!({"maxParts": 4, "middleFigure": "largest", "stylePreset": "bold"}),
        ),
        case(
            "years_many",
            by_year(60),
            json!({"labelPlace": "legend", "legendPosition": "Top"}),
        ),
        case(
            "years_around",
            split(&["2024", "2025"]),
            json!({"innerRadius": 30}),
        ),
    ];
    let mut more = Vec::new();
    for (name, kind, input, _, _) in &l {
        let mut dark = input.clone();
        dark["theme"]["background"] = json!("#1B1A19");
        dark["lang"] = json!("fr");
        more.push((format!("{name}_dark"), *kind, dark, 460.0, 300.0));
        more.push((format!("{name}_360"), *kind, input.clone(), 360.0, 220.0));
        more.push((format!("{name}_tall"), *kind, input.clone(), 200.0, 300.0));
    }
    let (_, _, mut lit, w, h) = case(
        "",
        shares(),
        json!({"styleDirection": "rtl", "labelPlace": "legend", "legendPosition": "Left"}),
    );
    lit["highlights"] = json!([200, null, 201.5, 0, 900]);
    more.push(("ring_highlighted_turned".into(), "ring", lit.clone(), w, h));
    lit["options"] = json!({});
    lit["fills"] = json!({"colors.default": ["#112233", null, "#445566"]});
    more.push(("ring_highlighted".into(), "ring", lit, w, h));
    let (_, _, mut around, w, h) = case("", split(&["2024", "2025"]), json!({"styleDirection": "rtl"}));
    let half = around["rows"].as_array().unwrap().iter().enumerate();
    around["highlights"] = half
        .map(|(i, r)| if i % 3 == 0 { r[1].clone() } else { Value::Null })
        .collect();
    more.push(("ring_around_highlighted_turned".into(), "ring", around, w, h));
    l.extend(more);
    l
}

/// The text cards' cases, as the other visuals' (`chart_pack_tests`).
pub(crate) fn text_cases() -> Vec<(&'static str, &'static str, Value, f64, f64)> {
    let (_, _, input, w, h) = case("", shares(), json!({"labelPlace": "legend"}));
    let (mut set, mut inside, mut hidden) = (input.clone(), input.clone(), input);
    set["text"] = json!({"legend": {"color": "#336699", "size": 14}, "labels": {"bold": false}});
    inside["options"] = json!({});
    inside["text"] = json!({"labels": {"color": "#C00000", "size": 14, "decimals": 1}});
    hidden["text"] = json!({"labels": {"show": false}, "legend": {"show": false}});
    vec![
        ("text_ring", "ring", set, w, h),
        ("text_ring_beside", "ring", inside, w, h),
        ("text_ring_hidden", "ring", hidden, w, h),
    ]
}

#[test]
fn the_packaged_ring_draws_what_the_renderer_draws() {
    let (mut rust, mut given) = (Vec::new(), Vec::new());
    for (name, kind, input, w, h) in cases() {
        rust.push((name, chart_pack::layout(kind, &input, w, h).json()));
        given.push(json!({"input": input, "w": w, "h": h}));
    }
    let body = "var o = M.layout('ring', c.input, c.w, c.h), r = {prims: o.prims, hits: o.hits};\
                if (o.legend) { r.legend = o.legend; } return r;";
    let js = layout_script().unwrap();
    if let Some(ts) = node(js.trim_end().trim_end_matches(';'), body, &given) {
        compare(&ts, &rust);
    }
}

/// The names beside the ring lie on no other and in the visual, in each case.
#[test]
fn the_labels_of_a_ring_are_apart() {
    for (name, kind, input, w, h) in cases() {
        let out = chart_pack::layout(kind, &input, w, h).json();
        let boxes: Vec<(String, [f64; 4])> = out["prims"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["t"] == "text")
            .map(|p| {
                let n = |k: &str| p[k].as_f64().unwrap();
                let s = p["text"].as_str().unwrap().to_string();
                let wide = s.chars().count() as f64 * n("size") * 0.55;
                let x = match p["anchor"].as_str().unwrap() {
                    "start" => n("x"),
                    "end" => n("x") - wide,
                    _ => n("x") - wide / 2.0,
                };
                (
                    s,
                    [x, n("y") - n("size") / 2.0, x + wide, n("y") + n("size") / 2.0],
                )
            })
            .collect();
        for (i, (s, a)) in boxes.iter().enumerate() {
            assert!(
                a[0] >= -1.0 && a[1] >= -1.0 && a[2] <= w + 1.0 && a[3] <= h + 1.0,
                "{name}: {s} {a:?}"
            );
            for (t, b) in &boxes[..i] {
                let meet = a[0] + 1.0 < b[2] && b[0] + 1.0 < a[2] && a[1] + 1.0 < b[3] && b[1] + 1.0 < a[3];
                assert!(!meet, "{name}: {s} on {t}");
            }
        }
    }
}

const READ: &str = r##"
var r = {};
var cats = [col("Channel", "category", ["Shops", "Web", "Export", "Fairs"])];
var sales = function () { return [col("Sales", "value", [46, 34, 12, 8], "0")]; };
var element = new El("div"), host = makeHost("en-US");
host.cats = cats;
var v = PLUGIN.create({ element: element, host: host });
v.update({ dataViews: [{ metadata: { columns: [] } }], viewport: { width: 460, height: 300 } });
r.landing = element.all("p").map(function (p) { return p.textContent; });
v.update({ dataViews: [dataView(cats, sales(), { ring: { maxParts: 3 } })], viewport: { width: 460, height: 300 } });
var parts = function (e) { return e.all("polygon").filter(function (p) { return p.attrs.tabindex === "0"; }); };
r.labels = parts(element).map(function (p) { return p.attrs["aria-label"]; });
fire(parts(element)[1], "click");
r.click = host.sel.map(function (s) { return s.k; });
fire(parts(element)[0], "keydown", { key: "Enter" });
r.key = host.sel.map(function (s) { return s.k; });
fire(parts(element)[2], "click");
r.other = host.sel.map(function (s) { return s.k; });
r.lit = parts(element).map(function (p) { return p.attrs.opacity || "1"; });
fire(parts(element)[0], "click");
r.faded = parts(element).map(function (p) { return p.attrs.opacity || "1"; });
r.cards = v.getFormattingModel().cards.map(function (k) { return k.uid; });
var hEl = new El("div"), hh = makeHost("fr-FR", true); hh.cats = cats;
PLUGIN.create({ element: hEl, host: hh }).update({ dataViews: [dataView(cats, sales())], viewport: { width: 460, height: 300 } });
r.contrast = parts(hEl).map(function (p) { return p.attrs.fill.indexOf("url(") === 0; });
r.french = parts(hEl)[0].attrs["aria-label"];
// a ring around the ring, for each of two years
var of = [], at = [], year = [], sum = [];
["Shops", "Web"].forEach(function (c, i) { ["North", "South"].forEach(function (g, j) { [2024, 2025].forEach(function (y, k) { of.push(c); at.push(g); year.push(y); sum.push(10 + 5 * i + 2 * j + k); }); }); });
var four = [col("Channel", "category", of), col("Region", "around", at), col("Year", "multiples", year)];
var aEl = new El("div"), ah = makeHost("en-US"); ah.cats = four;
PLUGIN.create({ element: aEl, host: ah }).update({ dataViews: [dataView(four, [col("Sales", "value", sum, "0")])], viewport: { width: 640, height: 300 } });
r.rings = parts(aEl).map(function (p) { return p.attrs["aria-label"]; }).slice(0, 4);
r.count = parts(aEl).length;
fire(parts(aEl)[0], "click");
r.ring = ah.sel.map(function (s) { return s.k; });
fire(parts(aEl).filter(function (p) { return /Region: South/.test(p.attrs["aria-label"]); })[0], "click");
r.around = ah.sel.map(function (s) { return s.k; });
require("fs").writeFileSync(process.argv[2], JSON.stringify(r));
"##;

#[test]
fn the_packaged_ring_is_read_and_selected() {
    if !has_node() {
        eprintln!("note: node is not on the PATH; the ring is not read (development check)");
        return;
    }
    let d = find("ring").unwrap();
    let dir = TempDir::new("ring-read");
    let pkg = package_json(d.guid, &package_bytes(d).unwrap());
    let script = format!(
        "{DOM}\n{}\nvar PLUGIN = {}.default;\n{READ}",
        pkg["content"]["js"].as_str().unwrap(),
        d.guid
    );
    let (js, out) = (dir.join("read.js"), dir.join("out.json"));
    std::fs::write(&js, script).unwrap();
    let o = std::process::Command::new("node")
        .arg(&js)
        .arg(&out)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    let got: Value = serde_json::from_str(&std::fs::read_to_string(&out).unwrap()).unwrap();
    let want = json!({
        "landing": ["BIcraft Ring", "No data yet. This visual is drawn from fields in Category and Value."],
        "labels": ["Channel: Shops, Sales: 46, Share of the total: 46.0%",
                   "Channel: Web, Sales: 34, Share of the total: 34.0%",
                   "Channel: Other (2), Sales: 20, Share of the total: 20.0%, Export: 12, Fairs: 8"],
        "click": ["Web"], "key": ["Shops"], "faded": ["1", "0.4", "0.4"],
        // (Other selects the categories it adds up)
        "other": ["Export", "Fairs"], "lit": ["0.4", "0.4", "1"],
        "cards": ["ring", "idBars", "idFills", "idEdges", "idTitle", "idValues", "idNames", "idGround", "idAccent",
                  "idIcons", "idTitleZone", "idLegendZone", "idChartZone", "idNoticeZone", "colors", "labels", "middle", "legend", "style"],
        "contrast": [false, true, true, true],
        "french": "Channel: Shops, Sales: 46, Part du total: 46,0%",
        // (a category before those around it, in each year)
        "rings": ["Year: 2024, Channel: Web, Sales: 32, Share of the total: 59.3%",
                  "Year: 2024, Channel: Shops, Sales: 22, Share of the total: 40.7%",
                  "Year: 2024, Channel: Web, Region: South, Sales: 17, Share of the total: 31.5%",
                  "Year: 2024, Channel: Web, Region: North, Sales: 15, Share of the total: 27.8%"],
        "count": 12, "ring": ["Web|North|2024", "Web|South|2024"], "around": ["Web|South|2024"]
    });
    assert_eq!(got, want, "{got:#}");
}

/// A ring in a report: placed, formatted, drawn, saved as PBIP and as PBIX, opened again: the same.
#[test]
fn a_ring_is_saved_and_opened_again_the_same() {
    let dir = TempDir::new("ring-saved");
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "T", "m": "#table(type table [Channel = text, Qty = Int64.Type], {{\"Shops\", 46}, {\"Web\", 34}, {\"Export\", 20}})"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "bicraftRing", "x": 0, "y": 0, "width": 460, "height": 300,
               "fields": [{"role": "category", "field": "T[Channel]"}, {"role": "value", "field": "T[Qty]"}]}),
    )["visual"]
        .clone();
    for (object, property, value) in [
        ("ring", "innerRadius", json!(30)),
        ("labels", "place", json!("legend")),
        ("middle", "text", json!("pieces")),
    ] {
        run(
            &mut s,
            "visual.format",
            json!({"page": page, "visual": v, "objects": [{"object": object, "property": property, "value": value}]}),
        );
    }
    let drawn = |s: &mut Session| {
        let snap = s.snapshot();
        snap["report"]["pages"][0]["visuals"][0]["chart_pack"].clone()
    };
    let was = drawn(&mut s);
    assert_eq!(was["kind"], "ring", "{was}");
    assert_eq!(was["options"]["innerRadius"].as_f64(), Some(30.0));
    assert_eq!(was["options"]["middleText"], "pieces");
    for name in ["Ring.pbip", "Ring.pbix"] {
        let path = dir.join(name);
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut again = Session::new();
        run(&mut again, "file.open", json!({"path": path}));
        assert_eq!(drawn(&mut again), was, "{name}");
    }
}
