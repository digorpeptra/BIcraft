//! Get data › Azure Blob Storage and Azure Data Lake Storage Gen2 (G21, G58) through
//! `Session::execute`, against the scripted fake storage server of `bicraft-azstorage` (feature
//! `fake-server`): the account key and the access token kept in memory only, the Navigator's
//! containers and the M it writes, a CSV blob combined into a table with `Csv.Document`, a Data
//! Lake folder's files, load and refresh with `allow_connectors: ["azurestorage"]`, privacy levels
//! keyed by the account whether the query names it or its URL, Data source settings, the
//! refusals (no credential, another connector allowed), and OneLake Files over the same
//! connector.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_azstorage::fake::{self, Blob, Script};
use bicraft_engine::{AzStorageSettings, Session};

const TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.engine-storage-token";

/// The fake account's key: "the engine test's fake account key" in base64, no secret.
const KEY: &str = "dGhlIGVuZ2luZSB0ZXN0J3MgZmFrZSBhY2NvdW50IGtleQ==";

fn key() -> String {
    KEY.to_string()
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn script() -> Script {
    let mut sc = Script::new(
        "shopdata",
        &key(),
        TOKEN,
        vec![
            ("logs".into(), vec![Blob::new("a.log", b"x", "text/plain")]),
            (
                "raw".into(),
                vec![
                    Blob::new(
                        "sales.csv",
                        b"Region,Amount\r\nNorth,10\r\nSouth,32\r\n",
                        "text/csv",
                    ),
                    Blob::new("2026/eu/notes.txt", b"hello", "text/plain"),
                ],
            ),
        ],
    );
    sc.page_size = 1;
    sc
}

/// A session that reaches the fake server over plain HTTP.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.azstorage_settings = Some(AzStorageSettings {
        encrypt: false,
        ..AzStorageSettings::default()
    });
    s
}

#[test]
fn blobs_from_get_data_to_refresh() {
    let srv = fake::start(script()).unwrap();
    let account = srv.account_url();
    let mut s = session();
    let browse = json!({"kind": "azurestorage", "account": account});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(
        e.contains("source.credentials") && e.contains("source.sign_in"),
        "{e}"
    );
    assert!(srv.seen().requests.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        // without a kind, `account` names an Azure Storage credential (`key` alone a web one)
        json!({"account": account, "key": key()}),
    );
    assert_eq!(
        (c["authentication"].as_str(), c["stored"].as_bool()),
        (Some("key"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(&key()));
    assert!(!format!("{:?}", s.azstorage_credentials).contains(&key()));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["azurestorage"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["logs", "raw"], "{nav}");
    let m = items[1]["m"].as_str().unwrap().to_string();
    assert!(m.contains(&format!("AzureStorage.Blobs(\"{account}\")")), "{m}");
    assert!(m.contains("Source{[Name=\"raw\"]}[Data]"), "{m}");

    // the blob's Content read by Csv.Document, as a combined file is
    let csv = format!(
        "let\n    Files = AzureStorage.Blobs(\"{account}\"){{[Name=\"raw\"]}}[Data],\n    \
         Csv = Csv.Document(Files{{[Name=\"sales.csv\"]}}[Content], [Delimiter=\",\"]),\n    \
         Promoted = Table.PromoteHeaders(Csv)\nin\n    Promoted"
    );
    let p = |c: &str| json!({"expression": csv, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("kusto")).is_err());
    let preview = run(&mut s, "query.preview", p("azurestorage"));
    assert_eq!(preview["columns"].as_array().map(Vec::len), Some(2), "{preview}");
    assert_eq!(
        preview["rows"],
        json!([["North", "10"], ["South", "32"]]),
        "{preview}"
    );

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": csv}], "allow_connectors": ["azurestorage"]}),
    );
    let dir = TempDir::new("engine-azstorage-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Sales"], "allow_connectors": ["azurestorage"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Sales"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    let seen = srv.seen();
    assert!(
        seen.requests.iter().all(|r| r.authorized && r.auth == "key"),
        "{:?}",
        seen.requests
    );

    // the level set for the account's name applies to the query that names its URL
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "azurestorage", "source": account, "level": "organizational"}),
    );
    assert_eq!(level["kind"], "azurestorage", "{level}");
    let settings = run(&mut s, "source.settings", json!({}));
    let found: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "azurestorage")
        .collect();
    let [source] = found.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(source["credential"], "key", "{source}");
    assert_eq!(source["privacy"], "organizational", "{source}");
    assert_eq!(source["functions"], json!(["AzureStorage.Blobs"]), "{source}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "azurestorage", "account": account, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.azstorage_credentials.get(&account).is_none());
}

