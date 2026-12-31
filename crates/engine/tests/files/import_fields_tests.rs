//! G103: every documented field of a `.pbids`, a CDM `model.json`, a Dataflow Gen2 definition, a
//! `.pqt` and a `.vpax` is read, and what a reader does not use is listed (`unread`); `.pqt` and
//! `.pbids` files BIcraft writes read back. Synthetic files, built here.

use std::path::Path;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::Session;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn open(path: &Path) -> (Session, Value) {
    let mut s = Session::new();
    let out = run(&mut s, "file.open", json!({"path": path}));
    (s, out)
}

fn m_of(s: &Session, table: &str) -> String {
    let t = s.model.as_ref().unwrap().table(table).unwrap();
    t.partitions[0].expression.clone().unwrap()
}

fn places(out: &Value) -> Vec<String> {
    out["unread"]
        .as_array()
        .unwrap_or_else(|| panic!("{out}"))
        .iter()
        .map(|p| p["place"].as_str().unwrap().to_string())
        .collect()
}

fn write(dir: &Path, name: &str, text: &str) -> std::path::PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p
}

fn zip(path: &Path, parts: &[(&str, &str)]) {
    let mut pkg = bicraft_opc::Package::default();
    for (n, d) in parts {
        pkg.put(n, d.as_bytes().to_vec(), false);
    }
    std::fs::write(path, pkg.to_bytes().unwrap()).unwrap();
}

/// The protocols Learn's examples and the source reference specification name, the examples'
/// trailing commas included.
#[test]
fn pbids_reads_the_documented_protocols() {
    let dir = TempDir::new("import-pbids");
    for (i, (protocol, address, expect)) in [
        (
            "sap-bw-olap",
            r#"{"server": "bw", "systemNumber": "00", "clientId": "837"}"#,
            r#"SapBusinessWarehouse.Cubes("bw", "00", "837")"#,
        ),
        (
            "sap-hana-sql",
            r#"{"server": "hana:30015"}"#,
            r#"SapHana.Database("hana:30015")"#,
        ),
        (
            "mysql",
            r#"{"server": "my", "database": "shop"}"#,
            r#"MySQL.Database("my", "shop")"#,
        ),
        (
            "postgresql",
            r#"{"server": "pg", "database": "shop", "schema": "public", "object": "orders"}"#,
            r#"{[Schema = "public", Item = "orders"]}[Data]"#,
        ),
        ("oracle", r#"{"server": "ora"}"#, r#"Oracle.Database("ora")"#),
        (
            "azure-blobs",
            r#"{"account": "acc", "domain": "blob.core.windows.net", "container": "c1"}"#,
            r#"AzureStorage.Blobs("https://acc.blob.core.windows.net")"#,
        ),
        (
            "powerbi-dataflows",
            r#"{"workspace": "w-1", "dataflow": "d-1", "entity": "Orders"}"#,
            r#"Workspace{[dataflowId = "d-1"]}[Data]"#,
        ),
    ]
    .iter()
    .enumerate()
    {
        let name = format!("p{i}");
        let p = write(
            &dir,
            &format!("{name}.pbids"),
            &format!(
                r#"{{"version": "0.1", "connections": [{{"details": {{"protocol": "{protocol}", "address": {address},}}, "mode": "Import"}}]}}"#
            ),
        );
        let (s, out) = open(&p);
        let m = m_of(&s, &name);
        assert!(m.contains(expect), "{protocol}: {m}");
        assert_eq!(places(&out), Vec::<String>::new(), "{protocol}");
        // the query is M the engine parses
        let v = Session::new()
            .execute("m.validate", &json!({"expression": m}))
            .unwrap();
        assert_eq!(v["valid"], true, "{protocol}: {v}");
    }
}

#[test]
fn pbids_lists_what_it_does_not_use() {
    let dir = TempDir::new("import-pbids-unread");
    let p = write(
        &dir,
        "s.pbids",
        r#"{"version": "0.9", "owner": "x", "connections": [
            {"details": {"protocol": "tds", "address": {"server": "s", "database": "d", "model": "m1"},
                "authentication": {"kind": "windows"}}, "options": {"commandTimeout": 5, "empty": null}},
            {"details": {"protocol": "folder", "address": {"path": "data"}}, "mode": null}]}"#,
    );
    let (s, out) = open(&p);
    let p = places(&out);
    for place in [
        "owner",
        "connections[0].details.address.model",
        "connections[0].details.authentication",
        "connections[0].options.commandTimeout",
    ] {
        assert!(p.iter().any(|x| x == place), "{place}: {p:?}");
    }
    assert_eq!(p.len(), 4, "{p:?}");
    let notes = out["notes"].to_string();
    assert!(
        notes.contains("0.9") && notes.contains("names no mode"),
        "{notes}"
    );
    assert!(notes.contains("not used") && notes.contains("refuses"), "{notes}");
    assert_eq!(s.model.as_ref().unwrap().tables.len(), 2);
}

