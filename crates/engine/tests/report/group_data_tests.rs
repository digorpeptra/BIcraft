//! Group data, and Include and Exclude on numbers, dates, true/false values, points of two tables
//! and of groups, against what Power BI Desktop saved for our synthetic report
//! (tests/desktop/group_data.json; docs/formats/groups.md "Group data", docs/formats/pbir.md
//! "Include and Exclude"; G75, G166).

use std::collections::BTreeMap;

use serde_json::{Value, json};

use bicraft_engine::Session;
use bicraft_report::FieldRef;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../desktop/group_data.json")).unwrap()
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// An M literal of a corpus cell of a column of type `ty`.
fn m_literal(v: &Value, ty: &str) -> String {
    match (ty, v) {
        ("dateTime", Value::String(d)) => {
            let p: Vec<&str> = d.split('-').collect();
            format!("#datetime({}, {}, {}, 0, 0, 0)", p[0], p[1], p[2])
        }
        (_, Value::String(t)) => format!("\"{t}\""),
        (_, other) => other.to_string(),
    }
}

/// The corpus's model (two tables, one relationship, one measure) and a report with page Main.
fn session(doc: &Value) -> Session {
    let m = &doc["model"];
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Groups"}));
    for (name, t) in m["tables"].as_object().unwrap() {
        let cols = t["columns"].as_array().unwrap();
        let names: Vec<String> = cols
            .iter()
            .map(|c| format!("\"{}\"", c[0].as_str().unwrap()))
            .collect();
        let rows: Vec<String> = t["rows"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                let cells: Vec<String> = r
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(cols)
                    .map(|(v, c)| m_literal(v, c[1].as_str().unwrap()))
                    .collect();
                format!("{{{}}}", cells.join(", "))
            })
            .collect();
        let expr = format!("#table({{{}}}, {{{}}})", names.join(", "), rows.join(", "));
        run(
            &mut s,
            "table.add",
            json!({"name": name, "partition": {"source_type": "m", "expression": expr}}),
        );
        for c in cols {
            run(
                &mut s,
                "column.add",
                json!({"table": name, "name": c[0], "data_type": c[1]}),
            );
        }
    }
    let r = &m["relationship"];
    run(&mut s, "relationship.add", json!({"from": r[0], "to": r[1]}));
    let ms = &m["measure"];
    run(
        &mut s,
        "measure.add",
        json!({"table": ms["table"], "name": ms["name"], "expression": ms["expression"]}),
    );
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    s
}

/// Adds the corpus visual `key` to page Main; returns BIcraft's name for it.
fn add_visual(s: &mut Session, doc: &Value, key: &str) -> String {
    let v = &doc["visuals"][key];
    let fields: Vec<Value> = v["fields"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| json!({"role": f[0], "field": f[1]}))
        .collect();
    let r = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": v["type"], "x": 0, "y": 0, "width": 400,
               "height": 300, "fields": fields}),
    );
    r["visual"].as_str().unwrap().to_string()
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

/// A binding's field as the corpus names it (`Table[Column]`; a `GroupRef` by its group column).
fn field_name(f: &FieldRef) -> Option<String> {
    match f {
        FieldRef::Column { table, column } => Some(format!("{table}[{column}]")),
        FieldRef::Other { raw } => {
            let g = raw.get("GroupRef")?;
            Some(format!(
                "{}[{}]",
                g.pointer("/Expression/SourceRef/Entity")?.as_str()?,
                g.get("Property")?.as_str()?
            ))
        }
        _ => None,
    }
}

/// A corpus point (`{field: value}`) as `{c, v}` entries: `c` is the field's place in the
/// visual's bindings.
fn point(s: &Session, name: &str, pt: &Value) -> Value {
    let v = visual(s, name);
    Value::Array(
        pt.as_object()
            .unwrap()
            .iter()
            .map(|(f, val)| {
                let c = v
                    .fields
                    .iter()
                    .position(|b| field_name(&b.field).as_deref() == Some(f.as_str()))
                    .unwrap_or_else(|| panic!("{f} is not in {name}: {:?}", v.fields));
                json!({"c": c, "v": val})
            })
            .collect(),
    )
}

