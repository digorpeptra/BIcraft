//! Tests of `Session::revision`, `Session::last_command` and `Session::snapshot`.

use bicraft_report::{FieldBinding, FieldRef, Page, Position, Report, Visual};
use serde_json::{Value, json};

use bicraft_engine::Session;
use bicraft_engine::SnapshotLimits;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn keys(v: &Value) -> Vec<&str> {
    let mut k: Vec<&str> = v
        .as_object()
        .unwrap_or_else(|| panic!("not an object: {v}"))
        .keys()
        .map(String::as_str)
        .collect();
    k.sort_unstable();
    k
}

/// Checks the contract's required keys are present (producers may add more).
fn has_keys(v: &Value, want: &[&str]) {
    let k = keys(v);
    for w in want {
        assert!(k.contains(w), "missing `{w}` in {v}");
    }
}

fn check_top(snap: &Value) {
    has_keys(
        snap,
        &[
            "version",
            "revision",
            "source",
            "dirty",
            "last_command",
            "model",
            "report",
            "validation",
        ],
    );
    assert_eq!(snap["version"], 1);
    has_keys(&snap["source"], &["path", "kind", "format"]);
    has_keys(&snap["dirty"], &["model", "report", "queries"]);
    has_keys(&snap["validation"], &["model", "report"]);
}

/// Sales(Amount, Product) with [Total], Product(Product), one relationship.
/// A session holding only `report`.
fn with_report(report: Report) -> Session {
    let mut s = Session::new();
    s.report = Some(report);
    s
}

fn model_session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop", "culture": "fr-FR"})),
        ("table.add", json!({"name": "Sales"})),
        ("table.add", json!({"name": "Product"})),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Product", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Product", "name": "Product", "data_type": "string"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])", "format_string": "#,0"}),
        ),
        (
            "relationship.add",
            json!({"from": "Sales[Product]", "to": "Product[Product]"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    s
}

#[test]
fn revision_bumps_only_on_mutations() {
    let mut s = Session::new();
    assert_eq!(s.revision, 0);
    assert!(s.last_command.is_none());

    run(&mut s, "model.new", json!({"name": "M"}));
    assert_eq!(s.revision, 1);
    let last = s.last_command.clone().unwrap();
    assert_eq!((last.id.as_str(), last.ok, last.error), ("model.new", true, None));
    assert!(last.at_ms > 0);

    // Read-only commands.
    run(&mut s, "model.summary", json!({}));
    run(&mut s, "model.validate", json!({}));
    run(&mut s, "dax.validate", json!({"expression": "1+1"}));
    run(&mut s, "dax.validate_query", json!({"query": "EVALUATE {1}"}));
    run(&mut s, "file.inspect", json!({}));
    assert_eq!(s.revision, 1);
    assert_eq!(s.last_command.as_ref().unwrap().id, "file.inspect");

    // Failures change nothing but are recorded.
    assert!(s.execute("table.remove", &json!({"name": "Nope"})).is_err());
    assert!(s.execute("no.such.command", &json!({})).is_err());
    assert_eq!(s.revision, 1);
    let last = s.last_command.clone().unwrap();
    assert_eq!(last.id, "no.such.command");
    assert!(!last.ok);
    assert!(last.error.unwrap().contains("unknown command"));

    // Mutations.
    run(&mut s, "table.add", json!({"name": "T"}));
    run(&mut s, "report.new", json!({}));
    assert_eq!(s.revision, 3);
    run(&mut s, "report.summary", json!({}));
    run(&mut s, "report.validate", json!({}));
    assert_eq!(s.revision, 3);

    // A batch bumps once per successful mutating step.
    let steps = vec![
        ("table.add".to_string(), json!({"name": "U"})),
        ("model.summary".to_string(), json!({})),
        ("table.add".to_string(), json!({"name": "U"})),
    ];
    assert!(s.batch(&steps).is_err());
    assert_eq!(s.revision, 4);
    assert!(!s.last_command.as_ref().unwrap().ok);
}

#[test]
fn every_command_is_classified() {
    for id in bicraft_engine::READ_ONLY_COMMANDS {
        assert!(
            bicraft_engine::find_command(id).is_some(),
            "{id} is not a command"
        );
    }
    assert!(bicraft_engine::is_mutating("measure.add"));
    assert!(!bicraft_engine::is_mutating("report.summary"));
}

#[test]
fn snapshot_of_an_empty_session() {
    let snap = Session::new().snapshot();
    check_top(&snap);
    assert_eq!(snap["revision"], 0);
    assert_eq!(
        snap["source"],
        json!({"path": null, "kind": "none", "format": null, "desktop": {
            "path": null, "unsaved": false,
            "reason": "nothing is saved yet: save the session as a .pbix or .pbip file first (file.save_as)"}})
    );
    assert_eq!(
        snap["dirty"],
        json!({"model": false, "report": false, "queries": false})
    );
    assert_eq!(snap["last_command"], Value::Null);
    assert_eq!(snap["model"], Value::Null);
    assert_eq!(snap["report"], Value::Null);
    assert_eq!(snap["validation"], json!({"model": null, "report": null}));
}

#[test]
fn snapshot_of_a_model_only_session() {
    let mut s = model_session();
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Broken", "expression": "SUM(Sales[Nope])", "force": true}),
    );
    let snap = s.snapshot();
    check_top(&snap);
    assert_eq!(snap["revision"], s.revision);
    assert_eq!(snap["dirty"]["model"], true);
    assert_eq!(snap["last_command"]["id"], "measure.add");
    assert_eq!(snap["last_command"]["ok"], true);
    assert_eq!(snap["report"], Value::Null);

    let m = &snap["model"];
    has_keys(m, &["name", "culture", "tables", "relationships"]);
    assert_eq!(m["name"], "Shop");
    assert_eq!(m["culture"], "fr-FR");
    assert!(m.get("truncated").is_none());
    let sales = &m["tables"][0];
    has_keys(sales, &["name", "hidden", "columns", "measures"]);
    assert_eq!(sales["name"], "Sales");
    assert_eq!(
        sales["columns"][0],
        json!({"name": "Amount", "data_type": "double", "format_string": null, "calculated": false, "hidden": false,
               "display_folder": null, "summarize_by": "sum", "data_category": null,
               "description": null, "sort_by_column": null})
    );
    let total = &sales["measures"][0];
    has_keys(
        total,
        &[
            "name",
            "expression",
            "format_string",
            "hidden",
            "display_folder",
            "valid",
        ],
    );
    assert_eq!(total["expression"], "SUM(Sales[Amount])");
    assert_eq!(total["format_string"], "#,0");
    assert_eq!(total["valid"], true);
    assert_eq!(sales["measures"][1]["name"], "Broken");
    assert_eq!(sales["measures"][1]["valid"], false);

    let r = &m["relationships"][0];
    has_keys(
        r,
        &[
            "from_table",
            "from_column",
            "to_table",
            "to_column",
            "active",
            "cross_filter",
            "from_cardinality",
            "to_cardinality",
        ],
    );
    assert_eq!(r["from_table"], "Sales");
    assert_eq!(r["to_column"], "Product");
    assert_eq!(r["active"], true);
    assert_eq!(r["cross_filter"], "single");
    assert_eq!(r["from_cardinality"], "many");
    assert_eq!(r["to_cardinality"], "one");

    let v = &snap["validation"]["model"];
    has_keys(v, &["valid", "invalid_count", "objects"]);
    assert_eq!(v["valid"], false);
    assert_eq!(v["invalid_count"], 1);
    let o = &v["objects"][0];
    has_keys(o, &["table", "kind", "name", "diagnostics"]);
    assert_eq!(
        (o["table"].as_str(), o["name"].as_str()),
        (Some("Sales"), Some("Broken"))
    );
    assert!(!o["diagnostics"].as_array().unwrap().is_empty());
    assert_eq!(snap["validation"]["report"], Value::Null);
}

/// The validations a snapshot keeps for the next one follow every change of the session, an
/// undo included; the stamp a server keeps a view's snapshot under moves with them, and there
/// is none while the Performance analyzer records (each snapshot is then built and recorded).
#[test]
fn kept_validations_and_the_stamp_follow_every_change() {
    let mut s = model_session();
    let invalid = |s: &Session| s.snapshot()["validation"]["model"]["invalid_count"].clone();
    assert_eq!(invalid(&s), 0);
    let stamp = s.snapshot_stamp();
    assert!(stamp.is_some());
    assert_eq!(invalid(&s), 0);
    assert_eq!(s.snapshot_stamp(), stamp, "a snapshot changes nothing");
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Nope])", "force": true}),
    );
    assert_eq!(invalid(&s), 1);
    assert_ne!(s.snapshot_stamp(), stamp);
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(invalid(&s), 0);
    run(&mut s, "perf.start", json!({}));
    assert_eq!(s.snapshot_stamp(), None);
    run(&mut s, "perf.stop", json!({}));
    assert!(s.snapshot_stamp().is_some());
}