const CDM: &str = r#"{"application": "Maker", "name": "Orders", "description": "All orders", "version": "1.0",
  "culture": "fr-FR", "modifiedTime": "2026-01-02T12:00:00+08:00", "isHidden": true,
  "annotations": [{"name": "Maker:Build", "value": "3.1"}],
  "referenceModels": [{"id": "ref-1 ", "location": "https://acc.example/other/model.json"}],
  "entities": [
    {"$type": "LocalEntity", "name": "Lines", "description": "Order lines", "isHidden": true,
     "annotations": [{"name": "e", "value": "1"}],
     "schemas": ["https://schemas.example/Line.cdm.json"],
     "attributes": [{"name": "Id", "dataType": "int64", "description": "Key", "annotations": [{"name": "a"}]},
       {"name": "When", "dataType": "date"}, {"name": "Label", "dataType": "string", "maxLength": 20}],
     "partitions": [
       {"name": "p1", "location": "https://acc.example/l1.csv", "refreshTime": "2026-01-01T00:00:00Z",
        "fileFormatSettings": {"$type": "CsvFormatSettings", "columnHeaders": true, "delimiter": ";", "quoteStyle": "QuoteStyle.None"}},
       {"name": "p2", "location": "https://acc.example/l2.csv"}]},
    {"$type": "LocalEntity", "name": "Shape", "attributes": [{"name": "Id", "dataType": "guid"}]},
    {"$type": "ReferenceEntity", "name": "Clients", "source": "Accounts", "modelId": "ref-1"}],
  "relationships": [{"$type": "SingleKeyRelationship", "fromAttribute": {"entityName": "Lines", "attributeName": "Id"},
    "toAttribute": {"entityName": "Clients", "attributeName": "Id"}}],
  "x:extension": {"a": 1}}"#;

