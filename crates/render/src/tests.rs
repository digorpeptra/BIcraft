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
fn no_data_is_a_faded_preview() {
    let s = snap(
        json!([{"name": "v", "type": "clusteredColumnChart", "x": 0, "y": 0, "width": 300, "height": 200,
        "fields": [{"role": "Category", "kind": "column", "table": "Sales", "name": "Region"}, {"role": "Y", "kind": "measure", "table": "Sales", "name": "Total"}],
        "data": {"status": "unavailable", "reason": "no table data"}}]),
    );
    let img = render(&s);
    assert_eq!(img.visuals[0].status, "preview");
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

/// Power BI Desktop 2.160.1233.0 (Fluent 2 base theme, 2026-12-14, docs/render.md): a chart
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
    // Desktop draws a KPI without a trend axis as an empty box
    let kpi = json!([{"name": "k", "type": "kpi", "x": 0, "y": 0, "width": 300, "height": 200,
        "data": data(json!([{"name": "Total", "role": "Indicator", "kind": "measure"}]), json!([[5.0]]))}]);
    assert!(ink(&render(&snap(kpi))) < 0.0005);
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
    let cl = axes::cat_labels(&ctx, shown, b.step, px, 300.0, &f);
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
    assert_eq!(render(&bad).visuals[0].status, "preview");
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

/// A waterfall with a breakdown splits each category's step into the change of each breakdown
/// item, the largest first, the five largest shown and the rest summed into "Other"; the
/// category's label stays under its steps and each step selects its category.
#[test]
fn a_waterfall_breakdown_splits_each_step_by_item() {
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
    // North: g f e d c, then a + b as Other; South: x then y (z changes nothing)
    assert_eq!(items, ["g", "f", "e", "d", "c", "Other", "x", "y"], "{steps:?}");
    let other = steps
        .iter()
        .find(|(h, _)| item(h) == "Other")
        .map(|(h, a)| (h.tip.clone(), a["point"].clone()));
    let (tip, point) = other.unwrap_or_default();
    assert!(tip.contains(&("Total".to_string(), "3".to_string())), "{tip:?}");
    assert_eq!(point, json!([{"c": 0, "v": "North"}]));
    // each step's height follows its change: g (7) is the tallest, y the shortest
    let h = |k: usize| steps.get(k).map_or(0.0, |(h, _)| h.shape.bounds().3);
    assert!(h(0) > h(1) && h(1) > h(4) && h(7) < h(6), "{steps:?}");
    // the category labels, each centred under its steps, and the total's
    let runs = texts(&s);
    let row = runs.iter().find(|r| r.text == "North").map_or(0.0, |r| r.y);
    // on the category labels' row (the legend also says "Total")
    let x_of = |t: &str| {
        runs.iter()
            .find(|r| r.text == t && (r.y - row).abs() < 1.0)
            .map(|r| r.x + r.w / 2.0)
    };
    let (north, south, total) = (x_of("North"), x_of("South"), x_of("Total"));
    let (Some(north), Some(south), Some(total)) = (north, south, total) else {
        panic!("labels: {runs:?}");
    };
    let mid = |a: usize, b: usize| {
        let (x0, _, _, _) = steps[a].0.shape.bounds();
        let (x1, _, w1, _) = steps[b].0.shape.bounds();
        (x0 + x1 + w1) / 2.0
    };
    assert!(
        (north - mid(0, 5)).abs() < 2.0,
        "North at {north}, its steps at {}",
        mid(0, 5)
    );
    assert!(
        (south - mid(6, 7)).abs() < 2.0,
        "South at {south}, its steps at {}",
        mid(6, 7)
    );
    assert!(north < south && south < total);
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

/// Power BI Desktop 2.160.1233.0 (2026-12-13, `oracle-gen charts`, page Bare; docs/render.md
/// "Categories"): a column chart with both axes and the title hidden puts its plot's top 14 px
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

/// What Power BI Desktop 2.161.732.0 drew of the render test report (docs/render.md, "Desktop
/// capture of the render test report").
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
