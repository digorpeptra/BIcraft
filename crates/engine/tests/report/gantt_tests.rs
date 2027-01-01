//! The Gantt visual (docs/formats/gantt.md): `ganttChart` is a built-in type from the report
//! theme schema 2.159 with its formatting objects; its data roles come from a black-box wells test
//! against Desktop 2.159.1231.0 (docs/formats/visual-roles-bb.md), so the Build pane and the
//! gallery offer it. Synthetic model only.

use bicraft_engine::Session;
use serde_json::{Value, json};

use crate::tempdir::TempDir;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Plan"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Tasks", "m": "let Source = #table(type table [Task = text, Start = date], {{\"Kickoff\", #date(2025, 1, 6)}}) in Source"}),
    );
    run(&mut s, "report.new", json!({}));
    s
}

#[test]
fn a_gantt_visual_is_added_formatted_and_round_trips() {
    let mut s = session();
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let out = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "ganttChart", "x": 0, "y": 0, "width": 600, "height": 400}),
    );
    assert!(
        out["warnings"].as_array().is_none_or(|w| w.is_empty()),
        "a built-in type: {out}"
    );
    let v = out["visual"].as_str().unwrap().to_string();
    // its formatting objects come from the schema: bars, milestones, progress, axis
    let opts = run(&mut s, "visual.options", json!({"visual_type": "ganttChart"}));
    let text = opts.to_string();
    for object in ["bar", "milestone", "progress", "axis", "row", "columnHeaders"] {
        assert!(text.contains(&format!("\"{object}\"")), "{object} in {text:.300}");
    }
    run(
        &mut s,
        "visual.format",
        json!({"page": page, "visual": v, "objects": [
            {"object": "bar", "property": "cornerRadius", "value": 4},
            {"object": "milestone", "property": "shape", "value": "diamond"}]}),
    );
    assert!(
        s.execute(
            "visual.format",
            &json!({"page": page, "visual": v, "objects": [{"object": "bar", "property": "nope", "value": 1}]}),
        )
        .is_err()
    );
    // fields: the roles Desktop saves (bb:gantt-A); a role it does not have is refused
    run(
        &mut s,
        "visual.bind",
        json!({"page": page, "visual": v, "role": "Task", "field": "Tasks[Task]"}),
    );
    run(
        &mut s,
        "visual.bind",
        json!({"page": page, "visual": v, "role": "StartDate", "field": "Min(Tasks[Start])"}),
    );
    assert!(
        s.execute(
            "visual.bind",
            &json!({"page": page, "visual": v, "role": "SomeRole", "field": "Tasks[Task]"}),
        )
        .is_err()
    );
    // offered in the gallery (its wells are known)
    let types = s.snapshot()["report"]["visual_types"].clone();
    assert!(types.to_string().contains("ganttChart"));
    let want = s.report.as_ref().unwrap().pages[0].visuals[0].clone();
    for ext in ["pbip", "pbix"] {
        let dir = TempDir::new(&format!("engine-gantt-{ext}"));
        let path = dir.join(format!("Plan.{ext}"));
        run(&mut s, "file.save_as", json!({"path": path}));
        let mut back = Session::new();
        run(&mut back, "file.open", json!({"path": path}));
        let got = back.report.as_ref().unwrap().pages[0].visuals[0].clone();
        assert_eq!(got.visual_type, want.visual_type, "{ext}");
        assert_eq!(
            got.visual_extra.get("objects"),
            want.visual_extra.get("objects"),
            "{ext}"
        );
    }
}