#[test]
fn cdm_reads_every_documented_field() {
    let dir = TempDir::new("import-cdm");
    write(&dir, "model.json", CDM);
    // the folder opens as its model.json does
    let (s, out) = open(&dir);
    assert_eq!(out["format"], "cdm");
    let m = s.model.as_ref().unwrap();
    assert_eq!(
        (m.name.as_str(), m.description.as_deref()),
        ("Orders", Some("All orders"))
    );
    assert_eq!(m.culture.as_deref(), Some("fr-FR"));
    assert!(
        m.annotations
            .iter()
            .any(|a| a.name == "Maker:Build" && a.value == "3.1")
    );
    let lines = m.table("Lines").unwrap();
    assert!(lines.is_hidden && lines.description.as_deref() == Some("Order lines"));
    assert!(lines.annotations.iter().any(|a| a.name == "e"));
    assert_eq!(lines.columns[0].annotations[0].name, "a");
    // both partitions, each with its own format, the names and types of the attributes
    let q = m_of(&s, "Lines");
    for part in [
        "l1.csv",
        "l2.csv",
        "Table.Combine",
        r#"Delimiter = ";""#,
        r#"Delimiter = ",""#,
        "QuoteStyle.None",
        "Table.Skip(",
        r#"Columns = {"Id", "When", "Label"}"#,
        r#"{"Id", Int64.Type}, {"When", type date}"#,
        r#""fr-FR""#,
    ] {
        assert!(q.contains(part), "{part}: {q}");
    }
    assert!(m_of(&s, "Shape").contains(r#"#table({"Id"}, {})"#));
    // the reference entity is named, with where it is
    assert!(m.table("Clients").is_none());
    let notes = out["notes"].to_string();
    assert!(
        notes.contains("Accounts") && notes.contains("https://acc.example/other/model.json"),
        "{notes}"
    );
    assert_eq!(out["about"]["application"], "Maker");
    assert_eq!(out["about"]["modifiedTime"], "2026-01-02T12:00:00+08:00");
    let p = places(&out);
    for place in [
        "x:extension",
        "entities[].schemas",
        "entities[].attributes[].maxLength",
    ] {
        assert!(p.iter().any(|x| x == place), "{place}: {p:?}");
    }
    let v = Session::new()
        .execute("m.validate", &json!({"expression": q}))
        .unwrap();
    assert_eq!(v["valid"], true, "{v}");
}

/// An entity's CSV files load through its query, header and all, with the columns' types.
#[test]
fn a_cdm_entity_loads_its_files() {
    let dir = TempDir::new("import-cdm-load");
    write(&dir, "model.json", CDM);
    write(&dir, "l1.csv", "Id;When;Label\n1;31/12/2025;a\n");
    write(&dir, "l2.csv", "2,01/02/2026,\"b, c\"\n");
    let (s, _) = open(&dir);
    let mut q = m_of(&s, "Lines");
    for f in ["l1.csv", "l2.csv"] {
        let local = dir.join(f).display().to_string();
        q = q.replace(
            &format!("Web.Contents(\"https://acc.example/{f}\")"),
            &format!("File.Contents(\"{local}\")"),
        );
    }
    let mut t = Session::new();
    run(&mut t, "model.new", json!({"name": "T"}));
    run(
        &mut t,
        "table.import",
        json!({"name": "Lines", "m": q, "data_root": dir.to_path_buf()}),
    );
    let rows = run(&mut t, "table.rows", json!({"table": "Lines"}));
    assert_eq!(rows["total_rows"], 2, "{rows}");
    let text = rows.to_string();
    assert!(text.contains("2026-02-01") && text.contains("b, c"), "{text}");
}

const DATAFLOW: &str = "[StagingDefinition = [Kind = \"FastCopy\"]]\r\nsection Section1;\r\n\
    [Description = \"What we sell\"]\r\nshared Products = #table({\"A\"}, {{1}});\r\n\
    shared Helper = (x) => x;\r\n[ItemType = \"MDF\"]\r\nshared Flow = \"___ExternalResource-Placeholder___\";\r\n";

/// Learn's own sample starts with the section's attributes; `loadEnabled` is true unless said.
#[test]
fn a_dataflow_definition_keeps_its_settings() {
    let dir = TempDir::new("import-dataflow");
    write(&dir, "mashup.pq", DATAFLOW);
    write(
        &dir,
        "queryMetadata.json",
        r#"{"formatVersion": "202502", "name": "Flow 1", "documentLocale": "fr-FR", "gatewayObjectId": null,
          "computeEngineSettings": {"allowFastCopy": true}, "fastCombine": true, "allowNativeQueries": false,
          "queryGroups": [{"id": "g2", "name": "Raw", "parentId": "g1", "order": 1},
            {"id": "g1", "name": "Stock", "description": "stock", "order": 0}],
          "queriesMetadata": {"Products": {"queryId": "1", "queryName": "Products", "queryGroupId": "g2", "isHidden": true},
            "Helper": {"queryId": "2", "queryName": "Helper"},
            "Flow": {"queryId": "3", "queryName": "Flow", "loadEnabled": false, "destinationSettings": {"x": 1}}},
          "connections": [{"path": "Lakehouse", "kind": "Lakehouse", "connectionId": "secret-connection-id"}]}"#,
    );
    let (s, out) = open(&dir);
    assert_eq!(out["format"], "dataflow");
    let m = s.model.as_ref().unwrap();
    let t = m.table("Products").expect("loadEnabled is true by default");
    assert!(t.is_hidden);
    assert_eq!(t.description.as_deref(), Some("What we sell"));
    assert_eq!(t.partitions[0].extra["queryGroup"], "Stock\\Raw");
    let names: Vec<&str> = m.expressions.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["Helper", "Flow"], "a function never loads");
    assert_eq!(m.extra["queryGroups"][0]["folder"], "Stock");
    assert_eq!(m.extra["dataAccessOptions"]["fastCombine"], true);
    let text = out.to_string();
    assert!(
        text.contains("Lakehouse") && !text.contains("secret-connection-id"),
        "{text}"
    );
    assert!(text.contains("mapping data flow"), "{text}");
    let p = places(&out);
    for place in [
        "computeEngineSettings",
        "allowNativeQueries",
        "destinationSettings",
        "ItemType",
    ] {
        assert!(p.iter().any(|x| x.contains(place)), "{place}: {p:?}");
    }
}

