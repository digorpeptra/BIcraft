//! Value styles on the model (G152, `value_styles*.rs`, docs/formats/value-styles.md): rule
//! matching for each column type, the annotation through PBIP and PBIX round trips, the
//! application to charts, tables and matrices in the forms Desktop draws, the author's colours
//! kept, one undo step, the automatic application, and the rendered colours. Synthetic model only.

use std::collections::HashMap;

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const SALES: &str = r#"let Source = #table(type table [Region = text, Product = text, Amount = Int64.Type, Day = date, Flag = logical], {
    {"West", "Apple", 5, #date(2024,1,15), true},
    {"East", "Banana", 12, #date(2024,2,10), false},
    {"North", "apricot", 20, #date(2024,3,5), true},
    {"South", "Cherry", 100, #date(2024,6,30), false},
    {null, "Pineapple", null, null, null}}) in Source"#;

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Styles"}));
    run(&mut s, "table.import", json!({"name": "Sales", "m": SALES}));
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

fn page(s: &Session) -> String {
    s.report.as_ref().unwrap().pages[0].name.clone()
}

fn add(s: &mut Session, ty: &str, fields: Value) -> String {
    let p = page(s);
    let out = run(
        s,
        "visual.add",
        json!({"page": p, "visual_type": ty, "x": 0, "y": 0, "width": 400, "height": 300, "fields": fields}),
    );
    out["visual"].as_str().unwrap().to_string()
}

fn props(s: &mut Session, v: &str) -> Value {
    let p = page(s);
    run(s, "visual.props", json!({"page": p, "visual": v}))["props"].clone()
}

/// The per-value colours a visual holds: `{value text: colour}`.
fn value_colors(s: &mut Session, v: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for item in props(s, v)["series"].as_array().cloned().unwrap_or_default() {
        let Some(c) = item["color"].as_str() else {
            continue;
        };
        let key = match &item["target"] {
            Value::String(t) => t.split_once('=').map_or(t.clone(), |(_, v)| v.to_string()),
            Value::Object(o) => match &o["value"] {
                Value::String(x) => x.clone(),
                other => other.to_string(),
            },
            _ => continue,
        };
        out.insert(key, c.to_ascii_uppercase());
    }
    out
}

fn region_styles() -> Value {
    json!({"rules": [
        {"when": {"equals": ["West", "East"]}, "style": {"color": "#AA0000"}},
        {"when": {"equals": "North"}, "style": {"color": "#00AA00", "font_color": "#FFFFFF"}},
        {"when": {"blank": true}, "style": {"color": "#777777"}}
    ], "fallback": {"color": "#0000AA"}})
}

fn set(s: &mut Session, column: &str, styles: Value) -> Value {
    run(
        s,
        "column.set_value_styles",
        json!({"table": "Sales", "column": column, "styles": styles}),
    )
}

/// `{value text: rule}` of `column.value_styles`.
fn rules_of(s: &mut Session, column: &str) -> HashMap<String, Value> {
    let out = run(
        s,
        "column.value_styles",
        json!({"table": "Sales", "column": column}),
    );
    out["values"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| {
            let k = match &v["value"] {
                Value::String(x) => x.clone(),
                other => other.to_string(),
            };
            (k, v["rule"].clone())
        })
        .collect()
}

#[test]
fn rules_match_each_type_with_bounds_and_blanks() {
    let mut s = session();
    // text: a list, case-insensitive starts_with, case-sensitive contains, blank, fallback
    set(
        &mut s,
        "Product",
        json!({"rules": [
            {"when": {"equals": ["Apple", "Banana"]}, "style": {"color": "#111111"}},
            {"when": {"starts_with": "AP", "ignore_case": true}, "style": {"color": "#222222"}},
            {"when": {"contains": "apple"}, "style": {"color": "#333333"}},
            {"when": {"equals": "cherry"}, "style": {"color": "#444444"}}
        ], "fallback": {"color": "#999999"}}),
    );
    let r = rules_of(&mut s, "Product");
    assert_eq!(r["Apple"], json!(0));
    assert_eq!(r["Banana"], json!(0));
    assert_eq!(r["apricot"], json!(1));
    assert_eq!(r["Pineapple"], json!(2));
    // exact equality is case-sensitive unless ignore_case
    assert_eq!(r["Cherry"], json!("fallback"));
    // numbers: a closed lower bound, an open upper bound, a threshold; blank only by `blank`
    set(
        &mut s,
        "Amount",
        json!({"rules": [
            {"when": {"gte": 5, "lt": 12}, "style": {"color": "#111111"}},
            {"when": {"gt": 12, "lte": 20}, "style": {"color": "#222222"}},
            {"when": {"gte": 100}, "style": {"color": "#333333"}},
            {"when": {"blank": true}, "style": {"color": "#444444"}}
        ]}),
    );
    let r = rules_of(&mut s, "Amount");
    assert_eq!(r["5"], json!(0));
    assert_eq!(r["12"], Value::Null, "12 is outside both bounds: {r:?}");
    assert_eq!(r["20"], json!(1));
    assert_eq!(r["100"], json!(2));
    assert_eq!(r["null"], json!(3));
    // dates: an interval
    set(
        &mut s,
        "Day",
        json!({"rules": [
            {"when": {"gte": "2024-02-10", "lt": "2024-06-30"}, "style": {"color": "#111111"}}
        ], "fallback": {"color": "#999999"}}),
    );
    let r = rules_of(&mut s, "Day");
    let day = |d: &str| r.iter().find(|(k, _)| k.starts_with(d)).map(|(_, v)| v.clone());
    assert_eq!(day("2024-01-15"), Some(json!("fallback")));
    assert_eq!(day("2024-02-10"), Some(json!(0)));
    assert_eq!(day("2024-03-05"), Some(json!(0)));
    assert_eq!(day("2024-06-30"), Some(json!("fallback")));
    // the fallback styles blanks too
    assert_eq!(r["null"], json!("fallback"));
    // booleans
    set(
        &mut s,
        "Flag",
        json!({"rules": [{"when": {"equals": true}, "style": {"color": "#111111"}}]}),
    );
    let r = rules_of(&mut s, "Flag");
    assert_eq!(r["true"], json!(0));
    assert_eq!(r["false"], Value::Null);
    // conditions that do not fit the column's type are refused
    for (column, when) in [
        ("Amount", json!({"starts_with": "1"})),
        ("Product", json!({"gt": 3})),
        ("Flag", json!({"gte": true})),
        ("Day", json!({"equals": "not a date"})),
    ] {
        let e = s
            .execute(
                "column.set_value_styles",
                &json!({"table": "Sales", "column": column,
                        "styles": {"rules": [{"when": when, "style": {"color": "#111111"}}]}}),
            )
            .unwrap_err();
        assert!(!e.is_empty());
    }
}

#[test]
fn styles_survive_pbip_and_pbix_round_trips() {
    let mut s = session();
    set(&mut s, "Region", region_styles());
    let before = run(
        &mut s,
        "column.value_styles",
        json!({"table": "Sales", "column": "Region"}),
    )["styles"]
        .clone();
    assert!(before["rules"].as_array().is_some_and(|r| r.len() == 3));
    let dir = TempDir::new("value-styles");
    run(
        &mut s,
        "project.new",
        json!({"dir": dir.path(), "name": "Styles"}),
    );
    let pbix = dir.join("Styles.pbix");
    run(&mut s, "file.save_as", json!({"path": pbix}));
    for path in [dir.join("Styles.pbip"), pbix] {
        let mut t = Session::new();
        run(&mut t, "file.open", json!({"path": path}));
        let after = run(
            &mut t,
            "column.value_styles",
            json!({"table": "Sales", "column": "Region"}),
        )["styles"]
            .clone();
        assert_eq!(after, before, "{}", path.display());
    }
}

#[test]
fn applies_to_legends_categories_pies_tables_and_matrices() {
    let mut s = session();
    let legend = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Series", "field": "Sales[Region]"},
               {"role": "Y", "field": "[Total]"}]),
    );
    let category = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let pie = add(
        &mut s,
        "pieChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let table = add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let matrix = add(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let card = add(&mut s, "card", json!([{"role": "Values", "field": "[Total]"}]));
    let line = add(
        &mut s,
        "lineChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let out = set(&mut s, "Region", region_styles());
    for v in [&legend, &category, &pie] {
        let c = value_colors(&mut s, v);
        assert_eq!(c.get("West").map(String::as_str), Some("#AA0000"), "{v}: {c:?}");
        assert_eq!(c.get("East").map(String::as_str), Some("#AA0000"));
        assert_eq!(c.get("North").map(String::as_str), Some("#00AA00"));
        assert_eq!(c.get("South").map(String::as_str), Some("#0000AA"), "fallback");
        assert_eq!(c.get("null").map(String::as_str), Some("#777777"), "blank");
    }
    // tables and matrices: Field value conditional formats from the generated measures
    let measures = out["measures"].as_array().unwrap();
    let name = |attr: &str| {
        measures
            .iter()
            .find(|m| m["attribute"] == attr)
            .and_then(|m| m["measure"].as_str())
            .unwrap_or_else(|| panic!("no {attr} measure: {out}"))
            .to_string()
    };
    let (bg, fg) = (name("background"), name("font_color"));
    let cf = |s: &mut Session, v: &str| props(s, v)["conditional"].as_array().cloned().unwrap_or_default();
    let t = cf(&mut s, &table);
    let has = |list: &[Value], target: &str, series: &str, m: &str| {
        list.iter().any(|c| {
            c["target"] == target
                && c["series"] == series
                && c["rule"]["field_value"]["field"] == format!("[{m}]")
        })
    };
    assert!(has(&t, "background", "Sales[Region]", &bg), "{t:?}");
    assert!(has(&t, "font_color", "Sales[Region]", &fg), "{t:?}");
    let m = cf(&mut s, &matrix);
    assert!(has(&m, "background", "[Total]", &bg), "{m:?}");
    // the generated measures are hidden and give each value its colour
    let measure = run(&mut s, "measure.get", json!({"name": bg}));
    assert_eq!(measure["hidden"], true, "{measure}");
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"c\", [{bg}]) ORDER BY Sales[Region]")}),
    );
    let rows = q["results"][0]["rows"].to_string();
    assert!(
        rows.contains("#AA0000") && rows.contains("#00AA00") && rows.contains("#0000AA"),
        "{q}"
    );
    // a card and a line chart's category take no per-value colour: skipped, with the reason
    let skipped = out["skipped"].as_array().unwrap();
    for v in [&card, &line] {
        let found = skipped.iter().find(|x| x["visual"] == v.as_str());
        if v == &card {
            assert!(found.is_none(), "the card does not show the column");
        } else {
            assert!(
                found.is_some_and(|x| x["reason"].as_str().is_some_and(|r| !r.is_empty())),
                "{out}"
            );
        }
    }
    assert!(value_colors(&mut s, &line).is_empty());
}

