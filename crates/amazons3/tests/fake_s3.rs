//! The Amazon S3 connector against the scripted fake S3 server: SigV4-signed requests checked by
//! the server, buckets and folder levels across pages, lazy object reads, the bucket's region,
//! temporary credentials, refused credentials whose secrets appear in no error, the refused
//! arguments, and the bounds that stop hostile answers.

use std::sync::Arc;

use bicraft_amazons3::fake::{self, Bucket, FakeServer, Hostile, Object, Script};
use bicraft_amazons3::{AccessKey, AmazonS3Connector, Settings};
use bicraft_data::connect::{
    Arg, ConnectError, ConnectErrorKind, Connector, RemoteQuery, RemoteRows, RemoteValue,
};

// test credentials of the fake server only, not AWS's
const KEY_ID: &str = "AKIAFAKES3TESTKEY01";
const SECRET: &str = "fake-s3-secret/for+tests+only0123456789";
const TOKEN: &str = "FwoGZXIvYXdzEFAKESESSIONTOKENforTESTS==";

fn script() -> Script {
    let mut s = Script::new(
        KEY_ID,
        SECRET,
        vec![
            ("archive", Vec::new()),
            (
                "sales",
                vec![
                    Object::new("2026/q1 & q2.CSV", b"x\n1\n"),
                    Object::new("2026/eu/notes.txt", b"hello"),
                    Object::new("2026/", b""),
                    Object::new("readme.md", b"# sales"),
                    Object::new("total.csv", b"Region,Amount\nNorth,10\nSouth,32\n"),
                ],
            ),
        ],
    );
    s.page_size = 1;
    s
}

fn settings(server: &FakeServer) -> Settings {
    Settings {
        encrypt: false,
        endpoint: Some(server.endpoint()),
        ..Settings::default()
    }
}

fn connector(key: AccessKey, settings: Settings) -> AmazonS3Connector {
    AmazonS3Connector::new(Arc::new(move |_: &str| Ok(key.clone())), settings)
}

fn key() -> AccessKey {
    AccessKey::new(KEY_ID, SECRET, None).unwrap()
}

fn fetch(c: &AmazonS3Connector, args: Vec<Arg>) -> Result<RemoteRows, ConnectError> {
    let mut s = c.open("AmazonS3.Storage", &args)?;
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

fn names(rows: &RemoteRows) -> Vec<String> {
    let n = column(rows, "Name");
    rows.rows.iter().map(|r| text(&r[n]).to_string()).collect()
}

fn cell<'a>(rows: &'a RemoteRows, name: &str, col: &str) -> &'a RemoteValue {
    let (n, c) = (column(rows, "Name"), column(rows, col));
    &rows.rows.iter().find(|r| text(&r[n]) == name).unwrap()[c]
}

fn nested(rows: &RemoteRows, name: &str, col: &str) -> RemoteRows {
    match cell(rows, name, col) {
        RemoteValue::Rows(l) => l.0.rows(100_000).unwrap(),
        other => panic!("not a table: {other:?}"),
    }
}

fn content(rows: &RemoteRows, name: &str) -> Result<Vec<u8>, ConnectError> {
    match cell(rows, name, "Content") {
        RemoteValue::Content(l) => l.0.read(1 << 20),
        other => panic!("not content: {other:?}"),
    }
}

fn url(server: &FakeServer, bucket: &str, folder: &str) -> Vec<Arg> {
    vec![Arg::Text(server.url(bucket, folder))]
}

