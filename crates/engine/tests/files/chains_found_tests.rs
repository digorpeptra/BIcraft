//! What the generated chains of conversions (`chains_tests.rs`) found, each alone.

use std::path::Path;

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn temp(name: &str) -> TempDir {
    TempDir::new(&format!("engine-chain-{name}"))
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn open(path: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    assert_eq!(s.model_error, None);
    s
}

/// A PBIX of `T` (a, b, and the calculated column c over a) and `U`, open.
fn pbix(dir: &Path) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let rows = r#"DATATABLE("a", INTEGER, "b", INTEGER, {{1, 10}, {2, 20}})"#;
    run(&mut s, "table.import", json!({"name": "T", "dax": rows}));
    run(
        &mut s,
        "table.import",
        json!({"name": "U", "dax": "ROW(\"x\", 5)"}),
    );
    let c = json!({"table": "T", "name": "c", "expression": "T[a] + 1", "data_type": "int64"});
    run(&mut s, "column.add", c);
    run(&mut s, "file.save_as", json!({"path": dir.join("Shop.pbix")}));
    s
}

fn rows(s: &mut Session, query: &str) -> Value {
    run(s, "dax.evaluate", json!({"query": query}))["results"][0]["rows"].clone()
}

/// A renamed column that a calculated column reads, and a changed formula, could not be saved.
#[test]
fn a_pbix_is_saved_with_its_calculated_columns_changed() {
    let dir = temp("calculated");
    let mut s = pbix(&dir);
    run(
        &mut s,
        "column.rename",
        json!({"table": "T", "name": "a", "new_name": "key"}),
    );
    run(&mut s, "file.save", json!({}));
    let mut saved = open(&dir.join("Shop.pbix"));
    let expected = json!([{"T[key]": 1, "T[b]": 10, "T[c]": 2}, {"T[key]": 2, "T[b]": 20, "T[c]": 3}]);
    assert_eq!(rows(&mut saved, "EVALUATE T"), expected);

    run(
        &mut saved,
        "table.rename",
        json!({"name": "T", "new_name": "Sales"}),
    );
    let changed = json!({"table": "Sales", "name": "c", "expression": "Sales[key] * 100"});
    run(&mut saved, "column.set", changed);
    run(&mut saved, "file.save", json!({}));
    let mut saved = open(&dir.join("Shop.pbix"));
    assert_eq!(
        rows(&mut saved, "EVALUATE SELECTCOLUMNS(Sales, \"c\", Sales[c])"),
        json!([{"[c]": 100}, {"[c]": 200}])
    );
}

/// What reads a changed formula from another table is computed again, in the open file and in the saved
/// one.
#[test]
fn a_changed_formula_reaches_the_columns_that_read_it() {
    let dir = temp("readers");
    let mut s = pbix(&dir);
    let d = json!({"table": "U", "name": "d", "expression": "SUM(T[c]) + 1", "data_type": "int64"});
    run(&mut s, "column.add", d);
    run(&mut s, "file.save", json!({}));
    let query = "EVALUATE U";
    assert_eq!(rows(&mut s, query), json!([{"U[x]": 5, "U[d]": 6}]));
    run(
        &mut s,
        "column.set",
        json!({"table": "T", "name": "c", "expression": "T[a] * 100"}),
    );
    let expected = json!([{"U[x]": 5, "U[d]": 301}]);
    assert_eq!(rows(&mut s, query), expected);
    run(&mut s, "file.save", json!({}));
    assert_eq!(rows(&mut open(&dir.join("Shop.pbix")), query), expected);
}