/// A plan of five rows: `Code` twice (its earliest start and latest end are the task's), a
/// review without an end (a milestone), progress as a measure, an owner in a detail column.
fn plan() -> (Session, String, String) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Plan"}));
    run(
        &mut s,
        "table.import",
        json!({"name": "Tasks", "m": "let Source = #table(type table [Phase = text, Task = text, Start = date, End = date, Done = number, Owner = text], {\
            {\"Build\", \"Design\", #date(2025, 1, 6), #date(2025, 1, 31), 1, \"Ann\"},\
            {\"Build\", \"Code\", #date(2025, 2, 10), #date(2025, 3, 1), 0.2, \"Bob\"},\
            {\"Build\", \"Code\", #date(2025, 2, 3), #date(2025, 3, 28), 0.6, \"Bob\"},\
            {\"Launch\", \"Review\", #date(2025, 4, 1), null, null, \"Ann\"},\
            {\"Launch\", \"Ship\", #date(2025, 4, 7), #date(2025, 4, 30), 0, \"Cy\"}}) in Source"}),
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Tasks", "name": "Progress", "expression": "AVERAGE(Tasks[Done])", "format_string": "0%"}),
    );
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let out = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "ganttChart", "x": 0, "y": 0, "width": 900, "height": 300}),
    );
    let v = out["visual"].as_str().unwrap().to_string();
    for (role, field) in [
        ("Task", "Tasks[Task]"),
        ("StartDate", "Min(Tasks[Start])"),
        ("EndDate", "Max(Tasks[End])"),
        ("Progress", "Tasks[Progress]"),
        ("Category", "Tasks[Phase]"),
        ("Columns", "Min(Tasks[Owner])"),
    ] {
        run(
            &mut s,
            "visual.bind",
            json!({"page": page, "visual": v, "role": role, "field": field}),
        );
    }
    // in the order a file without a sort has, whatever the sort a new Gantt is given
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": page, "visual": v, "field": null}),
    );
    (s, page, v)
}

/// The sort a visual holds.
fn sort_of(s: &Session, name: &str) -> Value {
    let visuals = &s.report.as_ref().unwrap().pages[0].visuals;
    let v = visuals.iter().find(|v| v.name == name).unwrap();
    let query = v.visual_extra.get("query").cloned().unwrap_or_default();
    query["sortDefinition"].clone()
}

/// A Gantt whose start is bound lists its tasks earliest first, as Desktop's own Build pane saves it; the
/// sort follows the start, and one that was chosen stays.
#[test]
fn a_gantt_is_sorted_by_its_start_when_it_is_bound() {
    let (mut s, page, v) = plan();
    let at = |role: &str, field: &str| json!({"page": page, "visual": v, "role": role, "field": field});
    run(&mut s, "visual.unbind", at("StartDate", "Min(Tasks[Start])"));
    assert!(sort_of(&s, &v).is_null());
    run(&mut s, "visual.bind", at("StartDate", "Tasks[Start]"));
    let sort = sort_of(&s, &v);
    assert_eq!(sort["isDefaultSort"], true, "{sort}");
    assert_eq!(sort["sort"][0]["direction"], "Ascending");
    assert_eq!(sort["sort"][0]["field"]["Aggregation"]["Function"], 3, "{sort}");
    let d = snapshot_visual(&s, &v)["data"].clone();
    let tasks: Vec<&str> = d["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r[0].as_str().unwrap())
        .collect();
    assert_eq!(tasks, ["Design", "Code", "Review", "Ship"]);
    run(&mut s, "visual.unbind", at("StartDate", "Min(Tasks[Start])"));
    assert!(sort_of(&s, &v).is_null(), "the default sort goes with the start");
    run(
        &mut s,
        "visual.set_sort",
        json!({"page": page, "visual": v, "field": "Tasks[Task]", "direction": "desc"}),
    );
    let chosen = sort_of(&s, &v);
    run(&mut s, "visual.bind", at("StartDate", "Tasks[Start]"));
    assert_eq!(sort_of(&s, &v), chosen);
    // a whole visual at once, by a command or by a description of the report
    let fields =
        json!([{"role": "Task", "field": "Tasks[Task]"}, {"role": "StartDate", "field": "Tasks[Start]"}]);
    let added = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "ganttChart", "x": 0, "y": 320, "width": 600, "height": 200, "fields": fields}),
    );
    assert_eq!(sort_of(&s, added["visual"].as_str().unwrap()), sort);
}