/// The author's colour for `WEST` is that of the value `West` (G369): kept, then replaced in place.
#[test]
fn the_authors_colour_is_found_by_another_spelling() {
    let mut s = session();
    let fields = json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]);
    let chart = add(&mut s, "clusteredColumnChart", fields);
    let p = page(&s);
    run(
        &mut s,
        "visual.series",
        json!({"page": p, "visual": chart, "colors": {"Sales[Region]=WEST": "#123456"}}),
    );
    set(&mut s, "Region", region_styles());
    let c = value_colors(&mut s, &chart);
    let of = |c: &HashMap<String, String>, v: &str| c.get(v).cloned();
    assert_eq!(of(&c, "WEST").as_deref(), Some("#123456"), "{c:?}");
    assert_eq!(of(&c, "West"), None, "{c:?}");
    run(&mut s, "model.apply_value_styles", json!({"override": true}));
    let c = value_colors(&mut s, &chart);
    assert_eq!(of(&c, "WEST").as_deref(), Some("#AA0000"), "{c:?}");
    assert_eq!(of(&c, "West"), None, "{c:?}");
}

#[test]
fn keeps_the_authors_colour_unless_override_and_undoes_in_one_step() {
    let mut s = session();
    let chart = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let p = page(&s);
    run(
        &mut s,
        "visual.series",
        json!({"page": p, "visual": chart, "colors": {"Sales[Region]=West": "#123456"}}),
    );
    let out = set(&mut s, "Region", region_styles());
    let c = value_colors(&mut s, &chart);
    assert_eq!(c["West"], "#123456", "the author's colour stays");
    assert_eq!(c["East"], "#AA0000");
    assert!(
        out["skipped"].to_string().contains("author"),
        "the kept colour is reported: {out}"
    );
    // new rules replace BIcraft's own colours, not the author's
    let mut changed = region_styles();
    changed["rules"][0]["style"]["color"] = json!("#BB0000");
    set(&mut s, "Region", changed.clone());
    let c = value_colors(&mut s, &chart);
    assert_eq!(c["East"], "#BB0000");
    assert_eq!(c["West"], "#123456");
    // override replaces it, as one undo step
    let history = |s: &mut Session| {
        run(s, "edit.history", json!({}))["undo"]
            .as_array()
            .map_or(0, Vec::len)
    };
    let steps = history(&mut s);
    let out = run(&mut s, "model.apply_value_styles", json!({"override": true}));
    assert_eq!(out["changed"], true, "{out}");
    assert_eq!(value_colors(&mut s, &chart)["West"], "#BB0000");
    assert_eq!(history(&mut s), steps + 1);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(value_colors(&mut s, &chart)["West"], "#123456");
    // setting the styles and applying them is one step too: one undo takes both away
    let fresh = add(
        &mut s,
        "pieChart",
        json!([{"role": "Category", "field": "Sales[Product]"}, {"role": "Y", "field": "[Total]"}]),
    );
    set(
        &mut s,
        "Product",
        json!({"rules": [{"when": {"equals": "Apple"}, "style": {"color": "#00FF00"}}]}),
    );
    assert_eq!(value_colors(&mut s, &fresh)["Apple"], "#00FF00");
    run(&mut s, "edit.undo", json!({}));
    assert!(value_colors(&mut s, &fresh).is_empty());
    let styles = run(
        &mut s,
        "column.value_styles",
        json!({"table": "Sales", "column": "Product"}),
    );
    assert_eq!(styles["styles"], Value::Null);
    // removing the styles removes their colours and generated measures, keeps the author's
    set(&mut s, "Region", Value::Null);
    let c = value_colors(&mut s, &chart);
    assert_eq!(c.get("West").map(String::as_str), Some("#123456"));
    assert!(!c.contains_key("East"), "{c:?}");
}

