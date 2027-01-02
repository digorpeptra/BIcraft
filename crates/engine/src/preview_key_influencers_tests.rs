//! Key influencers: the statistics, the estimate on planted data (the planted influencers rank
//! first, noise does not), determinism, bounds and hostile visuals.

use serde_json::{Value, json};

use super::stats::{self, Cell, FieldCells, Goal, What};
use crate::Session;

// --- statistics -------------------------------------------------------------------------------

#[test]
fn distributions_match_textbook_values() {
    // two-sided p of Student's t (tables): t = 2.228, df = 10 → 0.05; t = 1.96, df = ∞ → 0.05
    let p = stats::t_two_sided(2.228, 10.0);
    assert!((p - 0.05).abs() < 1e-3, "{p}");
    let p = stats::t_two_sided(1.959_964, 1e7);
    assert!((p - 0.05).abs() < 1e-4, "{p}");
    assert_eq!(stats::t_two_sided(0.0, 5.0), 1.0);
    assert_eq!(stats::t_two_sided(f64::INFINITY, 5.0), 0.0);
    assert_eq!(stats::t_two_sided(f64::NAN, 5.0), 1.0);
    assert_eq!(stats::t_two_sided(1.0, -1.0), 1.0);
    // I_x(a, b): I_0.5(2, 2) = 0.5, I_0.3(1, 1) = 0.3
    assert!((stats::inc_beta(2.0, 2.0, 0.5) - 0.5).abs() < 1e-12);
    assert!((stats::inc_beta(1.0, 1.0, 0.3) - 0.3).abs() < 1e-12);
    assert!(stats::inc_beta(-1.0, 1.0, 0.3).is_nan());
}

#[test]
fn cells_merge_and_split_exactly() {
    let ys = [1.0, 4.0, 4.0, 7.0, 10.0, 2.0];
    let all = ys.iter().fold(Cell::default(), |a, y| a.merge(&Cell::one(*y)));
    let part = ys[..2]
        .iter()
        .fold(Cell::default(), |a, y| a.merge(&Cell::one(*y)));
    let rest = ys[2..]
        .iter()
        .fold(Cell::default(), |a, y| a.merge(&Cell::one(*y)));
    let r = all.minus(&part);
    assert!((r.n - rest.n).abs() < 1e-12 && (r.sum - rest.sum).abs() < 1e-9 && (r.ss - rest.ss).abs() < 1e-9);
    let m = Cell::from_moments(6.0, all.mean(), all.ss / 6.0);
    assert!((m.ss - all.ss).abs() < 1e-9);
    // an indicator: 3 of 4
    let c = Cell::from_counts(4.0, 3.0);
    assert!((c.mean() - 0.75).abs() < 1e-12 && (c.ss - 0.75).abs() < 1e-12);
    // hostile numbers
    let h = Cell::from_moments(f64::NAN, f64::INFINITY, -1.0);
    assert_eq!(h, Cell::default());
    assert_eq!(Cell::default().minus(&c), Cell::default());
}

#[test]
fn steps_and_bins() {
    assert_eq!(stats::nice_step(0.0), 1.0);
    assert_eq!(stats::nice_step(f64::NAN), 1.0);
    assert_eq!(stats::nice_step(13.0), 10.0);
    assert_eq!(stats::nice_step(2.6), 2.0);
    assert_eq!(stats::nice_step(0.06), 0.05);
    let cells: Vec<(f64, Cell)> = (0..100).map(|i| (f64::from(i), Cell::one(1.0))).collect();
    let bins = stats::bin_numbers(&cells, 5);
    assert_eq!(bins.len(), 5);
    assert!(bins.iter().all(|b| (b.2.n - 20.0).abs() < 1e-9), "{bins:?}");
    assert_eq!((bins[0].0, bins[4].1), (0.0, 99.0));
    assert!(stats::bin_numbers(&[], 5).is_empty());
    assert_eq!(stats::bin_numbers(&[(1.0, Cell::one(2.0))], 5).len(), 1);
}