#[test]
fn a_template_with_parameters_lists_them() {
    let dir = TempDir::new("import-pbit");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "T"}));
    run(
        &mut s,
        "expression.add",
        json!({"name": "Region", "expression": "\"North\" meta [IsParameterQuery = true, List = {\"North\", \"South\"}, Type = \"Text\", IsParameterQueryRequired = true]"}),
    );
    let pbit = dir.join("T.pbit");
    run(&mut s, "file.save_as", json!({"path": pbit}));
    let (_, out) = open(&pbit);
    assert_eq!(out["parameters"][0]["name"], "Region", "{out}");
    assert_eq!(out["parameters"][0]["allowed"], json!(["North", "South"]));
    assert!(out["notes"].to_string().contains("parameter.set"), "{out}");
}

/// A template BIcraft writes reads back: queries, parameters, descriptions, groups, loads.
#[test]
fn a_power_query_template_round_trips() {
    let dir = TempDir::new("export-pqt");
    write(&dir, "mashup.pq", DATAFLOW);
    write(
        &dir,
        "queryMetadata.json",
        r#"{"name": "Flow 1", "queryGroups": [{"id": "g1", "name": "Stock", "description": "stock"}],
          "queriesMetadata": {"Products": {"queryName": "Products", "queryGroupId": "g1", "isHidden": true}}}"#,
    );
    let (mut s, _) = open(&dir);
    run(
        &mut s,
        "table.rename",
        json!({"name": "Products", "new_name": "My \"best\" products"}),
    );
    let path = dir.join("Out.pqt");
    let p = json!({"path": path, "name": "Stock project", "description": "For the team"});
    let r = run(&mut s, "query.export_template", p.clone());
    assert_eq!(r["queries"], 3, "{r}");
    assert!(
        s.execute("query.export_template", &p).is_err(),
        "never over a file"
    );
    let (back, out) = open(&path);
    assert_eq!(places(&out), Vec::<String>::new());
    let (a, b) = (s.model.as_ref().unwrap(), back.model.as_ref().unwrap());
    assert_eq!(b.name, "Stock project");
    assert_eq!(b.description.as_deref(), Some("For the team"));
    assert_eq!(a.extra["queryGroups"], b.extra["queryGroups"]);
    let (x, y) = (&a.tables[0], &b.tables[0]);
    assert_eq!(
        (&x.name, &x.description, x.is_hidden),
        (&y.name, &y.description, y.is_hidden)
    );
    assert_eq!(x.partitions[0].expression, y.partitions[0].expression);
    assert_eq!(
        x.partitions[0].extra["queryGroup"],
        y.partitions[0].extra["queryGroup"]
    );
    let list = |m: &bicraft_model::SemanticModel| -> Vec<(String, String)> {
        m.expressions
            .iter()
            .map(|e| (e.name.clone(), e.expression.clone()))
            .collect()
    };
    assert_eq!(list(a), list(b));
    // M that would not stand as one member is refused, and nothing is written
    run(
        &mut s,
        "expression.add",
        json!({"name": "Bad", "expression": "1"}),
    );
    let m = s.model.as_mut().unwrap();
    m.expressions.last_mut().unwrap().expression = "1; shared Other = 2".into();
    let bad = dir.join("Bad.pqt");
    assert!(s.execute("query.export_template", &json!({"path": bad})).is_err());
    assert!(!bad.exists());
}