/// A container named in `source.navigate` lists as a folder does: its file list (the columns that
/// load) and its CSV files appended, both loading as tables with those columns.
#[test]
fn a_container_lists_as_a_folder_and_its_csv_files_load() {
    let srv = fake::start(script()).unwrap();
    let account = srv.account_url();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "azurestorage", "account": account, "key": key()}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "azurestorage", "account": account, "container": "raw"}),
    );
    assert_eq!(nav["container"], "raw", "{nav}");
    let items = nav["items"].as_array().unwrap();
    let kinds: Vec<(&str, &str)> = items
        .iter()
        .filter_map(|i| Some((i["name"].as_str()?, i["kind"].as_str()?)))
        .collect();
    assert_eq!(
        kinds,
        [("raw", "Folder"), ("raw (combined)", "Combined")],
        "{nav}"
    );
    let combined = items[1]["m"].as_str().unwrap().to_string();
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": combined, "allow_connectors": ["azurestorage"]}),
    );
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(2), "{preview}");
    let tables: Vec<serde_json::Value> = items
        .iter()
        .map(|i| json!({"name": i["name"], "m": i["m"]}))
        .collect();
    run(
        &mut s,
        "source.load",
        json!({"tables": tables, "allow_connectors": ["azurestorage"]}),
    );
    // the file list loads its columns that load (no Content or Attributes)
    let files = run(&mut s, "table.rows", json!({"table": "raw"}));
    let columns: Vec<&str> = files["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(
        columns,
        [
            "Name",
            "Extension",
            "Date accessed",
            "Date modified",
            "Date created",
            "Folder Path"
        ],
        "{files}"
    );
    let combined = run(&mut s, "table.rows", json!({"table": "raw (combined)"}));
    assert!(combined["columns"].to_string().contains("Region"), "{combined}");
    // another kind does not take a container
    assert!(
        s.execute(
            "source.navigate",
            &json!({"kind": "sqlserver", "server": "x", "database": "y", "container": "raw"})
        )
        .is_err()
    );
}

#[test]
fn data_lake_with_a_token() {
    let srv = fake::start(script()).unwrap();
    let url = format!("{}/raw", srv.account_url());
    let mut s = session();
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "azurestorage", "account": url, "authentication": "token", "token": TOKEN}),
    );
    assert_eq!(c["authentication"], "token", "{c}");
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "azurestorage", "url": url}),
    );
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(m.contains(&format!("AzureStorage.DataLake(\"{url}\")")), "{m}");
    // the folder's files, then its CSV files appended
    assert_eq!(nav["items"][1]["kind"], "Combined", "{nav}");
    let names = format!(
        "let\n    T = {},\n    Names = Table.SelectColumns(T, {{\"Name\"}})\nin\n    Names",
        m.replace('\n', "\n    ")
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": names, "allow_connectors": ["azurestorage"]}),
    );
    assert!(
        preview.to_string().contains("notes.txt") && preview.to_string().contains("sales.csv"),
        "{preview}"
    );
    let text = format!(
        "#table({{\"Text\"}}, {{{{Text.FromBinary(AzureStorage.DataLakeContents(\"{url}/2026/eu/notes.txt\"))}}}})"
    );
    let v = run(
        &mut s,
        "query.preview",
        json!({"expression": text, "allow_connectors": ["azurestorage"]}),
    );
    assert!(v.to_string().contains("hello"), "{v}");
    assert!(
        srv.seen()
            .requests
            .iter()
            .all(|r| r.authorized && r.auth == "token")
    );
}

/// OneLake Files: `source.navigate {kind: onelake, path}` lists the folder's files over
/// `OneLake.Contents`, its CSV files combine and load through the Azure Storage connector with
/// the token kept for the account `onelake`, a path outside OneLake's shape is refused before
/// any request, and Data source settings list the OneLake source.
#[test]
fn onelake_files_with_a_token() {
    let sc = Script::new(
        "onelake",
        &key(),
        TOKEN,
        vec![(
            "ws-sales".into(),
            vec![
                Blob::new(
                    "Orders.Lakehouse/Files/sales.csv",
                    b"Region,Amount\r\nNorth,10\r\nSouth,32\r\n",
                    "text/csv",
                ),
                Blob::new(
                    "Orders.Lakehouse/Tables/t/part.parquet",
                    b"PAR1",
                    "application/octet-stream",
                ),
            ],
        )],
    );
    let srv = fake::start(sc).unwrap();
    let mut s = session();
    s.azstorage_settings = Some(AzStorageSettings {
        encrypt: false,
        onelake_url: srv.account_url(),
        ..AzStorageSettings::default()
    });
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "onelake", "path": "/ws-sales"}),
        )
        .unwrap_err();
    assert!(e.contains("names no item"), "{e}");
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "azurestorage", "account": srv.account_url(), "authentication": "token", "token": TOKEN}),
    );
    let path = "/ws-sales/Orders.Lakehouse/Files";
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "onelake", "path": path}),
    );
    assert_eq!(nav["allow_connectors"], json!(["azurestorage"]), "{nav}");
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(m.contains(&format!("OneLake.Contents(\"{path}\")")), "{m}");
    assert_eq!(nav["items"][1]["kind"], "Combined", "{nav}");
    let combined = nav["items"][1]["m"].as_str().unwrap().to_string();
    let p = |c: &str| json!({"expression": combined, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("kusto")).is_err());
    let preview = run(&mut s, "query.preview", p("azurestorage"));
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(2), "{preview}");
    assert!(
        srv.seen()
            .requests
            .iter()
            .all(|r| r.authorized && r.auth == "token")
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": combined}], "allow_connectors": ["azurestorage"]}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let found: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["functions"] == json!(["OneLake.Contents"]))
        .collect();
    let [source] = found.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(source["kind"], "azurestorage", "{source}");
}

