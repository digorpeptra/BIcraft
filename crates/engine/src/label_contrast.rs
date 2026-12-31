//! `report.validate`: the data labels that lie inside their bars with too little contrast.
//! Role: check accessibility
//!
//! Power BI writes a label inside a bar in the colour the report, its theme or the default gives,
//! whatever the bar's own (docs/formats/chart-labels.md), so it may not be readable. Where a label
//! falls depends on the values and the room, so the bar, column and combo charts with labels are
//! drawn as `report.render` draws them, and what the drawing noted is said, one warning per
//! series. 4.5:1 is WCAG 2.1's least contrast for text (success criterion 1.4.3).

use std::collections::HashMap;
use std::sync::Arc;

use bicraft_render::{FontBook, RenderOptions};
use bicraft_report::Report;
use serde_json::{Value, json};

use crate::Session;
use crate::snapshot::SnapshotLimits;

/// Time spent evaluating the values the checks before did not already evaluate.
const DATA_BUDGET_MS: u64 = 5_000;
/// Most charts drawn.
const MAX_CHARTS: usize = 300;

fn has_bars(visual_type: &str) -> bool {
    let t = visual_type.to_ascii_lowercase();
    t.ends_with("chart") && (t.contains("bar") || t.contains("column"))
}

/// What the check found.
#[derive(Default)]
pub(crate) struct Faint {
    /// A place (`page`, `visual`, `series`, `ratio`) and a message for each series.
    pub warnings: Vec<(Value, String)>,
    /// The charts whose values were not evaluated: their labels were not checked.
    pub unchecked: usize,
}

/// Whether a snapshot's visual is a chart with bars that shows labels.
fn is_labelled(v: &Value) -> bool {
    v["type"].as_str().is_some_and(has_bars)
        && (v.pointer("/format/data_labels") == Some(&json!(true))
            || v.pointer("/format/labels/show") == Some(&json!(true))
            || v.pointer("/format/series_labels").is_some_and(Value::is_array))
}

/// The series of `r` (the session's report) whose labels do not read on their bars.
pub(crate) fn faint_labels(s: &Session, r: &Report) -> Faint {
    let mut out = Faint::default();
    let any = r
        .pages
        .iter()
        .flat_map(|p| &p.visuals)
        .any(|v| v.visual_type.as_deref().is_some_and(has_bars));
    if !any || s.model.is_none() {
        return out;
    }
    let limits = SnapshotLimits {
        data_budget_ms: DATA_BUDGET_MS,
        validate: false,
        ..SnapshotLimits::default()
    };
    // a report whose charts show no labels has nothing to draw: no visual's data is read
    let undrawn = s.snapshot_with(&SnapshotLimits {
        data_budget_ms: 0,
        ..limits
    });
    let pages = undrawn.pointer("/report/pages").and_then(Value::as_array);
    let labelled = |p: &Value| p["visuals"].as_array().is_some_and(|l| l.iter().any(is_labelled));
    let of: Vec<usize> = pages
        .into_iter()
        .flatten()
        .enumerate()
        .filter(|(_, p)| labelled(p))
        .map(|(i, _)| i)
        .collect();
    if of.is_empty() {
        return out;
    }
    let mut snap = s.snapshot_of_pages(&s.interactions, &limits, &of);
    let mut left = MAX_CHARTS;
    let mut names = Vec::new();
    for page in snap
        .pointer_mut("/report/pages")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        names.push(page["display_name"].clone());
        let Some(visuals) = page.get_mut("visuals").and_then(Value::as_array_mut) else {
            continue;
        };
        visuals.retain(|v| {
            if !is_labelled(v) {
                return false;
            }
            let ready = v.pointer("/data/status") == Some(&json!("ok"));
            let kept = ready && left > 0;
            if kept {
                left = left.saturating_sub(1);
            } else if v["fields"].as_array().is_some_and(|f| !f.is_empty()) {
                out.unchecked = out.unchecked.saturating_add(1);
            }
            kept
        });
    }
    if left == MAX_CHARTS {
        return out;
    }
    let assets: HashMap<String, Arc<[u8]>> = HashMap::new();
    let opts = RenderOptions {
        badges: false,
        ..RenderOptions::default()
    };
    crate::view_drawings::with_fonts(|fonts: &FontBook| {
        for (i, name) in names.iter().enumerate() {
            let empty = snap
                .pointer(&format!("/report/pages/{i}/visuals"))
                .and_then(Value::as_array)
                .is_none_or(Vec::is_empty);
            if empty {
                continue;
            }
            let Ok(img) = bicraft_render::render_page(&snap, i, &assets, fonts, &opts) else {
                out.unchecked = out.unchecked.saturating_add(1);
                continue;
            };
            for v in &img.visuals {
                for (series, ratio) in &v.faint_labels {
                    // never rounded up to the ratio it misses
                    let ratio = (f64::from(*ratio) * 100.0).floor() / 100.0;
                    out.warnings.push((
                        json!({"page": name, "visual": v.name, "series": series, "ratio": ratio}),
                        format!(
                            "the data labels of `{series}` inside their bars have a contrast of {ratio}:1 \
                             (4.5:1 is the least for text): set another label colour, a label \
                             background or the position outside"
                        ),
                    ));
                }
            }
        }
    });
    out
}
