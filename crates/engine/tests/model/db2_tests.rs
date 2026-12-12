//! Get data › IBM Db2 database (G21, G58) through `Session::execute`, against the scripted fake
//! DRDA server of `bicraft-db2` (feature `fake-server`): credentials kept in memory only, the
//! Navigator's tables and views, preview, load and refresh with `allow_connectors: ["db2"]`,
//! folding indicators and native queries, privacy levels, and the refusals (no credentials,
//! readers, server mode without network).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_db2::fake::{self, Col, FakeServer, Reply, Script};
use bicraft_db2::types::sqltype;
use bicraft_db2::{sql, tls};
use bicraft_engine::{Db2Settings, ServerConfig, Session};

const USER: &str = "db2inst1";
const PASSWORD: &str = "s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == sql::OBJECTS_LUW {
        let c = |n: &str| Col::new(n, sqltype::VARCHAR).not_null();
        return Reply::rows(
            &[c("TABSCHEMA"), c("TABNAME"), c("TYPE")],
            &[
                &[Some("SHOP"), Some("ORDERS"), Some("T")],
                &[Some("SHOP"), Some("RECENT"), Some("V")],
            ],
        );
    }
    let cols = [
        Col::new("ID", sqltype::INTEGER).not_null(),
        Col::new("QTY", sqltype::BIGINT),
    ];
    if q == sql::columns("\"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[]);
    }
    if q.contains("SELECT \"ID\", \"QTY\" FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(-204, "42704", "SHOP.NOTHERE")
}

fn fake_server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, "SAMPLE", Arc::new(answer))).unwrap()
}

/// A session that trusts the fake server's test CA.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.db2_settings = Some(Db2Settings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..Db2Settings::default()
    });
    s
}

fn credentials(s: &mut Session, srv: &FakeServer) -> Value {
    run(
        s,
        "source.credentials",
        json!({"kind": "db2", "server": srv.server(), "user": USER, "password": PASSWORD}),
    )
}

#[test]
fn credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server();
    let mut s = session();
    let c = credentials(&mut s, &srv);
    assert_eq!(c["stored"], true);
    assert_eq!(c["kind"], "db2");
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.db2_credentials).contains(PASSWORD));

    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "db2", "server": srv.server(), "database": "sample"}),
    );
    assert_eq!(nav["kind"], "db2");
    assert_eq!(nav["allow_connectors"], json!(["db2"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["SHOP.ORDERS", "SHOP.RECENT"]);
    assert_eq!(items[1]["kind"], "View");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(m.contains("DB2.Database("), "{m}");
    assert!(m.contains(r#"[Schema="SHOP",Item="ORDERS"]"#), "{m}");

    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["db2"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["db2"]}),
    );
    let dir = TempDir::new("engine-db2-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["db2"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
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
    assert!(texts.contains("DB2.Database("));
    assert!(!texts.contains(PASSWORD));
    assert!(srv.seen().logins.iter().all(|(u, d)| u == USER && d == "SAMPLE"));

    // the source is listed with its credential kind, and takes a privacy level
    let settings = run(&mut s, "source.settings", json!({}));
    let db2 = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "db2")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(db2["credential"], "database", "{db2}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "db2", "source": srv.server(), "level": "private"}),
    );
    assert_eq!(level["kind"], "db2", "{level}");
}

#[test]
fn folding_indicators_and_native_queries() {
    let srv = fake_server();
    let mut s = session();
    credentials(&mut s, &srv);
    let server = srv.server();
    let m = format!(
        "let\n    Source = DB2.Database(\"{server}\", \"SAMPLE\"),\n    \
         SHOP_ORDERS = Source{{[Schema=\"SHOP\",Item=\"ORDERS\"]}}[Data],\n    \
         Kept = Table.FirstN(SHOP_ORDERS, 5),\n    \
         Typed = Table.TransformColumnTypes(Kept, {{{{\"QTY\", type text}}}})\nin\n    Typed"
    );
    let v = run(
        &mut s,
        "query.folding",
        json!({"expression": m, "allow_connectors": ["db2"]}),
    );
    let got: Vec<&str> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["folding"].as_str().unwrap())
        .collect();
    assert_eq!(got, ["folded", "folded", "folded", "partial"], "{v}");
    assert_eq!(v["connectors"], json!(["db2"]));
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": m, "step": "Kept", "allow_connectors": ["db2"]}),
    );
    let text = n["native"].as_str().unwrap();
    assert_eq!(
        text, "SELECT \"ID\", \"QTY\" FROM \"SHOP\".\"ORDERS\" FETCH FIRST 5 ROWS ONLY",
        "{n}"
    );
    let q =
        format!("DB2.Database(\"{server}\", \"SAMPLE\", [Query=\"SELECT 1 AS X FROM SYSIBM.SYSDUMMY1\"])");
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": q, "allow_connectors": ["db2"]}),
    );
    assert_eq!(n["native"], "SELECT 1 AS X FROM SYSIBM.SYSDUMMY1", "{n}");
}

#[test]
fn without_credentials_it_says_what_to_do_and_readers_are_refused() {
    let srv = fake_server();
    let mut s = session();
    let p = json!({"kind": "db2", "server": srv.server(), "database": "SAMPLE"});
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().logins.is_empty());
    // a wrong password is the server's refusal, never the password itself
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "db2", "server": srv.server(), "user": USER, "password": "nope-pw"}),
    );
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(
        e.contains("password is not valid") && !e.contains("nope-pw"),
        "{e}"
    );
    for bad in [
        json!({"kind": "db2", "server": "a b", "user": USER, "password": "x"}),
        json!({"kind": "db2", "server": "h", "user": "", "password": "x"}),
        json!({"kind": "db2", "server": "h", "user": "u"}),
        json!({"kind": "db2", "server": "h", "user": "u", "password": "x", "authentication": "windows"}),
    ] {
        assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "db2", "server": srv.server(), "clear": true}),
    );
    assert_eq!(c["cleared"], true);
    assert!(s.db2_credentials.get(&srv.server()).is_none());

    let tried = srv.seen().logins.len();
    assert!(s.reader_check("source.navigate", &p).is_err());
    assert!(!s.runs_shared("source.navigate", &p));
    let dir = TempDir::new("engine-db2-server");
    let mut server = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut server, "model.new", json!({"name": "M"}));
    let e = server.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("network"), "{e}");
    assert_eq!(srv.seen().logins.len(), tried);
}
