//! The model's editor settings (`editor_settings.rs`, G106): a PBIP's `.pbi/editorSettings.json`
//! read at open, its relationship options changed by `model.set` (unknown properties kept, the
//! file untouched while nothing changed), and autodetect after load: Get data's Load and Close &
//! Apply add the relationships of the tables they add, a refresh adds none, as Power BI Desktop
//! 2.160.1233.0 did.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn import(s: &mut Session, name: &str, m: &str) {
    run(s, "table.import", json!({"name": name, "m": m}));
}

/// Sales(ProductKey, Amount) and Product(ProductKey, Name), saved as a TMDL project.
fn shop(dir: &TempDir) -> (Session, std::path::PathBuf) {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    import(
        &mut s,
        "Sales",
        "#table(type table [ProductKey = number, Amount = number], {{1, 10}, {1, 5}, {2, 7}})",
    );
    import(
        &mut s,
        "Product",
        "#table(type table [ProductKey = number, Name = text], {{1, \"Bike\"}, {2, \"Car\"}})",
    );
    let path = dir.path().join("Shop.pbip");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path.to_string_lossy(), "format": "pbip-tmdl"}),
    );
    (s, path)
}

fn option(s: &Session, name: &str) -> Value {
    s.snapshot()["model"][name].clone()
}

#[test]
fn editor_settings_keep_unknown_properties_and_their_bytes() {
    let dir = TempDir::new("editor-settings");
    let (mut s, path) = shop(&dir);
    let file = dir.path().join("Shop.SemanticModel/.pbi/editorSettings.json");
    // a project without the file: saving an unrelated edit creates none
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
    );
    run(&mut s, "file.save", json!({}));
    assert!(!file.exists());

    let text = "{\r\n  \"$schema\": \"https://developer.microsoft.com/json-schemas/fabric/item/semanticModel/editorSettings/1.0.0/schema.json\",\r\n  \"showHiddenFields\": true,\r\n  \"laterOption\": {\"kept\": [1, 2]},\r\n  \"autodetectRelationships\": false\r\n}";
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, text).unwrap();
    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(option(&s, "autodetect_relationships"), json!(false));
    assert_eq!(option(&s, "relationship_import"), Value::Null);

    // another edit saved: the file keeps its bytes
    run(
        &mut s,
        "measure.add",
        json!({"table": "Sales", "name": "Count", "expression": "COUNTROWS(Sales)"}),
    );
    run(&mut s, "file.save", json!({}));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
    // setting a value it already has changes nothing either
    let r = run(&mut s, "model.set", json!({"autodetect_relationships": false}));
    assert_eq!(r["autodetect_relationships"], false, "{r}");
    run(&mut s, "file.save", json!({}));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), text);

    // an option changed: written, every other property kept in its place
    let r = run(
        &mut s,
        "model.set",
        json!({"autodetect_relationships": true, "relationship_refresh": true}),
    );
    assert_eq!(
        (
            r["autodetect_relationships"].clone(),
            r["relationship_refresh"].clone()
        ),
        (json!(true), json!(true)),
        "{r}"
    );
    assert!(s.dirty);
    run(&mut s, "file.save", json!({}));
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    let keys: Vec<&str> = saved.as_object().unwrap().keys().map(String::as_str).collect();
    assert_eq!(
        keys,
        [
            "$schema",
            "showHiddenFields",
            "laterOption",
            "autodetectRelationships",
            "relationshipRefreshEnabled"
        ]
    );
    assert_eq!(saved["laterOption"], json!({"kept": [1, 2]}));
    assert_eq!(saved["autodetectRelationships"], true);

    // undone with the model, and reopened as saved
    run(&mut s, "edit.undo", json!({}));
    assert_eq!(option(&s, "autodetect_relationships"), json!(false));
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(option(&back, "relationship_refresh"), json!(true));
}

