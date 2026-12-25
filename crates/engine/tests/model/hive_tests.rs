//! Get data › Spark, Impala and Hive LLAP (G21, G58) through `Session::execute`, against the
//! scripted fake HiveServer2 server of `bicraft-hive` (feature `fake-server`): credentials kept in
//! memory only, the Navigator's tables and views and the M it writes, preview, load and refresh
//! with `allow_connectors: ["spark"]`, `["impala"]`, `["hivellap"]` or `["azurehivellap"]`,
//! folding indicators and native queries, privacy levels, and the refusals (no credentials, a
//! wrong password, readers, server mode without network). Spark is reached over Thrift over HTTP
//! (`SparkProtocol.HTTP`), Impala over SASL frames on TCP and anonymously (`NOSASL`), Hive LLAP
//! over SASL frames on TCP (the Standard transport) and Azure HDInsight's over HTTP.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{HiveSettings, ServerConfig, Session};
use bicraft_hive::fake::{self, Col, FakeServer, Mode, Reply, Script};
use bicraft_hive::pem_certificates;
use bicraft_hive::types::id;

const USER: &str = "analyst";
const PASSWORD: &str = "Hive-s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    let cols = [Col::new("id", id::INT), Col::new("qty", id::BIGINT)];
    if q.contains("FROM `shop`.`orders`") {
        // the columns alone (the table's columns, source.load)
        if q.ends_with(" LIMIT 0") || q.contains("WHERE 1 = 0") {
            return Reply::rows(&cols, &[]);
        }
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    if q == "SELECT 1 AS x" {
        return Reply::rows(&[Col::new("x", id::INT)], &[&[Some("1")]]);
    }
    Reply::error(10001, "42S02", &format!("Table not found: {q}"))
}

fn fake_server(mode: Mode) -> FakeServer {
    let script = Script::new(mode, USER, PASSWORD, Arc::new(answer))
        .tables(&[("shop", "orders", "TABLE"), ("shop", "recent", "VIEW")]);
    fake::start(script).unwrap()
}

/// A session that trusts the fake server's test CA.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.hive_settings = Some(HiveSettings {
        extra_roots: pem_certificates(fake::CA_PEM).unwrap(),
        ..HiveSettings::default()
    });
    s
}

fn credentials(s: &mut Session, kind: &str, srv: &FakeServer) -> Value {
    run(
        s,
        "source.credentials",
        json!({"kind": kind, "server": srv.server(), "user": USER, "password": PASSWORD}),
    )
}

/// The Navigator, preview, load, refresh, Data source settings and privacy level of `kind`
/// against `srv`; `nav` is source.navigate's params, `names` the items it must list, `source`
/// the source call the items' M must hold and `step` the navigation step of `shop.orders`.
fn round_trip(kind: &str, srv: &FakeServer, nav: Value, names: [&str; 2], source: &str, step: &str) {
    let mut s = session();
    let c = credentials(&mut s, kind, srv);
    assert_eq!(c["stored"], true);
    assert_eq!(c["kind"], kind);
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.hive_credentials).contains(PASSWORD));

    let names_wanted = names;
    let got = run(&mut s, "source.navigate", nav);
    assert_eq!(got["kind"], kind);
    assert_eq!(got["allow_connectors"], json!([kind]));
    let items = got["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, names_wanted, "{got}");
    assert_eq!(items[1]["kind"], "View");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(m.contains(source), "{m}");
    assert!(m.contains(step), "{m}");

    let allow = json!([kind]);
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": allow}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": allow}),
    );
    let dir = TempDir::new(&format!("engine-{kind}-save"));
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": allow}),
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
    let function = source.split('(').next().unwrap();
    assert!(texts.contains(function), "{function}");
    assert!(!texts.contains(PASSWORD));
    let seen = srv.seen();
    assert!(!seen.logins.is_empty());
    assert!(seen.logins.iter().all(|u| u == USER));

    // the source is listed with its credential kind, and takes a privacy level
    let settings = run(&mut s, "source.settings", json!({}));
    let listed = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == kind)
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(listed["credential"], "database", "{listed}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": kind, "source": srv.server(), "level": "private"}),
    );
    assert_eq!(level["kind"], kind, "{level}");
}