#[test]
fn a_planted_category_ranks_first_and_noise_is_filtered() {
    // field 0: "A" adds 10; field 1: pure noise (same distribution in each category)
    let mut f0 = Vec::new();
    let mut f1 = Vec::new();
    for (k, shift) in [("A", 10.0), ("B", 0.0), ("C", 0.0)] {
        let mut c = Cell::default();
        for i in 0..60 {
            c = c.merge(&Cell::one(shift + f64::from(i % 7)));
        }
        f0.push((k.to_string(), c));
    }
    for k in ["x", "y", "z"] {
        let mut c = Cell::default();
        for i in 0..60 {
            c = c.merge(&Cell::one(f64::from((i * 3) % 7)));
        }
        f1.push((k.to_string(), c));
    }
    let r = [
        stats::analyse_field(0, &FieldCells::Categories(f0), Goal::Increase),
        stats::analyse_field(1, &FieldCells::Categories(f1), Goal::Increase),
    ];
    let ranked = stats::rank(&r, Goal::Increase, 10);
    assert_eq!(ranked.len(), 1, "{ranked:?}");
    assert_eq!(ranked[0].what, What::Is("A".into()));
    assert!((ranked[0].effect - 10.0).abs() < 1e-9);
    // decrease: B and C lower the target
    let dec = stats::rank(&r, Goal::Decrease, 10);
    assert!(dec.iter().all(|i| i.effect < 0.0 && i.field == 0), "{dec:?}");
}

// --- the estimate through a session --------------------------------------------------------------

/// A deterministic pseudo-random stream in [0, 1).
struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        ((self.0 >> 11) as f64) / ((1u64 << 53) as f64)
    }
}

/// 1 200 rows: Score = 50 + 20·[Region = North] + 0.5·Age + noise; Churn = Yes mostly on the
/// Web channel; Color is noise.
fn planted_csv() -> String {
    let mut r = Lcg(42);
    let mut csv = String::from("Id,Region,Channel,Color,Age,Score,Churn\n");
    for i in 0..1200 {
        let region = ["North", "South", "East", "West"][(r.next() * 4.0) as usize % 4];
        let channel = ["Web", "Store", "Phone"][(r.next() * 3.0) as usize % 3];
        let color = ["Red", "Green", "Blue"][(r.next() * 3.0) as usize % 3];
        let age = 20 + (r.next() * 40.0) as i64;
        let noise = (r.next() - 0.5) * 10.0;
        let north = if region == "North" { 20.0 } else { 0.0 };
        let score = 50.0 + north + 0.5 * age as f64 + noise;
        let churn = if (channel == "Web" && r.next() < 0.6) || r.next() < 0.1 {
            "Yes"
        } else {
            "No"
        };
        csv.push_str(&format!(
            "{i},{region},{channel},{color},{age},{score:.3},{churn}\n"
        ));
    }
    csv
}

fn session(target: &str, explain: &[&str], objects: Option<Value>) -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Ki"})).unwrap();
    s.execute("table.import", &json!({"name": "T", "csv": planted_csv()}))
        .unwrap();
    s.execute("report.new", &json!({})).unwrap();
    let page = s.report.as_ref().unwrap().pages[0].display_name.clone();
    let mut fields = vec![json!({"role": "Target", "field": target})];
    fields.extend(explain.iter().map(|f| json!({"role": "ExplainBy", "field": f})));
    let r = s
        .execute(
            "visual.add",
            &json!({"page": page, "visual_type": "keyDriversVisual", "x": 0, "y": 0, "width": 900,
                    "height": 500, "fields": fields, "force": true}),
        )
        .unwrap();
    if let Some(objects) = objects {
        let name = r["visual"]
            .as_str()
            .or(r["name"].as_str())
            .unwrap_or_default()
            .to_string();
        s.execute(
            "visual.format",
            &json!({"page": page, "visual": name, "objects": objects}),
        )
        .unwrap();
    }
    s
}

fn ki(snap: &Value) -> Value {
    snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["type"] == "keyDriversVisual")
        .unwrap()["key_influencers"]
        .clone()
}

fn estimate(s: &mut Session) -> Value {
    s.execute(
        "view.interact",
        &json!({"action": "key_influencers", "mode": "estimate"}),
    )
    .unwrap();
    let limits = crate::snapshot::SnapshotLimits {
        data_budget_ms: 60_000,
        ..Default::default()
    };
    ki(&s.snapshot_with(&limits))
}