#[test]
fn a_visual_that_gets_a_styled_column_takes_its_styles() {
    let mut s = session();
    set(&mut s, "Region", region_styles());
    let chart = add(
        &mut s,
        "donutChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    assert_eq!(value_colors(&mut s, &chart)["North"], "#00AA00");
    // one undo step takes the visual and its colours away together
    run(&mut s, "edit.undo", json!({}));
    assert!(s.report.as_ref().unwrap().pages[0].visuals.is_empty());
    // auto off: a new visual keeps the theme's colours until the styles are applied
    let mut off = region_styles();
    off["auto"] = json!(false);
    set(&mut s, "Region", off);
    let chart = add(
        &mut s,
        "donutChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    assert!(value_colors(&mut s, &chart).is_empty());
    run(&mut s, "model.apply_value_styles", json!({}));
    assert_eq!(value_colors(&mut s, &chart)["North"], "#00AA00");
}

/// How many pixels of the rendered page are exactly `rgb`.
fn count_pixels(s: &Session, rgb: (u8, u8, u8)) -> usize {
    let snap = s.snapshot();
    let fonts = bicraft_render::FontBook::bundled_only();
    let opts = bicraft_render::RenderOptions {
        system_fonts: false,
        ..Default::default()
    };
    let img =
        bicraft_render::render_page(&snap, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts).unwrap();
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    pm.pixels()
        .iter()
        .filter(|p| {
            let c = p.demultiply();
            (c.red(), c.green(), c.blue()) == rgb && c.alpha() == 255
        })
        .count()
}

#[test]
fn bicraft_draws_the_written_colours() {
    let mut s = session();
    let chart = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let p = page(&s);
    let table = run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "tableEx", "x": 500, "y": 0, "width": 300, "height": 300,
               "fields": [{"role": "Values", "field": "Sales[Region]"}]}),
    )["visual"]
        .as_str()
        .unwrap()
        .to_string();
    let red = (0xAA, 0x00, 0x00);
    let teal = (0x10, 0x80, 0x80);
    let none_before = (count_pixels(&s, red), count_pixels(&s, teal));
    set(
        &mut s,
        "Region",
        json!({"rules": [
            {"when": {"equals": "South"}, "style": {"color": "#AA0000", "background": "#108080"}}
        ]}),
    );
    assert!(!value_colors(&mut s, &chart).is_empty());
    assert!(props(&mut s, &table)["conditional"].is_array());
    let (bars, cells) = (count_pixels(&s, red), count_pixels(&s, teal));
    assert_eq!(none_before, (0, 0));
    // the South column is drawn in the rule's colour, the South cell's background too
    assert!(bars > 200, "bar pixels: {bars}");
    assert!(cells > 100, "cell pixels: {cells}");
}