/// A calculated table over a changed formula shows its new rows before the save as after it, and a
/// rename alone computes nothing again: what the stored columns hold stays readable.
#[test]
fn a_changed_formula_reaches_the_calculated_tables_that_read_it() {
    let dir = temp("tables");
    let mut s = pbix(&dir);
    let v = json!({"name": "V", "dax": "ROW(\"s\", SUM(T[c]))"});
    run(&mut s, "table.import", v);
    run(&mut s, "file.save", json!({}));
    let query = "EVALUATE V";
    run(
        &mut s,
        "column.rename",
        json!({"table": "T", "name": "a", "new_name": "key"}),
    );
    assert_eq!(rows(&mut s, query), json!([{"V[s]": 5}]));
    run(
        &mut s,
        "column.set",
        json!({"table": "T", "name": "c", "expression": "T[key] * 100"}),
    );
    let expected = json!([{"V[s]": 300}]);
    assert_eq!(rows(&mut s, query), expected);
    run(&mut s, "file.save", json!({}));
    assert_eq!(rows(&mut open(&dir.join("Shop.pbix")), query), expected);
}

/// A project's cache keeps the names its columns had: they are found by their lineage tags.
#[test]
fn a_saved_project_finds_its_renamed_columns_in_the_cache() {
    let dir = temp("tags");
    let mut s = pbix(&dir);
    run(&mut s, "file.save_as", json!({"path": dir.join("P.pbip")}));
    for (name, new) in [("a", "z"), ("b", "a"), ("z", "b")] {
        run(
            &mut s,
            "column.rename",
            json!({"table": "T", "name": name, "new_name": new}),
        );
    }
    let query = "EVALUATE SELECTCOLUMNS(T, \"a\", T[a], \"b\", T[b])";
    let expected = json!([{"[a]": 10, "[b]": 1}, {"[a]": 20, "[b]": 2}]);
    assert_eq!(rows(&mut s, query), expected);
    run(&mut s, "file.save", json!({}));
    let mut saved = open(&dir.join("P.pbip"));
    let out = run(&mut saved, "dax.evaluate", json!({"query": query}));
    assert_eq!(
        (&out["results"][0]["rows"], &out["data_source"]),
        (&expected, &json!("cache.abf"))
    );
}

/// Two columns that exchange their names keep their own values.
#[test]
fn a_pbix_is_saved_with_two_names_exchanged() {
    let dir = temp("exchanged");
    let mut s = pbix(&dir);
    for (name, new) in [("a", "z"), ("b", "a"), ("z", "b")] {
        run(
            &mut s,
            "column.rename",
            json!({"table": "T", "name": name, "new_name": new}),
        );
    }
    for (name, new) in [("T", "Z"), ("U", "T"), ("Z", "U")] {
        run(&mut s, "table.rename", json!({"name": name, "new_name": new}));
    }
    run(&mut s, "file.save", json!({}));
    let mut saved = open(&dir.join("Shop.pbix"));
    assert_eq!(
        rows(&mut saved, "EVALUATE U"),
        json!([{"U[b]": 1, "U[a]": 10, "U[c]": 2}, {"U[b]": 2, "U[a]": 20, "U[c]": 3}])
    );
    assert_eq!(rows(&mut saved, "EVALUATE T"), json!([{"T[x]": 5}]));
}

/// The compatibility level was not read from a PBIX, so what was made from one had none.
#[test]
fn a_pbix_keeps_its_compatibility_level() {
    let dir = temp("level");
    let mut s = pbix(&dir);
    let level = |s: &Session| s.model.as_ref().and_then(|m| m.compatibility_level);
    let first = level(&s);
    assert!(first.is_some());
    assert_eq!(level(&open(&dir.join("Shop.pbix"))), first);
    // a function needs a higher one, which the file then has
    let function = json!({"name": "Twice", "expression": "(x) => x * 2"});
    run(&mut s, "function.add", function);
    let raised = level(&s);
    assert!(raised > first, "{raised:?}");
    run(&mut s, "file.save", json!({}));
    let mut saved = open(&dir.join("Shop.pbix"));
    assert_eq!(level(&saved), raised);
    run(&mut saved, "file.save_as", json!({"path": dir.join("P.pbip")}));
    assert_eq!(level(&open(&dir.join("P.pbip"))), raised);
}

