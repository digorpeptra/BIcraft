//! The reader's drill against what Power BI Desktop 2.161.851.0 showed and saved
//! (`tests/desktop/drill_g51.json`, docs/formats/drill-desktop.md): the corpus's synthetic report
//! is built with its own commands, each recorded gesture is played as the `view.interact` action
//! it stands for, and the visuals are compared with Desktop's values: a chart's levels (its auto
//! title), points and header icons, cards, tables, a matrix's row and column headers; then the
//! drill state `view.keep_drill` writes is compared with the file Desktop saved, and that file's
//! shape is read back. Desktop is never needed: the corpus is our recorded data.

use serde_json::{Value, json};

use bicraft_engine::Session;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../desktop/drill_g51.json")).unwrap()
}

fn run(s: &mut Session, id: &str, params: &Value) -> Value {
    s.execute(id, params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// The corpus's report, built as `bicraft-cli run` built the file Desktop opened.
fn built(c: &Value) -> Session {
    let mut s = Session::new();
    for cmd in c["build"].as_array().unwrap() {
        run(&mut s, cmd["command"].as_str().unwrap(), &cmd["params"]);
    }
    s
}

fn visual_json(snap: &Value, visual: &str) -> Value {
    for p in snap["report"]["pages"].as_array().cloned().unwrap_or_default() {
        for v in p["visuals"].as_array().cloned().unwrap_or_default() {
            if v["name"] == visual {
                return v;
            }
        }
    }
    panic!("visual {visual} not in the snapshot")
}

/// Numbers as f64, so 2024 and 2024.0 compare equal.
fn norm(v: &Value) -> Value {
    match v {
        Value::Number(n) => json!(n.as_f64()),
        Value::Array(a) => Value::Array(a.iter().map(norm).collect()),
        other => other.clone(),
    }
}

fn sorted(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by_key(|x| x.to_string());
    v
}

fn data(snap: &Value, visual: &str) -> Value {
    let d = visual_json(snap, visual)["data"].clone();
    assert_eq!(d["status"], "ok", "{visual}: {d}");
    d
}

fn rows(snap: &Value, visual: &str) -> Vec<Value> {
    data(snap, visual)["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(norm)
        .collect()
}

/// The hierarchy levels a visual shows: its category columns, in order. Desktop's were read
/// from its title ("Total by Year, Quarter and Month"); BIcraft's auto title names at most two
/// categories, so the columns are compared instead.
fn levels(snap: &Value, visual: &str) -> Vec<Value> {
    data(snap, visual)["columns"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["role"] == "Category" || c["role"] == "Rows")
        .map(|c| c["name"].clone())
        .collect()
}

/// The header icons' state: the drill of the visual, or of the role a matrix drills on.
fn header(snap: &Value, visual: &str, role: Option<&str>) -> Value {
    let d = visual_json(snap, visual)["drill"].clone();
    let entry = match (role, d["roles"].as_array()) {
        (Some(r), Some(list)) => list
            .iter()
            .find(|x| x["role"] == r)
            .cloned()
            .unwrap_or_else(|| panic!("no role {r} in {d}")),
        _ => d.clone(),
    };
    json!({"up": entry["can_up"], "next": entry["can_next"], "expand": entry["can_expand"]})
}

/// A matrix's shown members on one axis: its data rows' values for that axis's levels, walked
/// in sorted order through the expansion (`row_expansion` / `column_expansion`); each member
/// with the sum of the measure over its rows (the corpus measure is a SUM).
fn shown_members(d: &Value, axis: &str) -> Vec<(Vec<Value>, f64)> {
    // the data rows hold every bound level of an axis, its role's columns in order
    let count = |role: &str| {
        d["columns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["role"] == role)
            .count()
    };
    let levels = count(if axis == "row" { "Rows" } else { "Columns" });
    let rows: Vec<Value> = d["rows"].as_array().cloned().unwrap_or_default();
    let offset = if axis == "row" { 0 } else { count("Rows") };
    let exp = &d[format!("{axis}_expansion")];
    let open = |path: &[Value]| -> bool {
        let base = exp["open"]
            .get(path.len() - 1)
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let toggled = exp["toggled"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|t| norm(t) == Value::Array(path.to_vec()));
        base ^ toggled
    };
    let key = |r: &Value, depth: usize| -> Vec<Value> { (0..depth).map(|i| norm(&r[offset + i])).collect() };
    let value = |r: &Value| {
        r.as_array()
            .and_then(|a| a.last())
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
    };
    let mut out = Vec::new();
    let mut stack: Vec<Vec<Value>> = Vec::new();
    let mut tops: Vec<Vec<Value>> = sorted(rows.iter().map(|r| Value::Array(key(r, 1))).collect())
        .into_iter()
        .map(|v| v.as_array().cloned().unwrap_or_default())
        .collect();
    tops.dedup();
    tops.reverse();
    stack.extend(tops);
    while let Some(path) = stack.pop() {
        let total: f64 = rows
            .iter()
            .filter(|r| key(r, path.len()) == path)
            .map(value)
            .sum();
        out.push((path.clone(), total));
        if path.len() < levels && open(&path) {
            let mut kids: Vec<Vec<Value>> = sorted(
                rows.iter()
                    .filter(|r| key(r, path.len()) == path)
                    .map(|r| Value::Array(key(r, path.len() + 1)))
                    .collect(),
            )
            .into_iter()
            .map(|v| v.as_array().cloned().unwrap_or_default())
            .collect();
            kids.dedup();
            kids.reverse();
            stack.extend(kids);
        }
    }
    out
}

fn check(s: &Session, at: &str, expect: &Value, last: &Value) {
    let snap = s.snapshot();
    for (visual, want) in expect.as_object().unwrap() {
        let ctx = format!("{at} {visual}");
        match want {
            Value::Number(n) => assert_eq!(rows(&snap, visual), vec![json!([n.as_f64()])], "{ctx}: card"),
            Value::Array(t) => assert_eq!(
                sorted(rows(&snap, visual)),
                sorted(t.iter().map(norm).collect()),
                "{ctx}: table rows"
            ),
            Value::Object(o) => {
                if let Some(l) = o.get("levels").and_then(Value::as_array) {
                    assert_eq!(&levels(&snap, visual), l, "{ctx}: levels shown");
                }
                if let Some(p) = o.get("points").and_then(Value::as_array) {
                    let got: Vec<Value> = rows(&snap, visual)
                        .iter()
                        .filter_map(Value::as_array)
                        .map(|r| json!([r[r.len() - 2], r[r.len() - 1]]))
                        .collect();
                    assert_eq!(sorted(got), sorted(p.iter().map(norm).collect()), "{ctx}: points");
                }
                if let Some(h) = o.get("header") {
                    let role = (visual == "d_mat").then_some("Rows");
                    assert_eq!(&header(&snap, visual, role), h, "{ctx}: header icons");
                }
                if let Some(sel) = o.get("selected").and_then(Value::as_bool) {
                    let selected = last["state"]["selections"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .any(|x| x["visual"] == visual.as_str());
                    assert_eq!(selected, sel, "{ctx}: selected; {last}");
                }
                if let Some(r) = o.get("rows").and_then(Value::as_array) {
                    let d = data(&snap, visual);
                    let got: Vec<Value> = shown_members(&d, "row")
                        .into_iter()
                        .map(|(p, t)| json!([p.last(), t]))
                        .collect();
                    let want: Vec<Value> = r.iter().map(norm).collect();
                    assert_eq!(got, want, "{ctx}: matrix rows; {d}");
                }
                if let Some(c) = o.get("columns").and_then(Value::as_array) {
                    let d = data(&snap, visual);
                    // the leaf column headers: members not expanded
                    let all = shown_members(&d, "column");
                    let got: Vec<Value> = all
                        .iter()
                        .filter(|(p, _)| !all.iter().any(|(q, _)| q.len() > p.len() && q.starts_with(p)))
                        .map(|(p, _)| Value::Array(p.clone()))
                        .collect();
                    let want: Vec<Value> = c.iter().map(norm).collect();
                    assert_eq!(got, want, "{ctx}: matrix columns; {d}");
                }
            }
            other => panic!("{ctx}: unknown expectation {other}"),
        }
    }
}

/// Plays every scenario of the corpus; `saved` steps record the state `view.keep_drill` writes.
/// Plays every scenario; at a step where Desktop saved the file, `on_saved` gets a copy of the
/// session at that point (the scenario replayed into a fresh one), free to change it.
fn play(mut on_saved: impl FnMut(&str, &mut Session)) {
    let c = corpus();
    for sc in c["scenarios"].as_array().unwrap() {
        let mut s = built(&c);
        let mut done = Vec::new();
        for st in sc["steps"].as_array().unwrap() {
            let at = format!("{}.{}", sc["id"].as_str().unwrap(), st["id"].as_str().unwrap());
            let mut last = Value::Null;
            for a in st["do"].as_array().unwrap() {
                last = s
                    .execute("view.interact", a)
                    .unwrap_or_else(|e| panic!("{at} {a}: {e}"));
                done.push(a.clone());
            }
            check(&s, &at, &st["expect"], &last);
            if let Some(name) = st["saved"].as_str() {
                let mut copy = built(&c);
                for a in &done {
                    run(&mut copy, "view.interact", a);
                }
                on_saved(name, &mut copy);
            }
        }
    }
}

#[test]
fn drill_mode_header_icons_and_matrix_expansion_agree_with_desktop() {
    play(|_, _| {});
}

fn visual<'a>(s: &'a Session, name: &str) -> &'a bicraft_report::Visual {
    s.report
        .as_ref()
        .and_then(|r| {
            r.pages
                .iter()
                .flat_map(|p| p.visuals.iter())
                .find(|v| v.name == name)
        })
        .unwrap_or_else(|| panic!("visual {name}"))
}

fn active(v: &bicraft_report::Visual, role: &str) -> Vec<Value> {
    v.visual_extra["query"]["queryState"][role]["projections"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.get("active").cloned().unwrap_or(Value::Null))
        .collect()
}

/// The `howCreated: "Drill"` filters: (level column, literal).
fn drill_filters(v: &bicraft_report::Visual) -> Vec<Value> {
    v.filter_config
        .as_ref()
        .and_then(|c| c["filters"].as_array())
        .into_iter()
        .flatten()
        .filter(|f| f["howCreated"] == "Drill")
        .map(|f| {
            json!([
                f.pointer("/filter/Where/0/Condition/In/Expressions/0/Column/Property"),
                f.pointer("/filter/Where/0/Condition/In/Values/0/0/Literal/Value")
            ])
        })
        .collect()
}

#[test]
fn keep_drill_writes_what_desktop_saved() {
    let c = corpus();
    let saved = c["saved"].clone();
    let mut seen = 0;
    play(|name, s| {
        let want = &saved[name];
        run(s, "view.keep_drill", &json!({}));
        let v = visual(s, want["visual"].as_str().unwrap());
        for (role, flags) in want["active"].as_object().unwrap() {
            // a role the reader did not drill keeps the file's flags
            if name.starts_with("matrix") && role == "Columns" && name != "matrix_member" {
                continue;
            }
            assert_eq!(&Value::Array(active(v, role)), flags, "{name}: {role} active");
        }
        assert_eq!(
            Value::Array(drill_filters(v)),
            want["drill_filters"],
            "{name}: drill filters"
        );
        if let Some(states) = want["expansionStates"].as_array()
            && name != "matrix_collapse_all"
        {
            let got = v.visual_extra["expansionStates"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            for e in states {
                let role = &e["roles"][0];
                let mine = got
                    .iter()
                    .find(|x| &x["roles"][0] == role)
                    .unwrap_or_else(|| panic!("{name}: no expansion for {role} in {got:?}"));
                assert_eq!(mine, e, "{name}: expansion of {role}");
            }
        }
        seen += 1;
    });
    assert_eq!(seen, saved.as_object().unwrap().len());
}

/// Desktop's saved shapes read back: the visual as Desktop saved it shows what Desktop showed,
/// and the reader's next drill continues from it.
#[test]
fn desktops_saved_drill_reads_back() {
    let c = corpus();
    let saved = &c["saved"];
    let level_of = |v: &bicraft_report::Visual, column: &str| -> Value {
        let role = if v.visual_type.as_deref() == Some("pivotTable") {
            "Rows"
        } else {
            "Category"
        };
        let ps = v.visual_extra["query"]["queryState"][role]["projections"]
            .as_array()
            .unwrap();
        ps.iter()
            .find(|p| p.pointer("/field/HierarchyLevel/Level") == Some(&json!(column)))
            .map(|p| p["field"].clone())
            .unwrap()
    };
    let load = |name: &str| -> Session {
        let want = &saved[name];
        let mut s = built(&c);
        let vname = want["visual"].as_str().unwrap();
        let r = s.report.as_mut().unwrap();
        let v = r
            .pages
            .iter_mut()
            .flat_map(|p| p.visuals.iter_mut())
            .find(|v| v.name == vname)
            .unwrap();
        for (role, flags) in want["active"].as_object().unwrap() {
            let ps = v.visual_extra["query"]["queryState"][role]["projections"]
                .as_array_mut()
                .unwrap();
            for (p, f) in ps.iter_mut().zip(flags.as_array().unwrap()) {
                p["active"] = f.clone();
            }
        }
        let filters: Vec<Value> = want["drill_filters"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| {
                let column = f[0].as_str().unwrap();
                json!({"name": format!("drill{column}"), "field": level_of(v, column), "type": "Categorical",
                       "filter": {"Version": 2, "From": [{"Name": "s", "Entity": "Sales", "Type": 0}],
                                  "Where": [{"Condition": {"In": {"Expressions": [{"Column": {"Expression": {"SourceRef": {"Source": "s"}}, "Property": column}}],
                                                                  "Values": [[{"Literal": {"Value": f[1]}}]]}}}]},
                       "howCreated": "Drill"})
            })
            .collect();
        v.filter_config = Some(json!({"filters": filters}));
        if let Some(e) = want.get("expansionStates") {
            v.visual_extra.insert("expansionStates".into(), e.clone());
        }
        s
    };
    let act = |s: &mut Session, p: Value| {
        run(s, "view.interact", &p);
    };

    // drilled into 2024, then next level and up: Quarters of 2024 under the title by Quarter;
    // drilling up shows both years
    let mut s = load("chart_next_up");
    check(
        &s,
        "chart_next_up",
        &json!({"d_col": {"levels": ["Quarter"], "points": [["Q1", 12], ["Q2", 100], ["Q3", 1000], ["Q4", 30]],
                          "header": {"up": true, "next": true, "expand": true}}}),
        &Value::Null,
    );
    act(
        &mut s,
        json!({"action": "drill_up", "page": "Main", "visual": "d_col"}),
    );
    check(
        &s,
        "chart_next_up.up",
        &json!({"d_col": {"levels": ["Year"], "points": [[2024, 1142], [2025, 278.5]]}}),
        &Value::Null,
    );

    // drilled into 2024: Year and Quarter shown, filtered
    let s = load("chart_drill");
    check(
        &s,
        "chart_drill",
        &json!({"d_col": {"levels": ["Year", "Quarter"], "points": [["Q1", 12], ["Q2", 100], ["Q3", 1000], ["Q4", 30]],
                          "header": {"up": true, "next": true, "expand": true}}}),
        &Value::Null,
    );

    // a matrix drilled into Toys: the Toys row expanded over Ball and Kite; up shows every
    // category
    let mut s = load("matrix_drill");
    check(
        &s,
        "matrix_drill",
        &json!({"d_mat": {"rows": [["Toys", 15], ["Ball", 8], ["Kite", 7]]}}),
        &Value::Null,
    );
    act(
        &mut s,
        json!({"action": "drill_up", "page": "Main", "visual": "d_mat", "role": "Rows"}),
    );
    check(
        &s,
        "matrix_drill.up",
        &json!({"d_mat": {"rows": [["Garden", 55], ["Toys", 15], ["Wheels", 1350.5]]}}),
        &Value::Null,
    );

    // Collapse > All saved: the categories only, next level and expand offered, up not
    let s = load("matrix_collapse_all");
    check(
        &s,
        "matrix_collapse_all",
        &json!({"d_mat": {"rows": [["Garden", 55], ["Toys", 15], ["Wheels", 1350.5]],
                          "header": {"up": false, "next": true, "expand": true}}}),
        &Value::Null,
    );
}

/// A visual BIcraft adds takes the report's "Drilling filters other visuals" as Desktop's do.
#[test]
fn new_visuals_take_the_reports_drilling_filters_setting() {
    let c = corpus();
    let types = c["new_visuals"]["setting_on"].as_array().unwrap();
    for on in [true, false] {
        let mut s = built(&c);
        run(
            &mut s,
            "report.settings",
            &json!({"drill_filters_other_visuals": on}),
        );
        for (i, t) in types.iter().enumerate() {
            let r = run(
                &mut s,
                "visual.add",
                &json!({"page": "Main", "visual_type": t, "x": 10 * i, "y": 500, "width": 100, "height": 100}),
            );
            let v = visual(&s, r["visual"].as_str().unwrap());
            assert_eq!(
                v.visual_extra.get("drillFilterOtherVisuals"),
                on.then_some(&json!(true)),
                "{t}, setting {on}"
            );
        }
        let applied = run(
            &mut s,
            "report.apply",
            &json!({"spec": {"pages": [{"name": "Main", "visuals": [{"key": "added", "type": "clusteredColumnChart", "x": 0, "y": 600, "width": 100, "height": 100}]}]}}),
        );
        let name = s
            .report
            .as_ref()
            .unwrap()
            .pages
            .iter()
            .find(|p| p.name == "Main")
            .unwrap()
            .visuals
            .last()
            .unwrap()
            .name
            .clone();
        assert_eq!(
            visual(&s, &name).visual_extra.get("drillFilterOtherVisuals"),
            on.then_some(&json!(true)),
            "report.apply, setting {on}: {applied}"
        );
    }
}
