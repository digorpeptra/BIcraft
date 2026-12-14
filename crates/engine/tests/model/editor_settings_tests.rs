//! The model's editor settings (`editor_settings.rs`, G106): a PBIP's `.pbi/editorSettings.json`
//! read at open, its relationship options changed by `model.set` (unknown properties kept, the
//! file untouched while nothing changed), and autodetect after load, which makes `model.refresh`
//! add the relationships of the tables it loads for the first time.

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

#[test]
fn a_refresh_autodetects_the_relationships_of_new_tables_when_the_option_is_on() {
    let dir = TempDir::new("autodetect-on-load");
    let (mut s, _) = shop(&dir);
    run(&mut s, "model.set", json!({"autodetect_relationships": true}));
    let r = run(&mut s, "model.refresh", json!({}));
    let added = r["autodetected"]["added"].as_array().cloned().unwrap_or_default();
    assert_eq!(added.len(), 1, "{r}");
    assert_eq!(
        (added[0]["from"].clone(), added[0]["to"].clone()),
        (json!("Sales[ProductKey]"), json!("Product[ProductKey]"))
    );
    assert_eq!(s.model.as_ref().unwrap().relationships.len(), 1);
    // in the refresh's own undo step
    run(&mut s, "edit.undo", json!({}));
    assert!(s.model.as_ref().unwrap().relationships.is_empty());
    assert_eq!(option(&s, "autodetect_relationships"), json!(true));

    // a table loaded before is not new: only the new one is looked at
    import(
        &mut s,
        "Category",
        "#table(type table [Name = text, Group = text], {{\"Bike\", \"Road\"}, {\"Car\", \"Road\"}})",
    );
    let r = run(&mut s, "model.refresh", json!({}));
    assert_eq!(r["new_tables"], json!(["Category"]), "{r}");
    let added = r["autodetected"]["added"].as_array().cloned().unwrap_or_default();
    assert_eq!(added.len(), 1, "{r}");
    assert_eq!(
        (added[0]["from"].clone(), added[0]["to"].clone()),
        (json!("Product[Name]"), json!("Category[Name]"))
    );
}

#[test]
fn a_refresh_adds_no_relationship_when_the_option_is_off() {
    let dir = TempDir::new("autodetect-off");
    let (mut s, _) = shop(&dir);
    run(&mut s, "model.set", json!({"autodetect_relationships": false}));
    let r = run(&mut s, "model.refresh", json!({}));
    assert!(r.get("autodetected").is_none(), "{r}");
    assert!(s.model.as_ref().unwrap().relationships.is_empty());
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
