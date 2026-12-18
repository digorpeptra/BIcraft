//! Include and Exclude against the cards Power BI Desktop saved for our synthetic report
//! (tests/desktop/include_exclude.json, docs/formats/pbir.md "Include and Exclude", G166).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use bicraft_engine::Session;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../desktop/include_exclude.json")).unwrap()
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The corpus's model and its four visuals on page Main: visual key → BIcraft's visual name.
fn session(doc: &Value) -> (Session, BTreeMap<String, String>) {
    let m = &doc["model"];
    let rows: Vec<String> = m["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| {
            format!(
                "{{\"{}\", \"{}\", {}}}",
                r[0].as_str().unwrap(),
                r[1].as_str().unwrap(),
                r[2]
            )
        })
        .collect();
    let expr = format!(
        "#table({{\"Category\", \"Product\", \"Amount\"}}, {{{}}})",
        rows.join(", ")
    );
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "IncExc"}));
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": expr}}),
    );
    for (c, t) in [("Category", "string"), ("Product", "string"), ("Amount", "int64")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": c, "data_type": t}),
        );
    }
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": m["measure"]["name"], "expression": m["measure"]["expression"]}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    let mut names = BTreeMap::new();
    for (key, v) in doc["visuals"].as_object().unwrap() {
        let fields: Vec<Value> = v["fields"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| json!({"role": f[0], "field": f[1]}))
            .collect();
        let r = run(
            &mut s,
            "visual.add",
            json!({"page": "Main", "visual_type": v["type"], "x": 0, "y": 0, "width": 400,
                   "height": 300, "fields": fields}),
        );
        names.insert(key.clone(), r["visual"].as_str().unwrap().to_string());
    }
    (s, names)
}

/// A corpus point (`{field: value}`) as `{c, v}` entries: `c` is the field's place in the
/// visual's bindings.
fn point(doc: &Value, visual: &str, pt: &Value) -> Value {
    let fields = doc["visuals"][visual]["fields"].as_array().unwrap();
    Value::Array(
        pt.as_object()
            .unwrap()
            .iter()
            .map(|(f, v)| {
                let c = fields.iter().position(|b| b[1] == f.as_str()).unwrap();
                json!({"c": c, "v": v})
            })
            .collect(),
    )
}

fn visual<'a>(s: &'a Session, name: &str) -> &'a bicraft_report::Visual {
    s.report
        .as_ref()
        .unwrap()
        .pages
        .iter()
        .flat_map(|p| p.visuals.iter())
        .find(|v| v.name == name)
        .unwrap()
}

