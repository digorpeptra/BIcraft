//! The Azure Blob Storage and Data Lake Storage connectors against the scripted fake storage
//! server: Shared Key, bearer, shared access signature and anonymous requests, paging by marker and by continuation,
//! the files tables and their lazy contents, errors, and the bounds that stop hostile answers.

use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use bicraft_azstorage::fake::{self, Blob, FakeServer, Hostile, Script};
use bicraft_azstorage::{AccountKey, AzStorageConnector, Credential, Sas, Settings, Token};
use bicraft_data::connect::{Arg, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteValue};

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