#[test]
fn spark_over_http_credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server(Mode::Http);
    let server = srv.server();
    round_trip(
        "spark",
        &srv,
        json!({"kind": "spark", "server": server, "protocol": "http"}),
        ["shop.orders", "shop.recent"],
        &format!(
            "ApacheSpark.Tables(\"{server}\", 2, [BatchSize=null, HierarchicalNavigation=null, Implementation=null])"
        ),
        r#"Source{[Schema="shop",Item="orders"]}[Data]"#,
    );
}

/// The documented view by database of Spark's Navigator was refused as an unknown parameter (G476).
#[test]
fn sparks_navigator_lists_by_database_when_asked() {
    let srv = fake_server(Mode::Http);
    let server = srv.server();
    let mut s = session();
    credentials(&mut s, "spark", &srv);
    let p = json!({"kind": "spark", "server": server, "protocol": "http", "hierarchical": true});
    let nav = run(&mut s, "source.navigate", p);
    assert_eq!(nav["hierarchical"], true, "{nav}");
    let m = nav["items"][0]["m"].as_str().unwrap_or_default();
    assert!(m.contains("HierarchicalNavigation=true"), "{nav}");
    // the other kinds do not take it
    let other = json!({"kind": "impala", "server": server, "hierarchical": true});
    let e = s.execute("source.navigate", &other).unwrap_err().to_string();
    assert!(e.contains("taken by kind spark"), "{e}");
}

#[test]
fn impala_credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server(Mode::Sasl);
    let server = srv.server();
    round_trip(
        "impala",
        &srv,
        json!({"kind": "impala", "server": server}),
        ["shop.orders", "shop.recent"],
        &format!(
            "Impala.Database(\"{server}\", [Implementation=null, ConnectionTimeout=null, CommandTimeout=null])"
        ),
        r#"shop_Schema{[Name="orders",Kind="Table"]}[Data]"#,
    );
}

#[test]
fn hive_llap_credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server(Mode::Sasl);
    let server = srv.server();
    round_trip(
        "hivellap",
        &srv,
        json!({"kind": "hivellap", "server": server, "database": "shop"}),
        ["orders", "recent"],
        &format!("ApacheHiveLLAP.Database(\"{server}\", \"shop\", HiveProtocol.Standard)"),
        r#"Source{[Name="orders",Kind="Table"]}[Data]"#,
    );
    // the session starts in the call's database
    assert!(
        srv.seen()
            .configuration
            .contains(&("use:database".into(), "shop".into()))
    );
}

#[test]
fn azure_hive_llap_credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server(Mode::Http);
    let server = srv.server();
    round_trip(
        "azurehivellap",
        &srv,
        json!({"kind": "azurehivellap", "server": server, "database": "shop"}),
        ["orders", "recent"],
        &format!("AzureHiveLLAP.Database(\"{server}\", \"shop\")"),
        r#"Source{[Name="orders",Kind="Table"]}[Data]"#,
    );
}

#[test]
fn impala_anonymous_access_signs_in_no_one() {
    let srv = fake_server(Mode::NoSasl);
    let mut s = session();
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "impala", "server": srv.server(), "authentication": "anonymous"}),
    );
    assert_eq!(c["authentication"], "anonymous", "{c}");
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "impala", "server": srv.server()}),
    );
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["impala"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    assert!(srv.seen().logins.is_empty());
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["impala"]}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    assert!(
        settings["sources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "impala" && x["credential"] == "anonymous"),
        "{settings}"
    );
    // Spark and Hive LLAP have no anonymous access
    for kind in ["spark", "hivellap", "azurehivellap"] {
        let e = s
            .execute(
                "source.credentials",
                &json!({"kind": kind, "server": "h", "authentication": "anonymous"}),
            )
            .unwrap_err();
        assert!(e.contains("authentication"), "{kind}: {e}");
    }
}

