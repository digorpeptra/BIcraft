//! The Azure Blob Storage, Data Lake Storage, Table Storage and HDInsight connectors against the
//! scripted fake storage server: Shared Key (the Blob and the Table service's strings), bearer,
//! shared access signature and anonymous requests, paging by marker and by continuation, the
//! files tables and their lazy contents, typed entities, errors, and the bounds that stop hostile
//! answers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use bicraft_azstorage::fake::{self, Blob, FakeServer, Hostile, Script};
use bicraft_azstorage::{AccountKey, AzStorageConnector, Credential, Sas, Settings, Token};
use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteValue};
use serde_json::json;

const ACCOUNT: &str = "devacct";
const TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.fake-storage-token";

fn key_text() -> String {
    base64::engine::general_purpose::STANDARD.encode(b"a test key of the fake storage account, not a secret")
}

fn script() -> Script {
    let raw = vec![
        Blob::new("sales.csv", b"Region,Amount\nNorth,10\nSouth,32\n", "text/csv"),
        Blob::new("2026/q1 & q2.CSV", b"x\n1\n", "text/csv"),
        Blob::new("2026/eu/notes.txt", b"hello", "text/plain"),
    ];
    let mut s = Script::new(
        ACCOUNT,
        &key_text(),
        TOKEN,
        vec![
            ("archive".into(), Vec::new()),
            ("logs".into(), vec![Blob::new("a.log", b"l", "text/plain")]),
            ("raw".into(), raw),
        ],
    );
    s.page_size = 1;
    s
}

fn settings() -> Settings {
    Settings {
        encrypt: false,
        ..Settings::default()
    }
}

fn connector(c: Credential, settings: Settings) -> AzStorageConnector {
    AzStorageConnector::new(Arc::new(move |_: &str| Ok(c.clone())), settings)
}

fn key() -> Credential {
    Credential::Key(AccountKey::new(&key_text()).unwrap())
}

fn fetch(
    c: &AzStorageConnector,
    function: &str,
    args: Vec<Arg>,
) -> Result<RemoteRows, bicraft_data::connect::ConnectError> {
    let mut s = c.open(function, &args)?;
    s.fetch(&RemoteQuery::default(), 100_000)
}

fn text(v: &RemoteValue) -> &str {
    match v {
        RemoteValue::Text(t) => t,
        other => panic!("not text: {other:?}"),
    }
}

fn column(rows: &RemoteRows, name: &str) -> usize {
    rows.columns.iter().position(|c| c.name == name).unwrap()
}

/// The table in the `Data` (or a folder's `Content`) of the row named `name`.
fn nested(rows: &RemoteRows, name: &str, col: &str) -> RemoteRows {
    let (n, d) = (column(rows, "Name"), column(rows, col));
    let row = rows.rows.iter().find(|r| text(&r[n]) == name).unwrap();
    match &row[d] {
        RemoteValue::Rows(l) => l.0.rows(100_000).unwrap(),
        other => panic!("not a table: {other:?}"),
    }
}

fn content(rows: &RemoteRows, name: &str) -> Vec<u8> {
    let (n, c) = (column(rows, "Name"), column(rows, "Content"));
    let row = rows.rows.iter().find(|r| text(&r[n]) == name).unwrap();
    match &row[c] {
        RemoteValue::Content(l) => l.0.read(1 << 20).unwrap(),
        other => panic!("not content: {other:?}"),
    }
}

fn start(s: Script) -> FakeServer {
    fake::start(s).unwrap()
}

#[test]
fn shared_key_lists_every_page_and_reads_a_blob() {
    let server = start(script());
    let c = connector(key(), settings());
    let rows = fetch(&c, "AzureStorage.Blobs", vec![Arg::Text(server.account_url())]).unwrap();
    let names: Vec<&str> = rows.rows.iter().map(|r| text(&r[0])).collect();
    // three pages of one container each, followed by NextMarker
    assert_eq!(names, ["archive", "logs", "raw"]);
    let blobs = nested(&rows, "raw", "Data");
    let names: Vec<&str> = blobs
        .rows
        .iter()
        .map(|r| text(&r[column(&blobs, "Name")]))
        .collect();
    assert_eq!(names, ["sales.csv", "2026/q1 & q2.CSV", "2026/eu/notes.txt"]);
    let row = &blobs.rows[1];
    assert_eq!(text(&row[column(&blobs, "Extension")]), ".csv");
    assert_eq!(
        text(&row[column(&blobs, "Folder Path")]),
        format!("{}/raw/", server.account_url())
    );
    assert!(matches!(
        row[column(&blobs, "Date modified")],
        RemoteValue::DateTime { year: 2026, .. }
    ));
    assert!(matches!(
        row[column(&blobs, "Date created")],
        RemoteValue::DateTime { day: 13, .. }
    ));
    assert_eq!(content(&blobs, "2026/q1 & q2.CSV"), b"x\n1\n");
    let seen = server.seen();
    assert!(
        seen.requests.iter().all(|r| r.authorized && r.auth == "key"),
        "{seen:?}"
    );
    let markers: Vec<Option<&str>> = seen
        .requests
        .iter()
        .filter(|r| r.path.is_empty())
        .map(|r| {
            r.query
                .iter()
                .find(|(k, _)| k == "marker")
                .map(|(_, v)| v.as_str())
        })
        .collect();
    assert_eq!(markers, [None, Some("1"), Some("2")]);
}