/// Every `visual.json` text of a saved PBIP project.
fn visual_jsons(dir: &std::path::Path) -> String {
    let mut out = String::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else if p.file_name().is_some_and(|n| n == "visual.json") {
                out.push_str(&std::fs::read_to_string(&p).unwrap());
            }
        }
    }
    out
}

/// The text values of a `dax.evaluate` row that start with `data:`.
fn data_url(row: &Value) -> Option<String> {
    let found = |x: &Value| x.as_str().filter(|t| t.starts_with("data:")).map(str::to_string);
    match row {
        Value::Array(a) => a.iter().find_map(found),
        Value::Object(o) => o.values().find_map(found),
        _ => None,
    }
}

#[test]
fn icons_go_in_table_cells_as_svg_image_urls() {
    let mut s = session();
    let table = add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let matrix = add(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    // an unknown icon is refused with close matches
    let bad = s.execute(
        "column.set_value_styles",
        &json!({"table": "Sales", "column": "Region", "styles": {"rules": [
            {"when": {"equals": "West"}, "style": {"icon": "circle-che"}}]}}),
    );
    assert!(bad.as_ref().is_err_and(|e| e.contains("circle-check")), "{bad:?}");
    let out = set(
        &mut s,
        "Region",
        json!({"rules": [
            {"when": {"equals": "West"}, "style": {"icon": {"name": "circle-check", "color": "#AA0000"}}},
            {"when": {"equals": "East"}, "style": {"icon": "circle-x", "color": "#0000AA"}}
        ]}),
    );
    let icon = out["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["attribute"] == "icon")
        .and_then(|m| m["measure"].as_str())
        .unwrap_or_else(|| panic!("no icon measure: {out}"))
        .to_string();
    // a hidden Image URL measure gives each value its icon in its colour
    let m = run(&mut s, "measure.get", json!({"name": icon}));
    assert_eq!(m["hidden"], true, "{m}");
    assert_eq!(m["data_category"], "ImageUrl", "{m}");
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"i\", [{icon}]) ORDER BY Sales[Region]")}),
    );
    let rows = q["results"][0]["rows"].as_array().unwrap().clone();
    let url_of = |region: &str| {
        rows.iter()
            .find(|r| r.to_string().contains(&format!("\"{region}\"")))
            .and_then(data_url)
            .unwrap_or_default()
    };
    let west = url_of("West");
    assert!(west.starts_with("data:image/svg+xml;utf8,<svg"), "{q}");
    assert!(
        west.contains("%23AA0000") && !west.contains('#') && !west.contains('"'),
        "{west}"
    );
    assert!(
        !url_of("East").is_empty() && !url_of("East").contains("%230000AA"),
        "the style's colour is the cell's background, not the icon's: {q}"
    );
    assert!(url_of("North").is_empty(), "no rule, no icon: {q}");
    // the table's Region cells take the icon (Icons, Field value); the matrix is skipped
    let t = props(&mut s, &table)["conditional"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(
        t.iter().any(|c| c["target"] == "icon"
            && c["series"] == "Sales[Region]"
            && c["rule"]["icon_url"]["field"] == format!("[{icon}]")),
        "{t:?}"
    );
    let skipped = out["skipped"].as_array().unwrap();
    assert!(
        skipped
            .iter()
            .any(|x| x["visual"] == matrix.as_str() && x["attribute"] == "icon"),
        "{out}"
    );
    let mx = props(&mut s, &matrix)["conditional"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(mx.iter().all(|c| c["target"] != "icon"), "{mx:?}");
    // written as Desktop drew it: values.icon {kind: Icon, value: the measure}
    let dir = TempDir::new("value-styles-icons");
    run(&mut s, "project.new", json!({"dir": dir.path(), "name": "Icons"}));
    let written = visual_jsons(dir.path());
    assert!(
        written.contains("\"kind\": \"Icon\"") && written.contains(&format!("\"Property\": \"{icon}\"")),
        "{written}"
    );
    // rules without icons remove the table's icon format
    let out = set(
        &mut s,
        "Region",
        json!({"rules": [{"when": {"equals": "West"}, "style": {"color": "#AA0000"}}]}),
    );
    let t = props(&mut s, &table)["conditional"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    assert!(t.iter().all(|c| c["target"] != "icon"), "{t:?} {out}");
}

/// A style's `color` paints a table cell when the style has no `background`: an icon without a
/// colour of its own then takes `font_color`, else the theme's foreground, never the cell's
/// colour (red on red showed nothing, in Desktop and in BIcraft). With a `background`, `color`
/// is free for the icon.
#[test]
fn an_icon_never_takes_its_cells_background() {
    let mut s = session();
    add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let out = set(
        &mut s,
        "Region",
        json!({"rules": [
            {"when": {"equals": "West"}, "style": {"color": "#E81123", "icon": "flame"}},
            {"when": {"equals": "East"}, "style": {"color": "#E81123", "icon": "flame", "font_color": "#FFFFFF"}},
            {"when": {"equals": "North"}, "style": {"color": "#E81123", "icon": "flame", "background": "#FFF4CE"}}
        ]}),
    );
    let measure = |attr: &str| {
        out["measures"]
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["attribute"] == attr)
            .and_then(|m| m["measure"].as_str())
            .unwrap_or_else(|| panic!("no {attr} measure: {out}"))
            .to_string()
    };
    let (icon, background) = (measure("icon"), measure("background"));
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"i\", [{icon}], \"b\", [{background}])")}),
    );
    let rows = q["results"][0]["rows"].as_array().unwrap().clone();
    let cell = |region: &str| {
        let row = rows
            .iter()
            .find(|r| r.to_string().contains(&format!("\"{region}\"")))
            .unwrap_or_else(|| panic!("{region}: {q}"));
        let bg = row
            .as_object()
            .and_then(|o| o.values().find_map(|v| v.as_str().filter(|t| t.starts_with('#'))))
            .or_else(|| {
                row.as_array()
                    .and_then(|a| a.iter().find_map(|v| v.as_str().filter(|t| t.starts_with('#'))))
            })
            .unwrap_or_else(|| panic!("{region}: no background: {q}"))
            .to_string();
        (data_url(row).unwrap_or_default(), bg.replace('#', "%23"))
    };
    for region in ["West", "East", "North"] {
        let (url, bg) = cell(region);
        assert!(url.starts_with("data:image/svg+xml"), "{region}: {q}");
        assert!(
            !url.to_ascii_uppercase().contains(&bg.to_ascii_uppercase()),
            "{region}: the icon is drawn in its cell's colour {bg}: {url}"
        );
    }
    assert!(cell("East").0.contains("%23FFFFFF"), "font_color: {q}");
    assert!(
        cell("North").0.contains("%23E81123"),
        "color, the cell having a background: {q}"
    );
}