#[test]
fn folding_indicators_and_native_queries() {
    let srv = fake_server(Mode::Sasl);
    let mut s = session();
    credentials(&mut s, "spark", &srv);
    let server = srv.server();
    let m = format!(
        "let\n    Source = ApacheSpark.Tables(\"{server}\", SparkProtocol.Standard),\n    \
         shop_orders = Source{{[Schema=\"shop\",Item=\"orders\"]}}[Data],\n    \
         Kept = Table.FirstN(shop_orders, 5),\n    \
         Typed = Table.TransformColumnTypes(Kept, {{{{\"qty\", type text}}}})\nin\n    Typed"
    );
    let v = run(
        &mut s,
        "query.folding",
        json!({"expression": m, "allow_connectors": ["spark"]}),
    );
    let got: Vec<&str> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["folding"].as_str().unwrap())
        .collect();
    assert_eq!(got, ["folded", "folded", "folded", "partial"], "{v}");
    assert_eq!(v["connectors"], json!(["spark"]));
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": m, "step": "Kept", "allow_connectors": ["spark"]}),
    );
    assert_eq!(
        n["native"], "SELECT `id`, `qty` FROM `shop`.`orders` LIMIT 5",
        "{n}"
    );
    // Value.NativeQuery on the server runs the statement as written
    let q = format!(
        "let\n    Source = ApacheSpark.Tables(\"{server}\", SparkProtocol.Standard),\n    \
         Native = Value.NativeQuery(Source, \"SELECT 1 AS x\", null, [EnableFolding=false])\nin\n    Native"
    );
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": q, "allow_connectors": ["spark"]}),
    );
    assert_eq!(n["native"], "SELECT 1 AS x", "{n}");
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": q, "allow_connectors": ["spark"]}),
    );
    assert_eq!(preview["rows"], json!([[1]]), "{preview}");
    assert_eq!(
        srv.seen().statements.last().map(String::as_str),
        Some("SELECT 1 AS x")
    );
}

#[test]
fn without_credentials_it_says_what_to_do_and_readers_are_refused() {
    for (kind, mode) in [
        ("spark", Mode::Sasl),
        ("impala", Mode::Sasl),
        ("hivellap", Mode::Sasl),
        ("azurehivellap", Mode::Http),
    ] {
        let srv = fake_server(mode);
        let mut s = session();
        let mut p = json!({"kind": kind, "server": srv.server()});
        if kind.contains("hivellap") {
            p["database"] = json!("shop");
        }
        let e = s.execute("source.navigate", &p).unwrap_err();
        assert!(e.contains("source.credentials"), "{kind}: {e}");
        assert!(srv.seen().logins.is_empty());
        // a wrong password is the server's refusal, never the password itself
        run(
            &mut s,
            "source.credentials",
            json!({"kind": kind, "server": srv.server(), "user": USER, "password": "nope-pw"}),
        );
        let e = s.execute("source.navigate", &p).unwrap_err();
        assert!(!e.contains("nope-pw"), "{kind}: {e}");
        assert_eq!(srv.seen().refused, 1, "{kind}: {e}");
        for bad in [
            json!({"kind": kind, "server": "a b", "user": USER, "password": "x"}),
            json!({"kind": kind, "server": "h", "user": "", "password": "x"}),
            json!({"kind": kind, "server": "h", "user": "u"}),
            json!({"kind": kind, "server": "h", "user": "u", "password": "x", "authentication": "windows"}),
        ] {
            assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
        }
        let database = if kind.contains("hivellap") {
            // a Hive LLAP call needs its database
            json!({"kind": kind, "server": srv.server()})
        } else {
            json!({"kind": kind, "server": srv.server(), "database": "X"})
        };
        for bad in [
            database,
            json!({"kind": kind, "server": ""}),
            json!({"kind": kind, "server": srv.server(), "protocol": "odbc"}),
        ] {
            assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
        }
        let c = run(
            &mut s,
            "source.credentials",
            json!({"kind": kind, "server": srv.server(), "clear": true}),
        );
        assert_eq!(c["cleared"], true);

        let tried = srv.seen().logins.len();
        assert!(s.reader_check("source.navigate", &p).is_err());
        assert!(!s.runs_shared("source.navigate", &p));
        let dir = TempDir::new(&format!("engine-{kind}-server"));
        let mut server = Session::server(ServerConfig::new(dir.path()).unwrap());
        run(&mut server, "model.new", json!({"name": "M"}));
        let e = server.execute("source.navigate", &p).unwrap_err();
        assert!(e.contains("network"), "{kind}: {e}");
        assert_eq!(srv.seen().logins.len(), tried);
    }
}
