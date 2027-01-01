//! Renderer unit tests: every visual family renders from a synthetic snapshot without panicking,
//! and hostile snapshots never crash.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::*;

fn snap(visuals: Value) -> Value {
    json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": [{"name": "Sales", "columns": [{"name": "Region", "data_type": "string"}],
                  "measures": [{"name": "Total", "format_string": "#,0"}]}]},
        "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Page 1", "width": 640, "height": 360, "visuals": visuals}]}
    })
}

fn data(cols: Value, rows: Value) -> Value {
    json!({"status": "ok", "columns": cols, "rows": rows})
}

fn cat_val() -> Value {
    data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([["North", 120.0], ["South", 80.0], ["East", 45.5], ["West", -10.0]]),
    )
}

fn opts() -> RenderOptions {
    RenderOptions {
        system_fonts: false,
        ..RenderOptions::default()
    }
}

fn render(s: &Value) -> PageImage {
    let fonts = FontBook::bundled_only();
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts()).unwrap()
}

/// Share of pixels that are not white.
fn ink(img: &PageImage) -> f64 {
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let n = pm
        .pixels()
        .iter()
        .filter(|p| p.red() < 245 || p.green() < 245 || p.blue() < 245)
        .count();
    n as f64 / pm.pixels().len() as f64
}

#[test]
fn every_family_renders() {
    let types = [
        "card",
        "cardVisual",
        "multiRowCard",
        "clusteredColumnChart",
        "stackedColumnChart",
        "hundredPercentStackedColumnChart",
        "clusteredBarChart",
        "stackedBarChart",
        "hundredPercentStackedBarChart",
        "lineChart",
        "areaChart",
        "stackedAreaChart",
        "lineClusteredColumnComboChart",
        "lineStackedColumnComboChart",
        "pieChart",
        "donutChart",
        "tableEx",
        "pivotTable",
        "slicer",
        "listSlicer",
        "advancedSlicerVisual",
        "textSlicer",
        "gauge",
        "kpi",
        "funnel",
        "waterfallChart",
        "treemap",
        "ribbonChart",
    ];
    for t in types {
        let s = snap(
            json!([{"name": "v", "type": t, "x": 10, "y": 10, "z": 0, "width": 400, "height": 250, "title": "T",
                              "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                                         {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}],
                              "data": cat_val()}]),
        );
        let img = render(&s);
        assert_eq!((img.width, img.height), (640, 360), "{t}");
        assert_eq!(img.visuals.len(), 1);
        assert_eq!(img.visuals[0].status, "drawn", "{t}");
        assert!(ink(&img) > 0.001, "{t}: nothing drawn ({})", ink(&img));
    }
}

#[test]
fn scatter_text_shapes_buttons_images_and_unknown() {
    let s = snap(json!([
        {"name": "sc", "type": "scatterChart", "x": 0, "y": 0, "width": 300, "height": 200,
         "fields": [{"role": "Category", "kind": "column", "name": "Region"}],
         "data": data(json!([{"name": "Region", "role": "Category"}, {"name": "A", "role": "X", "kind": "measure"}, {"name": "B", "role": "Y", "kind": "measure"}]),
                      json!([["a", 1, 2], ["b", 3, 5], ["c", 4, 1]]))},
        {"name": "tx", "type": "textbox", "x": 310, "y": 0, "width": 300, "height": 100,
         "text": {"paragraphs": [{"align": "center", "runs": [{"text": "Hello world, this is a long line that wraps", "bold": true, "font_size": 14}]}]}},
        {"name": "bt", "type": "actionButton", "x": 310, "y": 110, "width": 120, "height": 40,
         "button": {"text": "Back", "icon": "back", "fill": "#E6E6E6", "show_fill": true}},
        {"name": "sh", "type": "shape", "x": 440, "y": 110, "width": 100, "height": 60},
        {"name": "im", "type": "image", "x": 310, "y": 180, "width": 100, "height": 100},
        {"name": "cv", "type": "someCustomVisual1234", "x": 420, "y": 200, "width": 200, "height": 100, "title": "Custom"},
        {"name": "nv", "type": "pageNavigator", "x": 0, "y": 300, "width": 300, "height": 40},
        {"name": "hd", "type": "card", "hidden": true, "x": 0, "y": 0, "width": 10, "height": 10},
        {"name": "gr", "type": null, "x": 0, "y": 0, "width": 10, "height": 10}
    ]));
    let img = render(&s);
    let st: Vec<(&str, &str)> = img.visuals.iter().map(|v| (v.name.as_str(), v.status)).collect();
    assert_eq!(
        st,
        vec![
            ("sc", "drawn"),
            ("tx", "drawn"),
            ("bt", "drawn"),
            ("sh", "drawn"),
            ("im", "drawn"),
            ("cv", "placeholder"),
            ("nv", "drawn")
        ]
    );
}

/// A custom visual (the snapshot's `custom_visual`) is a placeholder that shows the package's
/// icon above its display name; BIcraft never runs its code.
#[test]
fn a_custom_visual_is_its_icon_and_name() {
    // a 16×16 red PNG of our own
    let mut pm = tiny_skia::Pixmap::new(16, 16).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(220, 20, 20, 255));
    let png = pm.encode_png().unwrap();
    let id = "0123456789abcdef0123456789abcdef";
    let cv = json!({"name": "tinyGuid", "display_name": "Tiny",
                    "icon": {"id": id, "mime": "image/png", "width": 16, "height": 16}});
    let s = snap(json!([
        {"name": "cv", "type": "tinyGuid", "x": 0, "y": 0, "width": 200, "height": 160, "custom_visual": cv},
        {"name": "small", "type": "tinyGuid", "x": 300, "y": 0, "width": 40, "height": 20, "custom_visual": cv}
    ]));
    let fonts = FontBook::bundled_only();
    let assets: HashMap<String, Vec<u8>> = [(id.to_string(), png)].into();
    let img = render_page(&s, 0, &assets, &fonts, &opts()).unwrap();
    assert_eq!(img.visuals[0].status, "placeholder");
    assert!(
        img.visuals[0]
            .note
            .as_deref()
            .unwrap_or("")
            .contains("never runs")
    );
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let red = pm
        .pixels()
        .iter()
        .filter(|p| p.red() > 180 && p.green() < 80 && p.blue() < 80)
        .count();
    assert!(red > 100, "the icon is drawn ({red} red pixels)");
    // the name under the icon: dark text pixels between the icon's bottom and the box's
    let w = pm.width() as usize;
    let is_red = |p: &tiny_skia::PremultipliedColorU8| p.red() > 180 && p.green() < 80;
    let icon_bottom = (0..pm.height() as usize)
        .filter(|y| (0..200.min(w)).any(|x| is_red(&pm.pixels()[y * w + x])))
        .max()
        .unwrap();
    let text = (icon_bottom + 1..(icon_bottom + 60).min(pm.height() as usize))
        .flat_map(|y| (10..190.min(w)).map(move |x| y * w + x))
        .filter(|&i| {
            let p = pm.pixels()[i];
            p.alpha() > 0 && p.red().max(p.green()).max(p.blue()) < 170
        })
        .count();
    assert!(text > 20, "the name is drawn under the icon ({text} text pixels)");
    // without the asset, and in a box too small for the icon: the labelled box only
    let img = render(&s);
    assert_eq!(img.visuals.len(), 2);
}

/// The placeholder says which fields the visual holds, a line per data role in the package's
/// order and words, as many as fit; without a field it is the icon and name alone.
#[test]
fn a_custom_visual_says_which_fields_it_holds() {
    let cv = json!({"name": "tinyGuid", "display_name": "Tiny", "icon": null});
    let roles = json!([
        {"name": "measure", "kind": "measure", "display_name": "Amounts"},
        {"name": "category", "kind": "grouping", "display_name": "Split by"},
        {"name": "empty", "kind": "grouping", "display_name": "Nothing here"}
    ]);
    let fields = json!([
        {"role": "category", "kind": "column", "name": "Region", "label": "Region"},
        {"role": "measure", "kind": "aggregation", "name": "Amount", "label": "Sum of Amount"},
        {"role": "Category", "kind": "column", "name": "Year", "label": null},
        {"role": "old role", "kind": "measure", "text": "[Total]"}
    ]);
    let visual = |name: &str, x: u32, height: u32, fields: &Value| {
        json!({"name": name, "type": "tinyGuid", "x": x, "y": 0, "width": 200, "height": height,
               "custom_visual": cv, "roles": roles, "fields": fields})
    };
    let s = snap(json!([
        visual("all", 0, 160, &fields),
        visual("none", 220, 160, &json!([])),
        visual("low", 440, 64, &fields),
        visual("flat", 660, 24, &fields),
    ]));
    let o = RenderOptions {
        text_dump: true,
        ..opts()
    };
    let img = render_page(
        &s,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let drawn = |i: usize| -> Vec<&str> {
        img.texts[img.visuals[i].texts.clone()]
            .iter()
            .map(|t| t.text.as_str())
            .collect()
    };
    assert_eq!(
        drawn(0),
        [
            "Tiny",
            "Amounts: Sum of Amount",
            "Split by: Region, Year",
            "old role: [Total]"
        ]
    );
    assert_eq!(drawn(1), ["Tiny"]);
    // no room for all of them: the last line drawn says there are more
    let low = drawn(2);
    assert!(low.len() > 1 && low.len() < 4, "{low:?}");
    assert_eq!((low[0], *low.last().unwrap()), ("Tiny", "…"));
    // and none at all where even the name has no room
    assert!(drawn(3).iter().all(|t| *t == "Tiny"), "{:?}", drawn(3));
}

#[test]
fn a_hidden_group_hides_its_members() {
    let s = snap(json!([
        {"name": "g", "type": null, "hidden": true, "x": 0, "y": 0, "width": 200, "height": 100},
        {"name": "c1", "type": "shape", "parent_group": "g", "x": 0, "y": 0, "width": 100, "height": 100},
        {"name": "inner", "type": null, "parent_group": "g", "x": 0, "y": 0, "width": 100, "height": 100},
        {"name": "c2", "type": "shape", "parent_group": "inner", "x": 100, "y": 0, "width": 100, "height": 100},
        {"name": "shown", "type": "shape", "x": 210, "y": 0, "width": 100, "height": 100}
    ]));
    let img = render(&s);
    let names: Vec<&str> = img.visuals.iter().map(|v| v.name.as_str()).collect();
    assert_eq!(names, vec!["shown"]);
}

#[test]
fn no_data_says_so() {
    let s = snap(
        json!([{"name": "v", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 300, "height": 200,
        "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"}, {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}],
        "data": {"status": "unavailable", "reason": "no table data"}}]),
    );
    let img = render(&s);
    assert_eq!(img.visuals[0].status, "no_data");
    assert!(
        img.visuals[0]
            .note
            .as_deref()
            .unwrap_or("")
            .contains("no table data")
    );
}

#[test]
fn page_selection_and_scale() {
    let s = snap(json!([]));
    assert_eq!(find_page(&s, "p1"), Some(0));
    assert_eq!(find_page(&s, "page 1"), Some(0));
    assert_eq!(find_page(&s, "0"), Some(0));
    assert_eq!(find_page(&s, "1"), None);
    let fonts = FontBook::bundled_only();
    let o = RenderOptions { scale: 2.0, ..opts() };
    let img = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    assert_eq!((img.width, img.height), (1280, 720));
    let o = RenderOptions {
        scale: 100.0,
        max_pixels: 1_000_000,
        ..opts()
    };
    let img = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    assert!(u64::from(img.width) * u64::from(img.height) <= 1_000_000);
    assert!(matches!(
        render_page(&s, 3, &HashMap::<String, Vec<u8>>::new(), &fonts, &o),
        Err(RenderError::PageNotFound(_))
    ));
    assert_eq!(
        render_page(&json!({}), 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap_err(),
        RenderError::NoReport
    );
}

#[test]
fn background_images_and_wallpaper() {
    let mut pm = tiny_skia::Pixmap::new(4, 4).unwrap();
    pm.fill(tiny_skia::Color::from_rgba8(0, 0, 255, 255));
    let id = "0123456789abcdef0123456789abcdef".to_string();
    let mut assets = HashMap::new();
    assets.insert(id.clone(), pm.encode_png().unwrap());
    let mut s = snap(json!([]));
    s["report"]["pages"][0]["background_image"] =
        json!({"image": {"id": id, "mime": "image/png", "width": 4, "height": 4}, "fit": "fit"});
    let fonts = FontBook::bundled_only();
    let img = render_page(&s, 0, &assets, &fonts, &opts()).unwrap();
    let out = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let p = out.pixel(320, 180).unwrap();
    assert_eq!((p.red(), p.green(), p.blue()), (0, 0, 255));
}

#[test]
fn hostile_snapshots_do_not_crash() {
    let nasty = [
        json!({"report": {"pages": [{"width": 1e300, "height": -5, "visuals": [{"type": "card", "width": 1e12, "height": f64::MAX}]}]}}),
        json!({"report": {"pages": [{"visuals": [{"type": "tableEx", "x": 0, "y": 0, "width": 100, "height": 100,
            "fields": [{"role": "Values", "kind": "column", "name": "x"}],
            "data": {"status": "ok", "columns": [{"name": "x"}], "rows": [[{"deep": [1, 2]}], ["a"], [null], [true], [1e308]],
                     "cell_styles": [{"r": 0, "c": 0, "bg": "#zzz", "bar": {"from": -5, "to": 99, "color": "#f00"}, "icon": {"name": "../../x"}}]}}]}]}}),
        json!({"report": {"pages": [{"visuals": [{"type": "pieChart", "width": 50, "height": 50, "fields": [{"role": "Y"}],
            "data": {"status": "ok", "columns": [{"name": "v", "role": "Y", "kind": "measure"}], "rows": [[-1], [0], [f64::MIN_POSITIVE]]}}]}]}}),
        json!({"report": {"pages": [{"visuals": [{"type": "textbox", "width": 3, "height": 3, "text": {"paragraphs": [{"runs": [{"text": "x".repeat(50000), "font_size": 1e9}]}]}}]}]}}),
        json!({"report": {"pages": [{"visuals": [{"type": "lineChart", "width": 300, "height": 200, "format": {"y_axis": {"log": true, "min": -1, "max": 0}},
            "fields": [{"role": "Category"}], "data": {"status": "ok", "columns": [{"name": "c", "role": "Category"}, {"name": "v", "role": "Y", "kind": "measure"}],
            "rows": [["a", 0], ["b", -3], ["c", null]]}}]}]}}),
        json!({"report": {"pages": [{"visuals": [{"type": "clusteredColumnChart", "width": 300, "height": 200, "format": {"small_multiples": {"column": 7}},
            "fields": [{"role": "Category"}], "data": {"status": "ok", "columns": [{"name": "c", "role": "Category"}], "rows": [["a"]]}}]}]}}),
        json!({"report": {"pages": "nope"}}),
        json!(null),
    ];
    let fonts = FontBook::bundled_only();
    for s in nasty {
        let _ = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &opts());
    }
}

/// Regression: a header variable once shadowed the visual's `y`, drawing every visual at the top.
#[test]
fn spotlight_fades_the_other_visuals() {
    let chart = |name: &str, x: i32| {
        json!({"name": name, "type": "clusteredColumnChart", "x": x, "y": 20, "width": 300, "height": 300,
               "fields": [{"role": "Category", "kind": "column", "name": "Region"}], "data": cat_val()})
    };
    let mut s = snap(json!([chart("a", 10), chart("b", 330)]));
    // the ink of the page's left and right halves
    let halves = |s: &Value| {
        let img = render(s);
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let half = pm.width() / 2;
        let ink = |x0: u32, x1: u32| {
            (0..pm.height())
                .flat_map(|y| (x0..x1).map(move |x| (x, y)))
                .filter(|(x, y)| pm.pixel(*x, *y).is_some_and(|p| p.red() < 200))
                .count()
        };
        (ink(0, half), ink(half, pm.width()))
    };
    let (a0, b0) = halves(&s);
    s["interaction"] = json!({"spotlight": {"page": "p1", "visual": "a"}});
    let (a1, b1) = halves(&s);
    assert_eq!(a1, a0, "the spotlight visual is drawn as before");
    assert!(b0 > 500 && b1 * 10 < b0, "{b0} {b1}");
    // another page's spotlight, or a visual that is not there, dims nothing
    for spot in [
        json!({"page": "p2", "visual": "a"}),
        json!({"page": "p1", "visual": "zz"}),
    ] {
        s["interaction"] = json!({"spotlight": spot});
        assert_eq!(halves(&s), (a0, b0));
    }
}

#[test]
fn visuals_are_drawn_at_their_position() {
    let s = snap(
        json!([{"name": "v", "type": "clusteredColumnChart", "x": 300, "y": 200, "width": 300, "height": 150,
        "title": "T", "fields": [{"role": "Category", "kind": "column", "name": "Region"}], "data": cat_val()}]),
    );
    let img = render(&s);
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let ink_in = |y0: u32, y1: u32| {
        (y0..y1)
            .flat_map(|y| (0..pm.width()).map(move |x| (x, y)))
            .filter(|(x, y)| pm.pixel(*x, *y).is_some_and(|p| p.red() < 200))
            .count()
    };
    assert_eq!(ink_in(0, 195), 0, "nothing above the visual");
    assert!(ink_in(200, 350) > 500);
}

#[test]
fn snapshot_strings_captions_and_formatting_keys() {
    let fonts = FontBook::bundled_only();
    let snap = json!({"ui": {"strings": {"blank": "(Vide)", "total": "Total FR", "aggregations": {"sum": "Somme de {0}"}}},
                      "report": {"theme": null, "pages": []}});
    let ctx = data::Ctx::new(&snap, &fonts, None);
    assert_eq!(ctx.blank(), "(Vide)");
    assert_eq!(ctx.t("total", "Total"), "Total FR");
    assert_eq!(ctx.t("search", "Search"), "Search");
    assert_eq!(ctx.agg_name("Sum", "Amount").as_deref(), Some("Somme de Amount"));
    let v = json!({"auto_title": "Ventes par Ville", "fields": [{"role": "Y", "name": "Total", "caption": "Ventes"}]});
    assert_eq!(data::auto_title(&v, &ctx.loc), "Ventes par Ville");
    // gauge axis from format.gauge, data labels without display units
    let s = snap_with(
        json!([{"name": "g", "type": "gauge", "x": 0, "y": 0, "width": 300, "height": 200,
        "format": {"gauge": {"min": 0, "max": 2, "target": 1}, "labels": {"display_units": 1}},
        "fields": [{"role": "Y", "kind": "measure", "name": "Total"}],
        "data": data(json!([{"name": "Total", "role": "Y", "kind": "measure"}]), json!([[0.5]]))}]),
    );
    assert_eq!(render(&s).visuals[0].status, "drawn");
    let f = data::vis_format(&json!({"format": {"labels": {"display_units": 1}}}), "col", &ctx);
    assert_eq!(charts::lbl(417_736.0, None, &f, &ctx), "417,736");
}

#[test]
fn a_custom_theme_without_a_base_theme_draws_classic_titles() {
    // Power BI Desktop 2.159.1231.0 (2026-11-24): a report with only a custom theme (no base
    // theme) keeps the classic look's light grey regular titles, with the custom data colours
    let fonts = FontBook::bundled_only();
    let theme = json!({"data_colors": ["#7B2CBF"], "foreground": "#252423", "background": "#FFFFFF", "classic": true});
    let snap = json!({"report": {"theme": theme, "pages": []}});
    let ctx = data::Ctx::new(&snap, &fonts, None);
    let f = data::vis_format(&json!({}), "col", &ctx);
    assert_eq!(f.title.color, data::CLASSIC_TITLE);
    assert_eq!(data::palette(&theme)[0], Rgb(0x7b, 0x2c, 0xbf));
    // a theme with a base theme keeps the themed titles
    let snap = json!({"report": {"theme": {"data_colors": ["#7B2CBF"]}, "pages": []}});
    let ctx = data::Ctx::new(&snap, &fonts, None);
    assert_ne!(
        data::vis_format(&json!({}), "col", &ctx).title.color,
        data::CLASSIC_TITLE
    );
}

/// A dark custom theme over the classic look: the colour classes it sets (`foreground`,
/// `foregroundNeutralSecondary`, `backgroundLight`) replace the classic look's fixed greys in
/// titles, axis labels, legends, slicers, tables and cards (Microsoft Learn, "Create custom
/// report themes": structural colours), so every text reads on the theme's background; without
/// the classes the classic greys stay.
#[test]
fn a_dark_themes_colour_classes_replace_the_classic_greys() {
    let (bg, fg, secondary, light) = (
        Rgb(0x1e, 0x21, 0x30),
        Rgb(0xf0, 0xf2, 0xf7),
        Rgb(0xc3, 0xc8, 0xd6),
        Rgb(0x3a, 0x3f, 0x52),
    );
    let theme = json!({"classic": true, "foreground": "#F0F2F7", "background": "#1E2130",
                       "color_classes": {"foreground": "#F0F2F7", "foreground_neutral_secondary": "#C3C8D6",
                                         "background_light": "#3A3F52"}});
    let series = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Category", "role": "Series", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([
            ["North", "Bikes", 120.0],
            ["North", "Parts", 40.0],
            ["South", "Bikes", 80.0],
            ["South", "Parts", 30.0]
        ]),
    );
    let slicer_data = data(
        json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]),
        json!([["North"], ["South"]]),
    );
    let mut slicer = vis("s", "slicer", 10.0, 140.0, slicer_data);
    slicer["slicer"] = json!({"mode": "list"});
    slicer["format"] = json!({"slicer_header": {"show": true}});
    let mut chart = vis("c", "clusteredColumnChart", 160.0, 300.0, series);
    chart["auto_title"] = json!("Total by Region and Category");
    let card = json!({"name": "k", "type": "multiRowCard", "x": 10, "y": 220, "width": 300, "height": 130,
        "data": data(json!([{"name": "Region", "role": "Values", "kind": "column"}, {"name": "Total", "role": "Values", "kind": "measure"}]),
                     json!([["North", 160.0], ["South", 110.0]]))});
    let text_slicer = json!({"name": "x", "type": "textSlicer", "x": 320, "y": 220, "width": 300, "height": 60,
        "fields": [{"role": "Field", "kind": "column", "table": "Sales", "name": "Region"}],
        "data": data(json!([{"name": "Region", "role": "Field", "kind": "column", "data_type": "string"}]), json!([["North"]]))});
    let page = json!([
        slicer,
        chart,
        vis("t", "tableEx", 470.0, 160.0, cat_val()),
        card,
        text_slicer
    ]);
    let mut s = snap(page);
    s["report"]["theme"] = theme;
    let ratio = |a: Rgb, b: Rgb| {
        let (x, y) = (a.lum(), b.lum());
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    };
    let runs = texts(&s);
    for want in ["Total by Region and Category", "North", "Bikes", "Region"] {
        assert!(runs.iter().any(|r| r.text == want), "{want} drawn");
    }
    let low: Vec<String> = runs
        .iter()
        .filter(|r| !r.text.trim().is_empty() && ratio(r.color, bg) < 4.5)
        .map(|r| format!("{} {:?}", r.text, r.color))
        .collect();
    assert!(low.is_empty(), "under 4.5:1 on the theme's background: {low:?}");
    // the classes themselves: the secondary class for axis labels, the light one for gridlines
    let fonts = FontBook::bundled_only();
    let ctx = data::Ctx::new(&s, &fonts, None);
    assert_eq!((ctx.muted, ctx.grid), (secondary, light));
    assert!(runs.iter().any(|r| r.color == fg) && runs.iter().any(|r| r.color == secondary));
    // without the classes, the classic greys come back
    s["report"]["theme"] = json!({"classic": true, "foreground": "#F0F2F7", "background": "#1E2130"});
    assert!(
        texts(&s).iter().any(|r| ratio(r.color, bg) < 4.5),
        "the classic look keeps its own greys"
    );
    // Fluent 2: a table's action buttons take the theme's background (Learn: button fill), so
    // their labels in the foreground read on a dark theme
    let mut s = snap(json!([vis("t", "tableEx", 10.0, 400.0, cat_val())]));
    s["report"]["theme"] = json!({"fluent2": true, "foreground": "#F0F2F7", "background": "#1E2130"});
    let o = RenderOptions {
        text_dump: true,
        ..opts()
    };
    let img = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let filter = img.texts.iter().find(|r| r.text.starts_with("Filter")).unwrap();
    // the colour most pixels of the label's box have: the button's fill
    let mut n: HashMap<(u8, u8, u8), usize> = HashMap::new();
    for y in filter.y as u32..(filter.y + filter.h) as u32 {
        for x in filter.x as u32..(filter.x + filter.w) as u32 {
            if let Some(p) = pm.pixel(x, y) {
                *n.entry((p.red(), p.green(), p.blue())).or_default() += 1;
            }
        }
    }
    let (under, _) = n.into_iter().max_by_key(|(_, k)| *k).unwrap();
    let under = Rgb(under.0, under.1, under.2);
    assert!(
        ratio(filter.color, under) >= 4.5,
        "{:?} on {under:?}",
        filter.color
    );
}

/// Power BI Desktop 2.160.1233.0 (Fluent 2 base theme, 2026-12-14, docs/dev/render.md, "Titles, subtitles and
/// dividers"): a chart
/// with an automatic title and a subtitle shown without text puts the values in the title and
/// "by Region" in the subtitle; a subtitle with its own text keeps the whole automatic title.
#[test]
fn an_empty_subtitle_takes_the_by_part_of_the_automatic_title() {
    let chart = |sub: Value| {
        json!({"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 280,
               "auto_title": "Total by Region", "data": cat_val(),
               "format": {"title": {"show": true}, "subtitle": sub}})
    };
    let runs = |v: Value| -> Vec<String> { texts(&snap(json!([v]))).into_iter().map(|r| r.text).collect() };
    let split = runs(chart(json!({"show": true})));
    assert!(split.contains(&"Total".to_string()), "{split:?}");
    assert!(split.contains(&"by Region".to_string()), "{split:?}");
    assert!(!split.contains(&"Total by Region".to_string()), "{split:?}");
    let own = runs(chart(json!({"show": true, "text": "Mine"})));
    assert!(own.contains(&"Total by Region".to_string()), "{own:?}");
    assert!(own.contains(&"Mine".to_string()), "{own:?}");
}

/// A subtitle belongs to its title: a sparkline whose title is off draws no subtitle even when the
/// theme shows subtitles (the Fluent 2 base theme does), and keeps its height for the line (the
/// SaaS metrics template's KPI cards lost their trend lines to "MRR by Month…").
#[test]
fn a_hidden_title_hides_the_subtitle() {
    let spark = |sub: bool| {
        let v = json!({"name": "s", "type": "lineChart", "x": 0, "y": 0, "width": 92, "height": 40,
                       "auto_title": "Total by Region", "data": cat_val(),
                       "format": {"title": {"show": false}, "subtitle": {"show": sub}}});
        snap(json!([v]))
    };
    let runs: Vec<String> = texts(&spark(true)).into_iter().map(|r| r.text).collect();
    assert!(runs.iter().all(|t| !t.starts_with("Total")), "{runs:?}");
    assert!(render(&spark(true)).png == render(&spark(false)).png);
}

/// Power BI Desktop 2.161.732.0 draws neither the subtitle nor the divider of a visual whose
/// title is off, on a line chart, a card and a sparkline-sized chart, with a subtitle text or an
/// automatic one (tests/desktop/fluent2_parts.json, `title_off`).
#[test]
fn a_hidden_title_hides_the_subtitle_and_divider_as_desktop_does() {
    let rec: Value = serde_json::from_str(include_str!("../tests/desktop/fluent2_parts.json")).unwrap();
    let off = &rec["title_off"];
    assert_eq!(off["subtitle_drawn"], false);
    assert_eq!(off["divider_drawn"], false);
    for case in off["cases"].as_array().unwrap() {
        let visual = |on: bool| {
            let v = json!({"name": "s", "type": case["type"], "x": 0, "y": 0,
                "width": case["width"], "height": case["height"],
                "auto_title": "Total by Region", "data": cat_val(),
                "format": {"title": {"show": false},
                           "subtitle": {"show": on, "text": case["subtitle"]},
                           "divider": {"show": on, "color": "#616161", "width": 1}}});
            snap(json!([v]))
        };
        let runs: Vec<String> = texts(&visual(true)).into_iter().map(|r| r.text).collect();
        let sub = case["subtitle"].as_str().unwrap();
        assert!(
            runs.iter()
                .all(|t| !t.starts_with("Total by") && (sub.is_empty() || t != sub)),
            "{case}: {runs:?}"
        );
        assert!(
            render(&visual(true)).png == render(&visual(false)).png,
            "{case}: a divider or subtitle drawn"
        );
    }
}

fn snap_with(visuals: Value) -> Value {
    snap(visuals)
}

/// Pie / donut label styles and positions, gauge bounds (literal and field-bound), new-card
/// layouts (rows table, orientation, accent bar), multi-row overflow and KPI without a trend
/// axis: each draws (or, for the KPI, leaves the body empty) and never panics.
#[test]
fn parts_and_cards_formatting() {
    let pie_fields = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                            {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    let mut vis = Vec::new();
    for (k, style) in [
        "Category",
        "Data",
        "Percent of total",
        "Both",
        "Category, percent of total",
        "Data value, percent of total",
        "Category, data value, percent of total",
        "bogus",
    ]
    .iter()
    .enumerate()
    {
        for (j, pos) in ["outside", "inside"].iter().enumerate() {
            vis.push(
                json!({"name": format!("p{k}{j}"), "type": if j == 0 { "pieChart" } else { "donutChart" },
                "x": 0, "y": 0, "width": 200, "height": 160, "fields": pie_fields, "data": cat_val(),
                "format": {"labels": {"label_style": style, "position": pos, "percent_precision": 99},
                           "pie": {"inner_radius": 250, "start_angle": -1e300}}}),
            );
        }
    }
    let gauge_cols = json!([{"name": "Total", "role": "Y", "kind": "measure"}, {"name": "Max", "role": "MaxValue", "kind": "measure"}]);
    for g in [
        json!({"min": 0, "max": 1000, "target": 750}),
        json!({"max": {"field": "[Max]", "column": 1}, "target": -5}),
        json!({"max": {"field": "x", "column": 1e9}, "callout": {"display_units": 1e6, "precision": 3, "font_size": 1e9}}),
        json!({"min": 5, "max": 5, "target_label": {"show": false}}),
    ] {
        vis.push(
            json!({"name": "g", "type": "gauge", "x": 0, "y": 0, "width": 300, "height": 90,
            "data": data(gauge_cols.clone(), json!([[420.0, 900.0]])), "format": {"gauge": g}}),
        );
    }
    let card_cols = json!([{"name": "Region", "role": "Rows", "kind": "column"}, {"name": "Total", "role": "Data", "kind": "measure"},
                           {"name": "Units", "role": "Data", "kind": "measure"}]);
    for card in [
        json!({}),
        json!({"layout": {"orientation": 2, "columns": 0}, "accent_bar": {"show": true, "width": 1e6, "position": "top"}}),
        json!({"label": {"position": "belowvalue", "alignment": "center", "font_size": -3}, "value": {"show": false}}),
    ] {
        vis.push(json!({"name": "c", "type": "cardVisual", "x": 0, "y": 0, "width": 300, "height": 200,
            "data": data(card_cols.clone(), json!([["North", 1.0, 2.0], ["South", null, 3.0], ["East", 1e15, -1.0], ["West", 0.0, 0.0]])),
            "format": {"card": card}}));
        vis.push(json!({"name": "c1", "type": "cardVisual", "x": 0, "y": 0, "width": 30, "height": 300,
            "data": data(json!([{"name": "Total", "role": "Data", "kind": "measure"}, {"name": "Units", "role": "Data", "kind": "measure"}]),
                         json!([[1.0, 2.0]])), "format": {"card": card}}));
    }
    vis.push(
        json!({"name": "m", "type": "multiRowCard", "x": 0, "y": 0, "width": 300, "height": 100,
        "data": data(card_cols.clone(), json!([["a", 1, 2], ["b", 3, 4], ["c", 5, 6], ["d", 7, 8]]))}),
    );
    for v in vis {
        let img = render(&snap(json!([v.clone()])));
        assert_eq!(img.visuals.len(), 1, "{v}");
        assert!(ink(&img) > 0.0005, "{v}: nothing drawn");
    }
    // Desktop draws a KPI without a trend axis as an empty box: here it says that it lacks a field
    let kpi = json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 300, "height": 200,
        "data": data(json!([{"name": "Total", "role": "Indicator", "kind": "measure"}]), json!([[5.0]]))}]);
    let said: Vec<String> = texts(&snap(kpi)).into_iter().map(|t| t.text).collect();
    assert_eq!(said, ["Add fields to show data in this visual"]);
}

fn texts(s: &Value) -> Vec<canvas::TextRun> {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        text_dump: true,
        ..opts()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o)
        .unwrap()
        .texts
}

/// The value axis of a narrow combo chart has the room of the ticks it ends with (G1220): those of the first plot
/// tried, higher, may be shorter, and the last ones then lost their first letters.
#[test]
fn a_combo_chart_gives_its_value_axis_the_room_of_its_last_ticks() {
    let months: &[&str] = &["January", "February", "March", "April", "May", "June"];
    let regions: &[&str] = &["North West", "South", "East Anglia", "Wales"];
    for (names, widths) in [(months, 361..386), (regions, 333..358)] {
        for wide in widths.step_by(4) {
            for h in (200..232).step_by(5) {
                let share = |i: usize| 0.4 + 0.6 * i as f64 / names.len() as f64;
                let rows: Vec<Value> = (names.iter().enumerate())
                    .map(|(i, m)| json!([m, 2.2e6 * share(i), 0.0994 + 0.00013 * i as f64]))
                    .collect();
                let v = json!([{"name": "c", "type": "lineClusteredColumnComboChart", "x": 0, "y": 0, "width": wide, "height": h, "title": "",
                    "data": data(json!([{"name": "Month", "role": "Category", "kind": "column"},
                        {"name": "Revenue", "role": "Y", "kind": "measure"},
                        {"name": "Margin", "role": "Y2", "kind": "measure"}]), json!(rows))}]);
                for t in texts(&snap(v)) {
                    let (left, right) = (t.x, t.x + t.w);
                    assert!(
                        left > -0.5 && right < wide as f32 + 0.5,
                        "{wide} x {h}: {} from {left} to {right}",
                        t.text
                    );
                }
            }
        }
    }
}

/// Power BI Desktop 2.159.1231.0 (2026-11-23) shows its default title ("Total and Target by K")
/// over the BIcraft Spec visual, as over a built-in chart, and draws the spec below it.
#[test]
fn the_spec_visual_has_the_default_title_above_its_drawing() {
    let spec_visual = |title: Value| {
        let mut v = json!({"name": "s", "type": "bicraftSpecVisual7F3A9C2E5B1D4E6F8A0C2B4D",
            "x": 0, "y": 0, "width": 400, "height": 260, "auto_title": "Total by Region",
            "spec": {"version": 1, "marks": [{"type": "bar", "y": "value", "name": "Total"}]},
            "fields": [{"role": "category", "kind": "column", "name": "Region"},
                       {"role": "values", "kind": "measure", "name": "Total"}],
            "data": data(json!([{"name": "Region", "role": "category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "values", "kind": "measure"}]),
                         json!([["North", 120.0], ["South", 80.0]]))});
        if !title.is_null() {
            v["format"] = json!({"title": title});
        }
        snap(json!([v]))
    };
    let runs = texts(&spec_visual(Value::Null));
    let title = runs
        .iter()
        .find(|t| t.text == "Total by Region")
        .expect("the default title is drawn");
    // the drawing (its legend and ticks) lies below the title
    let below = runs
        .iter()
        .filter(|t| t.text != title.text)
        .map(|t| t.y)
        .fold(f32::MAX, f32::min);
    assert!(
        below >= title.y + title.h - 0.5,
        "{below} vs {}",
        title.y + title.h
    );
    // the title switched off: no title
    let off = texts(&spec_visual(json!({"show": false})));
    assert!(off.iter().all(|t| t.text != "Total by Region"));
}

/// Power BI Desktop 2.159.1231.0 (2026-11-24) draws its default title over every BIcraft visual,
/// the first pack's histogram, bullet, box plot and dumbbell included ("People by Score"), and
/// the visual below it.
#[test]
fn bicraft_chart_visuals_have_the_default_title_above_their_drawing() {
    let v = json!({"name": "h", "type": "bicraftHistogram4C8E1A7D3F9B2E6A0D5C",
        "x": 0, "y": 0, "width": 300, "height": 225, "auto_title": "People by Score",
        "bicraft_visual": {"kind": "histogram", "options": {}},
        "fields": [{"role": "values", "kind": "column", "name": "Score"},
                   {"role": "frequency", "kind": "measure", "name": "People"}],
        "data": data(json!([{"name": "Score", "role": "values", "kind": "column", "data_type": "int64"},
                            {"name": "People", "role": "frequency", "kind": "measure"}]),
                     json!([[40.0, 1.0], [55.0, 2.0], [90.0, 1.0]]))});
    let runs = texts(&snap(json!([v.clone()])));
    let title = runs
        .iter()
        .find(|t| t.text == "People by Score")
        .expect("the default title is drawn");
    let top = |runs: &[canvas::TextRun]| {
        runs.iter()
            .filter(|t| t.text != "People by Score")
            .map(|t| t.y)
            .fold(f32::MAX, f32::min)
    };
    let below = top(&runs);
    assert!(
        below >= title.y + title.h - 0.5,
        "{below} vs {}",
        title.y + title.h
    );
    // Desktop's frame sits 21 px down under the title, 5 px down without it: the drawing moves
    // 16 px, not the 20 px of the 8 px gap under other visuals' titles
    let mut off = v;
    off["format"] = json!({"title": {"show": false}});
    let untitled = top(&texts(&snap(json!([off]))));
    assert!((below - untitled - 16.0).abs() < 0.6, "{below} - {untitled}");
}

#[test]
fn auto_data_labels_from_a_thousand_are_in_thousands() {
    // Power BI Desktop 2.160.1151.0 labelled bars of 7 286 down to 490 (auto display units)
    // `7,3K` … `0,5K`, and bars of at most 217 with plain numbers
    let bars = |vals: &[f64]| {
        let rows: Vec<Value> = vals
            .iter()
            .enumerate()
            .map(|(i, x)| json!([format!("c{i}"), x]))
            .collect();
        let v = json!([{"name": "b", "type": "clusteredBarChart", "x": 0, "y": 0, "width": 600, "height": 320,
            "data": data(json!([{"name": "Site", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Use", "role": "Y", "kind": "measure"}]), Value::Array(rows)),
            "format": {"labels": {"show": true}, "x_axis": {"show": false}}}]);
        texts(&snap(v)).into_iter().map(|r| r.text).collect::<Vec<_>>()
    };
    let t = bars(&[7286.0, 2656.0, 648.0, 490.0]);
    for want in ["7.3K", "2.7K", "0.6K", "0.5K"] {
        assert!(t.iter().any(|x| x == want), "{want} in {t:?}");
    }
    assert!(!t.iter().any(|x| x == "7,286"), "{t:?}");
    let t = bars(&[217.0, 185.0, 40.0]);
    assert!(
        t.iter().any(|x| x == "217") && !t.iter().any(|x| x.ends_with('K')),
        "{t:?}"
    );
}

#[test]
fn outside_labels_of_thin_bars_are_drawn() {
    // eight bars in a short chart are thinner than a label: Desktop still labels them, in the
    // gap to the next bar
    let cats = ["a", "b", "c", "d", "e", "f", "g", "h"];
    let rows: Vec<Value> = cats
        .iter()
        .enumerate()
        .map(|(i, c)| json!([c, 1000 + 100 * i]))
        .collect();
    // (auto labels from 1 000 on are in thousands, the ticks plain numbers)
    let odd = ["1.0K", "1.1K", "1.2K", "1.3K", "1.4K", "1.5K", "1.6K", "1.7K"];
    for h in (120..=320).step_by(20) {
        let v = json!([{"name": "b", "type": "clusteredBarChart", "x": 0, "y": 0, "width": 600, "height": h,
            "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Y", "kind": "measure"}]), Value::Array(rows.clone())),
            "format": {"labels": {"show": true, "font_size": 10.5}, "x_axis": {"inner_padding": 50}}}]);
        let t = texts(&snap(v));
        // every category shown (the others are behind the scroll bar) has its label
        let shown: Vec<&str> = t
            .iter()
            .map(|r| r.text.as_str())
            .filter(|x| cats.contains(x))
            .collect();
        let labels = t.iter().filter(|r| odd.contains(&r.text.as_str())).count();
        assert!(
            !shown.is_empty() && labels == shown.len(),
            "height {h}: {:?}",
            t.iter().map(|r| (&r.text, r.y)).collect::<Vec<_>>()
        );
    }
}

#[test]
fn inside_labels_need_a_bar_twelve_pixels_thick() {
    // Power BI Desktop 2.160.1151.0 (2026-12-04, two series of four clustered bars, inside-end
    // labels from 6 to 12 pt) left out the inside labels of bars 9 to 12 px thick and drew those
    // of bars 12.7 px thick or more, whatever the label's size
    let rows = json!([["a", 630, 221], ["b", 694, 8], ["c", 668, 67], ["d", 646, 420]]);
    let mut seen = (false, false);
    for h in (110..=200).step_by(6) {
        for pt in [6.0, 8.0, 9.0] {
            let v = json!([{"name": "b", "type": "clusteredBarChart", "x": 0, "y": 0, "width": 600, "height": h,
                "data": data(json!([{"name": "Stage", "role": "Category", "kind": "column", "data_type": "string"},
                                    {"name": "Amount", "role": "Y", "kind": "measure"},
                                    {"name": "Weighted", "role": "Y", "kind": "measure"}]), rows.clone()),
                "format": {"labels": {"show": true, "font_size": pt, "position": "InsideEnd"},
                           "x_axis": {"show": false}, "legend": {"show": false}}}]);
            let s = snap(v);
            // the thickness of the bars, from the hit map
            let thick = render_hits(&s)
                .hits
                .iter()
                .filter_map(|x| match x.shape {
                    hits::HitShape::Rect { w, h, .. } if w > 20.0 && h < 60.0 => Some(h),
                    _ => None,
                })
                .fold(f32::MAX, f32::min);
            let t = texts(&s);
            let shown = t.iter().any(|r| r.text == "221");
            if thick < 11.9 {
                assert!(
                    !shown,
                    "{thick} px bars at {pt} pt: {:?}",
                    t.iter().map(|r| &r.text).collect::<Vec<_>>()
                );
                seen.0 = true;
            } else if thick > 12.6 {
                assert!(
                    shown,
                    "{thick} px bars at {pt} pt: {:?}",
                    t.iter().map(|r| (&r.text, r.x, r.y)).collect::<Vec<_>>()
                );
                seen.1 = true;
            }
        }
    }
    assert!(seen.0 && seen.1, "{seen:?}");
}

#[test]
fn a_positive_line_axis_is_not_widened_to_zero() {
    // Power BI Desktop 2.160.1151.0 (2026-12-04) drew lines of six months from 30 to 100, 60 to
    // 168 and 125 to 285 on axes starting above zero (ticks 50 and 100, 100 and 200, 100 to 300)
    for (lo, hi) in [(30.0, 100.0), (60.0, 168.0), (125.0, 285.0)] {
        let rows: Vec<Value> = [lo, 0.7 * hi, hi, 0.5 * (lo + hi), 0.85 * hi, 0.75 * hi]
            .iter()
            .enumerate()
            .map(|(i, y)| json!([format!("m{i}"), y]))
            .collect();
        let v = json!([{"name": "l", "type": "lineChart", "x": 0, "y": 0, "width": 300, "height": 170,
            "data": data(json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Use", "role": "Y", "kind": "measure"}]), Value::Array(rows))}]);
        let t: Vec<String> = texts(&snap(v)).into_iter().map(|r| r.text).collect();
        assert!(!t.iter().any(|x| x == "0"), "{lo} to {hi}: {t:?}");
    }
}

#[test]
fn line_axis_ticks_are_as_sparse_as_desktop() {
    // Power BI Desktop 2.160.1151.0 (2026-12-04), line charts 300 x 170 px of six months: lines
    // from 30, 40, 45, 50 and 55 to 100 had ticks 50 and 100 (BIcraft wrote 40 to 100 by 20 for
    // spans of 45 to 60), 60 to 168 had 100 and 200, 125 to 285 had 100 to 300
    let cases: [(f64, f64, &[&str]); 7] = [
        (30.0, 100.0, &["50", "100"]),
        (40.0, 100.0, &["50", "100"]),
        (45.0, 100.0, &["50", "100"]),
        (50.0, 100.0, &["50", "100"]),
        (55.0, 100.0, &["50", "100"]),
        (60.0, 168.0, &["100", "200"]),
        (125.0, 285.0, &["100", "200", "300"]),
    ];
    for (lo, hi, want) in cases {
        let rows: Vec<Value> = [lo, 0.7 * hi, hi, 0.5 * (lo + hi), 0.85 * hi, 0.75 * hi]
            .iter()
            .enumerate()
            .map(|(i, y)| json!([format!("m{i}"), y]))
            .collect();
        let v = json!([{"name": "l", "type": "lineChart", "x": 0, "y": 0, "width": 300, "height": 170,
            "data": data(json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Use", "role": "Y", "kind": "measure"}]), Value::Array(rows))}]);
        let ticks: Vec<String> = texts(&snap(v))
            .into_iter()
            .map(|r| r.text)
            .filter(|t| t.parse::<f64>().is_ok())
            .collect();
        assert_eq!(ticks, want, "{lo} to {hi}");
    }
}

fn combo(line: &[f64]) -> Value {
    let rows: Vec<Value> = ["a", "b", "c", "d"]
        .iter()
        .zip([100.0, 50.0, 80.0, 60.0])
        .zip(line)
        .map(|((c, y), l)| json!([c, y, l]))
        .collect();
    json!({
        "version": 1,
        "model": {"culture": "en-US", "tables": [{"name": "Sales", "columns": [{"name": "Region", "data_type": "string"}],
                  "measures": [{"name": "Total", "format_string": "#,0"},
                               {"name": "Balance", "format_string": "+#,0;-#,0;0"}]}]},
        "report": {"theme": null, "pages": [{"name": "p1", "display_name": "Page 1", "width": 640, "height": 360, "visuals": [
            {"name": "c", "type": "lineClusteredColumnComboChart", "x": 0, "y": 0, "width": 600, "height": 300,
             "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                        {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"},
                        {"role": "Y2", "kind": "measure", "table": "Sales", "name": "Balance"}],
             "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                 {"name": "Total", "role": "Y", "kind": "measure"},
                                 {"name": "Balance", "role": "Y2", "kind": "measure"}]), Value::Array(rows))}]}]}
    })
}

#[test]
fn combo_line_of_the_same_magnitude_shares_the_value_axis() {
    // a signed balance next to amounts: one axis, extended below zero for the line
    let t = texts(&combo(&[40.0, -30.0, 20.0, 10.0]));
    let right: Vec<&str> = t
        .iter()
        .filter(|r| r.x > 560.0)
        .map(|r| r.text.as_str())
        .collect();
    assert!(right.is_empty(), "no secondary axis expected: {right:?}");
    // the axis reaches below zero for the line (Desktop labels no tick there): the zero tick is
    // well above the category labels
    let y = |s: &str| t.iter().find(|r| r.text == s).map(|r| r.y).unwrap();
    let (y0, y50, cat) = (y("0"), y("50"), y("a"));
    assert!(
        cat - y0 > 0.5 * (y0 - y50),
        "0 at {y0}, 50 at {y50}, categories at {cat}"
    );
}

#[test]
fn an_axis_under_a_signed_format_writes_the_plus_sign() {
    // Power BI Desktop 2.160.1151.0 wrote "+100" and "0" on the value axis of a column and of a
    // line chart whose measure is formatted "+0;-0;0"
    for ty in ["clusteredColumnChart", "lineChart"] {
        let v = json!([{"name": "c", "type": ty, "x": 0, "y": 0, "width": 400, "height": 170,
            "data": data(json!([{"name": "M", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Signed", "role": "Y", "kind": "measure", "format_string": "+0;-0;0"}]),
                         json!([["a", -40], ["b", -10], ["c", 20], ["d", 50], ["e", 35], ["f", 5]]))}]);
        let t: Vec<String> = texts(&snap(v)).into_iter().map(|r| r.text).collect();
        assert!(t.iter().any(|x| x.starts_with('+')), "{ty}: {t:?}");
        assert!(t.iter().any(|x| x == "0"), "{ty}: {t:?}");
    }
}

#[test]
fn a_hidden_secondary_axis_with_a_range_keeps_the_lines_scale() {
    // Power BI Desktop 2.160.1151.0 (2026-12-04): a Pareto combo (hours 5 to 40 in columns, a
    // cumulative share 0.4 to 1 as the line) with `secShow` false and `secStart` -1, `secEnd` 1.12
    // drew the line on its own scale, high in the plot, with no secondary labels or ticks;
    // `secShow` false alone put the line on the columns' axis, along zero
    let rows = json!([
        ["k1", 40, 0.4],
        ["k2", 25, 0.65],
        ["k3", 15, 0.8],
        ["k4", 9, 0.89],
        ["k5", 6, 0.95],
        ["k6", 5, 1.0]
    ]);
    let v = |y2: Value| {
        json!([{"name": "c", "type": "lineClusteredColumnComboChart", "x": 0, "y": 0, "width": 400, "height": 230,
            "data": data(json!([{"name": "Cause", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Hours", "role": "Y", "kind": "measure"},
                                {"name": "Cum", "role": "Y2", "kind": "measure", "format_string": "0%"}]), rows.clone()),
            "format": {"y2_axis": y2, "legend": {"show": false}}}])
    };
    // the line's last point (k6, 100 %): its height in the plot from the hit map
    let top = |y2: Value| -> f32 {
        let img = render_hits(&snap(v(y2)));
        let t: Vec<String> = texts(&snap(v(json!({"show": false, "min": -1, "max": 1.12}))))
            .into_iter()
            .map(|r| r.text)
            .collect();
        assert!(!t.iter().any(|x| x.ends_with('%')), "{t:?}");
        img.hits
            .iter()
            .filter_map(|h| match h.shape {
                hits::HitShape::Circle { cy, .. } => Some(cy),
                _ => None,
            })
            .fold(f32::MAX, f32::min)
    };
    let own = top(json!({"show": false, "min": -1, "max": 1.12}));
    let merged = top(json!({"show": false}));
    assert!(
        own < 80.0 && merged > 150.0,
        "own scale at {own}, merged at {merged}"
    );
}

#[test]
fn a_top_right_or_top_centre_legend_is_aligned_so() {
    // Power BI Desktop 2.160.1151.0 (2026-12-04) drew a `TopRight` legend of two lines ending near
    // the visual's right edge and a `TopCenter` one centred, where `Top` starts at the left
    let x_of = |pos: &str| -> (f32, f32) {
        let v = json!([{"name": "l", "type": "lineChart", "x": 0, "y": 0, "width": 600, "height": 170,
            "data": data(json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Lm1", "role": "Y", "kind": "measure"},
                                {"name": "Lm7", "role": "Y", "kind": "measure"}]),
                         json!([["a", 40, 60], ["b", 70, 110], ["c", 100, 168]])),
            "format": {"legend": {"show": true, "position": pos}}}]);
        let t = texts(&snap(v));
        let first = t.iter().find(|r| r.text == "Lm1").map_or(-1.0, |r| r.x);
        let last = t.iter().find(|r| r.text == "Lm7").map_or(-1.0, |r| r.x + r.w);
        (first, last)
    };
    let (top, _) = x_of("Top");
    let (_, right_end) = x_of("TopRight");
    let (c0, c1) = x_of("TopCenter");
    assert!(top < 30.0, "{top}");
    assert!(right_end > 570.0 && right_end <= 600.0, "{right_end}");
    assert!(((c0 + c1) / 2.0 - 300.0).abs() < 25.0, "{c0} {c1}");
}

#[test]
fn combo_line_of_another_magnitude_keeps_its_own_axis() {
    let t = texts(&combo(&[0.4, -0.3, 0.2, 0.1]));
    let right: Vec<&str> = t
        .iter()
        .filter(|r| r.x > 540.0)
        .map(|r| r.text.as_str())
        .collect();
    assert!(right.len() >= 3, "{right:?}");
    assert!(right.iter().any(|x| x.starts_with('-')), "{right:?}");
}

/// Desktop 2.160.1151.0 draws a combo's secondary axis when only the primary value axis is hidden
/// (`valueAxis.show` false, `secShow` unset): the secondary axis has its own toggle.
#[test]
fn combo_secondary_axis_stays_when_the_primary_is_hidden() {
    let right = |f: Value| -> Vec<String> {
        let mut doc = combo(&[0.4, -0.3, 0.2, 0.1]);
        doc["report"]["pages"][0]["visuals"][0]["format"] = f;
        texts(&doc)
            .into_iter()
            .filter(|r| r.x > 540.0)
            .map(|r| r.text)
            .collect()
    };
    assert!(right(json!({"y_axis": {"show": false}})).len() >= 3);
    assert!(right(json!({"y_axis": {"show": false}, "y2_axis": {"show": false}})).is_empty());
}

fn months_page(culture: &str, visuals: Value) -> Value {
    json!({
        "version": 1,
        "model": {"culture": culture, "tables": [{"name": "Cal", "columns": [{"name": "YM", "data_type": "string"}],
                  "measures": [{"name": "Spend", "format_string": "#,0"}, {"name": "Prior", "format_string": "#,0"},
                               {"name": "Rate", "format_string": "0.0"}]}]},
        "report": {"theme": {"data_colors": ["#118DFF", "#12239E"], "font_size": 10.5},
                   "pages": [{"name": "p1", "display_name": "Page 1", "width": 1920, "height": 1080, "visuals": visuals}]}
    })
}

fn months_chart(t: &str, y: f64, w: f64) -> Value {
    let rows: Vec<Value> = (0..21)
        .map(|i| {
            json!([
                format!("{}-{:02}", 2025 + i / 12, i % 12 + 1),
                1000 + 137 * i,
                900 + (i * 53) % 400
            ])
        })
        .collect();
    let second = if t == "lineChart" { "Y" } else { "Y2" };
    json!({"name": format!("{t}{y}"), "type": t, "x": 48, "y": y, "width": w, "height": 280,
        "data": data(json!([{"name": "YM", "role": "Category", "kind": "column", "data_type": "string"},
                            {"name": "Spend", "role": "Y", "kind": "measure"},
                            {"name": "Prior", "role": second, "kind": "measure"}]), Value::Array(rows))})
}

#[test]
fn numbers_follow_the_model_culture() {
    // pea (a): no formatting culture given → the model's (fr-FR) separators, not en-US
    let card = json!([{"name": "c", "type": "card", "x": 0, "y": 0, "width": 300, "height": 150,
        "data": data(json!([{"name": "Rate", "role": "Values", "kind": "measure"}]), json!([[12.5]]))}]);
    let fr = texts(&months_page("fr-FR", card.clone()));
    assert!(
        fr.iter().any(|r| r.text == "12,5"),
        "{:?}",
        fr.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    // an explicit formatting culture wins over the model's
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        text_dump: true,
        culture: Some("en-US".into()),
        ..opts()
    };
    let en = render_page(
        &months_page("fr-FR", card),
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &fonts,
        &o,
    )
    .unwrap()
    .texts;
    assert!(
        en.iter().any(|r| r.text == "12.5"),
        "{:?}",
        en.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
}

#[test]
fn month_labels_are_whole_at_desktops_chart_size() {
    // pea (i, h): a theme whose label class is 10.5 pt still gets 9 pt (12 px) chart text, as in
    // Desktop 2.158; 21 "yyyy-mm" labels are turned whole under a wide line chart and flat,
    // without touching, under a combo chart
    let t = texts(&months_page(
        "en-US",
        json!([
            months_chart("lineChart", 20.0, 1054.0),
            months_chart("lineClusteredColumnComboChart", 400.0, 1208.0),
            months_chart("lineChart", 760.0, 592.0)
        ]),
    ));
    let labels = |lo: f32, hi: f32| -> Vec<&canvas::TextRun> {
        t.iter()
            .filter(|r| r.y >= lo && r.y < hi && (r.text.starts_with("2025") || r.text.starts_with("2026")))
            .collect()
    };
    let line = labels(0.0, 380.0);
    assert_eq!(
        line.len(),
        21,
        "{:?}",
        line.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    assert!(
        line.iter()
            .all(|r| r.text.len() == 7 && (r.size - 12.0).abs() < 0.01 && r.rotate != 0.0),
        "{:?}",
        line.iter()
            .map(|r| (&r.text, r.size, r.rotate))
            .collect::<Vec<_>>()
    );
    let combo = labels(380.0, 740.0);
    assert_eq!(
        combo.len(),
        21,
        "{:?}",
        combo.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    assert!(combo.iter().all(|r| r.text.len() == 7 && r.rotate == 0.0));
    for w in combo.windows(2) {
        assert!(
            w[0].x + w[0].w < w[1].x,
            "labels touch: {} {} / {}",
            w[0].text,
            w[0].x + w[0].w,
            w[1].x
        );
    }
    // about 24 px per category: still 35°, whole (Desktop 2.158)
    let narrow = labels(740.0, 1080.0);
    assert_eq!(narrow.len(), 21);
    assert!(
        narrow
            .iter()
            .all(|r| r.text.len() == 7 && (r.rotate + 35.0).abs() < 0.01),
        "{:?}",
        narrow.iter().map(|r| (&r.text, r.rotate)).collect::<Vec<_>>()
    );
}

/// A part of a page is, pixel for pixel, what the page drawn whole has there: its colour, a visual cut on every
/// side, letters; one that is no part of it gives the page whole.
#[test]
fn a_part_of_a_page_is_the_page_there() {
    let v = json!([{"name": "c", "type": "columnChart", "x": 100, "y": 60, "width": 500, "height": 300,
                    "title": "Sales by region", "data": cat_val()},
                   {"name": "far", "type": "card", "x": 610, "y": 300, "width": 30, "height": 50, "data": cat_val()}]);
    let mut page = snap(v);
    page["report"]["pages"][0]["background"] = json!("#DDEEFF");
    let fonts = FontBook::bundled_only();
    let drawn = |part: Option<[f32; 4]>| {
        let o = RenderOptions {
            scale: 2.0,
            raw: true,
            part,
            ..opts()
        };
        render_page(&page, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
    };
    let whole = drawn(None);
    let row = whole.width as usize * 4;
    for [x, y, w, h] in [
        [0.0, 0.0, 300.0, 200.0],
        [150.0, 40.0, 320.0, 180.0],
        [420.0, 200.0, 220.0, 160.0],
        // (the chart is more than four times as high as this one)
        [80.0, 150.0, 500.0, 40.0],
    ] {
        let part = drawn(Some([x, y, w, h]));
        assert_eq!((part.width, part.height), (2 * w as u32, 2 * h as u32));
        let mut apart = 0usize;
        for line in 0..part.height as usize {
            let from = (line + 2 * y as usize) * row + 2 * x as usize * 4;
            let n = part.width as usize * 4;
            let mine = &part.rgba[line * n..(line + 1) * n];
            let there = &whole.rgba[from..from + n];
            apart += mine
                .iter()
                .zip(there)
                .filter(|(a, b)| a.abs_diff(**b) > 2)
                .count();
        }
        assert_eq!(apart, 0, "{x} {y}");
    }
    for odd in [
        [f32::NAN, 0.0, 10.0, 10.0],
        [5000.0, 0.0, 10.0, 10.0],
        [0.0, 0.0, -3.0, 10.0],
    ] {
        assert_eq!(drawn(Some(odd)).rgba.len(), whole.rgba.len(), "{odd:?}");
    }
}

/// The month names of a phone's chart (`fewer_labels`) lie flat, one in two or three, whole and inside the
/// visual; without room for one in three they are turned as ever, and no other chart changes.
#[test]
fn a_phones_month_names_lie_flat_fewer_of_them() {
    let names = [
        "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.", "nov.", "déc.",
    ];
    let written = |ty: &str, w: f64, fewer: bool| -> Vec<canvas::TextRun> {
        let rows: Vec<Value> = names
            .iter()
            .enumerate()
            .map(|(i, m)| json!([m, 100 + 7 * i]))
            .collect();
        let chart = json!([{"name": "c", "type": ty, "x": 0, "y": 0, "width": w, "height": 240,
            "format": {"x_axis": {"font_size": 10, "category_width": 8, "fewer_labels": fewer},
                       "y_axis": {"show": false}},
            "data": data(json!([{"name": "Mois", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Spend", "role": "Y", "kind": "measure"}]), json!(rows))}]);
        texts(&months_page("fr-FR", chart))
            .into_iter()
            .filter(|r| names.contains(&r.text.as_str()))
            .collect()
    };
    for ty in ["lineChart", "columnChart", "areaChart"] {
        for (w, most) in [(300.0, 6), (200.0, 4)] {
            assert!(written(ty, w, false).iter().any(|r| r.rotate != 0.0), "{ty} {w}");
            let all = written(ty, w, true);
            assert!(
                (3..=most).contains(&all.len()) && all.iter().all(|r| r.rotate == 0.0),
                "{ty} {w}: {:?}",
                all.iter().map(|r| (&r.text, r.rotate)).collect::<Vec<_>>()
            );
            assert!(
                all.windows(2).all(|p| p[0].x + p[0].w < p[1].x),
                "{ty} {w}: they touch"
            );
            assert!(
                all.iter().all(|r| r.x >= 0.0 && f64::from(r.x + r.w) <= w),
                "{ty} {w}: cut"
            );
        }
        assert!(
            written(ty, 110.0, true).iter().any(|r| r.rotate != 0.0),
            "{ty}: no room"
        );
    }
}

/// The names turned under a phone's chart (`close_labels`) take the room they need: short ones give the
/// rest of the quarter kept for them back to the drawing, long ones are cut where they were.
#[test]
fn a_phones_turned_names_leave_the_rest_to_the_drawing() {
    let fonts = FontBook::bundled_only();
    let s = snap(json!([]));
    let ctx = data::Ctx::new(&s, &fonts, None);
    let of = |close: bool, name: &str, step: f32| {
        let format = json!({"format": {"x_axis": {"close_labels": close}}});
        let f = data::vis_format(&format, "col", &ctx);
        let cats: Vec<String> = (0..12).map(|i| format!("{name}{i}")).collect();
        axes::cat_labels(&ctx, &cats, (step, false), 12.0, 700.0, &f)
    };
    for step in [28.0, 16.0] {
        let (kept, close) = (of(false, "Lyon ", step), of(true, "Lyon ", step));
        assert!(matches!(close.mode, axes::CatMode::Turn(_)), "{step}");
        assert!(
            close.h < kept.h * 0.5 && close.h >= close.len * 0.57,
            "{step}: {} {}",
            close.h,
            kept.h
        );
        assert_eq!(close.len, kept.len);
        let long = "A name far longer than the room there is for any of them under a chart ";
        let (kept, close) = (of(false, long, step), of(true, long, step));
        assert!(
            (close.h - kept.h).abs() < 1.0 && close.len == kept.len,
            "{step}: {} {}",
            close.h,
            kept.h
        );
    }
}

/// The figure of a card, of a new card and of a text box is said as the page writes it.
#[test]
fn a_figure_is_said_as_it_is_drawn() {
    let measure = |x: f64| {
        data(
            json!([{"name": "Spend", "role": "Values", "kind": "measure"}]),
            json!([[x]]),
        )
    };
    for (ty, format) in [
        ("card", json!({})),
        ("card", json!({"labels": {"display_units": 1000, "precision": 1}})),
        ("cardVisual", json!({})),
        (
            "cardVisual",
            json!({"card": {"value": {"display_units": 1_000_000, "precision": 2}}}),
        ),
    ] {
        let v = json!({"name": "c", "type": ty, "x": 0, "y": 0, "width": 300, "height": 150,
                       "format": format, "data": measure(2_304_512.0)});
        let page = months_page("fr-FR", json!([v]));
        let said = words::figure(&page, &v, &FontBook::bundled_only(), None).unwrap();
        assert!(
            texts(&page).iter().any(|r| r.text == said),
            "{ty} {format}: {said}"
        );
    }
    // a KPI's last step, the first figure of a multi-row card and of our card, each as it is drawn
    let measures = json!([{"name": "Spend", "role": "Values", "kind": "measure"},
                          {"name": "Lines", "role": "Values", "kind": "measure"}]);
    let two = data(measures, json!([[2_304_512.0, 41]]));
    let mut own = two.clone();
    for c in own["columns"].as_array_mut().unwrap() {
        c["role"] = json!("values");
    }
    let trend = data(
        json!([{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
               {"name": "Spend", "role": "Indicator", "kind": "measure"}]),
        json!([["a", 512.0], ["b", 2_304_512.0]]),
    );
    for (ty, more, data) in [
        ("kpi", json!({}), trend.clone()),
        ("multiRowCard", json!({}), two),
        (
            "bicraftCard",
            json!({"chart_pack": {"kind": "card", "options": {}}}),
            own,
        ),
    ] {
        let mut v =
            json!({"name": "c", "type": ty, "x": 0, "y": 0, "width": 400, "height": 220, "data": data});
        v.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        let page = months_page("fr-FR", json!([v]));
        let said = words::figure(&page, &v, &FontBook::bundled_only(), None).unwrap();
        assert!(recompose::says_figure(&v), "{ty}");
        let drawn = texts(&page);
        assert!(
            said.starts_with('2') && drawn.iter().any(|r| r.text == said),
            "{ty}: {said} of {:?}",
            drawn.iter().map(|r| &r.text).collect::<Vec<_>>()
        );
    }
    // (a trend cut short has not its last step)
    let mut cut = json!({"name": "c", "type": "kpi", "data": trend});
    cut["data"]["total_rows"] = json!(5_000);
    let page = months_page("fr-FR", json!([cut]));
    assert_eq!(words::figure(&page, &cut, &FontBook::bundled_only(), None), None);
    let v = json!({"name": "t", "type": "textbox", "x": 0, "y": 0, "width": 300, "height": 150,
                   "text": {"paragraphs": [{"runs": [{"text": "x", "value": 0.4125, "format": "0.0%"}]}]}});
    let said = words::figure(
        &months_page("fr-FR", json!([v])),
        &v,
        &FontBook::bundled_only(),
        None,
    );
    assert!(said.is_some_and(|t| t.starts_with("41,") && t.ends_with('%')));
    // a visual that is not computed says no figure
    let v = json!({"name": "c", "type": "card", "data": null});
    assert_eq!(
        words::figure(
            &months_page("fr-FR", json!([v])),
            &v,
            &FontBook::bundled_only(),
            None
        ),
        None
    );
}

#[test]
fn date_axis_labels_thin_out_and_scrolled_labels_turn_upright() {
    // rtri: 12 months whose labels fit their month but not with Desktop's gap between labels:
    // a tick every other month, flat (Desktop 2.158: "janv. 2025", "mars 2025"…), not
    // word-wrapped
    let fonts = FontBook::bundled_only();
    let s = snap(json!([]));
    let ctx = data::Ctx::new(&s, &fonts, None);
    let f = data::vis_format(&json!({}), "col", &ctx);
    let px = 32.0 / 3.0;
    let cd = data::ChartData {
        raw: (1..=12).map(|m| json!(format!("2025-{m:02}-01"))).collect(),
        cat_date: true,
        ..Default::default()
    };
    let ta = crate::timeaxis::TimeAxis::of(&cd, &[], &f).unwrap();
    let widest = charts::tw(&ctx, "Sep 2025", px);
    // a month (28 days at least) just wider than a label
    let s_day = f64::from(widest + px * 0.2) / 28.0;
    let ticks = ta.ticks(&ctx, 2000.0, 0.0, s_day, px, &|w| w + px * 2.3);
    let texts: Vec<&str> = ticks.iter().map(|t| t.1.as_str()).take(3).collect();
    assert_eq!(texts, ["Jan 2025", "Mar 2025", "May 2025"]);
    // 28 products on 560 px scroll at 8 pt: the labels turn 90°, as on Desktop
    let names: Vec<String> = (0..28).map(|i| format!("Product number {i}")).collect();
    let b = axes::Bands::new(28, 560.0, axes::INNER_PAD, axes::MIN_CATEGORY);
    assert!(b.scrolls() && b.step > px * 1.9, "{b:?}");
    let shown = names.get(..b.n).unwrap_or_default();
    let cl = axes::cat_labels(&ctx, shown, (b.step, b.scrolls()), px, 300.0, &f);
    assert_eq!(cl.mode, axes::CatMode::Turn(90.0));
}

#[test]
fn pie_and_funnel_labels_are_12px_din_and_kpi_goal_keeps_the_culture_percent() {
    // rtri: Desktop 2.158 draws classic pie, donut and funnel labels at 12 px in
    // `wf_standard-font` (DIN); Segoe UI stands in at DIN's width
    let fields = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                        {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    let pos = json!([["North", 120.0], ["South", 80.0], ["East", 45.5], ["West", 10.0]]);
    let d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        pos,
    );
    let t = texts(&snap(json!([
        {"name": "p", "type": "pieChart", "x": 0, "y": 0, "width": 300, "height": 300, "fields": fields, "data": d},
        {"name": "f", "type": "funnel", "x": 320, "y": 0, "width": 300, "height": 300, "fields": fields, "data": d}
    ])));
    let labels: Vec<&canvas::TextRun> = t
        .iter()
        .filter(|r| ["North", "South", "East", "West", "100%"].contains(&r.text.as_str()))
        .collect();
    assert!(labels.iter().any(|r| r.x < 300.0) && labels.iter().any(|r| r.text == "100%"));
    assert!(
        labels
            .iter()
            .all(|r| r.size == 12.0 && r.family.starts_with("DIN")),
        "{:?}",
        labels
            .iter()
            .map(|r| (&r.text, r.size, &r.family))
            .collect::<Vec<_>>()
    );
    let fonts = FontBook::bundled_only();
    let seg = fonts.measure(&fonts::Font::new("Segoe UI", 12.0), "100%");
    let din = fonts.measure(&fonts::Font::new("DIN, Segoe UI", 12.0), "100%");
    assert!((din / seg - 0.92).abs() < 0.001, "{din} / {seg}");
    // the KPI goal's distance: "-33,33 %" with a French model (a value's "0.0%" format string
    // stays "38,0%")
    let kpi = json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 400, "height": 300,
        "data": data(json!([{"name": "YM", "role": "TrendLine", "kind": "column", "data_type": "string"},
                            {"name": "Spend", "role": "Indicator", "kind": "measure"},
                            {"name": "Prior", "role": "Goal", "kind": "measure"}]),
                     json!([["2025-01", 50.0, 60.0], ["2025-02", 40.0, 60.0]]))}]);
    let t = texts(&months_page("fr-FR", kpi));
    assert!(
        t.iter().any(|r| r.text.ends_with("(-33,33\u{a0}%)")),
        "{:?}",
        t.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
}

#[test]
fn scatter_axes_take_their_font_sizes() {
    // x_axis / y_axis font sizes apply to the scatter's tick labels, as on bar and line charts
    let rows = json!([["a", 10, 100], ["b", 20, 300], ["c", 35, 250]]);
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Units", "role": "X", "kind": "measure"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let v = json!([{"name": "s", "type": "scatterChart", "x": 0, "y": 0, "width": 600, "height": 330,
        "data": data(cols, rows),
        "format": {"x_axis": {"font_size": 14}, "y_axis": {"font_size": 7}}}]);
    let t = texts(&snap(v));
    let size = |s: &str| t.iter().find(|r| r.text == s).map(|r| r.size);
    let px = |pt: f32| pt * crate::data::PT;
    // a y tick ("300") and an x tick ("20")
    assert!(
        size("300").is_some_and(|z| (z - px(7.0)).abs() < 0.05),
        "{:?}",
        size("300")
    );
    assert!(
        size("20").is_some_and(|z| (z - px(14.0)).abs() < 0.05),
        "{:?}",
        size("20")
    );
}

#[test]
fn scatter_axis_titles_follow_show_axis_title() {
    // Desktop 2.160.1151.0 drew no axis titles on a scatter whose theme sets `showAxisTitle`
    // false; without the setting both titles show
    let has = |fmt: Value| {
        let t = texts(&snap(scatter(fmt)));
        (
            t.iter().any(|r| r.text == "Sales"),
            t.iter().any(|r| r.text == "Margin"),
        )
    };
    assert_eq!(has(json!({})), (true, true));
    assert_eq!(
        has(json!({"x_axis": {"title": false}, "y_axis": {"title": false}})),
        (false, false)
    );
    assert_eq!(has(json!({"y_axis": {"title": false}})), (true, false));
}

#[test]
fn small_multiples_keep_per_series_label_settings_on_their_series() {
    // the split column (1) sits before the series: `series_labels` of column 3 (Cost) must
    // follow it to column 2 of each panel, not land on another series
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Year", "role": "Rows", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Cost", "role": "Y", "kind": "measure"}]);
    let rows = json!([
        ["a", "Y1", 11, 77],
        ["b", "Y1", 13, 79],
        ["a", "Y2", 11, 77],
        ["b", "Y2", 13, 79]
    ]);
    let v = json!([{"name": "s", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 600, "height": 330,
        "data": data(cols, rows),
        "format": {"small_multiples": {"column": 1},
                   "series_labels": [{"column": 3, "show": true, "color": "#FF0000"}]}}]);
    let t = texts(&snap(v));
    let red = |s: &str| t.iter().filter(|r| r.text == s).count();
    assert!(
        red("77") >= 2,
        "{:?}",
        t.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    assert_eq!(
        red("11"),
        0,
        "{:?}",
        t.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    assert!(
        t.iter()
            .filter(|r| r.text == "77")
            .all(|r| r.color == crate::canvas::Rgb(0xff, 0, 0))
    );
}

/// M10.2 English oracle (Desktop 2.158 in English): an empty visual's prompt; a table names a
/// distinct count "Count of" (the field's label, not the engine's data column name); a decimal
/// column's aggregation shows two decimals; a `Long Date` column and a `General Date` measure
/// keep their formats; a KPI's goal uses its own format string.
#[test]
fn english_desktop_texts() {
    let t = |s: &Value| texts(s).into_iter().map(|r| r.text).collect::<Vec<_>>();
    let empty = json!([{"name": "e", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 300,
        "fields": [], "data": {"status": "ok", "columns": [], "rows": []}}]);
    let mut s = snap(empty);
    s["ui"] = json!({"strings_language": "en", "strings": {"empty_visual": "Add fields to show data in this visual"}});
    assert!(
        t(&s)
            .iter()
            .any(|x| x == "Add fields to show data in this visual"),
        "{:?}",
        t(&s)
    );

    let table = json!([{"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 600, "height": 300,
        "fields": [
            {"role": "Values", "kind": "column", "table": "Sales", "name": "Month"},
            {"role": "Values", "kind": "aggregation", "table": "Sales", "name": "Amount", "function": "Count", "label": "Count of Amount"},
            {"role": "Values", "kind": "aggregation", "table": "Sales", "name": "Amount", "function": "Avg", "label": "Average of Amount"},
            {"role": "Values", "kind": "measure", "table": "Sales", "name": "Last"}],
        "data": data(json!([
            {"name": "Month", "role": "Values", "kind": "column", "data_type": "dateTime"},
            {"name": "Count (Distinct) of Amount", "role": "Values", "kind": "aggregation", "data_type": "int64"},
            {"name": "Average of Amount", "role": "Values", "kind": "aggregation", "data_type": "double"},
            {"name": "Last", "role": "Values", "kind": "measure"}]),
            json!([["2025-01-01T00:00:00", 36, 3081.3, "2025-12-01T00:00:00"]]))}]);
    let mut s = snap(table);
    s["model"] = json!({"culture": "en-US", "tables": [{"name": "Sales",
        "columns": [{"name": "Month", "data_type": "dateTime", "format_string": "Long Date"},
                    {"name": "Amount", "data_type": "double"}],
        "measures": [{"name": "Last", "format_string": "General Date"}]}]});
    let got = t(&s);
    for want in [
        "Count of Amount",
        "3,081.30",
        "Wednesday, January 1, 2025",
        "12/1/2025 12:00:00 AM",
    ] {
        assert!(got.iter().any(|x| x == want), "{want} not in {got:?}");
    }
    assert!(!got.iter().any(|x| x.contains("Count (Distinct)")), "{got:?}");
}

/// A KPI's goal in the goal's own format string ("Goal: 74,360" for a `#,0` goal beside a
/// `#,0.00` indicator) and, in an English UI, "%" without a space even for a French culture
/// (Desktop 2.158 in English on a fr-FR locale: "(+5,26%)").
#[test]
fn kpi_goal_format_and_english_percent() {
    let kpi = json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 400, "height": 300,
        "fields": [{"role": "Indicator", "kind": "measure", "table": "Sales", "name": "Total"},
                   {"role": "TrendLine", "kind": "column", "table": "Sales", "name": "Month"},
                   {"role": "Goal", "kind": "measure", "table": "Sales", "name": "Goal"}],
        "data": data(json!([{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Indicator", "kind": "measure"},
                            {"name": "Goal", "role": "Goal", "kind": "measure"}]),
                     json!([["a", 70000.0, 70000.0], ["b", 78273.69, 74360.0055]]))}]);
    let mut s = snap(kpi);
    s["model"] = json!({"culture": "fr-FR", "tables": [{"name": "Sales", "columns": [{"name": "Month", "data_type": "string"}],
        "measures": [{"name": "Total", "format_string": "#,0.00"}, {"name": "Goal", "format_string": "#,0"}]}]});
    s["ui"] = json!({"strings_language": "en", "strings": {"goal": "Goal"}});
    let got: Vec<String> = texts(&s).into_iter().map(|r| r.text).collect();
    // two runs, as Desktop's two text nodes
    assert!(
        got.iter()
            .any(|x| x == "Goal: 74\u{a0}360" || x == "Goal: 74\u{202f}360"),
        "{got:?}"
    );
    assert!(got.iter().any(|x| x == "(+5,26%)"), "{got:?}");
}

fn render_hits(s: &Value) -> PageImage {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        hits: true,
        raw: true,
        ..opts()
    };
    render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

fn vis(name: &str, ty: &str, x: f64, w: f64, d: Value) -> Value {
    json!({"name": name, "type": ty, "x": x, "y": 10, "width": w, "height": 200, "data": d,
           "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"}]})
}

/// The `view.interact` action of the topmost hit at (x, y), with Ctrl or not.
fn action_at(img: &PageImage, x: f32, y: f32, ctrl: bool) -> Option<Value> {
    hits::hit_at(&img.hits, x, y).and_then(|h| h.action_for(ctrl))
}

/// Desktop 2.160.1233.0's tooltip over a point of a line chart of measures: the category as a
/// head, then every line's value there with its colour (docs/formats/tooltips.md); a column
/// chart keeps its field and value rows.
#[test]
fn a_line_point_tooltip_lists_every_line_under_its_category() {
    let two = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"},
               {"name": "Target", "role": "Y", "kind": "measure"}]),
        json!([
            ["North", 120.0, 100.0],
            ["South", 80.0, 90.0],
            ["East", 45.5, 60.0]
        ]),
    );
    let s = snap(json!([
        vis("l1", "lineChart", 10.0, 300.0, two.clone()),
        vis("c1", "clusteredColumnChart", 320.0, 300.0, two),
    ]));
    let img = render_hits(&s);
    let line: Vec<&hits::Hit> = img
        .hits
        .iter()
        .filter(|h| h.visual == "l1" && !h.tip.is_empty())
        .collect();
    assert!(!line.is_empty());
    let first = line
        .iter()
        .find(|h| h.tip_head.as_deref() == Some("North"))
        .unwrap();
    let labels: Vec<&str> = first.tip.iter().map(|r| r.0.as_str()).collect();
    assert_eq!(labels, ["Total", "Target"]);
    assert_eq!(first.tip_marks.len(), 2);
    assert!(first.tip_marks.iter().all(Option::is_some));
    assert_ne!(first.tip_marks[0], first.tip_marks[1], "each line its own colour");
    // every point of a category gives the same tooltip, whichever line it is on
    assert!(
        line.iter()
            .filter(|h| h.tip_head == first.tip_head)
            .all(|h| h.tip == first.tip)
    );
    let col = img
        .hits
        .iter()
        .find(|h| h.visual == "c1" && !h.tip.is_empty())
        .unwrap();
    assert!(col.tip_head.is_none() && col.tip_marks.is_empty());
    assert_eq!(col.tip[0].0, "Region");
}

#[test]
fn hit_maps_follow_the_drawing() {
    let slicer_data = data(
        json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]),
        json!([["North"], ["South"]]),
    );
    let mut slicer = vis("s1", "slicer", 10.0, 150.0, slicer_data);
    slicer["slicer"] = json!({"mode": "list"});
    let s = snap(json!([
        slicer,
        vis("c1", "clusteredColumnChart", 170.0, 300.0, cat_val()),
        vis("t1", "tableEx", 480.0, 150.0, cat_val()),
    ]));
    // off by default: no hits, a PNG
    assert!(render(&s).hits.is_empty());
    let img = render_hits(&s);
    assert!(img.png.is_empty());
    assert_eq!(img.rgba.len(), (img.width * img.height * 4) as usize);
    // every visual catches clicks over its whole box
    for (name, x) in [("s1", 12.0), ("c1", 172.0), ("t1", 482.0)] {
        assert_eq!(
            hits::hit_at(&img.hits, x, 12.0).map(|h| h.visual.as_str()),
            Some(name)
        );
    }
    assert!(hits::hit_at(&img.hits, 5.0, 5.0).is_none());
    // the slicer's first item toggles North; Ctrl is passed through
    let item = img
        .hits
        .iter()
        .filter(|h| h.visual == "s1")
        .filter_map(|h| h.action_for(true))
        .find(|a| a["action"] == "slicer_toggle")
        .unwrap();
    assert_eq!(
        item,
        json!({"action": "slicer_toggle", "page": "p1", "visual": "s1", "value": "North", "ctrl": true})
    );
    // each column is a data point with its tooltip
    let cols: Vec<&hits::Hit> = img
        .hits
        .iter()
        .filter(|h| h.visual == "c1" && matches!(h.action, hits::HitAction::Send { .. }))
        .collect();
    assert_eq!(cols.len(), 4);
    let a = cols[0].action_for(false).unwrap();
    assert_eq!(a["action"], "select");
    assert_eq!(a["point"], json!([{"c": 0, "v": "North"}]));
    assert_eq!(a["ctrl"], false);
    assert_eq!(cols[0].tip[0], ("Region".to_string(), "North".to_string()));
    let (x, y, w, h) = cols[1].shape.bounds();
    assert_eq!(
        action_at(&img, x + w / 2.0, y + h / 2.0, false).unwrap()["point"][0]["v"],
        "South"
    );
    // table rows: the grouping columns only
    let row = img
        .hits
        .iter()
        .filter(|h| h.visual == "t1")
        .find_map(|h| h.action_for(false))
        .unwrap();
    assert_eq!(row["point"], json!([{"c": 0, "v": "North"}]));
}

#[test]
fn selections_dim_and_highlights_draw_parts() {
    let mut src = vis("c1", "clusteredColumnChart", 10.0, 300.0, cat_val());
    src["interaction"] = json!({"selected": {"points": [[{"c": 0, "v": "North"}]], "rows": [0]}});
    let mut other = vis("c2", "clusteredColumnChart", 320.0, 300.0, cat_val());
    other["interaction"] = json!({"filtered_by": "c1", "mode": "highlight"});
    other["data"]["highlights"] = json!([[null, 60.0], [null, null], [null, null], [null, null]]);
    let s = snap(json!([src, other]));
    let img = render_hits(&s);
    let px = |x: f32, y: f32| {
        let i = ((y.round() as u32 * img.width + x.round() as u32) * 4) as usize;
        [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2]]
    };
    let centre = |vis: &str, k: usize| {
        let h = img
            .hits
            .iter()
            .filter(|h| h.visual == vis && h.action_for(false).is_some_and(|a| a["point"].is_array()))
            .nth(k)
            .unwrap();
        let (x, y, w, hh) = h.shape.bounds();
        (x + w / 2.0, y, hh)
    };
    // the selected column is opaque, the others faded (lighter)
    let (x0, y0, h0) = centre("c1", 0);
    let (x1, y1, h1) = centre("c1", 1);
    let lum = |p: [u8; 3]| p.iter().map(|c| u32::from(*c)).sum::<u32>();
    assert!(lum(px(x0, y0 + h0 / 2.0)) < lum(px(x1, y1 + h1 / 2.0)));
    // the highlighted visual: half of North's column opaque at the bottom, faded above
    let (x, y, h) = centre("c2", 0);
    assert!(lum(px(x, y + h * 0.9)) < lum(px(x, y + h * 0.1)));
    // a click on the source visual's background clears its selection
    let bg = action_at(&img, 12.0, 12.0, false).unwrap();
    assert_eq!(
        bg,
        json!({"action": "select", "page": "p1", "visual": "c1", "point": null})
    );
}

#[test]
fn decomposition_trees_draw_and_click() {
    let d = json!({"status": "ok",
        "columns": [{"name": "Total", "role": "Analyze", "kind": "measure"},
                    {"name": "Region", "role": "ExplainBy", "kind": "column", "data_type": "string"},
                    {"name": "Category", "role": "ExplainBy", "kind": "column", "data_type": "string"},
                    {"name": "Channel", "role": "ExplainBy", "kind": "column", "data_type": "string"}],
        "rows": [],
        "decomp": {"analyze": 0, "root": 300.0, "options": {},
                   "levels": [{"column": 1, "ai": null, "nodes": [["North", 200.0], ["South", 100.0]], "total": 2, "selected": 0, "auto": false},
                              {"column": 2, "ai": "high", "nodes": [["Bikes", 150.0], ["Clothing", 50.0]], "total": 2, "selected": 0, "auto": true}]}});
    let v = json!({"name": "dt", "type": "decompositionTreeVisual", "x": 0, "y": 0, "width": 640, "height": 360, "data": d,
        "fields": [{"role": "Analyze", "kind": "measure", "table": "Sales", "name": "Total"},
                   {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Region"},
                   {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Category"},
                   {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Channel"}]});
    let s = snap(json!([v]));
    let img = render(&s);
    assert_eq!(img.visuals[0].status, "drawn");
    assert!(ink(&img) > 0.01);
    let got: Vec<String> = texts(&s).into_iter().map(|r| r.text).collect();
    for t in ["Total", "300", "North", "South", "Bikes", "Region", "Category"] {
        assert!(got.iter().any(|x| x == t), "{t} in {got:?}");
    }
    // the hit map: a path bar selects, another bar moves the path; the header cross collapses
    let img = render_hits(&s);
    let lay = decomp::layout(
        &s["report"]["pages"][0]["visuals"][0]["data"]["decomp"],
        630.0,
        350.0,
    );
    let (x1, north, south) = (
        lay.levels[1].x + 5.0 + 5.0,
        lay.levels[1].nodes[0].y + 5.0,
        lay.levels[1].nodes[1].y + 5.0,
    );
    let a = action_at(&img, x1, north, false).unwrap();
    assert_eq!(a["action"], "select");
    assert_eq!(a["point"], json!([{"c": 1, "v": "North"}]));
    let a = action_at(&img, x1, south, false).unwrap();
    assert_eq!(a["action"], "decomp_path");
    assert_eq!(
        (a["level"].clone(), a["value"].clone()),
        (json!(1), json!("South"))
    );
    let deep = action_at(
        &img,
        lay.levels[2].x + 10.0,
        lay.levels[2].nodes[0].y + 5.0,
        false,
    )
    .unwrap();
    assert_eq!(
        deep["point"],
        json!([{"c": 1, "v": "North"}, {"c": 2, "v": "Bikes"}])
    );
    let plus = hits::hit_at(
        &img.hits,
        lay.levels[2].x + 5.0 + 130.0 + 11.0,
        lay.levels[2].nodes[0].y + 5.0 - 2.4,
    )
    .unwrap();
    match &plus.action {
        hits::HitAction::Popup(p) => {
            assert_eq!(p["kind"], "decomp_expand");
            assert!(p["items"].as_array().unwrap().iter().any(|i| i["ai"] == "high"));
        }
        other => panic!("{other:?}"),
    }
    // a hostile tree never panics
    let mut bad = s.clone();
    bad["report"]["pages"][0]["visuals"][0]["data"]["decomp"] =
        json!({"analyze": 99, "root": "x", "levels": [{"column": 1e30, "nodes": [[{}, []]], "selected": 5}]});
    let _ = render(&bad);
    bad["report"]["pages"][0]["visuals"][0]["data"] = json!({"status": "unavailable"});
    assert_eq!(render(&bad).visuals[0].status, "no_data");
}

/// A tree's scroll arrows and its Collapse click action (G34): the arrows send the window
/// before or after the one shown, a tree wider than the visual scrolls by levels, and with
/// `defaultClickAction: toggle` a click on an intermediate path member removes the levels below.
#[test]
fn decomposition_trees_scroll_and_collapse() {
    let tree = |width: f64, start: Value, shift: u64, options: Value| {
        let regions: Vec<Value> = (0..10)
            .map(|i| json!([format!("R{i}"), 100.0 - f64::from(i)]))
            .collect();
        let d = json!({"status": "ok",
            "columns": [{"name": "Total", "role": "Analyze", "kind": "measure"},
                        {"name": "Region", "role": "ExplainBy", "kind": "column", "data_type": "string"},
                        {"name": "Category", "role": "ExplainBy", "kind": "column", "data_type": "string"}],
            "rows": [],
            "decomp": {"analyze": 0, "root": 900.0, "options": options, "shift": shift,
                       "levels": [{"column": 1, "nodes": regions, "total": 10, "selected": 0, "start": start},
                                  {"column": 2, "nodes": [["Bikes", 60.0], ["Clothing", 40.0]], "total": 2, "selected": 0}]}});
        let v = json!({"name": "dt", "type": "decompositionTreeVisual", "x": 0, "y": 0, "width": width, "height": 360, "data": d,
            "fields": [{"role": "Analyze", "kind": "measure", "table": "Sales", "name": "Total"},
                       {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Region"},
                       {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Category"}]});
        snap(json!([v]))
    };
    let lay_of = |s: &Value, w: f32| {
        decomp::layout(
            &s["report"]["pages"][0]["visuals"][0]["data"]["decomp"],
            w - 10.0,
            350.0,
        )
    };
    // the first window: a down arrow under level 1 sends the next window
    let s = tree(640.0, Value::Null, 0, json!({}));
    let lay = lay_of(&s, 640.0);
    let l1 = &lay.levels[1];
    assert!(l1.down && !l1.up, "{l1:?}");
    let cx = l1.x + lay.bar_w / 2.0 - 2.0 + 5.0;
    let img = render_hits(&s);
    let a = action_at(&img, cx, lay.bottom + 57.0 + 5.0, false).unwrap();
    assert_eq!(a["action"], "decomp_scroll");
    assert_eq!(a["level"], 1);
    let next = a["start"].as_u64().unwrap() as usize;
    assert!(next > l1.start);
    // scrolled there: the window moved, an up arrow goes back, the level below stays shown
    // although its parent left the window
    let s = tree(640.0, json!(next), 0, json!({}));
    let lay = lay_of(&s, 640.0);
    let l1 = &lay.levels[1];
    assert!(l1.start > 0 && l1.up, "{l1:?}");
    assert!(l1.nodes.iter().all(|n| !n.on_path));
    assert_eq!(lay.levels.len(), 3);
    let img = render_hits(&s);
    let a = action_at(&img, cx, lay.top - 27.0 + 5.0, false).unwrap();
    assert_eq!(a["action"], "decomp_scroll");
    assert!(a["start"].as_u64().unwrap() < l1.start as u64);
    // a tree wider than the visual: an arrow on the right scrolls it by one level
    let s = tree(300.0, Value::Null, 0, json!({}));
    let lay = lay_of(&s, 300.0);
    assert!(lay.right && !lay.left);
    let mid = (lay.top + lay.bottom) / 2.0 + 5.0;
    let img = render_hits(&s);
    let a = action_at(&img, 300.0 - 5.0 - 9.0, mid, false).unwrap();
    assert_eq!(
        (a["action"].clone(), a["shift"].clone()),
        (json!("decomp_scroll"), json!(1))
    );
    // scrolled by two levels: an arrow on the left goes back, the hidden level 1 is not
    // clickable
    let s = tree(300.0, Value::Null, 2, json!({}));
    let lay = lay_of(&s, 300.0);
    assert!(
        lay.left && !lay.right && lay.levels[1].x + lay.bar_w < 0.0,
        "{lay:?}"
    );
    let img = render_hits(&s);
    let a = action_at(&img, 5.0 + 9.0, mid, false).unwrap();
    assert_eq!(a["shift"], 1);
    assert!(
        img.hits
            .iter()
            .all(|h| h.shape.bounds().0 + h.shape.bounds().2 > 0.0)
    );
    // Collapse: a click on the intermediate path member removes the levels below it; the last
    // level's member still selects
    let s = tree(
        640.0,
        Value::Null,
        0,
        json!({"tree": {"defaultClickAction": "toggle"}}),
    );
    let lay = lay_of(&s, 640.0);
    let img = render_hits(&s);
    let a = action_at(
        &img,
        lay.levels[1].x + 10.0,
        lay.levels[1].nodes[0].y + 5.0,
        false,
    )
    .unwrap();
    assert_eq!(
        (a["action"].clone(), a["level"].clone()),
        (json!("decomp_collapse"), json!(2))
    );
    let a = action_at(
        &img,
        lay.levels[2].x + 10.0,
        lay.levels[2].nodes[0].y + 5.0,
        false,
    )
    .unwrap();
    assert_eq!(a["action"], "select");
}

/// What Desktop 2.161.732.0 drew for decomposition trees of ours (G34,
/// tests/desktop/decomp_tree.json).
fn decomp_obs() -> Value {
    serde_json::from_str(include_str!("../tests/desktop/decomp_tree.json")).unwrap()
}

/// A level holding a negative value grows its bars both ways from the middle of the bar, and
/// `dataBars.axisStart` / `axisEnd` fill a bar over that range, as Desktop drew them.
#[test]
fn decomposition_bars_take_desktops_negatives_and_axis_range() {
    let obs = decomp_obs();
    let level = |nodes: &Value, options: Value| {
        let ns: Vec<Value> = nodes
            .as_array()
            .unwrap()
            .iter()
            .map(|n| json!([n["label"], n["value"]]))
            .collect();
        let d = json!({"analyze": 0, "root": 593333.0, "options": options,
            "levels": [{"column": 1, "nodes": ns, "selected": null}]});
        decomp::layout(&d, 2000.0, 2000.0)
    };
    for l in obs["negative_bars"]["levels"].as_array().unwrap() {
        let nodes = &l["nodes"];
        let lay = level(nodes, json!({}));
        for (nb, want) in lay.levels[1].nodes.iter().zip(nodes.as_array().unwrap()) {
            let (bar, from) = (
                want["bar"].as_f64().unwrap() as f32,
                want["from"].as_f64().unwrap() as f32,
            );
            assert!(
                (nb.bar - bar).abs() < 0.6 && (nb.from - from).abs() < 0.6,
                "{}: {} {} {:?}",
                l["tree"],
                want["label"],
                want["value"],
                nb
            );
        }
    }
    for c in obs["axis_range"]["cases"].as_array().unwrap() {
        let nodes = &c["nodes"];
        // the recorded root first, then the level
        let level_nodes = json!(nodes.as_array().unwrap()[1..].to_vec());
        let lay = level(
            &level_nodes,
            json!({"dataBars": {"axisStart": c["axisStart"], "axisEnd": c["axisEnd"]}}),
        );
        let ours = lay.levels.iter().flat_map(|l| l.nodes.iter());
        for (nb, want) in ours.zip(nodes.as_array().unwrap()) {
            let bar = want["bar"].as_f64().unwrap() as f32;
            assert!(
                (nb.bar - bar).abs() < 0.6,
                "{}: {} {:?}",
                c["tree"],
                want["label"],
                nb
            );
        }
    }
}

/// A body where BIcraft fits `shown` bars, as Desktop 2.161.732.0 lays them out: 62 px apart
/// (49.6 dense) under 125 px of header and arrows.
fn fitting(shown: usize, dense: bool) -> f32 {
    let pitch = if dense { 62.0 * 0.8 } else { 62.0 };
    125.0 + shown as f32 * pitch + 5.0
}

/// A long level with no selected member opens where Desktop opened it: at the tenth member, or
/// four before its last when that comes first (15 to 42 members, D29-D32).
#[test]
fn decomposition_levels_open_on_desktops_window() {
    let obs = decomp_obs();
    for c in obs["windows"]["cases"].as_array().unwrap() {
        let (total, shown) = (
            c["total"].as_u64().unwrap() as usize,
            c["shown"].as_u64().unwrap() as usize,
        );
        let dense = c["density"] == "dense";
        let nodes: Vec<Value> = (0..total)
            .map(|i| json!([format!("M{i:02}"), 100.0 + i as f64]))
            .collect();
        let options = if dense {
            json!({"tree": {"density": "dense"}})
        } else {
            json!({})
        };
        let d = json!({"analyze": 0, "root": 900.0, "options": options,
            "levels": [{"column": 1, "nodes": nodes, "total": total, "selected": null}]});
        let lay = decomp::layout(&d, 630.0, fitting(shown, dense).max(341.0));
        assert_eq!(lay.levels[1].nodes.len(), shown, "{}", c["tree"]);
        assert_eq!(lay.levels[1].start as u64, c["start"], "{}", c["tree"]);
    }
}

/// A long level with no selected member opens on Desktop's window, and each click on its arrows
/// shows the next or previous window as Desktop did (a full window, kept inside the level).
#[test]
fn decomposition_levels_open_and_scroll_as_desktop() {
    let obs = decomp_obs();
    let tree = |total: usize, height: f32, start: Value, dense: bool| {
        let nodes: Vec<Value> = (0..total)
            .map(|i| json!([format!("M{i:02}"), 100.0 + i as f64]))
            .collect();
        let options = if dense {
            json!({"tree": {"density": "dense"}})
        } else {
            json!({})
        };
        let d = json!({"status": "ok",
            "columns": [{"name": "Total", "role": "Analyze", "kind": "measure"},
                        {"name": "Product", "role": "ExplainBy", "kind": "column", "data_type": "string"}],
            "rows": [],
            "decomp": {"analyze": 0, "root": 900.0, "options": options,
                       "levels": [{"column": 1, "nodes": nodes, "total": total, "selected": null, "start": start}]}});
        let v = json!({"name": "dt", "type": "decompositionTreeVisual", "x": 0, "y": 0, "width": 640, "height": height + 10.0, "data": d,
            "fields": [{"role": "Analyze", "kind": "measure", "table": "Sales", "name": "Total"},
                       {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Product"}]});
        snap(json!([v]))
    };
    for c in obs["scroll"]["cases"].as_array().unwrap() {
        let (total, shown) = (
            c["total"].as_u64().unwrap() as usize,
            c["shown"].as_u64().unwrap() as usize,
        );
        let dense = c["tree"] == "X14";
        let height = fitting(shown, dense);
        let mut s = tree(total, height, Value::Null, dense);
        let lay_of = |s: &Value| {
            decomp::layout(
                &s["report"]["pages"][0]["visuals"][0]["data"]["decomp"],
                630.0,
                height,
            )
        };
        let lay = lay_of(&s);
        assert_eq!(lay.bars, shown, "{}", c["tree"]);
        assert_eq!(lay.levels[1].start as u64, c["start"], "{} opens", c["tree"]);
        for click in c["clicks"].as_array().unwrap() {
            let lay = lay_of(&s);
            let l1 = &lay.levels[1];
            let down = click["click"] == "down";
            let y = if down { lay.arrow_down } else { lay.arrow_up };
            let img = render_hits(&s);
            let a = action_at(&img, l1.x + lay.bar_w / 2.0 - 2.0 + 5.0, y + 5.0, false).unwrap();
            assert_eq!(a["action"], "decomp_scroll");
            s = tree(total, height, a["start"].clone(), dense);
            assert_eq!(
                lay_of(&s).levels[1].start as u64,
                click["start"],
                "{} after {}",
                c["tree"],
                click["click"]
            );
        }
    }
}

/// A bar's tooltip lists the tooltip fields after the level's member and the analysed measure,
/// as Desktop 2.161.732.0 did.
#[test]
fn decomposition_bar_tooltips_list_the_tooltip_fields() {
    let obs = decomp_obs();
    let d = json!({"status": "ok",
        "columns": [{"name": "Total", "role": "Analyze", "kind": "measure"},
                    {"name": "Region", "role": "ExplainBy", "kind": "column", "data_type": "string"},
                    {"name": "Margin %", "role": "Tooltips", "kind": "measure", "data_type": "double"}],
        "rows": [[900.0, null, null], [null, "Central", 0.461], [null, "East", 0.5]],
        "decomp": {"analyze": 0, "root": 900.0, "options": {},
                   "levels": [{"column": 1, "nodes": [["Central", 41223.0], ["East", 119903.0]], "total": 2, "selected": null}]}});
    let v = json!({"name": "dt", "type": "decompositionTreeVisual", "x": 0, "y": 0, "width": 640, "height": 360, "data": d,
        "fields": [{"role": "Analyze", "kind": "measure", "table": "Sales", "name": "Total"},
                   {"role": "ExplainBy", "kind": "column", "table": "Sales", "name": "Region"},
                   {"role": "Tooltips", "kind": "measure", "table": "Sales", "name": "Margin %"}]});
    let img = render_hits(&snap(json!([v])));
    let want: Vec<String> = obs["tooltip"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap().to_string())
        .collect();
    let tip = img
        .hits
        .iter()
        .find(|h| h.tip.first().is_some_and(|r| r.1 == "Central"))
        .map(|h| h.tip.clone())
        .unwrap();
    let names: Vec<String> = tip.iter().map(|r| r.0.clone()).collect();
    assert_eq!(names, want, "{tip:?}");
    assert!(tip[2].1.contains("46"), "{tip:?}");
}

/// Bulleted and numbered paragraphs draw their marker before the text (M11.20).
#[test]
fn text_box_lists_draw_their_markers() {
    let tb = |paras: Value| {
        snap(
            json!([{"name": "tx", "type": "textbox", "x": 10, "y": 10, "width": 300, "height": 120,
                     "text": {"paragraphs": paras}}]),
        )
    };
    let t = texts(&tb(json!([
        {"list": "bullet", "runs": [{"text": "First"}]},
        {"list": "number", "runs": [{"text": "One"}]},
        {"list": "number", "runs": [{"text": "Two", "bold": true}]},
        {"runs": [{"text": "Plain"}]},
        {"list": "number", "runs": [{"text": "Again"}]},
        {"list": "teleport", "runs": [{"text": "Odd"}]}
    ])));
    let all: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    for m in ["\u{2022}", "1.", "2.", "First", "Two", "Plain", "Odd"] {
        assert!(all.iter().any(|x| x.contains(m)), "{m} missing from {all:?}");
    }
    // numbering restarts after a plain paragraph; an unknown list kind has no marker
    assert_eq!(all.iter().filter(|x| x.contains("1.")).count(), 2, "{all:?}");
    assert!(!all.iter().any(|x| x.contains("3.")), "{all:?}");
}

/// An image or a shape with an action catches clicks as a button does; one without does not.
#[test]
fn images_and_shapes_with_an_action_are_clickable() {
    let s = snap(json!([
        {"name": "im", "type": "image", "x": 10, "y": 10, "width": 100, "height": 100,
         "interaction": {"button": {"kind": "PageNavigation", "page": "p2"}}},
        {"name": "sh", "type": "shape", "x": 120, "y": 10, "width": 100, "height": 100,
         "interaction": {"button": {"kind": "WebUrl", "url": "https://example.com"}}},
        {"name": "plain", "type": "image", "x": 230, "y": 10, "width": 100, "height": 100}
    ]));
    let img = render_hits(&s);
    let a = action_at(&img, 50.0, 50.0, false).unwrap();
    assert_eq!(a, json!({"action": "button", "page": "p1", "visual": "im"}));
    let a = action_at(&img, 160.0, 50.0, false).unwrap();
    assert_eq!(a["visual"], "sh");
    assert!(action_at(&img, 260.0, 50.0, false).is_none());
}

/// A snapshot of three pages (the second hidden, the third a tooltip page) and three bookmarks,
/// two of them in group `g1`, the reader having applied `b2`.
fn navigators(visuals: Value) -> Value {
    let mut s = snap(visuals);
    s["report"]["pages"] = json!([
        s["report"]["pages"][0].clone(),
        {"name": "p2", "display_name": "Hidden", "hidden": true, "width": 640, "height": 360, "visuals": []},
        {"name": "p3", "display_name": "Tip", "page_type": "tooltip", "width": 320, "height": 240, "visuals": []}
    ]);
    s["bookmarks"] = json!({"bookmarks": [
        {"name": "b1", "display_name": "First", "group": null, "group_name": null},
        {"name": "b2", "display_name": "Second", "group": "Group 1", "group_name": "g1"},
        {"name": "b3", "display_name": "Third", "group": "Group 1", "group_name": "g1"}
    ]});
    s["interaction"] = json!({"bookmark": "b2"});
    s
}

/// Each page kept or left out by itself, whatever the rule for the others.
#[test]
fn a_page_navigator_keeps_the_pages_it_names() {
    let labels = |more: Value| -> Vec<String> {
        let mut v = json!({"name": "nav", "type": "pageNavigator", "x": 0, "y": 0, "width": 600, "height": 60,
                           "navigator": more});
        v["navigator"]["orientation"] = json!("horizontal");
        texts(&navigators(json!([v])))
            .into_iter()
            .map(|t| t.text)
            .collect()
    };
    assert_eq!(labels(json!({})), ["Page 1"]);
    assert_eq!(labels(json!({"pages": {"p2": true}})), ["Page 1", "Hidden"]);
    assert_eq!(
        labels(json!({"show_hidden_pages": true, "pages": {"p1": false}})),
        ["Hidden"]
    );
    assert_eq!(
        labels(json!({"show_pages": false, "pages": {"p3": true}})),
        ["Tip"]
    );
}

/// A navigator's shadow falls where its preset says: between two buttons, under the one or over the other.
#[test]
fn a_navigators_shadow_falls_where_its_preset_says() {
    let between = |place: &str| {
        let s = navigators(
            json!([{"name": "nav", "type": "pageNavigator", "x": 40, "y": 40, "width": 200, "height": 200,
            "navigator": {"orientation": "vertical", "padding": 30, "show_hidden_pages": true,
                "styles": {"default": {"fill": "#FFFFFF", "show_shadow": true, "shadow_position": place,
                    "shadow_distance": 10, "shadow_blur": 0, "shadow_transparency": 0}}}}]),
        );
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let dark = |y: u32| pm.pixel(140, y).is_some_and(|p| p.red() < 200);
        (dark(130), dark(150))
    };
    assert_eq!(between("bottom"), (true, false));
    assert_eq!(between("top"), (false, true));
}

/// The hits of visual `name` that send an action, in drawing order, with their boxes.
fn sent(img: &PageImage, name: &str) -> Vec<(Value, (f32, f32, f32, f32))> {
    img.hits
        .iter()
        .filter(|h| h.visual == name)
        .filter_map(|h| Some((h.action_for(false)?, h.shape.bounds())))
        .collect()
}

#[test]
fn bookmark_navigators_draw_their_group_and_click_a_bookmark() {
    let s = navigators(json!([
        {"name": "all", "type": "bookmarkNavigator", "x": 0, "y": 0, "width": 600, "height": 40},
        {"name": "grp", "type": "bookmarkNavigator", "x": 0, "y": 100, "width": 150, "height": 200,
         "navigator": {"orientation": "vertical", "bookmark_group": "g1"}},
        {"name": "none", "type": "bookmarkNavigator", "x": 300, "y": 100, "width": 150, "height": 60,
         "navigator": {"bookmark_group": "nothing"}}
    ]));
    let img = render_hits(&s);
    let st: Vec<(&str, &str)> = img.visuals.iter().map(|v| (v.name.as_str(), v.status)).collect();
    assert_eq!(st, vec![("all", "drawn"), ("grp", "drawn"), ("none", "drawn")]);
    // no group: every bookmark, in a row
    let all = sent(&img, "all");
    let names: Vec<&Value> = all.iter().map(|(a, _)| &a["bookmark"]).collect();
    assert_eq!(names, vec!["b1", "b2", "b3"]);
    assert_eq!(
        all[0].0,
        json!({"action": "bookmark", "bookmark": "b1", "page": "p1", "visual": "all"})
    );
    assert!(
        all[1].1.0 > all[0].1.0 && all[1].1.1 == all[0].1.1,
        "a row: {all:?}"
    );
    // its group, in a column
    let grp = sent(&img, "grp");
    let names: Vec<&Value> = grp.iter().map(|(a, _)| &a["bookmark"]).collect();
    assert_eq!(names, vec!["b2", "b3"]);
    assert!(
        grp[1].1.1 > grp[0].1.1 && grp[1].1.0 == grp[0].1.0,
        "a column: {grp:?}"
    );
    let a = action_at(&img, 20.0, grp[1].1.1 + 5.0, false).unwrap();
    assert_eq!(a["bookmark"], "b3");
    assert!(sent(&img, "none").is_empty());
    // the bookmark applied last is the highlighted one
    let runs = texts(&s);
    let weight = |t: &str| {
        runs.iter()
            .filter(|r| r.text == t)
            .map(|r| r.weight)
            .collect::<Vec<_>>()
    };
    assert_eq!(weight("Second"), vec![600, 600]);
    assert_eq!(weight("First"), vec![400]);
    assert_eq!(weight("Third"), vec![400, 400]);
    // none applied: the navigator's selected bookmark
    let mut s2 = s.clone();
    s2["interaction"] = json!({});
    s2["report"]["pages"][0]["visuals"][1]["navigator"]["selected_bookmark"] = json!("b3");
    let runs = texts(&s2);
    let w3: Vec<u16> = runs
        .iter()
        .filter(|r| r.text == "Third")
        .map(|r| r.weight)
        .collect();
    assert_eq!(w3, vec![400, 600]);
}

/// A navigator's styles (`navigator.styles`, the theme schema's `fill`, `outline`, `text`,
/// `accentBar` per state): the default fill and font colour on every item, the selected state's
/// over them on the selected one, the accent bar where its position says, the padding between.
#[test]
fn bookmark_navigators_draw_their_styles() {
    let s = navigators(json!([
        {"name": "nav", "type": "bookmarkNavigator", "x": 0, "y": 0, "width": 600, "height": 60,
         "navigator": {"padding": 20, "styles": {
            "default": {"fill": "#102030", "font_color": "#FFFFFF", "show_accent": false},
            "selected": {"fill": "#C04000", "font_color": "#00FF00", "bold": false,
                         "show_accent": true, "accent": "#0000FF", "accent_position": "top",
                         "accent_width": 6}}}}
    ]));
    let runs = texts(&s);
    let run = |t: &str| runs.iter().find(|r| r.text == t).cloned().unwrap();
    assert_eq!(run("First").color, Rgb(255, 255, 255));
    assert_eq!(run("Second").color, Rgb(0, 255, 0), "the selected item's colour");
    assert_eq!(run("Second").weight, 400, "bold off in the selected state");
    let img = render_hits(&s);
    let boxes: Vec<(f32, f32, f32, f32)> = sent(&img, "nav").into_iter().map(|(_, b)| b).collect();
    assert_eq!(boxes.len(), 3);
    assert!(
        (boxes[1].0 - (boxes[0].0 + boxes[0].2) - 20.0).abs() < 0.5,
        "20 px between items: {boxes:?}"
    );
    let img = render(&s);
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let px = |x: f32, y: f32| {
        let p = pm.pixel((x * img.scale) as u32, (y * img.scale) as u32).unwrap();
        (p.red(), p.green(), p.blue())
    };
    let (b0, b1) = (boxes[0], boxes[1]);
    assert_eq!(px(b0.0 + 4.0, b0.1 + 4.0), (0x10, 0x20, 0x30), "default fill");
    assert_eq!(
        px(b1.0 + 4.0, b1.1 + 2.0),
        (0, 0, 255),
        "the accent bar along the top"
    );
    assert_eq!(
        px(b1.0 + 4.0, b1.1 + b1.3 - 3.0),
        (0xC0, 0x40, 0x00),
        "selected fill"
    );
    assert_eq!(
        px(b0.0 + 4.0, b0.1 + 2.0),
        (0x10, 0x20, 0x30),
        "no bar on the others"
    );
}

/// A navigator's buttons take their tile shape (`navigator.shape`) and draw their shadow and
/// glow (`show_shadow`, `show_glow` of a state) around them, in the padding between buttons
/// (G55).
#[test]
fn navigator_buttons_draw_their_shape_shadow_and_glow() {
    let nav = |shape: Value, default: Value| {
        navigators(json!([
            {"name": "nav", "type": "bookmarkNavigator", "x": 0, "y": 0, "width": 600, "height": 60,
             "navigator": {"padding": 20, "shape": shape,
                           "styles": {"default": default, "selected": {}}}}
        ]))
    };
    let fill = json!({"fill": "#102030"});
    let px_of = |s: &Value| {
        let img = render(s);
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let scale = img.scale;
        move |x: f32, y: f32| {
            let p = pm.pixel((x * scale) as u32, (y * scale) as u32).unwrap();
            (p.red(), p.green(), p.blue())
        }
    };
    let plain = nav(Value::Null, fill.clone());
    let boxes: Vec<(f32, f32, f32, f32)> = sent(&render_hits(&plain), "nav")
        .into_iter()
        .map(|(_, b)| b)
        .collect();
    let b0 = boxes[0];
    let (mid, gap) = (b0.1 + b0.3 / 2.0, b0.0 + b0.2 + 3.0);
    let px = px_of(&plain);
    let navy = (0x10, 0x20, 0x30);
    assert_eq!(px(b0.0 + 1.0, b0.1 + 1.0), navy, "a rectangle fills its corner");
    let background = px(gap, mid);
    assert_ne!(background, navy);

    // a pill leaves its corners empty and keeps its middle
    let px = px_of(&nav(json!({"tile": "pill"}), fill.clone()));
    assert_ne!(px(b0.0 + 1.0, b0.1 + 1.0), navy, "the pill's corner");
    // inside its straight top edge, away from the text
    assert_eq!(px(b0.0 + b0.3 / 2.0 + 2.0, b0.1 + 3.0), navy);

    // a black shadow moved right falls in the padding
    let mut shadow = fill.clone();
    shadow["show_shadow"] = json!(true);
    shadow["shadow_angle"] = json!(0);
    shadow["shadow_distance"] = json!(6);
    shadow["shadow_transparency"] = json!(0);
    let (r, g, b) = px_of(&nav(Value::Null, shadow))(gap, mid);
    assert!(
        u16::from(r) + u16::from(g) + u16::from(b)
            < u16::from(background.0) + u16::from(background.1) + u16::from(background.2),
        "the shadow darkens the padding: {:?} vs {background:?}",
        (r, g, b)
    );

    // a green glow around the button
    let mut glow = fill;
    glow["show_glow"] = json!(true);
    glow["glow"] = json!("#00FF00");
    glow["glow_transparency"] = json!(0);
    let (r, g, b) = px_of(&nav(Value::Null, glow))(b0.0 + b0.2 + 1.5, mid);
    assert!(g > r && g > b, "the glow is green: {:?}", (r, g, b));
}

#[test]
fn page_navigators_list_the_pages_their_options_show() {
    let s = navigators(json!([
        {"name": "nv", "type": "pageNavigator", "x": 0, "y": 0, "width": 600, "height": 40},
        {"name": "all", "type": "pageNavigator", "x": 0, "y": 100, "width": 600, "height": 120,
         "navigator": {"orientation": "grid", "columns": 2, "show_hidden_pages": true, "show_tooltip_pages": true}}
    ]));
    let img = render_hits(&s);
    let nv = sent(&img, "nv");
    assert_eq!(
        nv.iter().map(|(a, _)| a.clone()).collect::<Vec<_>>(),
        vec![json!({"action": "page", "page": "p1", "visual": "nv"})],
        "hidden and tooltip pages are left out"
    );
    let all = sent(&img, "all");
    let pages: Vec<&Value> = all.iter().map(|(a, _)| &a["page"]).collect();
    assert_eq!(pages, vec!["p1", "p2", "p3"]);
    // two columns: the third page starts the second row
    assert_eq!(all[2].1.0, all[0].1.0);
    assert!(all[2].1.1 > all[0].1.1);
    assert!(all[1].1.0 > all[0].1.0);
    // the current page is highlighted
    let runs = texts(&s);
    let w: Vec<u16> = runs
        .iter()
        .filter(|r| r.text == "Page 1")
        .map(|r| r.weight)
        .collect();
    assert_eq!(w, vec![600, 600]);
}

/// High contrast (the app's view option): the white page turns black, the text white (on the
/// light button fill, now black, too), the column series bright on black; without the option
/// the same snapshot draws as before.
#[test]
fn high_contrast_rendering() {
    use crate::canvas::HIGH_CONTRAST_COLORS;
    let s = snap(json!([
        {"name": "c", "type": "clusteredColumnChart", "x": 10, "y": 10, "width": 300, "height": 200, "title": "Sales",
         "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                    {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}],
         "data": cat_val()},
        {"name": "bt", "type": "actionButton", "x": 330, "y": 10, "width": 120, "height": 40,
         "button": {"text": "Back", "fill": "#E6E6E6", "show_fill": true}}
    ]));
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        text_dump: true,
        raw: true,
        ..opts()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    let plain = render_page(&s, 0, &none, &fonts, &o).unwrap();
    let hc_opts = RenderOptions {
        high_contrast: true,
        ..o.clone()
    };
    let hc = render_page(&s, 0, &none, &fonts, &hc_opts).unwrap();
    let px = |img: &PageImage, x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i], img.rgba[i + 1], img.rgba[i + 2])
    };
    assert_eq!(px(&plain, 630, 350), (255, 255, 255));
    assert_eq!(px(&hc, 630, 350), (0, 0, 0), "the page is black");
    for r in &hc.texts {
        assert_eq!(r.color, Rgb::WHITE, "{}", r.text);
    }
    assert!(hc.texts.iter().any(|r| r.text == "Back"));
    assert!(plain.texts.iter().any(|r| r.color != Rgb::WHITE));
    // the series: the classic palette's first colour (teal, no theme) is drawn bright cyan
    let cyan = HIGH_CONTRAST_COLORS[1];
    let bars = hc
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .filter(|p| (p[0], p[1], p[2]) == (cyan.0, cyan.1, cyan.2))
        .count();
    assert!(bars > 500, "{bars} bright cyan pixels");
    let blue = HIGH_CONTRAST_COLORS[6];
    // the palette reads at 7:1 or more on black and maps to itself
    for c in HIGH_CONTRAST_COLORS {
        assert!((c.lum() + 0.05) / 0.05 >= 7.0, "{c:?}");
        assert_eq!(c.high_contrast(), c, "{c:?} stays");
    }
    assert_eq!(Rgb::WHITE.high_contrast(), Rgb(0, 0, 0));
    assert_eq!(Rgb(0x25, 0x24, 0x23).high_contrast(), Rgb::WHITE);
    assert_eq!(Rgb(0xE6, 0xE6, 0xE6).high_contrast(), Rgb(0, 0, 0));
    assert_eq!(Rgb(0x11, 0x8D, 0xFF).high_contrast(), blue);
}

/// In high contrast a visual's text takes black over the light picture or shape behind it, in a
/// file as on screen: the visual is transparent, what is light is the page under it.
#[test]
fn high_contrast_text_reads_over_what_is_under_its_visual() {
    let button = |name: &str, x: i32| {
        json!({"name": name, "type": "actionButton", "x": x, "y": 40, "width": 120, "height": 40, "z": 2,
               "button": {"text": name, "show_fill": false, "font_color": "#252423"}})
    };
    let mut pm = tiny_skia::Pixmap::new(4, 4).unwrap();
    pm.fill(tiny_skia::Color::WHITE);
    let none = HashMap::<String, Vec<u8>>::new();
    let id = "0123456789abcdef0123456789abcdef".to_string();
    let picture = json!({"name": "im", "type": "image", "x": 0, "y": 0, "width": 640, "height": 160, "z": 0,
        "image": {"id": id, "mime": "image/png", "width": 4, "height": 4, "scaling": "fill"}});
    let mut s = snap(json!([button("Picture", 40), button("Page", 400), picture]));
    let images = HashMap::from([(id.clone(), pm.encode_png().unwrap())]);
    let fonts = FontBook::bundled_only();
    for (lcd_text, pictures) in [(false, &images), (true, &images), (false, &none)] {
        let light = !pictures.is_empty();
        // an image visual under the buttons: the page's own picture is left out in high contrast
        s["report"]["pages"][0]["visuals"][2]["hidden"] = json!(!light);
        let o = RenderOptions {
            text_dump: true,
            high_contrast: true,
            lcd_text,
            ..opts()
        };
        let img = render_page(&s, 0, pictures, &fonts, &o).unwrap();
        let want = if light { Rgb(0, 0, 0) } else { Rgb::WHITE };
        assert_eq!(img.texts.len(), 2);
        for r in &img.texts {
            assert_eq!(r.color, want, "{} (subpixel text: {lcd_text})", r.text);
        }
    }
}

/// Data bars (conditional formatting): the bars' colours, the axis line in the axis colour, and
/// Show bar only, which leaves the value's text out.
#[test]
fn data_bars_draw_their_axis_and_show_bar_only() {
    let table = |only: bool| {
        json!([{"name": "t", "type": "tableEx", "x": 0, "y": 0, "width": 400, "height": 200,
            "fields": [{"role": "Values", "kind": "measure", "table": "Sales", "name": "Total"}],
            "data": {"status": "ok",
                "columns": [{"name": "Total", "role": "Values", "kind": "measure"}],
                "rows": [[120.0], [-40.0]],
                "cell_styles": [
                    {"r": 0, "c": 0, "bar": {"from": 0.5, "to": 1.0, "color": "#00FF00", "axis": 0.5,
                                             "axis_color": "#0000FF", "only": only}},
                    {"r": 1, "c": 0, "bar": {"from": 0.3, "to": 0.5, "color": "#FF0000", "axis": 0.5,
                                             "axis_color": "#0000FF", "only": only}}]}}])
    };
    let colours = |s: &Value| {
        let img = render(s);
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let has = |r: u8, g: u8, b: u8| {
            pm.pixels()
                .iter()
                .any(|p| (p.red(), p.green(), p.blue()) == (r, g, b))
        };
        (has(0, 255, 0), has(255, 0, 0), has(0, 0, 255))
    };
    let t = |s: &Value| texts(s).into_iter().map(|r| r.text).collect::<Vec<_>>();
    let shown = snap(table(false));
    assert_eq!(
        colours(&shown),
        (true, true, true),
        "positive, negative bars and the axis"
    );
    assert!(t(&shown).iter().any(|x| x == "120"), "{:?}", t(&shown));
    let only = snap(table(true));
    assert_eq!(colours(&only), (true, true, true));
    assert!(
        !t(&only).iter().any(|x| x == "120" || x == "-40"),
        "{:?}",
        t(&only)
    );
    // without an axis colour no axis is drawn
    let mut plain = snap(table(false));
    plain["report"]["pages"][0]["visuals"][0]["data"]["cell_styles"][0]["bar"]["axis_color"] = Value::Null;
    plain["report"]["pages"][0]["visuals"][0]["data"]["cell_styles"][1]["bar"]["axis_color"] = Value::Null;
    assert_eq!(colours(&plain), (true, true, false));
}

/// The colour at report pixel (x, y) of `s` drawn with the pointer at `pointer`.
fn pixel_with(s: &Value, pointer: Option<states::Pointer>, x: f32, y: f32) -> (u8, u8, u8) {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions { pointer, ..opts() };
    let img = render_page(s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let p = pm.pixel((x * img.scale) as u32, (y * img.scale) as u32).unwrap();
    (p.red(), p.green(), p.blue())
}

fn over(visual: &str, item: Option<&str>, press: bool) -> Option<states::Pointer> {
    Some(states::Pointer {
        visual: visual.into(),
        item: item.map(str::to_string),
        press,
    })
}

/// A button is drawn in its hover and press states under the pointer, its default state
/// elsewhere (Microsoft Learn, "Create buttons in Power BI reports": Default, On hover, On press,
/// Disabled); a shape's press state too.
#[test]
fn buttons_and_shapes_draw_the_state_under_the_pointer() {
    let s = snap(json!([
        {"name": "bt", "type": "actionButton", "x": 10, "y": 10, "width": 100, "height": 40,
         "button": {"fill": "#102030", "show_fill": true, "states": {
            "hover": {"fill": "#405060"}, "press": {"fill": "#708090"}}},
         "interaction": {"button": {"kind": "PageNavigation", "page": "p2", "enabled": true}}},
        {"name": "sh", "type": "shape", "x": 200, "y": 10, "width": 100, "height": 60,
         "shape": {"fill": "#00AA00", "show_line": false, "states": {"press": {"fill": "#AA0000"}}}}
    ]));
    assert_eq!(pixel_with(&s, None, 20.0, 20.0), (0x10, 0x20, 0x30));
    assert_eq!(
        pixel_with(&s, over("bt", None, false), 20.0, 20.0),
        (0x40, 0x50, 0x60)
    );
    assert_eq!(
        pixel_with(&s, over("bt", None, true), 20.0, 20.0),
        (0x70, 0x80, 0x90)
    );
    // the pointer over another visual leaves the button alone
    assert_eq!(
        pixel_with(&s, over("sh", None, false), 20.0, 20.0),
        (0x10, 0x20, 0x30)
    );
    assert_eq!(
        pixel_with(&s, over("sh", None, false), 250.0, 40.0),
        (0x00, 0xAA, 0x00),
        "no hover look"
    );
    assert_eq!(
        pixel_with(&s, over("sh", None, true), 250.0, 40.0),
        (0xAA, 0x00, 0x00)
    );
}

/// A disabled button (a drillthrough button without a selection) is drawn in its disabled state,
/// or dimmed when it sets none, takes no click and shows its disabled tooltip.
#[test]
fn disabled_buttons_take_no_click_and_show_their_tooltip() {
    let s = snap(json!([
        {"name": "own", "type": "actionButton", "x": 10, "y": 10, "width": 100, "height": 40,
         "button": {"fill": "#102030", "show_fill": true, "states": {"disabled": {"fill": "#C8C8C8"}}},
         "interaction": {"button": {"kind": "Drillthrough", "page": "p2", "enabled": false, "tooltip": "Pick a region"}}},
        {"name": "dim", "type": "actionButton", "x": 200, "y": 10, "width": 100, "height": 40,
         "button": {"fill": "#000000", "show_fill": true},
         "interaction": {"button": {"kind": "Drillthrough", "page": "p2", "enabled": false}}},
        {"name": "on", "type": "actionButton", "x": 400, "y": 10, "width": 100, "height": 40,
         "button": {"fill": "#000000", "show_fill": true},
         "interaction": {"button": {"kind": "Drillthrough", "page": "p2", "enabled": true, "tooltip": "Go"}}}
    ]));
    assert_eq!(
        pixel_with(&s, None, 20.0, 20.0),
        (0xC8, 0xC8, 0xC8),
        "its disabled look"
    );
    let dim = pixel_with(&s, None, 210.0, 20.0);
    assert!(dim.0 > 0x60 && dim.0 == dim.1, "dimmed: {dim:?}");
    assert_eq!(pixel_with(&s, None, 410.0, 20.0), (0, 0, 0));
    let img = render_hits(&s);
    assert!(
        action_at(&img, 20.0, 20.0, false).is_none(),
        "a disabled button takes no click"
    );
    let tip = hits::hit_at(&img.hits, 20.0, 20.0)
        .map(|h| h.tip.clone())
        .unwrap();
    assert_eq!(tip, vec![(String::new(), "Pick a region".to_string())]);
    assert!(action_at(&img, 210.0, 20.0, false).is_none());
    assert_eq!(action_at(&img, 410.0, 20.0, false).unwrap()["action"], "button");
}

/// A conditional (fx) destination: the click sends the destination the snapshot evaluated.
#[test]
fn conditional_destinations_are_sent_with_the_click() {
    let s = snap(json!([
        {"name": "go", "type": "actionButton", "x": 10, "y": 10, "width": 100, "height": 40,
         "button": {"text": "Go"},
         "interaction": {"button": {"kind": "PageNavigation", "page": "p2", "conditional": true,
                                    "destination": "p2", "enabled": true}}}
    ]));
    let img = render_hits(&s);
    assert_eq!(
        action_at(&img, 20.0, 20.0, false).unwrap(),
        json!({"action": "button", "page": "p1", "visual": "go", "destination": "p2"})
    );
}

/// A navigator button under the pointer takes the hover (then press) state over the selected
/// one; the others keep theirs.
#[test]
fn navigator_buttons_draw_hover_and_press() {
    let s = navigators(json!([
        {"name": "nav", "type": "bookmarkNavigator", "x": 0, "y": 0, "width": 600, "height": 60,
         "navigator": {"padding": 0, "styles": {
            "default": {"fill": "#102030", "show_accent": false},
            "selected": {"fill": "#C04000", "show_accent": false},
            "hover": {"fill": "#00C000"}, "press": {"fill": "#0000C0"}}}}
    ]));
    // b1 at the left, b2 (selected) in the middle (pixels away from the centred text)
    assert_eq!(pixel_with(&s, None, 10.0, 30.0), (0x10, 0x20, 0x30));
    assert_eq!(
        pixel_with(&s, over("nav", Some("b1"), false), 10.0, 30.0),
        (0x00, 0xC0, 0x00)
    );
    assert_eq!(
        pixel_with(&s, over("nav", Some("b1"), true), 10.0, 30.0),
        (0x00, 0x00, 0xC0)
    );
    assert_eq!(
        pixel_with(&s, over("nav", Some("b1"), false), 215.0, 12.0),
        (0xC0, 0x40, 0x00)
    );
    assert_eq!(
        pixel_with(&s, over("nav", Some("b2"), false), 215.0, 12.0),
        (0x00, 0xC0, 0x00)
    );
    // the navigator's buttons name themselves in their hits (the visual's own hit names none)
    let img = render_hits(&s);
    let items: Vec<String> = img
        .hits
        .iter()
        .filter(|h| h.visual == "nav")
        .filter_map(|h| h.item.clone())
        .collect();
    assert_eq!(items, vec!["b1", "b2", "b3"]);
}

/// Allow deselection: a click on the selected button launches the deselection bookmark (or,
/// without one, deselects); Hide deselection bookmark leaves it out of the navigator.
#[test]
fn bookmark_navigators_allow_deselection() {
    let s = navigators(json!([
        {"name": "launch", "type": "bookmarkNavigator", "x": 0, "y": 0, "width": 600, "height": 40,
         "navigator": {"allow_deselection": true, "deselection_bookmark": "b3", "hide_deselection_bookmark": true}},
        {"name": "plain", "type": "bookmarkNavigator", "x": 0, "y": 100, "width": 600, "height": 40,
         "navigator": {"allow_deselection": true}},
        {"name": "off", "type": "bookmarkNavigator", "x": 0, "y": 200, "width": 600, "height": 40}
    ]));
    let img = render_hits(&s);
    let launch = sent(&img, "launch");
    let names: Vec<&Value> = launch.iter().map(|(a, _)| &a["bookmark"]).collect();
    assert_eq!(
        names,
        vec!["b1", "b3"],
        "b2 (selected) launches b3, b3 hidden: {launch:?}"
    );
    assert_eq!(launch.len(), 2);
    let plain = sent(&img, "plain");
    assert_eq!(
        plain[1].0,
        json!({"action": "bookmark_deselect", "page": "p1", "visual": "plain"})
    );
    assert_eq!(plain[0].0["bookmark"], "b1");
    let off = sent(&img, "off");
    assert_eq!(
        off[1].0["bookmark"], "b2",
        "without Allow deselection the selected one applies again"
    );
}

/// A shape's text is drawn in it, aligned and coloured as it says.
#[test]
fn shapes_draw_their_text() {
    let s = snap(json!([
        {"name": "sh", "type": "shape", "x": 10, "y": 10, "width": 200, "height": 80,
         "shape": {"tile": "rectangle", "text": {"text": "Hello\nWorld", "font_color": "#FF0000", "font_size": 12, "bold": true}}},
        {"name": "off", "type": "shape", "x": 300, "y": 10, "width": 200, "height": 80,
         "shape": {"text": {"text": "Hidden", "show_text": false}}}
    ]));
    let runs = texts(&s);
    let hello = runs.iter().find(|r| r.text == "Hello").expect("Hello drawn");
    assert_eq!(hello.color, Rgb(255, 0, 0));
    assert_eq!(hello.weight, 700);
    let world = runs.iter().find(|r| r.text == "World").expect("World drawn");
    assert!(world.y > hello.y, "two lines");
    assert!(!runs.iter().any(|r| r.text == "Hidden"));
}

/// G54: the whole-visual colours the producer evaluated (`data.visual_styles`) colour a chart's
/// axis labels and titles and its legend, a gauge's callout and a KPI's value, goal and distance.
#[test]
fn whole_visual_conditional_colours_are_drawn() {
    let rgb = |h: u32| canvas::Rgb((h >> 16) as u8, (h >> 8) as u8, h as u8);
    let mut chart = json!({"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0,
        "width": 600, "height": 340,
        "format": {"x_axis": {"title": true}, "y_axis": {"title": true}},
        "data": data(
            json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                   {"name": "Kind", "role": "Series", "kind": "column", "data_type": "string"},
                   {"name": "Total", "role": "Y", "kind": "measure"}]),
            json!([["North", "Bikes", 120.0], ["North", "Cars", 30.0], ["South", "Bikes", 80.0]]))});
    let plain = texts(&snap(json!([chart.clone()])));
    let run = |runs: &[canvas::TextRun], t: &str| runs.iter().find(|r| r.text == t).map(|r| r.color);
    assert_ne!(run(&plain, "North"), Some(rgb(0x00AA00)));
    chart["data"]["visual_styles"] = json!({"category_axis_color": "#00AA00",
        "category_title_color": "#0000AA", "value_axis_color": "#AA0000",
        "value_title_color": "#AA00AA", "legend_color": "#00AAAA"});
    let runs = texts(&snap(json!([chart])));
    assert_eq!(run(&runs, "North"), Some(rgb(0x00AA00)));
    assert_eq!(run(&runs, "Region"), Some(rgb(0x0000AA)));
    assert_eq!(run(&runs, "Total"), Some(rgb(0xAA00AA)));
    assert_eq!(run(&runs, "Bikes"), Some(rgb(0x00AAAA)));
    let tick = runs
        .iter()
        .find(|r| r.text == "100")
        .expect("a value tick is drawn");
    assert_eq!(tick.color, rgb(0xAA0000));
    // a gauge's callout value
    let gauge = json!({"name": "g", "type": "gauge", "x": 0, "y": 0, "width": 400, "height": 300,
        "data": {"status": "ok", "visual_styles": {"callout_color": "#123456"},
                 "columns": [{"name": "Total", "role": "Y", "kind": "measure"}], "rows": [[50.0]]}});
    let runs = texts(&snap(json!([gauge])));
    assert_eq!(
        run(&runs, "50"),
        Some(rgb(0x123456)),
        "{:?}",
        runs.iter().map(|r| &r.text).collect::<Vec<_>>()
    );
    // a KPI's value (the good status), goal and distance
    let kpi = json!({"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 500, "height": 300,
        "data": {"status": "ok",
                 "visual_styles": {"good_color": "#123456", "goal_color": "#AA0000", "distance_color": "#00AA00"},
                 "columns": [{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
                             {"name": "Total", "role": "Indicator", "kind": "measure"},
                             {"name": "Target", "role": "Goal", "kind": "measure"}],
                 "rows": [["Jan", 5.0, 4.0], ["Feb", 8.0, 4.0]]}});
    let runs = texts(&snap(json!([kpi])));
    let names: Vec<&String> = runs.iter().map(|r| &r.text).collect();
    assert_eq!(run(&runs, "8"), Some(rgb(0x123456)), "{names:?}");
    let goal = runs
        .iter()
        .find(|r| r.text.starts_with("Goal"))
        .expect("the goal is drawn");
    assert_eq!(goal.color, rgb(0xAA0000), "{names:?}");
    let dist = runs
        .iter()
        .find(|r| r.text.starts_with("(+"))
        .expect("the distance is drawn");
    assert_eq!(dist.color, rgb(0x00AA00), "{names:?}");
}

/// The KPI's indicator at its goal takes the Colour coding's Neutral colour (`status.neutralColor`
/// in the snapshot's `format.kpi`, or its fx); above the goal it keeps the Good colour.
#[test]
fn the_kpi_at_its_goal_is_drawn_in_the_neutral_colour() {
    let rgb = |h: u32| canvas::Rgb((h >> 16) as u8, (h >> 8) as u8, h as u8);
    let kpi = |last: f64, format: Value, styles: Value| {
        json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 500, "height": 300,
            "format": format,
            "data": {"status": "ok", "visual_styles": styles,
                     "columns": [{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
                                 {"name": "Total", "role": "Indicator", "kind": "measure"},
                                 {"name": "Target", "role": "Goal", "kind": "measure"}],
                     "rows": [["Jan", 5.0, 4.0], ["Feb", last, 4.0]]}}])
    };
    let value = |s: Value, t: &str| texts(&snap(s)).into_iter().find(|r| r.text == t).map(|r| r.color);
    let format = json!({"kpi": {"good_color": "#123456", "neutral_color": "#AAAA00"}});
    assert_eq!(
        value(kpi(4.0, format.clone(), json!({})), "4"),
        Some(rgb(0xAAAA00))
    );
    // above the goal: Good
    assert_eq!(value(kpi(8.0, format, json!({})), "8"), Some(rgb(0x123456)));
    // the neutral colour's fx (`data.visual_styles`)
    assert_eq!(
        value(kpi(4.0, json!({}), json!({"neutral_color": "#00AAAA"})), "4"),
        Some(rgb(0x00AAAA))
    );
}

/// A KPI's value is that of its last step, however many it has: past 1,000 it was the 1,000th's.
#[test]
fn a_kpi_of_many_steps_shows_the_last() {
    let steps: Vec<Value> = (0..1_500).map(|i| json!([i, 10_000 + i])).collect();
    let kpi = json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 500, "height": 300,
        "format": {"kpi": {"display_units": 1}},
        "data": data(json!([{"name": "Step", "role": "TrendLine", "kind": "column", "data_type": "int64"},
                            {"name": "Total", "role": "Indicator", "kind": "measure", "format_string": "0"}]),
                     json!(steps))}]);
    let shown: Vec<String> = texts(&snap(kpi)).into_iter().map(|r| r.text).collect();
    assert!(shown.iter().any(|t| t == "11499"), "{shown:?}");
}

/// A KPI whose direction is *Low is good* is good under its goal and bad over it (it was read as *High
/// is good*).
#[test]
fn a_kpi_of_which_low_is_good_is_good_under_its_goal() {
    let kpi = |last: f64| {
        json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 500, "height": 300,
            "format": {"kpi": {"good_color": "#00AA00", "bad_color": "#AA0000", "low_is_good": true}},
            "data": data(json!([{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Indicator", "kind": "measure"},
                                {"name": "Target", "role": "Goal", "kind": "measure"}]),
                         json!([["Jan", 5.0, 4.0], ["Feb", last, 4.0]]))}])
    };
    let value = |last: f64, t: &str| {
        let shown = texts(&snap(kpi(last)));
        shown.into_iter().find(|r| r.text == t).map(|r| r.color)
    };
    let (good, bad) = (canvas::Rgb(0, 0xAA, 0), canvas::Rgb(0xAA, 0, 0));
    assert_eq!(value(3.0, "3"), Some(good), "under");
    assert_eq!(value(4.0, "4"), Some(good), "at its goal");
    assert_eq!(value(8.0, "8"), Some(bad), "over");
}

#[test]
fn the_classic_card_applies_its_display_units_and_decimals() {
    // `labels.labelDisplayUnits` / `labelPrecision` of Power BI's classic card: auto keeps the
    // abbreviated value, set units scale it, decimals apply to the shown value
    let card = |format: Value| {
        json!([{"name": "c", "type": "card", "x": 0, "y": 0, "width": 300, "height": 150, "format": format,
            "data": data(json!([{"name": "Revenue", "role": "Values", "kind": "measure"}]), json!([[1_234_567.0]]))}])
    };
    let shown =
        |format: Value| -> Vec<String> { texts(&snap(card(format))).into_iter().map(|r| r.text).collect() };
    let auto = shown(json!({}));
    let cases = [
        (
            json!({"labels": {"display_units": 1e3, "precision": 0}}),
            "1,235K",
        ),
        (
            json!({"labels": {"display_units": 1e6, "precision": 3}}),
            "1.235M",
        ),
        (
            json!({"labels": {"display_units": 1e9, "precision": 3}}),
            "0.001bn",
        ),
        (
            json!({"labels": {"display_units": 1, "precision": 1}}),
            "1,234,567.0",
        ),
        (json!({"labels": {"precision": 1}}), "1.2M"),
    ];
    for (format, want) in cases {
        let got = shown(format.clone());
        assert!(got.iter().any(|t| t == want), "{format}: {got:?}");
        assert_ne!(got, auto, "{format} changed nothing");
    }
    // auto (0) is the default
    assert_eq!(shown(json!({"labels": {"display_units": 0}})), auto);
}

/// The author's grid (the app's View › Gridlines) is drawn over the page and under the visuals:
/// its dots show on the empty page, not over an opaque visual; without the option, no dots.
#[test]
fn the_grid_is_drawn_under_the_visuals() {
    let s = snap(json!([
        {"name": "bt", "type": "actionButton", "x": 330, "y": 10, "width": 120, "height": 40,
         "button": {"text": "", "fill": "#E6E6E6", "show_fill": true}}
    ]));
    let fonts = FontBook::bundled_only();
    let none = HashMap::<String, Vec<u8>>::new();
    let plain_opts = RenderOptions { raw: true, ..opts() };
    let grid_opts = RenderOptions {
        grid: Some(crate::GridDots {
            step: (8.0, 8.0),
            dot: 2.0,
            rgba: [255, 0, 0, 255],
        }),
        ..plain_opts.clone()
    };
    let plain = render_page(&s, 0, &none, &fonts, &plain_opts).unwrap();
    let grid = render_page(&s, 0, &none, &fonts, &grid_opts).unwrap();
    let px = |img: &PageImage, x: u32, y: u32| {
        let i = ((y * img.width + x) * 4) as usize;
        (img.rgba[i], img.rgba[i + 1], img.rgba[i + 2])
    };
    let red = (255, 0, 0);
    // a grid point of the empty page
    assert_eq!(px(&grid, 200, 304), red);
    assert_ne!(px(&plain, 200, 304), red);
    // a grid point under the button: the button's fill, as without the grid
    assert_ne!(px(&grid, 336, 24), red);
    assert_eq!(px(&grid, 336, 24), px(&plain, 336, 24));
}

/// The colour at report pixel (x, y) of `s` drawn with the pointer at `pointer` and the image
/// `assets`.
fn pixel_assets(
    s: &Value,
    assets: &HashMap<String, Vec<u8>>,
    pointer: Option<states::Pointer>,
    x: f32,
    y: f32,
) -> (u8, u8, u8) {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions { pointer, ..opts() };
    let img = render_page(s, 0, assets, &fonts, &o).unwrap();
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let p = pm.pixel((x * img.scale) as u32, (y * img.scale) as u32).unwrap();
    (p.red(), p.green(), p.blue())
}

fn sum((r, g, b): (u8, u8, u8)) -> u16 {
    u16::from(r) + u16::from(g) + u16::from(b)
}

/// An action button's shadow and glow follow its state (Format › Style › Shape shadow, Shape
/// glow, with Apply settings to: State): the hover state's shadow falls outside the button only
/// under the pointer, the press state's glow only when pressed, the disabled state's shadow only
/// while the button is disabled; its tile shape (Format › Shape) outlines the fill.
#[test]
fn action_buttons_draw_their_state_shadow_glow_and_shape() {
    let s = snap(json!([
        {"name": "bt", "type": "actionButton", "x": 100, "y": 100, "width": 100, "height": 40,
         "button": {"fill": "#102030", "show_fill": true, "states": {
            "hover": {"show_shadow": true, "shadow": "#000000", "shadow_angle": 0,
                      "shadow_distance": 8, "shadow_transparency": 0},
            "press": {"show_glow": true, "glow": "#FF0000", "glow_transparency": 0, "glow_blur": 6}}},
         "interaction": {"button": {"kind": "PageNavigation", "page": "p2", "enabled": true}}},
        {"name": "off", "type": "actionButton", "x": 300, "y": 100, "width": 100, "height": 40,
         "button": {"fill": "#102030", "show_fill": true, "states": {
            "disabled": {"show_shadow": true, "shadow": "#000000", "shadow_angle": 90,
                         "shadow_distance": 8, "shadow_transparency": 0}}},
         "interaction": {"button": {"kind": "Drillthrough", "page": "p2", "enabled": false}}},
        {"name": "pill", "type": "actionButton", "x": 100, "y": 250, "width": 100, "height": 40,
         "button": {"fill": "#102030", "show_fill": true, "shape": {"tile": "pill"}}}
    ]));
    let none: HashMap<String, Vec<u8>> = HashMap::new();
    let px = |p: Option<states::Pointer>, x: f32, y: f32| pixel_assets(&s, &none, p, x, y);
    // right of the button, inside the shadow's reach
    let background = px(None, 203.0, 120.0);
    assert!(
        sum(px(over("bt", None, false), 203.0, 120.0)) < sum(background),
        "the hover shadow darkens the page right of the button"
    );
    // above the button, past the hover shadow's blur: the press glow
    let above = px(None, 150.0, 96.0);
    assert_eq!(
        px(over("bt", None, false), 150.0, 96.0),
        above,
        "no glow on hover"
    );
    let glow = px(over("bt", None, true), 150.0, 96.0);
    assert!(
        glow.0 > glow.1 && glow.0 > glow.2 && glow != above,
        "a red glow: {glow:?}"
    );
    // the disabled button's shadow below it
    assert!(
        sum(px(None, 350.0, 143.0)) < sum(px(None, 350.0, 160.0)),
        "the disabled state's shadow"
    );
    // a pill leaves its corners to the page and fills its middle
    assert_eq!(px(None, 150.0, 270.0), (0x10, 0x20, 0x30));
    assert_ne!(px(None, 101.0, 251.0), (0x10, 0x20, 0x30), "the pill's corner");
}

/// An action button draws the fill image and the custom icon of its state (Format › Style ›
/// Fill › Image, Icon › Custom): the hover state's image under the pointer, the default state's
/// elsewhere, the disabled state's while disabled.
#[test]
fn action_buttons_draw_their_state_fill_image_and_custom_icon() {
    let png = |r: u8, g: u8, b: u8| {
        let mut pm = tiny_skia::Pixmap::new(8, 8).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(r, g, b, 255));
        pm.encode_png().unwrap()
    };
    let (red, green, blue) = (
        "00000000000000000000000000000001",
        "00000000000000000000000000000002",
        "00000000000000000000000000000003",
    );
    let assets: HashMap<String, Vec<u8>> = [
        (red.to_string(), png(220, 0, 0)),
        (green.to_string(), png(0, 200, 0)),
        (blue.to_string(), png(0, 0, 230)),
    ]
    .into();
    let image = |id: &str| json!({"id": id, "mime": "image/png", "width": 8, "height": 8, "fit": "fit"});
    let s = snap(json!([
        {"name": "bt", "type": "actionButton", "x": 100, "y": 100, "width": 100, "height": 40,
         "button": {"fill": "#102030", "show_fill": true, "fill_image": image(red),
            "states": {"hover": {"fill_image": image(green)},
                       "press": {"icon": "custom", "icon_image": image(blue), "text": "Go"}}},
         "interaction": {"button": {"kind": "PageNavigation", "page": "p2", "enabled": true}}},
        {"name": "off", "type": "actionButton", "x": 300, "y": 100, "width": 100, "height": 40,
         "button": {"fill": "#102030", "show_fill": true,
            "states": {"disabled": {"fill_image": image(blue)}}},
         "interaction": {"button": {"kind": "Drillthrough", "page": "p2", "enabled": false}}}
    ]));
    let px = |p: Option<states::Pointer>, x: f32, y: f32| pixel_assets(&s, &assets, p, x, y);
    assert_eq!(px(None, 105.0, 105.0), (220, 0, 0), "the default fill image");
    assert_eq!(
        px(over("bt", None, false), 105.0, 105.0),
        (0, 200, 0),
        "the hover one"
    );
    // pressed: the default image stays, the custom icon is drawn left of the text
    assert_eq!(px(over("bt", None, true), 105.0, 105.0), (220, 0, 0));
    let found_blue = (100..200).any(|x| px(over("bt", None, true), x as f32, 120.0) == (0, 0, 230));
    assert!(found_blue, "the custom icon of the press state");
    assert!(!(100..200).any(|x| px(None, x as f32, 120.0) == (0, 0, 230)));
    assert_eq!(px(None, 305.0, 105.0), (0, 0, 230), "the disabled state's image");
}

/// The select actions a visual's hits send, in drawing order.
fn selects(img: &PageImage, visual: &str) -> Vec<(hits::Hit, Value)> {
    img.hits
        .iter()
        .filter(|h| h.visual == visual)
        .filter_map(|h| {
            let a = h.action_for(false)?;
            (a["action"] == "select" && a["point"].is_array()).then(|| (h.clone(), a))
        })
        .collect()
}

/// The summed RGB of the pixel at the centre of a hit (lower: more ink).
fn lum_at(img: &PageImage, h: &hits::Hit) -> u32 {
    let (x, y, w, hh) = h.shape.bounds();
    let (x, y) = ((x + w / 2.0).round() as u32, (y + hh / 2.0).round() as u32);
    let i = ((y * img.width + x) * 4) as usize;
    img.rgba[i..i + 3].iter().map(|c| u32::from(*c)).sum()
}

#[test]
fn small_multiple_panels_select_and_highlight_their_own_points() {
    // G29: Region by Year panels; a panel's column is the point (Region, Year), the panel's
    // value added to the data columns the panel drops
    let d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Year", "role": "SmallMultiples", "kind": "column", "data_type": "int64"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([
            ["North", 2024, 100.0],
            ["South", 2024, 80.0],
            ["North", 2025, 90.0],
            ["South", 2025, 70.0]
        ]),
    );
    let mut src = vis("sm", "clusteredColumnChart", 10.0, 600.0, d.clone());
    src["format"] = json!({"small_multiples": {"column": 1}});
    let img = render_hits(&snap(json!([src.clone()])));
    let points: Vec<Value> = selects(&img, "sm")
        .into_iter()
        .map(|(_, a)| a["point"].clone())
        .collect();
    assert_eq!(points.len(), 4, "{points:?}");
    for want in [
        json!([{"c": 0, "v": "North"}, {"c": 1, "v": 2024}]),
        json!([{"c": 0, "v": "South"}, {"c": 1, "v": 2025}]),
    ] {
        assert!(points.contains(&want), "{want} not in {points:?}");
    }
    // the selected (North, 2024) column stays opaque, North of 2025 fades
    src["interaction"] =
        json!({"selected": {"points": [[{"c": 0, "v": "North"}, {"c": 1, "v": 2024}]], "rows": [0]}});
    let img = render_hits(&snap(json!([src])));
    let marks = selects(&img, "sm");
    let at = |region: &str, year: i64| {
        marks
            .iter()
            .find(|(_, a)| a["point"] == json!([{"c": 0, "v": region}, {"c": 1, "v": year}]))
            .map(|(h, _)| lum_at(&img, h))
            .unwrap()
    };
    assert!(at("North", 2024) < at("North", 2025));
    // highlighted by another visual: each panel draws its own rows' highlighted part
    let mut target = vis("hl", "clusteredColumnChart", 10.0, 600.0, d);
    target["format"] = json!({"small_multiples": {"column": 1}});
    target["interaction"] = json!({"filtered_by": "x", "mode": "highlight"});
    target["data"]["highlights"] = json!([
        [null, null, 100.0],
        [null, null, null],
        [null, null, null],
        [null, null, 70.0]
    ]);
    let img = render_hits(&snap(json!([target])));
    let marks = selects(&img, "hl");
    let lum = |region: &str, year: i64| {
        marks
            .iter()
            .find(|(_, a)| a["point"] == json!([{"c": 0, "v": region}, {"c": 1, "v": year}]))
            .map(|(h, _)| lum_at(&img, h))
            .unwrap()
    };
    // a fully highlighted column is drawn opaque, one with nothing highlighted only faded
    assert!(lum("North", 2024) < lum("North", 2025));
    assert!(lum("South", 2025) < lum("South", 2024));
}

#[test]
fn scatter_waterfall_and_matrix_points_select_and_fade() {
    // G29: a scatter's point is its row's details (not X and Y), a waterfall's step its category
    // (the total is no point), a matrix value cell its row and column members
    let scatter = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "A", "role": "X", "kind": "measure"}, {"name": "B", "role": "Y", "kind": "measure"}]),
        json!([["a", 1, 2], ["b", 3, 5], ["c", 4, 1]]),
    );
    let matrix = data(
        json!([{"name": "Region", "role": "Rows", "kind": "column", "data_type": "string"},
               {"name": "Year", "role": "Columns", "kind": "column", "data_type": "int64"},
               {"name": "Total", "role": "Values", "kind": "measure"}]),
        json!([
            ["North", 2024, 10.0],
            ["North", 2025, 20.0],
            ["South", 2024, 30.0],
            ["South", 2025, 40.0]
        ]),
    );
    let page = |sel: bool| {
        let mut sc = vis("sc", "scatterChart", 10.0, 200.0, scatter.clone());
        let mut wf = vis("wf", "waterfallChart", 220.0, 200.0, cat_val());
        let mut mx = vis("mx", "pivotTable", 430.0, 200.0, matrix.clone());
        if sel {
            sc["interaction"] = json!({"selected": {"points": [[{"c": 0, "v": "b"}]]}});
            wf["interaction"] = json!({"selected": {"points": [[{"c": 0, "v": "North"}]]}});
            mx["interaction"] =
                json!({"selected": {"points": [[{"c": 0, "v": "South"}, {"c": 1, "v": 2025}]]}});
        }
        snap(json!([sc, wf, mx]))
    };
    let img = render_hits(&page(false));
    let sc: Vec<Value> = selects(&img, "sc")
        .into_iter()
        .map(|(_, a)| a["point"].clone())
        .collect();
    assert_eq!(
        sc,
        vec![
            json!([{"c": 0, "v": "a"}]),
            json!([{"c": 0, "v": "b"}]),
            json!([{"c": 0, "v": "c"}])
        ]
    );
    let wf: Vec<Value> = selects(&img, "wf")
        .into_iter()
        .map(|(_, a)| a["point"].clone())
        .collect();
    assert_eq!(wf.len(), 4, "one point per category, none for the total: {wf:?}");
    assert!(wf.contains(&json!([{"c": 0, "v": "West"}])));
    let mx: Vec<Value> = selects(&img, "mx")
        .into_iter()
        .map(|(_, a)| a["point"].clone())
        .collect();
    for want in [
        json!([{"c": 0, "v": "North"}, {"c": 1, "v": 2024}]),
        json!([{"c": 0, "v": "South"}, {"c": 1, "v": 2025}]),
        // the grand total column: the row's member alone
        json!([{"c": 0, "v": "North"}]),
    ] {
        assert!(mx.contains(&want), "{want} not in {mx:?}");
    }
    // selected: the chosen point keeps its ink, the others fade
    let img = render_hits(&page(true));
    let lum = |visual: &str, point: Value| {
        selects(&img, visual)
            .into_iter()
            .find(|(_, a)| a["point"] == point)
            .map(|(h, _)| lum_at(&img, &h))
            .unwrap()
    };
    assert!(lum("wf", json!([{"c": 0, "v": "North"}])) < lum("wf", json!([{"c": 0, "v": "South"}])));
    assert!(lum("sc", json!([{"c": 0, "v": "b"}])) < lum("sc", json!([{"c": 0, "v": "a"}])));
    // a matrix cell left out of the selection goes under the white veil, the selected one not
    let plain = render_hits(&page(false));
    let cell = |img: &PageImage, point: Value| {
        let (h, _) = selects(img, "mx")
            .into_iter()
            .find(|(_, a)| a["point"] == point)
            .unwrap();
        let (x, y, w, hh) = h.shape.bounds();
        let mut sum = 0u64;
        for py in y.ceil() as u32..(y + hh).floor() as u32 {
            for px in x.ceil() as u32..(x + w).floor() as u32 {
                let i = ((py * img.width + px) * 4) as usize;
                sum += img.rgba[i..i + 3].iter().map(|c| u64::from(*c)).sum::<u64>();
            }
        }
        sum
    };
    let (out, kept) = (
        json!([{"c": 0, "v": "North"}, {"c": 1, "v": 2024}]),
        json!([{"c": 0, "v": "South"}, {"c": 1, "v": 2025}]),
    );
    assert!(cell(&img, out.clone()) > cell(&plain, out));
    assert_eq!(cell(&img, kept.clone()), cell(&plain, kept));
}

/// A waterfall's legend keeps its own band: at the bottom, under the category labels, not over
/// them (the render test report found "Decrease" drawn over "Central").
#[test]
fn a_waterfall_legend_at_the_bottom_stays_under_the_category_labels() {
    for pos in ["Bottom", "Top"] {
        let mut wf = vis("wf", "waterfallChart", 10.0, 400.0, cat_val());
        wf["format"] = json!({"legend": {"show": true, "position": pos}});
        let runs = texts(&snap(json!([wf])));
        let run = |t: &str| {
            runs.iter()
                .find(|r| r.text == t)
                .unwrap_or_else(|| panic!("{t} not drawn: {runs:?}"))
                .clone()
        };
        let legend = run("Increase");
        for cat in ["North", "South", "East", "West"] {
            let c = run(cat);
            let apart = if pos == "Bottom" {
                legend.y + 0.2 * legend.h >= c.y + 0.8 * c.h
            } else {
                legend.y + 0.8 * legend.h <= c.y + 0.2 * c.h
            };
            assert!(apart, "{pos}: {legend:?} and {c:?} overlap");
        }
    }
}

/// A waterfall with a breakdown draws its first category as a column, then steps from each
/// category to the next by the breakdown items' changes, the five largest by size and the rest
/// summed into "Other", in decreasing order of their change, then the next category's column; no
/// total at the end. Each step selects its category and has its own label (Power BI Desktop
/// 2.161.732.0, rendertest.json `fluent2_layout.waterfall_labels`): the item under a change, the
/// category under its column.
#[test]
fn a_waterfall_breakdown_steps_by_the_items_changes() {
    let d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Item", "role": "Breakdown", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([
            ["North", "a", 1.0],
            ["North", "b", 2.0],
            ["North", "c", 3.0],
            ["North", "d", 4.0],
            ["North", "e", 5.0],
            ["North", "f", 6.0],
            ["North", "g", 7.0],
            ["South", "x", 5.0],
            ["South", "y", -2.0],
            ["South", "z", 0.0]
        ]),
    );
    let mut wf = vis("wf", "waterfallChart", 10.0, 600.0, d);
    wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                          {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Item"},
                          {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    let s = snap(json!([wf]));
    let img = render_hits(&s);
    let steps = selects(&img, "wf");
    let item = |h: &hits::Hit| {
        h.tip
            .iter()
            .find(|(k, _)| k == "Item")
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let items: Vec<String> = steps.iter().map(|(h, _)| item(h)).collect();
    // North's column; South's changes from North: g -7, f -6, e -5, x +5, d -4 the largest, the
    // rest (c -3, b -2, y -2, a -1) as Other, largest change first; South's column
    assert_eq!(items, ["", "x", "d", "e", "f", "g", "Other", ""], "{steps:?}");
    let other = steps
        .iter()
        .find(|(h, _)| item(h) == "Other")
        .map(|(h, a)| (h.tip.clone(), a["point"].clone()));
    let (tip, point) = other.unwrap_or_default();
    assert!(tip.contains(&("Total".to_string(), "-8".to_string())), "{tip:?}");
    assert_eq!(point, json!([{"c": 0, "v": "South"}]));
    // each step's height follows its change: Other (-8) is the tallest step, d (-4) the shortest
    let h = |k: usize| steps.get(k).map_or(0.0, |(h, _)| h.shape.bounds().3);
    assert!(h(6) > h(5) && h(5) > h(1) && h(2) < h(1), "{steps:?}");
    // every step's label under its bar: the categories under their columns, the items under
    // their changes; no total
    let runs = texts(&s);
    let row = runs.iter().find(|r| r.text == "North").map_or(0.0, |r| r.y);
    let on_row: Vec<&canvas::TextRun> = runs.iter().filter(|r| (r.y - row).abs() < 1.0).collect();
    let want = ["North", "x", "d", "e", "f", "g", "Other", "South"];
    let got: Vec<&str> = on_row.iter().map(|r| r.text.as_str()).collect();
    assert_eq!(got, want, "{runs:?}");
    for (k, (r, (h, _))) in on_row.iter().zip(&steps).enumerate() {
        let (x, _, w, _) = h.shape.bounds();
        assert!(
            (r.x + r.w / 2.0 - (x + w / 2.0)).abs() < 1.5,
            "label {k} {:?} at {}, its bar at {}",
            r.text,
            r.x + r.w / 2.0,
            x + w / 2.0
        );
    }
}

/// Total by Region with Product as breakdown, from the render test report's data (the
/// generator's `wave_amount`, xtask/src/oracles): the regions in Desktop's order, each with its
/// products' totals.
fn wave_breakdown_rows() -> Value {
    let regions = ["North", "South", "East", "West", "Central"];
    let products = [
        ["Road Bike", "City Bike"],
        ["Jersey", "Gloves"],
        ["Helmet", "Lights"],
    ];
    let r2 = |x: f64| (x * 100.0).round() / 100.0;
    let mut rows = Vec::new();
    for (ri, r) in regions.iter().enumerate() {
        for (ci, ps) in products.iter().enumerate() {
            for (pi, p) in ps.iter().enumerate() {
                let total: f64 = (1..=12)
                    .map(|m| {
                        let (ri, ci, m) = (ri as f64, ci as f64, f64::from(m));
                        let wave = r2(1000.0 * (5.0 - ri) * (1.0 + ci * 0.6)
                            + 300.0 * (m * 0.7 + ri).sin()
                            + 40.0 * m);
                        r2(wave * if pi == 0 { 0.6 } else { 0.4 })
                    })
                    .sum();
                rows.push(json!([r, p, total]));
            }
        }
    }
    // Desktop sorted the regions by name
    rows.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));
    Value::Array(rows)
}

/// A waterfall with a breakdown draws Desktop 2.161.732.0's steps for `maxBreakdowns` unset, 2 and
/// 10 (rendertest.json `fluent2_layout.waterfall_breakdown`): a total-coloured column (T) for
/// each region, between two the products' increases (+) and decreases (-) and the Other step
/// (O, #FDCFB4), in Desktop's order.
#[test]
fn a_waterfall_breakdown_draws_desktops_steps() {
    let (_, th) = fluent2_rec();
    let wb = &fluent2_layout()["waterfall_breakdown"];
    let other = rec_color(&wb["other"]);
    for case in wb["cases"].as_array().unwrap() {
        let d = data(
            json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                   {"name": "Product", "role": "Breakdown", "kind": "column", "data_type": "string"},
                   {"name": "Total", "role": "Y", "kind": "measure"}]),
            wave_breakdown_rows(),
        );
        // wide enough for Desktop to show the 29 steps without a scroll bar
        let mut wf = vis("wf", "waterfallChart", 0.0, 1240.0, d);
        wf["height"] = json!(340);
        wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                              {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Product"},
                              {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
        if let Some(m) = case["max"].as_u64() {
            wf["format"] = json!({"waterfall": {"max_breakdowns": m}});
        }
        let mut s = fluent2_snap(&th, json!([wf]), true);
        s["report"]["pages"][0]["width"] = json!(1280);
        let img = render_hits(&s);
        let steps = selects(&img, "wf");
        // a step's kind from its tip: a region's column names no product
        let tip = |h: &hits::Hit, k: &str| h.tip.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        let kind = |h: &hits::Hit| match tip(h, "Product").as_deref() {
            None => 'T',
            Some("Other") => 'O',
            Some(_) if tip(h, "Total").is_some_and(|v| v.starts_with('-')) => '-',
            Some(_) => '+',
        };
        let seq: String = steps.iter().map(|(h, _)| kind(h)).collect();
        if let Some(want) = case["sequence"].as_str() {
            assert_eq!(seq, want, "max {}", case["max"]);
            assert_eq!(steps.len() as u64, case["bars"].as_u64().unwrap());
            assert!(
                count_color(&render(&s), other) > 50,
                "max {}: the Other step's colour",
                case["max"]
            );
        }
        // the products' order from a region to the next
        for (key, region) in [
            ("order_east_to_north", "North"),
            ("order_north_to_south", "South"),
        ] {
            let Some(want) = case[key].as_array() else {
                continue;
            };
            let order: Vec<Value> = steps
                .iter()
                .filter(|(_, a)| a["point"][0]["v"] == region)
                .filter_map(|(h, _)| tip(h, "Product").map(|v| json!(v)))
                .collect();
            assert_eq!(&order, want, "max {}: {key}", case["max"]);
        }
    }
}

/// A waterfall breakdown's steps take Desktop 2.161.732.0's bands on the eleven recorded plots
/// (rendertest.json `fluent2_layout.waterfall_labels`): every step while they fit
/// `⌊plot / 20 − 0.6⌋`, else that many at Desktop's step, 10 px bars and a scroll bar.
#[test]
fn waterfall_breakdown_steps_take_desktops_bands() {
    let wl = &fluent2_layout()["waterfall_labels"];
    let min = wl["min_category"].as_f64().unwrap() as f32;
    for case in wl["cases"].as_array().unwrap() {
        let f = |k: &str| case[k].as_f64().unwrap() as f32;
        let total = case["steps"].as_u64().unwrap() as usize;
        let b = axes::Bands::stepped(total, f("plot"), 0.5, min, true);
        let key = &case["key"];
        assert_eq!(b.n as u64, case["shown"].as_u64().unwrap(), "{key}: steps shown");
        assert_eq!(b.scrolls(), case["shown"] != case["steps"], "{key}: scroll bar");
        assert!(
            (b.step - f("step")).abs() < 0.1,
            "{key}: step {} for {}",
            b.step,
            f("step")
        );
        assert!(
            (b.bar - f("bar")).abs() < 0.1,
            "{key}: bar {} for {}",
            b.bar,
            f("bar")
        );
        // the first bar 0.4 step into the plot
        assert!(
            (b.x(0) - 0.4 * f("step")).abs() < 0.1,
            "{key}: first bar at {}",
            b.x(0)
        );
    }
}

/// A waterfall breakdown's labels lie flat when they fit their steps, turn 35° when every step
/// fits the plot and 90° over a scroll bar when not, as Power BI Desktop 2.161.732.0 drew Total
/// by Region and Category at 1,240 px, by Category and Region at 600 px and by Region and
/// Product at 400 px (rendertest.json `fluent2_layout.waterfall_labels`); the value axis leaves
/// zero out when every step is above it.
#[test]
fn a_waterfall_breakdown_turns_its_labels_as_desktop() {
    let (_, th) = fluent2_rec();
    // the products' totals, summed by category when the breakdown is Category
    let rows = wave_breakdown_rows();
    let cat_of = |p: &str| match p {
        "Road Bike" | "City Bike" => "Bikes",
        "Jersey" | "Gloves" => "Clothing",
        _ => "Accessories",
    };
    let mut by_cat: Vec<(String, String, f64)> = Vec::new();
    for r in rows.as_array().unwrap() {
        let (region, c) = (r[0].as_str().unwrap(), cat_of(r[1].as_str().unwrap()));
        let x = r[2].as_f64().unwrap();
        match by_cat.iter_mut().find(|e| e.0 == region && e.1 == c) {
            Some(e) => e.2 += x,
            None => by_cat.push((region.into(), c.into(), x)),
        }
    }
    let draw = |cat: &str, bd: &str, width: f64| {
        let flip = cat == "Category";
        let rows: Vec<Value> = if bd == "Product" {
            rows.as_array().unwrap().clone()
        } else {
            by_cat
                .iter()
                .map(|(r, c, x)| if flip { json!([c, r, x]) } else { json!([r, c, x]) })
                .collect()
        };
        let mut rows = rows;
        rows.sort_by(|a, b| a[0].as_str().cmp(&b[0].as_str()));
        let d = data(
            json!([{"name": cat, "role": "Category", "kind": "column", "data_type": "string"},
                   {"name": bd, "role": "Breakdown", "kind": "column", "data_type": "string"},
                   {"name": "Total", "role": "Y", "kind": "measure"}]),
            Value::Array(rows),
        );
        let mut wf = vis("wf", "waterfallChart", 0.0, width, d);
        wf["height"] = json!(330);
        wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": cat},
                              {"role": "Breakdown", "kind": "column", "table": "Sales", "name": bd},
                              {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
        let mut s = fluent2_snap(&th, json!([wf]), true);
        s["report"]["pages"][0]["width"] = json!(1280);
        let bars = selects(&render_hits(&s), "wf").len();
        (texts(&s), bars)
    };
    let items = [
        "Bikes",
        "Clothing",
        "Accessories",
        "Road Bike",
        "City Bike",
        "Jersey",
        "Gloves",
        "Helmet",
        "Lights",
        "Other",
    ];
    // the legend's flat "Other" is not a step's label (these flat cases have no Other step)
    let labels = |runs: &[canvas::TextRun]| -> Vec<(String, f32)> {
        runs.iter()
            .filter(|r| !(r.text == "Other" && r.rotate == 0.0))
            .filter(|r| {
                items.contains(&r.text.as_str())
                    || ["North", "East", "West", "Central", "South"].contains(&r.text.as_str())
            })
            .map(|r| (r.text.clone(), r.rotate))
            .collect()
    };
    // 17 steps on a wide plot: every label flat, one per step
    let (runs, bars) = draw("Region", "Category", 1240.0);
    let l = labels(&runs);
    assert_eq!(bars, 17);
    assert_eq!(l.len(), 17, "{l:?}");
    assert!(l.iter().all(|(_, r)| *r == 0.0), "{l:?}");
    // 13 steps on 600 px: every step shown, the labels turned 35°
    let (runs, bars) = draw("Category", "Region", 600.0);
    let l = labels(&runs);
    assert_eq!(bars, 13);
    assert_eq!(l.len(), 13, "{l:?}");
    assert!(l.iter().all(|(_, r)| (*r + 35.0).abs() < 0.1), "{l:?}");
    // 29 steps on 400 px: the first ones shown, turned 90°, over a scroll bar
    let (runs, bars) = draw("Region", "Product", 400.0);
    let l = labels(&runs);
    assert!(bars < 29 && bars > 10, "{bars} steps shown");
    assert_eq!(l.len(), bars, "{l:?}");
    assert!(l.iter().all(|(_, r)| (*r + 90.0).abs() < 0.1), "{l:?}");
    // the value axis spans the steps, not zero: steps between 197 and 205 draw no "0" tick, and
    // the columns are cut at the plot's bottom
    let d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Item", "role": "Breakdown", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([
            ["A", "x", 100.0],
            ["A", "y", 100.0],
            ["B", "x", 105.0],
            ["B", "y", 97.0]
        ]),
    );
    let mut wf = vis("wf", "waterfallChart", 0.0, 400.0, d);
    wf["height"] = json!(330);
    wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                          {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Item"},
                          {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    let s = fluent2_snap(&th, json!([wf]), true);
    let runs = texts(&s);
    let ticks: Vec<&str> = runs
        .iter()
        .filter(|r| r.text.chars().all(|c| c.is_ascii_digit() || c == ','))
        .map(|r| r.text.as_str())
        .collect();
    assert!(!ticks.is_empty() && !ticks.contains(&"0"), "{ticks:?}");
}

/// A waterfall breakdown with 35° labels moves its plot right when its first label does not fit,
/// to 45 px past the plot box's left edge unless its value axis takes more, and cuts that label to the room
/// left of its bar, as Power BI Desktop 2.161.732.0 drew 24 waterfalls 480 to 720 px wide
/// (rendertest.json `fluent2_layout.waterfall_labels.first_turned`). The labels are measured in
/// BIcraft's own font, so the test reads the room Desktop's rule gives, not Desktop's texts.
#[test]
fn a_waterfall_moves_its_plot_for_its_first_turned_label() {
    let (_, th) = fluent2_rec();
    let ft = &fluent2_layout()["waterfall_labels"]["first_turned"];
    let regions: Vec<&str> = ft["regions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let cats: Vec<&str> = ft["categories"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    // the plot box starts this far into the visual (its padding)
    let pad = 16.23f32;
    let cos = 35f32.to_radians().cos();
    let (mut differ, mut shifted) = (Vec::new(), 0);
    for case in ft["cases"].as_array().unwrap() {
        let key = &case["key"];
        let f = |k: &str| case[k].as_f64().unwrap() as f32;
        let scale = case["scale"].as_f64().unwrap();
        let first = case["first"].as_str().unwrap();
        let mut rows = Vec::new();
        for (r, amounts) in ft["amounts"].as_array().unwrap().iter().enumerate() {
            let region = if r == 0 { first } else { regions[r - 1] };
            for (k, a) in amounts.as_array().unwrap().iter().enumerate() {
                rows.push(json!([region, cats[k], a.as_f64().unwrap() * scale]));
            }
        }
        let d = data(
            json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                   {"name": "Category", "role": "Breakdown", "kind": "column", "data_type": "string"},
                   {"name": "Total", "role": "Y", "kind": "measure"}]),
            Value::Array(rows),
        );
        let mut wf = vis("wf", "waterfallChart", 0.0, f("width") as f64, d);
        wf["height"] = json!(330);
        // the padding and the category gap the base theme gives
        wf["format"] = json!({"padding": {"top": 14, "bottom": 16, "left": 16, "right": 16},
            "x_axis": {"inner_padding": 50}});
        wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                              {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Category"},
                              {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
        let mut s = fluent2_snap(&th, json!([wf]), true);
        s["report"]["pages"][0]["width"] = json!(1280);
        let bar = selects(&render_hits(&s), "wf")
            .iter()
            .map(|(h, _)| h.shape.bounds().0)
            .fold(f32::INFINITY, f32::min);
        let Some(label) = texts(&s).into_iter().find(|r| (r.rotate + 35.0).abs() < 0.1) else {
            differ.push(format!("{key}: no turned label"));
            continue;
        };
        // Desktop's room for the label's run across: its bar's centre less 9.06 px from the box
        let room = (f("bar_left") + f("bar") / 2.0 - 9.06) / cos;
        // a label cut as Desktop's was, to about the same room; one whole in BIcraft's font fits
        // that room
        let cut = case["label"].as_str().unwrap().ends_with('…');
        let fits = label.w <= room + 1.0;
        let ok = if label.text.ends_with('…') {
            cut && fits && label.w > room - 14.0
        } else {
            label.text == first && fits
        };
        if !ok {
            differ.push(format!(
                "{key}: first label {:?} {} px wide for {room} px, Desktop's {}",
                label.text, label.w, case["label"]
            ));
        }
        // a cut label's plot moved as Desktop's did
        if cut && f("plot_left") == 45.0 {
            shifted += 1;
            let at = pad + f("bar_left");
            if (bar - at).abs() >= 1.5 {
                differ.push(format!("{key}: first bar at {bar}, Desktop's at {at}"));
            }
        }
    }
    assert!(shifted >= 15, "{shifted}");
    assert!(differ.is_empty(), "{}", differ.join("\n"));
}

/// A waterfall whose steps scroll draws Desktop 2.161.732.0's scroll bar under Fluent 2
/// (rendertest.json `fluent2_layout.waterfall_labels`): 8 px thick, its track and thumb at
/// Desktop's colours and opacities.
#[test]
fn a_waterfall_breakdown_scrolls_over_desktops_bar() {
    let (_, th) = fluent2_rec();
    let wl = &fluent2_layout()["waterfall_labels"];
    let px = wl["scroll_bar_px"].as_f64().unwrap() as f32;
    // a colour at its opacity over white, and the thumb over the track
    let over = |c: &Value, under: [f32; 3]| -> [f32; 3] {
        let rgb = Rgb::parse(c["color"].as_str().unwrap()).unwrap();
        let a = c["opacity"].as_f64().unwrap() as f32;
        let ch = [rgb.0, rgb.1, rgb.2];
        [0, 1, 2].map(|i| ch[i] as f32 * a + under[i] * (1.0 - a))
    };
    let track = over(&wl["scroll_track"], [255.0; 3]);
    let thumb = over(&wl["scroll_thumb"], track);
    let d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Product", "role": "Breakdown", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        wave_breakdown_rows(),
    );
    let mut wf = vis("wf", "waterfallChart", 0.0, 400.0, d);
    wf["height"] = json!(330);
    wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                          {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Product"},
                          {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    let s = fluent2_snap(&th, json!([wf]), true);
    let fonts = FontBook::bundled_only();
    let o = RenderOptions { scale: 4.0, ..opts() };
    let img = render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    // the longest run of one pixel column drawn in `want`, in report pixels (a gridline may
    // take the track's grey too)
    let rows = |x: f32, want: [f32; 3]| -> f32 {
        let (mut run, mut best) = (0u32, 0u32);
        for y in 0..pm.height() {
            let p = pm.pixel((x * img.scale) as u32, y).unwrap();
            let hit = [p.red(), p.green(), p.blue()]
                .iter()
                .zip(want)
                .all(|(c, w)| (*c as f32 - w).abs() < 2.0);
            run = if hit { run + 1 } else { 0 };
            best = best.max(run);
        }
        best as f32 / img.scale
    };
    // the thumb near the plot's left, the bare track at its right end
    for (x, want, what) in [(120.0, thumb, "thumb"), (380.0, track, "track")] {
        let h = rows(x, want);
        assert!((h - px).abs() <= 0.3, "{what}: {h} px for {px}");
    }
}

/// The `scroll_view` region of visual `name` drawn with the reader's first item `first`, and
/// the texts drawn.
fn scrolled_view(page: &Value, name: &str, first: Option<usize>) -> (Value, Vec<String>) {
    let o = RenderOptions {
        text_dump: true,
        hits: true,
        scroll: first
            .map(|f| HashMap::from([(name.to_string(), f)]))
            .unwrap_or_default(),
        ..opts()
    };
    let img = render_page(
        page,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let view = img.hits.iter().find_map(|h| match &h.action {
        hits::HitAction::Menu(m) if m["kind"] == "scroll_view" && h.visual == name => Some(m.clone()),
        _ => None,
    });
    let text: Vec<String> = img.texts.into_iter().map(|r| r.text).collect();
    (view.unwrap_or(Value::Null), text)
}

#[test]
fn a_scrolled_chart_draws_its_categories_from_the_readers_category() {
    // #35: 60 categories in a 300 px column, bar or combo chart scroll (lines and areas fit
    // every category); the reader's first category (`RenderOptions::scroll`) is the first one
    // drawn, the thumb moves along, a bar chart's bar runs down and the others' sideways, and
    // one past the end shows the last categories
    let rows = Value::Array(
        (0..60)
            .map(|i| json!([format!("C{i:02}"), 10 + i, 70 - i]))
            .collect(),
    );
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Cost", "role": "Y2", "kind": "measure"}]);
    for ty in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "lineClusteredColumnComboChart",
    ] {
        let mut v = vis("c", ty, 10.0, 300.0, data(cols.clone(), rows.clone()));
        v["format"] = json!({"legend": {"show": false}});
        let page = snap(json!([v]));
        let (view, text) = scrolled_view(&page, "c", None);
        assert_eq!(view["first"], 0, "{ty}: {view}");
        assert_eq!(view["across"], ty != "clusteredBarChart", "{ty}");
        assert!(text.contains(&"C00".into()), "{ty}: {text:?}");
        let (moved, text) = scrolled_view(&page, "c", Some(20));
        assert_eq!(moved["first"], 20, "{ty}: {moved}");
        assert!(
            text.contains(&"C20".into()) && !text.contains(&"C00".into()),
            "{ty}: {text:?}"
        );
        assert!(
            moved["thumb_at"].as_f64() > view["thumb_at"].as_f64(),
            "{ty}: {moved}"
        );
        // the last category the chart reads (a bar chart reads 40)
        let last = format!("C{:02}", view["count"].as_u64().unwrap_or(0).saturating_sub(1));
        let (end, text) = scrolled_view(&page, "c", Some(1000));
        assert!(text.contains(&last), "{ty}: {last} {text:?}");
        assert!(
            end["thumb_at"].as_f64() > moved["thumb_at"].as_f64(),
            "{ty}: {end}"
        );
    }
}

#[test]
fn a_chart_scrolls_through_every_category_the_snapshot_holds() {
    // #35: 300 categories (more than a bar chart read before, 40, a column chart 60, a combo
    // 400 would hold): the scroll range is every category given and the last one is reached
    let rows = Value::Array(
        (0..300)
            .map(|i| json!([format!("C{i:03}"), 10 + i, 400 - i]))
            .collect(),
    );
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Cost", "role": "Y2", "kind": "measure"}]);
    for ty in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "lineClusteredColumnComboChart",
    ] {
        let mut v = vis("c", ty, 10.0, 300.0, data(cols.clone(), rows.clone()));
        v["format"] = json!({"legend": {"show": false}});
        let page = snap(json!([v]));
        let (view, _) = scrolled_view(&page, "c", None);
        assert_eq!(view["count"], 300, "{ty}: {view}");
        let (_, text) = scrolled_view(&page, "c", Some(1000));
        assert!(text.contains(&"C299".into()), "{ty}: {text:?}");
    }
    // a waterfall's breakdown steps reach the last of 100 categories (it read 60)
    let d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Product", "role": "Breakdown", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        Value::Array(
            (0..100)
                .map(|i| json!([format!("C{i:03}"), "P", 10 + i]))
                .collect(),
        ),
    );
    let mut wf = vis("wf", "waterfallChart", 0.0, 400.0, d);
    wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                          {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Product"},
                          {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    let (_, text) = scrolled_view(&snap(json!([wf])), "wf", Some(10_000));
    assert!(text.contains(&"C099".into()), "{text:?}");
}

#[test]
fn a_scrolled_waterfall_draws_its_steps_from_the_readers_step() {
    // #35: a breakdown's steps scroll, classic and Fluent 2: the reader's first step is the
    // first one drawn and the thumb moves along
    let (_, th) = fluent2_rec();
    let d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Product", "role": "Breakdown", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        wave_breakdown_rows(),
    );
    let mut wf = vis("wf", "waterfallChart", 0.0, 400.0, d);
    wf["height"] = json!(330);
    wf["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                          {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Product"},
                          {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    for fluent2 in [false, true] {
        let page = fluent2_snap(&th, json!([wf.clone()]), fluent2);
        let (view, text) = scrolled_view(&page, "wf", None);
        assert_eq!(view["first"], 0, "{fluent2}: {view}");
        assert_eq!(view["across"], true);
        let (moved, scrolled) = scrolled_view(&page, "wf", Some(6));
        assert_eq!(moved["first"], 6, "{fluent2}: {moved}");
        assert!(
            moved["thumb_at"].as_f64() > view["thumb_at"].as_f64(),
            "{fluent2}: {moved}"
        );
        // the first steps' labels are gone, later ones drawn
        assert!(
            text.iter().any(|t| !scrolled.contains(t)) && scrolled.iter().any(|t| !text.contains(t)),
            "{fluent2}: {text:?} {scrolled:?}"
        );
    }
}

#[test]
fn a_scrolled_multi_row_card_draws_its_cards_from_the_readers_card() {
    // #35: classic and Fluent 2, 40 cards in 200 px: the reader's first card
    // (`RenderOptions::scroll`) is the first one drawn and its region says so; one past the end
    // shows the last cards
    let cards = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Values", "kind": "measure"}]),
        Value::Array((0..40).map(|i| json!([format!("C{i:02}"), i])).collect()),
    );
    for theme in [Value::Null, json!({"name": "F", "fluent2": true})] {
        let mut page = snap(json!([vis("mr", "multiRowCard", 10.0, 300.0, cards.clone())]));
        page["report"]["theme"] = theme.clone();
        let draw = |first: Option<usize>| {
            let o = RenderOptions {
                text_dump: true,
                hits: true,
                scroll: first
                    .map(|f| HashMap::from([("mr".to_string(), f)]))
                    .unwrap_or_default(),
                ..opts()
            };
            let img = render_page(
                &page,
                0,
                &HashMap::<String, Vec<u8>>::new(),
                &FontBook::bundled_only(),
                &o,
            )
            .unwrap();
            let view = img.hits.iter().find_map(|h| match &h.action {
                hits::HitAction::Menu(m) if m["kind"] == "scroll_view" => Some(m.clone()),
                _ => None,
            });
            let text: Vec<String> = img.texts.into_iter().map(|r| r.text).collect();
            (view.unwrap_or(Value::Null), text)
        };
        let (view, text) = draw(None);
        assert!(text.contains(&"C00".into()), "{theme}: {text:?}");
        assert_eq!(
            (view["first"].clone(), view["count"].clone()),
            (json!(0), json!(40)),
            "{theme}"
        );
        let (scrolled, text) = draw(Some(10));
        assert!(
            text.contains(&"C10".into()) && !text.contains(&"C09".into()),
            "{theme}: {text:?}"
        );
        assert_eq!(scrolled["first"], 10, "{theme}");
        assert!(
            scrolled["thumb_at"].as_f64() > view["thumb_at"].as_f64(),
            "{theme}: {scrolled}"
        );
        let (_, text) = draw(Some(1000));
        assert!(text.contains(&"C39".into()), "{theme}: {text:?}");
    }
}

#[test]
fn a_classic_slicers_tiles_past_its_width_scroll_sideways() {
    // #35: 30 tiles in a 400 px horizontal slicer: a bar under them runs sideways, the reader's
    // first tile (`RenderOptions::scroll`) is the first one drawn, the thumb moves
    // along, and a tile past the end shows the last tiles
    let rows = Value::Array((0..30).map(|i| json!([format!("T{i:02}")])).collect());
    let d = data(
        json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]),
        rows,
    );
    let mut s = vis("s", "slicer", 10.0, 400.0, d);
    s["height"] = json!(80);
    s["slicer"] = json!({"mode": "tile"});
    let page = snap(json!([s]));
    let (view, text) = scrolled_view(&page, "s", None);
    assert_eq!(view["first"], 0, "{view}");
    assert_eq!(view["across"], true, "{view}");
    assert_eq!(view["count"], 30, "{view}");
    assert!(
        text.contains(&"T00".into()) && !text.contains(&"T20".into()),
        "{text:?}"
    );
    let (moved, text) = scrolled_view(&page, "s", Some(10));
    assert_eq!(moved["first"], 10, "{moved}");
    assert!(
        text.contains(&"T10".into()) && !text.contains(&"T00".into()),
        "{text:?}"
    );
    assert!(moved["thumb_at"].as_f64() > view["thumb_at"].as_f64(), "{moved}");
    let (end, text) = scrolled_view(&page, "s", Some(1000));
    assert!(text.contains(&"T29".into()), "{text:?}");
    assert!(end["thumb_at"].as_f64() > moved["thumb_at"].as_f64(), "{end}");
}

#[test]
fn multi_row_and_categorized_new_cards_select_and_fade() {
    // G29: a multi-row card's card is a point (its grouping columns); a new card's category row
    // too, each value tile naming its measure for See records
    let cards = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Values", "kind": "measure"}]),
        json!([["North", 10.0], ["South", 30.0]]),
    );
    let page = |sel: bool| {
        let mut mr = vis("mr", "multiRowCard", 10.0, 300.0, cards.clone());
        let mut nc = vis("nc", "cardVisual", 330.0, 400.0, cards.clone());
        if sel {
            for v in [&mut mr, &mut nc] {
                v["interaction"] = json!({"selected": {"points": [[{"c": 0, "v": "South"}]]}});
            }
        }
        snap(json!([mr, nc]))
    };
    let img = render_hits(&page(false));
    for visual in ["mr", "nc"] {
        let pts: Vec<Value> = selects(&img, visual)
            .into_iter()
            .map(|(_, a)| a["point"].clone())
            .collect();
        for region in ["North", "South"] {
            assert!(
                pts.contains(&json!([{"c": 0, "v": region}])),
                "{visual}: {region} not in {pts:?}"
            );
        }
    }
    // the new card's value tile names its measure's data column
    assert!(
        selects(&img, "nc")
            .iter()
            .any(|(_, a)| a["measure"] == json!(1) && a["point"] == json!([{"c": 0, "v": "North"}]))
    );
    // selected: the card left out fades, the selected one keeps its ink
    let sel = render_hits(&page(true));
    let ink = |img: &PageImage, visual: &str, region: &str| -> u64 {
        let (h, _) = selects(img, visual)
            .into_iter()
            .find(|(_, a)| a["point"] == json!([{"c": 0, "v": region}]))
            .unwrap();
        let (x, y, w, hh) = h.shape.bounds();
        let mut sum = 0u64;
        for py in y.ceil() as u32..(y + hh).floor() as u32 {
            for px in x.ceil() as u32..(x + w).floor() as u32 {
                let i = ((py * img.width + px) * 4) as usize;
                sum += img.rgba[i..i + 3].iter().map(|c| u64::from(*c)).sum::<u64>();
            }
        }
        sum
    };
    for visual in ["mr", "nc"] {
        assert!(
            ink(&sel, visual, "North") > ink(&img, visual, "North"),
            "{visual}"
        );
        assert_eq!(ink(&sel, visual, "South"), ink(&img, visual, "South"), "{visual}");
    }
}

/// R23: a label colour the report sets is drawn inside the bars as set, the series' own or the
/// visual's, even where it does not read; automatic inside labels are white on every fill, light
/// ones too, as Power BI Desktop 2.160.1233.0 drew stacked bars and columns (2026-12-08).
#[test]
fn inside_labels_take_the_colour_set_else_white() {
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Cost", "role": "Y", "kind": "measure"}]);
    // (stacks under 1 000: plain-number labels)
    let rows = json!([["a", 323, 411], ["b", 407, 353]]);
    let ink = crate::canvas::Rgb(0x25, 0x24, 0x23);
    let grey = crate::canvas::Rgb(0x33, 0x33, 0x33);
    for ty in ["stackedBarChart", "columnChart"] {
        let v = |labels: Value, fill: &str| {
            json!([{"name": "s", "type": ty, "x": 0, "y": 0, "width": 600, "height": 330,
                "data": data(cols.clone(), rows.clone()),
                "format": {"labels": labels,
                           "series_colors": [{"column": 1, "color": fill}, {"column": 2, "color": "#000000"}],
                           "series_labels": [{"column": 2, "color": "#252423"}]}}])
        };
        let colors = |labels: Value, fill: &str, s: &str| {
            texts(&snap(v(labels, fill)))
                .iter()
                .filter(|r| r.text == s)
                .map(|r| r.color)
                .collect::<Vec<_>>()
        };
        let auto = json!({"show": true, "position": "insideCenter"});
        // automatic on #FFFF00: white
        assert_eq!(colors(auto.clone(), "#FFFF00", "323"), vec![Rgb::WHITE], "{ty}");
        // the series' own ink on #000000
        assert_eq!(colors(auto, "#FFFF00", "411"), vec![ink], "{ty}");
        // the visual's #333333 on #000000
        let set = json!({"show": true, "position": "insideCenter", "color": "#333333"});
        assert_eq!(colors(set, "#000000", "323"), vec![grey], "{ty}");
    }
}

/// R4: the value axis' gridline colour and width the report sets are drawn.
#[test]
fn gridlines_take_the_reports_colour() {
    let red = |img: &PageImage| {
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        pm.pixels()
            .iter()
            .filter(|p| p.red() > 200 && p.green() < 40 && p.blue() < 40)
            .count()
    };
    let v = |y: Value| {
        json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 600, "height": 330,
            "data": cat_val(), "format": {"y_axis": y, "series_colors": [{"column": 1, "color": "#1060A0"}]}}])
    };
    assert_eq!(red(&render(&snap(v(json!({}))))), 0);
    let thin = red(&render(&snap(v(json!({"gridline_color": "#FF0000"})))));
    assert!(thin > 300, "{thin}");
    let thick = red(&render(&snap(v(
        json!({"gridline_color": "#FF0000", "gridline_width": 3}),
    ))));
    assert!(thick > thin * 2, "{thin} {thick}");
}

/// R2: visual titles take the theme's `title` text class (size, colour, face) where the visual
/// and its theme styles set none, in the classic look too; the visual's own setting wins.
#[test]
fn titles_take_the_themes_title_text_class() {
    let fonts = FontBook::bundled_only();
    for classic in [true, false] {
        let theme = json!({"data_colors": ["#7B2CBF"], "classic": classic,
            "text_classes": {"title": {"font_size": 16, "color": "#AA0000", "font_face": "Georgia"}}});
        let snap = json!({"report": {"theme": theme, "pages": []}});
        let ctx = data::Ctx::new(&snap, &fonts, None);
        let f = data::vis_format(&json!({}), "col", &ctx);
        assert_eq!(f.title.color, Rgb(0xaa, 0, 0));
        assert!((f.title.size - 16.0 * data::PT).abs() < 0.01, "{}", f.title.size);
        assert!(
            f.title
                .font
                .family
                .as_deref()
                .is_some_and(|x| x.starts_with("Georgia"))
        );
        let v = json!({"format": {"title": {"color": "#0000FF", "font_size": 9}}});
        let f = data::vis_format(&v, "col", &ctx);
        assert_eq!(f.title.color, Rgb(0, 0, 0xff));
        assert!((f.title.size - 9.0 * data::PT).abs() < 0.01);
    }
}

/// A scatter of three stores with a legend (Region) and `format` keys `fmt`.
fn scatter(fmt: Value) -> Value {
    json!([{"name": "s", "type": "scatterChart", "x": 0, "y": 0, "width": 600, "height": 360,
        "data": data(
            json!([{"name": "Store", "role": "Category", "kind": "column", "data_type": "string"},
                   {"name": "Region", "role": "Series", "kind": "column", "data_type": "string"},
                   {"name": "Sales", "role": "X", "kind": "measure"},
                   {"name": "Margin", "role": "Y", "kind": "measure"}]),
            json!([["Alpha", "North", 10, 5], ["Beta", "South", 20, 9], ["Gamma", "North", 40, 20]])),
        "format": fmt}])
}

/// Pixels of colour `c` (within 12 per channel).
fn count_color(img: &PageImage, c: Rgb) -> usize {
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    pm.pixels()
        .iter()
        .filter(|p| p.red().abs_diff(c.0) < 12 && p.green().abs_diff(c.1) < 12 && p.blue().abs_diff(c.2) < 12)
        .count()
}

/// R10, R20, W3: a scatter's dots take the colour set for their legend value, its markers'
/// transparency and size, and draw their category labels; the highest point is not cut at the
/// plot's edge.
#[test]
fn scatter_colours_sizes_and_category_labels() {
    let south = Rgb(0xd0, 0x10, 0x10);
    let plain = render(&snap(scatter(json!({}))));
    let set = render(&snap(scatter(
        json!({"series_colors": [{"value": "South", "color": "#D01010"}]}),
    )));
    assert_eq!(count_color(&plain, south), 0);
    assert!(count_color(&set, south) > 50, "{}", count_color(&set, south));
    // bigger markers: more ink
    let big = render(&snap(scatter(json!({"scatter": {"bubble_size": 100}}))));
    assert!(ink(&big) > ink(&plain) + 0.003, "{} {}", ink(&big), ink(&plain));
    // category labels beside the dots
    let t = texts(&snap(scatter(json!({}))));
    assert!(!t.iter().any(|r| r.text == "Gamma"));
    let t = texts(&snap(scatter(
        json!({"scatter": {"category_labels": {"show": true}}}),
    )));
    for s in ["Alpha", "Beta", "Gamma"] {
        assert!(t.iter().any(|r| r.text == s), "{s}");
    }
    // the highest point's dot whole: its colour's pixels as many as a middle point's
    let solo = |row: usize| {
        let mut v = scatter(
            json!({"scatter": {"transparency": 0}, "series_colors": [{"value": "South", "color": "#D01010"}]}),
        );
        let rows = v[0]["data"]["rows"].as_array_mut().unwrap();
        rows[1] = if row == 0 {
            json!(["Beta", "South", 20, 9])
        } else {
            json!(["Beta", "South", 30, 20])
        };
        // Gamma kept off the highest place
        rows[2] = json!(["Gamma", "North", 40, 12]);
        count_color(&render(&snap(v)), south)
    };
    let (mid, top) = (solo(0), solo(1));
    assert!(top as f64 > mid as f64 * 0.9, "{mid} {top}");
}

/// A scatter without a legend as Power BI Desktop 2.160.1151.0 drew it (2026-12-04): dots in the
/// visual's own `dataPoint` colour but not in one set for the X or Y measure, vertical gridlines
/// by the X axis' setting, both axes made nice as value axes.
#[test]
fn a_scatter_without_legend_follows_desktops_colour_gridlines_and_ticks() {
    let v = |w: f64, h: f64, fmt: Value| {
        let rows: Vec<Value> = (0..40)
            .map(|i| json!([format!("d{i}"), f64::from(i) * 0.445, 2.8 + f64::from(i) * 0.808]))
            .collect();
        json!([{"name": "s", "type": "scatterChart", "x": 0, "y": 0, "width": w, "height": h,
            "data": data(json!([{"name": "Id", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Xm", "role": "X", "kind": "measure"},
                                {"name": "Ym", "role": "Y", "kind": "measure"}]), Value::Array(rows)),
            "format": fmt}])
    };
    let green = Rgb(0x00, 0xa0, 0x00);
    let dots = |fmt: Value| count_color(&render(&snap(v(620.0, 230.0, fmt))), green);
    let opaque = json!({"transparency": 0});
    assert!(dots(json!({"scatter": opaque, "series_colors": [{"color": "#00A000"}]})) > 200);
    for col in [1, 2] {
        assert_eq!(
            dots(json!({"scatter": opaque, "series_colors": [{"column": col, "color": "#00A000"}]})),
            0,
            "a colour for column {col}"
        );
    }
    // vertical gridlines unless the X axis turns them off
    let on = ink(&render(&snap(v(620.0, 230.0, json!({})))));
    let off = ink(&render(&snap(v(
        620.0,
        230.0,
        json!({"x_axis": {"gridlines": false}}),
    ))));
    assert!(off < on, "{off} {on}");
    // ticks: X 0 to 15 by 5 when wide, by 10 when narrow; Y by 10 up to 30, no 40
    let ticks = |w: f64, h: f64| -> Vec<String> {
        texts(&snap(v(w, h, json!({}))))
            .into_iter()
            .map(|r| r.text)
            .collect()
    };
    let wide = ticks(900.0, 230.0);
    for want in ["0", "5", "10", "15", "20", "30"] {
        assert!(wide.iter().any(|t| t == want), "{want} in {wide:?}");
    }
    for no in ["2.5", "17.5", "40"] {
        assert!(!wide.iter().any(|t| t == no), "{no} in {wide:?}");
    }
    let narrow = ticks(300.0, 230.0);
    assert!(
        narrow.iter().any(|t| t == "20") && !narrow.iter().any(|t| t == "5"),
        "{narrow:?}"
    );
}

/// R18: the funnel's label style writes the percent of the previous stage, and the conversion
/// rate bar can be switched off.
#[test]
fn funnel_label_style_and_percent_bar() {
    let v = |fmt: Value| {
        json!([{"name": "f", "type": "funnel", "x": 0, "y": 0, "width": 600, "height": 360,
            "data": data(json!([{"name": "Stage", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Deals", "role": "Y", "kind": "measure", "data_type": "double"}]),
                         json!([["Lead", 200], ["Won", 50]])),
            "format": fmt}])
    };
    let t = texts(&snap(v(json!({}))));
    assert!(t.iter().any(|r| r.text.contains('%')), "the rate bar");
    let t = texts(&snap(v(
        json!({"labels": {"label_style": "Data, percent of previous"}, "funnel": {"percent_bar": false}}),
    )));
    let all: Vec<&str> = t.iter().map(|r| r.text.as_str()).collect();
    assert!(all.contains(&"50 (25.0%)"), "{all:?}");
    assert!(all.contains(&"200 (100.0%)"), "{all:?}");
    // no rate bar: no other percentage
    assert_eq!(all.iter().filter(|s| s.ends_with('%')).count(), 0, "{all:?}");
}

/// R13: a line chart's series labels name each line beside its last point, in the line's
/// colour, with room kept on the right; on the left they sit before the first point.
#[test]
fn line_series_labels_sit_at_the_line_ends() {
    let v = |fmt: Value| {
        json!([{"name": "l", "type": "lineChart", "x": 0, "y": 0, "width": 600, "height": 360,
            "data": data(json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Sales", "role": "Y", "kind": "measure", "data_type": "double"},
                                {"name": "Target", "role": "Y", "kind": "measure", "data_type": "double"}]),
                         json!([["Jan", 10, 30], ["Feb", 20, 25], ["Mar", 40, 20]])),
            "format": fmt}])
    };
    // the series names below the legend row
    let ends = |t: &[canvas::TextRun], s: &str| -> Vec<(f32, f32)> {
        t.iter()
            .filter(|r| r.text == s && r.y > 20.0)
            .map(|r| (r.x, r.y))
            .collect()
    };
    let t = texts(&snap(v(json!({}))));
    assert!(ends(&t, "Target").is_empty(), "off by default");
    let t = texts(&snap(v(json!({"end_labels": {"show": true}}))));
    let last_cat = t.iter().find(|r| r.text == "Mar").map(|r| r.x).unwrap();
    for s in ["Sales", "Target"] {
        let e = ends(&t, s);
        assert_eq!(e.len(), 1, "{s}: {t:?}");
        assert!(e[0].0 > last_cat && e[0].0 < 600.0, "{s} at {:?}", e[0]);
    }
    // Sales ends higher than Target: its label sits above
    assert!(ends(&t, "Sales")[0].1 < ends(&t, "Target")[0].1);
    let t = texts(&snap(v(
        json!({"end_labels": {"show": true, "position": "left"}}),
    )));
    let first_cat = t.iter().find(|r| r.text == "Jan").map(|r| r.x).unwrap();
    let e = ends(&t, "Sales");
    assert!(e.len() == 1 && e[0].0 < first_cat, "{e:?} {first_cat}");
}

/// R28: a navigator's text alignment (`text.horizontalAlignment` → `styles.*.align`) moves the
/// labels to the left of their buttons.
#[test]
fn navigator_labels_follow_their_alignment() {
    let nav = |styles: Value| {
        navigators(json!([
            {"name": "nav", "type": "bookmarkNavigator", "x": 0, "y": 0, "width": 600, "height": 60,
             "navigator": {"styles": styles}}
        ]))
    };
    let x = |s: &Value| texts(s).iter().find(|r| r.text == "First").map(|r| r.x).unwrap();
    let centred = x(&nav(json!({})));
    let left = x(&nav(json!({"default": {"align": "left"}})));
    let right = x(&nav(json!({"default": {"align": "right"}})));
    assert!(left < centred && centred < right, "{left} {centred} {right}");
    assert!(left < 20.0, "{left}");
}

/// An axis breaks only the category labels that do not fit their category: when one label goes
/// over two lines, a shorter one that fits ("Jul 25") stays on one line, as Power BI Desktop
/// 2.160.1233.0 drew it (2026-12-08; Desktop 2.158 broke them alike).
#[test]
fn category_labels_break_only_where_they_do_not_fit() {
    let v = |w: u32| {
        json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": w, "height": 300,
            "data": data(json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Sales", "role": "Y", "kind": "measure", "data_type": "double"}]),
                         json!([["Jul 25", 10], ["Septembers 2025", 20], ["Octobers 2025", 30]])),
            "format": {}}])
    };
    let mut wrapped = 0;
    for w in (200..=600).step_by(20) {
        let t = texts(&snap(v(w)));
        if t.iter().any(|r| r.text == "Septembers") {
            wrapped += 1;
            assert!(t.iter().any(|r| r.text == "Jul 25"), "width {w}: {t:?}");
            assert!(!t.iter().any(|r| r.text == "Jul"), "width {w}");
        }
    }
    assert!(wrapped > 0, "no width wraps the labels");
}

/// R5: a text box's bound number is written in the culture the page is drawn in
/// (`format_culture`), with its format string's scaling commas after decimals.
#[test]
fn text_box_values_follow_the_drawing_culture() {
    let s = snap(
        json!([{"name": "tx", "type": "textbox", "x": 10, "y": 10, "width": 300, "height": 120,
        "text": {"paragraphs": [{"runs": [{"text": "2.30 M€", "bound": "v1", "value": 2_300_000.0,
                                           "format": "#,0.00,, \"M€\""}]}]}}]),
    );
    let run = |culture: Option<&str>| {
        let fonts = FontBook::bundled_only();
        let o = RenderOptions {
            text_dump: true,
            culture: culture.map(str::to_string),
            ..opts()
        };
        render_page(&s, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o)
            .unwrap()
            .texts
            .iter()
            .map(|r| r.text.clone())
            .collect::<Vec<_>>()
            .concat()
            .split_whitespace()
            .collect::<String>()
    };
    assert!(run(None).contains("2.30M€"), "{}", run(None));
    let fr = run(Some("fr-FR"));
    assert!(fr.contains("2,30M€"), "{fr}");
}

/// R8: a classic card keeps the size, colour and font its report sets for the value and the
/// category label, and its format string's literal suffix when a precision is set; a new card's
/// tile drops its outline when `outline.show` is off, takes the fill colour set, and the value's
/// font family.
#[test]
fn cards_keep_their_sizes_suffixes_outline_and_fonts() {
    let card = |fmt: Value| {
        snap(
            json!([{"name": "c", "type": "card", "x": 0, "y": 0, "width": 300, "height": 150,
            "data": data(json!([{"name": "Score", "role": "Values", "kind": "measure",
                                 "format_string": "0.0\" pts\""}]), json!([[12.34]])),
            "format": fmt}]),
        )
    };
    let t = texts(&card(
        json!({"labels": {"precision": 1, "font_size": 20, "color": "#D01010"},
                                "category_labels": {"font_size": 9, "color": "#10D010"}}),
    ));
    let v = t
        .iter()
        .find(|r| r.text.starts_with("12.3"))
        .unwrap_or_else(|| panic!("{t:?}"));
    assert_eq!(v.text, "12.3 pts");
    assert!((v.size - 20.0 * 4.0 / 3.0).abs() < 0.5, "{}", v.size);
    assert_eq!(v.color, Rgb(0xd0, 0x10, 0x10));
    let l = t.iter().find(|r| r.text == "Score").unwrap();
    assert!((l.size - 12.0).abs() < 0.5, "{}", l.size);
    assert_eq!(l.color, Rgb(0x10, 0xd0, 0x10));
    let t = texts(&card(json!({"category_labels": {"show": false}})));
    assert!(!t.iter().any(|r| r.text == "Score"));
    // the new card
    let nc = |fmt: Value| {
        snap(
            json!([{"name": "n", "type": "cardVisual", "x": 0, "y": 0, "width": 300, "height": 150,
            "data": data(json!([{"name": "Total", "role": "Data", "kind": "measure"}]), json!([[42.0]])),
            "format": {"card": fmt}}]),
        )
    };
    let plain = render(&nc(json!({})));
    let off = render(&nc(json!({"outline": {"show": false}})));
    assert!(ink(&off) < ink(&plain), "{} {}", ink(&off), ink(&plain));
    let filled = render(&nc(json!({"fill": {"color": "#D01010"}})));
    assert!(count_color(&filled, Rgb(0xd0, 0x10, 0x10)) > 10_000);
    let t = texts(&nc(json!({"value": {"font_family": "Georgia"}})));
    let v = t
        .iter()
        .find(|r| r.text == "42")
        .unwrap_or_else(|| panic!("{t:?}"));
    assert!(v.family.starts_with("Georgia"), "{}", v.family);
}

/// R12: a classic slicer draws its items' background (tiles, list, dropdown box), their text
/// colour and size, and its header's colour and background.
#[test]
fn slicers_take_their_items_and_header_formatting() {
    let d = data(
        json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]),
        json!([["North"], ["South"]]),
    );
    let sl = |mode: &str, fmt: Value| {
        let mut v = vis("s1", "slicer", 10.0, 300.0, d.clone());
        v["slicer"] = json!({"mode": mode});
        v["format"] = fmt;
        snap(json!([v]))
    };
    let look = json!({"slicer_items": {"background": "#D01010", "color": "#10D010", "font_size": 14},
                      "slicer_header": {"color": "#1010D0", "background": "#E0E000"}});
    let bg = Rgb(0xd0, 0x10, 0x10);
    for mode in ["tiles", "list", "dropdown"] {
        assert_eq!(count_color(&render(&sl(mode, json!({}))), bg), 0, "{mode}");
        let img = render(&sl(mode, look.clone()));
        assert!(count_color(&img, bg) > 500, "{mode}: {}", count_color(&img, bg));
        assert!(
            count_color(&img, Rgb(0xe0, 0xe0, 0x00)) > 500,
            "{mode}: header background"
        );
    }
    let t = texts(&sl("list", look));
    let north = t.iter().find(|r| r.text == "North").unwrap();
    assert_eq!(north.color, Rgb(0x10, 0xd0, 0x10));
    assert!((north.size - 14.0 * 4.0 / 3.0).abs() < 0.5, "{}", north.size);
    let head = t.iter().find(|r| r.text == "Region").unwrap();
    assert_eq!(head.color, Rgb(0x10, 0x10, 0xd0));
}

/// R50: the outside label of a negative bar that reaches the plot's edge goes inside the bar
/// (or is left out) instead of covering the category name beyond the edge, on column and bar
/// charts.
#[test]
fn outside_labels_of_long_negative_bars_leave_the_category_names_clear() {
    let rows = json!([["North", 120.0], ["South", -1000.0], ["East", 60.0]]);
    for t in ["clusteredColumnChart", "clusteredBarChart"] {
        let v = json!([{"name": "c", "type": t, "x": 0, "y": 0, "width": 480, "height": 260,
            "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Y", "kind": "measure"}]), rows.clone()),
            "format": {"labels": {"show": true}}}]);
        let runs = texts(&snap(v));
        let find = |s: &str| runs.iter().filter(|r| r.text == s).collect::<Vec<_>>();
        let names = find("South");
        assert!(!names.is_empty(), "{t}: no category name");
        // (the axis's own "-1,000" tick, at the left or the bottom, is not the label)
        for l in find("-1,000").into_iter().filter(|r| r.x > 60.0 || r.y < 200.0) {
            for n in &names {
                let apart = l.x + l.w <= n.x || n.x + n.w <= l.x || l.y + l.h <= n.y || n.y + n.h <= l.y;
                assert!(
                    apart,
                    "{t}: the label at ({}, {}, {}x{}) covers the name at ({}, {}, {}x{})",
                    l.x, l.y, l.w, l.h, n.x, n.y, n.w, n.h
                );
            }
        }
    }
}

/// R52: data-label backgrounds (`labels.enableBackground`, `backgroundColor`,
/// `backgroundTransparency`, as `format.labels` carries them) are drawn behind the labels.
#[test]
fn data_label_backgrounds_are_drawn() {
    let mut missing = Vec::new();
    for t in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "lineChart",
        "funnel",
        "pieChart",
    ] {
        let v = json!([{"name": "c", "type": t, "x": 0, "y": 0, "width": 360, "height": 240,
            "data": cat_val(),
            "format": {"labels": {"show": true, "background": true, "background_color": "#00FF00",
                                  "background_transparency": 0}}}]);
        let img = render(&snap(v));
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let green = pm
            .pixels()
            .iter()
            .filter(|p| p.green() > 230 && p.red() < 40 && p.blue() < 40)
            .count();
        if green <= 20 {
            missing.push(t);
        }
    }
    assert!(missing.is_empty(), "no label background drawn on {missing:?}");
}

/// An automatic value axis writes thousands once it goes past 2,000: Power BI Desktop
/// 2.160.1233.0 (2026-12-08) wrote line axes reaching 1,000 and 2,000 in plain numbers and those
/// reaching 2,500, 3,000 and 4,000 as "0K" … "4K", whatever the measure's format string.
#[test]
fn value_axes_write_thousands_past_two_thousand() {
    let ticks = |top: f64| {
        let v = json!([{"name": "c", "type": "lineChart", "x": 0, "y": 0, "width": 400, "height": 330,
            "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Y", "kind": "measure", "format_string": "#,0"}]),
                         json!([["a", top * 0.3], ["b", top * 0.55], ["c", top], ["d", top * 0.1]]))}]);
        texts(&snap(v))
            .into_iter()
            .map(|r| r.text)
            .filter(|t| t.chars().next().is_some_and(|c| c.is_ascii_digit()))
            .collect::<Vec<_>>()
    };
    for top in [1200.0, 2000.0] {
        let t = ticks(top);
        assert!(t.iter().any(|x| x == "1,000"), "{top}: {t:?}");
        assert!(!t.iter().any(|x| x.ends_with('K')), "{top}: {t:?}");
    }
    for top in [2500.0, 3000.0, 3600.0] {
        let t = ticks(top);
        assert!(
            t.iter().any(|x| x == "1K") && t.iter().any(|x| x == "2K"),
            "{top}: {t:?}"
        );
        assert!(!t.iter().any(|x| x == "1,000"), "{top}: {t:?}");
    }
}

/// A series' own `lineStyles.showMarker` counts only when the visual has more than one line
/// measure: Power BI Desktop 2.160.1233.0 (2026-12-08) ignored it (true or false) on a line chart
/// of one measure and a combo of one line, where the visual's setting alone counts, and drew it
/// on a line chart of two measures and a combo of two lines.
#[test]
fn a_series_markers_count_only_beside_another_line() {
    // (type, the red line's column, second line?)
    for (t, line, two) in [
        ("lineChart", 1, false),
        ("lineClusteredColumnComboChart", 2, false),
        ("lineChart", 1, true),
        ("lineClusteredColumnComboChart", 2, true),
    ] {
        let red = |fmt: Value| {
            let mut f = json!({"series_colors": [{"column": line, "color": "#FF0000"}]});
            if let (Some(o), Some(x)) = (f.as_object_mut(), fmt.as_object()) {
                o.extend(x.clone());
            }
            let role = if line == 1 { "Y" } else { "Y2" };
            let mut cols =
                vec![json!({"name": "Region", "role": "Category", "kind": "column", "data_type": "string"})];
            let mut rows = vec![
                json!(["North"]),
                json!(["South"]),
                json!(["East"]),
                json!(["West"]),
            ];
            let mut add = |name: &str, role: &str, vals: [f64; 4]| {
                cols.push(json!({"name": name, "role": role, "kind": "measure"}));
                for (r, v) in rows.iter_mut().zip(vals) {
                    if let Some(a) = r.as_array_mut() {
                        a.push(json!(v));
                    }
                }
            };
            if line == 2 {
                add("Total", "Y", [120.0, 80.0, 45.5, 10.0]);
            }
            add("Share", role, [0.4, 0.7, 0.9, 1.0]);
            if two {
                add("Other", role, [0.1, 0.2, 0.3, 0.5]);
            }
            let v = json!([{"name": "c", "type": t, "x": 0, "y": 0, "width": 360, "height": 240,
                "data": data(Value::Array(cols), Value::Array(rows)), "format": f}]);
            count_color(&render(&snap(v)), Rgb(0xff, 0, 0))
        };
        let plain = red(json!({}));
        let visual = red(json!({"lines": {"show_marker": true}}));
        assert!(visual > plain + 20, "{t} {two}: no markers ({plain} {visual})");
        let series = red(json!({"series_lines": [{"column": line, "show_marker": true}]}));
        let both = red(json!({"lines": {"show_marker": true},
                              "series_lines": [{"column": line, "show_marker": false}]}));
        if two {
            assert_eq!(series, visual, "{t}: a series' showMarker beside another line");
            assert_eq!(both, plain, "{t}: a series' false beside another line");
        } else {
            assert_eq!(
                series, plain,
                "{t}: a series' showMarker on the only line drew markers"
            );
            assert_eq!(
                both, visual,
                "{t}: a series' false on the only line hid the visual's markers"
            );
        }
    }
}

/// Analytics lines are drawn at their `transparency`, 50 % when none is set: Power BI Desktop
/// 2.160.1233.0 (2026-12-08) drew constant, average and maximum lines of bar, column and line
/// charts half see-through (#1D3CF0 as #8D9DF7 on white) and opaque with transparency 0.
#[test]
fn analytics_lines_are_half_transparent_by_default() {
    for t in ["clusteredColumnChart", "clusteredBarChart", "lineChart"] {
        for kind in ["constant", "average"] {
            let count = |transparency: Option<f64>, c: Rgb| {
                let mut line = json!({"kind": kind, "axis": "y", "value": 40, "color": "#FF0000",
                                      "width": 4, "style": "solid"});
                if let Some(x) = transparency {
                    line["transparency"] = json!(x);
                }
                let v = json!([{"name": "c", "type": t, "x": 0, "y": 0, "width": 360, "height": 240,
                    "data": cat_val(), "format": {"reference_lines": [line]}}]);
                count_color(&render(&snap(v)), c)
            };
            let (red, pink) = (Rgb(0xff, 0, 0), Rgb(0xff, 0x80, 0x80));
            assert!(count(None, pink) > 50, "{t} {kind}: no half-transparent line");
            assert_eq!(count(None, red), 0, "{t} {kind}: an opaque line by default");
            assert!(
                count(Some(0.0), red) > 50,
                "{t} {kind}: transparency 0 not opaque"
            );
        }
    }
}

/// R53: a constant line placed behind the data (`position` back) is drawn under the bars, so
/// fewer of its pixels show than when it is in front.
#[test]
fn constant_lines_behind_the_data_are_drawn_under_the_bars() {
    for t in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "lineClusteredColumnComboChart",
    ] {
        let red = |position: &str| {
            let v = json!([{"name": "c", "type": t, "x": 0, "y": 0, "width": 360, "height": 240,
                "data": cat_val(),
                "format": {"reference_lines": [{"kind": "constant", "axis": "y", "value": 40, "color": "#FF0000",
                                                "width": 4, "style": "solid", "position": position,
                                                "transparency": 0}]}}]);
            let img = render(&snap(v));
            let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
            pm.pixels()
                .iter()
                .filter(|p| p.red() > 200 && p.green() < 60 && p.blue() < 60)
                .count()
        };
        let (front, back) = (red("front"), red("back"));
        assert!(front > 0, "{t}: no line drawn");
        assert!(
            back < front,
            "{t}: the line behind the data shows as much ({back}) as in front ({front})"
        );
    }
}

/// R51: data labels are drawn above a constant line: where a dashed line crosses a label, the
/// label's ink stays on top (the reported overlap did not reproduce on these chart types; this
/// keeps the order as R53 moves lines behind the data).
#[test]
fn data_labels_are_drawn_above_constant_lines() {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        text_dump: true,
        ..opts()
    };
    for t in [
        "clusteredColumnChart",
        "clusteredBarChart",
        "lineChart",
        "areaChart",
        "lineClusteredColumnComboChart",
    ] {
        let chart = |line: Option<f64>| {
            let lines = line.map_or(json!([]), |v| {
            json!([{"kind": "constant", "axis": "y", "value": v, "color": "#FF0000", "width": 3, "style": "dashed",
                    "transparency": 0}])
        });
            let v = json!([{"name": "c", "type": t, "x": 0, "y": 0, "width": 320, "height": 240,
            "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Y", "kind": "measure"}]),
                         json!([["North", 800.0], ["South", 430.0]])),
            "format": {"labels": {"show": true, "font_size": 14}, "reference_lines": lines}}]);
            render_page(&snap(v), 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
        };
        let plain = chart(None);
        let Some(label) = plain.texts.iter().find(|r| r.text == "430").cloned() else {
            panic!("{t}: no label");
        };
        let px = |img: &PageImage| tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let base = px(&plain);
        let s = plain.scale;
        let mut crossed = 0;
        let mut covered = 0;
        // lines from below to above the label's centre: some cross its glyphs
        for k in 0..12 {
            let img = chart(Some(430.0 + 20.0 + 6.0 * f64::from(k)));
            let pm = px(&img);
            let (x0, y0) = ((label.x * s) as u32, (label.y * s) as u32);
            let (x1, y1) = (((label.x + label.w) * s) as u32, ((label.y + label.h) * s) as u32);
            for y in y0..y1 {
                for x in x0..x1 {
                    let (Some(a), Some(b)) = (base.pixel(x, y), pm.pixel(x, y)) else {
                        continue;
                    };
                    let red = b.red() > 200 && b.green() < 90 && b.blue() < 90;
                    if red {
                        crossed += 1;
                        if u32::from(a.red()) + u32::from(a.green()) + u32::from(a.blue()) < 300 {
                            covered += 1;
                        }
                    }
                }
            }
        }
        assert!(crossed > 0, "{t}: no line crossed the label");
        assert_eq!(
            covered, 0,
            "{t}: the line covers {covered} pixels of the label's ink"
        );
    }
}

/// A scatter chart's constant line behind the data (`position` back) is drawn under the dots,
/// so the dot on it hides part of it; in front it stays over the dots.
#[test]
fn scatter_lines_behind_the_data_are_drawn_under_the_dots() {
    let red = Rgb(0xff, 0x00, 0x00);
    let count = |position: &str| {
        // Beta's dot (y 9) on the line
        let v = scatter(json!({"scatter": {"transparency": 0, "bubble_size": 100},
            "reference_lines": [{"kind": "constant", "axis": "y", "value": 9, "color": "#FF0000",
                                 "width": 4, "style": "solid", "position": position}]}));
        count_color(&render(&snap(v)), red)
    };
    let (front, back) = (count("front"), count("back"));
    assert!(front > 0, "no line drawn");
    assert!(
        back < front,
        "the line behind the dots shows as much ({back}) as in front ({front})"
    );
}

/// G146: a new card draws its reference labels (`format.card.reference_labels`: title, value,
/// detail) under its value, in one line each, the value in the value's colour, and hides them
/// with `reference_label.title.show` / `value.show` / `detail.show` false.
#[test]
fn new_card_reference_labels_are_drawn_under_the_value() {
    let nc = |refl: Value| {
        snap(
            json!([{"name": "n", "type": "cardVisual", "x": 0, "y": 0, "width": 300, "height": 150,
            "data": data(json!([{"name": "Total", "role": "Data", "kind": "measure"}]), json!([[42.0]])),
            "format": {"card": {"reference_labels": [{"title": "vs last year", "value": "+4.2 %",
                                                     "detail": "March 2025"}],
                                "reference_label": refl}}}]),
        )
    };
    let t = texts(&nc(json!({})));
    let value = t
        .iter()
        .find(|r| r.text == "42")
        .unwrap_or_else(|| panic!("{t:?}"));
    for part in ["vs last year", "+4.2 %", "March 2025"] {
        let r = t
            .iter()
            .find(|r| r.text == part)
            .unwrap_or_else(|| panic!("{part}: {t:?}"));
        assert!(r.y > value.y, "{part} under the value: {} {}", r.y, value.y);
    }
    let title = t.iter().find(|r| r.text == "vs last year").unwrap();
    let val = t.iter().find(|r| r.text == "+4.2 %").unwrap();
    assert!(val.x > title.x, "the value after its title");
    let t = texts(&nc(json!({"title": {"show": false}, "detail": {"show": false}})));
    assert!(
        !t.iter()
            .any(|r| r.text == "vs last year" || r.text == "March 2025"),
        "{t:?}"
    );
    assert!(t.iter().any(|r| r.text == "+4.2 %"));
}

/// A funnel label placed after a bar too thin for it keeps the author's colour when a label
/// background is set: the chip is its backdrop, not the page.
#[test]
fn a_funnel_label_outside_its_bar_keeps_its_colour_on_a_chip() {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        text_dump: true,
        ..opts()
    };
    let v = json!([{"name": "c", "type": "funnel", "x": 0, "y": 0, "width": 360, "height": 240,
        "data": data(json!([{"name": "Stage", "role": "Category", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Y", "kind": "measure"}]),
                     json!([["Lead", 90000.0], ["Won", 217.0]])),
        "format": {"labels": {"show": true, "color": "#C00000", "display_units": 1, "background": true,
                              "background_color": "#FFFF00", "background_transparency": 0}}}]);
    let img = render_page(&snap(v), 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
    let Some(label) = img.texts.iter().find(|r| r.text == "217") else {
        panic!(
            "no label: {:?}",
            img.texts.iter().map(|r| &r.text).collect::<Vec<_>>()
        );
    };
    assert_eq!(label.color, Rgb(0xC0, 0, 0), "{label:?}");
}

/// Power BI Desktop 2.160.1151.0 marks a combo's secondary axis ticks with short strokes inside
/// the plot while the value axis gridlines are on, whatever colour the axis labels take (white
/// labels keep them), and draws none with the gridlines off (`gridlineShow` false).
#[test]
fn combo_secondary_ticks_follow_the_gridlines() {
    let fonts = FontBook::bundled_only();
    let o = RenderOptions {
        text_dump: true,
        ..opts()
    };
    let ticks = |f: Value| -> usize {
        let mut doc = combo(&[0.4, -0.3, 0.2, 0.1]);
        doc["report"]["pages"][0]["visuals"][0]["format"] = f;
        let img = render_page(&doc, 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap();
        // the right axis labels start 9 px right of the plot; the strokes end at the plot's edge
        let lx = img
            .texts
            .iter()
            .filter(|r| r.x > 480.0)
            .map(|r| r.x)
            .fold(f32::MAX, f32::min);
        assert!(lx < f32::MAX, "no right axis labels");
        let s = img.scale;
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let (x0, x1) = (((lx - 16.0) * s) as u32, ((lx - 8.0) * s) as u32);
        (0..pm.height())
            .flat_map(|y| (x0..x1).map(move |x| (x, y)))
            .filter(|(x, y)| {
                pm.pixel(*x, *y)
                    .is_some_and(|p| p.red() < 245 || p.green() < 245 || p.blue() < 245)
            })
            .count()
    };
    let white = json!({"y2_axis": {"labels_color": "#FFFFFF"}});
    assert!(
        ticks(white) > 0,
        "white labels keep the strokes while the gridlines show"
    );
    let off = json!({"y_axis": {"gridlines": false}, "y2_axis": {"labels_color": "#FFFFFF"}});
    assert_eq!(ticks(off), 0, "no strokes without gridlines");
}

/// A column chart with both axes hidden lays its categories edge to edge, as Power BI Desktop
/// 2.160.1151.0 does (no outer padding: on a 92 × 40 visual it shows four of five regions,
/// about 21.6 px each, and scrolls to the fifth); with the axes it keeps its outer padding.
#[test]
fn a_column_chart_without_axes_lays_its_bars_edge_to_edge() {
    let rows = json!([["A", 30.0], ["B", 50.0], ["C", 70.0], ["D", 60.0], ["E", 40.0]]);
    let bars = |w: f64, h: f64, hide: bool| -> Vec<(u32, u32)> {
        let format = if hide {
            json!({"x_axis": {"show": false}, "y_axis": {"show": false}, "title": {"show": false}})
        } else {
            json!({"title": {"show": false}})
        };
        let v = json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": w, "height": h,
            "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Y", "kind": "measure"}]), rows.clone()),
            "format": format}]);
        let img = render(&snap(v));
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let s = img.scale;
        let coloured = |x: u32| {
            (0..((h as f32 * s) as u32)).any(|y| {
                pm.pixel(x, y).is_some_and(|p| {
                    let (r, g, b) = (p.red(), p.green(), p.blue());
                    r.max(g).max(b) - r.min(g).min(b) > 60
                })
            })
        };
        let mut out = Vec::new();
        let mut start = None;
        for x in 0..=((w as f32 * s) as u32) {
            match (coloured(x), start) {
                (true, None) => start = Some(x),
                (false, Some(a)) => {
                    out.push((a, x));
                    start = None;
                }
                _ => {}
            }
        }
        out
    };
    let small = bars(92.0, 40.0, true);
    assert_eq!(small.len(), 4, "{small:?}");
    // the first bar starts at the plot's edge, the visual's padding only
    // (Desktop: 5.3 px on a 200 × 150 visual, the last bar ending 6 px before its edge)
    let shown = bars(200.0, 150.0, true);
    let s = opts().scale;
    assert!(shown.first().is_some_and(|b| (b.0 as f32) < 8.0 * s), "{shown:?}");
    assert!(
        shown.last().is_some_and(|b| (b.1 as f32) > 192.0 * s),
        "{shown:?}"
    );
}

/// Power BI Desktop 2.160.1151.0 (2026-12-04, a stacked column bridge chart whose cost and total
/// series ask for `labelPosition` OutsideEnd): a stacked chart has no position outside its
/// segments, so Desktop drew those labels in the middle of each segment, as with no position.
#[test]
fn stacked_labels_asked_outside_are_drawn_in_their_segment() {
    let ys = |pos: &str| {
        let v = json!([{"name": "w", "type": "columnChart", "x": 0, "y": 0, "width": 600, "height": 320,
            "data": data(json!([{"name": "Step", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Base", "role": "Y", "kind": "measure"},
                                {"name": "Cost", "role": "Y", "kind": "measure"}]),
                         json!([["a", 0.0, 90.0], ["b", 50.0, 40.0], ["c", 20.0, 30.0]])),
            "format": {"labels": {"show": true, "position": pos}, "legend": {"show": false}}}]);
        let mut out: Vec<(String, i32)> = texts(&snap(v))
            .into_iter()
            .filter(|r| ["90", "40", "30", "50", "20"].contains(&r.text.as_str()))
            .map(|r| (r.text, r.y.round() as i32))
            .collect();
        out.sort();
        out
    };
    let centre = ys("insideCenter");
    assert!(centre.len() >= 5, "{centre:?}");
    assert_eq!(ys("outsideEnd"), centre);
}

/// Power BI Desktop 2.160.1151.0 (2026-12-04): a stacked segment gets its label when it is at
/// least the label's text box high, about 1.0 times the font size in the default label font and
/// 1.3 times in Segoe UI (a 14 px segment with 12 px Segoe UI labels had none).
#[test]
fn stacked_segment_labels_need_the_text_box_of_their_font() {
    let mut seen = [false; 4];
    for h in (150..=330).step_by(4) {
        for family in [
            None,
            Some("'Segoe UI', wf_segoe-ui_normal, helvetica, arial, sans-serif"),
        ] {
            let mut labels = json!({"show": true, "font_size": 9});
            if let Some(f) = family {
                labels["font_family"] = json!(f);
            }
            let v = json!([{"name": "s", "type": "columnChart", "x": 0, "y": 0, "width": 300, "height": h,
                "data": data(json!([{"name": "Team", "role": "Category", "kind": "column", "data_type": "string"},
                                    {"name": "Stay", "role": "Y", "kind": "measure"},
                                    {"name": "Left", "role": "Y", "kind": "measure"}]),
                             json!([["a", 93, 7]])),
                "format": {"labels": labels, "legend": {"show": false}}}]);
            let s = snap(v);
            // the small segment's height, from the hit map
            let seg = render_hits(&s)
                .hits
                .iter()
                .filter_map(|x| match x.shape {
                    hits::HitShape::Rect { w, h, .. } if w > 20.0 && h < 40.0 => Some(h),
                    _ => None,
                })
                .fold(f32::MAX, f32::min);
            let shown = texts(&s).iter().any(|r| r.text == "7");
            let least = if family.is_some() { 1.3 * 12.0 } else { 12.0 };
            let k = usize::from(family.is_some()) * 2;
            if seg < least - 0.5 {
                assert!(!shown, "{family:?}: {seg} px segment labelled");
                seen[k] = true;
            } else if seg > least + 0.5 && seg < 40.0 {
                assert!(shown, "{family:?}: {seg} px segment unlabelled");
                seen[k + 1] = true;
            }
        }
    }
    assert!(seen.iter().all(|s| *s), "{seen:?}");
}

/// Power BI Desktop 2.160.1151.0 (2026-12-04): inside-end labels of clustered columns 33 px wide
/// ("88,5%", 8 pt, 29 px of text) were cut to "88,…"; the same chart 900 px wide (43 px columns)
/// drew them whole, and so did labels of 21 px in the 33 px columns. A label has the column's
/// width less a margin on each side.
#[test]
fn inside_column_labels_keep_a_margin_to_the_column_edges() {
    let labels = |w: f64| {
        let rows: Vec<Value> = ["a", "b", "c", "d"]
            .iter()
            .map(|c| json!([c, 0.885, 0.911, 0.984]))
            .collect();
        let m = |n: &str| json!({"name": n, "role": "Y", "kind": "measure", "format_string": "0.0%"});
        let v = json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": w, "height": 210,
            "data": data(json!([{"name": "Line", "role": "Category", "kind": "column", "data_type": "string"},
                                m("A"), m("P"), m("Q")]), Value::Array(rows)),
            "format": {"labels": {"show": true, "position": "insideEnd", "font_size": 8},
                       "legend": {"show": false}, "y_axis": {"show": false}}}]);
        texts(&snap(v))
            .into_iter()
            .map(|r| r.text)
            .filter(|t| t.contains('%') || t.contains('…'))
            .collect::<Vec<_>>()
    };
    let narrow = labels(640.0);
    assert!(
        narrow.len() == 12 && narrow.iter().all(|t| t.ends_with('…')),
        "{narrow:?}"
    );
    let wide = labels(900.0);
    assert!(
        wide.len() == 12 && wide.iter().all(|t| t.ends_with('%')),
        "{wide:?}"
    );
}

/// Power BI Desktop 2.160.1151.0 (2026-12-04): the data labels of 100 % stacked bar and column
/// charts were white and 10.8 px whatever the visual set (a colour for the whole visual or per
/// series, a font size), where a stacked bar chart with the same objects drew them as set.
#[test]
fn hundred_percent_charts_draw_white_labels_of_their_own_size() {
    let label_of = |t: &str| {
        let v = json!([{"name": "s", "type": t, "x": 0, "y": 0, "width": 600, "height": 240,
            "data": data(json!([{"name": "Line", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "A", "role": "Y", "kind": "measure", "format_string": "0%"},
                                {"name": "B", "role": "Y", "kind": "measure", "format_string": "0%"}]),
                         json!([["a", 0.7, 0.3], ["b", 0.6, 0.4]])),
            "format": {"labels": {"show": true, "color": "#101214", "font_size": 9, "precision": 0},
                       "series_labels": [{"column": 1, "color": "#101214"}],
                       "legend": {"show": false}}}]);
        texts(&snap(v))
            .into_iter()
            .find(|r| r.text == "70%")
            .map(|r| (r.color, (r.size * 10.0).round() / 10.0))
    };
    assert_eq!(
        label_of("hundredPercentStackedBarChart"),
        Some((Rgb::WHITE, 10.8))
    );
    assert_eq!(
        label_of("hundredPercentStackedColumnChart"),
        Some((Rgb::WHITE, 10.8))
    );
    let (c, px) = label_of("barChart").unwrap();
    assert_eq!(c, Rgb(0x10, 0x12, 0x14));
    assert_eq!(px, 12.0);
}

/// Power BI Desktop 2.160.1151.0 (2026-12-04): a BIcraft Spec visual drawn in containers 8, 10,
/// 12, 14, 16 and 20 px tall (the same full-height spec, no padding): the 8 px one showed
/// nothing, the next ones only their lower part, the drawing pushed down by about 17.3 px less
/// the height and cut at the container's bottom; 20 px and taller were whole.
#[test]
fn a_short_bicraft_visual_shows_only_the_lower_part_desktop_shows() {
    let red_rows = |h: f64| {
        let v = json!({"name": "s", "type": "bicraftSpecVisual7F3A9C2E5B1D4E6F8A0C2B4D",
            "x": 0, "y": 0, "width": 200, "height": h,
            "spec": {"version": 1, "padding": 0, "legend": false,
                     "x": {"scale": "linear", "min": 0, "max": 1, "axis": false, "grid": false},
                     "y": {"scale": "linear", "min": 0, "max": 1, "axis": false, "grid": false},
                     "marks": [{"type": "rect", "x": {"value": 0}, "x2": {"value": 1},
                                "y": {"value": 0}, "y2": {"value": 1}, "color": "#FF0000"},
                               {"type": "rule", "x": "value", "color": "#000000"}]},
            "fields": [{"role": "values", "kind": "measure", "name": "T"}],
            "format": {"title": {"show": false}, "padding": {"top": 0, "bottom": 0, "left": 0, "right": 0}},
            "data": data(json!([{"name": "T", "role": "values", "kind": "measure"}]), json!([[0.5]]))});
        let fonts = FontBook::bundled_only();
        let o = RenderOptions { raw: true, ..opts() };
        let img = render_page(
            &snap(json!([v])),
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &fonts,
            &o,
        )
        .unwrap();
        (0..h as usize)
            .filter(|y| {
                let i = (y * img.width as usize + 50) * 4;
                img.rgba[i] > 200 && img.rgba[i + 1] < 80
            })
            .collect::<Vec<usize>>()
    };
    assert!(red_rows(8.0).is_empty(), "{:?}", red_rows(8.0));
    let twelve = red_rows(12.0);
    assert!(!twelve.is_empty() && twelve.iter().all(|y| *y >= 5), "{twelve:?}");
    assert_eq!(red_rows(24.0).first(), Some(&0));
}

/// A legend row aligned right ends a few pixels before the visual's edge; its last entry is drawn
/// whenever it fits, however short its label (the supply chain template's `TopRight` legend of
/// "A", "B", "C" lost its "C"; Power BI Desktop 2.160.1151.0 drew all three).
#[test]
fn a_right_aligned_legend_draws_every_entry_that_fits() {
    let v = json!([{"name": "abc", "type": "barChart", "x": 0, "y": 0, "width": 372, "height": 144,
        "data": data(json!([{"name": "Metric", "role": "Category", "kind": "column", "data_type": "string"},
                            {"name": "Class", "role": "Series", "kind": "column", "data_type": "string"},
                            {"name": "Share", "role": "Y", "kind": "measure", "format_string": "0%"}]),
                     json!([["SKUs", "A", 0.19], ["SKUs", "B", 0.28], ["SKUs", "C", 0.53],
                            ["Value", "A", 0.8], ["Value", "B", 0.15], ["Value", "C", 0.05]])),
        "format": {"legend": {"show": true, "position": "TopRight", "title": false},
                   "y_axis": {"show": false}}}]);
    let t: Vec<String> = texts(&snap(v)).into_iter().map(|r| r.text).collect();
    for k in ["A", "B", "C"] {
        assert!(t.iter().any(|x| x == k), "{k} missing from {t:?}");
    }
}

/// Inside labels of columns keep a margin of more than 6.4 px to the column's edges (the plant
/// template's cut labels) but of at most 7.2 px: Power BI Desktop 2.160.1151.0 drew the people
/// template's two-digit labels (12.9 px at 9 pt) whole in its 20.2 px stacked columns.
#[test]
fn two_digit_labels_fit_a_column_seven_pixels_wider() {
    let rows: Vec<Value> = (0..12)
        .map(|i| json!([format!("m{i:02}"), 10 + i % 3, 10 + i % 2]))
        .collect();
    // 386 px: the template's 376 px visual plus the 5 px padding on each side the default
    // theme keeps and the template's theme sets to 0, so the columns are 20.2 px wide
    let v = json!([{"name": "flow", "type": "columnChart", "x": 0, "y": 0, "width": 386, "height": 256,
        "data": data(json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
                            {"name": "Joiners", "role": "Y", "kind": "measure", "format_string": "0"},
                            {"name": "Leavers", "role": "Y", "kind": "measure", "format_string": "0"}]),
                     Value::Array(rows)),
        "format": {"labels": {"show": true, "font_size": 9}, "legend": {"show": false},
                   "y_axis": {"show": false}, "x_axis": {"inner_padding": 30}}}]);
    let t: Vec<String> = texts(&snap(v)).into_iter().map(|r| r.text).collect();
    assert!(!t.iter().any(|x| x.contains('…')), "{t:?}");
    assert!(
        t.iter()
            .filter(|x| x.len() == 2 && x.parse::<i32>().is_ok())
            .count()
            >= 20,
        "{t:?}"
    );
}

/// A five-region column chart, `w` × `h`, with the given format, as a decoded image.
fn region_columns(
    w: f64,
    h: f64,
    labels: [&str; 5],
    vals: [f64; 5],
    format: Value,
) -> (tiny_skia::Pixmap, f32) {
    let rows: Vec<Value> = labels.iter().zip(vals).map(|(l, v)| json!([l, v])).collect();
    let v = json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": w, "height": h,
        "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Y", "kind": "measure"}]), json!(rows)),
        "format": format}]);
    let img = render(&snap(v));
    (tiny_skia::Pixmap::decode_png(&img.png).unwrap(), img.scale)
}

/// A coloured (bar) pixel, not a grey of the axes, gridlines or scroll bar.
fn is_bar(p: tiny_skia::PremultipliedColorU8) -> bool {
    let (r, g, b) = (p.red(), p.green(), p.blue());
    r.max(g).max(b) - r.min(g).min(b) > 60
}

/// A grey pixel that is not the white page.
fn is_grey(p: tiny_skia::PremultipliedColorU8) -> bool {
    let (r, g, b) = (p.red(), p.green(), p.blue());
    r.max(g).max(b) - r.min(g).min(b) < 8 && r < 250
}

const REGIONS: [&str; 5] = ["A", "B", "C", "D", "E"];

/// Power BI Desktop 2.160.1151.0 (2026-12-04): a small column chart with both axes hidden draws
/// a darker scroll bar thumb (about #707070) than the light one beside an axis.
#[test]
fn a_column_chart_without_axes_scrolls_with_a_dark_thumb() {
    let hidden = json!({"x_axis": {"show": false}, "y_axis": {"show": false}, "title": {"show": false}});
    let (pm, s) = region_columns(92.0, 40.0, REGIONS, [30.0, 50.0, 70.0, 60.0, 40.0], hidden);
    // the scroll bar is the grey band under the columns: its darkest grey is the thumb, its
    // lightest the track
    let greys: Vec<u8> = (0..pm.height())
        .flat_map(|y| (0..pm.width()).map(move |x| (x, y)))
        .filter_map(|(x, y)| pm.pixel(x, y).filter(|p| is_grey(*p)).map(|p| p.red()))
        .collect();
    let thumb = greys.iter().copied().min();
    let track = greys.iter().copied().max();
    assert!(
        thumb.zip(track).is_some_and(|(a, b)| a + 40 < b),
        "{thumb:?} {track:?} (scale {s})"
    );
    // darker than the thumb drawn beside an axis (#C4C4C4)
    assert!(thumb.is_some_and(|t| t < 0xa0), "{thumb:?}");
}

/// Power BI Desktop 2.160.1233.0 (2026-12-13, `oracle-gen charts`, page Bare; docs/dev/render.md
/// "Bar width and category gap"): a column chart with both axes and the title hidden puts its plot's top 14 px
/// below the visual's top at every size, and its bottom 6 px above the visual's bottom, or 6 px
/// above its 10 px scroll bar, which ends 5 px above the bottom. Each row: the visual's width and
/// height, then the tallest column's top and the columns' bottom Desktop drew (values 40, 60,
/// 100, 80, 20, so the tallest reaches the plot's top).
const BARE_PLOTS: [(f64, f64, f32, f32); 6] = [
    (92.0, 40.0, 14.0, 19.0),
    (140.0, 40.0, 14.0, 34.0),
    (184.0, 80.0, 14.0, 74.0),
    (200.0, 150.0, 14.0, 144.0),
    (300.0, 200.0, 14.0, 194.0),
    (92.0, 60.0, 14.0, 39.0),
];

#[test]
fn a_column_chart_without_axes_has_desktops_plot_top_and_bottom() {
    let hidden = json!({"x_axis": {"show": false}, "y_axis": {"show": false}, "title": {"show": false}});
    for (w, h, top, bottom) in BARE_PLOTS {
        let (pm, s) = region_columns(w, h, REGIONS, [40.0, 60.0, 100.0, 80.0, 20.0], hidden.clone());
        let rows: Vec<u32> = (0..pm.height())
            .filter(|&y| (0..pm.width()).any(|x| pm.pixel(x, y).is_some_and(is_bar)))
            .collect();
        let got = rows
            .first()
            .zip(rows.last())
            .map(|(a, b)| (*a as f32 / s, (*b + 1) as f32 / s));
        assert!(
            got.is_some_and(|(a, b)| (a - top).abs() <= 1.0 && (b - bottom).abs() <= 1.0),
            "{w} × {h}: columns from {got:?}, Desktop {top} to {bottom}"
        );
    }
    // the 92 × 40 visual keeps its four columns
    let (pm, _) = region_columns(92.0, 40.0, REGIONS, [40.0, 60.0, 100.0, 80.0, 20.0], hidden);
    let mut runs = 0;
    let mut inside = false;
    for x in 0..pm.width() {
        let bar = (0..pm.height()).any(|y| pm.pixel(x, y).is_some_and(is_bar));
        if bar && !inside {
            runs += 1;
        }
        inside = bar;
    }
    assert_eq!(runs, 4, "four of five columns on 92 × 40");
}

/// Power BI Desktop 2.160.1151.0 (2026-12-04): with both axes hidden a column chart draws no
/// gridlines.
#[test]
fn a_column_chart_without_axes_has_no_gridlines() {
    let vals = [30.0, 50.0, 100.0, 60.0, 40.0];
    let red = |show: bool| {
        let format = json!({"x_axis": {"show": show}, "title": {"show": false},
            "y_axis": {"show": show, "gridline_color": "#FF0000"},
            "series_colors": [{"column": 1, "color": "#1060A0"}]});
        let (pm, _) = region_columns(200.0, 150.0, REGIONS, vals, format);
        // a gridline on a half pixel blends to pink
        pm.pixels()
            .iter()
            .filter(|p| p.red() > 200 && p.green() < 200 && p.red() - p.green() > 50)
            .count()
    };
    assert!(red(true) > 100, "gridlines beside the axes: {}", red(true));
    assert_eq!(red(false), 0, "no gridlines without axes");
}

/// Power BI Desktop 2.160.1151.0 (2026-12-04): with only the value axis hidden, a 200 px column
/// chart of five regions whose names are turned puts its first column 23 px from the visual's
/// edge (BIcraft kept 8 px beyond the first name and put it at 32 px).
#[test]
fn a_hidden_value_axis_keeps_no_margin_beyond_the_first_category_name() {
    let names = ["Europe", "Americas", "Asia", "Africa", "Oceania"];
    let vals = [30.0, 50.0, 70.0, 60.0, 40.0];
    let first = |format: Value| {
        let (pm, s) = region_columns(200.0, 150.0, names, vals, format);
        (0..pm.width())
            .find(|&x| (0..pm.height()).any(|y| pm.pixel(x, y).is_some_and(is_bar)))
            .map(|x| x as f32 / s)
    };
    let hidden = first(json!({"y_axis": {"show": false}, "title": {"show": false}}));
    assert!(hidden.is_some_and(|x| (x - 23.0).abs() <= 1.0), "{hidden:?}");
}

/// A visual whose query fails as a whole (`data.error`: a visual calculation with an error, a
/// legend with a second value, a calculation group over whole sparklines) draws its error state,
/// not its data, as Power BI Desktop 2.160.1233.0 shows the whole visual in error
/// (docs/formats/visual-calculations.md "What Desktop shows"): BIcraft's own words from the UI
/// strings, the calculation named; the visual's status is `error`.
#[test]
fn a_visual_in_error_draws_its_error_state_not_its_data() {
    let mut d = cat_val();
    d["error"] = json!({"kind": "visual_calculation", "name": "Running", "reason": "an error in a cell"});
    let v = json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 240,
        "format": {"title": {"show": false}}, "data": d}]);
    let mut s = snap(v);
    s["ui"] = json!({"strings_language": "fr", "strings": {
        "visual_error": "Ce visuel ne peut pas afficher ses données",
        "visual_error_calculation": "Le calcul visuel {0} contient une erreur."}});
    let got: Vec<String> = texts(&s).into_iter().map(|r| r.text).collect();
    let all = got.join(" ");
    assert!(all.contains("Ce visuel ne peut pas"), "{got:?}");
    assert!(all.contains("Running"), "{got:?}");
    assert!(!got.iter().any(|t| t == "North"), "the data is drawn: {got:?}");
    let img = render(&s);
    assert_eq!(img.visuals.first().map(|n| n.status), Some("error"));
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    assert!(!pm.pixels().iter().any(|p| is_bar(*p)), "bars are drawn");
    // without the error the same data draws its bars
    let v = json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 240,
        "format": {"title": {"show": false}}, "data": cat_val()}]);
    let pm = tiny_skia::Pixmap::decode_png(&render(&snap(v)).png).unwrap();
    assert!(pm.pixels().iter().any(|p| is_bar(*p)));
}

/// A visual one of whose measures DAX gives an error for says which and why, in the words of the UI
/// where it has some, and draws no value.
#[test]
fn a_measure_in_error_is_named_with_its_reason() {
    let said = |error: Value| {
        let v = json!([{"name": "c", "type": "tableEx", "x": 0, "y": 0, "width": 700, "height": 240,
            "format": {"title": {"show": false}},
            "fields": [{"role": "Values", "field": "T[G]"}, {"role": "Values", "field": "[Margin]"}],
            "data": {"status": "error", "reason": "r", "error": error}}]);
        let mut s = snap(v);
        s["ui"] = json!({"strings_language": "fr", "strings": {
            "visual_error_measure": "La mesure {0} contient une erreur : {1}",
            "visual_error_by_zero": "divisée par zéro."}});
        assert_eq!(render(&s).visuals.first().map(|n| n.status), Some("error"));
        let got: Vec<String> = texts(&s).into_iter().map(|r| r.text).collect();
        got.join(" ")
    };
    let mut e =
        json!({"kind": "measure", "name": "Margin {1}", "why": "division by zero", "cause": "by_zero"});
    let all = said(e.clone());
    assert!(
        all.contains("La mesure Margin {1} contient une erreur : divisée par zéro."),
        "{all}"
    );
    assert!(!all.contains("made-up") && !all.contains("Total"), "{all}");
    // an error the UI has no words for is told as it is
    e["cause"] = Value::Null;
    e["why"] = json!("SQRT() of a negative number");
    assert!(said(e.clone()).contains("SQRT() of a negative number"));
    e["kind"] = json!("value");
    assert!(said(e).contains("Margin {1} has an error: SQRT()"));
}

/// What Power BI Desktop 2.161.732.0 drew of the render test report (docs/dev/render.md, "Recorded readings").
fn rendertest_rec() -> Value {
    serde_json::from_str(include_str!("../tests/desktop/rendertest.json")).unwrap()
}

fn rec_color(v: &Value) -> Rgb {
    Rgb::from_value(v).unwrap()
}

/// A snapshot of `visuals` under one of the recorded themes (its background, foreground, data
/// colours and sentiment colours).
fn under_theme(th: &Value, visuals: Value) -> Value {
    let mut s = snap(visuals);
    s["report"]["theme"] = json!({"background": th["background"],
        "foreground": th.get("foreground").cloned().unwrap_or(json!("#242424")),
        "data_colors": th["fills"], "good": th["good"], "bad": th["bad"]});
    s
}

/// Automatic data labels inside bars, columns, funnel stages and treemap tiles take the theme's
/// background colour on every fill, as Desktop drew them: white on the Fluent 2 theme's fills
/// (3.35:1 on #118DFF), #1E2130 over a dark theme's light fills.
#[test]
fn inside_labels_take_the_themes_background_as_desktop_does() {
    let rec = rendertest_rec();
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Cost", "role": "Y", "kind": "measure"}]);
    let rows = json!([["a", 323, 411], ["b", 407, 353]]);
    let one = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                     {"name": "Total", "role": "Y", "kind": "measure"}]);
    let one_rows = json!([["a", 323], ["b", 407]]);
    for th in rec["themes"].as_array().unwrap() {
        let want = rec_color(&th["inside_label"]);
        let name = &th["name"];
        for ty in ["stackedBarChart", "columnChart", "clusteredColumnChart"] {
            let s = under_theme(
                th,
                json!([{"name": "s", "type": ty, "x": 0, "y": 0, "width": 600, "height": 330,
                    "data": data(cols.clone(), rows.clone()),
                    "format": {"labels": {"show": true, "position": "insideCenter"}}}]),
            );
            let runs = texts(&s);
            for v in ["323", "411"] {
                let got: Vec<Rgb> = runs.iter().filter(|r| r.text == v).map(|r| r.color).collect();
                assert_eq!(got, vec![want], "{name} {ty} {v}");
            }
        }
        let funnel = under_theme(
            th,
            json!([{"name": "f", "type": "funnel", "x": 0, "y": 0, "width": 600, "height": 330,
                "data": data(one.clone(), one_rows.clone())}]),
        );
        let values: Vec<Rgb> = texts(&funnel)
            .iter()
            .filter(|r| r.text == "323" || r.text == "407")
            .map(|r| r.color)
            .collect();
        assert_eq!(values, vec![want, want], "{name} funnel");
        let treemap = under_theme(
            th,
            json!([{"name": "t", "type": "treemap", "x": 0, "y": 0, "width": 600, "height": 330,
                "data": data(one.clone(), one_rows.clone())}]),
        );
        let tiles: Vec<Rgb> = texts(&treemap)
            .iter()
            .filter(|r| r.text == "a" || r.text == "b")
            .map(|r| r.color)
            .collect();
        assert_eq!(tiles, vec![want, want], "{name} treemap");
    }
}

/// A met KPI's value and its trend area, and a waterfall's increases and decreases, take the
/// theme's `good` and `bad` colours, as Desktop drew them in the Fluent 2 theme (#9FD89F over a
/// #ECF7EC area: under 4.5:1, Desktop's own colours) and in a dark theme.
#[test]
fn kpis_and_waterfalls_take_the_themes_sentiment_colours() {
    let rec = rendertest_rec();
    let kpi = json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 400, "height": 300,
        "fields": [{"role": "Indicator", "kind": "measure", "table": "Sales", "name": "Total"},
                   {"role": "TrendLine", "kind": "column", "table": "Sales", "name": "Month"},
                   {"role": "Goal", "kind": "measure", "table": "Sales", "name": "Goal"}],
        "data": data(json!([{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Indicator", "kind": "measure"},
                            {"name": "Goal", "role": "Goal", "kind": "measure"}]),
                     json!([["a", 70000.0, 70000.0], ["b", 78273.69, 74360.0]]))}]);
    let fall = json!([{"name": "w", "type": "waterfallChart", "x": 0, "y": 0, "width": 600, "height": 330,
        "data": cat_val()}]);
    for th in rec["themes"].as_array().unwrap() {
        let name = &th["name"];
        let s = under_theme(th, kpi.clone());
        let value: Vec<Rgb> = texts(&s)
            .iter()
            .filter(|r| r.text.starts_with("78"))
            .map(|r| r.color)
            .collect();
        assert_eq!(value, vec![rec_color(&th["kpi_value"])], "{name} KPI value");
        if let Some(area) = th.get("kpi_area") {
            assert!(
                count_color(&render(&s), rec_color(area)) > 1000,
                "{name} KPI area"
            );
        }
        let img = render(&under_theme(th, fall.clone()));
        for k in ["waterfall_increase", "waterfall_decrease"] {
            assert!(count_color(&img, rec_color(&th[k])) > 200, "{name} {k}");
        }
    }
}

/// A page navigator under the Fluent 2 base theme, and with a dark theme over it, its styles not
/// set: Desktop's buttons in the theme's background outlined #D1D1D1 with regular 14 px text in
/// its foreground, the current page filled with the first data colour darkened (#0A5599 under
/// Fluent 2) and its text in the background, no accent bar.
#[test]
fn a_fluent2_page_navigator_draws_desktops_buttons() {
    let rec = rendertest_rec();
    let n = &rec["page_navigator"];
    let px = n["text_px"].as_f64().unwrap() as f32;
    for nt in n["themes"].as_array().unwrap() {
        let th = rec["themes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == nt["theme"])
            .unwrap();
        let name = &nt["theme"];
        let mut s = under_theme(
            th,
            json!([{"name": "nv", "type": "pageNavigator", "x": 0, "y": 0, "width": 600, "height": 60}]),
        );
        s["report"]["pages"] = json!([
            s["report"]["pages"][0].clone(),
            {"name": "p2", "display_name": "Other", "width": 640, "height": 360, "visuals": []}
        ]);
        s["report"]["theme"]["fluent2"] = json!(true);
        let runs = texts(&s);
        let run = |t: &str| runs.iter().find(|r| r.text == t).unwrap();
        for (t, color) in [("Page 1", &nt["selected_text"]), ("Other", &nt["text"])] {
            assert_eq!(run(t).color, rec_color(color), "{name} {t}");
            assert_eq!(run(t).weight, 400, "{name} {t}");
            assert!((run(t).size - px).abs() < 0.5, "{name} {t}: {}", run(t).size);
        }
        let img = render(&s);
        for k in ["selected_fill", "fill"] {
            assert!(count_color(&img, rec_color(&nt[k])) > 1000, "{name} {k}");
        }
        assert!(
            count_color(&img, rec_color(&nt["outline"])) > 100,
            "{name} outline"
        );
    }
}

/// Under the Fluent 2 base theme's shown subtitle, an automatic title with a "by" part is split
/// (the KPI's "Total and Goal" / "by Date"); one without (a gauge's "Margin %", a filled map's
/// "Country and Region") is drawn once, with no subtitle, as Desktop drew them.
#[test]
fn an_automatic_title_without_a_by_part_draws_no_subtitle() {
    let rec = rendertest_rec();
    for case in rec["subtitles"]["cases"].as_array().unwrap() {
        let v = json!({"name": "c", "type": case["type"], "x": 0, "y": 0, "width": 440, "height": 250,
            "auto_title": case["auto_title"], "data": cat_val(),
            "format": {"title": {"show": true}, "subtitle": {"show": true}}});
        let runs: Vec<String> = texts(&snap(json!([v]))).into_iter().map(|r| r.text).collect();
        let title = case["title"].as_str().unwrap();
        assert_eq!(runs.iter().filter(|t| *t == title).count(), 1, "{case}: {runs:?}");
        if let Some(sub) = case["subtitle"].as_str() {
            assert!(runs.iter().any(|t| t == sub), "{case}: {runs:?}");
        }
    }
}

/// The recorded marks of Desktop's Fluent 2 look (tests/desktop/rendertest.json `fluent2_marks`)
/// and the Fluent 2 theme they were drawn in.
fn fluent2_rec() -> (Value, Value) {
    let rec = rendertest_rec();
    let th = rec["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "fluent2")
        .unwrap()
        .clone();
    (rec["fluent2_marks"].clone(), th)
}

/// `visuals` under the Fluent 2 base theme (`fluent2`), or under the same theme without it.
fn fluent2_snap(th: &Value, visuals: Value, fluent2: bool) -> Value {
    let mut s = under_theme(th, visuals);
    s["report"]["theme"]["fluent2"] = json!(fluent2);
    s
}

/// Where a segment of one data colour meets one of another along a line of pixels (a pixel
/// column or row of `img`, `upright`): for each meeting, the lightest relative luminance of the
/// at most 3 pixels between them (0 when they touch).
fn segment_meetings(img: &PageImage, fills: &[Rgb], upright: bool) -> Vec<f32> {
    let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
    let (w, h) = (pm.width(), pm.height());
    let at = |a: u32, b: u32| {
        let p = if upright { pm.pixel(a, b) } else { pm.pixel(b, a) }.unwrap();
        Rgb(p.red(), p.green(), p.blue())
    };
    let fill_of = |c: Rgb| {
        fills
            .iter()
            .position(|f| c.0.abs_diff(f.0) < 12 && c.1.abs_diff(f.1) < 12 && c.2.abs_diff(f.2) < 12)
    };
    let (lines, len) = if upright { (w, h) } else { (h, w) };
    let mut out = Vec::new();
    for a in 0..lines {
        let mut last: Option<(usize, u32)> = None;
        for b in 0..len {
            let Some(k) = fill_of(at(a, b)) else { continue };
            if let Some((j, e)) = last
                && j != k
                && b - e <= 4
            {
                out.push((e + 1..b).map(|t| at(a, t).lum()).fold(0.0f32, f32::max));
            }
            last = Some((k, b));
        }
    }
    out
}

/// Stacked columns and bars under the Fluent 2 base theme leave Desktop's 1 px white gap
/// between two segments; without the base theme the segments touch.
#[test]
fn fluent2_stacked_segments_are_parted_by_desktops_gap() {
    let (marks, mut th) = fluent2_rec();
    assert_eq!(rec_color(&marks["stack_gap"]), rec_color(&th["background"]));
    // dark fills, so that a gap partly covering a pixel still reads lighter than both, and
    // unlike each other's edges against the background (black and dark red)
    th["fills"] = json!(["#000000", "#660000"]);
    let fills: Vec<Rgb> = th["fills"].as_array().unwrap().iter().map(rec_color).collect();
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Cost", "role": "Y", "kind": "measure"}]);
    let rows = json!([["a", 323, 411], ["b", 407, 353]]);
    for (ty, upright) in [
        ("columnChart", true),
        ("barChart", false),
        ("hundredPercentStackedColumnChart", true),
    ] {
        for fluent2 in [true, false] {
            let s = fluent2_snap(
                &th,
                json!([{"name": "s", "type": ty, "x": 0, "y": 0, "width": 600, "height": 330,
                    "format": {"title": {"show": false}}, "data": data(cols.clone(), rows.clone())}]),
                fluent2,
            );
            let meet = segment_meetings(&render(&s), &fills, upright);
            assert!(meet.len() > 20, "{ty}: {meet:?}");
            // a gap: a pixel half white or more between them (relative luminance over 0.2);
            // touching: at most the anti-aliased seam, a quarter white (0.07)
            let parted = meet.iter().filter(|l| **l > 0.1).count();
            if fluent2 {
                assert_eq!(parted, meet.len(), "{ty} fluent2: {meet:?}");
            } else {
                assert_eq!(parted, 0, "{ty}: {meet:?}");
            }
        }
    }
}

/// A Fluent 2 shape is outlined in its fill darkened, as Desktop drew #0D6ABF round #118DFF.
#[test]
fn a_fluent2_shape_takes_desktops_outline() {
    let (marks, th) = fluent2_rec();
    let outline = rec_color(&marks["shape_outline"]);
    let fill = rec_color(&marks["shape_fill"]);
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "sh", "type": "shape", "x": 0, "y": 0, "width": 200, "height": 120,
                "shape": {"tile": "rectangle", "line_weight": 3}}]),
            fluent2,
        );
        let img = render(&s);
        assert!(count_color(&img, fill) > 10_000, "fill, fluent2 {fluent2}");
        assert_eq!(
            count_color(&img, outline) > 500,
            fluent2,
            "outline, fluent2 {fluent2}"
        );
    }
}

/// A Fluent 2 page navigator wraps a label too long for its button onto two lines, the second
/// cut with "…", each inside the button, as Desktop drew the render test report's 19 pages.
#[test]
fn a_fluent2_page_navigator_wraps_its_labels_on_two_lines() {
    let (marks, th) = fluent2_rec();
    let lines = marks["navigator_label_lines"].as_u64().unwrap() as usize;
    let long = "Ribbon waterfall funnel scatter and more words";
    for fluent2 in [true, false] {
        let mut s = fluent2_snap(
            &th,
            json!([{"name": "nv", "type": "pageNavigator", "x": 0, "y": 0, "width": 240, "height": 60}]),
            fluent2,
        );
        s["report"]["pages"] = json!([
            s["report"]["pages"][0].clone(),
            {"name": "p2", "display_name": long, "width": 640, "height": 360, "visuals": []}
        ]);
        let runs = texts(&s);
        let parts: Vec<&canvas::TextRun> = runs.iter().filter(|r| r.x >= 100.0).collect();
        let n = if fluent2 { lines } else { 1 };
        assert_eq!(parts.len(), n, "fluent2 {fluent2}: {runs:?}");
        let joined: Vec<&str> = parts.iter().map(|r| r.text.as_str()).collect();
        assert!(
            joined
                .first()
                .is_some_and(|t| long.starts_with(t.trim_end_matches('…'))),
            "{joined:?}"
        );
        assert!(joined.last().is_some_and(|t| t.ends_with('…')), "{joined:?}");
        for r in &parts {
            assert!(r.y >= 0.0 && r.y + r.h <= 60.5 && !r.clipped, "{r:?}");
        }
        if fluent2 {
            assert!(
                parts[0].y + parts[0].h <= parts[1].y + 1.0,
                "the lines overlap: {parts:?}"
            );
        }
    }
}

/// A scatter's last X axis label, centred under the plot's end, stays inside the visual (the
/// render test report's "1,020" was cut by the visual's right edge).
#[test]
fn a_scatters_last_x_label_stays_whole() {
    let s = snap(
        json!([{"name": "s", "type": "scatterChart", "x": 0, "y": 0, "width": 400, "height": 250,
        "format": {"title": {"show": false}},
        "data": data(
            json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                   {"name": "Units", "role": "X", "kind": "measure", "format_string": "#,0"},
                   {"name": "Total", "role": "Y", "kind": "measure"}]),
            json!([["North", 940, 5], ["South", 1012, 9], ["East", 965, 20]]))}]),
    );
    let runs = texts(&s);
    let last = runs
        .iter()
        .filter(|r| r.text.contains(','))
        .max_by(|a, b| a.x.total_cmp(&b.x))
        .unwrap();
    assert!(last.x + last.w <= 400.0 && !last.clipped, "{last:?} in {runs:?}");
}

/// A gauge whose minimum and maximum sit beside its ends keeps room for them: the classic
/// look's "100.0%" was cut by the visual's right edge.
#[test]
fn a_gauges_maximum_beside_its_end_stays_whole() {
    let s = snap(
        json!([{"name": "g", "type": "gauge", "x": 0, "y": 0, "width": 460, "height": 250,
        "data": data(json!([{"name": "Margin %", "role": "Y", "kind": "measure", "format_string": "0.0%"}]),
                     json!([[0.42]]))}]),
    );
    let runs = texts(&s);
    let max = runs.iter().find(|r| r.text == "100.0%").unwrap();
    assert!(max.x + max.w <= 460.0 && !max.clipped, "{max:?}");
}

/// The arc of a gauge takes the fill the report gives it, and the theme's first colour without one.
#[test]
fn a_gauges_arc_takes_its_own_fill() {
    let drawn = |format: Value| {
        let s = snap(
            json!([{"name": "g", "type": "gauge", "x": 0, "y": 0, "width": 460, "height": 250,
            "format": format,
            "data": data(json!([{"name": "Margin %", "role": "Y", "kind": "measure", "format_string": "0%"}]),
                         json!([[0.5]]))}]),
        );
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let own = |p: &&tiny_skia::PremultipliedColorU8| [p.red(), p.green(), p.blue()] == [0xC0, 0x10, 0x70];
        pm.pixels().iter().filter(own).count()
    };
    assert_eq!(drawn(json!({})), 0);
    assert!(drawn(json!({"gauge": {"fill_color": "#C01070"}})) > 5_000);
}

/// A waterfall's steps take the colours the report gives them, each its own.
#[test]
fn a_waterfalls_steps_take_their_own_colours() {
    let s = snap(
        json!([{"name": "w", "type": "waterfallChart", "x": 0, "y": 0, "width": 460, "height": 300,
        "format": {"waterfall": {"increase_color": "#C01070", "decrease_color": "#10A0C0", "total_color": "#705010"}},
        "data": data(json!([{"name": "Line", "role": "Category", "kind": "column"},
                            {"name": "Amount", "role": "Y", "kind": "measure"}]),
                     json!([["Sales", 90.0], ["Costs", -40.0]]))}]),
    );
    let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
    for own in [[0xC0, 0x10, 0x70], [0x10, 0xA0, 0xC0], [0x70, 0x50, 0x10]] {
        let drawn = |p: &&tiny_skia::PremultipliedColorU8| [p.red(), p.green(), p.blue()] == own;
        assert!(pm.pixels().iter().filter(drawn).count() > 1_000, "{own:x?}");
    }
}

/// A scatter chart's scales take the colour of the axes, as every other chart's.
#[test]
fn a_scatters_scales_take_the_colour_of_the_axes() {
    let s = snap(
        json!([{"name": "s", "type": "scatterChart", "x": 0, "y": 0, "width": 460, "height": 300,
        "format": {"x_axis": {"labels_color": "#C01070"}, "y_axis": {"labels_color": "#10A0C0"}},
        "data": data(json!([{"name": "Shop", "role": "Category", "kind": "column"},
                            {"name": "Days", "role": "X", "kind": "measure"},
                            {"name": "Rate", "role": "Y", "kind": "measure"}]),
                     json!([["Lyon", 1.0, 20.0], ["Oslo", 3.0, 40.0], ["Riga", 5.0, 30.0]]))}]),
    );
    let runs = texts(&s);
    for own in [canvas::Rgb(0xC0, 0x10, 0x70), canvas::Rgb(0x10, 0xA0, 0xC0)] {
        let scale = runs.iter().filter(|r| r.color == own);
        assert!(scale.count() >= 2, "{own:?}: {runs:?}");
    }
}

/// The points of a map take the colour the report gives them, those of a legend each their own.
#[test]
fn a_maps_points_take_their_own_colours() {
    let map = |cols: Value, rows: Value, colors: Value| {
        let s = snap(
            json!([{"name": "m", "type": "map", "x": 0, "y": 0, "width": 460, "height": 300,
            "format": {"series_colors": colors}, "data": data(cols, rows)}]),
        );
        tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap()
    };
    // a point is drawn at 85 % over the map: its colour is the strongest there
    let reddest = |pm: &tiny_skia::Pixmap| {
        let p = pm.pixels().iter();
        p.map(|p| i32::from(p.red()) - i32::from(p.green()))
            .max()
            .unwrap()
    };
    let place = json!([{"name": "City", "role": "Category", "kind": "column"},
                       {"name": "Lat", "role": "Y", "kind": "measure"},
                       {"name": "Lon", "role": "X", "kind": "measure"}]);
    let rows = json!([["Lyon", 45.76, 4.84], ["Oslo", 59.9, 10.7]]);
    let plain = map(place.clone(), rows.clone(), json!([]));
    let own = map(place, rows, json!([{"color": "#D01010"}]));
    assert!(reddest(&own) > reddest(&plain) + 60);
}

/// What Power BI Desktop 2.161.732.0 drew of the render test report's layout under the Fluent 2
/// base theme (tests/desktop/rendertest.json `fluent2_layout`, docs/dev/render.md, "Recorded readings").
fn fluent2_layout() -> Value {
    rendertest_rec()["fluent2_layout"].clone()
}

/// Columns and bars under Fluent 2 take Desktop's measured bar width and category step: on 3,
/// 5 and 6 categories and plots from 229 to 1,169 px, columns, bars, a combo's and a
/// waterfall's.
#[test]
fn fluent2_bars_take_desktops_width_and_step() {
    let bars = &fluent2_layout()["bars"];
    let inner = bars["inner"].as_f64().unwrap() as f32;
    for case in bars["cases"].as_array().unwrap() {
        let n = case["n"].as_u64().unwrap() as usize;
        let plot = case["plot"].as_f64().unwrap() as f32;
        let b = crate::axes::Bands::laid(n, plot, inner, crate::axes::MIN_CATEGORY, true);
        let (bar, step) = (
            case["bar"].as_f64().unwrap() as f32,
            case["step"].as_f64().unwrap() as f32,
        );
        assert!((b.bar - bar).abs() < 0.5, "{case}: bar {}", b.bar);
        assert!((b.step - step).abs() < 0.5, "{case}: step {}", b.step);
        // the label at the band's centre, the bar left aligned in the band
        assert!(b.mid(0) - b.x(0) >= b.bar / 2.0, "{case}");
    }
}

/// The base theme's category gap (half the band) reaches the drawing through the format:
/// clustered series under Fluent 2 are parted by a tenth of a bar, as Desktop drew them, and
/// touch in the classic look.
#[test]
fn fluent2_clustered_bars_are_parted_by_desktops_gap() {
    let (_, mut th) = fluent2_rec();
    let gap = fluent2_layout()["bars"]["series_gap"].as_f64().unwrap() as f32;
    th["fills"] = json!(["#000000", "#660000"]);
    let fills: Vec<Rgb> = th["fills"].as_array().unwrap().iter().map(rec_color).collect();
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"},
                      {"name": "Cost", "role": "Y", "kind": "measure"}]);
    let rows = json!([
        ["a", 323, 411],
        ["b", 407, 353],
        ["c", 380, 300],
        ["d", 300, 390],
        ["e", 350, 350],
        ["f", 330, 410]
    ]);
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 600, "height": 330,
                "format": {"title": {"show": false}, "x_axis": {"inner_padding": 50}},
                "data": data(cols.clone(), rows.clone())}]),
            fluent2,
        );
        let meet = segment_meetings(&render(&s), &fills, false);
        assert!(meet.len() > 20, "{meet:?}");
        let parted = meet.iter().filter(|l| **l > 0.1).count();
        assert_eq!(
            parted == meet.len(),
            fluent2,
            "fluent2 {fluent2} (gap {gap}): {meet:?}"
        );
        assert_eq!(parted == 0, !fluent2, "fluent2 {fluent2}: {meet:?}");
    }
}

/// A donut under Fluent 2 writes the total of its values in its hole, as Desktop did ("910K",
/// 28 px semibold in the foreground); the classic look writes none.
#[test]
fn a_fluent2_donut_writes_its_total_in_the_hole() {
    let (_, th) = fluent2_rec();
    let d = &fluent2_layout()["donut"];
    let cols = json!([{"name": "Category", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows = json!([
        ["Accessories", 411349.0],
        ["Bikes", 195349.0],
        ["Clothing", 303349.0]
    ]);
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "d", "type": "donutChart", "x": 0, "y": 0, "width": 400, "height": 330,
                "format": {"title": {"show": false}, "pie": {"inner_radius": 80}},
                "data": data(cols.clone(), rows.clone())}]),
            fluent2,
        );
        let runs = texts(&s);
        let total = runs.iter().find(|r| r.text == d["total_text"]);
        assert_eq!(total.is_some(), fluent2, "fluent2 {fluent2}: {runs:?}");
        if let Some(t) = total {
            assert_eq!(t.size, d["total_px"].as_f64().unwrap() as f32, "{t:?}");
            assert_eq!(u64::from(t.weight), d["total_weight"].as_u64().unwrap(), "{t:?}");
            assert_eq!(t.color, rec_color(&d["total_color"]), "{t:?}");
        }
    }
}

/// A donut of thousands of slices keeps its colours: the lines that part slices of one colour are left out where the
/// slices are thinner than they are (G1192).
#[test]
fn a_donut_of_many_details_keeps_its_colours() {
    let coloured = |products: usize| {
        let mut rows = Vec::new();
        for product in 0..products {
            rows.extend((0..12).map(|d| json!([format!("p{product}"), format!("d{d}"), 10.0])));
        }
        let cols = json!([{"name": "Kind", "role": "Category", "kind": "column", "data_type": "string"},
                          {"name": "Detail", "role": "Series", "kind": "column", "data_type": "string"},
                          {"name": "Total", "role": "Y", "kind": "measure"}]);
        let s = snap(
            json!([{"name": "d", "type": "donutChart", "x": 0, "y": 0, "width": 316, "height": 356,
            "format": {"title": {"show": false}, "labels": {"show": false}},
            "data": data(cols, json!(rows))}]),
        );
        ink(&render(&s))
    };
    let (few, many) = (coloured(3), coloured(500));
    assert!(
        few > 0.02 && many > few * 0.9,
        "{few} of the picture in colour, {many} with many slices"
    );
}

/// The shares of a pie are of all its details, not of the first 60; past the most it draws, it says so (G1193).
#[test]
fn a_pie_of_many_details_gives_each_its_share() {
    let shown = |each: usize| {
        let rows: Vec<Value> = (0..2 * each)
            .map(|i| json!([format!("k{}", i / each), format!("d{i}"), 1.0]))
            .collect();
        let cols = json!([{"name": "Kind", "role": "Category", "kind": "column", "data_type": "string"},
                          {"name": "Detail", "role": "Series", "kind": "column", "data_type": "string"},
                          {"name": "Total", "role": "Y", "kind": "measure"}]);
        let s = snap(
            json!([{"name": "p", "type": "pieChart", "x": 0, "y": 0, "width": 700, "height": 600,
            "format": {"title": {"show": false}, "labels": {"show": true, "label_style": "Percent of total"}},
            "data": data(cols, json!(rows))}]),
        );
        let words: Vec<String> = texts(&s).into_iter().map(|r| r.text).collect();
        words
    };
    let some = shown(62);
    let shares: Vec<_> = some.iter().filter(|t| t.contains('%')).collect();
    assert!(!shares.is_empty(), "{some:?}");
    assert!(shares.iter().all(|t| t.contains("0.81%")), "{shares:?}");
    let left = |words: &[String]| words.iter().any(|t| t.contains("not drawn"));
    assert!(!left(&some), "{some:?}");
    let many = shown(700);
    assert!(left(&many), "{many:?}");
}

/// Fluent 2 pie and donut labels as Desktop 2.161.732.0 drew them on the render test report's
/// pies: 9.5 pt, percentages with up to two decimals ("(45.2%)"), wrapped or moved so that none is
/// cut by the visual's edge beside a legend at the right ("(26.51%)" was cut before).
#[test]
fn fluent2_pie_labels_take_desktops_size_and_stay_whole() {
    let (_, th) = fluent2_rec();
    let pl = &fluent2_layout()["pie_labels"];
    let px = pl["font_px"].as_f64().unwrap() as f32;
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let regions = json!([
        ["Central", 65160.0],
        ["East", 181600.0],
        ["North", 299600.0],
        ["South", 241300.0],
        ["West", 122400.0]
    ]);
    let categories = json!([
        ["Accessories", 411349.0],
        ["Bikes", 195349.0],
        ["Clothing", 303349.0]
    ]);
    // fields, so that the automatic title and subtitle ("Total", "by Region") take their room
    let fields = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                        {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    let visual = |name: &str, ty: &str, x: i64, rows: &Value| {
        json!({"name": name, "type": ty, "x": x, "y": 0, "width": 400, "height": 330, "fields": fields,
            "format": {"legend": {"show": true, "position": "Right"},
                       "labels": {"label_style": "Data value, percent of total"}},
            "data": data(cols.clone(), rows.clone())})
    };
    let s = fluent2_snap(
        &th,
        json!([
            visual("p", "pieChart", 0, &regions),
            visual("d", "donutChart", 420, &categories)
        ]),
        true,
    );
    let runs = texts(&s);
    let labels: Vec<_> = runs
        .iter()
        .filter(|r| r.text.contains('K') || r.text.contains('%'))
        .collect();
    // the donut's total is the only larger text
    let labels: Vec<_> = labels.into_iter().filter(|r| r.size < 20.0).collect();
    assert!(labels.len() >= 8, "{runs:?}");
    for r in &labels {
        assert!((r.size - px).abs() < 0.01, "{r:?}");
        assert!(!r.clipped && !r.text.contains('…'), "{r:?}");
    }
    assert!(labels.iter().any(|r| r.text.contains("(45.2%)")), "{labels:?}");
    assert!(labels.iter().any(|r| r.text.contains("(26.51%)")), "{labels:?}");
}

/// A legend at the left or the right is a column of items one line and 8 px apart, as Desktop
/// drew it (12 px items 24 px apart on a column chart), its title first: at a top legend's row
/// for a chart, centred on a pie; the plot keeps the rest of the width.
#[test]
fn side_legends_are_columns_as_desktop_draws_them() {
    let (_, th) = fluent2_rec();
    let lg = &fluent2_layout()["legends"];
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Category", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows = json!([
        ["East", "Bikes", 10],
        ["East", "Clothing", 20],
        ["East", "Gloves", 5],
        ["West", "Bikes", 12],
        ["West", "Clothing", 8],
        ["West", "Gloves", 9]
    ]);
    let names = ["Bikes", "Clothing", "Gloves"];
    let snap = |side: &str| {
        fluent2_snap(
            &th,
            json!([{"name": "c", "type": "columnChart", "x": 0, "y": 0, "width": 400, "height": 330,
                "format": {"title": {"show": false}, "legend": {"show": true, "position": side}},
                "data": data(cols.clone(), rows.clone())}]),
            true,
        )
    };
    // a top legend's row: a side column starts at its height
    let top = texts(&snap("Top"));
    let top_y = top.iter().find(|r| r.text == "Bikes").unwrap().y;
    for side in ["Left", "Right"] {
        let runs = texts(&snap(side));
        let items: Vec<_> = names
            .iter()
            .map(|n| runs.iter().find(|r| r.text == *n).unwrap())
            .collect();
        let pitch = lg["chart"]["pitch"].as_f64().unwrap() as f32;
        for w in items.windows(2) {
            assert!((w[0].x - w[1].x).abs() < 0.5, "{side}: one column {items:?}");
            let dy = (w[1].y + w[1].h / 2.0) - (w[0].y + w[0].h / 2.0);
            assert!((dy - pitch).abs() < 1.0, "{side}: {dy} apart");
        }
        let east = runs.iter().find(|r| r.text == "East").unwrap();
        if side == "Left" {
            assert!(
                items[0].x < 30.0 && east.x > items[1].x + items[1].w,
                "{side}: {items:?} {east:?}"
            );
        } else {
            assert!(
                items[0].x > 300.0 && east.x + east.w < items[0].x,
                "{side}: {items:?} {east:?}"
            );
        }
        // the legend's title heads the column, at the top row's height, its items below
        let head = runs
            .iter()
            .find(|r| r.text == "Category" && r.x + 13.0 > items[0].x && r.x < items[0].x)
            .unwrap();
        assert!((head.y - top_y).abs() < 1.5, "{side}: at {top_y} {head:?}");
        assert!(
            (items[0].y - head.y - pitch).abs() < 1.0,
            "{side}: {head:?} {items:?}"
        );
    }
    // a pie's legend at the right: centred on its height, in the legend's own text size
    let pie = fluent2_snap(
        &th,
        json!([{"name": "p", "type": "pieChart", "x": 0, "y": 0, "width": 400, "height": 330,
            "format": {"title": {"show": false}, "legend": {"show": true, "position": "Right", "font_size": 10.5}},
            "data": data(json!([{"name": "Category", "role": "Category", "kind": "column", "data_type": "string"},
                                {"name": "Total", "role": "Y", "kind": "measure"}]),
                         json!([["Bikes", 10], ["Clothing", 20], ["Gloves", 5]]))}]),
        true,
    );
    let runs = texts(&pie);
    let items: Vec<_> = names
        .iter()
        .map(|n| runs.iter().find(|r| r.text == *n && r.x > 250.0).unwrap())
        .collect();
    let px = lg["pie"]["text_px"].as_f64().unwrap() as f32;
    assert!(items.iter().all(|r| (r.size - px).abs() < 0.01), "{items:?}");
    // the column, its title first, centred on the visual's height
    let head = runs.iter().find(|r| r.text == "Category" && r.x > 250.0).unwrap();
    let mid = (head.y + items[2].y + items[2].h) / 2.0;
    assert!((mid - 165.0).abs() < 6.0, "centred: {mid} {head:?} {items:?}");
    let pitch = lg["pie"]["pitch"].as_f64().unwrap() as f32;
    assert!((items[1].y - items[0].y - pitch).abs() < 1.0, "{items:?}");
}

/// A KPI under Fluent 2 writes its value 28 px semibold and its goal and distance 16.8 px
/// regular, as Desktop did; other looks keep their own sizes.
#[test]
fn a_fluent2_kpi_takes_desktops_value_and_goal_sizes() {
    let (_, th) = fluent2_rec();
    let k = &fluent2_layout()["kpi"];
    let kpi = json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 440, "height": 250,
        "fields": [{"role": "Indicator", "kind": "measure", "table": "Sales", "name": "Total"},
                   {"role": "TrendLine", "kind": "column", "table": "Sales", "name": "Month"},
                   {"role": "Goal", "kind": "measure", "table": "Sales", "name": "Goal"}],
        "data": data(json!([{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Indicator", "kind": "measure"},
                            {"name": "Goal", "role": "Goal", "kind": "measure"}]),
                     json!([["a", 70000.0, 70000.0], ["b", 78273.69, 74360.0]]))}]);
    for fluent2 in [true, false] {
        let runs = texts(&fluent2_snap(&th, kpi.clone(), fluent2));
        let value = runs.iter().find(|r| r.text.starts_with("78")).unwrap();
        let goal = runs.iter().find(|r| r.text.starts_with("Goal")).unwrap();
        let want = (
            k["value_px"].as_f64().unwrap() as f32,
            k["goal_px"].as_f64().unwrap() as f32,
            k["goal_weight"].as_u64().unwrap() as u16,
        );
        assert_eq!(
            (value.size, goal.size, goal.weight) == want,
            fluent2,
            "fluent2 {fluent2}: {value:?} {goal:?}"
        );
        if fluent2 {
            assert_eq!(u64::from(value.weight), k["value_weight"].as_u64().unwrap());
            let dy = (goal.y + goal.h / 2.0) - (value.y + value.h / 2.0);
            // measured to the pixel on three KPIs (the third reading)
            let g = &fluent2_layout()["kpi_goal"];
            let want = g["centre_dy"].as_f64().unwrap() as f32;
            assert!((dy - want).abs() <= 0.5, "{dy} against {want}");
        }
    }
}

/// A KPI's title under Fluent 2 takes Desktop's 22 px line, so its body starts as high as
/// Desktop's: a divider under the title marks the line's end. Other looks keep their own line.
#[test]
fn a_fluent2_kpi_title_takes_desktops_line() {
    let (_, th) = fluent2_rec();
    let g = &fluent2_layout()["kpi_goal"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let divider = Rgb(0x84, 0x84, 0x84);
    let mut kpi = json!({"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 440, "height": 250,
        "fields": [{"role": "Indicator", "kind": "measure", "table": "Sales", "name": "Total"},
                   {"role": "TrendLine", "kind": "column", "table": "Sales", "name": "Month"},
                   {"role": "Goal", "kind": "measure", "table": "Sales", "name": "Goal"}],
        "data": data(json!([{"name": "Month", "role": "TrendLine", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Indicator", "kind": "measure"},
                            {"name": "Goal", "role": "Goal", "kind": "measure"}]),
                     json!([["a", 70000.0, 70000.0], ["b", 78273.69, 74360.0]]))});
    kpi["format"] = json!({"title": {"show": true, "font_size": num(&g["title_px"]) * 0.75},
        "subtitle": {"show": false}, "border": {"show": false},
        "divider": {"show": true, "color": "#848484", "width": 1}});
    for fluent2 in [true, false] {
        let s = fluent2_snap(&th, json!([kpi.clone()]), fluent2);
        let title = texts(&s)
            .into_iter()
            .find(|r| r.text.starts_with("Total"))
            .unwrap();
        assert_eq!(title.size, num(&g["title_px"]), "fluent2 {fluent2}");
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let row = (0..pm.height()).find(|y| {
            let p = pm.pixel(220, *y).unwrap();
            Rgb(p.red(), p.green(), p.blue()) == divider
        });
        let line = row.map(|y| y as f32);
        assert_eq!(
            line == Some(num(&g["title_line"])),
            fluent2,
            "fluent2 {fluent2}: the divider at {line:?}"
        );
    }
    // the other measured sizes (12 to 32 px): the divider's centre half a pixel under the line
    // Desktop drew, by the ink of a pixel column clear of the title's text
    for pair in g["title_lines"].as_array().unwrap() {
        let (px, want) = (num(&pair[0]), num(&pair[1]));
        kpi["format"]["title"]["font_size"] = json!(px * 0.75);
        let s = fluent2_snap(&th, json!([kpi.clone()]), true);
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let (mut ink, mut at) = (0.0f32, 0.0f32);
        for y in 0..(want as u32 + 6) {
            let p = pm.pixel(430, y).unwrap();
            let dark = 255.0 - (f32::from(p.red()) + f32::from(p.green()) + f32::from(p.blue())) / 3.0;
            ink += dark;
            at += dark * (y as f32 + 0.5);
        }
        let centre = at / ink.max(1.0);
        assert!(
            (centre - (want + 0.5)).abs() < 0.25,
            "{px} px title: the divider's centre at {centre}, Desktop's line {want}"
        );
    }
}

/// Under Fluent 2 a lone area is filled with its line's colour at Desktop's 40 % (#A0D1FF over
/// white for #118DFF), and a text box's text without a set size is Desktop's 14 px
/// (rendertest.json `fluent2_layout.fluent2_details`); the classic look keeps its own.
#[test]
fn fluent2_areas_and_text_boxes_take_desktops_defaults() {
    let (_, th) = fluent2_rec();
    let fd = &fluent2_layout()["fluent2_details"];
    let d = data(
        json!([{"name": "Month", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([["a", 2.0], ["b", 10.0], ["c", 8.0], ["d", 9.0]]),
    );
    let mut area = vis("ar", "areaChart", 0.0, 400.0, d);
    area["height"] = json!(300);
    area["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Month"},
                            {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
    area["format"] = json!({"title": {"show": false}, "legend": {"show": false}});
    let tb = json!({"name": "tx", "type": "textbox", "x": 420, "y": 10, "width": 200, "height": 80,
                    "text": {"paragraphs": [{"runs": [{"text": "Plain text box"}]}]}});
    let want = Rgb::from_value(&fd["area_fill_on_white"]).unwrap();
    for fluent2 in [true, false] {
        let s = fluent2_snap(&th, json!([area.clone(), tb.clone()]), fluent2);
        // the area's fill: a large patch of the colour Desktop drew
        let filled = count_color(&render(&s), want);
        assert_eq!(
            filled > 5000,
            fluent2,
            "fluent2 {fluent2}: {filled} px of {want:?}"
        );
        let run = texts(&s)
            .into_iter()
            .find(|r| r.text.starts_with("Plain"))
            .unwrap();
        let px = fd["text_box_px"].as_f64().unwrap() as f32;
        assert_eq!(
            (run.size - px).abs() < 0.01,
            fluent2,
            "fluent2 {fluent2}: {}",
            run.size
        );
    }
}

/// A frameless visual (as the Fluent 2 base theme leaves the new card) of `ty` at the origin.
fn frameless(ty: &str, w: f64, h: f64, cols: Value, rows: Value) -> Value {
    json!({"name": "v", "type": ty, "x": 0, "y": 0, "width": w, "height": h,
        "format": {"background": {"show": false}, "border": {"show": false},
                   "padding": {"top": 0, "bottom": 0, "left": 0, "right": 0}},
        "data": data(cols, rows)})
}

/// The new card under Fluent 2 lays its tiles as Desktop did on four sizes: in a row, whole
/// pixels wide and 8 px apart, the label 17 px in from the tile's left and the label and value
/// at Desktop's heights, sizes and colours; the classic look keeps its own tiles.
#[test]
fn a_fluent2_new_card_draws_desktops_tiles() {
    let (_, th) = fluent2_rec();
    let nc = &fluent2_layout()["new_card"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let names = ["Total", "Units", "Margin %"];
    for case in nc["cases"].as_array().unwrap() {
        let n = case["n"].as_u64().unwrap() as usize;
        let cols: Vec<Value> = names
            .iter()
            .take(n)
            .map(|m| json!({"name": m, "role": "Data", "kind": "measure"}))
            .collect();
        let row: Vec<Value> = (0..n).map(|k| json!(910000.0 + k as f64)).collect();
        let v = frameless(
            "cardVisual",
            case["width"].as_f64().unwrap(),
            case["height"].as_f64().unwrap(),
            json!(cols),
            json!([row]),
        );
        for fluent2 in [true, false] {
            let runs = texts(&fluent2_snap(&th, json!([v.clone()]), fluent2));
            let labels: Vec<_> = names
                .iter()
                .take(n)
                .filter_map(|m| runs.iter().find(|r| r.text.starts_with(&m[..3])))
                .collect();
            let values: Vec<_> = runs.iter().filter(|r| r.text.starts_with("91")).collect();
            let at_desktops = labels.len() == n
                && values.len() == n
                && labels.iter().zip(&values).enumerate().all(|(k, (l, v))| {
                    let x = k as f32 * num(&case["step"]) + num(&nc["inset"]);
                    // line-box centres (Desktop's boxes are 4/3 of the size tall)
                    let mid = |r: &canvas::TextRun| r.y + r.h / 2.0;
                    let at = |top: &str, px: &str| num(&case[top]) + num(&nc[px]) * 2.0 / 3.0;
                    (l.x - x).abs() < 0.6
                        && (mid(l) - at("label_top", "label_px")).abs() < 1.0
                        && (mid(v) - at("value_top", "value_px")).abs() < 1.0
                        && (l.size, v.size, v.weight) == (num(&nc["label_px"]), num(&nc["value_px"]), 600)
                        && format!("#{:02X}{:02X}{:02X}", l.color.0, l.color.1, l.color.2)
                            == nc["label_color"].as_str().unwrap()
                });
            assert_eq!(
                at_desktops, fluent2,
                "fluent2 {fluent2} {case}: {labels:?} {values:?}"
            );
        }
    }
}

/// The multi-row card under Fluent 2 writes Desktop's text: titles 16 px regular in the first
/// data colour, values and names 16.8 px, at Desktop's line pitch and card pitch, 12 px after
/// the rule; the classic look keeps its own.
#[test]
fn a_fluent2_multi_row_card_takes_desktops_text() {
    let (_, th) = fluent2_rec();
    let m = &fluent2_layout()["multi_row_card"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let hex = |c: Rgb| format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2);
    let v = frameless(
        "multiRowCard",
        600.0,
        230.0,
        json!([{"name": "Category", "role": "Values", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Values", "kind": "measure"},
               {"name": "Units", "role": "Values", "kind": "measure"}]),
        json!([["Accessories", 411349.0, 1710.0], ["Bikes", 195349.0, 1663.0]]),
    );
    for fluent2 in [true, false] {
        let runs = texts(&fluent2_snap(&th, json!([v.clone()]), fluent2));
        let find = |t: &str| runs.iter().find(|r| r.text == t).unwrap();
        let (t1, t2) = (find("Accessories"), find("Bikes"));
        let value = runs.iter().find(|r| r.text.starts_with("411")).unwrap();
        let name = runs.iter().find(|r| r.text == "Total").unwrap();
        let mid = |r: &canvas::TextRun| r.y + r.h / 2.0;
        let as_desktop = (t1.size, t1.weight) == (num(&m["title_px"]), 400)
            && hex(t1.color) == m["title_color"].as_str().unwrap()
            && (value.size, name.size) == (num(&m["value_px"]), num(&m["name_px"]))
            && hex(value.color) == m["value_color"].as_str().unwrap()
            && hex(name.color) == m["name_color"].as_str().unwrap()
            && (t1.x - num(&m["text_x"])).abs() < 0.6
            && (value.x - t1.x).abs() < 0.6
            && ((mid(t2) - mid(t1)) - num(&m["pitch"])).abs() < 0.6
            // title centre to value centre: half the title line, the gap, half a line
            && ((mid(value) - mid(t1)) - (num(&m["items_dy"]) + num(&m["line"]) / 2.0 - num(&m["title_line"]) / 2.0)).abs() < 0.6
            && ((mid(name) - mid(value)) - num(&m["line"])).abs() < 0.6;
        assert_eq!(
            as_desktop, fluent2,
            "fluent2 {fluent2}: {t1:?} {value:?} {name:?}"
        );
    }
}

/// Inside pie labels under Fluent 2 as Desktop drew them: two white lines at Desktop's pitch on a
/// light half-transparent box, clear of each other; those with no room are left out ("inside") or
/// drawn outside in the label colour ("prefer inside"). The classic look keeps its dark boxes.
#[test]
fn a_fluent2_pie_draws_desktops_inside_labels() {
    let (_, th) = fluent2_rec();
    let pi = &fluent2_layout()["pie_inside"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let hex = |c: Rgb| format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2);
    let names = [
        "Alder", "Birch", "Cedar", "Elm", "Fir", "Hazel", "Larch", "Maple", "Oak", "Pine",
    ];
    let rows: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(k, n)| json!([n, 300000.0 - 30000.0 * k as f64 + 15000.0 * (k / 9) as f64]))
        .collect();
    let cols = json!([{"name": "Name", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Amt", "role": "Y", "kind": "measure"}]);
    // the snapshot writes the position in lower case
    for pos in ["inside", "preferinside"] {
        let mut v = frameless("pieChart", 600.0, 300.0, cols.clone(), json!(rows));
        v["format"]["title"] = json!({"show": false});
        v["format"]["labels"] = json!({"position": pos});
        for fluent2 in [true, false] {
            let s = fluent2_snap(&th, json!([v.clone()]), fluent2);
            let runs = texts(&s);
            let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
            let white: Vec<_> = runs.iter().filter(|r| hex(r.color) == pi["color"]).collect();
            let mid = |r: &canvas::TextRun| r.y + r.h / 2.0;
            let line = num(&pi["line"]);
            // each label: its two lines at Desktop's pitch, on a box lighter than half its slice
            let pairs: Vec<_> = white.chunks(2).collect();
            let boxed = !pairs.is_empty()
                && pairs.iter().all(|p| {
                    let [a, b] = p else { return false };
                    let top = mid(a) - line / 2.0 - num(&pi["pad_y"]) + 1.0;
                    let x = (a.x + a.w / 2.0).round() as u32;
                    let px = pm.pixel(x, top.round() as u32).unwrap();
                    (mid(b) - mid(a) - line).abs() < 0.3
                        && (a.size - num(&pi["font_px"])).abs() < 0.01
                        && px.red().min(px.green()).min(px.blue()) >= 0x70
                });
            // the labels' blocks clear of each other
            let clear = pairs.iter().enumerate().all(|(i, p)| {
                pairs.iter().skip(i + 1).all(|q| {
                    let (t0, t1) = (p[0].y, p[p.len() - 1].y + p[p.len() - 1].h);
                    let (u0, u1) = (q[0].y, q[q.len() - 1].y + q[q.len() - 1].h);
                    t1 <= u0 || u1 <= t0 || p[0].x + p[0].w <= q[0].x || q[0].x + q[0].w <= p[0].x
                })
            });
            let outside = runs.iter().filter(|r| hex(r.color) == "#616161").count();
            let as_desktop =
                boxed && clear && pairs.len() < names.len() && (outside > 0) == (pos == "preferinside");
            assert_eq!(
                as_desktop,
                fluent2,
                "{pos} fluent2 {fluent2}: boxed {boxed} clear {clear} {} labels, {outside} outside: {runs:?}",
                pairs.len()
            );
        }
    }
}

/// A gauge under Fluent 2 writes its ends and target 16.8 px and its callout in the light face
/// and the secondary text colour, as Desktop did; other looks keep their own.
#[test]
fn a_fluent2_gauge_takes_desktops_label_size_and_light_callout() {
    let (_, th) = fluent2_rec();
    let g = &fluent2_layout()["gauge"];
    let gauge = json!([{"name": "g", "type": "gauge", "x": 0, "y": 0, "width": 440, "height": 250,
        "format": {"gauge": {"min": 0, "max": 2000000, "target": 865000}},
        "data": data(json!([{"name": "Total", "role": "Y", "kind": "measure"}]), json!([[910000.0]]))}]);
    let hex = |c: Rgb| format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2);
    for fluent2 in [true, false] {
        let mut s = fluent2_snap(&th, gauge.clone(), fluent2);
        // the base theme's secondary text class, as the engine writes it
        s["report"]["theme"]["color_classes"] = json!({"foreground_neutral_secondary": g["label_color"]});
        let runs = texts(&s);
        let ends: Vec<_> = runs.iter().filter(|r| r.text == "0M" || r.text == "2M").collect();
        let target = runs.iter().find(|r| r.text == "865K").unwrap();
        let callout = runs.iter().find(|r| r.text.starts_with("910")).unwrap();
        assert_eq!(ends.len(), 2, "{runs:?}");
        let want_px = g["label_px"].as_f64().unwrap() as f32;
        let sized = ends.iter().chain([&target]).all(|r| r.size == want_px);
        let light = u64::from(callout.weight) == g["callout_weight"].as_u64().unwrap()
            && hex(callout.color) == g["callout_color"].as_str().unwrap();
        assert_eq!(
            (sized, light),
            (fluent2, fluent2),
            "fluent2 {fluent2}: {ends:?} {target:?} {callout:?}"
        );
        if fluent2 {
            assert!(
                ends.iter()
                    .all(|r| hex(r.color) == g["label_color"].as_str().unwrap())
            );
            assert!(runs.iter().all(|r| !r.clipped), "{runs:?}");
        }
    }
}

/// A treemap under Fluent 2 labels its tiles 14 px regular and draws its legend when shown.
#[test]
fn a_fluent2_treemap_takes_desktops_labels_and_legend() {
    let (_, th) = fluent2_rec();
    let t = &fluent2_layout()["treemap"];
    let tm = json!([{"name": "t", "type": "treemap", "x": 0, "y": 0, "width": 400, "height": 330,
        "format": {"title": {"show": false}, "legend": {"show": true, "position": "Bottom", "font_size": 10.5}},
        "data": data(json!([{"name": "Region", "role": "Group", "kind": "column", "data_type": "string"},
                            {"name": "Total", "role": "Values", "kind": "measure"}]),
                     json!([["North", 300.0], ["South", 240.0], ["East", 180.0]]))}]);
    for fluent2 in [true, false] {
        let runs = texts(&fluent2_snap(&th, tm.clone(), fluent2));
        let north: Vec<_> = runs.iter().filter(|r| r.text == "North").collect();
        // the tile's label and the legend's item
        assert_eq!(north.len(), 2, "{runs:?}");
        let label = north.iter().min_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
        assert_eq!(
            label.size == t["label_px"].as_f64().unwrap() as f32
                && u64::from(label.weight) == t["label_weight"].as_u64().unwrap(),
            fluent2,
            "fluent2 {fluent2}: {label:?}"
        );
    }
}

/// A title's divider under Fluent 2 runs across the whole visual in Desktop's colour.
#[test]
fn a_fluent2_divider_runs_across_the_visual() {
    let (_, th) = fluent2_rec();
    let d = &fluent2_layout()["divider"];
    let c = rec_color(&d["color"]);
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 330,
                "title": "Total",
                "format": {"title": {"show": true}, "divider": {"show": true},
                           "padding": {"left": 16, "right": 16, "top": 14, "bottom": 16}},
                "data": cat_val()}]),
            fluent2,
        );
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        // the divider's row: the row with the most pixels of its colour
        let row = (0..120)
            .max_by_key(|y| {
                (0..400)
                    .filter(|x| {
                        let p = pm.pixel(*x, *y).unwrap();
                        Rgb(p.red(), p.green(), p.blue()) == c
                    })
                    .count()
            })
            .unwrap();
        let at = |x: u32| {
            let p = pm.pixel(x, row).unwrap();
            Rgb(p.red(), p.green(), p.blue()) == c
        };
        // inside the border's pixel and the padding on both sides
        assert_eq!(at(4) && at(395), fluent2, "fluent2 {fluent2}, row {row}");
    }
}

/// A log value axis ends at the end the report sets, its ticks the powers of ten inside, as
/// Desktop drew an axis from 1,000 to 30,000.
#[test]
fn a_log_axis_ends_at_its_set_end() {
    let a = &fluent2_layout()["axes"];
    let ax = crate::data::Axis {
        log: true,
        min: a["log_min"].as_f64(),
        max: a["log_max"].as_f64(),
        ..crate::data::Axis::default()
    };
    let tk = crate::charts::value_scale(1000.0, 300_000.0, 5, Some(&ax));
    assert!((tk.hi - a["log_max"].as_f64().unwrap()).abs() < 1e-6, "{tk:?}");
    let want: Vec<f64> = a["log_ticks"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_f64)
        .collect();
    assert_eq!(tk.ticks.len(), want.len(), "{tk:?}");
    for (t, w) in tk.ticks.iter().zip(&want) {
        assert!((t - w).abs() < 1e-6, "{tk:?}");
    }
    assert!((tk.f(a["log_max"].as_f64().unwrap()) - 1.0).abs() < 1e-6);
}

/// With its value axis off, a chart under Fluent 2 draws no gridlines, as Desktop; the classic
/// look keeps them.
#[test]
fn a_fluent2_chart_without_its_value_axis_draws_no_gridlines() {
    let (_, th) = fluent2_rec();
    // gridline pixels: red, or red blended over white where the line is thin
    let reds = |img: &PageImage| {
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        pm.pixels()
            .iter()
            .filter(|p| p.red() > p.green().saturating_add(60) && p.red() > p.blue().saturating_add(60))
            .count()
    };
    for (fluent2, show, want) in [(true, false, false), (true, true, true), (false, false, true)] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 330,
                "format": {"title": {"show": false}, "y_axis": {"show": show, "gridline_color": "#FF0000"}},
                "data": cat_val()}]),
            fluent2,
        );
        assert_eq!(reds(&render(&s)) > 50, want, "fluent2 {fluent2}, axis {show}");
    }
}

/// A ribbon chart under Fluent 2 draws its value axis and gridlines, as Desktop 2.161.732.0 drew
/// the render test report's; the classic look keeps Desktop 2.158's ribbon without them.
#[test]
fn a_fluent2_ribbon_draws_its_value_axis_and_gridlines() {
    let (_, th) = fluent2_rec();
    let rib = &fluent2_layout()["ribbon"];
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Category", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows = json!([
        ["North", "Bikes", 300.0],
        ["North", "Parts", 120.0],
        ["South", "Bikes", 180.0],
        ["South", "Parts", 260.0]
    ]);
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "r", "type": "ribbonChart", "x": 0, "y": 0, "width": 500, "height": 330,
                "format": {"title": {"show": false}, "legend": {"show": false},
                           "y_axis": {"gridline_color": "#FF0000"}},
                "data": data(cols.clone(), rows.clone())}]),
            fluent2,
        );
        let img = render(&s);
        // the value labels: numbers left of the plot
        let runs = texts(&s);
        let labels = runs
            .iter()
            .filter(|r| r.text.parse::<f64>().is_ok() && r.x < 60.0)
            .count();
        assert_eq!(
            labels >= 2,
            fluent2 && rib["value_axis"] == true,
            "fluent2 {fluent2}: {runs:?}"
        );
        let pm = tiny_skia::Pixmap::decode_png(&img.png).unwrap();
        let reds = pm
            .pixels()
            .iter()
            .filter(|p| p.red() > p.green().saturating_add(60) && p.red() > p.blue().saturating_add(60))
            .count();
        assert_eq!(
            reds > 100,
            fluent2 && rib["gridlines"] == true,
            "fluent2 {fluent2}: {reds}"
        );
    }
}

/// A treemap with details nests them in their group's block and colours them by their group, each
/// detail's name at its tile's bottom left (12.67 px under Fluent 2), as Desktop 2.161.732.0 drew
/// the render test report's treemap with details.
#[test]
fn treemap_details_are_grouped_and_coloured_by_their_group() {
    let (_, th) = fluent2_rec();
    let t = &fluent2_layout()["treemap"];
    assert_eq!(t["details_coloured_by"], "group");
    let cols = json!([{"name": "Category", "role": "Group", "kind": "column", "data_type": "string"},
                      {"name": "Product", "role": "Details", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Values", "kind": "measure"}]);
    let rows = json!([
        ["Bikes", "Road", 300.0],
        ["Parts", "Chains", 150.0],
        ["Bikes", "Mountain", 200.0],
        ["Parts", "Tyres", 120.0],
        ["Clothing", "Jerseys", 90.0]
    ]);
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "t", "type": "treemap", "x": 0, "y": 0, "width": 500, "height": 340,
                "format": {"title": {"show": false}, "legend": {"show": false}},
                "data": data(cols.clone(), rows.clone())}]),
            fluent2,
        );
        let runs = texts(&s);
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let run = |name: &str| {
            runs.iter()
                .find(|r| r.text == name)
                .unwrap_or_else(|| panic!("fluent2 {fluent2}: {name} not drawn: {runs:?}"))
        };
        // the tile's colour just left of its label
        let fill = |name: &str| {
            let r = run(name);
            let p = pm.pixel((r.x - 4.0) as u32, (r.y + r.h / 2.0) as u32).unwrap();
            Rgb(p.red(), p.green(), p.blue())
        };
        assert_eq!(fill("Road"), fill("Mountain"), "fluent2 {fluent2}");
        assert_eq!(fill("Chains"), fill("Tyres"), "fluent2 {fluent2}");
        assert_ne!(fill("Road"), fill("Chains"), "fluent2 {fluent2}");
        // the group's name over its block, the detail's at its tile's bottom
        assert!(
            run("Road").y > run("Bikes").y + run("Bikes").h,
            "fluent2 {fluent2}: {runs:?}"
        );
        let road = run("Road");
        assert_eq!(
            road.size == t["detail_px"].as_f64().unwrap() as f32,
            fluent2,
            "fluent2 {fluent2}: {road:?}"
        );
    }
}

/// Small multiples under Fluent 2 are parted by Desktop's 1 px #D1D1D1 rules, 12 px after a
/// panel in the 25 px between two panels, their titles 12 px and 5 px into the panel; the classic
/// look draws no rules.
#[test]
fn a_fluent2_small_multiples_are_parted_by_desktops_rules() {
    let (_, th) = fluent2_rec();
    let sm = &fluent2_layout()["small_multiples_rules"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let rule = rec_color(&sm["rule_color"]);
    let mut v = frameless(
        "clusteredColumnChart",
        610.0,
        330.0,
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Year", "role": "SmallMultiples", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([
            ["North", "A", 20.0],
            ["South", "A", 10.0],
            ["North", "B", 25.0],
            ["South", "B", 12.0],
            ["North", "C", 18.0],
            ["South", "C", 15.0]
        ]),
    );
    v["format"]["title"] = json!({"show": false});
    v["format"]["legend"] = json!({"show": false});
    v["format"]["small_multiples"] = json!({"column": 1, "rows": 1, "columns": 3});
    for fluent2 in [true, false] {
        let s = fluent2_snap(&th, json!([v.clone()]), fluent2);
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        // pixel columns that are a rule over most of the panels' height
        let rules: Vec<u32> = (0..pm.width())
            .filter(|x| {
                (0..pm.height())
                    .filter(|y| {
                        let p = pm.pixel(*x, *y).unwrap();
                        Rgb(p.red(), p.green(), p.blue()) == rule
                    })
                    .count()
                    > 200
            })
            .collect();
        // where Desktop puts them: the panels as wide as the visual less two gaps, over three
        let pw = (610.0 - 2.0 * num(&sm["panel_gap"])) / 3.0;
        let at = |k: f32| k * (pw + num(&sm["panel_gap"])) - num(&sm["panel_gap"]) + num(&sm["rule_after"]);
        let placed = rules.len() == 2
            && rules
                .iter()
                .zip([at(1.0), at(2.0)])
                .all(|(x, want)| (*x as f32 - want).abs() <= 1.0);
        let runs = texts(&s);
        let title = runs.iter().find(|r| r.text == "A").unwrap();
        let titled = (title.x - num(&sm["title_inset"])).abs() < 0.6
            && (title.size - num(&sm["title_px"])).abs() < 0.01;
        assert_eq!(
            placed && titled,
            fluent2,
            "fluent2 {fluent2}: rules at {rules:?}, {title:?}"
        );
    }
}

/// Fluent 2 small multiples of columns end their rules where Desktop did: a rule beside a panel
/// runs from 11 px above the panel's title to 11 px under its plot, leaving the category labels
/// out, and every panel turns its region names upright (-90 degrees). The classic look keeps the
/// panel's full height and its own turn.
#[test]
fn fluent2_small_multiples_rules_end_and_labels_stand_as_desktops() {
    let (_, th) = fluent2_rec();
    let sm = &fluent2_layout()["small_multiples_rules"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let rule = rec_color(&sm["rule_color"]);
    let bar = rec_color(&th["fills"][0]);
    let regions = ["Central", "East", "North", "South", "West"];
    let rows: Vec<Value> = ["A", "B", "C", "D"]
        .iter()
        .enumerate()
        .flat_map(|(k, p)| {
            regions
                .iter()
                .enumerate()
                .map(move |(i, r)| json!([r, p, 10.0 + (i + k) as f64]))
        })
        .collect();
    let mut v = frameless(
        "clusteredColumnChart",
        400.0,
        360.0,
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Panel", "role": "SmallMultiples", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        Value::Array(rows),
    );
    v["format"]["title"] = json!({"show": false});
    v["format"]["legend"] = json!({"show": false});
    v["format"]["small_multiples"] = json!({"column": 1, "rows": 2, "columns": 2});
    for fluent2 in [true, false] {
        let s = fluent2_snap(&th, json!([v.clone()]), fluent2);
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let at = |x: u32, y: u32| {
            let p = pm.pixel(x, y).unwrap();
            Rgb(p.red(), p.green(), p.blue())
        };
        // the rule beside the left panels: the pixel column with the most rule pixels
        let x = (0..pm.width())
            .max_by_key(|x| (0..pm.height()).filter(|y| at(*x, *y) == rule).count())
            .unwrap();
        // the rule's runs of pixels down that column (the rule between the rows crosses it)
        let mut spans: Vec<(u32, u32)> = Vec::new();
        for y in (0..pm.height()).filter(|y| at(x, *y) == rule) {
            match spans.last_mut() {
                Some(r) if r.1 + 1 == y => r.1 = y,
                _ => spans.push((y, y)),
            }
        }
        spans.retain(|r| r.1 > r.0 + 2);
        // each row's plot bottom: the lowest pixel of a column of its left panel (the second
        // row starts at its title, "C")
        let runs = texts(&s);
        let title_b = runs.iter().find(|r| r.text == "C").unwrap();
        let lowest = |rows: std::ops::Range<u32>| {
            rows.filter(|y| (0..x).any(|i| at(i, *y) == bar))
                .max()
                .unwrap_or(0)
        };
        let mid = title_b.y as u32;
        let bottoms = [lowest(0..mid), lowest(mid..pm.height())];
        let over = num(&sm["rule_over"]);
        let ends_as_desktop = spans.len() == 2
            && spans
                .iter()
                .zip(&bottoms)
                .all(|(span, b)| (span.1 as f32 - (*b as f32 + over)).abs() <= 1.5)
            && (spans[1].0 as f32 - (title_b.y - over)).abs() <= 1.5;
        // every panel's region names (cut to the labels' room or not) turned upright
        let names: Vec<f32> = runs
            .iter()
            .filter(|r| {
                let t = r.text.trim_end_matches('…');
                !t.is_empty() && r.text.len() > 1 && regions.iter().any(|g| g.starts_with(t))
            })
            .map(|r| r.rotate)
            .collect();
        let upright = names.len() == 4 * regions.len()
            && names
                .iter()
                .all(|a| (*a - num(&sm["column_label_angle"])).abs() < 0.1);
        assert_eq!(
            (ends_as_desktop, upright),
            (fluent2, fluent2),
            "fluent2 {fluent2}: rule at {x}, spans {spans:?}, plot bottoms {bottoms:?}, title {title_b:?}, angles {names:?}"
        );
    }
}

/// A treemap group's name under Fluent 2 sits where Desktop put it, its line box 5 px from its
/// block's left and 3.66 px under its top; the classic look keeps its own place.
#[test]
fn a_fluent2_treemap_group_label_sits_where_desktop_put_it() {
    let (_, th) = fluent2_rec();
    let at = &fluent2_layout()["treemap_group_label"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let mut v = frameless(
        "treemap",
        500.0,
        340.0,
        json!([{"name": "Category", "role": "Group", "kind": "column", "data_type": "string"},
               {"name": "Product", "role": "Details", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Values", "kind": "measure"}]),
        json!([
            ["Bikes", "Road", 300.0],
            ["Parts", "Chains", 150.0],
            ["Bikes", "Mountain", 200.0]
        ]),
    );
    v["format"]["title"] = json!({"show": false});
    v["format"]["legend"] = json!({"show": false});
    for fluent2 in [true, false] {
        let runs = texts(&fluent2_snap(&th, json!([v.clone()]), fluent2));
        // the largest group's block starts at the plot's top left
        let g = runs.iter().find(|r| r.text == "Bikes").unwrap();
        let mid = g.y + g.h / 2.0;
        let as_desktop =
            (g.x - num(&at["dx"])).abs() < 0.6 && (mid - (num(&at["dy"]) + g.size * 2.0 / 3.0)).abs() < 0.6;
        assert_eq!(as_desktop, fluent2, "fluent2 {fluent2}: {g:?}");
    }
}

/// The gradient legend under Fluent 2 takes Desktop's 72 x 18 px bar, 3 px from each value, and
/// its 12 px #616161 values; the classic look keeps its own smaller bar.
#[test]
fn a_fluent2_gradient_legend_takes_desktops_bar_and_text() {
    let (_, th) = fluent2_rec();
    let g = &fluent2_layout()["gradient_legend"];
    let gb = &fluent2_layout()["gradient_legend_bar"];
    let num = |v: &Value| v.as_f64().unwrap() as f32;
    let hex = |c: Rgb| format!("#{:02X}{:02X}{:02X}", c.0, c.1, c.2);
    let mut d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([["North", 300000.0], ["South", 241000.0], ["Central", 70000.0]]),
    );
    d["gradient_legend"] =
        json!({"min": 70000.0, "max": 300000.0, "colors": ["#DEEFFF", "#75A1C6", "#0B5394"]});
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 330,
                "format": {"title": {"show": false}, "legend": {"position": g["position"].as_str().unwrap()}},
                "data": d.clone()}]),
            fluent2,
        );
        let runs = texts(&s);
        let north = runs.iter().find(|r| r.text == "North").unwrap();
        let ends: Vec<_> = runs
            .iter()
            .filter(|r| r.y > north.y + north.h && r.text.ends_with('M'))
            .collect();
        let [a, z] = ends[..] else {
            panic!("fluent2 {fluent2}: {runs:?}")
        };
        // the bar's height: the pixels off the background in its middle pixel column
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let x = ((a.x + a.w + z.x) / 2.0) as u32;
        let bg = rec_color(&th["background"]);
        let bar = (0..pm.height())
            .filter(|y| {
                let p = pm.pixel(x, *y).unwrap();
                Rgb(p.red(), p.green(), p.blue()) != bg && (*y as f32 - (a.y + a.h / 2.0)).abs() < 20.0
            })
            .count() as f32;
        let as_desktop = ((z.x - a.x - a.w) - (num(&gb["bar_w"]) + 2.0 * num(&gb["gap"]))).abs() < 1.0
            && (bar - num(&gb["bar_h"])).abs() <= 1.0
            && a.size == num(&gb["text_px"])
            && hex(a.color) == gb["text_color"].as_str().unwrap();
        assert_eq!(as_desktop, fluent2, "fluent2 {fluent2}: bar {bar} {a:?} {z:?}");
    }
}

/// Small multiples share one value scale and draw its labels once, beside the row's first panel,
/// as Desktop 2.161.732.0 drew the render test report's small multiples; before, each panel
/// scaled its own values.
#[test]
fn small_multiples_share_their_value_axis() {
    let sm = &fluent2_layout()["small_multiples"];
    let (_, th) = fluent2_rec();
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Year", "role": "SmallMultiples", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    // the second panel's values ten times the first's
    let rows = json!([
        ["North", "A", 20.0],
        ["South", "A", 10.0],
        ["North", "B", 200.0],
        ["South", "B", 100.0]
    ]);
    for fluent2 in [true, false] {
        let s = fluent2_snap(
            &th,
            json!([{"name": "s", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 600, "height": 330,
                "format": {"title": {"show": false}, "legend": {"show": false},
                           "small_multiples": {"column": 1, "rows": 1, "columns": 2}},
                "data": data(cols.clone(), rows.clone())}]),
            fluent2,
        );
        let fill = rec_color(&th["fills"][0]);
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        // the tallest column of each half: the pixels of the data colour in its fullest pixel column
        let tallest = |x0: u32, x1: u32| {
            (x0..x1)
                .map(|x| {
                    (0..pm.height())
                        .filter(|y| {
                            let p = pm.pixel(x, *y).unwrap();
                            Rgb(p.red(), p.green(), p.blue()) == fill
                        })
                        .count()
                })
                .max()
                .unwrap_or(0) as f32
        };
        let (a, b) = (tallest(0, 300), tallest(300, 600));
        assert_eq!(sm["shared_value_axis"], true);
        assert!(b > a * 5.0, "fluent2 {fluent2}: {a} {b}");
        // the value labels once, left of the first panel
        let runs = texts(&s);
        let numbers: Vec<_> = runs.iter().filter(|r| r.text.parse::<f64>().is_ok()).collect();
        assert!(!numbers.is_empty(), "fluent2 {fluent2}: {runs:?}");
        assert_eq!(sm["value_labels_once"], true);
        assert!(
            numbers.iter().all(|r| r.x < 100.0),
            "fluent2 {fluent2}: {numbers:?}"
        );
    }
}

/// The scale the panels share takes every category they draw: a peak late in a long panel is on it (G1340).
#[test]
fn the_shared_scale_of_small_multiples_takes_every_category() {
    let cols = json!([{"name": "Year", "role": "SmallMultiples", "kind": "column", "data_type": "string"},
                      {"name": "Item", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = ["A", "B"]
        .iter()
        .flat_map(|y| {
            (0..500).map(move |i| {
                json!([
                    y,
                    format!("i{i:03}"),
                    if i == 450 && *y == "B" { 900 } else { 10 + i % 7 }
                ])
            })
        })
        .collect();
    for kind in [
        "lineChart",
        "areaChart",
        "stackedAreaChart",
        "clusteredColumnChart",
        "barChart",
    ] {
        let v = json!({"name": "s", "type": kind, "x": 0, "y": 0, "width": 700, "height": 330,
            "format": {"title": {"show": false}, "legend": {"show": false},
                       "small_multiples": {"column": 0, "rows": 1, "columns": 2}},
            "data": data(cols.clone(), json!(rows))});
        let top = texts(&snap(json!([v])))
            .iter()
            .filter_map(|r| r.text.replace(',', "").parse::<f64>().ok())
            .fold(0.0, f64::max);
        assert!(top >= 500.0, "{kind}: the axis ends at {top}");
    }
}

/// On a dark ground a chart's scroll bar is a shade of that ground, and its thumb still stands out from its track
/// (G534); on a light one it keeps its light greys.
#[test]
fn a_scroll_bar_over_a_dark_ground_is_dark() {
    let fonts = FontBook::bundled_only();
    let colors = |bg: &str, fg: &str| {
        let mut s = snap(json!([]));
        s["report"]["theme"] = json!({"classic": true, "foreground": fg, "background": bg});
        let c = Ctx::new(&s, &fonts, None);
        [
            (c.scroll_track, c.scroll_thumb),
            (c.scroll_track, c.scroll_thumb_bare),
            (c.step_scroll_track, c.step_scroll_thumb),
        ]
        .map(|(a, b)| (a.lum(), b.lum()))
    };
    for (track, thumb) in colors("#1E2130", "#F0F2F7") {
        assert!(track < 0.2, "a light track over a dark ground: {track}");
        assert!((thumb + 0.05) / (track + 0.05) >= 3.0, "{thumb} over {track}");
    }
    for (track, thumb) in colors("#FFFFFF", "#252423") {
        assert!(track > 0.6 && thumb < track, "{thumb} over {track}");
    }
}

/// A column chart coloured by a gradient draws a legend under its plot: the lowest value, the
/// gradient's bar and the highest value, as Desktop 2.161.732.0 drew the render test report's
/// ("0,07M ▭ 0,3M"); none without the engine's `gradient_legend`.
#[test]
fn a_gradient_coloured_column_chart_draws_its_gradient_legend() {
    let (_, th) = fluent2_rec();
    let g = &fluent2_layout()["gradient_legend"];
    let (lo, hi) = (rec_color(&json!("#DEEFFF")), rec_color(&json!("#0B5394")));
    let mut d = data(
        json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
               {"name": "Total", "role": "Y", "kind": "measure"}]),
        json!([["North", 300000.0], ["South", 241000.0], ["Central", 70000.0]]),
    );
    for gradient in [true, false] {
        if gradient {
            d["gradient_legend"] =
                json!({"min": 70000.0, "max": 300000.0, "colors": ["#DEEFFF", "#75A1C6", "#0B5394"]});
        } else if let Some(o) = d.as_object_mut() {
            o.remove("gradient_legend");
        }
        let s = fluent2_snap(
            &th,
            json!([{"name": "c", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 400, "height": 330,
                "format": {"title": {"show": false}, "legend": {"position": g["position"].as_str().unwrap()}},
                "data": d.clone()}]),
            true,
        );
        let runs = texts(&s);
        // the two ends in the visual's culture, under the category labels
        let north = runs.iter().find(|r| r.text == "North").unwrap();
        let ends: Vec<_> = runs
            .iter()
            .filter(|r| r.y > north.y + north.h && r.text.ends_with('M'))
            .collect();
        assert_eq!(
            ends.len() == g["texts"].as_array().unwrap().len(),
            gradient,
            "{gradient}: {runs:?}"
        );
        if !gradient {
            continue;
        }
        let (a, z) = (ends[0], ends[1]);
        assert!(a.x + a.w < z.x, "{ends:?}");
        assert_ne!(a.text, z.text, "{ends:?}");
        // between them, the bar from the lowest colour to the highest
        let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
        let y = (a.y + a.h / 2.0) as u32;
        let px = |x: f32| {
            let p = pm.pixel(x as u32, y).unwrap();
            Rgb(p.red(), p.green(), p.blue())
        };
        let near =
            |c: Rgb, w: Rgb| c.0.abs_diff(w.0) < 12 && c.1.abs_diff(w.1) < 12 && c.2.abs_diff(w.2) < 12;
        let row: Vec<Rgb> = ((a.x + a.w) as u32..z.x as u32).map(|x| px(x as f32)).collect();
        assert!(
            row.iter().any(|c| near(*c, lo)) && row.iter().any(|c| near(*c, hi)),
            "{row:?}"
        );
    }
}

/// `name` on `page` scrolled to item `first`, the app reading its rows further (#35) and drawing
/// `window` (rows read past the snapshot's) when given: its `scroll_view` region and its texts.
fn further_view(page: &Value, name: &str, first: usize, window: Option<Value>) -> (Value, Vec<String>) {
    let o = RenderOptions {
        text_dump: true,
        hits: true,
        scroll: HashMap::from([(name.to_string(), first)]),
        read_further: std::collections::HashSet::from([name.to_string()]),
        windows: window
            .map(|w| HashMap::from([(name.to_string(), std::sync::Arc::new(w))]))
            .unwrap_or_default(),
        ..opts()
    };
    let img = render_page(
        page,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    let view = img.hits.iter().find_map(|h| match &h.action {
        hits::HitAction::Menu(m) if m["kind"] == "scroll_view" && h.visual == name => Some(m.clone()),
        _ => None,
    });
    let text: Vec<String> = img.texts.into_iter().map(|r| r.text).collect();
    (view.unwrap_or(Value::Null), text)
}

/// Rows `from` to `to` (0-based, end excluded) of 3,000 named `{prefix}0000` …, with `extra`
/// after each name, as the snapshot (`from` 0) or `visual.rows` (a window) gives them.
fn rows_window(cols: Value, prefix: &str, extra: &[Value], from: usize, to: usize) -> Value {
    let rows: Vec<Value> = (from..to)
        .map(|i| {
            let mut r = vec![json!(format!("{prefix}{i:04}"))];
            r.extend(extra.iter().cloned());
            Value::Array(r)
        })
        .collect();
    let mut d = data(cols, Value::Array(rows));
    d["total_rows"] = json!(3000);
    d["truncated"] = json!(to < 3000);
    if from > 0 {
        d["offset"] = json!(from);
    }
    d
}

#[test]
fn a_multi_row_card_of_3000_cards_scrolls_to_its_last_through_a_window() {
    // #35: classic and Fluent 2: the snapshot gives the first 1,000 of 3,000 cards; the app
    // reads further: the scroll range is every card, and a window read past the snapshot's
    // draws its cards at their place
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Values", "kind": "measure"}]);
    for theme in [Value::Null, json!({"name": "F", "fluent2": true})] {
        let page = |d: Value| {
            let mut p = snap(json!([vis("mr", "multiRowCard", 10.0, 300.0, d)]));
            p["report"]["theme"] = theme.clone();
            p
        };
        let snapshot = page(rows_window(cols.clone(), "C", &[json!(1)], 0, 1000));
        let (view, text) = further_view(&snapshot, "mr", 1_000_000, None);
        assert_eq!(view["count"], 3000, "{theme}: {view}");
        let shown = view["shown"].as_u64().unwrap_or(0) as usize;
        assert_eq!(view["first"], 3000 - shown as u64, "{theme}: {view}");
        // not read yet: no card of the snapshot's drawn there
        assert!(!text.iter().any(|t| t.starts_with("C0")), "{theme}: {text:?}");
        let w = rows_window(cols.clone(), "C", &[json!(1)], 2000, 3000);
        let (_, text) = further_view(&snapshot, "mr", 1_000_000, Some(w));
        assert!(text.contains(&"C2999".into()), "{theme}: {text:?}");
        assert!(
            text.contains(&format!("C{:04}", 3000 - shown)),
            "{theme}: {text:?}"
        );
        // without reading further, the snapshot's cards end the range
        let (view, _) = scrolled_view(&snapshot, "mr", Some(1_000_000));
        assert_eq!(view["count"], 1000, "{theme}: {view}");
    }
}

#[test]
fn a_table_that_only_says_it_has_more_rows_scrolls_past_those_it_gives() {
    // G238: a large table gives its first rows and how many rows it has more than
    // (`total_rows_over`, `total_rows` null): the scroll range passes the rows given, so the app
    // reads on, and a window that knows of more rows stretches it
    let cols = json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]);
    let rows = |from: usize, to: usize, over: usize| {
        let mut d = rows_window(cols.clone(), "T", &[], from, to);
        d["total_rows"] = Value::Null;
        d["total_rows_over"] = json!(over);
        d["truncated"] = json!(true);
        d
    };
    let page = snap(json!([vis("t", "tableEx", 10.0, 300.0, rows(0, 1000, 1000))]));
    let visual = &page["report"]["pages"][0]["visuals"][0];
    assert!(crate::further::further(visual).is_some(), "{visual}");
    let (view, _) = further_view(&page, "t", 0, None);
    assert_eq!(view["count"], 1001, "{view}");
    let (view, text) = further_view(&page, "t", 1500, Some(rows(1300, 2300, 2800)));
    assert_eq!(view["count"], 2801, "{view}");
    assert!(text.contains(&"T1500".into()), "{text:?}");
    let words = crate::words::text_tables(&page, 0, &FontBook::bundled_only(), None, 5, &HashMap::new());
    let words = &words["t"];
    assert!(words.more && words.total > words.rows.len(), "{words:?}");
}

#[test]
fn list_slicers_of_3000_items_scroll_to_their_last_through_a_window() {
    // #35: a classic list slicer, a new list slicer and a button slicer of 3,000 values, the
    // snapshot giving the first 1,000: every item is in the scroll range, and a window read past
    // the snapshot's draws its items at their place
    let cols = json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]);
    for ty in ["slicer", "listSlicer", "advancedSlicerVisual"] {
        let page = |d: Value| snap(json!([vis("s", ty, 10.0, 300.0, d)]));
        let snapshot = page(rows_window(cols.clone(), "S", &[], 0, 1000));
        let (view, text) = further_view(&snapshot, "s", 1_000_000, None);
        assert_eq!(view["unit"], "items", "{ty}: {view}");
        // without reading further, the snapshot's items end the range (a button slicer's
        // range counts rows of tiles)
        let (given, _) = scrolled_view(&snapshot, "s", Some(1_000_000));
        let n = |v: &Value| v["count"].as_u64().unwrap_or(0);
        if ty == "advancedSlicerVisual" {
            assert!(
                n(&view) > 2 * n(&given) && n(&view) <= 3 * n(&given),
                "{view} {given}"
            );
        } else {
            assert_eq!((n(&view), n(&given)), (3000, 1000), "{ty}: {view} {given}");
        }
        assert!(!text.iter().any(|t| t.starts_with("S0")), "{ty}: {text:?}");
        let w = rows_window(cols.clone(), "S", &[], 2000, 3000);
        let (_, text) = further_view(&snapshot, "s", 1_000_000, Some(w));
        assert!(text.contains(&"S2999".into()), "{ty}: {text:?}");
        assert!(!text.contains(&"S0000".into()), "{ty}: {text:?}");
    }
}

/// G246: rows, cards and items not read yet keep their place under the thumb, each a pale line,
/// where nothing was drawn.
#[test]
fn rows_not_read_yet_are_drawn_as_lines_at_their_place() {
    let cols = json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Values", "kind": "measure"}]);
    for (ty, theme) in [
        ("tableEx", Value::Null),
        ("multiRowCard", Value::Null),
        ("multiRowCard", json!({"name": "F", "fluent2": true})),
        ("slicer", Value::Null),
        ("listSlicer", Value::Null),
        ("advancedSlicerVisual", Value::Null),
    ] {
        let mut page = snap(json!([vis(
            "s",
            ty,
            10.0,
            300.0,
            rows_window(cols.clone(), "S", &[json!(1)], 0, 1000)
        )]));
        page["report"]["theme"] = theme.clone();
        let o = RenderOptions {
            hits: true,
            raw: true,
            scale: 1.0,
            scroll: HashMap::from([("s".to_string(), 1500)]),
            read_further: std::collections::HashSet::from(["s".to_string()]),
            ..opts()
        };
        let img = render_page(
            &page,
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &FontBook::bundled_only(),
            &o,
        )
        .unwrap();
        let (view, bar) = img
            .hits
            .iter()
            .find_map(|h| match &h.action {
                hits::HitAction::Menu(m) if m["kind"] == "scroll_view" => Some((m.clone(), h.shape.bounds())),
                _ => None,
            })
            .unwrap();
        let n = |k: &str| view[k].as_f64().unwrap_or(0.0) as f32;
        // down the visual, over its left half: the runs of lines of pixels where something is drawn
        let (left, top) = (bar.0 + n("area_x"), bar.1 + n("area_y"));
        let drawn = |y: f32| {
            let at = |x: f32| (y as usize * img.width as usize + x as usize) * 4;
            img.rgba
                .get(at(left + 1.0)..at(left + n("area_w") / 2.0))
                .is_some_and(|line| line.iter().any(|c| *c < 250))
        };
        let mut runs = 0;
        let mut on = false;
        for k in 0..n("area_h") as usize {
            let here = drawn(top + k as f32);
            runs += usize::from(here && !on);
            on = here;
        }
        let shown = n("shown") as usize;
        assert!(
            shown > 1 && runs >= shown,
            "{ty} {theme}: {runs} lines for {shown} rows"
        );
    }
}

#[test]
fn select_all_is_over_every_value_not_the_windows() {
    // #35: a classic list slicer of 3,000 values whose app holds a window of 1,000 of them,
    // scrolled back to its top: "Select all" says what the selection is among all 3,000 values
    let cols = json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]);
    let state = |slicer: Value| -> Option<u8> {
        let mut v = vis(
            "s",
            "slicer",
            10.0,
            300.0,
            rows_window(cols.clone(), "S", &[], 0, 1000),
        );
        v["slicer"] = slicer;
        let page = snap(json!([v]));
        let o = RenderOptions {
            hits: true,
            scroll: HashMap::from([("s".to_string(), 0)]),
            read_further: std::collections::HashSet::from(["s".to_string()]),
            windows: HashMap::from([(
                "s".to_string(),
                std::sync::Arc::new(rows_window(cols.clone(), "S", &[], 1000, 2000)),
            )]),
            ..opts()
        };
        let img = render_page(
            &page,
            0,
            &HashMap::<String, Vec<u8>>::new(),
            &FontBook::bundled_only(),
            &o,
        )
        .unwrap();
        img.hits
            .iter()
            .filter_map(|h| h.check.as_ref())
            .find(|c| c.label == "Select all")
            .map(|c| c.state)
    };
    let held: Vec<Value> = (1000..2000).map(|i| json!(format!("S{i:04}"))).collect();
    // every value held selected: 1,000 of 3,000, mixed
    let picked = state(json!({"mode": "list", "select_all": true, "selected": held}));
    assert_eq!(picked, Some(2));
    // every value but one not held: mixed too
    let all_but = state(json!({"mode": "list", "select_all": true, "selected": ["S2500"], "inverted": true}));
    assert_eq!(all_but, Some(2));
    // nothing selected: clear
    assert_eq!(state(json!({"mode": "list", "select_all": true})), Some(0));
}

/// Chart data of `rows`, each `[category, series or item, value]`, under columns `cols`; when
/// `window` = (offset, lead, count, every category, series, steps), the window `visual.rows`
/// gives of categories `offset - lead` to `offset + count` (`data.categories`), else the
/// snapshot's first `given` rows of `rows.len()` (#35).
fn chart_window(
    cols: &Value,
    rows: &[Value],
    cats: &[usize],
    window: Option<(usize, usize, usize, usize, Value, Value)>,
    given: usize,
) -> Value {
    match window {
        Some((offset, lead, count, all, series, steps)) => {
            let kept: Vec<Value> = rows
                .iter()
                .zip(cats)
                .filter(|(_, c)| (offset - lead..offset + count).contains(*c))
                .map(|(r, _)| r.clone())
                .collect();
            let mut d = data(cols.clone(), Value::Array(kept));
            d["total_rows"] = json!(rows.len());
            d["truncated"] = json!(offset + count < all);
            d["offset"] = json!(offset);
            d["categories"] =
                json!({"all": all, "offset": offset, "lead": lead, "count": count, "series": series});
            if !steps.is_null() {
                d["categories"]["steps"] = steps;
            }
            d
        }
        None => {
            let mut d = data(
                cols.clone(),
                Value::Array(rows.iter().take(given).cloned().collect()),
            );
            d["total_rows"] = json!(rows.len());
            d["truncated"] = json!(given < rows.len());
            d
        }
    }
}

/// The texts of `texts` that name a category (`K…`) or a breakdown item (`P…`).
fn named(texts: &[String]) -> Vec<String> {
    texts
        .iter()
        .filter(|t| t.starts_with('K') || t.starts_with('P'))
        .cloned()
        .collect()
}

#[test]
fn a_column_chart_of_5000_categories_scrolls_to_its_last_through_a_window() {
    // #35: the snapshot gives the first 1,000 of 5,000 categories; a window of categories read
    // past them (`data.categories`) puts the scroll range over every category and draws its
    // categories at their place, as the whole data would
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = (0..5000)
        .map(|i| json!([format!("K{i:04}"), 10 + i % 7]))
        .collect();
    let cats: Vec<usize> = (0..5000).collect();
    let page = |d: Value| snap(json!([vis("c", "clusteredColumnChart", 10.0, 400.0, d)]));
    let snapshot = page(chart_window(&cols, &rows, &cats, None, 1000));
    let (given, _) = further_view(&snapshot, "c", 1_000_000, None);
    assert_eq!(given["count"], 1000, "{given}");
    let w = chart_window(
        &cols,
        &rows,
        &cats,
        Some((4000, 0, 1000, 5000, Value::Null, Value::Null)),
        0,
    );
    let (view, text) = further_view(&snapshot, "c", 1_000_000, Some(w.clone()));
    assert_eq!(view["count"], 5000, "{view}");
    let shown = view["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0, "{view}");
    assert_eq!(view["first"], 5000 - shown, "{view}");
    assert!(text.contains(&"K4999".into()), "{text:?}");
    let (at, text) = further_view(&snapshot, "c", 4321, Some(w));
    assert_eq!(at["first"], 4321, "{at}");
    assert!(text.contains(&"K4321".into()), "{text:?}");
    // a window's categories are drawn where the whole data draws them: the first 1,000 drawn
    // whole against a window of categories 600 to 999
    let head: Vec<Value> = rows.iter().take(1000).cloned().collect();
    let (_, whole) = further_view(&page(data(cols.clone(), Value::Array(head))), "c", 700, None);
    let w = chart_window(
        &cols,
        &rows,
        &cats,
        Some((600, 0, 400, 1000, Value::Null, Value::Null)),
        0,
    );
    let (_, text) = further_view(&snapshot, "c", 700, Some(w));
    assert!(text.contains(&"K0700".into()), "{text:?}");
    assert_eq!(named(&text), named(&whole));
}

/// Window `d` cut from a result whose every item lies `by` later, among `all` of them.
fn later(mut d: Value, by: usize, all: usize) -> Value {
    let add = |v: &mut Value| {
        if let Some(n) = v.as_u64() {
            *v = json!(n + by as u64);
        }
    };
    for p in ["/offset", "/categories/offset", "/categories/steps/offset"] {
        if let Some(v) = d.pointer_mut(p) {
            add(v);
        }
    }
    for p in ["/categories/all", "/categories/steps/all", "/total_rows"] {
        if let Some(v) = d.pointer_mut(p) {
            *v = json!(all);
        }
    }
    d
}

/// G165: a window past the 1,000,000th item is drawn there as one near the first is: the scroll
/// range is the whole result's, and the items drawn are the window's.
#[test]
fn windows_past_a_million_items_are_drawn_at_their_place() {
    let (all, by) = (3_000_000, 2_400_000);
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = (0..5000)
        .map(|i| json!([format!("K{i:04}"), 10 + i % 7]))
        .collect();
    let cats: Vec<usize> = (0..5000).collect();
    let given = chart_window(&cols, &rows, &cats, None, 1000);
    let held = |offset: usize| {
        let place = (offset, 0, 1000, 5000, Value::Null, Value::Null);
        chart_window(&cols, &rows, &cats, Some(place), 0)
    };
    for ty in ["clusteredColumnChart", "clusteredBarChart", "lineChart"] {
        let page = snap(json!([vis("c", ty, 10.0, 400.0, given.clone())]));
        let (near, near_text) = further_view(&page, "c", 2_300, Some(held(2_000)));
        let far = later(held(2_000), by, all);
        let (view, text) = further_view(&page, "c", by + 2_300, Some(far.clone()));
        assert_eq!(view["first"], by + 2_300, "{ty}: {view}");
        assert_eq!(view["count"], all, "{ty}: {view}");
        assert_eq!(view["shown"], near["shown"], "{ty}");
        assert!(named(&text).contains(&"K2300".into()), "{ty}: {text:?}");
        assert_eq!(text, near_text, "{ty}");
        // away from the window held: no category, the scroll bar where the reader is and the
        // window's value axis
        for first in [0, 1_500_000] {
            let (view, text) = further_view(&page, "c", first, Some(far.clone()));
            assert_eq!(
                (&view["first"], &view["count"]),
                (&json!(first), &json!(all)),
                "{ty}"
            );
            assert_eq!(view["shown"], near["shown"], "{ty}");
            assert_eq!(named(&text), Vec::<String>::new(), "{ty}");
            assert!(text.contains(&"10".into()), "{ty}: {text:?}");
        }
        // the last item ends the range
        let (view, _) = further_view(&page, "c", 5_000_000, Some(far));
        let shown = view["shown"].as_u64().unwrap_or(0);
        assert_eq!(view["first"], all as u64 - shown, "{ty}: {view}");
    }
    let cols = json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"}]);
    let page = snap(json!([vis(
        "c",
        "tableEx",
        10.0,
        300.0,
        rows_window(cols.clone(), "T", &[], 0, 1000)
    )]));
    let far = later(rows_window(cols, "T", &[], 1000, 2000), by, all);
    let (view, text) = further_view(&page, "c", by + 1_200, Some(far));
    assert_eq!(
        (&view["first"], &view["count"]),
        (&json!(by + 1_200), &json!(all))
    );
    assert!(text.contains(&"T1200".into()), "{text:?}");
}

/// G165: a visual whose rows past those drawn cannot be read says how many it shows and of how
/// many, and its note why; one whose result is read up to a row ends its scroll range there.
#[test]
fn a_visual_says_the_rows_it_does_not_read() {
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = (0..1000).map(|i| json!([format!("K{i:04}"), i])).collect();
    let mut d = data(cols.clone(), json!(rows));
    d["total_rows"] = json!(6_000_000);
    d["truncated"] = json!(true);
    let drawn = |ty: &str, d: &Value, o: RenderOptions| {
        let page = snap(json!([vis("c", ty, 10.0, 400.0, d.clone())]));
        let o = RenderOptions {
            text_dump: true,
            hits: true,
            ..o
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let img = render_page(&page, 0, &none, &FontBook::bundled_only(), &o).unwrap();
        let count = img.hits.iter().find_map(|h| match &h.action {
            hits::HitAction::Menu(m) if m["kind"] == "scroll_view" => m["count"].as_u64(),
            _ => None,
        });
        let texts: Vec<String> = img.texts.into_iter().map(|r| r.text).collect();
        (texts, img.visuals[0].note.clone().unwrap_or_default(), count)
    };
    let refused = || RenderOptions {
        unread: HashMap::from([("c".to_string(), "too many rows".to_string())]),
        ..opts()
    };
    for ty in ["clusteredColumnChart", "tableEx", "pivotTable"] {
        let mut d = d.clone();
        if ty != "clusteredColumnChart" {
            d["columns"][0]["role"] = json!(if ty == "tableEx" { "Values" } else { "Rows" });
            d["columns"][1]["role"] = json!("Values");
        }
        let (texts, note, _) = drawn(ty, &d, refused());
        assert!(
            texts.iter().any(|t| t == "First rows only: 1,000 / 6,000,000"),
            "{ty}: {texts:?}"
        );
        assert!(
            note.contains("1000 rows of 6000000") && note.contains("too many rows"),
            "{ty}: {note}"
        );
        let (texts, note, _) = drawn(ty, &d, opts());
        assert!(
            !texts.iter().any(|t| t.starts_with("First rows")),
            "{ty}: {texts:?}"
        );
        assert_eq!(note, "", "{ty}");
    }
    // a slicer says it when it lists its items
    for (mode, says) in [("list", true), ("dropdown", false)] {
        let mut v = vis("c", "slicer", 10.0, 300.0, d.clone());
        v["data"]["columns"][0]["role"] = json!("Values");
        v["slicer"] = json!({"mode": mode});
        let o = RenderOptions {
            text_dump: true,
            ..refused()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let img = render_page(&snap(json!([v])), 0, &none, &FontBook::bundled_only(), &o).unwrap();
        let said = img.texts.iter().any(|r| r.text.starts_with("First rows"));
        assert_eq!(said, says, "{mode}");
    }
    // read up to row 2,500: what is past it is not in the scroll range
    d["columns"][0]["role"] = json!("Values");
    d["unread"] = json!({"from": 2_500, "why": "too many rows"});
    let further = RenderOptions {
        read_further: std::collections::HashSet::from(["c".to_string()]),
        ..opts()
    };
    let (texts, note, count) = drawn("tableEx", &d, further);
    assert_eq!(count, Some(2_500));
    assert!(
        texts.iter().any(|t| t == "First rows only: 2,500 / 6,000,000"),
        "{texts:?}"
    );
    assert!(note.contains("2500 rows of 6000000"), "{note}");
    assert!(crate::further::covers(
        &json!({"rows": [[1], [2]], "truncated": true, "unread": {"from": 2_500}}),
        2_498,
        2_499,
        201
    ));
    assert_eq!(crate::further::within(&d, 5_999_999), 2_499);
}

#[test]
fn a_clustered_bar_chart_of_3000_categories_and_3_series_keeps_its_legend_and_colours_across_windows() {
    // #35: series A, B and C; past category 2,000 A has no value, so a window there gives B and
    // C only: its legend, series and colours are still the whole result's (`categories.series`)
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Kind", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let (mut rows, mut cats) = (Vec::new(), Vec::new());
    for i in 0..3000usize {
        for s in ["A", "B", "C"] {
            if s == "A" && i >= 2000 {
                continue;
            }
            rows.push(json!([format!("K{i:04}"), s, 5 + i % 9]));
            cats.push(i);
        }
    }
    let series = json!(["A", "B", "C"]);
    let page = |d: Value| {
        let mut v = vis("b", "clusteredBarChart", 10.0, 400.0, d);
        v["height"] = json!(300);
        snap(json!([v]))
    };
    let first = page(chart_window(
        &cols,
        &rows,
        &cats,
        Some((0, 0, 1000, 3000, series.clone(), Value::Null)),
        0,
    ));
    let last = page(chart_window(
        &cols,
        &rows,
        &cats,
        Some((2000, 0, 1000, 3000, series.clone(), Value::Null)),
        0,
    ));
    let legend = |t: &[String]| -> Vec<String> {
        t.iter()
            .filter(|x| ["A", "B", "C"].contains(&x.as_str()))
            .cloned()
            .collect()
    };
    let (v0, t0) = further_view(&first, "b", 0, None);
    let (v1, t1) = further_view(&last, "b", 1_000_000, None);
    assert_eq!(
        (v0["count"].clone(), v1["count"].clone()),
        (json!(3000), json!(3000))
    );
    assert_eq!(v1["across"], false, "{v1}");
    assert_eq!(legend(&t0), vec!["A", "B", "C"], "{t0:?}");
    assert_eq!(legend(&t1), legend(&t0), "{t1:?}");
    // scrolled to the last category
    let shown = v1["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0, "{v1}");
    assert_eq!(v1["first"], 3000 - shown, "{v1}");
    // the series and their colours, window by window
    let fonts = FontBook::bundled_only();
    let ctx = data::Ctx::new(&first, &fonts, None);
    let colours = |p: &Value| -> Vec<(String, canvas::Rgb)> {
        let v = &p["report"]["pages"][0]["visuals"][0];
        let ds = data::dataset(v, &ctx);
        data::chart_data(&ds, &ctx, None, 1000)
            .series
            .iter()
            .map(|s| (s.name.clone(), s.color))
            .collect()
    };
    assert_eq!(colours(&first).len(), 3);
    assert_eq!(colours(&last), colours(&first));
}

#[test]
fn a_waterfalls_breakdown_scrolls_past_1000_categories_through_a_window() {
    // #35: a waterfall of 1,500 categories, each with items P0 to P2; a window of steps read past
    // the snapshot's starts on a category, after the one its first steps change from
    // (`categories.lead`), and says where its steps lie (`categories.steps`): the scroll range
    // spans every step and the steps are those the whole data draws there
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Product", "role": "Breakdown", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let (mut rows, mut cats) = (Vec::new(), Vec::new());
    for i in 0..1500usize {
        for k in 0..3usize {
            rows.push(json!([
                format!("K{i:04}"),
                format!("P{k}"),
                1 + (i * 7 + k * 3) % 11
            ]));
            cats.push(i);
        }
    }
    let steps_of = |rows: &[Value]| {
        let columns = cols.as_array().cloned().unwrap_or_default();
        let value = |r: usize, c: usize| rows[r][c].clone();
        waterfall_steps(&columns, rows.len(), &value, None, &Value::Null).unwrap_or_default()
    };
    let steps = steps_of(&rows);
    assert_eq!(steps.len(), 1500);
    let all: usize = steps.iter().sum();
    let page = |d: Value| {
        let mut v = vis("wf", "waterfallChart", 0.0, 400.0, d);
        v["height"] = json!(330);
        v["fields"] = json!([{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"},
                             {"role": "Breakdown", "kind": "column", "table": "Sales", "name": "Product"},
                             {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}]);
        snap(json!([v]))
    };
    let window = |offset: usize, count: usize| {
        let before: usize = steps.iter().take(offset).sum();
        let held: usize = steps.iter().skip(offset).take(count).sum();
        chart_window(
            &cols,
            &rows,
            &cats,
            Some((
                offset,
                usize::from(offset > 0),
                count,
                1500,
                Value::Null,
                json!({"all": all, "offset": before, "count": held}),
            )),
            0,
        )
    };
    // the renderer lays out the steps the engine counts: 300 categories drawn whole
    let small: Vec<Value> = rows.iter().take(900).cloned().collect();
    let small_steps: usize = steps_of(&small).iter().sum();
    let (v, _) = further_view(&page(data(cols.clone(), Value::Array(small))), "wf", 0, None);
    assert_eq!(v["count"], small_steps, "{v}");
    // the end of the whole waterfall
    let snapshot = page(chart_window(&cols, &rows, &cats, None, 1000));
    let (view, text) = further_view(&snapshot, "wf", 1_000_000, Some(window(1200, 300)));
    assert_eq!(view["count"], all, "{view}");
    let shown = view["shown"].as_u64().unwrap_or(0) as usize;
    assert_eq!(view["first"], all - shown, "{view}");
    assert!(text.contains(&"K1499".into()), "{text:?}");
    // a window's steps are those the whole data draws there: the first 600 categories drawn
    // whole against a window of categories 400 to 599 (after category 399)
    let head: Vec<Value> = rows.iter().take(1800).cloned().collect();
    let head_steps: usize = steps.iter().take(600).sum();
    let at: usize = steps.iter().take(450).sum();
    let (_, drawn) = further_view(&page(data(cols.clone(), Value::Array(head))), "wf", at, None);
    let mut w = window(400, 200);
    w["categories"]["all"] = json!(600);
    w["categories"]["steps"]["all"] = json!(head_steps);
    let (wv, windowed) = further_view(&snapshot, "wf", at, Some(w));
    assert_eq!(wv["first"], at, "{wv}");
    assert!(named(&windowed).contains(&"K0450".into()), "{windowed:?}");
    assert_eq!(named(&windowed), named(&drawn));
    // the same window past the 1,000,000th step (G165)
    let mut w = window(400, 200);
    w["categories"]["steps"]["all"] = json!(3_000_000);
    let before = w["categories"]["steps"]["offset"].as_u64().unwrap_or(0) as usize;
    w["categories"]["steps"]["offset"] = json!(before + 2_000_000);
    let (wv, far) = further_view(&snapshot, "wf", 2_000_000 + at, Some(w));
    assert_eq!(
        (&wv["first"], &wv["count"]),
        (&json!(2_000_000 + at), &json!(3_000_000)),
        "{wv}"
    );
    assert_eq!(named(&far), named(&drawn));
}

#[test]
fn a_line_chart_of_5000_categories_scrolls_to_its_last_through_a_window() {
    // #35: a line over a categorical axis scrolls its categories past the least category width
    // as a column chart does (Desktop 2.161.851.0, `crates/engine/tests/desktop/overflow_g165.json`);
    // a window read past the snapshot's 1,000 puts every category in the
    // scroll range and draws its categories where the whole data draws them
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = (0..5000)
        .map(|i| json!([format!("K{i:04}"), 10 + i % 7]))
        .collect();
    let cats: Vec<usize> = (0..5000).collect();
    let page = |d: Value| snap(json!([vis("l", "lineChart", 10.0, 400.0, d)]));
    let snapshot = page(chart_window(&cols, &rows, &cats, None, 1000));
    let (given, _) = further_view(&snapshot, "l", 0, None);
    assert_eq!(given["count"], 1000, "{given}");
    let w = chart_window(
        &cols,
        &rows,
        &cats,
        Some((4000, 0, 1000, 5000, Value::Null, Value::Null)),
        0,
    );
    let (view, text) = further_view(&snapshot, "l", 1_000_000, Some(w));
    assert_eq!(view["count"], 5000, "{view}");
    let shown = view["shown"].as_u64().unwrap_or(0) as usize;
    assert!(shown > 0 && shown < 5000, "{view}");
    assert_eq!(view["first"], 5000 - shown, "{view}");
    // the labels drawn are the last categories'
    let last = named(&text);
    assert!(!last.is_empty(), "{text:?}");
    assert!(
        last.iter().all(|k| *k >= format!("K{:04}", 5000 - shown)),
        "{last:?}"
    );
    // a window's categories are drawn where the whole data draws them
    let head: Vec<Value> = rows.iter().take(1000).cloned().collect();
    let (_, whole) = further_view(&page(data(cols.clone(), Value::Array(head))), "l", 500, None);
    let w = chart_window(
        &cols,
        &rows,
        &cats,
        Some((400, 0, 600, 1000, Value::Null, Value::Null)),
        0,
    );
    let (_, text) = further_view(&snapshot, "l", 500, Some(w));
    assert!(!named(&text).is_empty(), "{text:?}");
    assert_eq!(named(&text), named(&whole));
    // as many categories as the least width allows fit without a scroll bar; 400 no longer do
    let fit: Vec<Value> = rows.iter().take(10).cloned().collect();
    let (view, _) = further_view(&page(data(cols.clone(), Value::Array(fit))), "l", 0, None);
    assert!(view.is_null(), "{view}");
    let many: Vec<Value> = rows.iter().take(400).cloned().collect();
    let (view, _) = further_view(&page(data(cols.clone(), Value::Array(many))), "l", 0, None);
    let shown = view["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0 && shown < 400, "{view}");
}

#[test]
fn a_stacked_area_keeps_its_legend_and_colours_across_windows() {
    // #35: series A, B and C, A without values past category 2,000: a window there keeps the
    // whole result's legend, series and colours (`categories.series`) and scrolls to the last
    let cols = json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Kind", "role": "Series", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let (mut rows, mut cats) = (Vec::new(), Vec::new());
    for i in 0..3000usize {
        for s in ["A", "B", "C"] {
            if s == "A" && i >= 2000 {
                continue;
            }
            rows.push(json!([format!("K{i:04}"), s, 5 + i % 9]));
            cats.push(i);
        }
    }
    let series = json!(["A", "B", "C"]);
    let page = |d: Value| snap(json!([vis("a", "stackedAreaChart", 10.0, 400.0, d)]));
    let first = page(chart_window(
        &cols,
        &rows,
        &cats,
        Some((0, 0, 1000, 3000, series.clone(), Value::Null)),
        0,
    ));
    let last = page(chart_window(
        &cols,
        &rows,
        &cats,
        Some((2000, 0, 1000, 3000, series.clone(), Value::Null)),
        0,
    ));
    let legend = |t: &[String]| -> Vec<String> {
        t.iter()
            .filter(|x| ["A", "B", "C"].contains(&x.as_str()))
            .cloned()
            .collect()
    };
    let (v0, t0) = further_view(&first, "a", 0, None);
    let (v1, t1) = further_view(&last, "a", 1_000_000, None);
    assert_eq!(
        (v0["count"].clone(), v1["count"].clone()),
        (json!(3000), json!(3000))
    );
    assert_eq!(legend(&t0), vec!["A", "B", "C"], "{t0:?}");
    assert_eq!(legend(&t1), legend(&t0), "{t1:?}");
    let shown = v1["shown"].as_u64().unwrap_or(0);
    assert!(shown > 0, "{v1}");
    assert_eq!(v1["first"], 3000 - shown, "{v1}");
    // the series and their colours, window by window
    let fonts = FontBook::bundled_only();
    let ctx = data::Ctx::new(&first, &fonts, None);
    let colours = |p: &Value| -> Vec<(String, canvas::Rgb)> {
        let v = &p["report"]["pages"][0]["visuals"][0];
        let ds = data::dataset(v, &ctx);
        data::chart_data(&ds, &ctx, None, 1000)
            .series
            .iter()
            .map(|s| (s.name.clone(), s.color))
            .collect()
    };
    assert_eq!(colours(&first).len(), 3);
    assert_eq!(colours(&last), colours(&first));
}

/// The category of each point visual `name` of `page` draws (its selection regions), the app
/// holding window `window` of its data, if any.
fn points_drawn(page: &Value, name: &str, window: Option<Value>) -> Vec<f64> {
    let o = RenderOptions {
        hits: true,
        read_further: std::collections::HashSet::from([name.to_string()]),
        windows: window
            .map(|w| HashMap::from([(name.to_string(), std::sync::Arc::new(w))]))
            .unwrap_or_default(),
        ..opts()
    };
    let img = render_page(
        page,
        0,
        &HashMap::<String, Vec<u8>>::new(),
        &FontBook::bundled_only(),
        &o,
    )
    .unwrap();
    img.hits
        .iter()
        .filter(|h| h.visual == name)
        .filter_map(|h| match &h.action {
            hits::HitAction::Send { action, .. } if action["action"] == "select" => {
                action["point"].as_array()?.first()?["v"].as_f64()
            }
            _ => None,
        })
        .collect()
}

#[test]
fn a_line_over_a_continuous_axis_draws_its_whole_range_from_its_reduced_points() {
    // #35: a continuous axis is not scrolled. The snapshot's first 1,000 points of a 50,000-point
    // series are drawn whole (400 before); the window of the whole series reduced for drawing
    // (`data.categories.sampled`) is drawn whole: its last point, the spike in its middle, at
    // most 3,500 points
    let cols = json!([{"name": "N", "role": "Category", "kind": "column", "data_type": "int64"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows: Vec<Value> = (0..50_000i64)
        .map(|i| json!([i, if i == 31_337 { 1_000_000 } else { i % 100 }]))
        .collect();
    let keep = crate::continuous_keep(&data(cols.clone(), Value::Array(rows.clone()))).unwrap_or_default();
    let kept: Vec<Value> = rows
        .iter()
        .zip(&keep)
        .filter(|(_, k)| **k)
        .map(|(r, _)| r.clone())
        .collect();
    assert!(
        kept.len() > 1000 && kept.len() <= crate::MAX_POINTS,
        "{}",
        kept.len()
    );
    let mut snapshot = data(
        cols.clone(),
        Value::Array(rows.iter().take(1000).cloned().collect()),
    );
    snapshot["total_rows"] = json!(50_000);
    snapshot["truncated"] = json!(true);
    let page = snap(json!([vis("l", "lineChart", 10.0, 400.0, snapshot)]));
    let first = points_drawn(&page, "l", None);
    assert_eq!(first.len(), 1000);
    let (view, _) = further_view(&page, "l", 0, None);
    assert!(view.is_null(), "no scroll bar: {view}");
    let mut w = data(cols, Value::Array(kept.clone()));
    w["total_rows"] = json!(kept.len());
    w["truncated"] = json!(false);
    w["categories"] = json!({"all": kept.len(), "offset": 0, "lead": 0, "count": kept.len(),
                             "sampled": 50_000});
    let all = points_drawn(&page, "l", Some(w));
    assert_eq!(all.len(), kept.len());
    assert!(
        all.contains(&0.0) && all.contains(&49_999.0),
        "the axis spans every point"
    );
    assert!(all.contains(&31_337.0), "the spike is drawn");
}

#[test]
fn a_hierarchy_slicers_top_level_items_scroll_past_1000_through_a_window() {
    // #35: a slicer of Region and Kind under it lists its 3,000 top-level items; windows of them
    // (`data.categories`, every row under each) take their place among all of them
    let cols = json!([{"name": "Region", "role": "Values", "kind": "column", "data_type": "string"},
                      {"name": "Kind", "role": "Values", "kind": "column", "data_type": "string"}]);
    let (mut rows, mut cats) = (Vec::new(), Vec::new());
    for i in 0..3000usize {
        for s in ["x", "y"] {
            rows.push(json!([format!("S{i:04}"), s]));
            cats.push(i);
        }
    }
    let page = |d: Value| snap(json!([vis("s", "slicer", 10.0, 300.0, d)]));
    let snapshot = page(chart_window(&cols, &rows, &cats, None, 1000));
    let w = |offset: usize| {
        chart_window(
            &cols,
            &rows,
            &cats,
            Some((offset, 0, 1000, 3000, Value::Null, Value::Null)),
            0,
        )
    };
    let (view, text) = further_view(&snapshot, "s", 1500, Some(w(1000)));
    assert_eq!(view["unit"], "items", "{view}");
    assert_eq!(view["count"], 3000, "{view}");
    assert_eq!(view["first"], 1500, "{view}");
    assert!(text.contains(&"S1500".into()), "{text:?}");
    assert!(!text.contains(&"S0000".into()), "{text:?}");
    let (view, text) = further_view(&snapshot, "s", 1_000_000, Some(w(2000)));
    let shown = view["shown"].as_u64().unwrap_or(0);
    assert_eq!(view["first"], 3000 - shown, "{view}");
    assert!(text.contains(&"S2999".into()), "{text:?}");
}

#[test]
fn small_multiples_scroll_through_500_multiples_to_the_last() {
    // #35: 500 multiples (2 categories each) in a grid of 2 rows of 3: the grid scrolls by rows
    // of panels from the reader's multiple, its range every multiple, and the last is drawn at
    // the end; through a window of multiples read past the snapshot's (`data.multiples`) too
    let cols = json!([{"name": "Year", "role": "Rows", "kind": "column", "data_type": "string"},
                      {"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Y", "kind": "measure"}]);
    let rows = |from: usize, to: usize| -> Value {
        Value::Array(
            (from..to)
                .flat_map(|i| {
                    [
                        json!([format!("M{i:03}"), "a", 10 + i]),
                        json!([format!("M{i:03}"), "b", 3]),
                    ]
                })
                .collect(),
        )
    };
    let mut v = vis(
        "s",
        "clusteredColumnChart",
        0.0,
        600.0,
        data(cols.clone(), rows(0, 500)),
    );
    v["height"] = json!(330);
    v["format"] =
        json!({"small_multiples": {"column": 0, "rows": 2, "columns": 3}, "legend": {"show": false}});
    let page = snap(json!([v.clone()]));
    let (view, text) = scrolled_view(&page, "s", None);
    assert_eq!(view["unit"], "multiples", "{view}");
    assert_eq!(view["count"], 500, "{view}");
    assert_eq!(view["shown"], 6, "{view}");
    assert_eq!(view["per"], 3, "{view}");
    assert!(
        text.contains(&"M000".into()) && !text.contains(&"M499".into()),
        "{text:?}"
    );
    // a position inside a row starts the grid on that row
    let (mid, text) = scrolled_view(&page, "s", Some(250));
    assert_eq!(mid["first"], 249, "{mid}");
    assert!(
        text.contains(&"M249".into()) && !text.contains(&"M248".into()),
        "{text:?}"
    );
    let (end, text) = scrolled_view(&page, "s", Some(10_000));
    assert_eq!(end["first"], 495, "{end}");
    assert!(text.contains(&"M499".into()), "{text:?}");
    assert!(
        end["thumb_at"].as_f64() > view["thumb_at"].as_f64(),
        "{end} {view}"
    );
    // the snapshot gives the first 100 multiples; a window of multiples 480 to 499 draws the
    // last at the end of the whole grid
    v["data"] = data(cols.clone(), rows(0, 100));
    v["data"]["truncated"] = json!(true);
    let snapshot = snap(json!([v]));
    let mut w = data(cols, rows(480, 500));
    w["multiples"] = json!({"all": 500, "offset": 480, "count": 20});
    let (view, text) = further_view(&snapshot, "s", 10_000, Some(w));
    assert_eq!(view["count"], 500, "{view}");
    assert_eq!(view["first"], 495, "{view}");
    assert!(
        text.contains(&"M499".into()) && text.contains(&"M498".into()),
        "{text:?}"
    );
}

/// The label of a negative bar moved inside its end (R50) reads on the bar, whatever colour it
/// was given for the page around it.
#[test]
fn a_label_moved_inside_a_negative_bar_reads_on_it() {
    let rows = json!([["North", -9.3], ["South", -10.0], ["East", -9.7]]);
    for t in ["clusteredColumnChart", "clusteredBarChart"] {
        for (ink, fill) in [
            ("#222222", "#1F3A5F"),
            ("#F0F0F0", "#DDE6F0"),
            ("#222222", "#FFD54F"),
        ] {
            let v = json!([{"name": "c", "type": t, "x": 0, "y": 0, "width": 480, "height": 260,
                "data": data(json!([{"name": "Region", "role": "Category", "kind": "column", "data_type": "string"},
                                    {"name": "Total", "role": "Y", "kind": "measure", "format_string": "0.0"}]), rows.clone()),
                "format": {"labels": {"show": true, "color": ink}}}]);
            let mut s = snap(v);
            s["report"]["theme"] =
                json!({"data_colors": [fill], "background": "#FFFFFF", "foreground": "#222222"});
            let labels: Vec<_> = texts(&s)
                .into_iter()
                .filter(|r| r.text.starts_with("-9.3"))
                .collect();
            assert_eq!(labels.len(), 1, "{t}");
            let fill = Rgb::parse(fill).unwrap();
            let best = labels[0].color.contrast(fill);
            let kept = Rgb::parse(ink).unwrap().contrast(fill);
            assert!(
                best >= kept.max(Rgb::WHITE.contrast(fill)).min(4.5),
                "{t}: {ink} on its bar"
            );
        }
    }
}

/// The data labels of a line, a ribbon chart and a treemap take the size the report gives them, a treemap's
/// names theirs, and a ribbon chart's labels its display units.
#[test]
fn data_labels_take_their_own_size() {
    let category =
        |role: &str| json!({"name": "Region", "role": role, "kind": "column", "data_type": "string"});
    let value = |role: &str| json!({"name": "Total", "role": role, "kind": "measure"});
    let rows = json!([["North", 1200.0], ["South", 1800.0], ["East", 1500.0]]);
    let year = json!({"name": "Year", "role": "Series", "kind": "column", "data_type": "string"});
    let years = json!([["North", "a", 1200.0], ["South", "a", 1800.0]]);
    for (kind, cols, rows) in [
        ("lineChart", json!([category("Category"), value("Y")]), &rows),
        ("treemap", json!([category("Group"), value("Values")]), &rows),
        (
            "ribbonChart",
            json!([category("Category"), year, value("Y")]),
            &years,
        ),
    ] {
        let sizes = |labels: Value| {
            let mut v = frameless(kind, 500.0, 340.0, cols.clone(), rows.clone());
            v["format"]["data_labels"] = json!(true);
            v["format"]["labels"] = labels;
            v["format"]["category_labels"] = json!({"font_size": 15});
            // no tick of the axis is one of the labels
            v["format"]["y_axis"] = json!({"show": false});
            let runs = texts(&snap(json!([v])));
            let of = |t: &str| runs.iter().find(|r| r.text == t).map(|r| r.size);
            (of("1,800"), of("South"))
        };
        let (small, name) = sizes(json!({"font_size": 9, "display_units": 1}));
        let (large, _) = sizes(json!({"font_size": 18, "display_units": 1}));
        assert!(small.is_some() && large > small, "{kind}: {small:?} {large:?}");
        if kind == "treemap" {
            assert!(small < name && name < large, "{kind}: {name:?}");
        }
    }
}

/// A treemap's group takes the colour the report gives it, on all its details.
#[test]
fn a_treemaps_group_takes_its_own_colour() {
    let cols = json!([{"name": "Category", "role": "Group", "kind": "column", "data_type": "string"},
                      {"name": "Product", "role": "Details", "kind": "column", "data_type": "string"},
                      {"name": "Total", "role": "Values", "kind": "measure"}]);
    let rows = json!([
        ["Bikes", "Road", 300.0],
        ["Parts", "Chains", 150.0],
        ["Parts", "Tyres", 120.0]
    ]);
    let mut v = frameless("treemap", 500.0, 340.0, cols, rows);
    v["format"]["series_colors"] = json!([{"value": "Parts", "color": "#D01010"}]);
    let s = snap(json!([v]));
    let pm = tiny_skia::Pixmap::decode_png(&render(&s).png).unwrap();
    let runs = texts(&s);
    let fill = |name: &str| {
        let r = runs.iter().find(|r| r.text == name).unwrap();
        let p = pm.pixel((r.x - 4.0) as u32, (r.y + r.h / 2.0) as u32).unwrap();
        Rgb(p.red(), p.green(), p.blue())
    };
    assert_eq!(fill("Chains"), Rgb(0xD0, 0x10, 0x10));
    assert_eq!(fill("Tyres"), fill("Chains"));
    assert_ne!(fill("Road"), fill("Chains"));
}

/// G1227: key influencers without an estimate say why in the language of the report's words, for a cause of ours.
#[test]
fn why_there_is_no_estimate_is_said_in_the_readers_language() {
    let text = |lang: &str, estimate: Value| -> String {
        let mut v = vis(
            "k",
            "keyDriversVisual",
            0.0,
            600.0,
            json!({"status": "ok", "columns": [], "rows": []}),
        );
        v["key_influencers"] = json!({"target": "Total", "explain_by": ["Region"], "estimate": estimate});
        let mut page = snap(json!([v]));
        page["ui"] = json!({"strings_language": lang, "strings": {}});
        let o = RenderOptions {
            text_dump: true,
            ..opts()
        };
        let none = HashMap::<String, Vec<u8>>::new();
        let img = render_page(&page, 0, &none, &FontBook::bundled_only(), &o).unwrap();
        img.texts
            .into_iter()
            .map(|t| t.text)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let late = json!({"status": "pending", "cause": "time", "reason": "the estimate did not finish"});
    let fr = text("fr", late.clone());
    assert!(fr.contains("abouti") && !fr.contains("did not finish"), "{fr}");
    assert!(text("en", late).contains("it did not"));
    // a reason of the evaluator's own stays as it is
    let other = json!({"status": "unavailable", "reason": "unknown column"});
    assert!(text("fr", other).contains("unknown column"));
}
