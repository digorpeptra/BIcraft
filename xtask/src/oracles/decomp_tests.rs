//! The decomposition tree oracle as tests (docs/dev/render.md, "Decomposition tree"), on the
//! committed corpus `testsupport/decomp_oracle/corpus.json`, read in Power BI Desktop 2.161.732.0
//! (runs on Linux: no Desktop involved); `corpus-2.159.json`, the first recording (2.159.1231.0),
//! is kept as history and checked on its values only.
//!
//! The report `oracle-gen decomp` generates is built in-process, its snapshot taken, and each
//! tree compared with what Desktop drew: the root value, the levels shown and their fields, the
//! members in each level's window (labels and values in order), the selected path, the AI
//! levels, and the renderer's layout (window, bar centres and lengths, level positions).

use bicraft_engine::Session;
use serde_json::{Value, json};

use super::decomp;
use super::read_json;
use crate::tempdir::TempDir;

fn corpus() -> Option<Value> {
    corpus_file("corpus.json")
}

fn corpus_file(name: &str) -> Option<Value> {
    let p = decomp::corpus_dir().join(name);
    if !p.is_file() {
        eprintln!(
            "note: {} is missing; decomposition tree oracle skipped",
            p.display()
        );
        return None;
    }
    read_json(&p).ok()
}

/// The generated report with its data, as `oracle-gen decomp` + `bicraft-cli run` build it.
fn report_session(dir: &TempDir) -> Session {
    let d = dir.path().to_string_lossy().into_owned();
    std::fs::write(dir.path().join("sales.csv"), decomp::sales_csv()).unwrap();
    let mut s = Session::new();
    for c in decomp::cmds1(&d).as_array().unwrap() {
        s.execute(c["command"].as_str().unwrap(), &c["params"])
            .unwrap_or_else(|e| panic!("{}: {e}", c["command"]));
    }
    decomp::patch_report(&dir.path().join("proj").join("Decomp.Report")).unwrap();
    let mut s = Session::new();
    for c in decomp::cmds2(&d).as_array().unwrap() {
        s.execute(c["command"].as_str().unwrap(), &c["params"])
            .unwrap_or_else(|e| panic!("{}: {e}", c["command"]));
    }
    let mut s2 = Session::new();
    s2.execute("file.open", &json!({"path": dir.path().join("decomp.pbix")}))
        .unwrap();
    s2
}

/// Each tree visual of the snapshot with its page: (display name, page name, visual).
fn trees(s: &Session) -> Vec<(String, String, Value)> {
    let limits = bicraft_engine::SnapshotLimits {
        data_budget_ms: 600_000,
        ..Default::default()
    };
    let snap = s.snapshot_with(&limits);
    let mut out = Vec::new();
    for p in snap["report"]["pages"].as_array().into_iter().flatten() {
        for v in p["visuals"].as_array().into_iter().flatten() {
            if v["type"] == "decompositionTreeVisual" {
                out.push((
                    p["display_name"].as_str().unwrap_or_default().to_string(),
                    p["name"].as_str().unwrap_or_default().to_string(),
                    v.clone(),
                ));
            }
        }
    }
    out
}

/// Desktop's shown number agrees with ours at the precision it showed ("593 333", "46,5%",
/// "593,3K").
fn close(ours: f64, shown: f64, text: &str) -> bool {
    let digits = text.trim_end_matches(['%', 'K']);
    let decimals = digits
        .rsplit_once([',', '.'])
        .map_or(0, |(_, t)| t.chars().filter(char::is_ascii_digit).count());
    let unit = if text.ends_with('%') {
        0.01
    } else if text.ends_with('K') {
        1000.0
    } else {
        1.0
    };
    let tol = unit * 10f64.powi(-i32::try_from(decimals).unwrap_or(0)) * 0.5 + 1e-9;
    (ours - shown).abs() <= tol
}

/// A member as Desktop labels it: the text, `null` for a blank.
fn label(m: &Value) -> Value {
    match m {
        // the reader trims the DOM's text (D31's "P01 " is read "P01")
        Value::String(s) if s.trim().is_empty() => Value::Null,
        Value::String(s) => json!(s.trim()),
        Value::Number(n) => json!(n.to_string()),
        other => other.clone(),
    }
}