/// A start or an end that is no date is said, by the command that binds it and by the check.
#[test]
fn a_gantts_start_that_is_no_date_is_said() {
    let (mut s, page, v) = plan();
    assert!(
        !run(&mut s, "report.validate", json!({}))
            .to_string()
            .contains("takes dates")
    );
    run(
        &mut s,
        "measure.add",
        json!({"table": "Tasks", "name": "Late", "expression": "MAX(Tasks[End]) + 3"}),
    );
    for (field, holds) in [
        ("Tasks[Late]", None),
        ("Min(Tasks[Done])", Some("numbers")),
        ("Min(Tasks[Owner])", Some("texts")),
        ("Tasks[Progress]", Some("numbers")),
    ] {
        run(
            &mut s,
            "visual.unbind",
            json!({"page": page, "visual": v, "role": "EndDate"}),
        );
        let bound = run(
            &mut s,
            "visual.bind",
            json!({"page": page, "visual": v, "role": "EndDate", "field": field}),
        );
        let checked = run(&mut s, "report.validate", json!({}));
        for said in [bound, checked] {
            let words = holds
                .map(|_| "role EndDate takes dates, and".to_string())
                .zip(holds.map(|h| format!("holds {h}")));
            let said = said.to_string();
            match words {
                Some((a, b)) => assert!(said.contains(&a) && said.contains(&b), "{field}: {said}"),
                None => assert!(!said.contains("takes dates"), "{field}: {said}"),
            }
        }
    }
}

#[test]
fn gantt_dates_bound_as_columns_take_their_earliest_and_latest() {
    // Desktop binds a date column dropped on StartDate or EndDate as its Earliest or Latest
    // value; bound as a plain column, Desktop 2.160.1151.0 drew no bars (docs/formats/gantt.md)
    let (mut s, page, _) = plan();
    let out = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "ganttChart", "x": 0, "y": 320, "width": 900, "height": 300}),
    );
    let v = out["visual"].as_str().unwrap().to_string();
    for (role, field) in [
        ("Task", "Tasks[Task]"),
        ("StartDate", "Tasks[Start]"),
        ("EndDate", "Tasks[End]"),
    ] {
        run(
            &mut s,
            "visual.bind",
            json!({"page": page, "visual": v, "role": role, "field": field}),
        );
    }
    let vis = s.report.as_ref().unwrap().pages[0]
        .visuals
        .iter()
        .find(|x| x.name == v)
        .unwrap();
    let fields = &vis.fields;
    for (role, function) in [("StartDate", "Min"), ("EndDate", "Max")] {
        let b = fields.iter().find(|b| b.role == role).unwrap();
        assert!(
            matches!(&b.field, bicraft_report::FieldRef::Aggregation { function: f, .. } if f == function),
            "{role}: {:?}",
            b.field
        );
    }
    // the task column itself stays a column
    let task = fields.iter().find(|b| b.role == "Task").unwrap();
    assert!(matches!(task.field, bicraft_report::FieldRef::Column { .. }));
}

fn snapshot_visual(s: &Session, name: &str) -> Value {
    let snap = s.snapshot();
    snap["report"]["pages"][0]["visuals"]
        .as_array()
        .and_then(|vs| vs.iter().find(|v| v["name"] == name).cloned())
        .unwrap_or_else(|| panic!("{name} not in the snapshot"))
}

#[test]
fn a_gantt_is_evaluated_one_row_per_task_by_category_and_name() {
    let (s, _, v) = plan();
    let d = snapshot_visual(&s, &v)["data"].clone();
    assert_eq!(d["status"], "ok", "{d}");
    let roles: Vec<&str> = d["columns"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["role"].as_str().unwrap())
        .collect();
    assert_eq!(
        roles,
        ["Task", "StartDate", "EndDate", "Progress", "Category", "Columns"]
    );
    // one row per task, without a saved sort by phase then task name (Desktop 2.160); Code
    // takes its earliest start and latest end
    let rows = d["rows"].as_array().unwrap();
    let tasks: Vec<&str> = rows.iter().map(|r| r[0].as_str().unwrap()).collect();
    assert_eq!(tasks, ["Code", "Design", "Review", "Ship"], "{d}");
    assert_eq!(rows[0][1], "2025-02-03");
    assert_eq!(rows[0][2], "2025-03-28");
    assert!((rows[0][3].as_f64().unwrap() - 0.4).abs() < 1e-9);
    assert_eq!(
        (rows[0][4].clone(), rows[0][5].clone()),
        (json!("Build"), json!("Bob"))
    );
    // the review has no end: a milestone
    assert!(rows[2][2].is_null(), "{d}");
}

