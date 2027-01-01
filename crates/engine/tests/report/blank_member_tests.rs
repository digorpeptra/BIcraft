//! The "(Blank)" member a relationship gives its one side when only an inactive one has rows without a
//! match (G687): tasks not closed yet, beside opening days that are all in the calendar. The expected
//! rows are worked out from the tables below.
//! Source: <https://learn.microsoft.com/power-bi/guidance/relationships-active-inactive>.

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, p: Value) -> Value {
    s.execute(id, &p).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
}

fn table(name: &str, columns: &[(&str, &str)], rows: &str) -> Value {
    let typed: Vec<String> = columns
        .iter()
        .map(|(c, t)| format!("\"{c}\", {}", if *t == "string" { "STRING" } else { "INTEGER" }))
        .collect();
    let columns: Vec<Value> = columns
        .iter()
        .map(|(c, t)| {
            json!({"type": "calculatedTableColumn", "name": c, "dataType": t, "sourceColumn": format!("[{c}]"),
                   "isNameInferred": true, "isDataTypeInferred": true})
        })
        .collect();
    let dax = format!("DATATABLE({}, {{{rows}}})", typed.join(", "));
    json!({"name": name, "columns": columns, "partitions": [
        {"name": name, "mode": "import", "source": {"type": "calculated", "expression": dax}}]})
}

/// Season 1—* Days 1—* Tasks, by the day opened (active) and the day closed (inactive); task 3 is not
/// closed, task 4 on a day the calendar lacks. `closed` false: every task closed on a day it has.
fn session(dir: &TempDir, open: bool) -> Session {
    let key = "int64";
    let tasks = if open {
        "{1, 1, 2, 10}, {2, 1, 1, 20}, {3, 2, BLANK(), 40}, {4, 3, 9, 80}"
    } else {
        "{1, 1, 2, 10}, {2, 1, 1, 20}, {3, 2, 2, 40}, {4, 3, 3, 80}"
    };
    let mut facts = table(
        "Tasks",
        &[("Id", key), ("Opened", key), ("Closed", key), ("Cost", key)],
        tasks,
    );
    facts["measures"] = json!([
        {"name": "Total", "expression": "SUM(Tasks[Cost])"},
        {"name": "Done", "expression": "CALCULATE([Total], USERELATIONSHIP(Tasks[Closed], Days[Day]))"},
        {"name": "Zero", "expression": "COALESCE([Total], 0)"},
        {"name": "Held", "expression": "COALESCE(SUM(Days[Day]), 0)"}
    ]);
    let model = json!({"name": "Tasks", "compatibilityLevel": 1567, "model": {
        "culture": "en-US",
        "tables": [
            facts,
            table("Days", &[("Day", key), ("Month", "string"), ("Season", key)],
                  "{1, \"Jan\", 1}, {2, \"Feb\", 1}, {3, \"Mar\", 2}"),
            table("Seasons", &[("Season", key), ("Name", "string")], "{1, \"Cold\"}, {2, \"Mild\"}")],
        "relationships": [
            {"name": "o", "fromTable": "Tasks", "fromColumn": "Opened", "toTable": "Days", "toColumn": "Day"},
            {"name": "c", "fromTable": "Tasks", "fromColumn": "Closed", "toTable": "Days", "toColumn": "Day",
             "isActive": false},
            {"name": "s", "fromTable": "Days", "fromColumn": "Season", "toTable": "Seasons", "toColumn": "Season"}],
        "roles": [
            {"name": "Winter", "modelPermission": "read",
             "tablePermissions": [{"name": "Days", "filterExpression": "Days[Season] = 1"}]},
            {"name": "Small", "modelPermission": "read",
             "tablePermissions": [{"name": "Tasks", "filterExpression": "Tasks[Cost] < 30"}]}]}});
    let path = dir.path().join(if open { "open.bim" } else { "closed.bim" });
    std::fs::write(&path, model.to_string()).unwrap();
    let mut s = Session::new();
    run(&mut s, "file.open", json!({ "path": path }));
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Main"}));
    s
}

fn add(s: &mut Session, kind: &str, fields: &[&str]) -> String {
    let fields: Vec<Value> = fields
        .iter()
        .map(|f| json!({"role": "Values", "field": f}))
        .collect();
    let made = run(
        s,
        "visual.add",
        json!({"page": "Main", "visual_type": kind, "x": 0, "y": 0, "width": 300, "height": 300, "fields": fields}),
    );
    made["visual"].as_str().unwrap().to_string()
}