#[test]
fn signed_folder_levels_across_pages_and_an_object_read() {
    let server = fake::start(script()).unwrap();
    let c = connector(key(), settings(&server));
    let rows = fetch(&c, url(&server, "sales", "")).unwrap();
    // folders first, then the objects; the folder marker `2026/` is no row
    assert_eq!(names(&rows), ["2026", "readme.md", "total.csv"]);
    assert_eq!(
        text(cell(&rows, "total.csv", "Folder Path")),
        format!("{}/sales/", server.endpoint())
    );
    assert_eq!(text(cell(&rows, "total.csv", "Extension")), ".csv");
    assert!(matches!(
        cell(&rows, "total.csv", "Date modified"),
        RemoteValue::DateTime { year: 2026, .. }
    ));
    assert_eq!(
        content(&rows, "total.csv").unwrap(),
        b"Region,Amount\nNorth,10\nSouth,32\n"
    );
    let year = nested(&rows, "2026", "Content");
    assert_eq!(names(&year), ["eu", "q1 & q2.CSV"]);
    assert_eq!(content(&year, "q1 & q2.CSV").unwrap(), b"x\n1\n");
    assert_eq!(names(&nested(&year, "eu", "Content")), ["notes.txt"]);
    // a folder URL lists that level
    let eu = fetch(&c, url(&server, "sales", "2026/eu/")).unwrap();
    assert_eq!(names(&eu), ["notes.txt"]);
    let seen = server.seen();
    assert!(seen.requests.iter().all(|r| r.authorized), "{seen:?}");
    // one object per page: the top level took three pages, chained by continuation tokens
    let top: Vec<Option<&str>> = seen
        .requests
        .iter()
        .filter(|r| r.path == "/sales" && !r.query.iter().any(|(n, _)| n == "prefix"))
        .map(|r| {
            r.query
                .iter()
                .find(|(n, _)| n == "continuation-token")
                .map(|(_, v)| v.as_str())
        })
        .collect();
    assert_eq!(top, [None, Some("1"), Some("2")]);
}

#[test]
fn the_buckets_of_the_key_each_in_its_region() {
    let mut s = script();
    s.buckets.push(Bucket {
        name: "eu-data".into(),
        region: "eu-west-1".into(),
        objects: vec![Object::new("a.csv", b"a\n1\n")],
    });
    let server = fake::start(s).unwrap();
    let c = connector(key(), settings(&server));
    for args in [vec![], vec![Arg::Null, Arg::Null, Arg::Record(Vec::new())]] {
        let rows = fetch(&c, args).unwrap();
        assert_eq!(names(&rows), ["archive", "sales", "eu-data"]);
    }
    let rows = fetch(&c, vec![]).unwrap();
    let eu = nested(&rows, "eu-data", "Data");
    assert_eq!(content(&eu, "a.csv").unwrap(), b"a\n1\n");
    let seen = server.seen();
    assert!(seen.requests.iter().all(|r| r.authorized), "{seen:?}");
    // the bucket's own requests are signed for its region
    assert!(
        seen.requests
            .iter()
            .filter(|r| r.path.starts_with("/eu-data"))
            .all(|r| r.region == "eu-west-1")
    );
    // ListBuckets pages by continuation token
    assert!(
        seen.requests
            .iter()
            .any(|r| r.path == "/" && r.query.iter().any(|(n, v)| n == "continuation-token" && v == "2"))
    );
}

#[test]
fn a_bucket_signed_for_the_wrong_region_names_its_region() {
    let mut s = script();
    s.buckets[1].region = "ap-south-1".into();
    let server = fake::start(s).unwrap();
    let c = connector(key(), settings(&server));
    let e = fetch(&c, url(&server, "sales", "")).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    assert!(e.message.contains("ap-south-1"), "{}", e.message);
}

#[test]
fn temporary_credentials_carry_their_session_token() {
    let mut s = script();
    s.session_token = Some(TOKEN.into());
    let server = fake::start(s).unwrap();
    let with = AccessKey::new(KEY_ID, SECRET, Some(TOKEN)).unwrap();
    let rows = fetch(&connector(with, settings(&server)), url(&server, "sales", "")).unwrap();
    assert_eq!(content(&rows, "readme.md").unwrap(), b"# sales");
    let seen = server.seen();
    assert!(
        seen.requests.iter().all(|r| r.authorized && r.session_token),
        "{seen:?}"
    );
    // the same key without its token is refused, and no error shows the secrets
    let e = fetch(&connector(key(), settings(&server)), url(&server, "sales", "")).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
    assert!(!e.message.contains(SECRET) && !e.message.contains(TOKEN));
}

