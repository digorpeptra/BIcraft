//! Get data › SAP HANA database (G21, G58) through `Session::execute`, against the scripted fake
//! server of `bicraft-hana` (feature `fake-server`): credentials kept in memory only, the
//! Navigator's tables and views and the M it writes, preview, load and refresh with
//! `allow_connectors: ["saphana"]`, folding indicators and native queries, privacy levels, and
//! the refusals (no credentials, a wrong password, readers, server mode without network).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{HanaSettings, ServerConfig, Session};
use bicraft_hana::fake::{self, Col, FakeServer, Reply, Script};
use bicraft_hana::types::code;
use bicraft_hana::{sql, tls};

const USER: &str = "REPORTER";
const PASSWORD: &str = "Hana-s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == sql::OBJECTS {
        let c = |n: &str| Col::new(n, code::NVARCHAR).not_null();
        return Reply::rows(
            &[c("SCHEMA_NAME"), c("TABLE_NAME"), c("KIND")],
            &[
                &[Some("SHOP"), Some("ORDERS"), Some("TABLE")],
                &[Some("SHOP"), Some("RECENT"), Some("VIEW")],
            ],
        );
    }
    let cols = [
        Col::new("ID", code::INT).not_null(),
        Col::new("QTY", code::BIGINT),
    ];
    if q == sql::columns("\"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[]);
    }
    // the columns alone (source.load)
    if q.ends_with(" WHERE 1 = 0") && q.contains("FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[]);
    }
    if q.starts_with("SELECT \"ID\", \"QTY\" FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(259, "HY000", &format!("invalid table name: {q}"))
}

fn fake_server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
}

/// A session that trusts the fake server's test CA.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.hana_settings = Some(HanaSettings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..HanaSettings::default()
    });
    s
}

fn credentials(s: &mut Session, srv: &FakeServer) -> Value {
    run(
        s,
        "source.credentials",
        json!({"kind": "saphana", "server": srv.server(), "user": USER, "password": PASSWORD}),
    )
}

#[test]
fn credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server();
    let mut s = session();
    let c = credentials(&mut s, &srv);
    assert_eq!(c["stored"], true);
    assert_eq!(c["kind"], "saphana");
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.hana_credentials).contains(PASSWORD));

    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "saphana", "server": srv.server()}),
    );
    assert_eq!(nav["kind"], "saphana");
    assert_eq!(nav["allow_connectors"], json!(["saphana"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["SHOP.ORDERS", "SHOP.RECENT"]);
    assert_eq!(items[1]["kind"], "View");
    let m = items[0]["m"].as_str().unwrap().to_string();
    let source = format!("SapHana.Database(\"{}\", [Implementation=\"2.0\"])", srv.server());
    assert!(m.contains(&source), "{m}");
    assert!(
        m.contains(r#"Source{[Schema="SHOP",Item="ORDERS"]}[Data]"#),
        "{m}"
    );

    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["saphana"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["saphana"]}),
    );
    let dir = TempDir::new("engine-hana-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["saphana"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5]]), "{rows}");
    run(&mut s, "file.save", json!({}));
    let mut texts = String::new();
    let mut todo = vec![dir.path().to_path_buf()];
    while let Some(d) = todo.pop() {
        for e in std::fs::read_dir(d).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                todo.push(p);
            } else {
                texts.push_str(&String::from_utf8_lossy(&std::fs::read(&p).unwrap()));
            }
        }
    }
    assert!(texts.contains("SapHana.Database("));
    assert!(!texts.contains(PASSWORD));
    assert!(srv.seen().logins.iter().all(|u| u == USER));

    // the source is listed with its credential kind, and takes a privacy level
    let settings = run(&mut s, "source.settings", json!({}));
    let hana = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "saphana")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(hana["credential"], "database", "{hana}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "saphana", "source": srv.server(), "level": "private"}),
    );
    assert_eq!(level["kind"], "saphana", "{level}");
}

#[test]
fn folding_indicators_and_native_queries() {
    let srv = fake_server();
    let mut s = session();
    credentials(&mut s, &srv);
    let server = srv.server();
    let m = format!(
        "let\n    Source = SapHana.Database(\"{server}\", [Implementation=\"2.0\"]),\n    \
         SHOP_ORDERS = Source{{[Schema=\"SHOP\",Item=\"ORDERS\"]}}[Data],\n    \
         Kept = Table.FirstN(SHOP_ORDERS, 5),\n    \
         Typed = Table.TransformColumnTypes(Kept, {{{{\"QTY\", type text}}}})\nin\n    Typed"
    );
    let v = run(
        &mut s,
        "query.folding",
        json!({"expression": m, "allow_connectors": ["saphana"]}),
    );
    let got: Vec<&str> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["folding"].as_str().unwrap())
        .collect();
    assert_eq!(got, ["folded", "folded", "folded", "partial"], "{v}");
    assert_eq!(v["connectors"], json!(["saphana"]));
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": m, "step": "Kept", "allow_connectors": ["saphana"]}),
    );
    assert_eq!(
        n["native"], "SELECT \"ID\", \"QTY\" FROM \"SHOP\".\"ORDERS\" LIMIT 5",
        "{n}"
    );
    let q = format!("SapHana.Database(\"{server}\", [Query=\"SELECT 1 AS X FROM DUMMY\"])");
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": q, "allow_connectors": ["saphana"]}),
    );
    assert_eq!(n["native"], "SELECT 1 AS X FROM DUMMY", "{n}");
}

#[test]
fn without_credentials_it_says_what_to_do_and_readers_are_refused() {
    let srv = fake_server();
    let mut s = session();
    let p = json!({"kind": "saphana", "server": srv.server()});
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().logins.is_empty());
    // a wrong password is the server's refusal, never the password itself
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "saphana", "server": srv.server(), "user": USER, "password": "nope-pw"}),
    );
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(
        e.contains("authentication failed") && !e.contains("nope-pw"),
        "{e}"
    );
    for bad in [
        json!({"kind": "saphana", "server": "a b", "user": USER, "password": "x"}),
        json!({"kind": "saphana", "server": "h", "user": "", "password": "x"}),
        json!({"kind": "saphana", "server": "h", "user": "u"}),
        json!({"kind": "saphana", "server": "h", "user": "u", "password": "x", "authentication": "windows"}),
    ] {
        assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
    }
    assert!(
        s.execute(
            "source.navigate",
            &json!({"kind": "saphana", "server": srv.server(), "database": "X"})
        )
        .is_err()
    );
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "saphana", "server": srv.server(), "clear": true}),
    );
    assert_eq!(c["cleared"], true);
    assert!(s.hana_credentials.get(&srv.server()).is_none());

    let tried = srv.seen().logins.len();
    assert!(s.reader_check("source.navigate", &p).is_err());
    assert!(!s.runs_shared("source.navigate", &p));
    let dir = TempDir::new("engine-hana-server");
    let mut server = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut server, "model.new", json!({"name": "M"}));
    let e = server.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("network"), "{e}");
    assert_eq!(srv.seen().logins.len(), tried);
}