#[test]
fn placeholder_describes_the_visual_without_estimating() {
    let s = session("Sum(T[Score])", &["T[Region]", "T[Age]"], None);
    let k = ki(&s.snapshot());
    assert_eq!(k["mode"], "placeholder");
    assert_eq!(k["target"], 0);
    assert_eq!(k["explain_by"], json!([1, 2]));
    assert_eq!(k["target_kind"], "numeric");
    assert_eq!(k["goal"], "increase");
    assert_eq!(k["analysis"], "key_influencers");
    assert!(k.get("estimate").is_none(), "{k}");
    // a categorical target and a saved class
    let s = session(
        "T[Churn]",
        &["T[Channel]"],
        Some(
            json!([{"object": "keyDrivers", "property": "targetValue", "value": "Yes"},
                    {"object": "keyDrivers", "property": "selectedAnalysis", "value": "topProfiles"}]),
        ),
    );
    let k = ki(&s.snapshot());
    assert_eq!(
        (k["target_kind"].as_str(), k["goal"].as_str()),
        (Some("categorical"), Some("class"))
    );
    assert_eq!(k["class"], "Yes");
    assert_eq!(k["analysis"], "top_segments");
}

#[test]
fn planted_numeric_influencers_rank_first() {
    let mut s = session(
        "Sum(T[Score])",
        &["T[Color]", "T[Region]", "T[Age]", "T[Channel]"],
        None,
    );
    let k = estimate(&mut s);
    let e = &k["estimate"];
    assert_eq!(e["status"], "ok", "{e}");
    assert_eq!(e["rows"], 1200);
    let inf = e["influencers"].as_array().unwrap();
    assert!(!inf.is_empty(), "{e}");
    // Region = North (+20) first
    assert_eq!(
        (inf[0]["field"].as_u64(), inf[0]["kind"].as_str()),
        (Some(2), Some("is")),
        "{e}"
    );
    assert_eq!(inf[0]["value"], "North");
    let eff = inf[0]["effect"].as_f64().unwrap();
    assert!((eff - 20.0).abs() < 3.0, "{eff}");
    // Age: + 0.5 per year, given per step
    let age = inf
        .iter()
        .find(|i| i["field"] == 3)
        .expect("Age is an influencer");
    let (step, per) = (age["step"].as_f64().unwrap(), age["effect"].as_f64().unwrap());
    assert!((per / step - 0.5).abs() < 0.1, "{age}");
    // the noise fields are not influencers
    assert!(inf.iter().all(|i| i["field"] != 1 && i["field"] != 4), "{e}");
    // detail bars for every field, segments led by North
    assert_eq!(e["fields"].as_array().unwrap().len(), 4);
    let seg = &e["segments"][0];
    assert!(
        seg["conditions"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["field"] == 2 && c["op"] == "is" && c["value"] == "North"),
        "{seg}"
    );
}

#[test]
fn decrease_goal_ranks_the_lowering_groups() {
    let mut s = session(
        "Sum(T[Score])",
        &["T[Region]"],
        Some(json!([{"object": "keyDrivers", "property": "numericTargetSelectedKind", "value": 1}])),
    );
    let k = estimate(&mut s);
    assert_eq!(k["goal"], "decrease");
    let inf = k["estimate"]["influencers"].as_array().unwrap().clone();
    assert!(!inf.is_empty());
    assert!(
        inf.iter()
            .all(|i| i["effect"].as_f64().unwrap() < 0.0 && i["value"] != "North"),
        "{inf:?}"
    );
}