/// The M of a table of `columns` (`[name, type]`, types as TMSL names them) and `rows`.
fn table_m(columns: &[Value], rows: &[Value]) -> String {
    let ty = |t: &str| match t {
        "int64" => "Int64.Type",
        "double" => "number",
        "dateTime" => "datetime",
        _ => "text",
    };
    let head: Vec<String> = columns
        .iter()
        .map(|c| format!("#\"{}\" = {}", c[0].as_str().unwrap(), ty(c[1].as_str().unwrap())))
        .collect();
    let cell = |v: &Value, t: &str| match (v, t) {
        (Value::String(d), "dateTime") => {
            let p: Vec<i32> = d.split('-').map(|x| x.parse().unwrap()).collect();
            format!("#datetime({}, {}, {}, 0, 0, 0)", p[0], p[1], p[2])
        }
        (Value::String(x), _) => format!("\"{x}\""),
        (n, _) => n.to_string(),
    };
    let body: Vec<String> = rows
        .iter()
        .map(|r| {
            let cells: Vec<String> = r
                .as_array()
                .unwrap()
                .iter()
                .zip(columns)
                .map(|(v, c)| cell(v, c[1].as_str().unwrap()))
                .collect();
            format!("{{{}}}", cells.join(", "))
        })
        .collect();
    format!(
        "#table(type table [{}], {{{}}})",
        head.join(", "),
        body.join(", ")
    )
}

/// `{from, to, one_to_one, both_directions, active}` of an `autodetected.added` entry.
fn shape(a: &Value) -> Value {
    // `'Requête1'[ProductKey]` as DAX quotes it, `Requête1[ProductKey]` as recorded
    let plain = |v: &Value| json!(v.as_str().unwrap().replace('\'', ""));
    json!({
        "from": plain(&a["from"]),
        "to": plain(&a["to"]),
        "one_to_one": a["from_cardinality"] == "one",
        "both_directions": a["cross_filter"] == "both",
        "active": a["active"],
    })
}

fn sorted(mut v: Vec<Value>) -> Vec<Value> {
    v.sort_by_key(|x| x.to_string());
    v
}