/// The rules Desktop has for a legacy report were applied to every report converted, which undid its
/// groups.
#[test]
fn a_converted_report_keeps_its_groups() {
    let dir = temp("groups");
    let mut s = pbix(&dir);
    // without which Desktop undoes the groups of a legacy report
    run(&mut s, "report.settings", json!({"modern_visual_header": false}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut visuals = Vec::new();
    for x in [0, 200] {
        let v = json!({"page": page, "visual_type": "card", "x": x, "y": 0, "width": 100, "height": 100});
        visuals.push(run(&mut s, "visual.add", v)["visual"].clone());
    }
    run(&mut s, "visual.group", json!({"page": page, "visuals": visuals}));
    run(&mut s, "file.save", json!({}));
    let groups = |s: &Session| {
        let visuals = &s.report.as_ref().unwrap().pages[0].visuals;
        visuals.iter().filter(|v| v.parent_group.is_some()).count()
    };
    assert_eq!(groups(&s), 2);
    for (from, to) in [
        ("Shop.pbix", "P.pbip"),
        ("P.pbip", "T.pbit"),
        ("T.pbit", "B.pbix"),
    ] {
        let mut s = open(&dir.join(from));
        run(&mut s, "file.save_as", json!({"path": dir.join(to)}));
        assert_eq!(groups(&open(&dir.join(to))), 2, "{to}");
    }
}

/// A project whose tables changed since its data was cached could not become a PBIX.
#[test]
fn a_changed_project_with_a_cache_becomes_a_pbix() {
    let dir = temp("cache");
    let mut s = pbix(&dir);
    let out = run(&mut s, "file.save_as", json!({"path": dir.join("P.pbip")}));
    assert_eq!(out["cache"], true, "{out}");
    let mut s = open(&dir.join("P.pbip"));
    run(
        &mut s,
        "table.import",
        json!({"name": "New", "dax": "ROW(\"y\", 7)"}),
    );
    run(&mut s, "table.remove", json!({"name": "U"}));
    run(&mut s, "file.save_as", json!({"path": dir.join("B.pbix")}));
    let mut saved = open(&dir.join("B.pbix"));
    assert_eq!(rows(&mut saved, "EVALUATE New"), json!([{"New[y]": 7}]));
    assert_eq!(saved.model.as_ref().unwrap().tables.len(), 2);
}

/// A calendar kept the names of a removed column, and a table with a calendar could not be removed
/// from a PBIX.
#[test]
fn what_names_a_removed_object_goes_with_it() {
    let dir = temp("removed");
    let mut s = pbix(&dir);
    let groups = json!([
        {"timeUnit": "year", "primaryColumn": "a"},
        {"timeUnit": "month", "primaryColumn": "b"},
    ]);
    let m = s.model.as_mut().unwrap();
    m.compatibility_level = Some(1702);
    let t = m.tables.iter_mut().find(|t| t.name == "T").unwrap();
    t.extra.insert(
        "calendars".into(),
        json!([{"name": "Cal", "calendarColumnGroups": groups}]),
    );
    let base = json!({"summarization": "sum", "baseColumn": {"table": "T", "column": "b"}});
    let u = m.tables.iter_mut().find(|t| t.name == "U").unwrap();
    let x = u.columns.iter_mut().find(|c| c.name == "x").unwrap();
    x.extra.insert("alternateOf".into(), base);
    // written, then read back with them
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("P.pbip"), "cache": false}),
    );
    let mut s = open(&dir.join("P.pbip"));
    run(&mut s, "file.save_as", json!({"path": dir.join("C.pbix")}));

    let out = run(&mut s, "column.remove", json!({"table": "T", "name": "b"}));
    assert_eq!(
        out["references_dropped"].as_array().map(Vec::len),
        Some(2),
        "{out}"
    );
    run(&mut s, "file.save", json!({}));
    let mut saved = open(&dir.join("C.pbix"));
    let left = &saved.model.as_ref().unwrap().table("T").unwrap().extra["calendars"][0];
    assert_eq!(
        left["calendarColumnGroups"].as_array().map(Vec::len),
        Some(1),
        "{left}"
    );

    run(&mut saved, "table.remove", json!({"name": "T"}));
    run(&mut saved, "file.save", json!({}));
    assert_eq!(open(&dir.join("C.pbix")).model.unwrap().tables.len(), 1);
}