/// A front end that shows a file before checking it: the snapshot says the checks are still to
/// do, not that nothing was found; once done, a snapshot that would leave them carries them.
#[test]
fn a_snapshot_may_leave_the_checks_to_a_later_one() {
    let mut s = model_session();
    let unchecked = SnapshotLimits {
        validate: false,
        ..SnapshotLimits::default()
    };
    let valid = |snap: &Value| snap["model"]["tables"][0]["measures"][0]["valid"].clone();
    let first = s.snapshot_with(&unchecked);
    check_top(&first);
    assert_eq!(first["validation"]["pending"], true);
    assert_eq!(first["validation"]["model"], Value::Null);
    assert_eq!(valid(&first), Value::Null, "neither valid nor invalid yet");
    assert!(bicraft_engine::watch::data_pending(&first));
    let checked = s.snapshot();
    assert_eq!(checked["validation"].get("pending"), None);
    assert_eq!(valid(&checked), true);
    assert!(!bicraft_engine::watch::data_pending(&checked));
    assert_eq!(s.snapshot_with(&unchecked)["validation"], checked["validation"]);
    // an edit makes them unknown again
    run(
        &mut s,
        "measure.set",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Nope])", "force": true}),
    );
    assert_eq!(s.snapshot_with(&unchecked)["validation"]["pending"], true);
    assert_eq!(valid(&s.snapshot()), false);
}

/// Two pages of a card and a table each, the second one shown.
fn two_pages() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Pages"}));
    let rows = r#"#table({"Product", "Amount"}, {{"A", 1}, {"B", 2}, {"C", 4}})"#;
    run(
        &mut s,
        "table.add",
        json!({"name": "Sales", "partition": {"source_type": "m", "expression": rows}}),
    );
    for (name, ty) in [("Product", "string"), ("Amount", "double")] {
        run(
            &mut s,
            "column.add",
            json!({"table": "Sales", "name": name, "data_type": ty}),
        );
    }
    for (name, expression) in [
        ("Total", "SUM(Sales[Amount])"),
        ("Mean", "AVERAGE(Sales[Amount])"),
    ] {
        run(
            &mut s,
            "measure.add",
            json!({"table": "Sales", "name": name, "expression": expression}),
        );
    }
    run(&mut s, "report.new", json!({}));
    run(&mut s, "page.add", json!({"display_name": "Second"}));
    let pages: Vec<String> = s
        .report
        .as_ref()
        .unwrap()
        .pages
        .iter()
        .map(|p| p.name.clone())
        .collect();
    // the same visual on two pages is computed once: each page has its measure
    for (page, measure) in pages.iter().zip(["[Total]", "[Mean]"]) {
        for (ty, fields) in [
            ("card", json!([{"role": "Values", "field": measure}])),
            (
                "tableEx",
                json!([{"role": "Values", "field": "Sales[Product]"}, {"role": "Values", "field": measure}]),
            ),
        ] {
            run(
                &mut s,
                "visual.add",
                json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 200, "height": 100, "fields": fields}),
            );
        }
    }
    let shown = &pages[1];
    run(&mut s, "view.interact", json!({"action": "page", "page": shown}));
    s
}

/// The visuals' data, page by page.
fn data(snap: &Value) -> Vec<Vec<Value>> {
    let list = |v: &Value| v.as_array().unwrap().clone();
    let of = |p: &Value| list(&p["visuals"]).iter().map(|v| v["data"].clone()).collect();
    list(&snap["report"]["pages"]).iter().map(of).collect()
}

/// Which of them are there.
fn computed(snap: &Value) -> Vec<Vec<bool>> {
    let there = |p: Vec<Value>| p.iter().map(|d| !d.is_null()).collect();
    data(snap).into_iter().map(there).collect()
}

/// The page the reader sees is computed without waiting for the others, whatever its place in
/// the report; a full snapshot then gives what it would have given alone.
#[test]
fn the_shown_page_is_computed_without_the_others() {
    let s = two_pages();
    let shown_first = SnapshotLimits {
        shown_page_only: true,
        ..SnapshotLimits::default()
    };
    let first = s.snapshot_with(&shown_first);
    assert_eq!(
        first["report"]["active_page"],
        first["report"]["pages"][1]["name"]
    );
    assert_eq!(computed(&first), [[false, false], [true, true]]);
    assert_eq!(bicraft_engine::watch::visuals_waiting(&first), (0, 2));
    let all = s.snapshot();
    assert_eq!(computed(&all), [[true, true], [true, true]]);
    assert_eq!(bicraft_engine::watch::visuals_waiting(&all), (0, 0));
    assert_eq!(data(&all), data(&two_pages().snapshot()));
    // computed once: a later snapshot of the shown page keeps the other pages' data
    assert_eq!(computed(&s.snapshot_with(&shown_first)), computed(&all));
}

/// Refresh visuals of a paused report computes every page once, even when the front end asks for
/// the shown page first: the others are not left paused.
#[test]
fn a_paused_reports_refresh_computes_every_page() {
    let mut s = two_pages();
    run(&mut s, "report.pause_visuals", json!({"paused": true}));
    run(&mut s, "report.refresh_visuals", json!({}));
    s.snapshot_with(&SnapshotLimits {
        shown_page_only: true,
        ..SnapshotLimits::default()
    });
    let all = s.snapshot();
    for p in all["report"]["pages"].as_array().unwrap() {
        for v in p["visuals"].as_array().unwrap() {
            assert_eq!(v["data"]["status"], "ok", "{}", v["data"]);
        }
    }
}

fn literal_title(text: &str) -> Value {
    json!({"title": [{"properties": {"text": {"expr": {"Literal": {"Value": text}}}}}]})
}

