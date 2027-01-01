//! `zones.same` and `zones.align` (docs/formats/visual-zones.md): charts line up on the page, one
//! visual's zones go to others, a copy and a saved file keep them, one undo takes a command back.

use bicraft_engine::Session;
use serde_json::{Value, json};

/// A report with a histogram, a Marimekko and a line under one another, and a native chart.
fn report() -> (Session, String, Vec<String>) {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "T", "m": "#table(type table [City = text, Kind = text, N = number], {{\"Lyon\", \"A\", 5}, {\"Lyon\", \"B\", 3}, {\"Lille\", \"A\", 4}, {\"Lille\", \"B\", 1236}})"}),
        ),
        (
            "measure.add",
            json!({"table": "T", "name": "Total", "expression": "SUM(T[N])"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut names = Vec::new();
    for (kind, x, y, w, fields) in [
        (
            "bicraftMarimekko",
            40,
            10,
            600,
            json!([{"role": "category", "field": "T[City]"}, {"role": "series", "field": "T[Kind]"}, {"role": "value", "field": "T[Total]"}]),
        ),
        (
            "bicraftWaterfallPlus",
            20,
            240,
            640,
            json!([{"role": "category", "field": "T[City]"}, {"role": "values", "field": "T[Total]"}]),
        ),
        (
            "columnChart",
            700,
            10,
            400,
            json!([{"role": "Category", "field": "T[City]"}, {"role": "Y", "field": "T[Total]"}]),
        ),
    ] {
        let v = s
            .execute(
                "visual.add",
                &json!({"page": page, "visual_type": kind, "x": x, "y": y, "width": w, "height": 220, "fields": fields}),
            )
            .unwrap();
        names.push(v["visual"].as_str().or(v["name"].as_str()).unwrap().to_string());
    }
    (s, page, names)
}

fn zone(s: &Session, name: &str, section: &str) -> Value {
    let snap = s.snapshot();
    let l = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    l.iter().find(|v| v["name"] == name).unwrap()["identity"][section].clone()
}

/// Each visual's chart on the page, as it is drawn.
fn charts(s: &Session, names: &[String]) -> Vec<[f64; 4]> {
    let opts = bicraft_render::RenderOptions {
        zones_of: names.to_vec(),
        ..Default::default()
    };
    let assets: std::collections::HashMap<String, Vec<u8>> = Default::default();
    let fonts = bicraft_render::FontBook::bundled_only();
    let img = bicraft_render::render_page(&s.snapshot(), 0, &assets, &fonts, &opts).unwrap();
    names
        .iter()
        .map(|n| img.zones.iter().find(|z| z.visual == *n).unwrap().chart.unwrap())
        .collect()
}

#[test]
fn charts_given_one_zone_line_up() {
    let (mut s, page, names) = report();
    let two = names[..2].to_vec();
    let before = charts(&s, &two);
    assert!((before[0][0] - before[1][0]).abs() > 2.0, "{before:?}");
    s.execute(
        "zones.align",
        &json!({"page": page, "visual": two[0], "visuals": [two[1]]}),
    )
    .unwrap();
    let after = charts(&s, &two);
    let ends = |c: &[f64; 4]| (c[0], c[0] + c[2]);
    let (a, b) = (ends(&after[0]), ends(&after[1]));
    assert!(
        (a.0 - b.0).abs() < 0.2 && (a.1 - b.1).abs() < 0.2,
        "{before:?} then {after:?}"
    );
    // and what is drawn is one undo step
    s.execute("edit.undo", &json!({})).unwrap();
    assert_eq!(charts(&s, &two), before);
    // a visual that is not ours, or alone, is refused and nothing changes
    for p in [
        json!({"page": page, "visual": two[0], "visuals": [names[2]]}),
        json!({"page": page, "visual": two[0], "visuals": []}),
    ] {
        assert!(s.execute("zones.align", &p).is_err());
    }
    assert_eq!(charts(&s, &two), before);
}

#[test]
fn the_zones_of_a_visual_go_to_others_and_with_its_copy() {
    let (mut s, page, names) = report();
    let set = json!([
        {"object": "idChartZone", "property": "x", "value": 30},
        {"object": "idLegendZone", "property": "side", "value": "left"},
        {"object": "idAxesZone", "property": "under", "value": 12},
        {"object": "idNoticeZone", "property": "side", "value": "top"},
    ]);
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": names[0], "objects": set}),
    )
    .unwrap();
    // what the other had is replaced, not added to
    s.execute(
        "visual.format",
        &json!({"page": page, "visual": names[1], "objects": [{"object": "idChartZone", "property": "y", "value": 40}]}),
    )
    .unwrap();
    s.execute(
        "zones.same",
        &json!({"page": page, "visual": names[1], "as": names[0]}),
    )
    .unwrap();
    for section in ["chartZone", "legendZone", "axesZone", "noticeZone"] {
        assert!(zone(&s, &names[1], section).is_object(), "{section}");
        assert_eq!(
            zone(&s, &names[1], section),
            zone(&s, &names[0], section),
            "{section}"
        );
    }
    let clip = s
        .execute("visual.copy", &json!({"page": page, "visuals": [names[0]]}))
        .unwrap();
    let pasted = s
        .execute("visual.paste", &json!({"page": page, "clip": clip}))
        .unwrap();
    let copy = pasted["visuals"][0]["name"]
        .as_str()
        .or(pasted["visuals"][0].as_str())
        .unwrap()
        .to_string();
    assert_eq!(zone(&s, &copy, "legendZone")["side"], "left");
    // an identity saved from it carries them to a report
    s.execute(
        "identity.save",
        &json!({"name": "House", "page": page, "visual": names[0]}),
    )
    .unwrap();
    let l = s.execute("identity.list", &json!({})).unwrap();
    let house = l["identities"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "House")
        .unwrap();
    assert_eq!(house["settings"]["chartZone"], zone(&s, &names[0], "chartZone"));
    // saved and opened again, the same
    let dir = crate::tempdir::TempDir::new("zones");
    let path = dir.path().join("zones.pbix");
    s.execute("file.save_as", &json!({"path": path.to_str().unwrap()}))
        .unwrap();
    let mut t = Session::new();
    t.execute("file.open", &json!({"path": path.to_str().unwrap()}))
        .unwrap();
    for n in &names[..2] {
        assert_eq!(zone(&t, n, "chartZone"), zone(&s, n, "chartZone"));
        assert_eq!(zone(&t, n, "legendZone"), zone(&s, n, "legendZone"));
    }
    assert_eq!(charts(&t, &names[..2]), charts(&s, &names[..2]));
}

/// The colours of values given through `visual.series`, as for a native chart, reach a visual of ours as its colours
/// by name, by any spelling of the name; `null` takes one away (G151).
#[test]
fn colours_of_values_go_to_our_visuals_by_name() {
    let (mut s, page, names) = report();
    let named = |s: &Session| zone(s, &names[0], "fills")["named"].clone();
    let give = |s: &mut Session, v: &str, p: Value| {
        let mut all = json!({"page": page, "visual": v});
        for (k, x) in p.as_object().unwrap() {
            all[k] = x.clone();
        }
        s.execute("visual.series", &all)
    };
    let two = json!({"colors": {"T[Kind]=A": "#AA0001", "T[Kind]=B": "#00AA02"}});
    give(&mut s, &names[0], two).unwrap();
    let pairs = bicraft_render::named::pairs(named(&s).as_str().unwrap());
    let pair = |n: &str, c: &str| (n.to_string(), c.to_string());
    assert_eq!(pairs, [pair("A", "#AA0001"), pair("B", "#00AA02")]);
    give(
        &mut s,
        &names[0],
        json!({"series": [{"target": "T[Kind]=a", "color": "#0000AA"}]}),
    )
    .unwrap();
    give(&mut s, &names[0], json!({"colors": {"T[Kind]=B": null}})).unwrap();
    let pairs = bicraft_render::named::pairs(named(&s).as_str().unwrap());
    assert_eq!(pairs, [pair("A", "#0000AA")]);
}

/// `BICRAFT_ZONE_SHOTS=DIR` writes each of our visuals with its zones set, wide, narrow and 360 px wide,
/// light and dark, plain and in two ready identities, one picture for each set of zones, to look at.
#[test]
fn each_visual_with_its_zones_set_is_drawn() {
    let dir = std::env::var("BICRAFT_ZONE_SHOTS").ok();
    let title = json!([
        ["idTitle", "show", true],
        ["idTitle", "subtitle", "Last year, in thousands"]
    ]);
    let sets = [
        ("auto", json!([])),
        (
            "bands",
            json!([
                ["idTitleZone", "align", "center"],
                ["idLegendZone", "side", "right"],
                ["idLegendZone", "size", 26],
                ["idLegendZone", "align", "center"],
                ["idChartZone", "margin", 8]
            ]),
        ),
        (
            "placed",
            json!([
                ["idTitleZone", "side", "left"],
                ["idTitleZone", "size", 24],
                ["idChartZone", "x", 38],
                ["idChartZone", "y", 14],
                ["idChartZone", "width", 58],
                ["idChartZone", "height", 60]
            ]),
        ),
        (
            "over",
            json!([
                ["idTitleZone", "side", "bottom"],
                ["idLegendZone", "side", "free"],
                ["idLegendZone", "x", 62],
                ["idLegendZone", "y", 6],
                ["idLegendZone", "width", 34],
                ["idLegendZone", "height", 30],
                ["idLegendZone", "over", true],
                ["idAxesZone", "beside", 20]
            ]),
        ),
    ];
    let mut list = crate::own_visual_interactions_tests::visuals();
    list.extend([
        ("bicraftMap", json!([{"role": "location", "field": "P[Town]"}, {"role": "legend", "field": "P[Kind]"}, {"role": "value", "field": "[Visits]"}])),
        ("bicraftRing", json!([{"role": "category", "field": "T[K]"}, {"role": "value", "field": "[Total]"}])),
        ("bicraftCard", json!([{"role": "values", "field": "[Total]"}])),
        ("bicraftListSlicer", json!([{"role": "field", "field": "T[K]"}])),
        ("bicraftMatrix", json!([{"role": "Rows", "field": "T[K]"}, {"role": "Values", "field": "[Total]"}])),
    ]);
    // plain at every size; in two ready identities where the room is short, everywhere to look at them
    let mut runs = Vec::new();
    for look in ["", "Poster", "Comic"] {
        for size in [("wide", 760, 300), ("narrow", 220, 300), ("phone", 360, 260)] {
            if look.is_empty() || dir.is_some() || size.0 == "phone" {
                runs.push((look, size));
            }
        }
    }
    // a ring's names are a legend once they are not beside it
    let beside = json!(["labels", "place", "legend"]);
    for (tag, set) in &sets {
        for (look, (size, w, h)) in runs.clone() {
            let mut s = crate::own_visual_interactions_tests::session();
            // (the map needs places)
            for (id, p) in [
                (
                    "table.import",
                    json!({"name": "P", "m": "#table(type table [Town = text, Kind = text, N = number], {{\"Paris\", \"Shop\", 50}, {\"Madrid\", \"Shop\", 30}, {\"Warsaw\", \"Depot\", 40}, {\"Rome\", \"Depot\", 12}})"}),
                ),
                (
                    "measure.add",
                    json!({"table": "P", "name": "Visits", "expression": "SUM(P[N])"}),
                ),
            ] {
                s.execute(id, &p).unwrap();
            }
            let page = s.report.as_ref().unwrap().pages[0].name.clone();
            let across = (2300 / (w + 10)).min(6);
            let rows = (list.len() as i32 + across - 1) / across;
            s.execute(
                "page.set_type",
                &json!({"page": page, "type": "report", "width": across * (w + 10) + 10, "height": rows * (h + 10) + 10}),
            )
            .unwrap();
            if !look.is_empty() {
                s.execute("identity.apply", &json!({"name": look})).unwrap();
            }
            let mut names = Vec::new();
            for (i, (kind, fields)) in list.iter().enumerate() {
                let i = i as i32;
                let v = s
                    .execute(
                        "visual.add",
                        &json!({"page": page, "visual_type": kind, "x": 10 + i % across * (w + 10), "y": 10 + i / across * (h + 10),
                            "width": w, "height": h, "fields": fields}),
                    )
                    .unwrap();
                let name = v["visual"].as_str().unwrap().to_string();
                let objects: Vec<Value> = title
                    .as_array()
                    .unwrap()
                    .iter()
                    .chain(set.as_array().unwrap())
                    .chain(&[
                        json!(["legend", "show", true]),
                        json!(["labels", "endLabels", false]),
                    ])
                    .chain((*kind == "bicraftRing").then_some(&beside))
                    .map(|x| json!({"object": x[0], "property": x[1], "value": x[2]}))
                    .collect();
                s.execute(
                    "visual.format",
                    &json!({"page": page, "visual": name, "objects": objects}),
                )
                .unwrap_or_else(|e| panic!("{kind}: {e}"));
                names.push(name);
            }
            for night in [false, true] {
                if night {
                    for n in &names {
                        s.execute(
                            "visual.format",
                            &json!({"page": page, "visual": n, "background": {"show": true, "color": "#1B1A19", "transparency": 0}}),
                        )
                        .unwrap();
                    }
                    s.execute(
                        "theme.set_colors",
                        &json!({"background": "#1B1A19", "foreground": "#F3F2F1"}),
                    )
                    .unwrap();
                }
                let opts = bicraft_render::RenderOptions {
                    zones_of: names.clone(),
                    scale: 1.0,
                    text_dump: true,
                    ..Default::default()
                };
                let assets: std::collections::HashMap<String, Vec<u8>> = Default::default();
                let fonts = bicraft_render::FontBook::bundled_only();
                let img = bicraft_render::render_page(&s.snapshot(), 0, &assets, &fonts, &opts).unwrap();
                for (n, (kind, _)) in names.iter().zip(&list) {
                    let z = img.zones.iter().find(|z| z.visual == *n).unwrap();
                    let c = z.chart.unwrap_or_else(|| panic!("{tag} {size} {kind}: no chart"));
                    let [x, y, w, h] = z.whole;
                    // the chart is in its visual
                    assert!(
                        c[0] >= x - 0.1
                            && c[1] >= y - 0.1
                            && c[0] + c[2] <= x + w + 0.1
                            && c[1] + c[3] <= y + h + 0.1,
                        "{tag} {size} {kind}: {c:?} in {:?}",
                        z.whole
                    );
                    if *tag == "placed" && !z.lost.contains(&"chart") {
                        assert!(
                            (c[0] - x - 0.38 * w).abs() < 1.0,
                            "{size} {kind}: {c:?} {:?}",
                            z.whole
                        );
                    }
                }
                if let Some(dir) = &dir {
                    let night = if night { "dark" } else { "light" };
                    let path = std::path::Path::new(dir).join(format!("{tag}-{size}-{look}{night}.png"));
                    std::fs::write(path, &img.png).unwrap();
                }
            }
        }
    }
}