/// Replays what Power BI Desktop 2.160.1233.0 was seen to do (tests/desktop/autodetect_on_load.json):
/// tables loaded one at a time by Get data's Load (`source.load`) and Close & Apply
/// (`query.apply`), the option turned off and on, a refresh; each step adds the relationships
/// Desktop added, no more.
#[test]
fn loads_autodetect_the_relationships_desktop_added_and_a_refresh_adds_none() {
    let doc: Value = serde_json::from_str(include_str!("../desktop/autodetect_on_load.json")).unwrap();
    let dir = TempDir::new("autodetect-on-load");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Autodetect"}));
    // a project, so that the refresh step can run (it refreshes a saved project)
    let path = dir.path().join("Autodetect.pbip");
    run(
        &mut s,
        "file.save_as",
        json!({"path": path.to_string_lossy(), "format": "pbip-tmdl"}),
    );
    // every step that differs, so that one failure shows each rule that broke
    let mut wrong = Vec::new();
    for (i, step) in doc["steps"].as_array().unwrap().iter().enumerate() {
        let (r, added) = if let Some(on) = step.get("autodetect") {
            run(&mut s, "model.set", json!({"autodetect_relationships": on}));
            continue;
        } else if let Some(on) = step.get("auto_date_time") {
            run(&mut s, "model.set", json!({"auto_date_time": on}));
            continue;
        } else if step.get("refresh").is_some() {
            run(&mut s, "file.save", json!({}));
            let before = s.model.as_ref().unwrap().relationships.len();
            let r = run(&mut s, "model.refresh", json!({}));
            let after = s.model.as_ref().unwrap().relationships.len();
            if after != before {
                wrong.push(format!(
                    "step {i} refresh: {before} relationships before, {after} after"
                ));
            }
            (r, vec![])
        } else {
            let m = table_m(
                step["columns"].as_array().unwrap(),
                step["rows"].as_array().unwrap(),
            );
            let r = if let Some(name) = step.get("load") {
                run(&mut s, "source.load", json!({"tables": [{"name": name, "m": m}]}))
            } else {
                let name = &step["apply"];
                run(
                    &mut s,
                    "query.apply",
                    json!({"queries": [{"name": name, "expression": m}]}),
                )
            };
            let added = r["autodetected"]["added"].as_array().cloned().unwrap_or_default();
            (r, added.iter().map(shape).collect())
        };
        let want = step["added"].as_array().cloned().unwrap_or_default();
        let (added, want) = (sorted(added), sorted(want));
        if added != want {
            let name = step.get("load").or(step.get("apply")).unwrap_or(&Value::Null);
            wrong.push(format!(
                "step {i} {name}: added {added:?}, Desktop {want:?} ({r})"
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    // the last load's relationship is in its own undo step
    let last = doc["steps"].as_array().unwrap().last().unwrap();
    let rels = s.model.as_ref().unwrap().relationships.len();
    run(&mut s, "edit.undo", json!({}));
    let m = s.model.as_ref().unwrap();
    assert!(m.tables.iter().all(|t| t.name != last["load"].as_str().unwrap()));
    assert_eq!(
        m.relationships.len() + last["added"].as_array().unwrap().len(),
        rels
    );
}

#[test]
fn a_new_project_file_holds_the_defaults_desktop_writes() {
    // Desktop 2.160 reads a property missing from an existing file as off: a file holding only
    // the option changed would turn type detection and parallel loading off
    let dir = TempDir::new("editor-settings-defaults");
    let (mut s, _) = shop(&dir);
    run(&mut s, "model.set", json!({"relationship_refresh": true}));
    run(&mut s, "file.save", json!({}));
    let file = dir.path().join("Shop.SemanticModel/.pbi/editorSettings.json");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for property in [
        "autodetectRelationships",
        "parallelQueryLoading",
        "typeDetectionEnabled",
        "relationshipImportEnabled",
        "relationshipRefreshEnabled",
    ] {
        assert_eq!(saved[property], true, "{property}: {saved}");
    }
}

const SYNTHETIC_METADATA: &[u8] =
    include_bytes!("../../../metadata/tests/fixtures/synthetic_metadata.sqlitedb");

/// The `Settings` part of the package at `path`, as JSON.
fn settings_part(path: &std::path::Path) -> Value {
    let pkg = bicraft_opc::Package::open(path).unwrap();
    let part = pkg.get("Settings").unwrap();
    let (text, _) = bicraft_opc::decode_text(&part.name, &part.data).unwrap();
    serde_json::from_str(&text).unwrap()
}

#[test]
fn a_pbix_keeps_its_relationship_options_in_its_settings_part() {
    let dir = TempDir::new("editor-settings-pbix");
    let path = dir.path().join("Shop.pbix");
    let mut pkg = bicraft_pbix::synthetic::pbix(SYNTHETIC_METADATA).unwrap();
    let settings = r#"{"Version":4,"ReportSettings":{},"QueriesSettings":{"TypeDetectionEnabled":true,"RelationshipImportEnabled":true,"Version":"2.130.0.0"}}"#;
    pkg.put(
        "Settings",
        bicraft_opc::encode_text(settings, bicraft_opc::Encoding::Utf16Le),
        false,
    );
    std::fs::write(&path, pkg.to_bytes().unwrap()).unwrap();

    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(option(&s, "relationship_import"), json!(true));
    assert_eq!(option(&s, "relationship_refresh"), Value::Null);

    run(
        &mut s,
        "model.set",
        json!({"relationship_refresh": true, "autodetect_relationships": false}),
    );
    run(&mut s, "file.save", json!({}));
    let saved = settings_part(&path);
    assert_eq!(
        saved["QueriesSettings"]["RelationshipRefreshEnabled"], true,
        "{saved}"
    );
    assert_eq!(
        saved["ReportSettings"]["IsRelationshipAutodetectionEnabled"], false,
        "{saved}"
    );
    // the part's other settings are kept
    assert_eq!(saved["QueriesSettings"]["TypeDetectionEnabled"], true, "{saved}");
    assert_eq!(saved["Version"], 4, "{saved}");
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(option(&back, "relationship_refresh"), json!(true));
    assert_eq!(option(&back, "autodetect_relationships"), json!(false));

    // saved as a project: the project's form, each option as Desktop reads the package
    let pbip = dir.path().join("Proj.pbip");
    run(
        &mut back,
        "file.save_as",
        json!({"path": pbip.to_string_lossy(), "format": "pbip-tmdl"}),
    );
    let file = dir.path().join("Proj.SemanticModel/.pbi/editorSettings.json");
    let project: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    assert!(project.get("QueriesSettings").is_none(), "{project}");
    assert_eq!(project["relationshipRefreshEnabled"], true, "{project}");
    assert_eq!(project["autodetectRelationships"], false, "{project}");
    assert_eq!(project["typeDetectionEnabled"], true, "{project}");
    // missing from the package: on, as Desktop shows it
    assert_eq!(project["parallelQueryLoading"], true, "{project}");
    assert_eq!(option(&back, "relationship_refresh"), json!(true));
}

#[test]
fn parallel_loading_one_turns_parallel_query_loading_off_as_desktop_writes() {
    let dir = TempDir::new("editor-settings-parallel");
    // a PBIX BIcraft writes: its model rows have Desktop's columns
    let (mut made, _) = shop(&dir);
    let path = dir.path().join("Shop.pbix");
    run(
        &mut made,
        "file.save_as",
        json!({"path": path.to_string_lossy(), "format": "pbix"}),
    );

    let mut s = Session::new();
    run(&mut s, "file.open", json!({"path": path.to_string_lossy()}));
    // "One": the model property and the flag off
    run(&mut s, "model.set", json!({"parallel_loading": 1}));
    run(&mut s, "file.save", json!({}));
    let saved = settings_part(&path);
    assert_eq!(
        saved["ReportSettings"]["IsParallelQueryLoadingEnabled"], false,
        "{saved}"
    );
    let mut back = Session::new();
    run(&mut back, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(back.snapshot()["model"]["parallel_loading"], 1);

    // "Custom": the model property alone, the flag back on
    run(&mut back, "model.set", json!({"parallel_loading": 4}));
    run(&mut back, "file.save", json!({}));
    let saved = settings_part(&path);
    assert_ne!(
        saved["ReportSettings"]["IsParallelQueryLoadingEnabled"], false,
        "{saved}"
    );
    let mut again = Session::new();
    run(&mut again, "file.open", json!({"path": path.to_string_lossy()}));
    assert_eq!(again.snapshot()["model"]["parallel_loading"], 4);
}

/// A project's options go into the PBIX and the PBIT it is saved as, beside what the part must hold for Desktop
/// to open the file, and stay there after an undo past the conversion.
#[test]
fn a_project_saved_as_a_pbix_keeps_its_load_options() {
    let dir = TempDir::new("editor-settings-convert");
    let (mut s, path) = shop(&dir);
    run(
        &mut s,
        "model.set",
        json!({"autodetect_relationships": false, "relationship_refresh": true, "relationship_import": false}),
    );
    run(&mut s, "file.save", json!({}));
    for name in ["Shop.pbit", "Shop.pbix"] {
        let mut s = Session::new();
        run(&mut s, "file.open", json!({"path": path.to_string_lossy()}));
        let out = dir.path().join(name);
        run(&mut s, "file.save_as", json!({"path": out.to_string_lossy()}));
        let check = |part: &Value| {
            assert_eq!(
                part["ReportSettings"]["IsRelationshipAutodetectionEnabled"], false,
                "{part}"
            );
            assert_eq!(
                part["QueriesSettings"]["RelationshipRefreshEnabled"], true,
                "{part}"
            );
            assert_eq!(
                part["QueriesSettings"]["RelationshipImportEnabled"], false,
                "{part}"
            );
            assert!(part["QueriesSettings"]["Version"].is_string(), "{part}");
        };
        check(&settings_part(&out));
        assert_eq!(option(&s, "autodetect_relationships"), json!(false));
        // the next save of the PBIX keeps them, and changes one alone
        if name == "Shop.pbix" {
            run(&mut s, "model.set", json!({"relationship_import": true}));
            run(&mut s, "edit.undo", json!({}));
            run(&mut s, "file.save", json!({}));
            check(&settings_part(&out));
        }
    }
}

/// A `model.bim` has no place for the options: the save says that those set are lost.
#[test]
fn a_model_bim_says_that_it_holds_no_load_options() {
    let dir = TempDir::new("editor-settings-bim");
    let (mut s, _) = shop(&dir);
    let out = dir.path().join("plain.bim");
    let said = |r: &Value| r["warnings"].to_string().contains("data-load options");
    let r = run(&mut s, "file.save_as", json!({"path": out.to_string_lossy()}));
    assert!(!said(&r), "{r}");
    run(&mut s, "model.set", json!({"relationship_refresh": true}));
    let r = run(&mut s, "file.save", json!({}));
    assert!(said(&r), "{r}");
    let out = dir.path().join("other.bim");
    let r = run(&mut s, "file.save_as", json!({"path": out.to_string_lossy()}));
    assert!(said(&r), "{r}");
}