#[test]
fn planted_class_influencer_ranks_first() {
    let mut s = session(
        "T[Churn]",
        &["T[Color]", "T[Channel]", "T[Age]"],
        Some(json!([{"object": "keyDrivers", "property": "targetValue", "value": "Yes"}])),
    );
    let k = estimate(&mut s);
    let e = &k["estimate"];
    assert_eq!(e["status"], "ok", "{e}");
    assert_eq!(e["class"], "Yes");
    let inf = e["influencers"].as_array().unwrap();
    assert_eq!(
        (inf[0]["field"].as_u64(), inf[0]["value"].as_str()),
        (Some(2), Some("Web")),
        "{e}"
    );
    // the saved class by another spelling is the same class (G369)
    let mut other = session(
        "T[Churn]",
        &["T[Color]", "T[Channel]", "T[Age]"],
        Some(json!([{"object": "keyDrivers", "property": "targetValue", "value": "YES"}])),
    );
    let o = estimate(&mut other);
    assert_eq!(o["estimate"]["class"], "Yes", "{o}");
    assert_eq!(o["estimate"]["influencers"], e["influencers"]);
    // P(Yes | Web) ≈ 0.64 against ≈ 0.10: about 6 times as likely
    let ratio = inf[0]["effect"].as_f64().unwrap();
    assert!(ratio > 4.0 && ratio < 9.0, "{ratio}");
    assert!(inf.iter().all(|i| i["field"] != 1), "{e}");
    // no saved class: the first class in order ("No")
    let mut s = session("T[Churn]", &["T[Channel]"], None);
    assert_eq!(estimate(&mut s)["estimate"]["class"], "No");
}

#[test]
fn estimates_are_deterministic() {
    let a = estimate(&mut session(
        "Sum(T[Score])",
        &["T[Region]", "T[Age]", "T[Channel]"],
        None,
    ));
    let b = estimate(&mut session(
        "Sum(T[Score])",
        &["T[Region]", "T[Age]", "T[Channel]"],
        None,
    ));
    assert_eq!(a.to_string(), b.to_string());
}

#[test]
fn hostile_visuals_never_fail() {
    // only a target; only explain-by; a measure target without details; an unknown field
    for (target, explain) in [
        ("Sum(T[Score])", vec![]),
        ("T[Nope]", vec!["T[Region]"]),
        ("T[Score]", vec!["T[Nope]", "T[Region]"]),
    ] {
        let mut s = session(target, &explain, None);
        let k = estimate(&mut s);
        assert!(k["estimate"].is_object(), "{k}");
    }
    let mut s = session("Sum(T[Score])", &["T[Region]"], None);
    s.execute(
        "measure.add",
        &json!({"table": "T", "name": "Avg Score", "expression": "AVERAGE(T[Score])"}),
    )
    .unwrap();
    let page = s.report.as_ref().unwrap().pages[0].display_name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "keyDriversVisual", "x": 0, "y": 600, "width": 400, "height": 100,
                "fields": [{"role": "Target", "field": "[Avg Score]"}, {"role": "ExplainBy", "field": "T[Region]"}]}),
    )
    .unwrap();
    s.execute(
        "view.interact",
        &json!({"action": "key_influencers", "mode": "estimate"}),
    )
    .unwrap();
    let snap = s.snapshot_with(&crate::snapshot::SnapshotLimits {
        data_budget_ms: 60_000,
        ..Default::default()
    });
    let measure = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["type"] == "keyDriversVisual")
        .nth(1)
        .unwrap()["key_influencers"]["estimate"]
        .clone();
    assert_eq!(measure["status"], "unsupported", "{measure}");
    // bad modes are refused
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "key_influencers", "mode": "x"})
        )
        .is_err()
    );
    assert!(
        s.execute("report.render", &json!({"key_influencers": "maybe"}))
            .is_err()
    );
}

#[test]
fn expand_by_makes_rows_observations() {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Ki"})).unwrap();
    s.execute("table.import", &json!({"name": "T", "csv": planted_csv()}))
        .unwrap();
    s.execute(
        "measure.add",
        &json!({"table": "T", "name": "Avg Score", "expression": "AVERAGE(T[Score])"}),
    )
    .unwrap();
    s.execute("report.new", &json!({})).unwrap();
    let page = s.report.as_ref().unwrap().pages[0].display_name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "keyDriversVisual", "x": 0, "y": 0, "width": 900, "height": 500,
                "fields": [{"role": "Target", "field": "[Avg Score]"}, {"role": "ExplainBy", "field": "T[Region]"},
                           {"role": "Details", "field": "T[Id]"}]}),
    )
    .unwrap();
    let k = estimate(&mut s);
    let e = &k["estimate"];
    assert_eq!(e["status"], "ok", "{e}");
    assert_eq!(e["rows"], 1200);
    assert_eq!(e["influencers"][0]["value"], "North", "{e}");
}