/// The rows of a visual, in no order.
fn rows(s: &Session, visual: &str) -> Vec<String> {
    let snap = s.snapshot();
    let found = snap["report"]["pages"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|p| p["visuals"].as_array().into_iter().flatten())
        .find(|v| v["name"] == visual)
        .unwrap_or_else(|| panic!("no {visual}"));
    assert_eq!(found["data"]["status"], "ok", "{}", found["data"]);
    let rows = found["data"]["rows"].as_array().unwrap();
    let mut rows: Vec<String> = rows.iter().map(|r| r.to_string().replace(".0", "")).collect();
    rows.sort();
    rows
}

fn value(s: &mut Session, dax: &str) -> Value {
    let v = run(
        s,
        "dax.evaluate",
        json!({"query": format!("EVALUATE ROW(\"x\", {dax})")}),
    );
    v["results"][0]["rows"][0]["[x]"].clone()
}

#[test]
fn rows_unmatched_through_an_inactive_relationship_give_a_blank_member() {
    let dir = TempDir::new("blank-member");
    let mut s = session(&dir, true);
    let both = add(&mut s, "tableEx", &["Days[Month]", "[Total]", "[Done]"]);
    assert_eq!(
        rows(&s, &both),
        [
            r#"["Feb",40,10]"#,
            r#"["Jan",30,20]"#,
            r#"["Mar",80,null]"#,
            r#"[null,null,120]"#
        ]
    );
    // the total by the active relationship alone has no value there, and a measure that always has one does
    let total = add(&mut s, "tableEx", &["Days[Month]", "[Total]"]);
    assert_eq!(rows(&s, &total).len(), 3);
    let zero = add(&mut s, "tableEx", &["Days[Month]", "[Zero]"]);
    assert!(
        rows(&s, &zero).contains(&"[null,0]".to_string()),
        "{:?}",
        rows(&s, &zero)
    );
    // it reaches the next table of the snowflake
    let season = add(&mut s, "tableEx", &["Seasons[Name]", "[Total]", "[Done]"]);
    assert!(rows(&s, &season).contains(&"[null,null,120]".to_string()));
    for field in ["Days[Month]", "Seasons[Name]"] {
        let slicer = add(&mut s, "slicer", &[field]);
        assert!(rows(&s, &slicer).contains(&"[null]".to_string()), "{field}");
    }
    assert_eq!(value(&mut s, "COUNTROWS(VALUES(Days[Month]))"), 4);
    assert_eq!(value(&mut s, "COUNTROWS(DISTINCT(Days[Month]))"), 3);
    assert_eq!(value(&mut s, "COUNTROWS(ALL(Days))"), 4);
    assert_eq!(value(&mut s, "COUNTROWS(ALLNOBLANKROW(Days))"), 3);
    assert_eq!(value(&mut s, "CALCULATE([Done], Days[Month] = BLANK())"), 120);
    // the inactive one alone left, for a value of the days' own rows
    let open = json!({"from": "Tasks[Opened]", "to": "Days[Day]"});
    run(&mut s, "relationship.remove", open);
    let held = add(&mut s, "tableEx", &["Days[Month]", "[Held]"]);
    assert_eq!(
        rows(&s, &held),
        [r#"["Feb",2]"#, r#"["Jan",1]"#, r#"["Mar",3]"#, "[null,0]"]
    );

    // every task closed on a day of the calendar: none
    let mut s = session(&dir, false);
    let zero = add(&mut s, "tableEx", &["Days[Month]", "[Zero]"]);
    let slicer = add(&mut s, "slicer", &["Days[Month]"]);
    assert_eq!((rows(&s, &zero).len(), rows(&s, &slicer).len()), (3, 3));
    assert_eq!(value(&mut s, "COUNTROWS(ALL(Days))"), 3);
}

/// A role on the days takes their blank member away; one on the tasks leaves it, since the stored keys
/// count (docs/dev/dax-oracle.md, "Row-level security").
#[test]
fn a_role_keeps_or_hides_the_blank_member_of_an_inactive_relationship() {
    let dir = TempDir::new("blank-member-roles");
    let mut s = session(&dir, true);
    for (role, months, all) in [("Winter", 2, 2), ("Small", 4, 4)] {
        run(
            &mut s,
            "view.interact",
            json!({"action": "view_as", "roles": [role]}),
        );
        assert_eq!(value(&mut s, "COUNTROWS(VALUES(Days[Month]))"), months, "{role}");
        assert_eq!(value(&mut s, "COUNTROWS(ALL(Days))"), all, "{role}");
    }
}