/// TMDL has no place for a member's ID: the save says so, and the session holds what the file does.
#[test]
fn what_tmdl_cannot_hold_is_said() {
    let dir = temp("member");
    let mut s = pbix(&dir);
    run(&mut s, "role.add", json!({"name": "R"}));
    let m = s.model.as_mut().unwrap();
    let member = json!([{"memberName": "a@example.com", "memberId": "S-1"}]);
    m.roles[0].extra.insert("members".into(), member);
    let out = run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("P.pbip"), "format": "pbip-tmdl"}),
    );
    assert!(out["warnings"].to_string().contains("memberId"), "{out}");
    assert_eq!(
        s.model.as_ref().unwrap().roles,
        open(&dir.join("P.pbip")).model.unwrap().roles
    );
}

/// A measure with a translation, moved to another table.
#[test]
fn a_moved_measure_keeps_its_translation() {
    let dir = temp("moved");
    let mut s = pbix(&dir);
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "n", "expression": "COUNTROWS(T)"}),
    );
    run(&mut s, "culture.add", json!({"name": "fr-FR"}));
    let caption =
        json!({"culture": "fr-FR", "object": {"measure": "n"}, "property": "caption", "value": "N"});
    run(&mut s, "translation.set", caption);
    run(&mut s, "file.save", json!({}));
    run(&mut s, "measure.move", json!({"name": "n", "to_table": "U"}));
    run(&mut s, "file.save", json!({}));
    let saved = open(&dir.join("Shop.pbix")).model.unwrap();
    assert_eq!(saved.table("U").unwrap().measures.len(), 1);
    assert!(
        saved.extra["cultures"]
            .to_string()
            .contains("\"translatedCaption\":\"N\"")
    );
}

/// The default measure kept its old name after a rename or a move, and no PBIX could be built from a
/// model that has one.
#[test]
fn the_default_measure_follows_its_measure() {
    let dir = temp("default");
    let mut s = pbix(&dir);
    run(
        &mut s,
        "measure.add",
        json!({"table": "T", "name": "n", "expression": "COUNTROWS(T)"}),
    );
    let default = json!({"table": "T", "measure": "n"});
    s.model
        .as_mut()
        .unwrap()
        .extra
        .insert("defaultMeasure".into(), default);
    run(&mut s, "measure.rename", json!({"name": "n", "new_name": "Rows"}));
    run(&mut s, "measure.move", json!({"name": "Rows", "to_table": "U"}));
    run(
        &mut s,
        "file.save_as",
        json!({"path": dir.join("P.pbip"), "cache": false}),
    );
    let mut s = open(&dir.join("P.pbip"));
    run(&mut s, "file.save_as", json!({"path": dir.join("B.pbix")}));
    let mut s = open(&dir.join("B.pbix"));
    let default = |s: &Session| s.model.as_ref().unwrap().extra.get("defaultMeasure").cloned();
    assert_eq!(default(&s), Some(json!({"table": "U", "measure": "Rows"})));
    run(&mut s, "table.remove", json!({"name": "U"}));
    run(&mut s, "file.save", json!({}));
    assert_eq!(default(&open(&dir.join("B.pbix"))), None);
}

/// The columns of a calculated table, renamed and then one removed, read each other's values.
#[test]
fn renamed_columns_of_a_calculated_table_outlive_a_removed_one() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    let dax = r#"DATATABLE("a", INTEGER, "b", INTEGER, "c", INTEGER, {{1, 10, 100}})"#;
    run(&mut s, "table.import", json!({"name": "T", "dax": dax}));
    for (name, new) in [("a", "z"), ("b", "a"), ("z", "b")] {
        run(
            &mut s,
            "column.rename",
            json!({"table": "T", "name": name, "new_name": new}),
        );
    }
    run(&mut s, "column.remove", json!({"table": "T", "name": "c"}));
    assert_eq!(rows(&mut s, "EVALUATE T"), json!([{"T[b]": 1, "T[a]": 10}]));
}