#[test]
fn a_wrong_secret_or_key_id_is_refused_without_showing_secrets() {
    let server = fake::start(script()).unwrap();
    let wrong = "another-secret-that-s3-does-not-know00";
    for (id, secret, code) in [
        (KEY_ID, wrong, "SignatureDoesNotMatch"),
        ("AKIAUNKNOWNKEYID0000", SECRET, "InvalidAccessKeyId"),
    ] {
        let k = AccessKey::new(id, secret, Some(TOKEN)).unwrap();
        let c = connector(k.clone(), settings(&server));
        let e = fetch(&c, url(&server, "sales", "")).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Credentials, "{e:?}");
        assert!(e.message.contains(code), "{}", e.message);
        for secret in [SECRET, wrong, TOKEN] {
            assert!(!e.message.contains(secret), "{}", e.message);
        }
        assert!(!format!("{k:?} {e:?}").contains(wrong));
    }
    // a missing credential is the provider's message
    let c = AmazonS3Connector::new(
        Arc::new(|_: &str| Err("no access key".to_string())),
        settings(&server),
    );
    let e = fetch(&c, url(&server, "sales", "")).unwrap_err();
    assert_eq!(
        (e.kind, e.message.as_str()),
        (ConnectErrorKind::Credentials, "no access key")
    );
}

#[test]
fn missing_items_and_refused_arguments() {
    let server = fake::start(script()).unwrap();
    let c = connector(key(), settings(&server));
    let e = fetch(&c, url(&server, "nosuchbucket", "")).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::DataSource, "{e:?}");
    assert!(e.message.contains("NoSuchBucket"), "{}", e.message);
    let refused = [
        vec![
            Arg::Text(server.url("sales", "")),
            Arg::Text("arn:aws:iam::123456789012:role/reader".into()),
        ],
        vec![
            Arg::Text(server.url("sales", "")),
            Arg::Null,
            Arg::Record(vec![("MaxKeys".into(), Arg::Number(5.0))]),
        ],
        vec![Arg::Text("s3://sales/2026/".into())],
    ];
    for args in refused {
        let e = fetch(&c, args).unwrap_err();
        assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{e:?}");
    }
    // plain HTTP only when encryption is off
    let strict = connector(
        key(),
        Settings {
            endpoint: Some(server.endpoint()),
            ..Settings::default()
        },
    );
    let e = fetch(&strict, url(&server, "sales", "")).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Unsupported, "{e:?}");
}

#[test]
fn hostile_answers_are_bounded() {
    let small = |server: &FakeServer| Settings {
        max_page_bytes: 64 << 10,
        max_pages: 50,
        ..settings(server)
    };
    for (hostile, kind) in [
        (Hostile::Endless, ConnectErrorKind::Limit),
        (Hostile::SameToken, ConnectErrorKind::Network),
        (Hostile::Garbage, ConnectErrorKind::Network),
    ] {
        let mut s = script();
        s.hostile = Some(hostile);
        let server = fake::start(s).unwrap();
        let c = connector(key(), small(&server));
        let e = fetch(&c, url(&server, "sales", "")).unwrap_err();
        assert_eq!(e.kind, kind, "{hostile:?}: {e:?}");
        let e = fetch(&c, vec![]).unwrap_err();
        assert_eq!(e.kind, kind, "{hostile:?} buckets: {e:?}");
    }
    let mut s = script();
    s.hostile = Some(Hostile::HugeLength);
    let server = fake::start(s).unwrap();
    let rows = fetch(&connector(key(), small(&server)), url(&server, "sales", "")).unwrap();
    let e = content(&rows, "readme.md").unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
    // a listing past the row cap stops
    let server = fake::start(script()).unwrap();
    let mut source = connector(key(), settings(&server))
        .open("AmazonS3.Storage", &url(&server, "sales", ""))
        .unwrap();
    let e = source.fetch(&RemoteQuery::default(), 2).unwrap_err();
    assert_eq!(e.kind, ConnectErrorKind::Limit, "{e:?}");
}

/// A key may start with a slash or hold two: the folder between them has no name.
#[test]
fn a_folder_without_a_name_is_listed_with_what_it_holds() {
    let objects = vec![Object::new("/x.csv", b"1"), Object::new("a.csv", b"2")];
    let script = Script::new(KEY_ID, SECRET, vec![("odd", objects)]);
    let server = fake::start(script).unwrap();
    let rows = fetch(&connector(key(), settings(&server)), url(&server, "odd", "")).unwrap();
    assert_eq!(names(&rows), ["", "a.csv"]);
    assert_eq!(names(&nested(&rows, "", "Content")), ["x.csv"]);
}
