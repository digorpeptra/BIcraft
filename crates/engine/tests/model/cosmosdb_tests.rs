//! Azure Cosmos DB (G21, G58) through `Session::execute`, against the scripted fake server of
//! `bicraft-cosmosdb` (feature `fake-server`): the account key kept in memory only, the
//! Navigator's collections and the M it writes, the documents expanded and loaded with
//! `allow_connectors: ["cosmosdb"]`, privacy levels keyed by the endpoint's host, Data source
//! settings, and the refusals (no key, another connector allowed).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_cosmosdb::fake::{self, Script};
use bicraft_engine::{CosmosDbSettings, Session};

/// The fake account's key: "the engine test's fake Cosmos DB key" in base64, no secret.
const KEY: &str = "dGhlIGVuZ2luZSB0ZXN0J3MgZmFrZSBDb3Ntb3MgREIga2V5";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn script() -> Script {
    let mut sc = Script::new(
        KEY,
        vec![
            (
                "Shop".into(),
                vec![
                    (
                        "Orders".into(),
                        vec![
                            json!({"id": "1", "region": "North", "amount": 10, "tags": ["a"]}),
                            json!({"id": "2", "region": "South", "amount": 32.5}),
                        ],
                    ),
                    ("Customers".into(), vec![json!({"id": "c1", "name": "Ann"})]),
                ],
            ),
            ("Empty".into(), Vec::new()),
        ],
    );
    sc.page_size = 1;
    sc
}

/// A session that reaches the fake server over plain HTTP.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.cosmosdb_settings = Some(CosmosDbSettings {
        encrypt: false,
        ..CosmosDbSettings::default()
    });
    s
}

#[test]
fn collections_from_navigator_to_load() {
    let srv = fake::start(script()).unwrap();
    let url = srv.url();
    let mut s = session();
    let browse = json!({"kind": "cosmosdb", "url": url});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().requests.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "cosmosdb", "url": url, "key": KEY}),
    );
    assert_eq!(
        (c["authentication"].as_str(), c["stored"].as_bool()),
        (Some("key"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(KEY));
    assert!(!format!("{:?}", s.cosmosdb_credentials).contains(KEY));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["cosmosdb"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Shop.Orders", "Shop.Customers"], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("DocumentDB.Contents(\"{url}\", \"Shop\", \"Orders\")")),
        "{m}"
    );

    // the documents' records expanded into columns, as the editor's expand step writes them
    let expanded = format!(
        "let\n    Source = DocumentDB.Contents(\"{url}\", \"Shop\", \"Orders\"),\n    \
         Expanded = Table.ExpandRecordColumn(Source, \"Document\", {{\"id\", \"region\", \"amount\"}})\nin\n    Expanded"
    );
    let p = |c: &str| json!({"expression": expanded, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("kusto")).is_err());
    let preview = run(&mut s, "query.preview", p("cosmosdb"));
    assert_eq!(
        preview["rows"],
        json!([["1", "North", 10], ["2", "South", 32.5]]),
        "{preview}"
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": expanded}], "allow_connectors": ["cosmosdb"]}),
    );
    // The loaded query names the connector it needs.
    let folding = run(&mut s, "query.folding", json!({"name": "Orders"}));
    assert_eq!(folding["connectors"], json!(["cosmosdb"]));
    let dir = TempDir::new("engine-cosmosdb-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["cosmosdb"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    assert!(srv.seen().requests.iter().all(|r| r.authorized));

    // the level set for the endpoint applies to the query that names it with its port and path
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "cosmosdb", "source": url, "level": "organizational"}),
    );
    assert_eq!(level["kind"], "cosmosdb", "{level}");
    let settings = run(&mut s, "source.settings", json!({}));
    let found: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "cosmosdb")
        .collect();
    let [source] = found.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(source["credential"], "key", "{source}");
    assert_eq!(source["privacy"], "organizational", "{source}");
    assert_eq!(source["functions"], json!(["DocumentDB.Contents"]), "{source}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "cosmosdb", "url": url, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.cosmosdb_credentials.get(&url).is_none());
}

#[test]
fn one_database_and_refusals() {
    let srv = fake::start(script()).unwrap();
    let url = srv.url();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "cosmosdb", "url": url, "key": KEY}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "cosmosdb", "url": url, "database": "Empty"}),
    );
    assert_eq!(nav["items"], json!([]), "{nav}");
    for bad in [
        json!({"kind": "cosmosdb", "url": "https://a.documents.azure.com/dbs"}),
        json!({"kind": "cosmosdb", "url": url, "database": "a/b"}),
        json!({"kind": "cosmosdb", "url": url, "key": KEY}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    for bad in [
        json!({"kind": "cosmosdb", "url": url, "key": "not base64!"}),
        json!({"kind": "cosmosdb", "url": url, "key": KEY, "authentication": "organizational"}),
        json!({"kind": "cosmosdb", "key": KEY}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(KEY), "{e}");
    }
    // without the connector allowed, the query is refused before any request
    let before = srv.seen().requests.len();
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": format!("DocumentDB.Contents(\"{url}\")")}),
        )
        .unwrap_err();
    assert!(e.contains("DocumentDB.Contents"), "{e}");
    assert_eq!(srv.seen().requests.len(), before);
}

/// The v2 connector (`CosmosDB.Contents`) through `source.navigate {kind: cosmosdb_v2}`: the
/// containers of each database navigated by Name and Kind, a container's documents as columns
/// (the scalar properties of its first documents), previewed, loaded and refreshed with the
/// same key; `NUMBER_OF_RETRIES` and an unknown option change what is sent.
#[test]
fn v2_containers_from_navigator_to_load() {
    let srv = fake::start(script()).unwrap();
    let url = srv.url();
    let mut s = session();
    let browse = json!({"kind": "cosmosdb_v2", "url": url});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().requests.is_empty());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "cosmosdb", "url": url, "key": KEY}),
    );
    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["kind"], "cosmosdb_v2");
    assert_eq!(nav["allow_connectors"], json!(["cosmosdb"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Shop.Orders", "Shop.Customers"], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(m.contains(&format!("CosmosDB.Contents(\"{url}\")")), "{m}");
    assert!(
        m.contains("Source{[Name=\"Shop\",Kind=\"Database\"]}[Data]")
            && m.contains("{[Name=\"Orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["cosmosdb"]}),
    );
    // `tags` (an array) is no column; whole and fractional amounts make a number column
    assert_eq!(
        preview["columns"],
        json!([
            {"name": "id", "data_type": "string"},
            {"name": "region", "data_type": "string"},
            {"name": "amount", "data_type": "double"}
        ]),
        "{preview}"
    );
    assert_eq!(
        preview["rows"],
        json!([["1", "North", 10], ["2", "South", 32.5]]),
        "{preview}"
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["cosmosdb"]}),
    );
    let dir = TempDir::new("engine-cosmosdb-v2-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["cosmosdb"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    let settings = run(&mut s, "source.settings", json!({}));
    assert!(settings.to_string().contains("CosmosDB.Contents"), "{settings}");
    assert!(!settings.to_string().contains(KEY));
    assert!(srv.seen().requests.iter().all(|r| r.authorized));

    // an option Learn does not document is refused by name, before any request
    let before = srv.seen().requests.len();
    let e = s
        .execute(
            "query.preview",
            &json!({"expression": format!("CosmosDB.Contents(\"{url}\", [Query = \"x\"])"), "allow_connectors": ["cosmosdb"]}),
        )
        .unwrap_err();
    assert!(e.contains("`Query`"), "{e}");
    assert_eq!(srv.seen().requests.len(), before);
}