/// How a recording's positions map onto BIcraft's body (the visual less its 5 px padding):
/// Desktop 2.161.732.0's tree element starts 8.6 px into it (measured on the page captures of
/// D02, D18, D22) and a bar's centre is 5 px under its node's top; `None`: compare values only
/// (the 2.159 history, whose geometry BIcraft no longer draws).
#[derive(Clone, Copy)]
struct Geometry {
    top: f32,
    half_bar: f32,
}

const GEOMETRY_2161: Geometry = Geometry {
    top: 8.6,
    half_bar: 5.0,
};

/// The differences between Desktop's drawing of one tree and ours (`body`: the visual's inner
/// box in report pixels).
fn compare(desk: &Value, v: &Value, body: (f32, f32), geo: Option<Geometry>) -> Vec<String> {
    let mut diffs = Vec::new();
    let d = &v["data"]["decomp"];
    if !d.is_object() {
        return vec![format!("no data.decomp: {}", v["data"])];
    }
    let cols = v["data"]["columns"].as_array().cloned().unwrap_or_default();
    let dl = desk["levels"].as_array().cloned().unwrap_or_default();
    let ours = d["levels"].as_array().cloned().unwrap_or_default();
    let root = dl
        .first()
        .and_then(|l| l["nodes"].get(0))
        .cloned()
        .unwrap_or(Value::Null);
    let rv = d["root"].as_f64().unwrap_or(f64::NAN);
    if !close(
        rv,
        root["value"].as_f64().unwrap_or(f64::NAN),
        root["value_text"].as_str().unwrap_or(""),
    ) {
        diffs.push(format!("root {rv} vs Desktop {}", root["value_text"]));
    }
    if dl.len() != ours.len() + 1 {
        diffs.push(format!(
            "{} levels vs Desktop {}",
            ours.len(),
            dl.len().saturating_sub(1)
        ));
    }
    let lay = bicraft_render::decomp::layout(d, body.0, body.1);
    let Some(g) = geo else {
        return compare_values(&dl, &ours, &cols, diffs);
    };
    // the scroll arrows' centres (2.161.732.0's corpus records them)
    for a in desk["arrows"].as_array().into_iter().flatten() {
        let y = a[1].as_f64().unwrap_or(0.0) as f32 + g.top;
        let near = (y - lay.arrow_up).abs().min((y - lay.arrow_down).abs());
        if near > 1.5 {
            diffs.push(format!(
                "arrow at {y:.1} vs {:.1} / {:.1}",
                lay.arrow_up, lay.arrow_down
            ));
        }
    }
    for (li, dk) in dl.iter().enumerate() {
        let Some(lb) = lay.levels.get(li) else {
            diffs.push(format!("level {li}: not laid out"));
            continue;
        };
        let dx = dk["x"].as_f64().unwrap_or(0.0) as f32;
        if (lb.x - dx).abs() > 1.5 {
            diffs.push(format!("level {li}: x {:.1} vs Desktop {dx:.1}", lb.x));
        }
        let shown = dk["nodes"].as_array().cloned().unwrap_or_default();
        if lb.nodes.len() != shown.len() {
            diffs.push(format!(
                "level {li}: {} bars vs Desktop {}",
                lb.nodes.len(),
                shown.len()
            ));
        }
        if lb.up != (dk["up"].as_bool().unwrap_or(false)) && dk.get("up").is_some() {
            diffs.push(format!("level {li}: scroll up {}", lb.up));
        }
        let geometry = |j: usize,
                        name: &Value,
                        nb: &bicraft_render::decomp::NodeBox,
                        sn: &Value,
                        diffs: &mut Vec<String>| {
            let desk_centre = sn["y"].as_f64().unwrap_or(0.0) as f32 + g.half_bar + g.top;
            if (nb.y - desk_centre).abs() > 1.5 {
                diffs.push(format!(
                    "level {li} bar {j} {name}: centre {:.1} vs Desktop {desk_centre:.1}",
                    nb.y
                ));
            }
            let db = sn["bar"].as_f64().unwrap_or(0.0) as f32;
            if (nb.bar - db).abs() > 1.5 {
                diffs.push(format!(
                    "level {li} bar {j} {name}: length {:.1} vs Desktop {db:.1}",
                    nb.bar
                ));
            }
        };
        if li == 0 {
            if let (Some(nb), Some(sn)) = (lb.nodes.first(), shown.first()) {
                geometry(0, &json!("root"), nb, sn, &mut diffs);
            }
            continue;
        }
        let Some(ol) = ours.get(li - 1) else { continue };
        let col = ol["column"].as_u64().unwrap_or(0) as usize;
        let field = cols.get(col).map(|c| c["name"].clone()).unwrap_or(Value::Null);
        if dk["field"] != field {
            diffs.push(format!("level {li}: field {field} vs Desktop {}", dk["field"]));
        }
        if dk["ai"].as_bool().unwrap_or(false) != ol["ai"].is_string() {
            diffs.push(format!("level {li}: ai {} vs Desktop {}", ol["ai"], dk["ai"]));
        }
        let nodes = ol["nodes"].as_array().cloned().unwrap_or_default();
        for (j, (sn, nb)) in shown.iter().zip(&lb.nodes).enumerate() {
            let Some(n) = nodes.get(nb.index) else { continue };
            if label(&n[0]) != sn["label"] {
                diffs.push(format!("level {li} bar {j}: {} vs Desktop {}", n[0], sn["label"]));
                continue;
            }
            let ov = n[1].as_f64().unwrap_or(f64::NAN);
            if !close(
                ov,
                sn["value"].as_f64().unwrap_or(f64::NAN),
                sn["value_text"].as_str().unwrap_or(""),
            ) {
                diffs.push(format!(
                    "level {li} {}: {ov} vs Desktop {}",
                    n[0], sn["value_text"]
                ));
            }
            if nb.on_path != sn["on_path"].as_bool().unwrap_or(false) {
                diffs.push(format!("level {li} {}: on path {} vs Desktop", n[0], nb.on_path));
            }
            geometry(j, &n[0], nb, sn, &mut diffs);
        }
    }
    diffs
}

