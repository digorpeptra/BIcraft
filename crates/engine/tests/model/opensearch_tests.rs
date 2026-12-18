//! OpenSearch Project and Amazon OpenSearch Service (G21) through `Session::execute`, against the
//! scripted fake cluster of `bicraft-opensearch` (feature `fake-server`), which checks each
//! request's sign-in: the credential kept in memory only, the Navigator's indexes and the M they
//! write, an index previewed and loaded with `allow_connectors: ["opensearch"]` across cursor
//! pages, an AWS-signed cluster, Data source settings, and the refusals. Then Elasticsearch
//! (`kind: elasticsearch`) the same way, against the fake's Elasticsearch mode.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{OpenSearchSettings, Session};
use bicraft_opensearch::fake::{self, Auth, FakeServer, Index, Script};

// credentials of the fake server only
const USER: &str = "reader";
const PASSWORD: &str = "os-engine-pass-for-tests";
const KEY_ID: &str = "AKIAFAKEOSENGINE0001";
const SECRET: &str = "fake-opensearch-engine-secret";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn server(auth: Auth) -> FakeServer {
    let rows: Vec<Vec<Value>> = (1..=5)
        .map(|i: i64| {
            vec![
                json!(format!("North{i}")),
                json!(i * 10),
                json!(format!("2026-03-0{i} 08:00:00")),
            ]
        })
        .collect();
    fake::start(Script::new(
        vec![
            Index::new(
                "orders",
                &[("region", "keyword"), ("amount", "long"), ("at", "timestamp")],
                &rows,
            ),
            Index::new(".kibana", &[("x", "keyword")], &[]),
        ],
        auth,
    ))
    .unwrap()
}

/// A session that reaches the fake server over plain HTTP, two rows a page.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.opensearch_settings = Some(OpenSearchSettings {
        credentials_over_http: true,
        fetch_size: 2,
        ..OpenSearchSettings::default()
    });
    s
}

#[test]
fn indexes_from_navigator_to_load_with_basic_sign_in() {
    let srv = server(Auth::Basic {
        user: USER.into(),
        password: PASSWORD.into(),
    });
    let mut s = session();
    let nav =
        |port: u16| json!({"kind": "opensearch", "server": "127.0.0.1", "port": port, "use_ssl": false});
    // no credential: anonymous, refused by the cluster as a credentials error
    let e = s.execute("source.navigate", &nav(srv.port())).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");

    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "opensearch", "server": "127.0.0.1", "authentication": "basic", "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["server"].as_str(), c["authentication"].as_str()),
        (Some("127.0.0.1"), Some("basic")),
        "{c}"
    );
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.opensearch_credentials).contains(PASSWORD));

    let nav = run(&mut s, "source.navigate", nav(srv.port()));
    assert_eq!(nav["allow_connectors"], json!(["opensearch"]));
    let item = nav["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "orders")
        .unwrap_or_else(|| panic!("{nav}"));
    let m = item["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!(
            "OpenSearchProject.Contents(\"127.0.0.1\", {}, false)",
            srv.port()
        )) && m.contains("{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("starburst")).is_err());
    let preview = run(&mut s, "query.preview", p("opensearch"));
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(5), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["opensearch"]}),
    );
    let dir = TempDir::new("engine-opensearch-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["opensearch"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(5), "{rows}");
    let seen = srv.seen();
    assert!(!seen.pages.is_empty(), "the rows came over cursor pages");

    let settings = run(&mut s, "source.settings", json!({}));
    let row = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "opensearch")
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(row["credential"].as_str(), Some("basic"), "{row}");
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "opensearch", "source": "127.0.0.1", "level": "organizational"}),
    );
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "opensearch", "server": "127.0.0.1", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
}

#[test]
fn an_aws_signed_cluster_and_refusals_that_name_no_secret() {
    let srv = server(Auth::Aws {
        id: KEY_ID.into(),
        secret: SECRET.into(),
        region: "eu-west-3".into(),
    });
    let mut s = session();
    let key = |secret: &str| {
        json!({"kind": "opensearch", "server": "127.0.0.1", "authentication": "aws_sigv4",
               "access_key_id": KEY_ID, "secret_access_key": secret, "region": "eu-west-3"})
    };
    let wrong = "a-wrong-secret-of-the-test";
    run(&mut s, "source.credentials", key(wrong));
    let nav =
        json!({"kind": "amazon_opensearch", "server": "127.0.0.1", "port": srv.port(), "use_ssl": false});
    let e = s.execute("source.navigate", &nav).unwrap_err();
    assert!(!e.contains(wrong) && !e.contains(SECRET), "{e}");
    run(&mut s, "source.credentials", key(SECRET));
    let out = run(&mut s, "source.navigate", nav);
    let m = out["items"][0]["m"].as_str().unwrap_or_default();
    assert!(m.contains("AmazonOpenSearchService.Contents("), "{out}");
    for bad in [
        json!({"kind": "opensearch", "server": "127.0.0.1", "authentication": "organizational"}),
        json!({"kind": "opensearch", "server": "127.0.0.1", "authentication": "aws_sigv4", "access_key_id": "short", "secret_access_key": SECRET}),
        json!({"kind": "opensearch", "server": "127.0.0.1", "authentication": "aws_sigv4", "access_key_id": KEY_ID, "secret_access_key": SECRET, "region": "eu west"}),
        json!({"kind": "opensearch", "server": "a b", "authentication": "anonymous"}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(SECRET), "{e}");
    }
    assert!(
        s.execute(
            "source.navigate",
            &json!({"kind": "clickhouse", "server": "h", "use_ssl": true})
        )
        .is_err()
    );
}

// ------------------------------------------------------------------------------------------------
// Elasticsearch

const ES_PASSWORD: &str = "es-engine-pass-for-tests";

