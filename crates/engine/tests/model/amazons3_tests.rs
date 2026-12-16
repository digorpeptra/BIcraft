//! Amazon S3 (G21) through `Session::execute`, against the scripted fake S3 server of
//! `bicraft-amazons3` (feature `fake-server`), which checks every request's signature: the access
//! key kept in memory only, the Navigator's buckets and a folder and the M they write, a file read
//! and loaded with `allow_connectors: ["amazons3"]`, privacy levels keyed by the bucket's URL, Data
//! source settings, and the refusals (no key, a role ARN, another connector allowed).

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_amazons3::fake::{self, FakeServer, Object, Script};
use bicraft_engine::{AmazonS3Settings, Session};

// credentials of the fake server only, not AWS's
const KEY_ID: &str = "AKIAFAKES3ENGINE0001";
const SECRET: &str = "fake-s3-engine-secret/for+tests+only";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn server() -> FakeServer {
    let mut sc = Script::new(
        KEY_ID,
        SECRET,
        vec![
            ("archive", Vec::new()),
            (
                "sales",
                vec![
                    Object::new("2026/eu/notes.txt", b"hello"),
                    Object::new("total.csv", b"Region,Amount\nNorth,10\nSouth,32\n"),
                ],
            ),
        ],
    );
    sc.page_size = 1;
    fake::start(sc).unwrap()
}

/// A session that reaches the fake server over plain HTTP.
fn session(srv: &FakeServer) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.amazons3_settings = Some(AmazonS3Settings {
        encrypt: false,
        endpoint: Some(srv.endpoint()),
        ..AmazonS3Settings::default()
    });
    s
}

fn key(url: Option<&str>) -> Value {
    let mut p = json!({"kind": "amazons3", "access_key_id": KEY_ID, "secret_access_key": SECRET});
    if let Some(u) = url {
        p["url"] = json!(u);
    }
    p
}

#[test]
fn buckets_and_a_folder_from_navigator_to_load() {
    let srv = server();
    let mut s = session(&srv);
    let e = s
        .execute("source.navigate", &json!({"kind": "amazons3"}))
        .unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().requests.is_empty());

    let c = run(&mut s, "source.credentials", key(None));
    assert_eq!(
        (c["url"].as_str(), c["stored"].as_bool()),
        (Some("AmazonS3"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(SECRET));
    assert!(!format!("{:?}", s.amazons3_credentials).contains(SECRET));

    let nav = run(&mut s, "source.navigate", json!({"kind": "amazons3"}));
    assert_eq!(nav["allow_connectors"], json!(["amazons3"]));
    let names: Vec<&str> = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|i| i["name"].as_str())
        .collect();
    assert_eq!(names, ["archive", "sales"], "{nav}");

    // a folder: its own source, with its own key
    let url = srv.url("sales", "");
    run(&mut s, "source.credentials", key(Some(&url)));
    let nav = run(&mut s, "source.navigate", json!({"kind": "amazons3", "url": url}));
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(m.contains(&format!("AmazonS3.Storage(\"{url}\")")), "{m}");
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("azurestorage")).is_err());
    let preview = run(&mut s, "query.preview", p("amazons3"));
    let first: Vec<&Value> = preview["rows"].as_array().unwrap().iter().collect();
    assert!(
        first.len() == 2 && first[0].to_string().contains("2026"),
        "{preview}"
    );

    let csv = format!(
        "let\n    Source = AmazonS3.Storage(\"{url}\"),\n    File = Source{{[Name=\"total.csv\"]}}[Content],\n    \
         Table = Table.PromoteHeaders(Csv.Document(File))\nin\n    Table"
    );
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Sales", "m": csv}], "allow_connectors": ["amazons3"]}),
    );
    let dir = TempDir::new("engine-amazons3-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Sales"], "allow_connectors": ["amazons3"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Sales"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    assert!(srv.seen().requests.iter().all(|r| r.authorized));

    // the level set for the bucket covers a folder below it that a query names
    let folder = srv.url("sales", "2026/");
    run(
        &mut s,
        "expression.add",
        json!({"name": "Notes", "expression": format!("AmazonS3.Storage(\"{folder}\")")}),
    );
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "amazons3", "source": url, "level": "organizational"}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let row = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "amazons3" && x["source"].as_str().is_some_and(|u| u.contains("2026")))
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(
        (row["applies"].as_str(), row["credential"].as_str()),
        (Some("organizational"), Some("key")),
        "{row}"
    );
    assert!(
        settings["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "amazons3" && x["credential"] == "key"),
        "{settings}"
    );
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "amazons3", "url": url, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
}

#[test]
fn refusals_name_no_secret() {
    let srv = server();
    let mut s = session(&srv);
    for bad in [
        json!({"kind": "amazons3", "access_key_id": KEY_ID, "secret_access_key": SECRET, "authentication": "organizational"}),
        json!({"kind": "amazons3", "access_key_id": "short", "secret_access_key": SECRET}),
        json!({"kind": "amazons3", "url": "s3://sales/", "access_key_id": KEY_ID, "secret_access_key": SECRET}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(SECRET), "{e}");
    }
    run(&mut s, "source.credentials", key(None));
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "amazons3", "url": srv.endpoint()}),
        )
        .unwrap_err();
    assert!(e.contains("bucket"), "{e}");
    // a role ARN, and a query whose connector is not allowed, are refused before any request
    let url = srv.url("sales", "");
    let before = srv.seen().requests.len();
    for (expr, allow) in [
        (format!("AmazonS3.Storage(\"{url}\")"), json!([])),
        (
            format!("AmazonS3.Storage(\"{url}\", \"arn:aws:iam::123456789012:role/r\")"),
            json!(["amazons3"]),
        ),
    ] {
        let e = s
            .execute(
                "query.preview",
                &json!({"expression": expr, "allow_connectors": allow}),
            )
            .unwrap_err();
        assert!(!e.contains(SECRET), "{e}");
    }
    assert_eq!(srv.seen().requests.len(), before);
}
