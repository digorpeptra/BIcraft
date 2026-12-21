//! Matrix cells, scatter points and table rows of numbers and dates against what Power BI
//! Desktop 2.161.851.0 saved and drew (`tests/desktop/highlights_g29.json`,
//! docs/interaction-oracle.md "Matrix cells, scatter points, bookmark options"): the bookmark a
//! selection gives (its `highlight`, `options` and `explorationState.version`), Desktop's own
//! bookmarks applied back, and how a highlight from another visual draws a ribbon chart, a
//! combo's line and a pie's labels. Desktop is never needed: the corpus is our recorded data.

use std::collections::HashMap;

use serde_json::{Value, json};

use bicraft_engine::Session;
use bicraft_report::NamedDocument;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../desktop/highlights_g29.json")).unwrap()
}

fn run(s: &mut Session, id: &str, params: &Value) -> Value {
    s.execute(id, params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The corpus's report as `bicraft-cli run` built the file Desktop opened.
fn built(c: &Value) -> Session {
    let mut s = Session::new();
    for cmd in c["build"].as_array().unwrap() {
        run(&mut s, cmd["command"].as_str().unwrap(), &cmd["params"]);
    }
    s
}

fn play(s: &mut Session, step: &Value) {
    run(s, "view.interact", &json!({"action": "reset"}));
    for a in step["do"].as_array().unwrap() {
        run(s, "view.interact", a);
    }
}

/// The document of the bookmark `bookmark.capture` just added.
fn last_bookmark(s: &Session) -> Value {
    s.report
        .as_ref()
        .unwrap()
        .bookmarks
        .last()
        .unwrap()
        .document
        .clone()
}

fn visual_data(snap: &Value, name: &str) -> Value {
    for p in snap["report"]["pages"].as_array().cloned().unwrap_or_default() {
        for v in p["visuals"].as_array().cloned().unwrap_or_default() {
            if v["name"] == name {
                return v["data"].clone();
            }
        }
    }
    panic!("visual {name} not in the snapshot")
}

/// A bookmark captured as Desktop's Add button captures one (Current page on) holds the
/// `highlight`, the `options` and the version Desktop wrote: a matrix cell's row and column
/// members with the clicked cell's measure only, a scatter point's details and legend with both
/// measures, a table row's number and date as their text; the visual selected on the canvas
/// in `targetVisualNames`, none without a selection, and a bookmark of some visuals. The
/// bookmarks stay valid against the schema BIcraft declares.
#[test]
fn matrix_cells_scatter_points_and_table_rows_bookmark_as_desktop_writes_them() {
    let c = corpus();
    let mut s = built(&c);
    // Desktop shows the cached values in its UI culture; BIcraft in the model's
    run(&mut s, "model.set", &json!({"culture": c["ui_culture"]}));
    for (k, st) in c["steps"].as_array().unwrap().iter().enumerate() {
        let at = st["id"].as_str().unwrap();
        play(&mut s, st);
        let want = &st["bookmark"];
        let mut p = json!({"display_name": format!("b{k}"), "current_page": true});
        if let Some(canvas) = st.get("canvas") {
            p["visuals"] = canvas.clone();
        }
        run(&mut s, "bookmark.capture", &p);
        let doc = last_bookmark(&s);
        // Desktop's `preserveNewVisualVisibility` came with bookmark schema 2.3.0; BIcraft writes
        // 2.1.0, which has no such option
        let mut want_options = want["options"].clone();
        if let Some(o) = want_options.as_object_mut() {
            o.remove("preserveNewVisualVisibility");
        }
        assert_eq!(doc["options"], want_options, "{at}: options");
        assert_eq!(
            doc["explorationState"]["version"], want["exploration_version"],
            "{at}: explorationState.version"
        );
        if let Some(v) = want["visual"].as_str() {
            assert_eq!(
                doc["explorationState"]["sections"]["Hl"]["visualContainers"][v]["highlight"],
                want["highlight"],
                "{at}: the highlight Desktop wrote"
            );
        }
    }
    // a bookmark of some visuals still holds the others' state, as Desktop's holds every visual
    let sv = c["steps"].as_array().unwrap();
    let cell = sv.iter().find(|x| x["id"] == "matrix_cell").unwrap();
    let some = sv.iter().find(|x| x["id"] == "selected_visuals").unwrap();
    assert!(
        some["bookmark"]["visuals"]
            .as_array()
            .unwrap()
            .contains(&json!("h_mx"))
    );
    play(&mut s, cell);
    run(
        &mut s,
        "bookmark.capture",
        &json!({"display_name": "some", "current_page": true, "visuals": some["canvas"]}),
    );
    let doc = last_bookmark(&s);
    assert!(
        doc["explorationState"]["sections"]["Hl"]["visualContainers"]["h_mx"]["highlight"].is_object(),
        "{doc}"
    );
    let report = s.report.as_ref().unwrap();
    let issues: Vec<_> = bicraft_pbir::validate_documents(&bicraft_pbir::write_documents(report))
        .into_iter()
        .filter(|i| i.path.contains("bookmarks"))
        .collect();
    assert!(issues.is_empty(), "{issues:?}");
}

/// Desktop's bookmarks select the same points again: every visual shows what the click showed,
/// and the matrix keeps the measure its cell named.
#[test]
fn desktops_bookmarks_of_cells_points_and_rows_select_them_again() {
    let c = corpus();
    let mut s = built(&c);
    run(&mut s, "model.set", &json!({"culture": c["ui_culture"]}));
    let names = ["h_mx", "h_sc", "h_pie", "h_rib", "h_combo", "h_tbl", "h_col"];
    for st in c["steps"].as_array().unwrap() {
        let bm = &st["bookmark"];
        let Some(v) = bm["visual"].as_str() else {
            continue;
        };
        let at = st["id"].as_str().unwrap();
        play(&mut s, st);
        let clicked = s.snapshot();
        run(&mut s, "view.interact", &json!({"action": "reset"}));
        let name = format!("desktop_{at}");
        s.report.as_mut().unwrap().bookmarks.push(NamedDocument {
            name: name.clone(),
            document: json!({"name": name, "displayName": name, "options": bm["options"],
                "explorationState": {"version": bm["exploration_version"], "activeSection": "Hl",
                    "sections": {"Hl": {"visualContainers": {v: {"highlight": bm["highlight"]}}}}}}),
        });
        run(
            &mut s,
            "view.interact",
            &json!({"action": "bookmark", "bookmark": name}),
        );
        let applied = s.snapshot();
        for n in names {
            assert_eq!(
                visual_data(&applied, n),
                visual_data(&clicked, n),
                "{at} {n}: restored"
            );
        }
        run(
            &mut s,
            "bookmark.capture",
            &json!({"display_name": format!("again_{at}"), "current_page": true}),
        );
        let doc = last_bookmark(&s);
        assert_eq!(
            doc["explorationState"]["sections"]["Hl"]["visualContainers"][v]["highlight"]["selection"][0]["metadata"],
            bm["highlight"]["selection"][0]["metadata"],
            "{at}: metadata read back"
        );
    }
}

/// The corpus page drawn after a step's click, with its hit map, text runs and pixels.
fn drawn(s: &Session) -> bicraft_render::PageImage {
    let fonts = bicraft_render::FontBook::bundled_only();
    let o = bicraft_render::RenderOptions {
        system_fonts: false,
        raw: true,
        hits: true,
        text_dump: true,
        // Desktop's French UI formats the labels
        culture: Some("fr-FR".into()),
        ..bicraft_render::RenderOptions::default()
    };
    bicraft_render::render_page(&s.snapshot(), 0, &HashMap::<String, Vec<u8>>::new(), &fonts, &o).unwrap()
}

/// A ribbon segment's hit: its month, its country and its box.
type Segment = (String, String, (f32, f32, f32, f32));

/// The point (`{c, v}` list) of a hit's `select` action.
fn hit_point(h: &bicraft_render::hits::Hit) -> Option<Vec<Value>> {
    let a = h.action_for(false)?;
    (a["action"] == "select").then(|| a["point"].as_array().cloned())?
}

fn point_value(p: &[Value], c: u64) -> Option<String> {
    p.iter().find(|x| x["c"] == c).map(|x| match &x["v"] {
        Value::String(t) => t.clone(),
        other => other.to_string(),
    })
}

/// A highlight from another visual draws a ribbon chart's segments faded with their highlighted
/// part opaque and only the ribbons between highlighted parts, a combo's line through the
/// highlighted values only, and a pie's labels with the highlighted values and their shares of
/// the whole pie, as Desktop drew them.
#[test]
fn highlighted_ribbons_combo_lines_and_pie_labels_draw_as_desktop() {
    let c = corpus();
    let mut s = built(&c);
    for st in c["steps"].as_array().unwrap() {
        let Some(want) = st.get("drawn") else {
            continue;
        };
        let at = st["id"].as_str().unwrap();
        play(&mut s, st);
        let img = drawn(&s);
        let w = img.width as usize;
        let scale = img.scale;
        let px = |x: f32, y: f32| -> [u8; 4] {
            let (x, y) = ((x * scale).round() as usize, (y * scale).round() as usize);
            let i = (y * w + x) * 4;
            [img.rgba[i], img.rgba[i + 1], img.rgba[i + 2], img.rgba[i + 3]]
        };
        // a series colour, not the white background or a grey gridline
        let blue = |p: [u8; 4]| i32::from(p[2]) - i32::from(p[0]) > 40;
        // the combo's line: its points (Month, Units Sold) as Desktop drew them
        if let Some(line) = want.get("h_combo").and_then(|x| x.get("line")) {
            let mut got: Vec<(String, String)> = img
                .hits
                .iter()
                .filter(|h| h.visual == "h_combo")
                .filter(|h| matches!(h.shape, bicraft_render::hits::HitShape::Circle { .. }))
                .filter_map(|h| {
                    let p = hit_point(h)?;
                    let v = h.tip.iter().find(|(k, _)| k == "Units Sold")?.1.clone();
                    Some((point_value(&p, 0)?, v))
                })
                .collect();
            got.sort();
            let want: Vec<(String, String)> = line
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].to_string(), p[1].to_string()))
                .collect();
            assert_eq!(got, want, "{at} h_combo: the line's points");
        }
        // the ribbon chart: each segment's highlighted part, the ribbons between columns
        if let Some(rib) = want.get("h_rib") {
            let segs: Vec<Segment> = img
                .hits
                .iter()
                .filter(|h| h.visual == "h_rib")
                .filter_map(|h| {
                    let p = hit_point(h)?;
                    Some((point_value(&p, 0)?, point_value(&p, 1)?, h.shape.bounds()))
                })
                .collect();
            for (k, pair) in rib
                .get("segments")
                .and_then(Value::as_object)
                .into_iter()
                .flatten()
            {
                let (m, cty) = k.split_once('|').unwrap();
                let Some((_, _, (x, y, sw, sh))) = segs.iter().find(|(a, b, _)| a == m && b == cty) else {
                    panic!("{at} h_rib: no segment {k}");
                };
                if *sh < 3.0 {
                    continue;
                }
                // the segment's top: opaque when all of it is highlighted, else faded
                let top = px(x + sw / 2.0, y + 1.0);
                let opaque = pair[1] == pair[0];
                let dark = u32::from(top[0]) + u32::from(top[1]) < 240;
                assert_eq!(dark, opaque, "{at} h_rib {k}: top of the segment {top:?}");
            }
            let ribbons: Vec<(String, String, String)> = rib["ribbons"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| {
                    (
                        r[0].as_str().unwrap().to_string(),
                        r[1].to_string(),
                        r[2].to_string(),
                    )
                })
                .collect();
            for (m0, m1) in [("1", "2"), ("2", "3"), ("3", "4")] {
                let edge = |m: &str, right: bool| {
                    segs.iter()
                        .filter(|(a, _, _)| a == m)
                        .map(|(_, _, (x, _, w, _))| if right { x + w } else { *x })
                        .next()
                };
                let (Some(x0), Some(x1)) = (edge(m0, true), edge(m1, false)) else {
                    continue;
                };
                let (top, bottom) = segs
                    .iter()
                    .fold((f32::MAX, f32::MIN), |(t, b), (_, _, (_, y, _, h))| {
                        (t.min(*y), b.max(y + h))
                    });
                let xm = (x0 + x1) / 2.0;
                let ink = (0..=((bottom - top) as usize)).any(|d| blue(px(xm, top + d as f32)));
                let want = ribbons.iter().any(|(_, a, b)| a == m0 && b == m1);
                assert_eq!(ink, want, "{at} h_rib: a ribbon between months {m0} and {m1}");
            }
        }
        // the ribbon chart's value axis, drawn as a column chart's: its last tick 2K over a
        // tallest column of 2 020, as Desktop drew it on this page (G196, docs/render.md
        // "Highlights in ribbon charts, combo lines and pies")
        let top_tick = img
            .texts
            .iter()
            .filter(|t| t.x < 60.0 && t.y > 250.0 && t.y < 470.0)
            .filter(|t| {
                t.text
                    .trim_end_matches('K')
                    .chars()
                    .all(|c| c.is_ascii_digit() || c == ',')
            })
            .min_by(|a, b| a.y.total_cmp(&b.y))
            .map(|t| t.text.as_str());
        assert_eq!(top_tick, Some("2K"), "{at} h_rib: the value axis' last tick");
        // the pie's labels: the highlighted value in the unit of the pie's largest slice and its
        // share of the whole pie, no value where nothing of a slice is highlighted
        if let Some(labels) = want
            .get("h_pie")
            .and_then(|x| x.get("labels"))
            .and_then(Value::as_object)
        {
            // the page's only percentages are the pie's
            let texts: Vec<&str> = img
                .texts
                .iter()
                .map(|t| t.text.as_str())
                .filter(|t| t.contains('%'))
                .collect();
            for (region, l) in labels {
                let l = l.as_str().unwrap();
                assert!(texts.contains(&l), "{at} h_pie {region}: {l} in {texts:?}");
            }
        }
    }
}