#[test]
fn snapshot_of_a_report_only_session() {
    let mut visual = Visual {
        name: "v1".into(),
        visual_type: Some("card".into()),
        position: Position {
            x: 10.0,
            y: 20.0,
            z: 1000.0,
            width: 300.0,
            height: 120.0,
            tab_order: Some(2),
        },
        fields: vec![FieldBinding {
            display_name: None,
            show_as: None,
            role: "Values".into(),
            field: FieldRef::Aggregation {
                table: "Sales".into(),
                column: "Amount".into(),
                function: "Sum".into(),
            },
        }],
        ..Default::default()
    };
    visual
        .visual_extra
        .insert("visualContainerObjects".into(), literal_title("'It''s total'"));
    let s = with_report(Report {
        pages: vec![Page {
            name: "p1".into(),
            display_name: "Overview".into(),
            width: 1280.0,
            height: 720.0,
            visibility: Some("HiddenInViewMode".into()),
            visuals: vec![visual],
            ..Default::default()
        }],
        ..Default::default()
    });
    let snap = s.snapshot();
    check_top(&snap);
    assert_eq!(snap["model"], Value::Null);
    assert_eq!(snap["validation"]["model"], Value::Null);
    let r = &snap["report"];
    has_keys(r, &["active_page", "pages"]);
    assert_eq!(r["active_page"], "p1");
    let p = &r["pages"][0];
    has_keys(
        p,
        &["name", "display_name", "width", "height", "hidden", "visuals"],
    );
    assert_eq!(p["display_name"], "Overview");
    assert_eq!(p["width"], 1280.0);
    assert_eq!(p["hidden"], true);
    let v = &p["visuals"][0];
    has_keys(
        v,
        &[
            "name",
            "type",
            "x",
            "y",
            "z",
            "width",
            "height",
            "tab_order",
            "title",
            "parent_group",
            "hidden",
            "fields",
            "issues",
        ],
    );
    assert_eq!(v["type"], "card");
    assert_eq!((v["x"].as_f64(), v["y"].as_f64()), (Some(10.0), Some(20.0)));
    assert_eq!(v["tab_order"], 2);
    assert_eq!(v["title"], "It's total");
    assert_eq!(
        v["fields"][0],
        json!({"role": "Values", "kind": "aggregation", "table": "Sales", "name": "Amount",
               "function": "Sum", "text": "Sum(Sales[Amount])", "label": "Sum of Amount",
               "ref": "Sum of Amount"})
    );
    assert_eq!(v["auto_title"], "Sum of Amount");
    assert_eq!(v["issues"], json!([]));
    let val = &snap["validation"]["report"];
    has_keys(val, &["valid", "error_count", "warning_count", "issues"]);
    assert_eq!(val["checked_against_model"], false);
}

#[test]
fn snapshot_of_a_model_and_report_session() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let good = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    );
    let bad = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "tableEx", "x": 300, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "Sales[Nope]"}], "force": true}),
    );
    let snap = s.snapshot();
    check_top(&snap);
    assert_eq!(
        snap["dirty"],
        json!({"model": true, "report": true, "queries": false})
    );
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap();
    let find = |name: &Value| {
        visuals
            .iter()
            .find(|v| v["name"] == *name)
            .unwrap_or_else(|| panic!("no visual {name}"))
    };
    let good = find(&good["visual"]);
    assert_eq!(good["fields"][0]["kind"], "measure");
    assert_eq!(good["fields"][0]["table"], "Sales");
    assert_eq!(good["fields"][0]["text"], "[Total]");
    assert_eq!(good["issues"], json!([]));
    let bad = find(&bad["visual"]);
    let issue = &bad["issues"][0];
    assert_eq!(issue["severity"], "error");
    assert!(issue["message"].as_str().unwrap().contains("Nope"), "{issue}");
    let val = &snap["validation"]["report"];
    assert_eq!(val["valid"], false);
    assert_eq!(val["checked_against_model"], true);
    assert!(val["error_count"].as_u64().unwrap() >= 1);

    // Saving as a project sets the source and clears the dirty flags.
    let tmp = crate::tempdir::TempDir::new("engine-snapshot");
    let dir = tmp.path();
    let before = s.revision;
    run(&mut s, "project.new", json!({"dir": dir, "name": "Shop"}));
    assert_eq!(s.revision, before + 1);
    let snap = s.snapshot();
    assert_eq!(snap["source"]["kind"], "project");
    assert_eq!(snap["source"]["format"], "pbip-tmdl");
    assert_eq!(
        snap["dirty"],
        json!({"model": false, "report": false, "queries": false})
    );
}

#[test]
fn snapshot_caps_lists_and_flags_truncation() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    for i in 0..3 {
        run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "card", "x": i * 10, "y": 0, "width": 5, "height": 5,
                   "fields": [{"role": "Values", "field": "[Total]"}, {"role": "Values", "field": "Sales[Nope]"}],
                   "force": true}),
        );
    }
    run(&mut s, "page.add", json!({"display_name": "Second"}));
    let limits = SnapshotLimits {
        tables: 1,
        columns_per_table: 1,
        measures_per_table: 0,
        relationships: 0,
        pages: 1,
        visuals_per_page: 2,
        fields_per_visual: 1,
        validation_issues: 1,
        expression_chars: 3,
        ..SnapshotLimits::default()
    };
    let snap = s.snapshot_with(&limits);
    let m = &snap["model"];
    assert_eq!(m["truncated"], true);
    assert_eq!(m["tables"].as_array().unwrap().len(), 1);
    assert_eq!(m["relationships"], json!([]));
    assert_eq!(m["tables"][0]["truncated"], true);
    assert_eq!(m["tables"][0]["columns"].as_array().unwrap().len(), 1);
    let r = &snap["report"];
    assert_eq!(r["truncated"], true);
    assert_eq!(r["pages"].as_array().unwrap().len(), 1);
    assert_eq!(r["pages"][0]["truncated"], true);
    assert_eq!(r["pages"][0]["visuals"].as_array().unwrap().len(), 2);
    assert_eq!(r["pages"][0]["visuals"][0]["truncated"], true);
    assert_eq!(r["pages"][0]["visuals"][0]["fields"].as_array().unwrap().len(), 1);
    let v = &snap["validation"]["report"];
    assert_eq!(v["truncated"], true);
    assert_eq!(v["issues"].as_array().unwrap().len(), 1);

    // Long expressions are cut.
    let limits = SnapshotLimits {
        expression_chars: 3,
        ..SnapshotLimits::default()
    };
    let total = &s.snapshot_with(&limits)["model"]["tables"][0]["measures"][0];
    assert_eq!(total["expression"], "SUM");
    assert_eq!(total["expression_truncated"], true);
    // The default caps leave this session alone.
    let full = s.snapshot();
    assert!(full["model"].get("truncated").is_none());
    assert!(full["report"].get("truncated").is_none());
}

#[test]
fn big_reports_skip_the_schema_check() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let snap = s.snapshot();
    assert_eq!(snap["validation"]["report"]["schema_checked"], true);
    let limits = SnapshotLimits {
        schema_check_visuals: 0,
        ..SnapshotLimits::default()
    };
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 5, "height": 5}),
    );
    let snap = s.snapshot_with(&limits);
    assert_eq!(snap["validation"]["report"]["schema_checked"], false);
    // The command always checks schemas.
    assert_eq!(run(&mut s, "report.validate", json!({}))["schema_checked"], true);
}