#[test]
fn a_data_source_file_round_trips() {
    let dir = TempDir::new("export-pbids");
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "T"}));
    for (name, m) in [
        (
            "Srv",
            "\"sql01.example\" meta [IsParameterQuery = true, Type = \"Text\"]",
        ),
        (
            "Orders",
            "let Base = \"Sales\", Source = Sql.Database(Srv, Base) in Source",
        ),
        ("Files", "Folder.Files(\"C:\\data\")"),
        ("Computed", "Web.Contents(Text.Lower(\"HTTPS://x.example\"))"),
        ("None", "1 + 1"),
    ] {
        run(&mut s, "expression.add", json!({"name": name, "expression": m}));
    }
    let path = dir.join("o.pbids");
    let r = run(
        &mut s,
        "source.export_pbids",
        json!({"path": path, "query": "Orders", "mode": "DirectQuery"}),
    );
    assert_eq!(r["protocol"], "tds", "{r}");
    let (back, out) = open(&path);
    assert_eq!(m_of(&back, "o"), "Sql.Database(\"sql01.example\", \"Sales\")");
    assert_eq!(places(&out), Vec::<String>::new());
    let t = &back.model.as_ref().unwrap().tables[0];
    assert_eq!(t.partitions[0].mode.as_deref(), Some("directQuery"));
    for bad in [
        json!({"path": path, "query": "Orders"}),
        json!({"path": dir.join("a.pbids")}),
        json!({"path": dir.join("a.pbids"), "query": "Computed"}),
        json!({"path": dir.join("a.pbids"), "query": "None"}),
        json!({"path": dir.join("a.pbids"), "query": "Missing"}),
        json!({"path": dir.join("a.json"), "query": "Files"}),
        json!({"path": dir.join("a.pbids"), "query": "Files", "mode": "Live"}),
    ] {
        assert!(s.execute("source.export_pbids", &bad).is_err(), "{bad}");
    }
    assert!(!dir.join("a.pbids").exists());
}

/// Without a `Model.bim`, the model comes from `DaxModel.json` with its hierarchies, keys and
/// format expressions, and the fields it does not use are listed.
#[test]
fn a_vpax_without_a_bim_keeps_what_its_statistics_describe() {
    let dir = TempDir::new("import-vpax");
    let doc = r#"{"$id":"1","ModelName":"M","Roles":{"$id":"40","$values":[{"$id":"41"}]},
      "Tables":{"$id":"2","$values":[{"$id":"3","TableName":"D","IsPrivate":true,"IsDateTable":true,
        "Columns":{"$id":"4","$values":[{"$id":"5","ColumnName":"Year","DataType":"Int64","IsKey":true,"EncodingHint":"Value"},
          {"$id":"6","ColumnName":"Day","DataType":"Int64","IsAvailableInMDX":false,"IsAvailableInMDXX":1}]},
        "Measures":{"$id":"7","$values":[{"$id":"8","MeasureName":"N","MeasureExpression":"1","FormatStringExpression":"\"0\""}]},
        "UserHierarchies":{"$id":"9","$values":[{"$id":"10","HierarchyName":"H","IsHidden":true,"Levels":{"$id":"11","$values":[{"$ref":"5"},{"$ref":"6"}]}}]}}]}}"#;
    let p = dir.join("m.vpax");
    zip(&p, &[("DaxModel.json", doc), ("Other.json", "{}")]);
    let (s, out) = open(&p);
    let t = s.model.as_ref().unwrap().table("D").unwrap();
    assert_eq!(t.extra["isPrivate"], true);
    assert_eq!(t.extra["dataCategory"], "Time");
    let h = &t.extra["hierarchies"][0];
    assert_eq!(
        (h["name"].as_str(), h["isHidden"].as_bool()),
        (Some("H"), Some(true))
    );
    assert_eq!(h["levels"][1]["column"], "Day");
    assert_eq!(t.columns[0].extra["isKey"], true);
    assert_eq!(t.columns[0].extra["encodingHint"], "value");
    assert_eq!(t.columns[1].extra["isAvailableInMdx"], false);
    assert_eq!(
        t.measures[0].extra["formatStringDefinition"]["expression"],
        "\"0\""
    );
    let p = places(&out);
    assert_eq!(
        p,
        ["Roles", "Tables[].Columns[].IsAvailableInMDXX", "part Other.json"]
    );
}