#[test]
fn the_toggle_is_in_the_snapshot_and_kept_by_reset() {
    let mut s = session("Sum(T[Score])", &["T[Region]"], None);
    assert_eq!(s.snapshot()["interaction"]["key_influencers"], "placeholder");
    s.execute(
        "view.interact",
        &json!({"action": "key_influencers", "mode": "estimate"}),
    )
    .unwrap();
    s.execute("view.interact", &json!({"action": "reset"})).unwrap();
    let snap = s.snapshot();
    assert_eq!(snap["interaction"]["key_influencers"], "estimate");
    assert_eq!(ki(&snap)["mode"], "estimate");
    // the render's parameter wins for that render only
    let r = s
        .execute(
            "report.render",
            &json!({"page": 0, "system_fonts": false, "key_influencers": "placeholder"}),
        )
        .unwrap();
    assert_eq!(r["pages"][0]["visuals"][0]["status"], "placeholder", "{r}");
    let r = s
        .execute("report.render", &json!({"page": 0, "system_fonts": false}))
        .unwrap();
    assert_eq!(r["pages"][0]["visuals"][0]["status"], "estimate", "{r}");
}

/// A key influencers visual over `T` (planted data) with measures `[Age M]` (the row's age) and
/// `[Web M]` (100 on the Web channel, plus the age), Id as Expand by.
fn session_with_measures(target: &str, explain: &[&str], objects: Option<Value>) -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Ki"})).unwrap();
    s.execute("table.import", &json!({"name": "T", "csv": planted_csv()}))
        .unwrap();
    for (name, expr) in [
        ("Age M", "SUM(T[Age])"),
        (
            "Web M",
            "IF(SELECTEDVALUE(T[Channel]) = \"Web\", 100, 0) + SUM(T[Age])",
        ),
        ("Avg Score", "AVERAGE(T[Score])"),
    ] {
        s.execute(
            "measure.add",
            &json!({"table": "T", "name": name, "expression": expr}),
        )
        .unwrap();
    }
    s.execute("report.new", &json!({})).unwrap();
    let page = s.report.as_ref().unwrap().pages[0].display_name.clone();
    let mut fields = vec![json!({"role": "Target", "field": target})];
    fields.extend(explain.iter().map(|f| json!({"role": "ExplainBy", "field": f})));
    fields.push(json!({"role": "Details", "field": "T[Id]"}));
    let r = s
        .execute(
            "visual.add",
            &json!({"page": page, "visual_type": "keyDriversVisual", "x": 0, "y": 0, "width": 900,
                    "height": 500, "fields": fields, "force": true}),
        )
        .unwrap();
    if let Some(objects) = objects {
        let name = r["visual"]
            .as_str()
            .or(r["name"].as_str())
            .unwrap_or_default()
            .to_string();
        s.execute(
            "visual.format",
            &json!({"page": page, "visual": name, "objects": objects}),
        )
        .unwrap();
    }
    s
}

