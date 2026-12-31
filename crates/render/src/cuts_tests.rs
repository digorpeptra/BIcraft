//! What the renderer says of the data a visual leaves out (docs/dev/render.md, "Limits of BIcraft's own visuals"):
//! the line under the
//! drawing and the visual's note.

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::{FontBook, RenderOptions, render_page};

/// The texts and the note of visual `v` alone on a page.
fn drawn(v: Value) -> (Vec<String>, String) {
    let snap = json!({"version": 1, "report": {"theme": null, "pages": [
        {"name": "p", "display_name": "P", "width": 640, "height": 420, "visuals": [v]}]}});
    let o = RenderOptions {
        system_fonts: false,
        text_dump: true,
        ..RenderOptions::default()
    };
    let none = HashMap::<String, Vec<u8>>::new();
    let img = render_page(&snap, 0, &none, &FontBook::bundled_only(), &o).unwrap();
    assert_eq!(img.visuals[0].status, "drawn", "{:?}", img.visuals[0].note);
    let texts = img.texts.iter().map(|t| t.text.clone()).collect();
    (texts, img.visuals[0].note.clone().unwrap_or_default())
}

fn visual(ty: &str, columns: Value, rows: &[Value], more: Value) -> Value {
    let mut v = json!({"name": "v", "type": ty, "x": 10, "y": 10, "width": 600, "height": 400,
        "title": "T", "fields": [{"role": "Y", "kind": "measure", "name": "V"}],
        "data": {"status": "ok", "columns": columns, "rows": rows}});
    for (k, x) in more.as_object().into_iter().flatten() {
        if k == "data" {
            for (a, b) in x.as_object().into_iter().flatten() {
                v["data"][a] = b.clone();
            }
        } else {
            v[k] = x.clone();
        }
    }
    v
}

fn column(name: &str, role: &str) -> Value {
    json!({"name": name, "role": role, "kind": "column", "data_type": "string"})
}

fn measure(role: &str) -> Value {
    json!({"name": "V", "role": role, "kind": "measure", "data_type": "double"})
}

/// A pie, a treemap or a scatter chart has no window past the snapshot's rows: its slices are of
/// the first ones, and it says so.
#[test]
fn a_chart_without_windows_says_its_first_rows() {
    let rows: Vec<Value> = (0..30).map(|i| json!([format!("k{i}"), 1 + i % 5])).collect();
    for ty in ["pieChart", "donutChart", "treemap", "funnel", "ribbonChart"] {
        let role = if ty == "treemap" { "Group" } else { "Category" };
        let cols = json!([
            column("K", role),
            measure(if ty == "treemap" { "Values" } else { "Y" })
        ]);
        let cut = json!({"data": {"truncated": true, "total_rows": 5000}});
        let (texts, note) = drawn(visual(ty, cols.clone(), &rows, cut));
        assert!(
            texts.iter().any(|t| t == "First rows only: 30 / 5,000"),
            "{ty}: {texts:?}"
        );
        assert!(note.contains("first 30 rows of 5000"), "{ty}: {note}");
        let (texts, note) = drawn(visual(ty, cols, &rows, json!({})));
        assert!(
            note.is_empty() && !texts.iter().any(|t| t.starts_with("First rows")),
            "{ty}: {note}"
        );
    }
}

/// A chart of more series than it draws says how many are left out.
#[test]
fn series_past_the_limit_are_said() {
    let rows = |n: usize| -> Vec<Value> {
        (0..n)
            .flat_map(|s| ["a", "b"].map(|c| json!([c, format!("s{s:03}"), 1])))
            .collect()
    };
    let cols = json!([column("K", "Category"), column("S", "Series"), measure("Y")]);
    for ty in ["columnChart", "lineChart", "hundredPercentStackedColumnChart"] {
        let (texts, note) = drawn(visual(ty, cols.clone(), &rows(75), json!({})));
        assert!(
            texts.iter().any(|t| t == "Series not drawn: 15"),
            "{ty}: {texts:?}"
        );
        assert!(note.contains("series not drawn: 15"), "{ty}: {note}");
        let (_, note) = drawn(visual(ty, cols.clone(), &rows(60), json!({})));
        assert_eq!(note, "", "{ty}");
    }
}

/// So does a matrix of its columns.
#[test]
fn matrix_columns_past_the_limit_are_said() {
    let rows: Vec<Value> = (0..2100).map(|c| json!(["r", format!("c{c:04}"), 1])).collect();
    let cols = json!([column("R", "Rows"), column("C", "Columns"), measure("Values")]);
    let (texts, note) = drawn(visual("pivotTable", cols, &rows, json!({})));
    assert!(
        texts.iter().any(|t| t == "Columns not drawn: 100"),
        "{:?}",
        texts.iter().rev().take(5).collect::<Vec<_>>()
    );
    assert!(note.contains("columns not drawn: 100"), "{note}");
}

/// BIcraft's own visuals say it on their drawing and in their note, in English in the note.
#[test]
fn an_own_visuals_note_repeats_what_it_leaves_out() {
    let rows: Vec<Value> = (0..25).map(|s| json!(["a", format!("s{s}"), 2])).collect();
    let cols = json!([column("K", "category"), column("S", "series"), measure("value")]);
    let pack = json!({"chart_pack": {"kind": "mekko", "options": {}},
        "data": {"truncated": true, "total_rows": 40_000}});
    let (texts, note) = drawn(visual("bicraftMekko", cols, &rows, pack));
    let said = "First rows only: 25 / 40,000";
    assert!(texts.iter().any(|t| t.starts_with(said)), "{texts:?}");
    assert_eq!(note, format!("{said}; Series grouped as Other: 6"));
}
