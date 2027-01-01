//! What a report looks like, checked (G343): `report.contrast` and the `contrast` rule of
//! `project.test`, its composition rules (`grid`, `gutters`, `equal_heights`, `explicit_sort`,
//! `max_slicers_per_page`), and the best-practice rule on unnecessary measures with a report open.

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

/// Sales with rows (DATATABLE), a visible measure and a hidden one.
const MODEL: &str = r##"{
 "name": "Looks", "compatibilityLevel": 1567,
 "model": {
  "culture": "en-US",
  "tables": [{
    "name": "Sales",
    "columns": [
     {"type": "calculatedTableColumn", "name": "Category", "dataType": "string", "sourceColumn": "[Category]"},
     {"type": "calculatedTableColumn", "name": "Amount", "dataType": "double", "sourceColumn": "[Amount]"}
    ],
    "partitions": [{"name": "Sales", "source": {"type": "calculated", "expression":
      "DATATABLE(\"Category\", STRING, \"Amount\", DOUBLE, {{\"Toys\", 40}, {\"Wheels\", 100}, {\"Boats\", 70}})"}}],
    "measures": [
     {"name": "Total", "expression": "SUM(Sales[Amount])", "formatString": "#,0"},
     {"name": "Headline", "expression": "\"Sales of the year\"", "isHidden": true},
     {"name": "Forgotten", "expression": "1", "isHidden": true}
    ]
  }]
 }
}"##;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or_else(|| panic!("no text: {v}")).to_string()
}

struct Report {
    s: Session,
    page: String,
    _dir: TempDir,
}

impl Report {
    /// The model with a one-page report on built-in theme `theme`.
    fn new(theme: &str) -> Report {
        let dir = TempDir::new("engine-look-checks");
        let bim = dir.path().join("model.bim");
        std::fs::write(&bim, MODEL).unwrap();
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": bim}));
        run(&mut s, "report.new", json!({}));
        run(&mut s, "theme.set", json!({"builtin": theme}));
        let page = s.report.as_ref().unwrap().pages[0].name.clone();
        Report { s, page, _dir: dir }
    }

    fn add(&mut self, kind: &str, at: [i64; 4], fields: Value) -> String {
        let v = run(
            &mut self.s,
            "visual.add",
            json!({"page": self.page, "visual_type": kind, "x": at[0], "y": at[1], "width": at[2],
                   "height": at[3], "fields": fields}),
        );
        text(&v["visual"])
    }

    fn chart(&mut self, at: [i64; 4]) -> String {
        self.add(
            "clusteredColumnChart",
            at,
            json!([{"role": "Category", "field": "Sales[Category]"}, {"role": "Y", "field": "[Total]"}]),
        )
    }

    fn card(&mut self, at: [i64; 4]) -> String {
        self.add("card", at, json!([{"role": "Values", "field": "[Total]"}]))
    }

    fn on(&mut self, id: &str, visual: &str, mut params: Value) -> Value {
        params["page"] = json!(self.page);
        params["visual"] = json!(visual);
        run(&mut self.s, id, params)
    }

    fn contrast(&mut self, params: Value) -> Value {
        run(&mut self.s, "report.contrast", params)
    }

    /// The status of each report rule of `rules`, by kind, and the whole answer.
    fn rules(&mut self, rules: Value) -> (Vec<(String, String)>, Value) {
        let v = run(
            &mut self.s,
            "project.test",
            json!({"tests": {"version": 1, "report": {"validate": false, "rules": rules}}}),
        );
        let tests = v["suites"][0]["tests"].as_array().unwrap();
        let all = tests
            .iter()
            .map(|t| (text(&t["kind"]), text(&t["status"])))
            .collect();
        (all, v)
    }

    /// The kinds of `rules` that fail.
    fn failing(&mut self, rules: Value) -> Vec<String> {
        let (all, _) = self.rules(rules);
        all.into_iter()
            .filter(|(_, status)| status != "passed")
            .map(|(kind, _)| kind)
            .collect()
    }
}