/// The snapshot keeps what the reader said of the file, for the window to show: the notes with
/// their kind and names, and the places left out; also once the model is saved, and until another
/// file is opened. `objects.import` answers with the same of its source.
#[test]
fn the_snapshot_and_an_import_say_what_was_left_out() {
    let dir = TempDir::new("import-said");
    let pbids = write(
        &dir,
        "Stock.pbids",
        r#"{"version": "0.1", "connections": [{"details": {"protocol": "tds", "address": {"server": "s.example", "database": "d"}},
            "options": {"commandTimeout": 5}}]}"#,
    );
    let (mut s, _) = open(&pbids);
    let said = s.snapshot()["import"].clone();
    assert_eq!(said["file"], "Stock.pbids", "{said}");
    let kinds: Vec<&str> = said["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| n["kind"].as_str().unwrap())
        .collect();
    assert!(
        kinds.contains(&"no_mode") && kinds.contains(&"no_columns"),
        "{said}"
    );
    // the places stand in their own list, not in a note as well
    assert!(!kinds.contains(&"unread"), "{said}");
    assert_eq!(places(&said), ["connections[0].options.commandTimeout"], "{said}");
    run(&mut s, "file.save_as", json!({"path": dir.join("Stock.bim")}));
    assert_eq!(s.snapshot()["import"], said, "saved, the notes are still there");

    // into another model, the same is said of the source
    let mut t = Session::new();
    run(&mut t, "model.new", json!({"name": "Target"}));
    assert!(t.snapshot()["import"].is_null());
    let r = run(
        &mut t,
        "objects.import",
        json!({"source": pbids, "tables": ["Stock"], "allow_broken": true}),
    );
    assert_eq!(r["source_read"], said, "{r}");
    run(&mut s, "file.open", json!({"path": dir.join("Stock.bim")}));
    assert!(s.snapshot()["import"].is_null(), "another file has none");
}