#[test]
fn measures_in_explain_by_are_evaluated_per_expand_by_row() {
    // a numeric target: Score rises 0.5 per year of age, read through the measure
    let mut s = session_with_measures("[Avg Score]", &["T[Color]", "[Age M]"], None);
    let e = estimate(&mut s)["estimate"].clone();
    assert_eq!(e["status"], "ok", "{e}");
    let inf = e["influencers"].as_array().unwrap();
    let age = inf
        .iter()
        .find(|i| i["field"] == 2)
        .unwrap_or_else(|| panic!("the measure is an influencer: {e}"));
    assert_eq!(age["kind"], "up", "{age}");
    let per = age["effect"].as_f64().unwrap() / age["step"].as_f64().unwrap();
    assert!((per - 0.5).abs() < 0.1, "{age}");
    // its detail bars are ranges; it is not a segment field (a measure cannot be grouped)
    let f = e["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["field"] == 2)
        .unwrap()
        .clone();
    assert_eq!(f["numeric"], true, "{f}");
    assert!(f["bars"][0].get("from").is_some(), "{f}");
    assert!(
        !e["segment_fields"].as_array().unwrap().contains(&json!(2)),
        "{e}"
    );

    // a categorical target: Churn = Yes on the Web channel, where the measure is above 100
    let mut s = session_with_measures(
        "T[Churn]",
        &["T[Color]", "[Web M]"],
        Some(json!([{"object": "keyDrivers", "property": "targetValue", "value": "Yes"}])),
    );
    let e = estimate(&mut s)["estimate"].clone();
    assert_eq!(e["status"], "ok", "{e}");
    assert_eq!(e["rows"], 1200, "{e}");
    let first = &e["influencers"][0];
    assert_eq!(
        (first["field"].as_u64(), first["kind"].as_str()),
        (Some(2), Some("range")),
        "{e}"
    );
    assert!(first["from"].as_f64().unwrap() >= 100.0, "{first}");
    assert!(first["effect"].as_f64().unwrap() > 3.0, "{first}");

    // without Expand by, a measure in Explain by is named in the notes, not analyzed
    let mut s = session("Sum(T[Score])", &["T[Region]"], None);
    s.execute(
        "measure.add",
        &json!({"table": "T", "name": "Age M", "expression": "SUM(T[Age])"}),
    )
    .unwrap();
    let page = s.report.as_ref().unwrap().pages[0].display_name.clone();
    let v = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    s.execute(
        "visual.bind",
        &json!({"page": page, "visual": v, "role": "ExplainBy", "field": "[Age M]", "force": true}),
    )
    .unwrap();
    let e = estimate(&mut s)["estimate"].clone();
    assert_eq!(e["status"], "ok", "{e}");
    assert!(e["notes"].to_string().contains("only with an Expand by"), "{e}");
}

#[test]
fn the_reader_drills_into_an_influencer() {
    let mut s = session("Sum(T[Score])", &["T[Region]", "T[Age]"], None);
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
    assert!(ki(&s.snapshot()).get("selected").is_none());
    let r = s
        .execute(
            "view.interact",
            &json!({"action": "key_influencers_select", "page": page, "visual": v, "index": 1}),
        )
        .unwrap();
    assert_eq!(r["changed"], true, "{r}");
    assert_eq!(ki(&s.snapshot())["selected"], 1);
    // null goes back to the first; reset clears it
    s.execute(
        "view.interact",
        &json!({"action": "key_influencers_select", "page": page, "visual": v, "index": null}),
    )
    .unwrap();
    assert!(ki(&s.snapshot()).get("selected").is_none());
    s.execute(
        "view.interact",
        &json!({"action": "key_influencers_select", "page": page, "visual": v, "index": 2}),
    )
    .unwrap();
    s.execute("view.interact", &json!({"action": "reset"})).unwrap();
    assert!(ki(&s.snapshot()).get("selected").is_none());
    // refused: a bad index, another visual type
    for bad in [json!(-1), json!(100), json!("1")] {
        assert!(
            s.execute(
                "view.interact",
                &json!({"action": "key_influencers_select", "page": page, "visual": v, "index": bad}),
            )
            .is_err(),
            "{bad}"
        );
    }
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "clusteredColumnChart", "x": 0, "y": 520, "width": 300, "height": 100,
                "fields": [{"role": "Category", "field": "T[Region]"}, {"role": "Y", "field": "Sum(T[Score])"}]}),
    )
    .unwrap();
    let other = s.report.as_ref().unwrap().pages[0].visuals[1].name.clone();
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "key_influencers_select", "page": page, "visual": other, "index": 0}),
        )
        .is_err()
    );
}