/// A 1 × 1 PNG, as a data URL.
const PNG: &str = "data:image/png;base64,iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

/// The fields of visual `v`: `(role, field text)`.
fn fields(s: &Session, v: &str) -> Vec<(String, String)> {
    let r = s.report.as_ref().unwrap();
    let vis = r.pages[0].visuals.iter().find(|x| x.name == v).unwrap();
    vis.fields
        .iter()
        .map(|b| (b.role.clone(), format!("{:?}", b.field)))
        .collect()
}

#[test]
fn images_are_bound_beside_the_column_in_tables_and_matrices() {
    let mut s = session();
    let table = add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    let matrix = add(
        &mut s,
        "pivotTable",
        json!([{"role": "Rows", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    // forms Desktop 2.160 did not draw, and images past the size limit, are refused
    for (image, says) in [
        ("data:image/svg+xml;base64,PHN2Zy8+", "base64"),
        ("data:image/jpeg;base64,/9j/4AAQ", "PNG"),
        ("data:image/png;base64,AAAA", "not a PNG"),
        ("ftp://example.com/a.png", "https://"),
    ] {
        let r = s.execute(
            "column.set_value_styles",
            &json!({"table": "Sales", "column": "Region", "styles": {"rules": [
                {"when": {"equals": "West"}, "style": {"image": image}}]}}),
        );
        assert!(r.as_ref().is_err_and(|e| e.contains(says)), "{image}: {r:?}");
    }
    let big = format!("https://example.com/{}", "a".repeat(40_000));
    let r = s.execute(
        "column.set_value_styles",
        &json!({"table": "Sales", "column": "Region", "styles": {"rules": [
            {"when": {"equals": "West"}, "style": {"image": big}}]}}),
    );
    assert!(r.as_ref().is_err_and(|e| e.contains("at most")), "{r:?}");
    let svg = "data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 2 2'><rect width='2' height='2' fill='%23AA0000'/></svg>";
    let out = set(
        &mut s,
        "Region",
        json!({"rules": [
            {"when": {"equals": "West"}, "style": {"image": PNG}},
            {"when": {"equals": "East"}, "style": {"image": svg}},
            {"when": {"equals": "North"}, "style": {"image": "https://example.com/north.png"}}
        ]}),
    );
    let image = out["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["attribute"] == "image")
        .and_then(|m| m["measure"].as_str())
        .unwrap_or_else(|| panic!("no image measure: {out}"))
        .to_string();
    let m = run(&mut s, "measure.get", json!({"name": image}));
    assert_eq!(m["data_category"], "ImageUrl", "{m}");
    assert_eq!(m["hidden"], true, "{m}");
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE SUMMARIZECOLUMNS(Sales[Region], \"i\", [{image}]) ORDER BY Sales[Region]")}),
    );
    let rows = q["results"][0]["rows"].to_string();
    assert!(
        rows.contains(PNG) && rows.contains("example.com/north.png"),
        "{q}"
    );
    // the table gets the measure right after the column; the matrix after its values
    let is_image = |f: &(String, String)| f.1.contains(&image);
    let t = fields(&s, &table);
    assert!(t.get(1).is_some_and(is_image), "{t:?}");
    assert_eq!(t.len(), 3, "{t:?}");
    let mx = fields(&s, &matrix);
    assert!(
        mx.last().is_some_and(|f| is_image(f) && f.0 == "Values"),
        "{mx:?}"
    );
    // applying again binds it once
    run(&mut s, "model.apply_value_styles", json!({}));
    assert_eq!(fields(&s, &table).iter().filter(|f| is_image(f)).count(), 1);
    assert_eq!(fields(&s, &matrix).iter().filter(|f| is_image(f)).count(), 1);
    // rules without images unbind it; removing the styles removes the measure with no broken field
    set(
        &mut s,
        "Region",
        json!({"rules": [{"when": {"equals": "West"}, "style": {"color": "#AA0000"}}]}),
    );
    assert!(!fields(&s, &table).iter().any(is_image));
    assert!(!fields(&s, &matrix).iter().any(is_image));
    set(
        &mut s,
        "Region",
        json!({"rules": [{"when": {"equals": "West"}, "style": {"image": PNG}}]}),
    );
    assert!(fields(&s, &table).iter().any(is_image));
    set(&mut s, "Region", Value::Null);
    assert!(!fields(&s, &table).iter().any(is_image));
    assert!(!fields(&s, &matrix).iter().any(is_image));
    assert!(s.execute("measure.get", &json!({"name": image})).is_err());
}

/// Violet pixels of the rendered page, anti-aliased ones too (blue well above green, red below
/// blue): what a #7F00FF stroke leaves on white or grey.
fn count_violet(s: &Session) -> usize {
    let snap = s.snapshot();
    let fonts = bicraft_render::FontBook::bundled_only();
    let opts = bicraft_render::RenderOptions {
        system_fonts: false,
        ..Default::default()
    };
    let img =
        bicraft_render::render_page(&snap, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts).unwrap();
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    pm.pixels()
        .iter()
        .filter(|p| {
            let c = p.demultiply();
            i32::from(c.blue()) > i32::from(c.green()) + 40 && c.red() < c.blue()
        })
        .count()
}

/// The generated icon measure is an Image URL measure in the snapshot; the table's Region cells
/// draw its icons (Icons › Field value) and a table showing the measure draws its images, as
/// Desktop 2.160 does (docs/formats/value-styles.md, "What Desktop draws").
#[test]
fn icon_measures_are_drawn_in_table_cells() {
    let mut s = session();
    let p = page(&s);
    run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "tableEx", "x": 0, "y": 0, "width": 300, "height": 300,
               "fields": [{"role": "Values", "field": "Sales[Region]"}]}),
    );
    assert_eq!(count_violet(&s), 0);
    let out = set(
        &mut s,
        "Region",
        json!({"rules": [{"when": {"equals": ["West", "East"]}, "style": {"icon": {"name": "circle-check", "color": "#7F00FF"}}}]}),
    );
    let icon = out["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["attribute"] == "icon")
        .and_then(|m| m["measure"].as_str())
        .unwrap_or_else(|| panic!("no icon measure: {out}"))
        .to_string();
    let snap = s.snapshot();
    let m = snap["model"]["tables"][0]["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["name"] == icon.as_str())
        .cloned()
        .unwrap_or_default();
    assert_eq!(m["data_category"], "ImageUrl", "{m}");
    let icons = count_violet(&s);
    assert!(icons > 10, "the cells' icons: {icons}");
    // a table showing the measure itself draws its images (bigger than the cells' icons)
    run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "tableEx", "x": 400, "y": 0, "width": 300, "height": 400,
               "fields": [{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": format!("[{icon}]")}]}),
    );
    let more = count_violet(&s);
    assert!(
        more > icons * 2,
        "the measure's images: {more} (icons alone {icons})"
    );
}

/// Saves `s` as a PBIP project and as a PBIX, and returns a session opened from each.
fn reopened(s: &mut Session, dir: &TempDir) -> Vec<(String, Session)> {
    run(s, "project.new", json!({"dir": dir.path(), "name": "Styles"}));
    let pbix = dir.join("Styles.pbix");
    run(s, "file.save_as", json!({"path": pbix}));
    [dir.join("Styles.pbip"), pbix]
        .into_iter()
        .map(|path| {
            let mut t = Session::new();
            run(&mut t, "file.open", json!({"path": path}));
            (path.display().to_string(), t)
        })
        .collect()
}

/// The generated measures of the model: (name, attribute, the column its annotation names).
fn generated(s: &Session) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    for t in &s.model.as_ref().unwrap().tables {
        for m in &t.measures {
            if let Some(a) = m.annotations.iter().find(|a| a.name == "BIcraft_ValueStylesOf") {
                let doc: Value = serde_json::from_str(&a.value).unwrap();
                out.push((
                    m.name.clone(),
                    doc["attribute"].as_str().unwrap_or_default().to_string(),
                    doc["column"].as_str().unwrap_or_default().to_string(),
                ));
            }
        }
    }
    out
}

/// A chart whose category has more than 500 values takes its colours from a hidden generated
/// measure as a "Field value" data colour, where its type takes one (a column chart); a pie,
/// whose data colours take no field-value format, is skipped with the reason.
#[test]
fn a_chart_past_500_categories_takes_a_colour_measure() {
    let mut s = session();
    run(
        &mut s,
        "table.import",
        json!({"name": "Codes", "m": "let Source = #table(type table [Code = text, Amount = Int64.Type], \
                List.Transform({1..600}, each {\"C\" & Text.From(_), _})) in Source"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Codes", "name": "Code total", "expression": "SUM(Codes[Amount])"}),
    );
    let fields =
        json!([{"role": "Category", "field": "Codes[Code]"}, {"role": "Y", "field": "[Code total]"}]);
    let chart = add(&mut s, "clusteredColumnChart", fields.clone());
    let pie = add(&mut s, "pieChart", fields);
    let out = run(
        &mut s,
        "column.set_value_styles",
        json!({"table": "Codes", "column": "Code", "styles": {
            "rules": [{"when": {"starts_with": "C1"}, "style": {"color": "#AA0000"}}],
            "fallback": {"color": "#0000AA"}}}),
    );
    let colour = out["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["attribute"] == "color")
        .and_then(|m| m["measure"].as_str())
        .unwrap_or_else(|| panic!("no colour measure: {out}"))
        .to_string();
    let has_cf = |s: &mut Session| {
        props(s, &chart)["conditional"].as_array().is_some_and(|l| {
            l.iter().any(|c| {
                c["target"] == "data_color" && c["rule"]["field_value"]["field"] == format!("[{colour}]")
            })
        })
    };
    assert!(has_cf(&mut s), "{}", props(&mut s, &chart));
    assert!(
        value_colors(&mut s, &chart).is_empty(),
        "no per-value colours past the cap"
    );
    assert_eq!(
        run(&mut s, "measure.get", json!({"name": colour}))["hidden"],
        true
    );
    let q = run(
        &mut s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"a\", CALCULATE([{colour}], Codes[Code] = \"C17\"), \
                                 \"b\", CALCULATE([{colour}], Codes[Code] = \"C250\"))")}),
    );
    let rows = q["results"][0]["rows"].to_string();
    assert!(rows.contains("#AA0000") && rows.contains("#0000AA"), "{q}");
    // the pie keeps its colours: skipped with the reason
    let skipped = out["skipped"].as_array().unwrap();
    assert!(
        skipped.iter().any(|x| x["visual"] == pie.as_str()
            && x["reason"]
                .as_str()
                .is_some_and(|r| r.contains("500") && r.contains("field-value"))),
        "{out}"
    );
    assert!(value_colors(&mut s, &pie).is_empty());
    // applying again changes nothing and makes no second measure
    let again = run(&mut s, "model.apply_value_styles", json!({}));
    assert_eq!(again["changed"], false, "{again}");
    assert_eq!(generated(&s).iter().filter(|g| g.1 == "color").count(), 1);
    // what was written survives PBIP and PBIX
    let dir = TempDir::new("value-styles-cap");
    for (path, mut t) in reopened(&mut s, &dir) {
        assert!(has_cf(&mut t), "{path}");
        assert_eq!(
            generated(&t).iter().filter(|g| g.1 == "color").count(),
            1,
            "{path}"
        );
    }
}

/// The `dataPoint.fill` of `value` in a visual's objects.
fn fill_of(s: &Session, visual: &str, value: &str) -> Value {
    let v = s.report.as_ref().unwrap().pages[0]
        .visuals
        .iter()
        .find(|v| v.name == visual)
        .unwrap();
    v.visual_extra["objects"]["dataPoint"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|e| e["selector"].to_string().contains(&format!("'{value}'")))
        .map(|e| e["properties"]["fill"].clone())
        .unwrap_or(Value::Null)
}

/// A theme colour in a style follows the theme: a chart refers to the theme's colour, and a theme
/// change rewrites the generated measures, in the theme command's undo step.
#[test]
fn theme_colours_follow_the_theme() {
    let mut s = session();
    let chart = add(
        &mut s,
        "clusteredColumnChart",
        json!([{"role": "Category", "field": "Sales[Region]"}, {"role": "Y", "field": "[Total]"}]),
    );
    let p = page(&s);
    run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "tableEx", "x": 500, "y": 0, "width": 300, "height": 300,
               "fields": [{"role": "Values", "field": "Sales[Region]"}]}),
    );
    let out = set(
        &mut s,
        "Region",
        json!({"rules": [{"when": {"equals": "South"}, "style": {"color": {"theme": 3}}}]}),
    );
    let bg = out["measures"]
        .as_array()
        .unwrap()
        .iter()
        .find(|m| m["attribute"] == "background")
        .and_then(|m| m["measure"].as_str())
        .unwrap_or_else(|| panic!("{out}"))
        .to_string();
    // the chart refers to the theme's third data colour (swatch 4), not to its value
    let fill = fill_of(&s, &chart, "South");
    assert_eq!(
        fill["solid"]["color"]["expr"]["ThemeDataColor"]["ColorId"], 4,
        "{fill}"
    );
    let dax = |s: &mut Session| run(s, "measure.get", json!({"name": bg}))["expression"].to_string();
    // the chart's colours as the renderer gets them
    let drawn = |s: &Session| {
        let snap = s.snapshot();
        snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["name"] == chart.as_str())
            .map(|v| v["format"]["series_colors"].to_string())
            .unwrap_or_default()
    };
    let before = dax(&mut s);
    assert!(!before.contains("#108080"));
    // a new theme: the measure gives the new colour, and BIcraft draws the chart's bar in it
    let theme = run(
        &mut s,
        "theme.set_colors",
        json!({"data_colors": ["#111111", "#222222", "#108080", "#444444"]}),
    );
    assert!(dax(&mut s).contains("#108080"), "{theme}");
    assert_eq!(fill_of(&s, &chart, "South"), fill, "the chart's reference stays");
    assert!(drawn(&s).contains("#108080"), "{}", drawn(&s));
    // one undo takes the theme and the measure's colours back together
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(dax(&mut s), before);
    run(&mut s, "edit.redo", json!({}));
    // the reference survives PBIP and PBIX
    let dir = TempDir::new("value-styles-theme");
    for (path, t) in reopened(&mut s, &dir) {
        assert_eq!(fill_of(&t, &chart, "South"), fill, "{path}");
    }
}

