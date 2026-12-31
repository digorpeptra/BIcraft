//! The reader's selections against what Power BI Desktop 2.161.851.0 showed and saved
//! (`tests/desktop/interactions_g29.json`, docs/dev/interaction-oracle.md "Selections over several
//! tables"): the corpus's synthetic report is built with its own commands, each recorded click is
//! played as the `view.interact` action it stands for and the visuals are compared with
//! Desktop's values (cards, filtered tables, highlighted charts); a bookmark captured after a
//! selection is compared with the `highlight` Desktop wrote, and group members' positions with
//! where Desktop drew and saved them (G188). Desktop is never needed: the corpus is our recorded
//! data.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use bicraft_engine::Session;

use crate::tempdir::TempDir;

fn corpus() -> Value {
    serde_json::from_str(include_str!("../desktop/interactions_g29.json")).unwrap()
}

fn run(s: &mut Session, id: &str, params: &Value) -> Value {
    s.execute(id, params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// `@<display name>` in a command's params: the group `visual.group` made with that name.
fn resolve(params: &Value, groups: &BTreeMap<String, String>) -> Value {
    match params {
        Value::String(t) => match t.strip_prefix('@').and_then(|n| groups.get(n)) {
            Some(g) => json!(g),
            None => params.clone(),
        },
        Value::Array(a) => Value::Array(a.iter().map(|x| resolve(x, groups)).collect()),
        Value::Object(o) => Value::Object(o.iter().map(|(k, v)| (k.clone(), resolve(v, groups))).collect()),
        other => other.clone(),
    }
}

/// The corpus's report, built as `bicraft-cli run` built the files Desktop opened; with the
/// groups' names by display name.
fn built(c: &Value) -> (Session, BTreeMap<String, String>) {
    let mut s = Session::new();
    let mut groups = BTreeMap::new();
    for cmd in c["build"].as_array().unwrap() {
        let id = cmd["command"].as_str().unwrap();
        let out = run(&mut s, id, &resolve(&cmd["params"], &groups));
        if id == "visual.group" {
            groups.insert(
                out["display_name"].as_str().unwrap().to_string(),
                out["group"].as_str().unwrap().to_string(),
            );
        }
    }
    (s, groups)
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

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

/// A row's grouping values joined by `|` (its leading texts).
fn key(r: &[Value]) -> String {
    r.iter()
        .take_while(|x| x.is_string())
        .map(|x| x.as_str().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("|")
}

/// Compares visual `name` with Desktop's reading `want`: a card's number, a table's rows, or a
/// chart's points `{key: [full, highlighted | null]}`.
fn check(snap: &Value, name: &str, want: &Value, at: &str) {
    let v = visual_json(snap, name);
    let d = &v["data"];
    assert_eq!(d["status"], "ok", "{at} {name}: {d}");
    let rows: Vec<Vec<Value>> = d["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .map(|r| r.as_array().cloned().unwrap_or_default())
        .collect();
    match want {
        Value::Number(n) => {
            let got = rows.first().and_then(|r| r.first()).and_then(num);
            assert_eq!(got, n.as_f64(), "{at} {name}: {d}");
        }
        Value::Array(list) => {
            let got: Vec<Vec<Value>> = rows
                .iter()
                .map(|r| {
                    r.iter()
                        .map(|x| x.as_f64().map_or(x.clone(), |f| json!(f)))
                        .collect()
                })
                .collect();
            let want: Vec<Vec<Value>> = list
                .iter()
                .map(|r| {
                    r.as_array()
                        .unwrap()
                        .iter()
                        .map(|x| x.as_f64().map_or(x.clone(), |f| json!(f)))
                        .collect()
                })
                .collect();
            assert_eq!(got, want, "{at} {name}");
        }
        Value::Object(points) => {
            let hl: Vec<Vec<Value>> = d["highlights"]
                .as_array()
                .cloned()
                .unwrap_or_default()
                .iter()
                .map(|r| r.as_array().cloned().unwrap_or_default())
                .collect();
            for (k, pair) in points {
                let i = rows
                    .iter()
                    .position(|r| key(r) == *k)
                    .unwrap_or_else(|| panic!("{at} {name}: no point {k} in {d}"));
                let full = rows[i].last().and_then(num);
                assert_eq!(full, pair[0].as_f64(), "{at} {name} {k}: full value");
                // Desktop draws no highlight bar where the highlighted value is blank
                let part = hl
                    .get(i)
                    .and_then(|r| r.last())
                    .and_then(num)
                    .filter(|x| *x != 0.0);
                assert_eq!(part, pair[1].as_f64(), "{at} {name} {k}: highlighted part {d}");
            }
        }
        other => panic!("{at} {name}: unexpected reading {other}"),
    }
}

/// Points whose values come from Product, Region and Channel, which no table reaches together:
/// each fact keeps its own part of the clicked tuples, cards, filtered tables and highlighted
/// charts alike, as Desktop showed them.
#[test]
fn points_over_tables_no_one_table_reaches_as_desktop_shows_them() {
    let c = corpus();
    let (mut s, _) = built(&c);
    for sc in c["scenarios"].as_array().unwrap() {
        run(&mut s, "view.interact", &json!({"action": "reset"}));
        for st in sc["steps"].as_array().unwrap() {
            let at = format!("{}.{}", sc["id"].as_str().unwrap(), st["id"].as_str().unwrap());
            for a in st["do"].as_array().unwrap() {
                run(&mut s, "view.interact", a);
            }
            let snap = s.snapshot();
            for (name, want) in st["expect"].as_object().unwrap() {
                check(&snap, name, want, &at);
            }
        }
    }
}

/// A bookmark captured with a selection holds the `highlight` Desktop wrote for the same
/// selection: one key per column of a chart's point, one `And` scope over a table row's
/// columns, the visual's measures and the cached values; applying it selects the points again.
#[test]
fn a_bookmark_holds_a_selection_as_desktop_writes_it() {
    let c = corpus();
    let (mut s, _) = built(&c);
    for sc in c["scenarios"].as_array().unwrap() {
        run(&mut s, "view.interact", &json!({"action": "reset"}));
        for st in sc["steps"].as_array().unwrap() {
            for a in st["do"].as_array().unwrap() {
                run(&mut s, "view.interact", a);
            }
            let Some(bm) = st.get("bookmark") else {
                continue;
            };
            let at = format!("{}.{}", sc["id"].as_str().unwrap(), st["id"].as_str().unwrap());
            let visual = bm["visual"].as_str().unwrap();
            let cap = run(&mut s, "bookmark.capture", &json!({"display_name": at}));
            let doc = s
                .report
                .as_ref()
                .unwrap()
                .bookmarks
                .last()
                .unwrap()
                .document
                .clone();
            let got = &doc["explorationState"]["sections"]["Multi"]["visualContainers"][visual]["highlight"];
            assert_eq!(got, &bm["highlight"], "{at}: the highlight Desktop wrote");
            // applied again after the selection is cleared, the page shows what Desktop showed
            let before = s.snapshot();
            run(&mut s, "view.interact", &json!({"action": "reset"}));
            run(
                &mut s,
                "view.interact",
                &json!({"action": "bookmark", "bookmark": cap["bookmark"]}),
            );
            let after = s.snapshot();
            for name in st["expect"].as_object().unwrap().keys() {
                assert_eq!(
                    visual_json(&after, name)["data"],
                    visual_json(&before, name)["data"],
                    "{at} {name}: restored"
                );
            }
        }
    }
}

/// A classic card, a gauge and a KPI hold no data point: Desktop selected nothing on a click
/// there, and the viewer has no point of theirs to select; a selection elsewhere stays.
#[test]
fn cards_gauges_and_kpis_select_nothing_as_in_desktop() {
    let c = corpus();
    let (mut s, _) = built(&c);
    let b = &c["no_point_clicks"];
    let after = &b["after_selection"];
    let mut select = after["select"].clone();
    select["action"] = json!("select");
    select["page"] = json!("Single");
    run(&mut s, "view.interact", &select);
    let snap = s.snapshot();
    check(&snap, "s_card", &after["s_card"], "after_selection");
    check(&snap, "s_tbl", &after["s_tbl"], "after_selection");
    for v in b["visuals"].as_array().unwrap() {
        let r = s.execute(
            "view.interact",
            &json!({"action": "select", "page": "Single", "visual": v, "point": [{"c": 0, "v": 3333}]}),
        );
        assert!(r.is_err(), "{v}: a point was selected: {r:?}");
        let snap = s.snapshot();
        assert!(visual_json(&snap, v.as_str().unwrap())["interaction"]["selected"].is_null());
        check(&snap, "s_card", &after["s_card"], "kept");
        check(&snap, "s_tbl", &after["s_tbl"], "kept");
    }
}

/// Group members are where Desktop drew them on the page, saved relative to their group as
/// Desktop saved them back, and on the phone layout at their own positions (G188).
#[test]
fn group_members_are_where_desktop_drew_and_saved_them() {
    let c = corpus();
    let (mut s, groups) = built(&c);
    let g = &c["groups"];
    let name = |n: &str| groups.get(n).cloned().unwrap_or_else(|| n.to_string());
    let snap = s.snapshot();
    for (n, want) in g["drawn"].as_object().unwrap() {
        let v = visual_json(&snap, &name(n));
        let got: Vec<f64> = ["x", "y", "width", "height"]
            .iter()
            .map(|k| v[k].as_f64().unwrap_or(f64::NAN))
            .collect();
        let want: Vec<f64> = want
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_f64)
            .collect();
        assert_eq!(got, want, "{n} on the page");
    }
    let dir = TempDir::new("g29-desktop-groups");
    run(
        &mut s,
        "file.save_as",
        &json!({"path": dir.join("CrossShop.pbip"), "overwrite": true}),
    );
    let visuals = dir.join("CrossShop.Report/definition/pages/Groups/visuals");
    let read = |n: &str, file: &str| -> Value {
        serde_json::from_slice(&std::fs::read(visuals.join(name(n)).join(file)).unwrap()).unwrap()
    };
    for (n, want) in g["saved"].as_object().unwrap() {
        let p = &read(n, "visual.json")["position"];
        assert_eq!(
            [p["x"].as_f64(), p["y"].as_f64()],
            [want[0].as_f64(), want[1].as_f64()],
            "{n} saved"
        );
    }
    for (n, want) in g["phone"].as_object().unwrap() {
        let p = &read(n, "mobile.json")["position"];
        let got: Vec<Option<f64>> = ["x", "y", "width", "height"]
            .iter()
            .map(|k| p[k].as_f64())
            .collect();
        let want: Vec<Option<f64>> = want.as_array().unwrap().iter().map(Value::as_f64).collect();
        assert_eq!(got, want, "{n} on the phone layout");
    }
}