/// The history check: each member Desktop showed has our value and path mark, wherever our
/// window puts it.
fn compare_values(dl: &[Value], ours: &[Value], cols: &[Value], mut diffs: Vec<String>) -> Vec<String> {
    for (li, dk) in dl.iter().enumerate().skip(1) {
        let Some(ol) = ours.get(li - 1) else { continue };
        let col = ol["column"].as_u64().unwrap_or(0) as usize;
        let field = cols.get(col).map(|c| c["name"].clone()).unwrap_or(Value::Null);
        if dk["field"] != field {
            diffs.push(format!("level {li}: field {field} vs Desktop {}", dk["field"]));
        }
        let nodes = ol["nodes"].as_array().cloned().unwrap_or_default();
        for sn in dk["nodes"].as_array().into_iter().flatten() {
            let Some(n) = nodes.iter().find(|n| label(&n[0]) == sn["label"]) else {
                diffs.push(format!("level {li}: no member {}", sn["label"]));
                continue;
            };
            let ov = n[1].as_f64().unwrap_or(f64::NAN);
            if !close(
                ov,
                sn["value"].as_f64().unwrap_or(f64::NAN),
                sn["value_text"].as_str().unwrap_or(""),
            ) {
                diffs.push(format!(
                    "level {li} {}: {ov} vs Desktop {}",
                    n[0], sn["value_text"]
                ));
            }
        }
    }
    diffs
}

/// Each tree of `corpus` against our snapshot.
fn differences(c: &Value, ours: &[(String, String, Value)], geo: Option<Geometry>) -> (usize, Vec<String>) {
    let specs = decomp::trees();
    let mut bad = Vec::new();
    let mut n = 0usize;
    for t in c["trees"].as_array().unwrap() {
        let page = t["page"].as_str().unwrap();
        n += 1;
        let Some((_, _, v)) = ours.iter().find(|(p, _, _)| p == page) else {
            bad.push(format!("{page}: no tree in the snapshot"));
            continue;
        };
        // the inner box: the visual less Desktop's 5 px padding
        let (w, h) = specs
            .iter()
            .find(|s| s.page == page)
            .map_or((1000, 400), |s| s.size);
        let body = ((w - 10) as f32, (h - 10) as f32);
        for d in compare(t, v, body, geo) {
            bad.push(format!("{page}: {d}"));
        }
    }
    (n, bad)
}

