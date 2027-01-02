//! Screenshots of a chart's tooltip near its points, drawn with wgpu (`--features gpu-tests`),
//! saved into `BICRAFT_DESKTOP_SHOTS` when set (`hover-*`): a line chart of two measures, a
//! combo, a legend split and small multiples, each with the pointer in the plot away from the
//! points (G332); then the line chart on a dark page and in high contrast.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::{Temp, ready, wait};
use crate::App;

/// Sales by month and site, two years; one chart of each kind on a page of its own.
fn project(dir: &Path) -> PathBuf {
    let mut s = Session::new();
    let run = |s: &mut Session, id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    let mut rows = Vec::new();
    for (m, month) in ["Jan", "Feb", "Mar", "Apr", "May", "Jun"].iter().enumerate() {
        for (k, site) in ["Harbour", "Mill", "Station"].iter().enumerate() {
            for year in [2024, 2025] {
                let amount = 40 + (m * 17 + k * 29 + year) % 60;
                rows.push(format!(
                    "{{\"{month}\", {m}, \"{site}\", {year}, {amount}, {}}}",
                    amount + 8 - m
                ));
            }
        }
    }
    let table = format!(
        "#table({{\"Month\", \"No\", \"Site\", \"Year\", \"Amount\", \"Goal\"}}, {{{}}})",
        rows.join(", ")
    );
    run(&mut s, "model.new", json!({"name": "Shop"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": table}}),
    );
    for (c, ty) in [
        ("Month", "string"),
        ("No", "int64"),
        ("Site", "string"),
        ("Year", "int64"),
        ("Amount", "double"),
        ("Goal", "double"),
    ] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": c, "data_type": ty}),
        );
    }
    for (m, e) in [("Total", "SUM(Sales[Amount])"), ("Target", "SUM(Sales[Goal])")] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": m, "expression": e, "format_string": "#,0"}),
        );
    }
    run(&mut s, "report.new", json!({}));
    let month = json!({"role": "Category", "field": "Sales[Month]"});
    let y = |role: &str, field: &str| json!({"role": role, "field": field});
    for (name, ty, fields) in [
        (
            "line",
            "lineChart",
            json!([month, y("Y", "[Total]"), y("Y", "[Target]")]),
        ),
        (
            "combo",
            "lineClusteredColumnComboChart",
            json!([month, y("Y", "[Total]"), y("Y2", "[Target]")]),
        ),
        (
            "legend",
            "lineChart",
            json!([month, y("Series", "Sales[Site]"), y("Y", "[Total]")]),
        ),
        (
            "multiples",
            "lineChart",
            json!([month, y("Y", "[Total]"), y("Y", "[Target]")]),
        ),
        (
            "dark",
            "lineChart",
            json!([month, y("Y", "[Total]"), y("Y", "[Target]")]),
        ),
    ] {
        run(&mut s, "page.add", json!({"display_name": name}));
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": name, "visual_type": ty, "x": 40, "y": 40, "width": 1100, "height": 560, "fields": fields}),
        );
        let visual = r["visual"].clone();
        if name == "multiples" {
            run(
                &mut s,
                "visual.small_multiples",
                json!({"page": name, "visual": visual, "field": "Sales[Year]"}),
            );
        }
        if name == "dark" {
            run(
                &mut s,
                "page.format",
                json!({"page": name, "background_color": "#101820", "background_transparency": 0}),
            );
            run(
                &mut s,
                "visual.format",
                json!({"page": name, "visual": visual, "objects": [
                    {"object": "background", "property": "show", "value": false}]}),
            );
        }
    }
    let path = dir.join("hover.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    path
}

#[test]
fn hover_screenshots() {
    let shots = bicraft_env::var_os("BICRAFT_DESKTOP_SHOTS").map(PathBuf::from);
    let dir = Temp::new("hover-shots");
    let path = project(dir.path());
    for (name, plot, contrast) in [
        ("line", 0, false),
        ("combo", 0, false),
        ("legend", 0, false),
        ("multiples", 1, false),
        ("dark", 0, false),
        ("line", 0, true),
    ] {
        let mut app = crate::app("en-US", None).with_sync_render();
        app.prefs.panes.data = false;
        app.prefs.panes.build = false;
        app.prefs.panes.filters = false;
        app.prefs.report_contrast = contrast;
        app.open_path(&path);
        let mut h = Harness::builder()
            .with_size(egui::vec2(1300.0, 900.0))
            .wgpu()
            .build_ui_state(
                |ui, app: &mut App| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        wait(&mut h, "the report", ready);
        h.get_by_label_contains(name).click();
        h.step();
        // (the file opens on the page it was closed on, whose own chart is there until this one is drawn)
        wait(&mut h, "the chart's page", |a| {
            let drawn = a.shown.as_ref().filter(|_| ready(a));
            drawn.is_some_and(|(key, i)| {
                a.page_names()
                    .get(key.page)
                    .is_some_and(|(_, label, _)| label == name)
                    && i.as_ref().is_ok_and(|i| !i.plots.is_empty())
            })
        });
        let at = {
            let img = match &h.state().shown {
                Some((_, Ok(img))) => img.clone(),
                _ => panic!("no page"),
            };
            let placed = h.state().placed.unwrap();
            let p = &img.plots[plot];
            // near the top of the plot, 40 % of the way from the second category to the third
            let x = p.stops[1].x + (p.stops[2].x - p.stops[1].x) * 0.4;
            placed.rect.min + egui::vec2(x, p.area.1 + p.area.3 * 0.12) * placed.zoom
        };
        h.hover_at(at);
        for _ in 0..8 {
            h.step();
        }
        let img = h.render().unwrap();
        assert!(img.width() > 0 && img.height() > 0);
        let Some(dir) = &shots else { continue };
        std::fs::create_dir_all(dir).unwrap();
        let size = tiny_skia::IntSize::from_wh(img.width(), img.height()).unwrap();
        let pm = tiny_skia::Pixmap::from_vec(img.as_raw().clone(), size).unwrap();
        let name = if contrast { "contrast" } else { name };
        pm.save_png(dir.join(format!("hover-{name}.png"))).unwrap();
    }
}