/// Get data › Azure Table Storage: the Navigator lists the account's tables, an item previews as
/// PartitionKey, RowKey, Timestamp and the Content record, and loads once Content is expanded;
/// a shared access signature, which Learn does not list for this connector, is refused.
#[test]
fn tables_from_get_data_to_load() {
    let mut sc = script();
    sc.tables = vec![
        (
            "Customers".into(),
            vec![
                json!({"PartitionKey": "eu", "RowKey": "1", "Timestamp": "2026-12-14T09:30:05Z",
                       "Name": "Contoso", "Orders@odata.type": "Edm.Int64", "Orders": "12"}),
                json!({"PartitionKey": "us", "RowKey": "2", "Timestamp": "2026-12-14T09:30:06Z",
                       "Name": "Fabrikam", "Orders@odata.type": "Edm.Int64", "Orders": "30"}),
            ],
        ),
        ("Orders".into(), Vec::new()),
    ];
    let srv = fake::start(sc).unwrap();
    let account = srv.account_url();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "azurestorage", "account": account, "key": key()}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "azurestorage", "account": account, "service": "table"}),
    );
    assert_eq!(nav["service"], "table", "{nav}");
    let items = nav["items"].as_array().unwrap();
    let names: Vec<(&str, &str)> = items
        .iter()
        .filter_map(|i| Some((i["name"].as_str()?, i["kind"].as_str()?)))
        .collect();
    assert_eq!(names, [("Customers", "Table"), ("Orders", "Table")], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(m.contains(&format!("AzureStorage.Tables(\"{account}\")")), "{m}");
    assert!(m.contains("Source{[Name=\"Customers\"]}[Data]"), "{m}");
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["azurestorage"]}),
    );
    let columns: Vec<&str> = preview["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str().or(c.as_str()))
        .collect();
    assert_eq!(
        columns,
        ["PartitionKey", "RowKey", "Timestamp", "Content"],
        "{preview}"
    );
    // the Content record expanded, as a query written in Power Query's editor does
    let expanded = format!(
        "let\n    T = {},\n    Expanded = Table.ExpandRecordColumn(T, \"Content\", {{\"Name\", \"Orders\"}})\nin\n    Expanded",
        m.replace('\n', "\n    ")
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Customers", "m": expanded}], "allow_connectors": ["azurestorage"]}),
    );
    let dir = TempDir::new("engine-aztables-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Customers"], "allow_connectors": ["azurestorage"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Customers"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    assert!(rows.to_string().contains("Fabrikam"), "{rows}");
    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "azurestorage")
        .cloned()
        .unwrap();
    assert_eq!(source["functions"], json!(["AzureStorage.Tables"]), "{source}");
    assert_eq!(source["credential"], "key", "{source}");
    assert!(
        srv.seen()
            .requests
            .iter()
            .all(|r| r.table && r.authorized && r.auth == "key"),
        "{:?}",
        srv.seen().requests
    );

    // a shared access signature is refused for Table Storage, before any request
    let before = srv.seen().requests.len();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "azurestorage", "account": account, "authentication": "sas", "token": "sv=2021-12-02&sig=c2lnbmF0dXJl"}),
    );
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "azurestorage", "account": account, "service": "table"}),
        )
        .unwrap_err();
    assert!(e.contains("Azure Table Storage"), "{e}");
    assert_eq!(srv.seen().requests.len(), before);
    for bad in [
        json!({"kind": "azurestorage", "account": account, "service": "queue"}),
        json!({"kind": "azurestorage", "account": account, "service": "table", "container": "raw"}),
        json!({"kind": "azurestorage", "url": format!("{account}/raw"), "service": "hdinsight"}),
        json!({"kind": "sqlserver", "server": "x", "service": "table"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
}

/// Get data › Azure HDInsight (HDFS) over the cluster's storage account: the containers through
/// `HdInsight.Containers`, a container's files through `HdInsight.Files`, anonymously.
#[test]
fn hdinsight_lists_the_storage_account() {
    let mut sc = script();
    sc.public = true;
    let srv = fake::start(sc).unwrap();
    let account = srv.account_url();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "azurestorage", "account": account, "authentication": "anonymous"}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "azurestorage", "account": account, "service": "hdinsight"}),
    );
    let m = nav["items"][1]["m"].as_str().unwrap().to_string();
    assert!(m.contains(&format!("HdInsight.Containers(\"{account}\")")), "{m}");
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "azurestorage", "account": account, "service": "hdinsight", "container": "raw"}),
    );
    let combined = nav["items"][1]["m"].as_str().unwrap().to_string();
    assert!(
        combined.contains(&format!("HdInsight.Files(\"{account}\", \"raw\")")),
        "{combined}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": combined, "allow_connectors": ["azurestorage"]}),
    );
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(2), "{preview}");
    assert!(
        srv.seen()
            .requests
            .iter()
            .all(|r| r.auth == "anonymous" && r.authorized)
    );
}