/// A renamed column's generated measures follow it, renamed with it, and are never made twice;
/// a rename BIcraft did not see (the lineage tag kept, as another tool keeps it) finds them too.
#[test]
fn a_renamed_column_keeps_its_generated_measures() {
    let mut s = session();
    let table = add(
        &mut s,
        "tableEx",
        json!([{"role": "Values", "field": "Sales[Region]"}, {"role": "Values", "field": "[Total]"}]),
    );
    set(&mut s, "Region", region_styles());
    let count = |s: &Session, attr: &str| generated(s).iter().filter(|g| g.1 == attr).count();
    assert_eq!(count(&s, "background"), 1);
    run(
        &mut s,
        "column.rename",
        json!({"table": "Sales", "name": "Region", "new_name": "Area", "update_report": true}),
    );
    let names: Vec<String> = generated(&s).into_iter().map(|g| g.0).collect();
    assert!(names.iter().any(|n| n == "Area value background"), "{names:?}");
    assert!(!names.iter().any(|n| n.starts_with("Region ")), "{names:?}");
    assert!(generated(&s).iter().all(|g| g.2 == "Area"), "{:?}", generated(&s));
    // the table's format reads the renamed measure
    let cf = props(&mut s, &table)["conditional"].to_string();
    assert!(cf.contains("[Area value background]"), "{cf}");
    // applying again makes none twice
    let again = run(&mut s, "model.apply_value_styles", json!({}));
    assert!(!again["measures"].to_string().contains("created"), "{again}");
    assert_eq!(count(&s, "background"), 1);
    // a rename BIcraft did not see: the column keeps its lineage tag
    {
        let m = s.model.as_mut().unwrap();
        let c = m.tables[0].columns.iter_mut().find(|c| c.name == "Area").unwrap();
        assert!(c.lineage_tag.is_some());
        c.name = "Zone".into();
    }
    let p = page(&s);
    let out = run(
        &mut s,
        "visual.add",
        json!({"page": p, "visual_type": "tableEx", "x": 500, "y": 0, "width": 300, "height": 300,
               "fields": [{"role": "Values", "field": "Sales[Zone]"}]}),
    );
    assert!(
        out["value_styles"]["applied"]
            .as_array()
            .is_some_and(|a| !a.is_empty()),
        "{out}"
    );
    assert!(
        !out["value_styles"]["measures"].to_string().contains("created"),
        "{out}"
    );
    assert_eq!(count(&s, "background"), 1);
    assert!(generated(&s).iter().all(|g| g.2 == "Zone"), "{:?}", generated(&s));
}