/// A CDM manifest with its schema documents: typed columns, partitions with their own format,
/// relationships by path; a document that is not in the folder is said, never followed.
#[test]
fn a_cdm_manifest_reads_with_its_schema_documents() {
    let dir = TempDir::new("import-manifest");
    let folder = dir.join("lake");
    std::fs::create_dir_all(folder.join("Person")).unwrap();
    std::fs::write(dir.join("secret.cdm.json"), "{}").unwrap();
    write(
        &folder,
        "Person/Person.cdm.json",
        r#"{"jsonSchemaSemanticVersion": "1.0.0", "definitions": [{"entityName": "Person", "hasAttributes": [
            {"name": "personId", "dataFormat": "Int64", "description": "The key"},
            {"attributeGroupReference": {"attributeGroupName": "g", "members": [
                {"name": "born", "dataType": {"dataTypeReference": "date"}, "maximumLength": 9}]}},
            "nick"]}]}"#,
    );
    let manifest = write(
        &folder,
        "default.manifest.cdm.json",
        r#"{"manifestName": "Lake", "jsonSchemaSemanticVersion": "1.0.0", "imports": [{"corpusPath": "cdm:/foundations.cdm.json"}],
        "entities": [
          {"type": "LocalEntity", "entityName": "Person", "entityPath": "local:/Person/Person.cdm.json/Person", "explanation": "People",
           "dataPartitions": [
             {"location": "Person/a.csv", "exhibitsTraits": ["is.x", {"traitReference": "is.partition.format.CSV",
              "arguments": [{"name": "columnHeaders", "value": "true"}, {"name": "delimiter", "value": ";"}]}]},
             {"location": "Person/b.parquet", "exhibitsTraits": ["is.partition.format.parquet"]},
             {"location": "adls:/Person/c.csv"}],
           "dataPartitionPatterns": [{"name": "p", "rootLocation": "Person/", "regularExpression": ".+"}]},
          {"entityName": "Mail", "entitySchema": "../secret.cdm.json/Mail", "dataPartitions": []},
          {"entityName": "Pairs", "entityPath": "other/Net.manifest.cdm.json/Pairs"}],
        "relationships": [{"fromEntity": "local:/Person/Person.cdm.json/Person", "fromEntityAttribute": "nick",
          "toEntity": "Person/Person.cdm.json/Person", "toEntityAttribute": "personId"}],
        "subManifests": [{"manifestName": "Net", "definition": "other/Net.manifest.cdm.json"}]}"#,
    );
    let (s, out) = open(&manifest);
    let m = s.model.as_ref().unwrap();
    assert_eq!((m.name.as_str(), out["format"].as_str()), ("Lake", Some("cdm")));
    let t = m.table("Person").unwrap();
    assert_eq!(t.description.as_deref(), Some("People"));
    let types: Vec<(&str, &bicraft_model::DataType)> = t
        .columns
        .iter()
        .map(|c| (c.name.as_str(), &c.data_type))
        .collect();
    use bicraft_model::DataType as D;
    assert_eq!(
        types,
        [
            ("personId", &D::Int64),
            ("born", &D::DateTime),
            ("nick", &D::String)
        ]
    );
    let q = m_of(&s, "Person");
    let a = folder.join("Person").join("a.csv").display().to_string();
    assert!(
        q.contains(&format!(
            "Csv.Document(File.Contents(\"{a}\"), [Delimiter = \";\""
        )),
        "{q}"
    );
    assert!(
        q.contains("Table.Skip(") && q.contains("Parquet.Document(File.Contents("),
        "{q}"
    );
    assert!(!q.contains("c.csv"), "{q}");
    assert_eq!(m.relationships.len(), 1);
    let said = out["notes"].to_string();
    assert!(
        said.contains("entity `Mail`")
            && said.contains("not in the folder")
            && said.contains("entity `Pairs` is left out")
            && said.contains("pattern `p` finds no file")
            && said.contains("manifest `Net` (`other/Net.manifest.cdm.json`) is not read"),
        "{said}"
    );
    let left = places(&out);
    for p in [
        "schema: hasAttributes[].maximumLength",
        "entities[].dataPartitions[].location in another storage",
        "entities[].dataPartitions[].exhibitsTraits: is.x",
    ] {
        assert!(left.iter().any(|l| l == p), "{p}: {left:?}");
    }
    // the folder opens as its manifest
    let (s, _) = open(&folder);
    assert_eq!(s.model.as_ref().unwrap().name, "Lake");
}

