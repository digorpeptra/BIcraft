//! BIcraft's own visuals and the maps in the live viewer's HTML page (`bicraft-cli view`,
//! docs/dev/interface.md "The older HTML page"): the page draws none of them itself (a map's countries,
//! regions and towns alone are more bytes than its picture), so the publisher adds to each one
//! of the snapshot a `drawing`: the renderer's image of the visual (a PNG served at
//! `/api/asset/<id>`, drawn as `report.render` and the app draw it, with its selection dimmed)
//! and its hit map in the visual's own pixels (shapes, the `view.interact` action of a click, the
//! tooltip rows), so a click there sends what a click in the app sends. A Gantt takes the
//! same way.

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_render::{FontBook, RenderOptions};
use serde_json::{Value, json};

use crate::images::SnapshotAsset;

/// Most visuals drawn for one snapshot; the rest keep the viewer's placeholder.
pub const MAX_DRAWINGS: usize = 64;
/// Most hit regions sent for one visual: a scatter chart's points, and the words under it.
const MAX_VISUAL_HITS: usize = bicraft_render::crowd::MANY + 10;
/// Device pixels per report pixel of the images (sharp when the page is zoomed in).
const SCALE: f32 = 2.0;
/// The largest visual drawn, in report pixels.
const MAX_SIDE: f64 = 4_000.0;

thread_local! {
    /// The fonts of the drawings: the system's and the bundled ones, indexed once per thread (the
    /// publisher's).
    static FONTS: FontBook = FontBook::with(Vec::new(), true);
}

/// Runs `f` with this thread's fonts.
pub(crate) fn with_fonts<T>(f: impl FnOnce(&FontBook) -> T) -> T {
    FONTS.with(f)
}

/// The types drawn by the renderer besides BIcraft's: the maps, and the Gantt chart.
const PICTURES: [&str; 5] = ["map", "filledMap", "shapeMap", "azureMap", "ganttChart"];

/// Whether the page shows a snapshot visual as a picture: a map, a Gantt, a scatter chart of many points, or one
/// of BIcraft's.
fn is_left(v: &Value) -> bool {
    // (a scatter chart of more points than the page draws one by one: `scatterChart` in page.html)
    let rows = v
        .pointer("/data/rows")
        .and_then(Value::as_array)
        .map_or(0, Vec::len);
    let many = rows > bicraft_render::crowd::USUAL || v.pointer("/data/scatter").is_some();
    v.get("type").and_then(Value::as_str).is_some_and(|t| {
        (many && t.eq_ignore_ascii_case("scatterChart"))
            || PICTURES.iter().any(|m| m.eq_ignore_ascii_case(t))
            || crate::builtin_visuals::find(t).is_some()
    })
}

/// The snapshot `base` (the session's, without pages) with page `page` holding visual `v` alone,
/// at the top left of a page its size.
fn alone(base: &Value, page: &Value, v: &Value, w: f64, h: f64) -> Value {
    let mut one = v.clone();
    if let Some(o) = one.as_object_mut() {
        o.insert("x".into(), json!(0));
        o.insert("y".into(), json!(0));
        o.remove("drawing");
    }
    let mut pg = page.clone();
    if let Some(o) = pg.as_object_mut() {
        o.insert("visuals".into(), json!([one]));
        o.insert("width".into(), json!(w));
        o.insert("height".into(), json!(h));
    }
    let mut out = base.clone();
    if let Some(pages) = out.pointer_mut("/report/pages") {
        *pages = json!([pg]);
    }
    out
}

/// Adds a `drawing` to every visual of `snap` the page shows as a picture whose data is in (at most
/// [`MAX_DRAWINGS`]) and returns the images to serve. A visual the renderer cannot draw keeps
/// the viewer's placeholder.
pub fn add_drawings(snap: &mut Value, assets: &HashMap<String, Arc<[u8]>>) -> Vec<SnapshotAsset> {
    let mut jobs: Vec<(usize, usize, Value)> = Vec::new();
    let pages = snap
        .pointer("/report/pages")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if !pages.iter().any(|p| {
        p.get("visuals")
            .and_then(Value::as_array)
            .is_some_and(|l| l.iter().any(is_left))
    }) {
        return Vec::new();
    }
    let mut base = snap.clone();
    if let Some(p) = base.pointer_mut("/report/pages") {
        *p = json!([]);
    }
    'pages: for (pi, page) in pages.iter().enumerate() {
        let visuals = page.get("visuals").and_then(Value::as_array);
        for (vi, v) in visuals.into_iter().flatten().enumerate() {
            if jobs.len() >= MAX_DRAWINGS {
                break 'pages;
            }
            if !is_left(v) || v.pointer("/data/status").and_then(Value::as_str) != Some("ok") {
                continue;
            }
            let side = |k: &str| {
                v.get(k)
                    .and_then(Value::as_f64)
                    .filter(|x| x.is_finite() && *x >= 1.0)
            };
            let (Some(w), Some(h)) = (side("width"), side("height")) else {
                continue;
            };
            let (w, h) = (w.min(MAX_SIDE), h.min(MAX_SIDE));
            jobs.push((pi, vi, alone(&base, page, v, w, h)));
        }
    }
    let opts = RenderOptions {
        scale: SCALE,
        system_fonts: true,
        hits: true,
        whole_trees: true,
        badges: false,
        still: true,
        clear: true,
        ..RenderOptions::default()
    };
    let mut out: Vec<SnapshotAsset> = Vec::new();
    for (pi, vi, one) in jobs {
        let Ok(img) = FONTS.with(|fonts| bicraft_render::render_page(&one, 0, assets, fonts, &opts)) else {
            continue;
        };
        if img.png.is_empty() {
            continue;
        }
        let id = crate::images::asset_id(&img.png);
        let hits: Vec<Value> = bicraft_render::hits::list_json(&img.hits)
            .map(|(j, _)| j)
            .take(MAX_VISUAL_HITS)
            .collect();
        let mut drawing = json!({
            "asset": id,
            "width": f64::from(img.width) / f64::from(img.scale.max(0.01)),
            "height": f64::from(img.height) / f64::from(img.scale.max(0.01)),
            "hits": hits,
        });
        if !img.plots.is_empty() {
            drawing["plots"] = Value::Array(bicraft_render::hover::plots_json(&img.plots));
        }
        let Some(v) = snap
            .pointer_mut(&format!("/report/pages/{pi}/visuals/{vi}"))
            .and_then(Value::as_object_mut)
        else {
            continue;
        };
        v.insert("drawing".into(), drawing);
        if !out.iter().any(|a| a.id == id) {
            out.push(SnapshotAsset {
                id,
                mime: "image/png",
                bytes: Arc::from(img.png),
            });
        }
    }
    out
}