/// Timing on a real file (local only; skipped without `BICRAFT_TESTDATA`), as read and with its
/// pages repeated to 100+. Run in release to check the < 50 ms budget:
/// `cargo test -p bicraft-engine-tests --release snapshot_timing -- --nocapture`.
#[test]
fn snapshot_timing_on_real_files() {
    let Some(root) = bicraft_env::var_os("BICRAFT_TESTDATA") else {
        eprintln!("BICRAFT_TESTDATA unset: skipping");
        return;
    };
    let path = std::path::Path::new(&root).join("sample1").join("report.pbix");
    if !path.exists() {
        eprintln!("{} missing: skipping", path.display());
        return;
    }
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let time = |s: &Session| {
        let _ = s.snapshot();
        let n = 5u32;
        let start = std::time::Instant::now();
        let mut bytes = 0;
        for _ in 0..n {
            bytes = serde_json::to_string(&s.snapshot()).unwrap().len();
        }
        (start.elapsed() / n, bytes)
    };
    let pages = |s: &Session| s.report.as_ref().map_or(0, |r| r.pages.len());
    let (each, bytes) = time(&s);
    eprintln!(
        "snapshot of sample1 ({} pages): {each:?} per call (incl. serialization), {bytes} bytes",
        pages(&s)
    );
    if let Some(r) = s.report.as_mut()
        && !r.pages.is_empty()
    {
        let original = r.pages.clone();
        let mut i = 0;
        while r.pages.len() < 100 {
            for p in &original {
                i += 1;
                let mut p = p.clone();
                p.name = format!("{}{i}", p.name);
                p.display_name = format!("{} {i}", p.display_name);
                r.pages.push(p);
            }
        }
        let (each, bytes) = time(&s);
        eprintln!(
            "snapshot of sample1 x{} pages: {each:?} per call, {bytes} bytes",
            pages(&s)
        );
    }
}

// ---------------------------------------------------------------------------------------------
// M8.2: theme, page background, visual format, visual data
// ---------------------------------------------------------------------------------------------

fn lit(v: &str) -> Value {
    json!({"expr": {"Literal": {"Value": v}}})
}

fn solid(v: &str) -> Value {
    json!({"solid": {"color": lit(v)}})
}

#[test]
fn snapshot_theme_background_and_format() {
    let custom = json!({
        "name": "Shop theme",
        "dataColors": ["#112233", "#445566", "#778899"],
        "foreground": "#101010",
        "textClasses": {"label": {"fontFace": "'Segoe UI Semibold', wf_segoe-ui_semibold", "fontSize": 11}},
        "visualStyles": {
            "*": {"*": {"border": [{"show": true, "radius": 4}], "title": [{"fontSize": 13}],
                        "categoryAxis": [{"fontSize": 14, "gridlineShow": false}]}},
            "clusteredColumnChart": {"*": {"valueAxis": [{"fontSize": 11}]}},
            "page": {"*": {"background": [{"color": {"solid": {"color": "#EEEEEE"}}, "transparency": 0}]}}
        }
    });
    let mut themed = Visual {
        name: "v1".into(),
        visual_type: Some("clusteredColumnChart".into()),
        ..Default::default()
    };
    themed.visual_extra.insert(
        "visualContainerObjects".into(),
        json!({
            "title": [{"properties": {"show": lit("true"), "fontSize": lit("14D"), "alignment": lit("'center'"),
                                      "fontColor": {"solid": {"color": {"expr": {"ThemeDataColor": {"ColorId": 3, "Percent": 0}}}}}}}],
            "background": [{"properties": {"show": lit("false"), "color": solid("'#FAFAFA'"), "transparency": lit("50D")}}]
        }),
    );
    themed.visual_extra.insert(
        "objects".into(),
        json!({"labels": [{"properties": {"show": lit("true")}}],
               "legend": [{"properties": {"show": lit("true"), "position": lit("'Top'")}}],
               "valueAxis": [{"properties": {"fontSize": lit("12D")}}]}),
    );
    let plain = Visual {
        name: "v2".into(),
        visual_type: Some("textbox".into()),
        ..Default::default()
    };
    let mut page = Page {
        name: "p1".into(),
        display_name: "One".into(),
        width: 1280.0,
        height: 720.0,
        visuals: vec![themed, plain],
        ..Default::default()
    };
    let second = Page {
        name: "p2".into(),
        display_name: "Two".into(),
        ..page.clone()
    };
    page.extra.insert(
        "objects".into(),
        json!({"background": [{"properties": {"color": solid("'#F3F2F1'"), "transparency": lit("0D")}}]}),
    );
    let s = with_report(Report {
        pages: vec![page, second],
        theme_collection: Some(json!({
            "baseTheme": {"name": "CY24SU10", "reportVersionAtImport": "5.61", "type": "SharedResources"},
            "customTheme": {"name": "Shop.json", "reportVersionAtImport": "5.61", "type": "RegisteredResources"}
        })),
        resources: vec![bicraft_report::Resource {
            path: "StaticResources/RegisteredResources/Shop.json".into(),
            bytes: custom.to_string().into_bytes(),
        }],
        ..Default::default()
    });
    let snap = s.snapshot();
    let r = &snap["report"];
    let theme = &r["theme"];
    assert_eq!(theme["name"], "Shop theme");
    assert_eq!(theme["data_colors"], json!(["#112233", "#445566", "#778899"]));
    assert_eq!(theme["foreground"], "#101010");
    // not set by the custom theme: the built-in default for the base theme
    assert_eq!(theme["background"], "#FFFFFF");
    assert_eq!(theme["font_family"], "Segoe UI Semibold");
    assert_eq!(theme["font_size"], 11);
    let p1 = &r["pages"][0];
    assert_eq!(p1["background"], "#F3F2F1");
    // a page without its own background takes the theme's page style
    assert_eq!(r["pages"][1]["background"], "#EEEEEE");
    let f = &p1["visuals"][0]["format"];
    assert_eq!(
        f["title"],
        json!({"show": true, "font_size": 14, "alignment": "center", "color": "#445566"})
    );
    assert_eq!(
        f["background"],
        json!({"show": false, "color": "#FAFAFA", "transparency": 50})
    );
    assert_eq!(f["border"], json!({"show": true, "radius": 4}));
    assert_eq!(f["data_labels"], true);
    assert_eq!(f["legend"], json!({"show": true, "position": "top"}));
    // axis label sizes: the visual's own only (Desktop 2.158 ignores the theme's, `*` or per type)
    assert_eq!(f["x_axis"], json!({"gridlines": false}));
    assert_eq!(f["y_axis"]["font_size"], 12);
    // theme defaults apply to every visual
    assert_eq!(p1["visuals"][1]["format"]["border"]["show"], true);
    // visuals without fields carry no data
    assert_eq!(p1["visuals"][0]["data"], Value::Null);

    // no theme collection: theme null
    let bare = with_report(Report::default());
    assert_eq!(bare.snapshot()["report"]["theme"], Value::Null);
}

#[test]
fn a_custom_theme_without_base_sets_the_axis_label_sizes() {
    // Desktop 2.160.1233.0 drew a custom theme's `*` categoryAxis and valueAxis fontSize (14 and
    // 6 pt) when the report has no base theme; a visual's own size still wins
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    // no base theme (report.new names one)
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    run(
        &mut s,
        "theme.customize",
        json!({"name": "Probe", "styles": [
            {"visual_type": "*", "object": "categoryAxis", "property": "fontSize", "value": 14},
            {"visual_type": "*", "object": "valueAxis", "property": "fontSize", "value": 6}]}),
    );
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut names = Vec::new();
    for own in [None, Some(10)] {
        let mut objects = Vec::new();
        if let Some(size) = own {
            objects.push(json!({"object": "categoryAxis", "property": "fontSize", "value": size}));
        }
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": "lineChart", "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": [{"role": "Category", "field": "Product[Product]"}, {"role": "Y", "field": "[Total]"}]}),
        );
        if !objects.is_empty() {
            run(
                &mut s,
                "visual.format",
                json!({"page": page, "visual": v["visual"], "objects": objects}),
            );
        }
        names.push(v["visual"].clone());
    }
    let snap = s.snapshot();
    let format = |name: &Value| {
        snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == *name)
            .unwrap()["format"]
            .clone()
    };
    let themed = format(&names[0]);
    assert_eq!(themed["x_axis"]["font_size"], 14, "{themed}");
    assert_eq!(themed["y_axis"]["font_size"], 6, "{themed}");
    let own = format(&names[1]);
    assert_eq!(own["x_axis"]["font_size"], 10, "{own}");
}