/// A project over its cache, one of its tables renamed, could not become a PBIX.
#[test]
fn a_project_with_a_renamed_table_becomes_a_pbix() {
    let dir = temp("renamed");
    let mut s = pbix(&dir);
    run(&mut s, "file.save_as", json!({"path": dir.join("P.pbip")}));
    let mut s = open(&dir.join("P.pbip"));
    run(&mut s, "table.rename", json!({"name": "U", "new_name": "Units"}));
    run(&mut s, "file.save_as", json!({"path": dir.join("B.pbix")}));
    assert_eq!(
        rows(&mut open(&dir.join("B.pbix")), "EVALUATE Units"),
        json!([{"Units[x]": 5}])
    );
}

/// A project whose rows come from its cache computes again the calculated tables over a changed formula, as
/// an open PBIX does.
#[test]
fn a_changed_formula_reaches_the_calculated_tables_of_a_project() {
    let dir = temp("project-tables");
    let mut s = pbix(&dir);
    let v = json!({"name": "V", "dax": "ROW(\"s\", SUM(T[c]))"});
    run(&mut s, "table.import", v);
    run(&mut s, "file.save_as", json!({"path": dir.join("P.pbip")}));
    let mut s = open(&dir.join("P.pbip"));
    let query = "EVALUATE V";
    assert_eq!(rows(&mut s, query), json!([{"V[s]": 5}]));
    run(
        &mut s,
        "column.rename",
        json!({"table": "T", "name": "a", "new_name": "key"}),
    );
    assert_eq!(rows(&mut s, query), json!([{"V[s]": 5}]));
    let changed = json!({"table": "T", "name": "c", "expression": "T[key] * 100"});
    run(&mut s, "column.set", changed);
    let expected = json!([{"V[s]": 300}]);
    assert_eq!(
        rows(&mut s, "EVALUATE ROW(\"c\", SUM(T[c]))"),
        json!([{"[c]": 300}])
    );
    assert_eq!(rows(&mut s, query), expected);
    run(&mut s, "file.save", json!({}));
    let mut s = open(&dir.join("P.pbip"));
    assert_eq!(rows(&mut s, query), expected);
    // its own expression changed
    let twice = json!({"table": "V", "expression": "ROW(\"s\", 2 * SUM(T[c]))", "kind": "calculated"});
    run(&mut s, "partition.set", twice);
    assert_eq!(rows(&mut s, query), json!([{"V[s]": 600}]));
}

/// The rows a role keeps are those of a renamed column, whichever file its data is in.
#[test]
fn a_role_filters_a_renamed_column_of_the_stored_data() {
    let dir = temp("role");
    let mut s = pbix(&dir);
    run(&mut s, "role.add", json!({"name": "R"}));
    let filter = json!({"role": "R", "table": "T", "filter_expression": "T[a] = 2"});
    run(&mut s, "role.set_filter", filter);
    run(&mut s, "file.save", json!({}));
    run(&mut s, "file.save_as", json!({"path": dir.join("P.pbip")}));
    for file in ["Shop.pbix", "P.pbip"] {
        let mut s = open(&dir.join(file));
        for warm in [false, true] {
            if warm {
                rows(&mut s, "EVALUATE T");
            }
            for (name, new) in [("a", "z"), ("b", "a"), ("z", "b")] {
                run(
                    &mut s,
                    "column.rename",
                    json!({"table": "T", "name": name, "new_name": new}),
                );
            }
            let view_as = |roles: Value| json!({"action": "view_as", "roles": roles});
            run(&mut s, "view.interact", view_as(json!(["R"])));
            let (first, second) = if warm { ("a", "b") } else { ("b", "a") };
            let q = format!("EVALUATE SELECTCOLUMNS(T, \"x\", T[{first}], \"y\", T[{second}], \"c\", T[c])");
            let got = rows(&mut s, &q);
            assert_eq!(got, json!([{"[x]": 2, "[y]": 20, "[c]": 3}]), "{file} {warm}");
            run(&mut s, "view.interact", view_as(Value::Null));
        }
    }
}