/// The visual's Include and Exclude cards, as written.
fn point_cards(s: &Session, name: &str) -> Vec<Value> {
    visual(s, name)
        .filter_config
        .as_ref()
        .and_then(|c| c["filters"].as_array())
        .map(|l| {
            l.iter()
                .filter(|c| c["type"] == "Include" || c["type"] == "Exclude")
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Each step of the corpus played with `visual.include` / `visual.exclude` writes the visual's
/// Include and Exclude cards exactly as Desktop saved them: the condition's shape, a second
/// exclusion joining the Exclude card (as further rows of its `In`, or `Or` with points of other
/// fields), an inclusion rewriting the Include card, the other type's card kept, and a card
/// keeping its name from step to step as Desktop's did.
#[test]
fn include_and_exclude_write_the_cards_desktop_wrote() {
    let doc = corpus();
    let (mut s, names) = session(&doc);
    // Desktop's card names → BIcraft's (names are random; only their persistence is compared)
    let mut same: BTreeMap<String, String> = BTreeMap::new();
    for (i, step) in doc["steps"].as_array().unwrap().iter().enumerate() {
        let key = step["visual"].as_str().unwrap();
        let v = &names[key];
        let points: Vec<Value> = step["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| point(&doc, key, p))
            .collect();
        let id = format!("visual.{}", step["action"].as_str().unwrap());
        run(
            &mut s,
            &id,
            json!({"page": "Main", "visual": v, "points": points}),
        );
        let ours = point_cards(&s, v);
        let theirs = step["cards"].as_array().unwrap();
        assert_eq!(ours.len(), theirs.len(), "step {i} ({}): {ours:#?}", step["note"]);
        for (o, t) in ours.iter().zip(theirs) {
            let (on, tn) = (o["name"].as_str().unwrap(), t["name"].as_str().unwrap());
            let known = same.entry(tn.to_string()).or_insert_with(|| on.to_string());
            assert_eq!(known, on, "step {i}: Desktop kept card {tn}, BIcraft renamed it");
            let mut o = o.clone();
            o["name"] = json!(tn);
            assert_eq!(&o, t, "step {i} ({})", step["note"]);
        }
    }
}

/// Visual `name` in the session's snapshot.
fn snap_visual(s: &Session, name: &str) -> Value {
    s.snapshot()["report"]["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|p| p["visuals"].as_array().unwrap().iter())
        .find(|v| v["name"] == name)
        .unwrap()
        .clone()
}

/// The grouping values of the points a visual's data holds (a point with a blank measure is not
/// drawn), sorted.
fn shown(s: &Session, name: &str, grouping: usize) -> Vec<Vec<Value>> {
    let v = snap_visual(s, name);
    assert_eq!(v["data"]["status"], "ok", "{}", v["data"]);
    let mut out: Vec<Vec<Value>> = v["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r.as_array().unwrap().last().is_some_and(|m| !m.is_null()))
        .map(|r| r.as_array().unwrap()[..grouping].to_vec())
        .collect();
    out.sort_by_key(|r| format!("{r:?}"));
    out.dedup();
    out
}

/// The cards Desktop saved, put on a visual as a file read from Desktop holds them, read back:
/// the snapshot lists each as an `include` or `exclude` card with its points in Desktop's order,
/// and the preview keeps the very points Desktop drew.
#[test]
fn cards_desktop_saved_read_back_and_filter_the_points_it_showed() {
    let doc = corpus();
    let (mut s, names) = session(&doc);
    for (i, step) in doc["steps"].as_array().unwrap().iter().enumerate() {
        let key = step["visual"].as_str().unwrap();
        let v = names[key].clone();
        let cards = step["cards"].clone();
        if let Some(r) = s.report.as_mut() {
            let vis = r
                .pages
                .iter_mut()
                .flat_map(|p| p.visuals.iter_mut())
                .find(|x| x.name == v)
                .unwrap();
            vis.filter_config = Some(json!({ "filters": cards }));
        }
        s.revision += 1;
        let grouping = step["grouping"].as_array().unwrap().len();
        let mut want: Vec<Vec<Value>> = step["shown"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r.as_array().unwrap().clone())
            .collect();
        want.sort_by_key(|r| format!("{r:?}"));
        assert_eq!(shown(&s, &v, grouping), want, "step {i} ({})", step["note"]);
        // the snapshot's cards: Desktop's types, each point as {field, value}
        let listed = snap_visual(&s, &v)["filters"].clone();
        let listed = listed.as_array().unwrap();
        assert_eq!(listed.len(), step["cards"].as_array().unwrap().len(), "step {i}");
        for (c, d) in listed.iter().zip(step["cards"].as_array().unwrap()) {
            let ty = d["type"].as_str().unwrap().to_lowercase();
            assert_eq!(c["type"], json!(ty), "step {i}: {c}");
            assert_eq!(c["kind"], "points", "step {i}: {c}");
            let pts = c["condition"]["points"].as_array().unwrap();
            assert!(!pts.is_empty(), "step {i}: {c}");
            for p in pts {
                for e in p.as_array().unwrap() {
                    let f = e["field"].as_str().unwrap();
                    assert!(f == "Sales[Category]" || f == "Sales[Product]", "{c}");
                }
            }
        }
    }
    // the matrix after step 14: five points removed, in the order they were excluded, of one
    // field (the row header) or two; then the two included
    let mtx = &names["mtx"];
    let cards = snap_visual(&s, mtx)["filters"].clone();
    let text = |c: &Value| -> Vec<String> {
        c["condition"]["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| {
                p.as_array()
                    .unwrap()
                    .iter()
                    .map(|e| e["value"].as_str().unwrap().to_string())
                    .collect::<Vec<_>>()
                    .join("+")
            })
            .collect()
    };
    assert_eq!(
        text(&cards[0]),
        ["Toys+Gamma", "Gear", "Books+Alpha", "Books+Beta", "Toys+Alpha"]
    );
    assert_eq!(text(&cards[1]), ["Toys+Alpha", "Books+Gamma"]);
}

/// A card without a field (Include, Exclude) is reached by its name: its lock and eye, and its
/// removal, as the Filters pane's buttons do it.
#[test]
fn a_card_is_locked_hidden_and_removed_by_its_name() {
    let doc = corpus();
    let (mut s, names) = session(&doc);
    let v = names["col"].clone();
    let pt = json!([{"c": 0, "v": "Books"}]);
    run(
        &mut s,
        "visual.exclude",
        json!({"page": "Main", "visual": v, "point": pt}),
    );
    let name = point_cards(&s, &v)[0]["name"].as_str().unwrap().to_string();
    run(
        &mut s,
        "visual.filter",
        json!({"page": "Main", "visual": v, "card": name, "locked": true, "hidden": true}),
    );
    let c = &point_cards(&s, &v)[0];
    assert_eq!(
        (&c["isLockedInViewMode"], &c["isHiddenInViewMode"]),
        (&json!(true), &json!(true))
    );
    // a condition is set on a field, not on a card's name
    assert!(
        s.execute(
            "visual.filter",
            &json!({"page": "Main", "visual": v, "card": name, "in": ["Toys"]})
        )
        .is_err()
    );
    run(
        &mut s,
        "visual.clear_filters",
        json!({"page": "Main", "visual": v, "card": name}),
    );
    assert!(point_cards(&s, &v).is_empty());
    let e = s
        .execute(
            "visual.clear_filters",
            &json!({"page": "Main", "visual": v, "card": name}),
        )
        .unwrap_err();
    assert!(e.contains(&name), "{e}");
}