/// Power BI Desktop 2.161 on a custom theme over Fluent2-CY26SU11 (G334): the theme's `*` axis
/// sizes count, a visual type's own entry first, and its `*` valueAxis gridlineShow does not bring
/// gridlines to a visual whose own value axis is off; the visual's own gridlineShow does.
#[test]
fn a_custom_theme_over_fluent2_sets_axis_sizes_and_no_gridlines_without_the_axis() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    run(
        &mut s,
        "theme.customize",
        json!({"name": "Probe", "styles": [
            {"visual_type": "*", "object": "categoryAxis", "property": "fontSize", "value": 10.5},
            {"visual_type": "lineChart", "object": "categoryAxis", "property": "fontSize", "value": 13},
            {"visual_type": "*", "object": "valueAxis", "property": "gridlineShow", "value": true}]}),
    );
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut format = |ty: &str, axis: &[(&str, bool)]| {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": [{"role": "Category", "field": "Product[Product]"}, {"role": "Y", "field": "[Total]"}]}),
        );
        for (property, value) in axis {
            run(
                &mut s,
                "visual.format",
                json!({"page": page, "visual": v["visual"],
                       "objects": [{"object": "valueAxis", "property": property, "value": value}]}),
            );
        }
        let snap = s.snapshot();
        snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == v["visual"])
            .unwrap()["format"]
            .clone()
    };
    let shown = format("clusteredColumnChart", &[]);
    assert_eq!(shown["x_axis"]["font_size"], 10.5, "{shown}");
    assert_eq!(shown["y_axis"]["gridlines"], true, "{shown}");
    assert_eq!(format("lineChart", &[])["x_axis"]["font_size"], 13);
    let off = format("clusteredColumnChart", &[("show", false)]);
    assert_eq!(off["y_axis"]["gridlines"], Value::Null, "{off}");
    let own = format("clusteredColumnChart", &[("show", false), ("gridlineShow", true)]);
    assert_eq!(own["y_axis"]["gridlines"], true, "{own}");
}

/// A report naming Desktop's Fluent 2 base theme without its file (as `report.new` writes it)
/// takes the look Power BI Desktop 2.160.1233.0 drew for it (tests/desktop/fluent2_drawn.json):
/// frames, title and subtitle, axis and legend colours, card, table and slicer text, page
/// background, and (tests/desktop/fluent2_parts.json in bicraft-render) smooth 3 px lines (Desktop
/// 2.161.732.0), a table header of regular weight and the `fluent2` flag the renderer draws tables
/// and slicers by; a report without a theme stays classic (theme null).
#[test]
fn a_fluent2_base_theme_named_without_its_file_takes_desktops_drawn_values() {
    let drawn: Value = serde_json::from_str(include_str!("../desktop/fluent2_drawn.json")).unwrap();
    let parts: Value =
        serde_json::from_str(include_str!("../../../render/tests/desktop/fluent2_parts.json")).unwrap();
    let pt = |px: &Value| (px.as_f64().unwrap() * 0.75 * 100.0).round() / 100.0;
    let num = |v: &Value| (v.as_f64().unwrap() * 100.0).round() / 100.0;
    let upper = |v: &Value| v.as_str().unwrap_or_default().to_ascii_uppercase();
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut names = Vec::new();
    for (ty, role) in [
        ("clusteredColumnChart", "Y"),
        ("card", "Values"),
        ("tableEx", "Values"),
        ("slicer", "Values"),
        ("textbox", ""),
        ("lineChart", "Y"),
    ] {
        let fields = if role.is_empty() {
            json!([])
        } else if ty == "slicer" {
            json!([{"role": role, "field": "Product[Product]"}])
        } else {
            json!([{"role": role, "field": "[Total]"}])
        };
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200, "fields": fields}),
        );
        names.push(v["visual"].clone());
    }
    let snap = s.snapshot();
    let p = &snap["report"]["pages"][0];
    let format = |name: &Value| {
        p["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == *name)
            .unwrap()["format"]
            .clone()
    };
    assert_eq!(upper(&p["background"]), drawn["page_background"], "{p}");
    let chart = format(&names[0]);
    let frame = &drawn["frame"];
    assert_eq!(upper(&chart["background"]["color"]), frame["background"]);
    assert_eq!(upper(&chart["border"]["color"]), frame["border"]);
    assert_eq!(chart["border"]["show"], true);
    assert_eq!(num(&chart["border"]["radius"]), num(&frame["radius_px"]));
    for side in ["top", "bottom", "left", "right"] {
        assert_eq!(
            num(&chart["padding"][side]),
            num(&frame["padding_px"][side]),
            "{side}"
        );
    }
    assert_eq!(num(&chart["title"]["font_size"]), pt(&drawn["title"]["size_px"]));
    assert_eq!(upper(&chart["title"]["color"]), drawn["title"]["color"]);
    assert_eq!(chart["subtitle"]["show"], drawn["subtitle"]["shown"]);
    assert_eq!(
        num(&chart["subtitle"]["font_size"]),
        pt(&drawn["subtitle"]["size_px"])
    );
    assert_eq!(upper(&chart["subtitle"]["color"]), drawn["subtitle"]["color"]);
    for axis in ["x_axis", "y_axis"] {
        assert_eq!(
            upper(&chart[axis]["labels_color"]),
            drawn["axis_labels"]["color"],
            "{axis}"
        );
        assert_eq!(
            upper(&chart[axis]["gridline_color"]),
            drawn["gridlines"],
            "{axis}"
        );
    }
    assert_eq!(upper(&chart["legend"]["labels_color"]), drawn["legend"]["color"]);
    let colors: Vec<String> = snap["report"]["theme"]["data_colors"]
        .as_array()
        .unwrap()
        .iter()
        .take(8)
        .map(upper)
        .collect();
    assert_eq!(json!(colors), drawn["data_colors"]);
    let card = format(&names[1]);
    assert_eq!(
        num(&card["labels"]["font_size"]),
        pt(&drawn["card"]["value_px"]),
        "{card}"
    );
    assert_eq!(upper(&card["labels"]["color"]), drawn["card"]["value_color"]);
    assert_eq!(
        num(&card["category_labels"]["font_size"]),
        pt(&drawn["card"]["label_px"])
    );
    assert_eq!(
        upper(&card["category_labels"]["color"]),
        drawn["card"]["label_color"]
    );
    let slicer = format(&names[3]);
    assert_eq!(slicer["background"]["show"], drawn["slicer"]["frame"], "{slicer}");
    assert_eq!(slicer["border"]["show"], drawn["slicer"]["frame"]);
    assert_eq!(
        num(&slicer["slicer_header"]["font_size"]),
        pt(&drawn["slicer"]["header_px"])
    );
    assert_eq!(
        num(&slicer["slicer_items"]["font_size"]),
        pt(&drawn["slicer"]["items_px"])
    );
    let text = format(&names[4]);
    assert_eq!(text["background"]["show"], drawn["textbox"]["frame"], "{text}");
    let line = format(&names[5]);
    assert_eq!(line["lines"]["chart_type"], parts["lines"]["default"], "{line}");
    assert_eq!(line["lines"]["width"], parts["lines"]["width_px"], "{line}");
    let table = format(&names[2]);
    let bold = table["table"]["header"]["bold"].as_bool().unwrap_or(true);
    assert_eq!(bold, parts["table"]["header"]["weight"] == 700, "{table}");
    assert_eq!(snap["report"]["theme"]["fluent2"], true);

    // no theme collection: still the classic look
    s.report.as_mut().unwrap().theme_collection = Some(json!({}));
    assert_eq!(s.snapshot()["report"]["theme"], Value::Null);
}