/// Codes whose letters a language may take for one, among `more` plain ones.
fn letters(s: &mut Session, more: usize) {
    run(s, "table.import", json!({"name": "Codes", "m": letters_m(more)}));
    run(
        s,
        "measure.add",
        json!({"table": "Codes", "name": "Code total", "expression": "SUM(Codes[Amount])"}),
    );
}

fn letters_m(more: usize) -> String {
    format!(
        "let Source = #table(type table [Code = text, Amount = Int64.Type], \
            {{{{\"Ω1\", 1}}, {{\"ω2\", 2}}, {{\"École\", 3}}, {{\"éCOLE sup\", 4}}, {{\"STRASSE\", 5}}, {{\"straße 2\", 6}}, {{\"ıı\", 7}}, {{\"West\", 8}}}} \
            & List.Transform({{1..{more}}}, each {{\"C\" & Text.From(_), _}})) in Source"
    )
}

/// A rule that ignores the case gives a chart's value the colour the generated measure gives it: both take two
/// letters for one as DAX's `=` does (G420).
#[test]
fn a_rule_that_ignores_the_case_colours_as_its_measure_does() {
    let mut s = session();
    letters(&mut s, 600);
    let fields =
        json!([{"role": "Category", "field": "Codes[Code]"}, {"role": "Y", "field": "[Code total]"}]);
    add(&mut s, "clusteredColumnChart", fields);
    let mut seen = std::collections::HashSet::new();
    for when in [
        json!({"equals": ["ω1", "Ω2", "éCOLE", "strasse", "II"], "ignore_case": true}),
        json!({"starts_with": "ω", "ignore_case": true}),
        json!({"starts_with": "ÉC", "ignore_case": true}),
        json!({"starts_with": "stras", "ignore_case": true}),
        json!({"contains": "ω", "ignore_case": true}),
        json!({"contains": "COLE", "ignore_case": true}),
        json!({"contains": "SS", "ignore_case": true}),
    ] {
        let out = run(
            &mut s,
            "column.set_value_styles",
            json!({"table": "Codes", "column": "Code", "styles": {
                "rules": [{"when": when, "style": {"color": "#AA0000"}}], "fallback": {"color": "#0000AA"}}}),
        );
        let made = out["measures"].as_array().unwrap().iter();
        let made = made
            .filter(|m| m["attribute"] == "color")
            .find_map(|m| m["measure"].as_str());
        let made = made
            .unwrap_or_else(|| panic!("no colour measure: {out}"))
            .to_string();
        let said = run(
            &mut s,
            "column.value_styles",
            json!({"table": "Codes", "column": "Code", "limit": 2000}),
        );
        for v in said["values"].as_array().unwrap() {
            let code = v["value"].as_str().unwrap();
            if code.starts_with('C') {
                continue;
            }
            let q = run(
                &mut s,
                "dax.evaluate",
                json!({"query": format!("EVALUATE ROW(\"a\", CALCULATE([{made}], Codes[Code] = \"{code}\"))")}),
            );
            let measured = q["results"][0]["rows"].to_string().contains("#AA0000");
            assert_eq!(v["color"] == "#AA0000", measured, "{when}, {code}: {v} {q}");
            seen.insert(measured);
        }
    }
    assert_eq!(
        seen.len(),
        2,
        "both a value that meets a rule and one that does not"
    );
}