#[test]
fn a_gantts_category_rows_are_its_fields_evaluated_for_the_category() {
    // Desktop 2.160 shows on each category row the `Columns` fields evaluated in the category's
    // filter context (an average of the category's rows, a text column's first value, a
    // measure seeing ISINSCOPE false): `data.subtotals`, one level per category field
    let (mut s, page, v) = plan();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Tasks", "name": "Scope", "expression": "IF(ISINSCOPE(Tasks[Task]), \"task\", \"group\")"}),
    );
    for field in ["Tasks[Progress]", "Tasks[Scope]"] {
        run(
            &mut s,
            "visual.bind",
            json!({"page": page, "visual": v, "role": "Columns", "field": field}),
        );
    }
    let d = snapshot_visual(&s, &v)["data"].clone();
    let levels = d["subtotals"]
        .as_array()
        .unwrap_or_else(|| panic!("no subtotals: {d}"));
    assert_eq!(levels.len(), 1, "{d}");
    assert_eq!(levels[0]["rows"], 1);
    let cols = d["columns"].as_array().unwrap();
    let at = |name: &str, role: &str| {
        cols.iter()
            .position(|c| c["role"] == role && c["name"].as_str().is_some_and(|n| n.contains(name)))
            .unwrap_or_else(|| panic!("{name} in {cols:?}"))
    };
    let (phase, done, owner, scope) = (
        at("Phase", "Category"),
        at("Progress", "Columns"),
        at("Owner", "Columns"),
        at("Scope", "Columns"),
    );
    let build = levels[0]["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r[phase] == "Build")
        .unwrap_or_else(|| panic!("Build in {d}"));
    // (1 + 0.2 + 0.6) / 3 over the category's rows, not an average of the task averages
    assert!((build[done].as_f64().unwrap() - 0.6).abs() < 1e-9, "{build:?}");
    assert_eq!(build[owner], "Ann");
    assert_eq!(build[scope], "group");
    assert!(build[at("Task", "Task")].is_null(), "{build:?}");
    // the task rows themselves are in scope
    assert_eq!(d["rows"][0][scope], "task", "{d}");
}

#[test]
fn a_gantt_carries_its_formatting_and_row_states_and_is_drawn() {
    let (mut s, page, v) = plan();
    run(
        &mut s,
        "visual.format",
        json!({"page": page, "visual": v, "objects": [
            {"object": "bar", "property": "cornerRadius", "value": 4},
            {"object": "milestone", "property": "shape", "value": "square"},
            {"object": "axis", "property": "autoScale", "value": false},
            {"object": "axis", "property": "primaryUnit", "value": "year"},
            {"object": "row", "property": "colorByCategory", "value": true}]}),
    );
    // the Launch phase collapsed (a `row` entry with a data selector), weekends shaded
    {
        let vis = s
            .report
            .as_mut()
            .and_then(|r| r.page_mut(&page))
            .and_then(|p| p.visual_mut(&v))
            .unwrap();
        let objects = vis.visual_extra.entry("objects").or_insert_with(|| json!({}));
        objects["row"].as_array_mut().unwrap().push(json!({
            "properties": {"isCollapsed": {"expr": {"Literal": {"Value": "true"}}}},
            "selector": {"data": [{"scopeId": {"Comparison": {"ComparisonKind": 0,
                "Left": {"Column": {"Expression": {"SourceRef": {"Entity": "Tasks"}}, "Property": "Phase"}},
                "Right": {"Literal": {"Value": "'Launch'"}}}}}]}}));
        // the Build phase coloured (Desktop 2.160 colours its row and its tasks' bars)
        objects["row"].as_array_mut().unwrap().push(json!({
            "properties": {"color": {"solid": {"color": {"expr": {"Literal": {"Value": "'#E00000'"}}}}}},
            "selector": {"data": [{"scopeId": {"Comparison": {"ComparisonKind": 0,
                "Left": {"Column": {"Expression": {"SourceRef": {"Entity": "Tasks"}}, "Property": "Phase"}},
                "Right": {"Literal": {"Value": "'Build'"}}}}}]}}));
        objects["axis"].as_array_mut().unwrap()[0]["properties"]["shadingDays"] =
            json!({"expr": {"Literal": {"Value": "'Saturday, Sunday'"}}});
    }
    s.revision += 1;
    let vis = snapshot_visual(&s, &v);
    let g = &vis["format"]["gantt"];
    assert_eq!(g["bar"]["corner_radius"], 4, "{g}");
    assert_eq!(g["milestone"]["shape"], "square");
    assert_eq!(g["axis"]["auto_scale"], false);
    assert_eq!(g["axis"]["primary_unit"], "year");
    assert_eq!(g["axis"]["shading_days"], json!([0, 6]));
    assert_eq!(g["row"]["color_by_category"], true);
    assert_eq!(
        vis["format"]["gantt_rows"],
        json!([{"path": [{"c": 4, "v": "Launch"}], "collapsed": true},
               {"path": [{"c": 4, "v": "Build"}], "color": "#E00000"}])
    );
    let r = run(
        &mut s,
        "report.render",
        json!({"page": page, "system_fonts": false}),
    );
    let note = &r["pages"][0]["visuals"][0];
    assert_eq!(note["status"], "drawn", "{note}");
}