/// A dark theme over the Fluent 2 base theme: the texts and grids Microsoft Learn ties to the
/// structural colour classes take the theme's (`foreground`, `foregroundNeutralSecondary`, the
/// `title` text class, `background`) instead of Fluent 2's measured greys and white table rows,
/// and the snapshot lists the classes the theme set for the renderer.
#[test]
fn a_dark_theme_over_fluent2_colours_texts_and_grids_by_its_classes() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let mut names = Vec::new();
    for (ty, role, field) in [
        ("clusteredColumnChart", "Y", "[Total]"),
        ("card", "Values", "[Total]"),
        ("tableEx", "Values", "[Total]"),
        ("slicer", "Values", "Product[Product]"),
    ] {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": ty, "x": 0, "y": 0, "width": 300, "height": 200,
                   "fields": [{"role": role, "field": field}]}),
        );
        names.push(v["visual"].clone());
    }
    let light = s.snapshot();
    run(&mut s, "theme.set", json!({"builtin": "dusk"}));
    let snap = s.snapshot();
    let theme = &snap["report"]["theme"];
    let class = |k: &str| theme["color_classes"][k].as_str().unwrap().to_ascii_uppercase();
    let (fg, secondary, back) = (
        class("foreground"),
        class("foreground_neutral_secondary"),
        class("background"),
    );
    assert_ne!(fg, secondary);
    let format = |snap: &Value, name: &Value| {
        snap["report"]["pages"][0]["visuals"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["name"] == *name)
            .unwrap()["format"]
            .clone()
    };
    let upper = |v: &Value| v.as_str().unwrap_or_default().to_ascii_uppercase();
    let chart = format(&snap, &names[0]);
    let title = upper(&theme["text_classes"]["title"]["color"]);
    assert_eq!(upper(&chart["title"]["color"]), title, "{chart}");
    assert_ne!(
        upper(&chart["title"]["color"]),
        upper(&format(&light, &names[0])["title"]["color"]),
        "the title changes with the theme"
    );
    assert_eq!(upper(&chart["subtitle"]["color"]), secondary);
    for axis in ["x_axis", "y_axis"] {
        assert_eq!(upper(&chart[axis]["labels_color"]), secondary, "{axis}");
    }
    assert_eq!(upper(&chart["legend"]["labels_color"]), secondary);
    let card = format(&snap, &names[1]);
    assert_eq!(upper(&card["labels"]["color"]), fg, "{card}");
    assert_eq!(upper(&card["category_labels"]["color"]), secondary);
    // the table's text in the foreground on the theme's background, never on white rows
    let table = format(&snap, &names[2]);
    let cells = table["table"].to_string().to_ascii_uppercase();
    assert!(cells.contains(&fg) && cells.contains(&back), "{table}");
    assert!(!cells.contains("#FFFFFF"), "{table}");
    let slicer = format(&snap, &names[3]);
    assert_eq!(upper(&slicer["slicer_items"]["color"]), fg, "{slicer}");
    assert_eq!(upper(&slicer["slicer_header"]["color"]), fg);
    // without a theme file, no class is listed: the renderer keeps the look's own colours
    assert!(light["report"]["theme"].get("color_classes").is_none());
}

/// A theme file may name its colour classes by level (`firstLevelElements`…): they count as the newer names,
/// and a visual's frame on a dark background is not Desktop's light grey.
#[test]
fn a_themes_classes_are_read_under_their_level_names() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let add = json!({"page": page, "visual_type": "clusteredColumnChart", "x": 0, "y": 0, "width": 300, "height": 200,
                     "fields": [{"role": "Y", "field": "[Total]"}]});
    run(&mut s, "visual.add", add);
    let under = |s: &mut Session, theme: Value| {
        run(s, "theme.set", json!({"theme": theme}));
        let snap = s.snapshot();
        let theme = snap["report"]["theme"]["color_classes"].clone();
        let format = snap["report"]["pages"][0]["visuals"][0]["format"].clone();
        (theme, format)
    };
    let newer = json!({"name": "Night", "background": "#101418", "foreground": "#F0F2F7",
        "foregroundNeutralSecondary": "#C3C8D6", "backgroundLight": "#30343C",
        "foregroundNeutralTertiary": "#A0A6B4", "backgroundNeutral": "#40444C"});
    let levels = json!({"name": "Night", "background": "#101418", "firstLevelElements": "#F0F2F7",
        "secondLevelElements": "#C3C8D6", "thirdLevelElements": "#30343C",
        "fourthLevelElements": "#A0A6B4", "secondaryBackground": "#40444C"});
    let light = under(&mut s, json!({"name": "Day"})).1;
    let (classes, format) = under(&mut s, newer);
    assert_eq!(
        classes.as_object().map(serde_json::Map::len),
        Some(6),
        "{classes}"
    );
    assert_eq!(under(&mut s, levels), (classes, format.clone()));
    assert_ne!(format["border"]["color"], light["border"]["color"], "{format}");
}

/// A theme styles the buttons of a navigator, state by state, under what the navigator sets itself.
#[test]
fn a_themes_navigator_styles_reach_its_buttons() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let nav =
        json!({"page": page, "visual_type": "pageNavigator", "x": 0, "y": 0, "width": 300, "height": 60});
    let nav = run(&mut s, "visual.add", nav)["visual"].clone();
    let own = json!([{"object": "fill", "property": "transparency", "value": 30, "state": "selected"}]);
    run(
        &mut s,
        "visual.format",
        json!({"page": page, "visual": nav, "objects": own}),
    );
    let solid = |c: &str| json!({"solid": {"color": c}});
    let theme = json!({"name": "Nav", "visualStyles": {"pageNavigator": {"*": {
        "fill": [{"$id": "default", "show": true, "fillColor": solid("#102030")},
                 {"$id": "selected", "fillColor": solid("#405060"), "transparency": 80}],
        "text": [{"$id": "hover", "bold": true, "fontSize": 14}],
        "shape": [{"$id": "default", "tileShape": "pill"}]}}}});
    run(&mut s, "theme.set", json!({"theme": theme}));
    let n = s.snapshot()["report"]["pages"][0]["visuals"][0]["navigator"].clone();
    let styles = &n["styles"];
    assert_eq!(styles["default"]["fill"], "#102030", "{n}");
    assert_eq!(styles["default"]["show_fill"], true);
    assert_eq!(styles["selected"]["fill"], "#405060");
    assert_eq!(styles["selected"]["fill_transparency"], 30, "its own first");
    assert_eq!(
        (&styles["hover"]["bold"], &styles["hover"]["font_size"]),
        (&json!(true), &json!(14))
    );
    assert_eq!(n["shape"]["tile"], "pill");
}

#[test]
fn snapshot_carries_visual_data() {
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "card", "x": 0, "y": 0, "width": 200, "height": 100,
               "fields": [{"role": "Values", "field": "[Total]"}]}),
    );
    let snap = s.snapshot();
    let visual = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == v["visual"])
        .unwrap();
    // the tables have no partition: no data, and the reason says why
    assert_eq!(visual["data"]["status"], "unavailable", "{visual}");
    assert!(visual["data"]["reason"].is_string());
}

