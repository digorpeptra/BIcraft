//! Amazon Athena (G21) through `Session::execute`, against the scripted fake Athena endpoint of
//! `bicraft-athena` (feature `fake-server`), which checks every request's signature: a DSN read
//! from an `odbc.ini`, the Navigator's tables and the M it writes, a table previewed, loaded and
//! refreshed with `allow_connectors: ["amazonathena"]`, the session's access key in place of the
//! DSN's, privacy levels and Data source settings keyed by the DSN, and the refusals (a role,
//! another connector allowed), none showing a secret.

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_athena::fake::{self, Column, FakeServer, Script, Table};
use bicraft_engine::{AmazonAthenaSettings, Session};

// credentials of the fake endpoint only, not AWS's
const KEY_ID: &str = "AKIAFAKEATHENAENGINE1";
const SECRET: &str = "fake-athena-engine-secret/for+tests+only";
const WRONG: &str = "wrong-athena-dsn-secret/for+tests+only";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn server() -> FakeServer {
    let orders = Table {
        name: "orders".into(),
        columns: vec![
            Column::typed("region", "string", "varchar"),
            Column::new("amount", "bigint"),
        ],
        rows: vec![
            vec![Some("North".into()), Some("10".into())],
            vec![Some("South".into()), Some("32".into())],
        ],
        ..Table::default()
    };
    let mut sc = Script::new(
        KEY_ID,
        SECRET,
        vec![("AwsDataCatalog".into(), vec![("sales".into(), vec![orders])])],
    );
    sc.page_size = 1;
    fake::start(sc).unwrap()
}

/// A session whose DSN `Shop` reaches the fake endpoint over plain HTTP, its key's secret
/// `secret`.
fn session(srv: &FakeServer, dir: &TempDir, secret: &str) -> Session {
    let ini = dir.join("odbc.ini");
    std::fs::write(
        &ini,
        format!(
            "[Shop]\nAwsRegion=us-east-1\nAuthenticationType=IAM Credentials\nUID={KEY_ID}\nPWD={secret}\n\
             EndpointOverride={}\n",
            srv.endpoint()
        ),
    )
    .unwrap();
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.amazonathena_settings = Some(AmazonAthenaSettings {
        encrypt: false,
        odbc_ini: Some(ini),
        poll_interval: std::time::Duration::from_millis(1),
        ..AmazonAthenaSettings::default()
    });
    s
}

#[test]
fn a_dsn_from_navigator_to_refresh() {
    let srv = server();
    let dir = TempDir::new("engine-athena");
    let mut s = session(&srv, &dir, SECRET);
    // the DSN's own access key signs the listings
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "amazonathena", "dsn": "Shop"}),
    );
    assert_eq!(nav["allow_connectors"], json!(["amazonathena"]));
    let item = &nav["items"][0];
    assert_eq!(item["name"], "AwsDataCatalog.sales.orders", "{nav}");
    let m = item["m"].as_str().unwrap().to_string();
    assert!(m.contains("AmazonAthena.Databases(\"Shop\")"), "{m}");
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("amazons3")).is_err());
    let preview = run(&mut s, "query.preview", p("amazonathena"));
    assert_eq!(preview["rows"].as_array().map(Vec::len), Some(2), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["amazonathena"]}),
    );
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["amazonathena"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    assert!(srv.seen().requests.iter().all(|r| r.authorized));

    run(
        &mut s,
        "source.privacy",
        json!({"kind": "amazonathena", "source": "SHOP", "level": "organizational"}),
    );
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "amazonathena", "dsn": "Shop", "access_key_id": KEY_ID, "secret_access_key": SECRET}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let row = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "amazonathena")
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(
        (row["applies"].as_str(), row["credential"].as_str()),
        (Some("organizational"), Some("key")),
        "{row}"
    );
    assert!(!settings.to_string().contains(SECRET));
    // without a kind, a `dsn` is Amazon Athena's
    let c = run(
        &mut s,
        "source.credentials",
        json!({"dsn": "Shop", "clear": true}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["cleared"].as_bool()),
        (Some("amazonathena"), Some(true)),
        "{c}"
    );
}

#[test]
fn the_session_key_replaces_the_dsns_and_refusals_name_no_secret() {
    let srv = server();
    let dir = TempDir::new("engine-athena-refusals");
    let mut s = session(&srv, &dir, WRONG);
    let e = s
        .execute("source.navigate", &json!({"kind": "amazonathena", "dsn": "Shop"}))
        .unwrap_err();
    assert!(e.contains("InvalidSignatureException"), "{e}");
    assert!(!e.contains(WRONG) && !e.contains(SECRET), "{e}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "amazonathena", "dsn": "shop", "access_key_id": KEY_ID, "secret_access_key": SECRET}),
    );
    assert_eq!(
        (c["dsn"].as_str(), c["stored"].as_bool()),
        (Some("shop"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(SECRET));
    assert!(!format!("{:?}", s.amazonathena_credentials).contains(SECRET));
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "amazonathena", "dsn": "Shop"}),
    );
    assert_eq!(nav["items"].as_array().map(Vec::len), Some(1), "{nav}");
    for bad in [
        json!({"kind": "amazonathena", "dsn": "Shop", "access_key_id": KEY_ID, "secret_access_key": SECRET, "authentication": "organizational"}),
        json!({"kind": "amazonathena", "dsn": "a;b", "access_key_id": KEY_ID, "secret_access_key": SECRET}),
        json!({"kind": "amazonathena", "access_key_id": KEY_ID, "secret_access_key": SECRET}),
    ] {
        let e = s.execute("source.credentials", &bad).unwrap_err();
        assert!(!e.contains(SECRET), "{e}");
    }
    // a missing DSN, a role, and a query whose connector is not allowed, are refused before any
    // request
    let before = srv.seen().requests.len();
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "amazonathena", "dsn": "Missing"}),
        )
        .unwrap_err();
    assert!(e.contains("Missing"), "{e}");
    for (expr, allow) in [
        ("AmazonAthena.Databases(\"Shop\")", json!([])),
        (
            "AmazonAthena.Databases(\"Shop\", \"arn:aws:iam::123456789012:role/r\")",
            json!(["amazonathena"]),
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