#[test]
fn a_measure_is_read_per_row_of_a_table_with_a_key() {
    // no Expand by: Learn, "Interpret measures and aggregates as key influencers", evaluates the
    // measure at the level of the analysed column's table, which needs a unique identifier
    let explained = |target: &str, objects: Value, key: bool| {
        let mut s = session(target, &["T[Color]"], Some(objects));
        let page = s.report.as_ref().unwrap().pages[0].display_name.clone();
        let v = s.report.as_ref().unwrap().pages[0].visuals[0].name.clone();
        if key {
            s.execute("table.set", &json!({"name": "T", "key_column": "Id"}))
                .unwrap();
        }
        for (id, p) in [
            (
                "measure.add",
                json!({"table": "T", "name": "Web M", "expression": "IF(SELECTEDVALUE(T[Channel]) = \"Web\", 100, 0) + SUM(T[Age])"}),
            ),
            (
                "visual.bind",
                json!({"page": page, "visual": v, "role": "ExplainBy", "field": "[Web M]", "force": true}),
            ),
        ] {
            s.execute(id, &p).unwrap();
        }
        estimate(&mut s)["estimate"].clone()
    };
    let yes = json!([{"object": "keyDrivers", "property": "targetValue", "value": "Yes"}]);
    let without = explained("T[Churn]", yes.clone(), false);
    assert!(without["notes"].to_string().contains("key column"), "{without}");
    let e = explained("T[Churn]", yes, true);
    assert_eq!(e["status"], "ok", "{e}");
    assert_eq!(e["rows"], 1200, "{e}");
    let first = &e["influencers"][0];
    assert_eq!(first["field"], 2, "the measure is analysed: {e}");
    assert!(first["from"].as_f64().unwrap() >= 100.0, "{first}");
}

#[test]
fn counts_give_each_influencer_its_share_and_can_sort_them() {
    let on = |sort: &str| {
        json!([{"object": "keyDrivers", "property": "allowKeyDriversCounting", "value": true},
               {"object": "keyDrivers", "property": "countType", "value": "relative"},
               {"object": "keyDrivers", "property": "selectedSort", "value": sort}])
    };
    let mut s = session("Sum(T[Score])", &["T[Region]", "T[Age]"], None);
    let k = estimate(&mut s);
    assert_eq!((&k["counts"], &k["sort"]), (&json!(false), &json!("impact")));
    let mut s = session("Sum(T[Score])", &["T[Region]", "T[Age]"], Some(on("impact")));
    let impact = estimate(&mut s);
    assert_eq!(
        (&impact["counts"], &impact["count_type"]),
        (&json!(true), &json!("relative"))
    );
    let mut s = session("Sum(T[Score])", &["T[Region]", "T[Age]"], Some(on("count")));
    let count = estimate(&mut s);
    let list = |k: &Value| k["estimate"]["influencers"].as_array().unwrap().clone();
    for i in list(&impact) {
        // the share by hand: the influencer's rows over the 1,200 of the table
        let want = i["count"].as_f64().unwrap() / 1200.0;
        assert!((i["share"].as_f64().unwrap() - want).abs() < 1e-9, "{i}");
    }
    // North has the largest effect, Age every row
    assert_eq!(list(&impact)[0]["value"], "North");
    assert_eq!(list(&count)[0]["field"], 2, "{count}");
    let counts: Vec<f64> = list(&count)
        .iter()
        .map(|i| i["count"].as_f64().unwrap())
        .collect();
    assert!(counts.windows(2).all(|w| w[0] >= w[1]), "{counts:?}");
}

/// The reader sorts the influencers by their effect or by their rows, whatever the report says, in this view only.
#[test]
fn the_reader_sorts_the_influencers() {
    let counted = json!([{"object": "keyDrivers", "property": "allowKeyDriversCounting", "value": true},
                         {"object": "keyDrivers", "property": "selectedSort", "value": "count"}]);
    let mut s = session("Sum(T[Score])", &["T[Region]", "T[Age]"], Some(counted));
    let of = |k: &Value| -> Vec<Value> {
        let list = k["estimate"]["influencers"].as_array().unwrap();
        list.iter().map(|i| i["rank"].clone()).collect()
    };
    let by_count = estimate(&mut s);
    assert_eq!(by_count["sort"], "count");
    let page = s.report.as_ref().unwrap().pages[0].clone();
    let visual = page.visuals[0].name.clone();
    let act = |s: &mut Session, more: Value| {
        let mut p = json!({"page": page.name, "visual": visual});
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        s.execute("view.interact", &p)
    };
    act(&mut s, json!({"action": "key_influencers_select", "index": 1})).unwrap();
    act(&mut s, json!({"action": "key_influencers_sort", "by": "impact"})).unwrap();
    let by_impact = estimate(&mut s);
    let ranks = of(&by_impact);
    assert_eq!(by_impact["sort"], "impact");
    assert!(
        by_impact["selected"].is_null(),
        "another influencer has that place"
    );
    assert!(ranks.is_sorted_by_key(|r| r.as_u64()), "{ranks:?}");
    assert_ne!(ranks, of(&by_count));
    act(&mut s, json!({"action": "key_influencers_sort", "by": null})).unwrap();
    assert_eq!(of(&estimate(&mut s)), of(&by_count));
    assert!(act(&mut s, json!({"action": "key_influencers_sort", "by": "name"})).is_err());
}