/// The data preview on a real file (local only; skipped without `BICRAFT_TESTDATA`). Prints
/// counts and timings only. Run in release for meaningful timings:
/// `cargo test -p bicraft-engine-tests --release snapshot_data_on_real -- --nocapture`.
#[test]
fn snapshot_data_on_real_files() {
    let Some(root) = bicraft_env::var_os("BICRAFT_TESTDATA") else {
        eprintln!("BICRAFT_TESTDATA unset: skipping");
        return;
    };
    let path = std::path::Path::new(&root).join("sample1").join("report.pbix");
    if !path.exists() {
        eprintln!("{} missing: skipping", path.display());
        return;
    }
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path}));
    let tally = |snap: &Value| {
        let mut counts: std::collections::BTreeMap<String, usize> = Default::default();
        let mut reasons: std::collections::BTreeMap<String, usize> = Default::default();
        let mut rows = 0usize;
        for p in snap["report"]["pages"].as_array().unwrap() {
            for v in p["visuals"].as_array().unwrap() {
                let d = &v["data"];
                let status = d["status"].as_str().unwrap_or("none").to_string();
                if let Some(r) = d["rows"].as_array() {
                    rows += r.len();
                }
                if let Some(reason) = d["reason"].as_str() {
                    // the reason's shape only: names are client material
                    let shape: String = reason
                        .split(['\'', '[', ']'])
                        .step_by(2)
                        .collect::<Vec<_>>()
                        .join("...");
                    *reasons.entry(format!("{status}: {shape}")).or_default() += 1;
                }
                *counts.entry(status).or_default() += 1;
            }
        }
        (counts, reasons, rows)
    };
    let start = std::time::Instant::now();
    let first = s.snapshot();
    let t_first = start.elapsed();
    let start = std::time::Instant::now();
    let second = s.snapshot();
    let t_second = start.elapsed();
    let (counts, reasons, rows) = tally(&second);
    eprintln!(
        "data on sample1: first snapshot {t_first:?}, cached {t_second:?}; statuses {counts:?}; {rows} rows"
    );
    for (r, n) in &reasons {
        eprintln!("  {n} x {r}");
    }
    let theme = &first["report"]["theme"];
    assert!(theme.is_object(), "the sample has a theme");
    eprintln!(
        "theme: {} data colors; pages with a background: {}; visuals with a format: {}",
        theme["data_colors"].as_array().map_or(0, Vec::len),
        first["report"]["pages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["background"].is_string())
            .count(),
        first["report"]["pages"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|p| p["visuals"].as_array().unwrap())
            .filter(|v| v["format"].is_object())
            .count()
    );
    assert!(
        counts.get("ok").copied().unwrap_or(0) > 0,
        "some visuals evaluate"
    );
    assert_eq!(counts.get("error"), None, "no visual fails: {reasons:?}");

    // an edit that touches no data keeps the cached results
    let page = first["report"]["pages"][0]["name"].clone();
    let visual = first["report"]["pages"][0]["visuals"][0]["name"].clone();
    run(
        &mut s,
        "visual.set_position",
        json!({"page": page, "visual": visual, "x": 1, "y": 1}),
    );
    let start = std::time::Instant::now();
    let after = s.snapshot();
    eprintln!("snapshot after a visual move: {:?}", start.elapsed());
    assert_eq!(tally(&after).0, counts);
}

/// Pages carry their type as page.set_type names it (the app's page tabs keep it when they hide
/// or show a page).
#[test]
fn pages_carry_their_type() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    run(&mut s, "report.new", json!({}));
    let first = s.report.as_ref().unwrap().pages[0].name.clone();
    run(&mut s, "page.add", json!({"display_name": "Tip"}));
    run(&mut s, "page.set_type", json!({"page": "Tip", "type": "tooltip"}));
    let snap = s.snapshot();
    let pages = snap["report"]["pages"].as_array().unwrap();
    assert_eq!(pages[0]["name"], first);
    assert_eq!(pages[0]["page_type"], "report");
    assert_eq!(pages[1]["page_type"], "tooltip");
}

/// The names the parameters forms pick from (docs/dev/interface.md, "Names and lists for the forms and the panes").
#[test]
fn the_snapshot_names_the_objects_the_forms_pick() {
    let mut s = model_session();
    for (id, p) in [
        (
            "hierarchy.add",
            json!({"table": "Product", "name": "Products", "levels": ["Product"]}),
        ),
        ("calculation_group.add", json!({"name": "Time"})),
        (
            "calculation_item.add",
            json!({"group": "Time", "name": "Current", "expression": "SELECTEDMEASURE()"}),
        ),
        ("role.add", json!({"name": "Readers"})),
        ("culture.add", json!({"name": "de-DE"})),
        (
            "expression.add",
            json!({"name": "Root", "expression": "\"C:\\data\""}),
        ),
        ("report.new", json!({})),
        (
            "report_measure.add",
            json!({"table": "Sales", "name": "Twice", "expression": "[Total] * 2"}),
        ),
    ] {
        run(&mut s, id, p);
    }
    let snap = s.snapshot();
    let m = &snap["model"];
    let table = |n: &str| {
        m["tables"]
            .as_array()
            .unwrap()
            .iter()
            .find(|t| t["name"] == n)
            .unwrap_or_else(|| panic!("no table {n}"))
            .clone()
    };
    assert_eq!(table("Product")["hierarchies"], json!(["Products"]));
    assert!(
        table("Sales").get("hierarchies").is_none(),
        "only tables that have some"
    );
    assert_eq!(table("Time")["calculation_items"], json!(["Current"]));
    assert!(
        table("Sales").get("calculation_items").is_none(),
        "only calculation groups"
    );
    assert_eq!(table("Time")["partitions"].as_array().unwrap().len(), 1);
    assert_eq!(m["roles"], json!(["Readers"]));
    assert!(
        m["cultures"].as_array().unwrap().contains(&json!("de-DE")),
        "{}",
        m["cultures"]
    );
    assert_eq!(m["expressions"], json!(["Root"]));
    assert_eq!(
        snap["report"]["measures"],
        json!([{"table": "Sales", "name": "Twice"}])
    );
    assert!(
        m["relationships"][0]["name"].is_string(),
        "relationships carry their names"
    );
}

/// The render test report's capture (Power BI Desktop 2.161.732.0, bicraft-render's
/// tests/desktop/rendertest.json): under the Fluent 2 base theme a page navigator has no frame
/// and its buttons start at the visual's edge, and the theme's good and bad colours (a met KPI,
/// a waterfall's increases and decreases) are the ones Desktop drew.
#[test]
fn a_fluent2_base_theme_gives_desktops_navigator_frame_and_sentiment_colours() {
    let rec: Value =
        serde_json::from_str(include_str!("../../../render/tests/desktop/rendertest.json")).unwrap();
    let fluent = rec["themes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "fluent2")
        .unwrap();
    let upper = |v: &Value| v.as_str().unwrap_or_default().to_ascii_uppercase();
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let v = run(
        &mut s,
        "visual.add",
        json!({"page": page, "visual_type": "pageNavigator", "x": 0, "y": 0, "width": 600, "height": 60}),
    );
    let snap = s.snapshot();
    let theme = &snap["report"]["theme"];
    assert_eq!(upper(&theme["good"]), fluent["good"], "{theme}");
    assert_eq!(upper(&theme["bad"]), fluent["bad"], "{theme}");
    let nav = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["name"] == v["visual"])
        .unwrap()["format"]
        .clone();
    assert_eq!(nav["background"]["show"], false, "{nav}");
    assert_eq!(nav["border"]["show"], false, "{nav}");
    for side in ["top", "bottom", "left", "right"] {
        assert_eq!(nav["padding"][side].as_f64(), Some(0.0), "{side}: {nav}");
    }
}