#[test]
fn bearer_token_wrong_key_and_anonymous() {
    let server = start(script());
    let url = server.account_url();
    let token = connector(Credential::Token(Token::new(TOKEN).unwrap()), settings());
    let bytes = token
        .contents(
            "AzureStorage.BlobContents",
            &[Arg::Text(format!("{url}/raw/sales.csv"))],
            1 << 20,
        )
        .unwrap();
    assert!(bytes.starts_with(b"Region,Amount"));
    assert_eq!(server.seen().requests.last().unwrap().auth, "token");

    let other = base64::engine::general_purpose::STANDARD.encode(b"another key");
    let wrong = connector(Credential::Key(AccountKey::new(&other).unwrap()), settings());
    let e = fetch(&wrong, "AzureStorage.Blobs", vec![Arg::Text(url.clone())]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(e.message.contains("AuthenticationFailed"), "{}", e.message);
    assert!(!e.message.contains(&other));

    let anonymous = connector(Credential::Anonymous, settings());
    let e = fetch(&anonymous, "AzureStorage.Blobs", vec![Arg::Text(url)]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    let mut public = script();
    public.public = true;
    let server = start(public);
    let rows = fetch(
        &anonymous,
        "AzureStorage.Blobs",
        vec![Arg::Text(server.account_url())],
    )
    .unwrap();
    assert_eq!(rows.rows.len(), 3);

    // no credential at all: the provider's message, before any request
    let none = AzStorageConnector::new(
        Arc::new(|k: &str| Err(format!("no credential for {k}"))),
        settings(),
    );
    let e = fetch(&none, "AzureStorage.Blobs", vec![Arg::Text(server.account_url())]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(e.message.contains("devacct"), "{}", e.message);
}

/// A test shared access signature (its `sig` is no signature of anything).
const SAS: &str = "sv=2022-11-02&ss=b&srt=sco&sp=rl&se=2027-01-01T00%3A00%3A00Z&sig=dGVzdC1zaWduYXR1cmU%3D";

/// A shared access signature goes in each request's query string as given, with no
/// `Authorization` header; a wrong one is a credential error that does not show it; it is never
/// sent to a plain-HTTP address other than a loopback one.
#[test]
fn shared_access_signature_in_the_query_string() {
    let mut s = script();
    s.sas = Some(SAS.into());
    let server = start(s);
    let url = server.account_url();
    let sas = connector(Credential::Sas(Sas::new(&format!("?{SAS}")).unwrap()), settings());
    let rows = fetch(&sas, "AzureStorage.Blobs", vec![Arg::Text(url.clone())]).unwrap();
    assert_eq!(rows.rows.len(), 3);
    let bytes = sas
        .contents(
            "AzureStorage.BlobContents",
            &[Arg::Text(format!("{url}/raw/sales.csv"))],
            1 << 20,
        )
        .unwrap();
    assert!(bytes.starts_with(b"Region,Amount"));
    let seen = server.seen();
    assert!(
        seen.requests.iter().all(|r| r.authorized && r.auth == "sas"),
        "{seen:?}"
    );
    // the listing's own parameters and the signature's, side by side
    let first = &seen.requests[0];
    assert!(
        first.query.iter().any(|(k, v)| k == "comp" && v == "list")
            && first
                .query
                .iter()
                .any(|(k, v)| k == "se" && v == "2027-01-01T00:00:00Z"),
        "{first:?}"
    );

    let wrong = SAS.replace("dGVzdC1zaWduYXR1cmU", "b3RoZXItc2lnbmF0dXJl");
    let other = connector(Credential::Sas(Sas::new(&wrong).unwrap()), settings());
    let e = fetch(&other, "AzureStorage.Blobs", vec![Arg::Text(url)]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(!e.message.contains("b3RoZXItc2lnbmF0dXJl"), "{}", e.message);

    // plain HTTP to another host: refused before any request
    let e = fetch(
        &sas,
        "AzureStorage.Blobs",
        vec![Arg::Text("http://devacct.blob.core.windows.net".into())],
    )
    .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(e.message.contains("HTTPS"), "{}", e.message);
    assert!(!e.message.contains("dGVzdC1zaWduYXR1cmU"), "{}", e.message);

    // what a token is
    for bad in [
        "",
        "sv=2022-11-02",
        "https://devacct.blob.core.windows.net/?sig=abc",
        "sig",
        "sig=a&sig=b",
    ] {
        assert!(Sas::new(bad).is_err(), "{bad}");
    }
    assert!(!format!("{:?}", Sas::new(SAS).unwrap()).contains("dGVzdC"));
}

#[test]
fn data_lake_flat_and_hierarchical() {
    let mut s = script();
    s.page_size = 2;
    let server = start(s);
    let c = connector(key(), settings());
    let url = format!("{}/raw", server.account_url());
    let flat = fetch(&c, "AzureStorage.DataLake", vec![Arg::Text(url.clone())]).unwrap();
    let names: Vec<&str> = flat
        .rows
        .iter()
        .map(|r| text(&r[column(&flat, "Name")]))
        .collect();
    // in the service's path order; the folders `2026` and `2026/eu` are left out; paged by
    // x-ms-continuation
    assert_eq!(names, ["notes.txt", "q1 & q2.CSV", "sales.csv"]);
    let folder = column(&flat, "Folder Path");
    assert_eq!(text(&flat.rows[0][folder]), format!("{url}/2026/eu/"));
    // creationTime, a Windows file time: Sun, 13 Dec 2026 08:00:00 GMT
    assert_eq!(
        flat.rows[0][column(&flat, "Date created")],
        RemoteValue::DateTime {
            year: 2026,
            month: 12,
            day: 13,
            millis: 8 * 3_600_000
        }
    );
    assert_eq!(text(&flat.rows[1][folder]), format!("{url}/2026/"));
    assert_eq!(content(&flat, "notes.txt"), b"hello");
    let continuations = server
        .seen()
        .requests
        .iter()
        .filter(|r| r.query.iter().any(|(k, _)| k == "continuation"))
        .count();
    assert!(continuations >= 2);

    // a folder of the URL: only what is below it
    let sub = fetch(
        &c,
        "AzureStorage.DataLake",
        vec![Arg::Text(format!("{url}/2026/eu"))],
    )
    .unwrap();
    assert_eq!(sub.rows.len(), 1);

    let tree = fetch(
        &c,
        "AzureStorage.DataLake",
        vec![
            Arg::Text(url.clone()),
            Arg::Record(vec![("HierarchicalNavigation".into(), Arg::Logical(true))]),
        ],
    )
    .unwrap();
    let names: Vec<&str> = tree
        .rows
        .iter()
        .map(|r| text(&r[column(&tree, "Name")]))
        .collect();
    assert_eq!(names, ["2026", "sales.csv"]);
    // a folder's creationTime of 0 is none; a file's is read
    let created = column(&tree, "Date created");
    assert_eq!(tree.rows[0][created], RemoteValue::Null);
    assert!(matches!(
        tree.rows[1][created],
        RemoteValue::DateTime { day: 13, .. }
    ));
    let level = nested(&tree, "2026", "Content");
    let names: Vec<&str> = level
        .rows
        .iter()
        .map(|r| text(&r[column(&level, "Name")]))
        .collect();
    assert_eq!(names, ["eu", "q1 & q2.CSV"]);
    assert_eq!(
        c.contents(
            "AzureStorage.DataLakeContents",
            &[Arg::Text(format!("{url}/2026/eu/notes.txt"))],
            100
        )
        .unwrap(),
        b"hello"
    );
}

#[test]
fn missing_items_are_catchable() {
    let server = start(script());
    let c = connector(key(), settings());
    let e = c
        .contents(
            "AzureStorage.BlobContents",
            &[Arg::Text(format!("{}/raw/none.csv", server.account_url()))],
            100,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(e.message.contains("BlobNotFound"), "{}", e.message);
    let e = fetch(
        &c,
        "AzureStorage.DataLake",
        vec![Arg::Text(format!("{}/nofs", server.account_url()))],
    )
    .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(e.message.contains("FilesystemNotFound"), "{}", e.message);
}

#[test]
fn hostile_answers_are_bounded() {
    let hostile = |h: Hostile| {
        let mut s = script();
        s.hostile = Some(h);
        start(s)
    };
    let small = Settings {
        max_page_bytes: 64 << 10,
        max_pages: 50,
        request_timeout: Duration::from_secs(20),
        ..settings()
    };
    let c = connector(key(), small);

    let server = hostile(Hostile::Endless);
    let t = Instant::now();
    let rows = fetch(&c, "AzureStorage.Blobs", vec![Arg::Text(server.account_url())]);
    let e = rows.unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(15));

    let server = hostile(Hostile::SameMarker);
    let e = fetch(&c, "AzureStorage.Blobs", vec![Arg::Text(server.account_url())]).unwrap_err();
    assert!(e.message.contains("same next marker"), "{}", e.message);
    let e = fetch(
        &c,
        "AzureStorage.DataLake",
        vec![Arg::Text(format!("{}/raw", server.account_url()))],
    )
    .unwrap_err();
    assert!(e.message.contains("same continuation"), "{}", e.message);

    let server = hostile(Hostile::Garbage);
    let e = fetch(&c, "AzureStorage.Blobs", vec![Arg::Text(server.account_url())]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");

    let server = hostile(Hostile::HugeLength);
    let e = c
        .contents(
            "AzureStorage.BlobContents",
            &[Arg::Text(format!("{}/raw/sales.csv", server.account_url()))],
            1 << 20,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");

    // the row cap holds across pages
    let server = start(script());
    let mut s = c
        .open("AzureStorage.Blobs", &[Arg::Text(server.account_url())])
        .unwrap();
    assert_eq!(
        s.fetch(&RemoteQuery::default(), 2).unwrap_err().kind,
        ConnectErrorKind::Limit
    );
}

#[test]
fn arguments_are_checked_before_any_request() {
    let c = connector(key(), Settings::default());
    for (f, args) in [
        (
            "AzureStorage.Blobs",
            vec![Arg::Text("http://127.0.0.1:9/acct".into())],
        ),
        (
            "AzureStorage.Blobs",
            vec![Arg::Text("https://acct.blob.core.windows.net/c".into())],
        ),
        (
            "AzureStorage.DataLake",
            vec![Arg::Text("https://acct.dfs.core.windows.net".into())],
        ),
        ("AzureStorage.Blobs", vec![Arg::Number(1.0)]),
        (
            "AzureStorage.Blobs",
            vec![
                Arg::Text("acct".into()),
                Arg::Record(vec![("Bogus".into(), Arg::Logical(true))]),
            ],
        ),
    ] {
        let e = c.open(f, &args).err().unwrap();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{f} {args:?}");
    }
    let e = c
        .contents(
            "AzureStorage.BlobContents",
            &[Arg::Text("https://acct.blob.core.windows.net/c".into())],
            1,
        )
        .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported);
}

/// An account with two tables, as the Table service writes their entities in JSON (minimal
/// metadata: `Edm.Int64`, `Edm.DateTime`, `Edm.Guid`, `Edm.Binary` and the special doubles
/// annotated; the entity of Learn's *Payload format* page among them).
fn table_script() -> Script {
    let mut s = script();
    s.tables = vec![
        (
            "Customers".into(),
            vec![
                json!({"PartitionKey": "eu", "RowKey": "1", "Timestamp": "2026-12-14T09:30:05.1234567Z",
                   "Name": "Contoso", "Orders@odata.type": "Edm.Int64", "Orders": "123456789012",
                   "Active": true, "Rating": 4.5, "Since@odata.type": "Edm.DateTime", "Since": "2008-10-01T15:25:05.2852025Z"}),
                json!({"PartitionKey": "eu", "RowKey": "2", "Timestamp": "2026-12-14T09:30:06Z", "Name": "Fabrikam",
                   "Score@odata.type": "Edm.Double", "Score": "NaN"}),
                json!({"PartitionKey": "us", "RowKey": "1", "Timestamp": "2026-12-14T09:30:07Z",
                   "DateTimeProperty@odata.type": "Edm.DateTime", "DateTimeProperty": "2013-08-02T17:37:43.9004348Z",
                   "BoolProperty": false, "BinaryProperty@odata.type": "Edm.Binary", "BinaryProperty": "AQIDBA==",
                   "DoubleProperty": 1234.1234, "GuidProperty@odata.type": "Edm.Guid",
                   "GuidProperty": "4185404a-5818-48c3-b9be-f217df0dba6f", "Int32Property": 1234,
                   "Int64Property@odata.type": "Edm.Int64", "Int64Property": "123456789012", "StringProperty": "test"}),
            ],
        ),
        ("Empty".into(), Vec::new()),
        (
            "Orders".into(),
            vec![json!({"PartitionKey": "p", "RowKey": "r", "Timestamp": "2026-12-14T09:30:05Z"})],
        ),
    ];
    s
}

fn table_url(server: &FakeServer) -> String {
    server.account_url()
}

fn record(v: &RemoteValue) -> &[(String, RemoteValue)] {
    match v {
        RemoteValue::Record(f) => f,
        other => panic!("not a record: {other:?}"),
    }
}

#[test]
fn tables_list_every_page_and_type_the_entities() {
    let server = start(table_script());
    let c = connector(key(), settings());
    let rows = fetch(&c, "AzureStorage.Tables", vec![Arg::Text(table_url(&server))]).unwrap();
    let names: Vec<&str> = rows.rows.iter().map(|r| text(&r[0])).collect();
    // three pages of one table each, continued by x-ms-continuation-NextTableName
    assert_eq!(names, ["Customers", "Empty", "Orders"]);
    assert!(nested(&rows, "Empty", "Data").rows.is_empty());
    let customers = nested(&rows, "Customers", "Data");
    let cols: Vec<&str> = customers.columns.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(cols, ["PartitionKey", "RowKey", "Timestamp", "Content"]);
    // three pages of one entity each, continued by NextPartitionKey and NextRowKey
    let keys: Vec<(&str, &str)> = customers
        .rows
        .iter()
        .map(|r| (text(&r[0]), text(&r[1])))
        .collect();
    assert_eq!(keys, [("eu", "1"), ("eu", "2"), ("us", "1")]);
    assert_eq!(
        customers.rows[0][2],
        RemoteValue::DateTime {
            year: 2026,
            month: 12,
            day: 14,
            millis: 34_205_123
        }
        .finer(4567)
    );
    // the other properties, in the answer's order, typed by their annotations
    let first = record(&customers.rows[0][3]);
    let names: Vec<&str> = first.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(names, ["Name", "Orders", "Active", "Rating", "Since"]);
    assert_eq!(first[1].1, RemoteValue::Int(123_456_789_012));
    assert_eq!(first[2].1, RemoteValue::Logical(true));
    assert_eq!(first[3].1, RemoteValue::Double(4.5));
    assert!(matches!(
        first[4].1.coarse(),
        Some((
            RemoteValue::DateTime {
                year: 2008,
                month: 10,
                day: 1,
                ..
            },
            2025
        ))
    ));
    assert!(matches!(record(&customers.rows[1][3])[1].1, RemoteValue::Double(d) if d.is_nan()));
    // Learn's example entity
    let learn = record(&customers.rows[2][3]);
    let get = |n: &str| &learn.iter().find(|(k, _)| k == n).unwrap().1;
    assert_eq!(*get("BinaryProperty"), RemoteValue::Binary(vec![1, 2, 3, 4]));
    assert_eq!(
        *get("GuidProperty"),
        RemoteValue::Text("4185404a-5818-48c3-b9be-f217df0dba6f".into())
    );
    assert_eq!(*get("Int32Property"), RemoteValue::Int(1234));
    assert_eq!(*get("Int64Property"), RemoteValue::Int(123_456_789_012));
    assert_eq!(*get("DoubleProperty"), RemoteValue::Double(1234.1234));
    assert_eq!(*get("BoolProperty"), RemoteValue::Logical(false));
    assert_eq!(*get("StringProperty"), RemoteValue::Text("test".into()));
    let seen = server.seen();
    assert!(
        seen.requests
            .iter()
            .all(|r| r.table && r.authorized && r.auth == "key"),
        "{seen:?}"
    );
    let continued: Vec<(Option<&str>, Option<&str>)> = seen
        .requests
        .iter()
        .filter(|r| r.path == "/Customers()")
        .map(|r| {
            let q = |n: &str| r.query.iter().find(|(k, _)| k == n).map(|(_, v)| v.as_str());
            (q("NextPartitionKey"), q("NextRowKey"))
        })
        .collect();
    assert_eq!(
        continued,
        [(None, None), (Some("eu"), Some("2")), (Some("us"), Some("1"))]
    );
    assert!(
        seen.requests
            .iter()
            .any(|r| r.query.iter().any(|(k, v)| k == "NextTableName" && v == "Orders"))
    );
}

#[test]
fn tables_take_a_token_and_refuse_other_credentials() {
    let server = start(table_script());
    let c = connector(Credential::Token(Token::new(TOKEN).unwrap()), settings());
    let rows = fetch(&c, "AzureStorage.Tables", vec![Arg::Text(table_url(&server))]).unwrap();
    assert_eq!(nested(&rows, "Orders", "Data").rows.len(), 1);
    assert!(
        server
            .seen()
            .requests
            .iter()
            .all(|r| r.auth == "token" && r.authorized)
    );

    // a wrong key is the service's AuthenticationFailed
    let wrong = Credential::Key(
        AccountKey::new(&base64::engine::general_purpose::STANDARD.encode(b"wrong")).unwrap(),
    );
    let e = fetch(
        &connector(wrong, settings()),
        "AzureStorage.Tables",
        vec![Arg::Text(table_url(&server))],
    )
    .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(e.message.contains("AuthenticationFailed"), "{}", e.message);

    // Learn lists the account key: a shared access signature and anonymous access are refused
    // before any request
    let server = start(table_script());
    let sas = Credential::Sas(Sas::new("sv=2021-12-02&ss=t&srt=sco&sp=rl&sig=c2lnbmF0dXJl").unwrap());
    for cred in [sas, Credential::Anonymous] {
        let e = fetch(
            &connector(cred, settings()),
            "AzureStorage.Tables",
            vec![Arg::Text(table_url(&server))],
        )
        .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
        assert!(e.message.contains("Azure Table Storage"), "{}", e.message);
    }
    assert!(server.seen().requests.is_empty());
}

#[test]
fn hdinsight_lists_containers_and_files_of_the_storage_account() {
    let mut s = script();
    s.public = true;
    let server = start(s);
    let account = Arg::Text(server.account_url());
    for cred in [key(), Credential::Anonymous] {
        let c = connector(cred, settings());
        for f in ["HdInsight.Containers", "HdInsight.Contents"] {
            let rows = fetch(&c, f, vec![account.clone()]).unwrap();
            let names: Vec<&str> = rows.rows.iter().map(|r| text(&r[0])).collect();
            assert_eq!(names, ["archive", "logs", "raw"], "{f}");
        }
        let files = fetch(
            &c,
            "HdInsight.Files",
            vec![account.clone(), Arg::Text("raw".into())],
        )
        .unwrap();
        assert_eq!(files.rows.len(), 3);
        assert_eq!(
            content(&files, "sales.csv"),
            b"Region,Amount\nNorth,10\nSouth,32\n"
        );
    }
    // Learn lists anonymous access and the account key for HDInsight (HDFS)
    let c = connector(Credential::Token(Token::new(TOKEN).unwrap()), settings());
    let e = fetch(&c, "HdInsight.Containers", vec![account.clone()]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials);
    assert!(e.message.contains("HDInsight"), "{}", e.message);
    let e = fetch(
        &connector(key(), settings()),
        "HdInsight.Files",
        vec![account, Arg::Text("none".into())],
    )
    .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource);
    assert!(e.message.contains("ContainerNotFound"), "{}", e.message);
}

#[test]
fn hostile_table_answers_are_bounded() {
    let hostile = |h: Hostile| {
        let mut s = table_script();
        s.hostile = Some(h);
        start(s)
    };
    let small = Settings {
        max_page_bytes: 64 << 10,
        max_pages: 50,
        request_timeout: Duration::from_secs(20),
        ..settings()
    };
    let c = connector(key(), small);
    let server = hostile(Hostile::Endless);
    let t = Instant::now();
    let e = fetch(&c, "AzureStorage.Tables", vec![Arg::Text(table_url(&server))]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    assert!(t.elapsed() < Duration::from_secs(15));
    let server = hostile(Hostile::SameMarker);
    let e = fetch(&c, "AzureStorage.Tables", vec![Arg::Text(table_url(&server))]).unwrap_err();
    assert!(e.message.contains("same continuation"), "{}", e.message);
    let server = hostile(Hostile::Garbage);
    let e = fetch(&c, "AzureStorage.Tables", vec![Arg::Text(table_url(&server))]).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Network, "{e:?}");
    // the row cap holds across the pages of a table's entities
    let server = start(table_script());
    let rows = fetch(&c, "AzureStorage.Tables", vec![Arg::Text(table_url(&server))]).unwrap();
    let customers = rows.rows.iter().find(|r| text(&r[0]) == "Customers").unwrap();
    let RemoteValue::Rows(l) = &customers[1] else {
        panic!("not a table")
    };
    assert_eq!(l.0.rows(2).unwrap_err().kind, ConnectErrorKind::Limit);
}

#[test]
fn table_and_hdinsight_arguments_are_checked_before_any_request() {
    let c = connector(key(), Settings::default());
    let rec = |n: &str, v: Arg| Arg::Record(vec![(n.into(), v)]);
    for (f, args) in [
        (
            "AzureStorage.Tables",
            vec![Arg::Text("https://acct.table.core.windows.net/Customers".into())],
        ),
        (
            "AzureStorage.Tables",
            vec![Arg::Text("acct".into()), rec("BlockSize", Arg::Number(4.0))],
        ),
        (
            "AzureStorage.Tables",
            vec![Arg::Text("acct".into()), rec("Timeout", Arg::Number(4.0))],
        ),
        ("AzureStorage.Tables", vec![Arg::Number(1.0)]),
        (
            "HdInsight.Containers",
            vec![Arg::Text("acct".into()), rec("Timeout", Arg::Duration(5000))],
        ),
        ("HdInsight.Files", vec![Arg::Text("acct".into())]),
        (
            "HdInsight.Files",
            vec![Arg::Text("acct".into()), Arg::Text("a/b".into())],
        ),
        (
            "HdInsight.Contents",
            vec![Arg::Text("https://acct.blob.core.windows.net/c".into())],
        ),
    ] {
        let e = c.open(f, &args).err().unwrap();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{f} {args:?}");
    }
    // Learn's Timeout is accepted
    assert!(
        c.open(
            "AzureStorage.Tables",
            &[Arg::Text("acct".into()), rec("Timeout", Arg::Duration(30_000))]
        )
        .is_ok()
    );
}

/// A OneLake of one workspace, `ws-sales`, holding a lakehouse's files and tables (OneLake's
/// account is always `onelake`, its filesystems the workspaces).
fn onelake_script() -> Script {
    let mut s = Script::new(
        "onelake",
        &key_text(),
        TOKEN,
        vec![(
            "ws-sales".into(),
            vec![
                Blob::new(
                    "Orders.Lakehouse/Files/2026/q1.csv",
                    b"Region,Amount\nNorth,10\n",
                    "text/csv",
                ),
                Blob::new("Orders.Lakehouse/Files/readme.txt", b"hello", "text/plain"),
                Blob::new(
                    "Orders.Lakehouse/Tables/t/part.parquet",
                    b"PAR1",
                    "application/octet-stream",
                ),
            ],
        )],
    );
    s.page_size = 1;
    s
}

fn onelake_settings(server: &FakeServer) -> Settings {
    Settings {
        onelake_url: server.account_url(),
        ..settings()
    }
}

fn token() -> Credential {
    Credential::Token(Token::new(TOKEN).unwrap())
}

/// `OneLake.Contents` lists the files under its path, recursively, as `AzureStorage.DataLake`
/// does (the workspace the filesystem, the rest of the path the directory), and reads a file's
/// `Content`, each request carrying the bearer token.
#[test]
fn onelake_lists_a_folder_and_reads_a_file() {
    let server = start(onelake_script());
    let c = connector(token(), onelake_settings(&server));
    let rows = fetch(
        &c,
        "OneLake.Contents",
        vec![
            Arg::Text("/ws-sales/Orders.Lakehouse/Files/".into()),
            Arg::Record(vec![("ConnectionTimeout".into(), Arg::Number(5.0))]),
        ],
    )
    .unwrap();
    let names: Vec<&str> = rows
        .rows
        .iter()
        .map(|r| text(&r[column(&rows, "Name")]))
        .collect();
    // the folder `2026` left out, the item's tables outside the path
    assert_eq!(names, ["q1.csv", "readme.txt"]);
    assert_eq!(
        text(&rows.rows[0][column(&rows, "Folder Path")]),
        format!("{}/ws-sales/Orders.Lakehouse/Files/2026/", server.account_url())
    );
    assert_eq!(content(&rows, "q1.csv"), b"Region,Amount\nNorth,10\n");
    let seen = server.seen();
    assert!(
        seen.requests.iter().all(|r| r.authorized && r.auth == "token"),
        "{seen:?}"
    );
    let listing = seen.requests.first().unwrap();
    assert_eq!(listing.path, "/ws-sales");
    assert!(
        listing
            .query
            .contains(&("directory".into(), "Orders.Lakehouse/Files".into())),
        "{listing:?}"
    );
}

/// OneLake Files takes a Microsoft Entra token only: an account key, a shared access signature
/// or anonymous access is refused before any request.
#[test]
fn onelake_takes_an_entra_token_only() {
    let server = start(onelake_script());
    for c in [
        key(),
        Credential::Sas(Sas::new(SAS).unwrap()),
        Credential::Anonymous,
    ] {
        let kind = c.kind();
        let c = connector(c, onelake_settings(&server));
        let e = fetch(
            &c,
            "OneLake.Contents",
            vec![Arg::Text("/ws-sales/Orders.Lakehouse".into())],
        )
        .unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{kind}: {e:?}");
        assert!(e.message.contains("Microsoft Entra"), "{}", e.message);
    }
    assert!(server.seen().requests.is_empty());
}

/// A path outside OneLake's shape, `/<workspace>/<item>[/<folder>…]` with the item an id or a
/// name with its type, and an option Learn does not document are refused before any request.
#[test]
fn onelake_paths_outside_its_shape_are_refused() {
    let server = start(onelake_script());
    let c = connector(token(), onelake_settings(&server));
    let ok = "/ws-sales/Orders.Lakehouse";
    for (path, options) in [
        ("", None),
        ("ws-sales/Orders.Lakehouse", None),
        ("/ws-sales", None),
        ("/ws-sales/Orders", None),
        ("/ws-sales/.Lakehouse", None),
        ("/ws-sales/../Orders.Lakehouse", None),
        ("/ws-sales/Orders.Lakehouse/../Other.Lakehouse", None),
        ("/ws-sales/Orders.Lakehouse/a\\b", None),
        ("/ws-sales/Orders.Lakehouse/a\nb", None),
        (
            "https://onelake.dfs.fabric.microsoft.com/ws-sales/Orders.Lakehouse",
            None,
        ),
        (
            ok,
            Some(Arg::Record(vec![(
                "HierarchicalNavigation".into(),
                Arg::Logical(true),
            )])),
        ),
        (
            ok,
            Some(Arg::Record(vec![("ConnectionTimeout".into(), Arg::Number(-1.0))])),
        ),
        (ok, Some(Arg::Number(1.0))),
    ] {
        let mut args = vec![Arg::Text(path.into())];
        args.extend(options);
        let e = c.open("OneLake.Contents", &args).err().unwrap();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{path:?}: {e:?}");
    }
    let long = format!("{ok}/{}", "a/".repeat(3000));
    assert!(c.open("OneLake.Contents", &[Arg::Text(long)]).is_err());
    // ids need no type
    let id = "/0f4c0b4e-1d2a-4c3b-9e8f-1234567890ab/5a6b7c8d-9e0f-4a1b-8c2d-3e4f5a6b7c8d/Files";
    assert!(c.open("OneLake.Contents", &[Arg::Text(id.into())]).is_ok());
    // a plain-HTTP endpoint only with encryption turned off
    let strict = connector(
        token(),
        Settings {
            encrypt: true,
            ..onelake_settings(&server)
        },
    );
    assert!(strict.open("OneLake.Contents", &[Arg::Text(ok.into())]).is_err());
    assert!(server.seen().requests.is_empty());
}

/// No error shows the bearer token, even one a server writes back in its answer.
#[test]
fn onelake_errors_never_show_the_token() {
    let mut s = onelake_script();
    s.hostile = Some(Hostile::EchoAuth);
    let server = start(s);
    let c = connector(token(), onelake_settings(&server));
    let e = fetch(
        &c,
        "OneLake.Contents",
        vec![Arg::Text("/ws-sales/Orders.Lakehouse/Files".into())],
    )
    .unwrap_err();
    assert!(e.message.contains("Unexpected authorization"), "{}", e.message);
    assert!(!e.message.contains(TOKEN), "the token is shown");
    // a refused token: the service's answer, without the token
    let server = start(onelake_script());
    let wrong = "eyJ0eXAiOiJKV1QifQ.another-token";
    let c = connector(
        Credential::Token(Token::new(wrong).unwrap()),
        onelake_settings(&server),
    );
    let e = fetch(
        &c,
        "OneLake.Contents",
        vec![Arg::Text("/ws-sales/Orders.Lakehouse/Files".into())],
    )
    .unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(!e.message.contains(wrong), "the token is shown");
}