/// The 2.161.732.0 corpus: values, windows (levels of 5 to 42 members), bar centres and lengths
/// (negatives under parent and root scaling, an axis range), level places and scroll arrows.
#[test]
fn trees_match_desktop() {
    let Some(c) = corpus() else { return };
    assert_eq!(c["desktop"], "2.161.732.0");
    let dir = TempDir::new("xtask-decomp-oracle");
    let s = report_session(&dir);
    let ours = trees(&s);
    let (n, bad) = differences(&c, &ours, Some(GEOMETRY_2161));
    assert!(n >= 33, "corpus has {n} trees");
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.join("\n"));
}

/// The first recording (Desktop 2.159.1231.0), kept as history: every member it showed has our
/// value.
#[test]
fn trees_keep_the_2159_values() {
    let Some(c) = corpus_file("corpus-2.159.json") else {
        return;
    };
    assert_eq!(c["desktop"], "2.159.1231.0");
    let dir = TempDir::new("xtask-decomp-oracle-2159");
    let s = report_session(&dir);
    let (n, bad) = differences(&c, &trees(&s), None);
    assert!(n >= 23, "corpus has {n} trees");
    assert!(bad.is_empty(), "{} differences:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn reader_actions_change_the_tree() {
    let dir = TempDir::new("xtask-decomp-actions");
    let mut s = report_session(&dir);
    let tree = |s: &Session, name: &str| -> (String, Value) {
        trees(s)
            .into_iter()
            .find(|(p, _, _)| p == name)
            .map(|(_, pn, v)| (pn, v))
            .unwrap()
    };
    let (pname, _) = tree(&s, "D03");
    let sel_of = |l: &Value| -> Value {
        let k = l["selected"].as_u64().unwrap() as usize;
        l["nodes"][k][0].clone()
    };
    // D03: Region > Category under South; move the path to North
    let r = s
        .execute(
            "view.interact",
            &json!({"action": "decomp_path", "page": pname, "visual": "d03", "level": 1, "value": "North"}),
        )
        .unwrap();
    assert_eq!(r["changed"], true, "{r}");
    let (_, v) = tree(&s, "D03");
    let l = v["data"]["decomp"]["levels"].as_array().unwrap().clone();
    assert_eq!(sel_of(&l[0]), "North");
    assert_eq!(l.len(), 2);
    // a High value split under the first Category member
    let cat = l[1]["nodes"][0][0].clone();
    s.execute(
        "view.interact",
        &json!({"action": "decomp_expand", "page": pname, "visual": "d03", "level": 2, "value": cat,
                "ai": "high", "path": ["North"], "columns": [1, 2]}),
    )
    .unwrap();
    let (_, v) = tree(&s, "D03");
    let l = v["data"]["decomp"]["levels"].as_array().unwrap().clone();
    assert_eq!(l.len(), 3);
    assert_eq!(l[2]["ai"], "high");
    assert_eq!(l[2]["auto"], true);
    assert_eq!(sel_of(&l[1]), cat);
    // the cross of level 2 removes it and the AI level below
    s.execute(
        "view.interact",
        &json!({"action": "decomp_collapse", "page": pname, "visual": "d03", "level": 2}),
    )
    .unwrap();
    let (_, v) = tree(&s, "D03");
    assert_eq!(v["data"]["decomp"]["levels"].as_array().unwrap().len(), 1);
    // bad actions are refused
    for bad in [
        json!({"action": "decomp_path", "page": pname, "visual": "d03", "level": 9, "value": "x"}),
        json!({"action": "decomp_expand", "page": pname, "visual": "d03", "level": 1, "value": "North", "column": 0}),
        json!({"action": "decomp_expand", "page": pname, "visual": "d03", "level": 1, "value": [1], "column": 2}),
        json!({"action": "decomp_expand", "page": pname, "visual": "d03", "level": 0, "ai": "sideways"}),
    ] {
        assert!(s.execute("view.interact", &bad).is_err(), "{bad}");
    }
    // a node on the path selects: a data point of the tree, as Desktop's cross-filter
    let r = s
        .execute(
            "view.interact",
            &json!({"action": "select", "page": pname, "visual": "d03", "point": [{"c": 1, "v": "North"}]}),
        )
        .unwrap();
    assert_eq!(r["changed"], true);
    // reset: the stored tree again
    s.execute("view.interact", &json!({"action": "reset"})).unwrap();
    let (_, v) = tree(&s, "D03");
    assert_eq!(sel_of(&v["data"]["decomp"]["levels"][0]), "South");
}

/// A tooltip measure is evaluated for each member, in the member's row, as Desktop 2.161.732.0
/// showed it in the bar's tooltip (crates/render/tests/desktop/decomp_tree.json).
#[test]
fn tooltip_fields_are_evaluated_per_member() {
    let obs: Value = serde_json::from_str(include_str!(
        "../../../crates/render/tests/desktop/decomp_tree.json"
    ))
    .unwrap();
    let dir = TempDir::new("xtask-decomp-tooltips");
    let mut s = report_session(&dir);
    let (_, pname, _) = trees(&s).into_iter().find(|(p, _, _)| p == "D02").unwrap();
    s.execute(
        "visual.bind",
        &json!({"page": pname, "visual": "d02", "role": "Tooltips", "field": "[Margin %]"}),
    )
    .unwrap();
    let (_, _, v) = trees(&s).into_iter().find(|(p, _, _)| p == "D02").unwrap();
    let cols = v["data"]["columns"].as_array().unwrap();
    let tip = cols.iter().position(|c| c["role"] == "Tooltips").unwrap();
    let rows = v["data"]["rows"].as_array().unwrap();
    let hovered = obs["tooltip"]["hovered"].as_str().unwrap();
    let row = rows
        .iter()
        .find(|r| r.as_array().unwrap().iter().any(|x| x == hovered))
        .unwrap();
    let shown = obs["tooltip"]["rows"][2][1].as_str().unwrap();
    let want = shown
        .trim_end_matches('%')
        .replace(',', ".")
        .parse::<f64>()
        .unwrap()
        / 100.0;
    let ours = row[tip].as_f64().unwrap_or(f64::NAN);
    assert!(close(ours, want, shown), "{ours} vs {shown}: {row}");
}

/// Column tooltip fields (D28: Total by Region with the sum of Cost and the first Category) are
/// evaluated for each member as Desktop 2.161.732.0 showed them in Central's tooltip
/// (corpus.json `tooltip`: "Somme de Cost" 22 233,00, "Premier Category" Accessories).
#[test]
fn column_tooltip_fields_are_evaluated_per_member() {
    let Some(c) = corpus() else { return };
    let desk = c["trees"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["page"] == "D28")
        .unwrap();
    let rows = desk["tooltip"]["rows"].as_array().unwrap();
    let hovered = rows[0][1].as_str().unwrap();
    let dir = TempDir::new("xtask-decomp-column-tips");
    let s = report_session(&dir);
    let (_, _, v) = trees(&s).into_iter().find(|(p, _, _)| p == "D28").unwrap();
    let cols = v["data"]["columns"].as_array().unwrap();
    let tips: Vec<usize> = (0..cols.len())
        .filter(|i| cols[*i]["role"] == "Tooltips")
        .collect();
    assert_eq!(tips.len(), 2, "{cols:?}");
    let row = v["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r.as_array().unwrap().iter().any(|x| x == hovered))
        .unwrap()
        .clone();
    let cost = decomp::parse_shown(rows[2][1].as_str().unwrap()).unwrap();
    assert!(
        (row[tips[0]].as_f64().unwrap_or(f64::NAN) - cost).abs() < 0.01,
        "{row} vs {cost}"
    );
    assert_eq!(row[tips[1]], rows[3][1], "{row}");
}

/// A measure on `dataBars.positiveBarColor` (D27) is evaluated at the tree's total, the colour
/// Desktop 2.161.732.0 drew every positive bar and the root in (decomp_tree.json `colors`).
#[test]
fn a_measure_bar_colour_is_taken_at_the_total() {
    let obs: Value = serde_json::from_str(include_str!(
        "../../../crates/render/tests/desktop/decomp_tree.json"
    ))
    .unwrap();
    let want = &obs["colors"]["positive_bar_measure"];
    let dir = TempDir::new("xtask-decomp-bar-measure");
    let s = report_session(&dir);
    let (_, _, v) = trees(&s)
        .into_iter()
        .find(|(p, _, _)| *p == want["tree"])
        .unwrap();
    assert_eq!(
        v["data"]["decomp"]["options"]["dataBars"]["positiveBarColor"], want["drawn"],
        "{}",
        v["data"]["decomp"]["options"]
    );
}