/// The failing pairs of an answer of `report.contrast`: (check, part, colour).
fn low(v: &Value) -> Vec<(String, String, String)> {
    v["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|p| p["passes"] == false)
        .map(|p| (text(&p["check"]), text(&p["part"]), text(&p["color"])))
        .collect()
}

// ---- contrast ----------------------------------------------------------------------------------

#[test]
fn a_light_grey_title_on_white_lacks_contrast() {
    let mut r = Report::new("bicraft");
    let chart = r.chart([16, 16, 400, 300]);
    r.on(
        "visual.set_title",
        &chart,
        json!({"title": "Sales", "color": "#333333"}),
    );
    let v = r.contrast(json!({}));
    assert_eq!(v["passed"], true, "{v:#}");
    r.on(
        "visual.set_title",
        &chart,
        json!({"title": "Sales", "color": "#CCCCCC"}),
    );
    let v = r.contrast(json!({}));
    assert_eq!(
        low(&v),
        [("text".into(), "title".into(), "#CCCCCC".into())],
        "{v:#}"
    );
    let p = v["pairs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["passes"] == false)
        .unwrap();
    assert_eq!(
        (&p["background"], &p["visual"]),
        (&json!("#FFFFFF"), &json!(chart))
    );
    // the same grey reads on a dark visual
    r.on(
        "visual.format",
        &chart,
        json!({"background": {"show": true, "color": "#202020", "transparency": 0}}),
    );
    let v = r.contrast(json!({}));
    assert!(!low(&v).iter().any(|(_, part, _)| part == "title"), "{v:#}");
}

#[test]
fn large_text_is_held_to_its_own_minimum() {
    let mut r = Report::new("bicraft");
    let chart = r.chart([16, 16, 400, 300]);
    // about 3.5:1 on white
    let grey = |size: u32| json!({"title": "Sales", "color": "#888888", "font_size": size, "bold": false});
    r.on("visual.set_title", &chart, grey(12));
    assert_eq!(low(&r.contrast(json!({})))[0].0, "text");
    r.on("visual.set_title", &chart, grey(18));
    let v = r.contrast(json!({}));
    assert_eq!(v["passed"], true, "{v:#}");
    // each minimum is settable
    let v = r.contrast(json!({"min_large_text": 4}));
    assert_eq!(low(&v), [("large_text".into(), "title".into(), "#888888".into())]);
}

#[test]
fn a_pale_series_and_a_pale_shape_lack_contrast() {
    let mut r = Report::new("bicraft");
    let chart = r.chart([16, 16, 400, 300]);
    let v = r.contrast(json!({}));
    assert!(
        v["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["check"] == "series"),
        "{v:#}"
    );
    r.on(
        "visual.format",
        &chart,
        json!({"objects": [{"object": "dataPoint", "property": "fill",
        "value": {"color": "#FFF2B3"}}]}),
    );
    let v = r.contrast(json!({}));
    assert_eq!(
        low(&v),
        [("series".into(), "series".into(), "#FFF2B3".into())],
        "{v:#}"
    );
    r.on(
        "visual.format",
        &chart,
        json!({"objects": [{"object": "dataPoint", "property": "fill",
        "value": null}]}),
    );

    let shape = run(
        &mut r.s,
        "shape.add",
        json!({"page": r.page, "shape": "rectangle", "x": 600, "y": 100, "width": 200, "height": 200}),
    );
    r.on(
        "visual.format",
        &text(&shape["visual"]),
        json!({"objects": [{"object": "fill", "property": "fillColor", "value": {"color": "#EEEEEE"}},
                           {"object": "outline", "property": "show", "value": false}]}),
    );
    let v = r.contrast(json!({}));
    assert_eq!(
        low(&v),
        [("shapes".into(), "shape".into(), "#EEEEEE".into())],
        "{shape} {v:#}"
    );
    // under a card it is a panel, not a mark
    r.card([620, 120, 160, 100]);
    let v = r.contrast(json!({}));
    assert_eq!(v["passed"], true, "{v:#}");
}

/// A mark drawn in no data colour as it is, half transparent or by a colour scale, is judged as it is seen.
#[test]
fn a_mark_faded_or_coloured_by_a_scale_is_judged_as_drawn() {
    let mut r = Report::new("bicraft");
    let chart = r.chart([16, 16, 400, 300]);
    let scale = |min: &str| {
        json!({"target": "data_color", "series": "[Total]",
               "rule": {"gradient": {"field": "[Total]", "min": min, "max": "#1F3864"}}})
    };
    r.on("visual.conditional", &chart, scale("#1F5864"));
    assert!(low(&r.contrast(json!({}))).is_empty());
    r.on("visual.conditional", &chart, scale("#FFF2B3"));
    let v = r.contrast(json!({}));
    assert_eq!(
        low(&v),
        [("series".into(), "mark".into(), "#FFF2B3".into())],
        "{v:#}"
    );
    // the bubbles of a scatter chart let the page through: the grey that reads alone does not so
    let mut r = Report::new("bicraft");
    let bubbles = r.add(
        "scatterChart",
        [16, 16, 400, 300],
        json!([{"role": "Category", "field": "Sales[Category]"}, {"role": "X", "field": "[Total]"},
               {"role": "Y", "field": "[Total]"}, {"role": "Size", "field": "[Total]"}]),
    );
    let drawn_in = |r: &mut Report, color: &str| {
        r.on(
            "visual.format",
            &bubbles,
            json!({"objects": [{"object": "dataPoint", "property": "defaultColor", "value": {"color": color}}]}),
        );
        let found = low(&r.contrast(json!({})));
        found.iter().filter(|f| f.1 == "mark").count()
    };
    assert_eq!((drawn_in(&mut r, "#8A8A8A"), drawn_in(&mut r, "#101010")), (1, 0));
}

#[test]
fn text_a_visual_covers_is_not_judged() {
    let mut r = Report::new("bicraft");
    let below = r.card([16, 16, 200, 120]);
    let above = r.chart([16, 16, 400, 300]);
    r.on(
        "visual.format",
        &above,
        json!({"background": {"show": true, "color": "#333333", "transparency": 0}}),
    );
    let v = r.contrast(json!({}));
    let named = |name: &str| v["pairs"].as_array().unwrap().iter().any(|p| p["visual"] == name);
    assert!(named(&above) && !named(&below), "{v:#}");
}

#[test]
fn the_built_in_themes_have_enough_contrast_alone_and_drawn() {
    let ids: Vec<&str> = bicraft_visuals::BUILTIN_THEMES.iter().map(|t| t.id).collect();
    let mut failing = Vec::new();
    for id in ids {
        let mut r = Report::new(id);
        let v = r.contrast(json!({"builtin": id}));
        assert_eq!(v["passed"], true, "{id}: {v:#}");
        r.chart([16, 16, 400, 300]);
        r.card([432, 16, 200, 120]);
        r.add(
            "tableEx",
            [648, 16, 300, 200],
            json!([{"role": "Values", "field": "Sales[Category]"},
                                                      {"role": "Values", "field": "[Total]"}]),
        );
        r.add(
            "slicer",
            [964, 16, 200, 200],
            json!([{"role": "Values", "field": "Sales[Category]"}]),
        );
        run(
            &mut r.s,
            "button.add",
            json!({"page": r.page, "kind": "page_navigator", "x": 16, "y": 400, "width": 200, "height": 48}),
        );
        let v = r.contrast(json!({"include_theme": true}));
        let parts: Vec<String> = v["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| text(&p["part"]))
            .collect();
        for part in ["title", "label", "card", "table", "slicer", "button", "series"] {
            assert!(parts.iter().any(|p| p == part), "{id}: no {part} in {parts:?}");
        }
        failing.extend(
            low(&v)
                .into_iter()
                .map(|(_, part, color)| format!("{id} {part} {color}")),
        );
    }
    // The page navigator's current page takes Desktop's own look (docs/dev/render.md, "Text boxes, shapes, buttons
    // and navigators"): the theme's
    // background as text on its first data colour, darkened. Under Dusk that is too dark, and no
    // colour of the theme sets it (gap G343).
    assert_eq!(failing, ["dusk button #1E2130"]);
}

#[test]
fn a_theme_alone_is_judged_on_its_background() {
    let mut s = Session::new();
    let theme = json!({"name": "Pale", "dataColors": ["#1F3864", "#FFE699"], "foreground": "#BFBFBF",
                       "background": "#FFFFFF", "textClasses": {"callout": {"fontSize": 30, "color": "#888888"}}});
    let v = run(&mut s, "report.contrast", json!({"theme": theme}));
    let found = low(&v);
    let has = |part: &str| found.iter().any(|(_, p, _)| p == part);
    assert!(has("foreground") && has("dataColors[1]"), "{v:#}");
    assert!(!has("dataColors[0]") && !has("textClasses.callout"), "{v:#}");
    assert!(
        s.execute("report.contrast", &json!({}))
            .unwrap_err()
            .contains("no report is open")
    );
    assert!(
        s.execute("report.contrast", &json!({"builtin": "bicraft", "min_text": 0}))
            .is_err()
    );
}

/// The texts that the theme's styles and its links colour, each on what its style puts behind it.
#[test]
fn a_themes_styles_and_links_are_judged_on_what_lies_behind_them() {
    let solid = |c: &str| json!({"solid": {"color": c}});
    let swatch =
        |id: i64| json!({"solid": {"color": {"expr": {"ThemeDataColor": {"ColorId": id, "Percent": 0}}}}});
    let theme = json!({
        "name": "Styled", "dataColors": ["#1F3864"], "foreground": "#222222", "background": "#FFFFFF",
        "hyperlink": "#FFD966",
        "visualStyles": {
            "*": {"*": {"title": [{"fontColor": solid("#333333"), "background": solid("#1F3864")}]}},
            "tableEx": {"*": {"columnHeaders": [{"fontColor": solid("#FFFFFF"), "backColor": solid("#1F3864")}],
                              "values": [{"fontColorPrimary": solid("#DDDDDD"), "backColorPrimary": solid("#FFFFFF")}],
                              "total": [{"fontColor": swatch(1), "backColor": swatch(2)}]}},
            "card": {"*": {"background": [{"color": solid("#000000")}],
                           "labels": [{"fontColor": solid("#FFFFFF")}]}},
            "kpi": {"*": {"background": [{"show": false, "color": solid("#000000")}],
                          "labels": [{"fontColor": solid("#FFFFFF")}]}}
        }
    });
    let v = run(&mut Session::new(), "report.contrast", json!({"theme": theme}));
    let parts: Vec<String> = low(&v).into_iter().map(|(_, part, _)| part).collect();
    assert_eq!(
        parts,
        [
            "hyperlink",
            // dark on the dark the same entry sets
            "visualStyles.*.*.title.fontColor",
            "visualStyles.tableEx.*.values.fontColorPrimary",
            // the theme's own colours, by their place
            "visualStyles.tableEx.*.total.fontColor",
            // the card's background is not shown: white on the page's white
            "visualStyles.kpi.*.labels.fontColor",
        ],
        "{v:#}"
    );
}

#[test]
fn the_contrast_rule_finds_what_the_command_finds() {
    let mut r = Report::new("bicraft");
    let chart = r.chart([16, 16, 400, 300]);
    r.on(
        "visual.set_title",
        &chart,
        json!({"title": "Sales", "color": "#CCCCCC"}),
    );
    let command = r.contrast(json!({}));
    let (status, v) =
        r.rules(json!([{"kind": "contrast"}, {"kind": "contrast", "id": "low", "min_text": 1.5}]));
    assert_eq!(
        status,
        [
            ("contrast".to_string(), "failed".to_string()),
            ("contrast".into(), "passed".into())
        ]
    );
    let test = &v["suites"][0]["tests"][0];
    assert_eq!(test["details"], command);
    assert!(
        text(&test["findings"][0]["message"]).contains("#CCCCCC on #FFFFFF"),
        "{test:#}"
    );
}

// ---- composition -------------------------------------------------------------------------------

/// Every composition rule, on 12 columns of 90 px with 16 px gutters and 12 px margins.
fn composition() -> Value {
    json!([{"kind": "grid"}, {"kind": "gutters"}, {"kind": "equal_heights"}, {"kind": "explicit_sort"},
           {"kind": "max_slicers_per_page", "max": 1}])
}

/// Three cards over two charts and a slicer, 16 px apart, on multiples of 8.
fn composed() -> (Report, Vec<String>, Vec<String>) {
    let mut r = Report::new("bicraft");
    let cards = [16, 432, 848].map(|x| r.card([x, 16, 400, 104])).to_vec();
    let charts = [16, 432].map(|x| r.chart([x, 136, 400, 304])).to_vec();
    for c in &charts {
        r.on("visual.set_sort", c, json!({"field": "[Total]"}));
    }
    r.add(
        "slicer",
        [848, 136, 400, 304],
        json!([{"role": "Values", "field": "Sales[Category]"}]),
    );
    (r, cards, charts)
}

#[test]
fn a_visual_moved_by_3_px_is_off_the_grid_and_nothing_else() {
    let (mut r, cards, charts) = composed();
    assert!(r.failing(composition()).is_empty());
    let moves = [
        (&cards[1], "x", 435),
        (&cards[0], "y", 19),
        (&charts[1], "x", 429),
        (&charts[0], "y", 133),
    ];
    for (visual, axis, to) in moves {
        let was = to / 8 * 8 + if to % 8 > 4 { 8 } else { 0 };
        r.on("visual.set_position", visual, json!({axis: to}));
        let (all, v) = r.rules(composition());
        let failed: Vec<&str> = all
            .iter()
            .filter(|x| x.1 != "passed")
            .map(|x| x.0.as_str())
            .collect();
        assert_eq!(failed, ["grid"], "{axis} {to}: {v:#}");
        let findings = v["suites"][0]["tests"][0]["findings"].as_array().unwrap();
        assert_eq!(findings.len(), 1, "{findings:#?}");
        assert!(text(&findings[0]["message"]).contains(visual.as_str()));
        r.on("visual.set_position", visual, json!({axis: was}));
    }
    assert!(r.failing(composition()).is_empty());
}

#[test]
fn columns_and_margins_are_held_when_asked() {
    // 12 columns of 90 px, 16 px gutters, 12 px margins: 12 + 12 * 90 + 11 * 16 + 12 = 1280
    let grid =
        |margin: i64| json!([{"kind": "grid", "step": 0, "columns": 12, "gutter": 16, "margin": margin}]);
    let mut r = Report::new("bicraft");
    let card = r.card([12, 12, 90 * 3 + 16 * 2, 100]);
    r.card([12 + 106 * 3, 12, 90 * 9 + 16 * 8, 100]);
    assert!(r.failing(grid(12)).is_empty());
    // the same margin without columns
    let margin = |m: i64| json!([{"kind": "grid", "step": 0, "margin": m}]);
    assert!(r.failing(margin(12)).is_empty());
    assert_eq!(r.failing(margin(24)), ["grid"]);
    // a card that ends inside a column
    r.on("visual.set_position", &card, json!({"width": 280}));
    assert_eq!(r.failing(grid(12)), ["grid"]);
    assert!(r.failing(margin(12)).is_empty());
}

#[test]
fn each_composition_rule_finds_its_own_fault() {
    let (mut r, cards, charts) = composed();
    r.on("visual.set_position", &cards[2], json!({"height": 88}));
    let failed = r.failing(composition());
    assert!(failed.contains(&"equal_heights".to_string()), "{failed:?}");
    let (mut r2, cards2, _) = composed();
    // 8 px on the grid still, 24 and 8 px from its neighbours
    r2.on("visual.set_position", &cards2[1], json!({"x": 440}));
    assert_eq!(r2.failing(composition()), ["gutters"]);
    // a gutter of its own: every one is wrong but the 24 px one
    let (_, v) = r2.rules(json!([{"kind": "gutters", "size": 24}]));
    assert!(
        v["suites"][0]["tests"][0]["findings"].as_array().unwrap().len() > 2,
        "{v:#}"
    );

    r.on("visual.set_position", &cards[2], json!({"height": 104}));
    r.on("visual.set_sort", &charts[0], json!({"field": null}));
    assert_eq!(r.failing(composition()), ["explicit_sort"]);
    r.on("visual.set_sort", &charts[0], json!({"field": "Sales[Category]"}));
    r.add(
        "slicer",
        [16, 456, 400, 104],
        json!([{"role": "Values", "field": "Sales[Category]"}]),
    );
    assert_eq!(r.failing(composition()), ["max_slicers_per_page"]);
}

#[test]
fn a_misspelt_or_impossible_rule_is_refused() {
    let mut r = Report::new("bicraft");
    for rule in [
        json!({"kind": "grid", "colums": 12}),
        json!({"kind": "grid", "columns": 0}),
        json!({"kind": "gutters", "size": -1}),
        json!({"kind": "contrast", "min_text": 40}),
        json!({"kind": "max_slicers_per_page"}),
    ] {
        let tests = json!({"version": 1, "report": {"rules": [rule]}});
        assert!(
            r.s.execute("project.test", &json!({"tests": tests})).is_err(),
            "{rule}"
        );
    }
}

// ---- measures a report's titles use ------------------------------------------------------------

#[test]
fn a_hidden_measure_shown_in_a_title_is_not_unnecessary() {
    let mut r = Report::new("bicraft");
    let chart = r.chart([16, 16, 400, 300]);
    let unnecessary = |s: &mut Session| -> Vec<String> {
        let v = run(s, "model.analyze", json!({"rule_ids": ["UNNECESSARY_MEASURES"]}));
        let found: Vec<String> = v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| text(&f["object"]))
            .collect();
        assert_eq!(v["rules"][0]["findings"], json!(found.len()));
        found
    };
    assert_eq!(unnecessary(&mut r.s), ["[Headline]", "[Forgotten]"]);
    r.on("visual.format", &chart, json!({"objects": [{"object": "title", "property": "text", "target": "container",
        "value": {"expr": {"Measure": {"Expression": {"SourceRef": {"Entity": "Sales"}}, "Property": "Headline"}}}}]}));
    assert_eq!(unnecessary(&mut r.s), ["[Forgotten]"]);
    // as the usage rule says
    let v = run(&mut r.s, "model.unused", json!({}));
    let unused: Vec<String> = v["unused"]["measures"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| text(&m["name"]))
        .collect();
    assert_eq!(unused, ["Forgotten"]);
}