fn no_space(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// The group column `name` as the corpus records it: its DAX, extended property and annotations.
fn column_state(s: &Session, table: &str, name: &str) -> Value {
    let t = s.model.as_ref().unwrap().table(table).unwrap();
    let c = t.columns.iter().find(|c| c.name == name).unwrap_or_else(|| {
        panic!(
            "no column {name}: {:?}",
            t.columns.iter().map(|c| &c.name).collect::<Vec<_>>()
        )
    });
    let ann = |n: &str| {
        c.annotations
            .iter()
            .find(|a| a.name == n)
            .map(|a| a.value.clone())
    };
    let meta = c.extra["extendedProperties"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["name"] == "GroupingMetadata")
        .unwrap()["value"]
        .clone();
    json!({
        "table": table,
        "expression": c.expression.clone().unwrap_or_default(),
        "GroupingMetadata": meta,
        "GroupingDesignState": serde_json::from_str::<Value>(&ann("GroupingDesignState").unwrap()).unwrap(),
        "SummarizationSetBy": ann("SummarizationSetBy"),
    })
}

/// The step's columns written as Desktop wrote them; `<dates>` is the name Desktop gave a group of
/// dates (a long date text), BIcraft's is `named`.
fn check_columns(s: &Session, step: &Value, named: Option<&str>) {
    let id = &step["id"];
    for (name, want) in step["columns"].as_object().unwrap() {
        let got = column_state(s, want["table"].as_str().unwrap(), name);
        let mut want = want.clone();
        if let Some(n) = named {
            let text = serde_json::to_string(&want).unwrap().replace("<dates>", n);
            want = serde_json::from_str(&text).unwrap();
        }
        assert_eq!(
            no_space(got["expression"].as_str().unwrap()),
            no_space(want["expression"].as_str().unwrap()),
            "step {id}: {name}'s DAX"
        );
        for k in ["GroupingMetadata", "GroupingDesignState", "SummarizationSetBy"] {
            assert_eq!(got[k], want[k], "step {id}: {name}'s {k}");
        }
    }
}

/// The visual's fields by role, as PBIR field JSON.
fn roles(s: &Session, name: &str) -> BTreeMap<String, Vec<Value>> {
    let mut out: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for b in &visual(s, name).fields {
        out.entry(b.role.clone())
            .or_default()
            .push(bicraft_report::query::field_json(&b.field));
    }
    out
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
/// drawn), sorted; dates as written in the corpus.
fn shown(s: &Session, name: &str, grouping: usize) -> Vec<Vec<Value>> {
    let v = snap_visual(s, name);
    assert_eq!(v["data"]["status"], "ok", "{}", v["data"]);
    let mut out: Vec<Vec<Value>> = v["data"]["rows"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r.as_array().unwrap().last().is_some_and(|m| !m.is_null()))
        .map(|r| {
            r.as_array().unwrap()[..grouping]
                .iter()
                .map(|x| match x.as_str() {
                    Some(t) if t.len() >= 10 && t.as_bytes().get(4) == Some(&b'-') => {
                        json!(format!("{}T00:00:00", &t[..10]))
                    }
                    _ => x.clone(),
                })
                .collect()
        })
        .collect();
    out.sort_by_key(|r| format!("{r:?}"));
    out.dedup();
    out
}

/// Every step of the recording played with BIcraft's commands, in Desktop's order, writes what
/// Desktop saved: Group data's group column (a new one named `… (groups)`, `… (groups) 2`, or the
/// group column the visual shows joined), its DAX, `GroupingMetadata`, design state and literals
/// of whole numbers, decimals and dates, the visual's `GroupRef` legend; Group data refused where
/// Desktop offers none (tables, matrices, points of two columns, a group shown as a plain column,
/// true/false); Include and Exclude cards over two tables, of every literal kind, of points
/// holding a group, an Include over other columns rewriting the Include card, and Ctrl+click on a
/// matrix's value after its row header selecting the value alone.
#[test]
fn group_data_include_and_exclude_write_what_desktop_wrote() {
    let doc = corpus();
    let mut s = session(&doc);
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for (key, v) in doc["visuals"].as_object().unwrap() {
        if v.get("added_before").is_none() {
            names.insert(key.clone(), add_visual(&mut s, &doc, key));
        }
    }
    let mut same: BTreeMap<String, String> = BTreeMap::new();
    for step in doc["steps"].as_array().unwrap() {
        let id = step["id"].as_str().unwrap();
        for (key, v) in doc["visuals"].as_object().unwrap() {
            if v["added_before"] == id {
                names.insert(key.clone(), add_visual(&mut s, &doc, key));
            }
        }
        let action = step["action"].as_str().unwrap();
        if action == "column.group" {
            run(&mut s, "column.group", step["params"].clone());
            check_columns(&s, step, None);
            continue;
        }
        let key = step["visual"].as_str().unwrap();
        let v = names[key].clone();
        if let Some(clicks) = step["clicks"].as_array() {
            for c in clicks {
                let pt = point(&s, &v, &c["point"]);
                run(
                    &mut s,
                    "view.interact",
                    json!({"action": "select", "page": "Main", "visual": v, "ctrl": c["ctrl"], "point": pt}),
                );
            }
        }
        let points: Vec<Value> = step["points"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| point(&s, &v, p))
            .collect();
        let mut params = json!({"page": "Main", "visual": v});
        if !points.is_empty() {
            params["points"] = json!(points);
        }
        if action == "group_points" {
            if step["offered"] == false {
                let (model, report) = (s.model.clone(), s.report.clone());
                let e = s.execute("visual.group_points", &params);
                assert!(
                    e.is_err(),
                    "step {id} ({}): Desktop offers no Group data: {e:?}",
                    step["note"]
                );
                assert_eq!((&s.model, &s.report), (&model, &report), "step {id}");
                continue;
            }
            let r = run(&mut s, "visual.group_points", params);
            check_columns(&s, step, r["group"].as_str());
            let want: BTreeMap<String, Vec<Value>> = serde_json::from_value(step["fields"].clone()).unwrap();
            assert_eq!(
                roles(&s, &v),
                want,
                "step {id} ({}): the visual's fields",
                step["note"]
            );
            continue;
        }
        run(&mut s, &format!("visual.{action}"), params);
        let ours = point_cards(&s, &v);
        let theirs = step["cards"].as_array().unwrap();
        assert_eq!(
            ours.len(),
            theirs.len(),
            "step {id} ({}): {ours:#?}",
            step["note"]
        );
        for (o, t) in ours.iter().zip(theirs) {
            let (on, tn) = (o["name"].as_str().unwrap(), t["name"].as_str().unwrap());
            let known = same.entry(tn.to_string()).or_insert_with(|| on.to_string());
            assert_eq!(known, on, "step {id}: Desktop kept card {tn}, BIcraft renamed it");
            let mut o = o.clone();
            o["name"] = json!(tn);
            assert_eq!(&o, t, "step {id} ({})", step["note"]);
        }
    }
}

/// The visuals and cards Desktop saved, read back: a `GroupRef` legend is read as its group
/// column (the snapshot lists it as that column, with the column it groups; the preview draws
/// the groups), and the cards keep the points Desktop drew.
#[test]
fn what_desktop_saved_reads_back() {
    let doc = corpus();
    let mut s = session(&doc);
    // the group columns Desktop made, written as column.group writes them
    for step in doc["steps"].as_array().unwrap() {
        if step["offered"] != true && step["action"] != "column.group" {
            continue;
        }
        for (name, c) in step["columns"].as_object().unwrap() {
            let state = &c["GroupingDesignState"];
            let column = state["GroupedColumns"][0]["Column"]["Property"].clone();
            let groups: Vec<Value> = state["GroupItems"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|i| i.get("Expression").is_some())
                .map(|i| {
                    let values: Vec<Value> = i["Expression"]["In"]["Values"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|r| {
                            let l = r[0]["Literal"]["Value"].as_str().unwrap();
                            if let Some(t) = l.strip_prefix('\'') {
                                json!(t.trim_end_matches('\''))
                            } else if let Some(d) = l.strip_prefix("datetime'") {
                                json!(&d[..10])
                            } else {
                                json!(l.trim_end_matches(['L', 'D']).parse::<f64>().unwrap())
                            }
                        })
                        .collect();
                    json!({"name": i["DisplayName"], "values": values})
                })
                .collect();
            run(
                &mut s,
                "column.group",
                json!({"table": c["table"], "column": column, "name": name, "kind": "list",
                       "groups": groups, "other": true, "replace": true}),
            );
        }
    }
    let mut names: BTreeMap<String, String> = BTreeMap::new();
    for key in doc["visuals"].as_object().unwrap().keys() {
        names.insert(key.clone(), add_visual(&mut s, &doc, key));
    }
    let mut checked = 0;
    for step in doc["steps"].as_array().unwrap() {
        let Some(key) = step["visual"].as_str() else {
            continue;
        };
        let Some(v) = names.get(key).cloned() else {
            continue;
        };
        // a visual's fields as Desktop saved them, Group data's `GroupRef` legend included
        if let Some(fields) = step["fields"].as_object() {
            let vis = s
                .report
                .as_mut()
                .unwrap()
                .pages
                .iter_mut()
                .flat_map(|p| p.visuals.iter_mut())
                .find(|x| x.name == v)
                .unwrap();
            vis.fields = fields
                .iter()
                .flat_map(|(role, list)| {
                    list.as_array()
                        .unwrap()
                        .iter()
                        .map(move |f| bicraft_report::FieldBinding {
                            role: role.clone(),
                            field: bicraft_report::query::field_ref(Some(f)),
                            ..Default::default()
                        })
                })
                .collect();
            vis.visual_extra.shift_remove("query");
            s.revision += 1;
            let snap = snap_visual(&s, &v);
            let series: Vec<&Value> = snap["fields"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|f| f["role"] == "Series")
                .collect();
            let group = &fields["Series"][0]["GroupRef"];
            assert_eq!(series.len(), 1, "step {}: {snap}", step["id"]);
            assert_eq!(series[0]["kind"], "column", "step {}", step["id"]);
            assert_eq!(series[0]["name"], group["Property"], "step {}", step["id"]);
            assert_eq!(
                series[0]["grouped"].as_array().unwrap().len(),
                1,
                "step {}",
                step["id"]
            );
            // the preview draws the group column's values in the legend: a group's name, not
            // the value it groups
            let rows = snap["data"]["rows"]
                .as_array()
                .unwrap_or_else(|| panic!("{}", snap["data"]));
            assert!(
                rows.iter().any(|r| r[1].is_string() && r[1] != r[0]),
                "step {}: the legend shows the groups: {rows:?}",
                step["id"]
            );
            checked += 1;
        }
        if let (Some(cards), Some(want)) = (step["cards"].as_array(), step["shown"].as_array()) {
            let vis = s
                .report
                .as_mut()
                .unwrap()
                .pages
                .iter_mut()
                .flat_map(|p| p.visuals.iter_mut())
                .find(|x| x.name == v)
                .unwrap();
            vis.filter_config = Some(json!({ "filters": cards }));
            s.revision += 1;
            let grouping = want[0].as_array().unwrap().len();
            let mut want: Vec<Vec<Value>> = want.iter().map(|r| r.as_array().unwrap().clone()).collect();
            want.sort_by_key(|r| format!("{r:?}"));
            assert_eq!(
                shown(&s, &v, grouping),
                want,
                "step {} ({})",
                step["id"],
                step["note"]
            );
            let listed = snap_visual(&s, &v)["filters"].clone();
            for c in listed.as_array().unwrap() {
                assert_eq!(c["kind"], "points", "step {}: {c}", step["id"]);
                assert!(!c["condition"]["points"].as_array().unwrap().is_empty(), "{c}");
            }
            checked += 1;
        }
    }
    assert!(checked >= 8, "{checked}");
}