/// The render test report's capture (Power BI Desktop 2.161.732.0, bicraft-render's
/// tests/desktop/rendertest.json `fluent2_marks`): under the Fluent 2 base theme the areas' and
/// the combos' lines are smooth and 3 px, pies and donuts show their legend at the right with
/// "value (percent)" labels, and shapes and buttons have no frame, a button filled #0E71CC with
/// white text; the new card has no frame either (the third reading).
#[test]
fn a_fluent2_base_theme_gives_desktops_area_pie_shape_and_button_defaults() {
    let rec: Value =
        serde_json::from_str(include_str!("../../../render/tests/desktop/rendertest.json")).unwrap();
    let marks = &rec["fluent2_marks"];
    let upper = |v: &Value| v.as_str().unwrap_or_default().to_ascii_uppercase();
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let types = [
        "areaChart",
        "stackedAreaChart",
        "hundredPercentStackedAreaChart",
        "lineClusteredColumnComboChart",
        "lineStackedColumnComboChart",
        "pieChart",
        "donutChart",
        "shape",
        "actionButton",
        "cardVisual",
    ];
    let mut names = Vec::new();
    for t in types {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": t, "x": 0, "y": 0, "width": 300, "height": 200}),
        );
        names.push((t, v["visual"].clone()));
    }
    let snap = s.snapshot();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
    let format = |name: &Value| visuals.iter().find(|x| x["name"] == *name).unwrap()["format"].clone();
    for (t, name) in &names {
        let f = format(name);
        match *t {
            "pieChart" | "donutChart" => {
                assert_eq!(f["legend"]["show"], true, "{t}: {f}");
                assert_eq!(f["legend"]["position"], marks["pie_legend"], "{t}: {f}");
                assert_eq!(
                    f["labels"]["label_style"], "Data value, percent of total",
                    "{t}: {f}"
                );
            }
            // the new card: no frame round the visual (its tiles are framed instead; the third
            // reading's `new_card.frame`)
            "shape" | "actionButton" | "cardVisual" => {
                if *t == "cardVisual" {
                    assert_eq!(rec["fluent2_layout"]["new_card"]["frame"], false);
                }
                assert_eq!(f["background"]["show"], false, "{t}: {f}");
                assert_eq!(f["border"]["show"], false, "{t}: {f}");
                for side in ["top", "bottom", "left", "right"] {
                    assert_eq!(f["padding"][side].as_f64(), Some(0.0), "{t} {side}: {f}");
                }
                if *t == "actionButton" {
                    assert_eq!(upper(&f["button_fill"]["color"]), marks["button_fill"], "{f}");
                    assert_eq!(upper(&f["button_text"]["color"]), marks["button_text"], "{f}");
                }
            }
            _ => {
                assert_eq!(f["lines"]["chart_type"], "smooth", "{t}: {f}");
                assert_eq!(
                    f["lines"]["width"].as_f64(),
                    marks["line_px"].as_f64(),
                    "{t}: {f}"
                );
            }
        }
    }
}

/// The Fluent 2 base theme gives what Desktop drew on the render test report's second reading:
/// a category gap of half the band on columns, bars, combos and waterfalls, 14 px pie, donut and
/// treemap legends (a treemap's shown), the donut's hole 80 % of its radius, and matrices with
/// regular headers, unbanded rows and +/- icons.
#[test]
fn a_fluent2_base_theme_gives_desktops_bar_gap_legends_donut_and_matrix() {
    let rec: Value =
        serde_json::from_str(include_str!("../../../render/tests/desktop/rendertest.json")).unwrap();
    let l = &rec["fluent2_layout"];
    let pt = |px: &Value| px.as_f64().unwrap() * 0.75;
    let mut s = model_session();
    run(&mut s, "report.new", json!({}));
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    let types = [
        "clusteredColumnChart",
        "columnChart",
        "hundredPercentStackedColumnChart",
        "clusteredBarChart",
        "barChart",
        "hundredPercentStackedBarChart",
        "lineClusteredColumnComboChart",
        "lineStackedColumnComboChart",
        "waterfallChart",
        "pieChart",
        "donutChart",
        "treemap",
        "pivotTable",
    ];
    let mut names = Vec::new();
    for t in types {
        let v = run(
            &mut s,
            "visual.add",
            json!({"page": page, "visual_type": t, "x": 0, "y": 0, "width": 300, "height": 200}),
        );
        names.push((t, v["visual"].clone()));
    }
    let snap = s.snapshot();
    let visuals = snap["report"]["pages"][0]["visuals"].as_array().unwrap().clone();
    let format = |name: &Value| visuals.iter().find(|x| x["name"] == *name).unwrap()["format"].clone();
    let inner = l["bars"]["inner"].as_f64().unwrap() * 100.0;
    for (t, name) in &names {
        let f = format(name);
        match *t {
            "pieChart" | "donutChart" => {
                assert_eq!(
                    f["legend"]["font_size"].as_f64(),
                    Some(pt(&l["legends"]["pie"]["text_px"])),
                    "{t}: {f}"
                );
                let hole = f["pie"]["inner_radius"].as_f64();
                let want = l["donut"]["inner_radius_ratio"].as_f64().unwrap() * 100.0;
                assert_eq!(hole == Some(want), *t == "donutChart", "{t}: {f}");
            }
            "treemap" => {
                assert_eq!(f["legend"]["show"], true, "{t}: {f}");
                assert_eq!(
                    f["legend"]["font_size"].as_f64(),
                    Some(pt(&l["legends"]["treemap"]["text_px"])),
                    "{t}: {f}"
                );
            }
            "pivotTable" => {
                let m = &l["matrix"];
                let tb = &f["table"];
                assert_eq!(
                    tb["header"]["bold"],
                    m["header_weight"].as_u64().unwrap() >= 600,
                    "{f}"
                );
                let v = &tb["values"];
                let banded = v["background_primary"] != v["background_secondary"]
                    || v["color_primary"] != v["color_secondary"];
                assert_eq!(banded, m["banded"], "{f}");
                assert_eq!(tb["expand_buttons"], m["expand_icons"], "{f}");
            }
            _ => assert_eq!(f["x_axis"]["inner_padding"].as_f64(), Some(inner), "{t}: {f}"),
        }
    }
}

/// A preview and a check are told apart from a command that did what it says (`dry`).
#[test]
fn a_dry_run_says_so() {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "M"}));
    run(&mut s, "report.new", json!({}));
    let dry = |s: &Session| serde_json::to_value(s.last_command.as_ref().unwrap()).unwrap()["dry"].clone();
    assert_eq!(dry(&s), Value::Null);
    run(&mut s, "model.remove_unused", json!({"dry_run": true}));
    assert_eq!(dry(&s), json!(true));
    run(&mut s, "page.add", json!({"display_name": "Two"}));
    assert_eq!(dry(&s), Value::Null);
}

/// A drawing or a check of one page evaluates its visuals alone (G776); each page is asked in turn.
#[test]
fn one_page_drawn_leaves_the_others_uncomputed() {
    let undrawn = SnapshotLimits {
        data_budget_ms: 0,
        ..SnapshotLimits::default()
    };
    let drawings = |page: usize| {
        [
            ("report.render", json!({"page": page, "system_fonts": false})),
            (
                "report.export_pdf",
                json!({"pages": [page], "system_fonts": false}),
            ),
            ("report.contrast", json!({"page": page.to_string()})),
        ]
    };
    for page in [0, 1] {
        for (id, params) in drawings(page) {
            let mut s = two_pages();
            run(&mut s, id, params);
            let there = computed(&s.snapshot_with(&undrawn));
            let alone: Vec<Vec<bool>> = (0..2).map(|i| vec![i == page; 2]).collect();
            assert_eq!(there, alone, "{id} of page {page}");
        }
    }
}