#[test]
fn elasticsearch_from_navigator_to_load_with_basic_sign_in() {
    let rows: Vec<Vec<Value>> = (1..=5)
        .map(|i: i64| {
            vec![
                json!(format!("North{i}")),
                json!(i * 10),
                json!(format!("2026-03-0{i}T08:00:00.000Z")),
            ]
        })
        .collect();
    let srv = fake::start(Script::elasticsearch(
        vec![Index::new(
            "orders",
            &[("region", "keyword"), ("amount", "long"), ("at", "datetime")],
            &rows,
        )],
        Auth::Basic {
            user: USER.into(),
            password: ES_PASSWORD.into(),
        },
    ))
    .unwrap();
    let mut s = session();
    s.elasticsearch_settings = Some(OpenSearchSettings {
        credentials_over_http: true,
        fetch_size: 2,
        ..OpenSearchSettings::default()
    });
    let url = format!("http://127.0.0.1:{}", srv.port());
    let nav = json!({"kind": "elasticsearch", "url": url});
    // no credential: anonymous, refused by the cluster as a credentials error
    let e = s.execute("source.navigate", &nav).unwrap_err();
    assert!(e.contains("kind: elasticsearch"), "{e}");
    // a wrong password: refused, and named nowhere
    let wrong = "a-wrong-es-engine-password";
    let creds = |pw: &str| json!({"kind": "elasticsearch", "url": url, "authentication": "basic", "user": USER, "password": pw});
    run(&mut s, "source.credentials", creds(wrong));
    let e = s.execute("source.navigate", &nav).unwrap_err();
    assert!(!e.contains(wrong), "{e}");
    let c = run(&mut s, "source.credentials", creds(ES_PASSWORD));
    assert_eq!(
        (c["server"].as_str(), c["authentication"].as_str()),
        (Some("127.0.0.1"), Some("basic")),
        "{c}"
    );
    assert!(!c.to_string().contains(ES_PASSWORD));
    assert!(!format!("{:?}", s.elasticsearch_credentials).contains(ES_PASSWORD));
    // the OpenSearch store is another one
    assert!(s.opensearch_credentials.get("127.0.0.1").is_none());

    let out = run(&mut s, "source.navigate", nav);
    assert_eq!(out["allow_connectors"], json!(["elasticsearch"]));
    let m = out["items"][0]["m"].as_str().unwrap_or_default().to_string();
    assert!(
        m.contains(&format!("ElasticSearch.Database(\"{url}\")"))
            && m.contains("{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{out}"
    );
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("opensearch")).is_err());
    let preview = run(&mut s, "query.preview", p("elasticsearch"));
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(5), "{preview}");
    assert!(!srv.seen().pages.is_empty(), "the rows came over cursor pages");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["elasticsearch"]}),
    );
    let dir = TempDir::new("engine-elasticsearch-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["elasticsearch"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(5), "{rows}");

    // keyColumnName: each document's identifier in that column, read through the search API; a
    // filter applies after the read
    let keyed = json!({
        "expression": format!(
            "let t = ElasticSearch.Database(\"{url}\", \"ID\"){{[Name=\"orders\",Kind=\"Table\"]}}[Data] \
             in Table.SelectRows(t, each [amount] > 20)"
        ),
        "allow_connectors": ["elasticsearch"],
    });
    let preview = run(&mut s, "query.preview", keyed);
    let columns: Vec<&str> = preview["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str().or(c.as_str()))
        .collect();
    assert_eq!(columns, ["ID", "region", "amount", "at"], "{preview}");
    let ids: Vec<&Value> = preview["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r[0])
        .collect();
    assert_eq!(
        ids,
        [&json!("orders-3"), &json!("orders-4"), &json!("orders-5")],
        "{preview}"
    );
    assert_eq!(srv.seen().pits_opened, ["orders"]);
    assert_eq!(srv.open_pits(), 0);
    // the Navigator writes the key column into each item's query; a blank one reads none
    let keyed = run(
        &mut s,
        "source.navigate",
        json!({"kind": "elasticsearch", "url": url, "key_column": "ID"}),
    );
    let m = keyed["items"][0]["m"].as_str().unwrap_or_default();
    assert!(
        m.contains(&format!("ElasticSearch.Database(\"{url}\", \"ID\")")),
        "{keyed}"
    );
    let blank = run(
        &mut s,
        "source.navigate",
        json!({"kind": "elasticsearch", "url": url, "key_column": " "}),
    );
    assert!(
        blank["items"][0]["m"]
            .as_str()
            .is_some_and(|m| m.contains(&format!("ElasticSearch.Database(\"{url}\")"))),
        "{blank}"
    );
    for bad in [json!("a\nb"), json!("x".repeat(1025)), json!(7)] {
        let p = json!({"kind": "elasticsearch", "url": url, "key_column": bad});
        assert!(s.execute("source.navigate", &p).is_err(), "{p}");
    }

    let settings = run(&mut s, "source.settings", json!({}));
    let row = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "elasticsearch")
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(row["credential"].as_str(), Some("basic"), "{row}");
    run(
        &mut s,
        "source.privacy",
        json!({"kind": "elasticsearch", "source": url, "level": "organizational"}),
    );
    for bad in [
        json!({"kind": "elasticsearch", "url": url, "authentication": "aws_sigv4"}),
        json!({"kind": "elasticsearch", "url": "ftp://127.0.0.1", "authentication": "anonymous"}),
        json!({"kind": "elasticsearch", "url": "a b", "authentication": "anonymous"}),
        json!({"kind": "elasticsearch", "url": url, "authentication": "basic", "user": "a:b", "password": ES_PASSWORD}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(ES_PASSWORD), "{e}");
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "elasticsearch", "url": url, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
}