/// An estimate made without a filter that could not be read says so, as the figures of any visual do.
#[test]
fn an_estimate_without_one_of_its_filters_says_so() {
    let mut s = session("Sum(T[Score])", &["T[Region]"], None);
    assert!(estimate(&mut s)["estimate"]["filters_ignored"].is_null());
    let filter = json!({"Version": 2, "From": [], "Where": [{"Condition": {"NotYetKnown": {}}}]});
    if let Some(p) = s.report.as_mut().and_then(|r| r.pages.first_mut()) {
        p.filter_config = Some(json!({"filters": [{"name": "f", "type": "Advanced", "filter": filter}]}));
    }
    s.revision += 1;
    let e = estimate(&mut s)["estimate"].clone();
    assert_eq!(
        (&e["status"], &e["filters_ignored"]),
        (&json!("ok"), &json!(true)),
        "{e}"
    );
    assert!(
        e["filters_ignored_reason"]
            .as_str()
            .is_some_and(|w| w.contains("NotYetKnown")),
        "{e}"
    );
    let ask = json!({"system_fonts": false, "key_influencers": "estimate"});
    let r = s.execute("report.render", &ask).unwrap();
    assert_eq!(r["visuals_filters_ignored"], 1, "{r}");
}

/// An amount different on each of 30,000 rows is analysed as an age is, and so is a measure read on as many; the
/// segments are made of the other fields.
#[test]
fn a_number_different_on_each_row_is_analysed() {
    let mut s = Session::new();
    let mut run = |id: &str, p: Value| s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    run("model.new", json!({"name": "Ki"}));
    let m = "#table(type table [Id = Int64.Type, Region = text, Amount = number, Score = number], \
             List.Transform(List.Numbers(0, 30000), each {_, if Number.Mod(_, 3) = 0 then \"North\" else \"South\", \
             _ + _ / 7, 0.01 * (_ + _ / 7) + Number.Mod(_ * 7919, 101) / 10 + (if Number.Mod(_, 3) = 0 then 50 else 0)}))";
    run("table.import", json!({"name": "T", "m": m}));
    run("column.set", json!({"table": "T", "name": "Id", "is_key": true}));
    run(
        "measure.add",
        json!({"table": "T", "name": "Twice", "expression": "2 * SUM(T[Amount])"}),
    );
    run("report.new", json!({}));
    let fields = json!([{"role": "Target", "field": "T[Score]"}, {"role": "ExplainBy", "field": "T[Region]"},
        {"role": "ExplainBy", "field": "T[Amount]"}, {"role": "ExplainBy", "field": "[Twice]"}]);
    run(
        "visual.add",
        json!({"page": "Page 1", "visual_type": "keyDriversVisual", "x": 0, "y": 0, "width": 900, "height": 500,
            "fields": fields, "force": true}),
    );
    let k = estimate(&mut s);
    let e = &k["estimate"];
    assert_eq!(e["status"], "ok", "{e}");
    assert!(e["notes"].is_null(), "nothing is left out: {}", e["notes"]);
    assert_eq!(e["rows"], 30_000);
    let up = |field: u64| {
        let mut all = e["influencers"].as_array().unwrap().iter();
        all.find(|i| i["field"] == field && i["kind"] == "up")
            .unwrap_or_else(|| panic!("{field}: {e}"))
    };
    // (a hundredth of the amount, and half of that of its double)
    for (field, slope) in [(2, 0.01), (3, 0.005)] {
        let i = up(field);
        let got = i["effect"].as_f64().unwrap() / i["step"].as_f64().unwrap();
        assert!((got - slope).abs() < slope / 20.0, "{field}: {got}");
    }
    assert_eq!(e["segment_fields"], json!([1]), "{e}");
}