/// Files that a manifest does not name: those its patterns find, those that add rows, and the entities of the
/// manifests in it, with a name that two of them have. Changed rows, which are not applied, are told.
#[test]
fn a_cdm_manifest_reads_its_patterns_its_changes_and_its_sub_manifests() {
    let dir = TempDir::new("import-manifest-more");
    let folder = dir.join("lake");
    for d in ["Sales/2025/01", "Sales/2026", "Sales/new", "people"] {
        std::fs::create_dir_all(folder.join(d)).unwrap();
    }
    for (name, rows) in [
        ("Sales/2025/01/a.csv", "1,10\n"),
        ("Sales/2025/01/skip.txt", "9,9\n"),
        ("Sales/2026/b.csv", "2,20\n"),
        ("Sales/new/c.csv", "3,30\n"),
        ("Sales/new/d.csv", "1,11\n"),
        ("people/p.csv", "1,Ann\n"),
    ] {
        write(&folder, name, rows);
    }
    let entity = |name: &str, columns: &str| {
        format!(r#"{{"definitions": [{{"entityName": "{name}", "hasAttributes": [{columns}]}}]}}"#)
    };
    write(
        &folder,
        "Sales.cdm.json",
        &entity(
            "Sales",
            r#"{"name": "Id", "dataFormat": "Int64"}, {"name": "Units", "dataFormat": "Int64"}"#,
        ),
    );
    write(
        &folder,
        "people/Person.cdm.json",
        &entity(
            "Person",
            r#"{"name": "Id", "dataFormat": "Int64"}, {"name": "Name"}"#,
        ),
    );
    write(
        &folder,
        "people/people.manifest.cdm.json",
        r#"{"manifestName": "People", "entities": [
          {"entityName": "Person", "entityPath": "Person.cdm.json/Person", "dataPartitions": [{"location": "p.csv"}]},
          {"entityName": "Sales", "entityPath": "../Sales.cdm.json/Sales", "dataPartitions": [{"location": "/Sales/2026/b.csv"}]}],
          "subManifests": [{"manifestName": "Top", "definition": "../default.manifest.cdm.json"}, {"definition": "../../out.manifest.cdm.json"}],
          "relationships": [{"fromEntity": "../Sales.cdm.json/Sales", "fromEntityAttribute": "Id", "toEntity": "Person.cdm.json/Person", "toEntityAttribute": "Id"}]}"#,
    );
    let change = |kind: &str, file: &str| {
        format!(
            r#"{{"location": "Sales/new/{file}.csv", "exhibitsTraits": [{{"traitReference": "is.partition.incremental",
            "arguments": [{{"name": "type", "value": "{kind}"}}]}}]}}"#
        )
    };
    let manifest = |pattern: &str| {
        write(
            &folder,
            "default.manifest.cdm.json",
            &format!(
                r#"{{"manifestName": "Lake", "entities": [
                  {{"entityName": "Sales", "entityPath": "Sales.cdm.json/Sales",
                   "dataPartitions": [{{"location": "Sales/2026/b.csv"}}],
                   "dataPartitionPatterns": [{{"name": "years", "rootLocation": "/Sales/", {pattern}}}],
                   "incrementalPartitions": [{}, {}]}},
                  {{"entityName": "Buyer", "entityPath": "people/people.manifest.cdm.json/Person"}}],
                  "subManifests": [{{"manifestName": "People", "definition": "people/people.manifest.cdm.json"}}]}}"#,
                change("Insert", "c"),
                change("Upsert", "d"),
            ),
        )
    };
    for pattern in [
        r#""globPattern": "/20*/**/*.csv""#,
        r#""regularExpression": "\\d{4}/(.+/)?[a-z]\\.csv""#,
        r#""regularExpression": "/\\d+/.*csv""#,
    ] {
        let (s, out) = open(&manifest(pattern));
        let m = s.model.as_ref().unwrap();
        let mut names: Vec<&str> = m.tables.iter().map(|t| t.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(names, ["Person", "Sales", "Sales (People)"], "{pattern}");
        let q = m_of(&s, "Sales");
        for (file, times) in [
            ("a.csv", 1),
            ("b.csv", 1),
            ("c.csv", 1),
            ("d.csv", 0),
            ("skip.txt", 0),
        ] {
            assert_eq!(q.matches(file).count(), times, "{pattern} {file}: {q}");
        }
        let r = &m.relationships[0];
        assert_eq!(
            (r.from_table.as_str(), r.to_table.as_str()),
            ("Sales (People)", "Person")
        );
        let said = out["notes"].to_string();
        for text in [
            "pattern `years` stands for the 2 files there now",
            "1 files of changed or deleted rows are not applied",
            "`../../out.manifest.cdm.json`) is not read (its path is not in the folder)",
        ] {
            assert!(said.contains(text), "{pattern} {text}: {said}");
        }
        assert!(!said.contains("Buyer"), "{said}");
    }
}