/// A colour BIcraft gave the value `West` through the entry the report spells `WEST` is its own: past the most
/// values coloured one by one it goes, with the others (G420).
#[test]
fn a_colour_written_under_another_spelling_goes_with_the_others() {
    let mut s = session();
    letters(&mut s, 3);
    let fields =
        json!([{"role": "Category", "field": "Codes[Code]"}, {"role": "Y", "field": "[Code total]"}]);
    let chart = add(&mut s, "clusteredColumnChart", fields);
    let p = page(&s);
    run(
        &mut s,
        "visual.series",
        json!({"page": p, "visual": chart, "colors": {"Codes[Code]=WEST": "#123456"}}),
    );
    run(
        &mut s,
        "column.set_value_styles",
        json!({"table": "Codes", "column": "Code", "styles": {"rules": [{"when": {"equals": "West"}, "style": {"color": "#AA0000"}}]}}),
    );
    run(&mut s, "model.apply_value_styles", json!({"override": true}));
    let c = value_colors(&mut s, &chart);
    assert_eq!(c.get("WEST").map(String::as_str), Some("#AA0000"), "{c:?}");
    // one the author gives since
    run(
        &mut s,
        "visual.series",
        json!({"page": p, "visual": chart, "colors": {"Codes[Code]=ω2": "#654321"}}),
    );
    // the table has many more values now
    run(
        &mut s,
        "query.apply",
        json!({"queries": [{"name": "Codes", "expression": letters_m(600)}]}),
    );
    run(&mut s, "model.apply_value_styles", json!({}));
    let c = value_colors(&mut s, &chart);
    assert_eq!(c.get("WEST"), None, "{c:?}");
    assert_eq!(c.get("ω2").map(String::as_str), Some("#654321"), "{c:?}");
}