/// The texts `report.render` draws on the Gantt's page.
fn drawn_texts(s: &mut Session, page: &str) -> Vec<String> {
    let r = run(
        s,
        "report.render",
        json!({"page": page, "system_fonts": false, "text_dump": true}),
    );
    r["pages"][0]["texts"]
        .as_array()
        .map(|t| {
            t.iter()
                .filter_map(|x| x["t"].as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_readers_expand_collapse_hides_and_shows_a_categorys_tasks_in_the_view_only() {
    let (mut s, page, v) = plan();
    let saved = s.report.as_ref().unwrap().pages[0].visuals[0].clone();
    assert!(drawn_texts(&mut s, &page).contains(&"Design".to_string()));
    let toggle = |collapsed: bool| json!({"action": "gantt_toggle", "page": page, "visual": v, "path": ["Build"], "collapsed": collapsed});
    run(&mut s, "view.interact", toggle(true));
    let vis = snapshot_visual(&s, &v);
    assert_eq!(
        vis["format"]["gantt_rows"],
        json!([{"path": [{"c": 4, "v": "Build"}], "collapsed": true}])
    );
    let texts = drawn_texts(&mut s, &page);
    assert!(texts.contains(&"Build".to_string()), "{texts:?}");
    assert!(!texts.contains(&"Design".to_string()) && !texts.contains(&"Code".to_string()));
    assert!(
        texts.contains(&"Ship".to_string()),
        "the other phase stays open: {texts:?}"
    );
    // opened again: one entry for the category, the tasks back
    run(&mut s, "view.interact", toggle(false));
    let vis = snapshot_visual(&s, &v);
    assert_eq!(
        vis["format"]["gantt_rows"],
        json!([{"path": [{"c": 4, "v": "Build"}], "collapsed": false}])
    );
    assert!(drawn_texts(&mut s, &page).contains(&"Design".to_string()));
    // the category named by another spelling is the same one, not a second entry (G369)
    let mut other = toggle(true);
    other["path"] = json!(["BUILD"]);
    run(&mut s, "view.interact", other);
    let rows = snapshot_visual(&s, &v)["format"]["gantt_rows"].clone();
    assert_eq!(rows.as_array().map(Vec::len), Some(1), "{rows}");
    assert_eq!(rows[0]["collapsed"], true);
    // the report is not changed; reset drops the reader's state
    assert_eq!(s.report.as_ref().unwrap().pages[0].visuals[0], saved);
    let state = run(&mut s, "view.interact", toggle(true))["state"].clone();
    assert_eq!(state["gantt"][0]["rows"][0]["path"], json!(["Build"]), "{state}");
    run(&mut s, "view.interact", json!({"action": "reset"}));
    assert!(snapshot_visual(&s, &v)["format"]["gantt_rows"].is_null());
    // refused: a path deeper than the categories, no state, another visual type
    for bad in [
        json!({"action": "gantt_toggle", "page": page, "visual": v, "path": ["Build", "Design"], "collapsed": true}),
        json!({"action": "gantt_toggle", "page": page, "visual": v, "path": [], "collapsed": true}),
        json!({"action": "gantt_toggle", "page": page, "visual": v, "path": [["x"]], "collapsed": true}),
        json!({"action": "gantt_toggle", "page": page, "visual": v, "path": ["Build"]}),
        json!({"action": "gantt_toggle", "page": page, "visual": v, "path": ["Build"], "collapsed": true, "nope": 1}),
    ] {
        assert!(s.execute("view.interact", &bad).is_err(), "{bad}");
    }
    let card = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "card", "x": 0, "y": 320, "width": 200, "height": 100}),
    )["visual"]
        .clone();
    assert!(
        s.execute(
            "view.interact",
            &json!({"action": "gantt_toggle", "page": page, "visual": card, "path": ["Build"], "collapsed": true}),
        )
        .is_err()
    );
}
