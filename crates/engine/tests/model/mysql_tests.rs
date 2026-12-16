//! Get data › MySQL database (G21, G58) through `Session::execute`, against the scripted fake
//! server of `bicraft-mysql` (feature `fake-server`): credentials kept in memory only, the
//! Navigator's tables and views, preview, load and refresh with `allow_connectors:
//! ["mysql"]`, folding indicators and native queries, privacy levels, and the refusals (no
//! credentials, readers, server mode without network).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{MySqlSettings, ServerConfig, Session};
use bicraft_mysql::fake::{self, Col, FakeServer, Reply, Script};
use bicraft_mysql::types::field;
use bicraft_mysql::{sql, tls};

const USER: &str = "reader";
const PASSWORD: &str = "s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == sql::OBJECTS {
        let c = |n: &str| Col::new(n, field::VAR_STRING);
        return Reply::rows(
            &[c("TABLE_SCHEMA"), c("TABLE_NAME"), c("TABLE_TYPE")],
            &[
                &[Some("shop"), Some("orders"), Some("BASE TABLE")],
                &[Some("shop"), Some("recent"), Some("VIEW")],
            ],
        );
    }
    let cols = [Col::new("id", field::LONG), Col::new("qty", field::LONGLONG)];
    if q == "SELECT * FROM `shop`.`orders` LIMIT 0" {
        return Reply::rows(&cols, &[]);
    }
    if q.starts_with("SELECT `id`, `qty` FROM `shop`.`orders`") {
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(1146, "42S02", &format!("Table in `{q}` doesn't exist"))
}

fn fake_server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
}

/// A session that trusts the fake server's test CA.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.mysql_settings = Some(MySqlSettings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..MySqlSettings::default()
    });
    s
}

fn credentials(s: &mut Session, srv: &FakeServer) -> Value {
    run(
        s,
        "source.credentials",
        json!({"kind": "mysql", "server": srv.server(), "user": USER, "password": PASSWORD}),
    )
}

#[test]
fn credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server();
    let mut s = session();
    let c = credentials(&mut s, &srv);
    assert_eq!(c["stored"], true);
    assert_eq!(c["kind"], "mysql");
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.mysql_credentials).contains(PASSWORD));

    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "mysql", "server": srv.server(), "database": "shop"}),
    );
    assert_eq!(nav["kind"], "mysql");
    assert_eq!(nav["allow_connectors"], json!(["mysql"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["shop.orders", "shop.recent"]);
    assert_eq!(items[1]["kind"], "View");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(m.contains("MySQL.Database("), "{m}");
    assert!(m.contains(r#"[Schema="shop",Item="orders"]"#), "{m}");

    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["mysql"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["mysql"]}),
    );
    let dir = TempDir::new("engine-mysql-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["mysql"]}),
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
    assert!(texts.contains("MySQL.Database("));
    assert!(!texts.contains(PASSWORD));
    assert!(
        srv.seen()
            .logins
            .iter()
            .all(|(u, d, tls, _)| u == USER && d == "shop" && *tls)
    );

    // the source is listed with its credential kind, and takes a privacy level
    let settings = run(&mut s, "source.settings", json!({}));
    let my = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "mysql")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(my["credential"], "database", "{my}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "mysql", "source": srv.server(), "level": "private"}),
    );
    assert_eq!(level["kind"], "mysql", "{level}");
}

#[test]
fn folding_indicators_and_native_queries() {
    let srv = fake_server();
    let mut s = session();
    credentials(&mut s, &srv);
    let server = srv.server();
    let m = format!(
        "let\n    Source = MySQL.Database(\"{server}\", \"shop\"),\n    \
         shop_orders = Source{{[Schema=\"shop\",Item=\"orders\"]}}[Data],\n    \
         Kept = Table.FirstN(shop_orders, 5),\n    \
         Typed = Table.TransformColumnTypes(Kept, {{{{\"qty\", type text}}}})\nin\n    Typed"
    );
    let v = run(
        &mut s,
        "query.folding",
        json!({"expression": m, "allow_connectors": ["mysql"]}),
    );
    let got: Vec<&str> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["folding"].as_str().unwrap())
        .collect();
    assert_eq!(got, ["folded", "folded", "folded", "partial"], "{v}");
    assert_eq!(v["connectors"], json!(["mysql"]));
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": m, "step": "Kept", "allow_connectors": ["mysql"]}),
    );
    let text = n["native"].as_str().unwrap();
    assert_eq!(text, "SELECT `id`, `qty` FROM `shop`.`orders` LIMIT 5", "{n}");
    let q = format!("MySQL.Database(\"{server}\", \"shop\", [Query=\"SELECT 1 AS x\"])");
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": q, "allow_connectors": ["mysql"]}),
    );
    assert_eq!(n["native"], "SELECT 1 AS x", "{n}");
}

#[test]
fn without_credentials_it_says_what_to_do_and_readers_are_refused() {
    let srv = fake_server();
    let mut s = session();
    let p = json!({"kind": "mysql", "server": srv.server(), "database": "shop"});
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().logins.is_empty());
    // a wrong password is the server's refusal, never the password itself
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "mysql", "server": srv.server(), "user": USER, "password": "nope-pw"}),
    );
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("1045") && !e.contains("nope-pw"), "{e}");
    for bad in [
        json!({"kind": "mysql", "server": "a b", "user": USER}),
        json!({"kind": "mysql", "server": "h", "user": ""}),
        json!({"kind": "mysql", "server": "h", "user": "u", "authentication": "windows"}),
    ] {
        assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "mysql", "server": srv.server(), "clear": true}),
    );
    assert_eq!(c["cleared"], true);
    assert!(s.mysql_credentials.get(&srv.server()).is_none());

    let tried = srv.seen().logins.len();
    assert!(s.reader_check("source.navigate", &p).is_err());
    assert!(!s.runs_shared("source.navigate", &p));
    let dir = TempDir::new("engine-mysql-server");
    let mut server = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut server, "model.new", json!({"name": "M"}));
    let e = server.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("network"), "{e}");
    assert_eq!(srv.seen().logins.len(), tried);
}

/// MariaDB (G21): Get data's MariaDB entry runs `MariaDB.Contents` through the MySQL client
/// against the fake server's MariaDB mode: no credentials refused before any connection, then
/// credentials of kind `mariadb`, the Navigator by database (`Name`/`Kind` steps) or of one
/// database, preview, load and refresh with `allow_connectors: ["mariadb"]`, the source's
/// credential kind and privacy level.
#[test]
fn mariadb_from_get_data_to_refresh() {
    let answer_one = |q: &str| {
        if q == sql::OBJECTS_ONE {
            answer(sql::OBJECTS)
        } else {
            answer(q)
        }
    };
    let srv = fake::start(Script {
        method: fake::Method::Native,
        mariadb: true,
        ..Script::new(USER, PASSWORD, Arc::new(answer_one))
    })
    .unwrap();
    let server = srv.server();
    let mut s = session();
    let browse = json!({"kind": "mariadb", "server": server});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("MariaDB") && e.contains("source.credentials"), "{e}");
    assert!(srv.seen().logins.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "mariadb", "server": format!("{server};shop"), "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("mariadb"), Some(true)),
        "{c}"
    );
    assert!(s.mysql_credentials.get(&server).is_none() && s.mariadb_credentials.get(&server).is_some());

    // every database: a step per database, then its table
    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["mariadb"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["shop.orders", "shop.recent"], "{nav}");
    let m = items[0]["m"].as_str().unwrap();
    for want in [
        format!("Source = MariaDB.Contents(\"{server}\")"),
        "shop_Database = Source{[Name=\"shop\",Kind=\"Database\"]}[Data]".to_string(),
        "orders_Table = shop_Database{[Name=\"orders\",Kind=\"Table\"]}[Data]".to_string(),
    ] {
        assert!(m.contains(&want), "{want}\n{m}");
    }
    // one database
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "mariadb", "server": server, "database": "shop"}),
    );
    let items = nav["items"].as_array().unwrap();
    assert_eq!(items[0]["name"], "orders", "{nav}");
    assert_eq!(items[1]["kind"], "View", "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("MariaDB.Contents(\"{server}\", \"shop\")"))
            && m.contains("orders_Table = Source{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("mysql")).is_err());
    let preview = run(&mut s, "query.preview", p("mariadb"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["mariadb"]}),
    );
    let dir = TempDir::new("engine-mariadb-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["mariadb"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    let seen = srv.seen();
    assert!(seen.logins.iter().all(|(u, _, tls, _)| u == USER && *tls));
    assert!(seen.logins.iter().any(|(_, d, _, _)| d.is_empty()));
    assert!(seen.logins.iter().any(|(_, d, _, _)| d == "shop"));

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "mariadb")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "database", "{source}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "mariadb", "source": server, "level": "private"}),
    );
    assert_eq!(level["kind"], "mariadb", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "mariadb", "server": server, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
}

/// SingleStore (G21): Get data's SingleStore entry runs `SingleStoreODBC.Contents` through the
/// MySQL connector: no credentials refused before any connection, a missing database, a SQL
/// statement and a hostile server refused, then credentials of kind `mysql`, the database's
/// tables and views by `Name`/`Kind`, preview, load and refresh with `allow_connectors:
/// ["mysql"]`, and the source listed in Data source settings under kind `mysql`.
#[test]
fn singlestore_from_get_data_to_refresh() {
    let answer_one = |q: &str| {
        if q == sql::OBJECTS_ONE {
            answer(sql::OBJECTS)
        } else {
            answer(q)
        }
    };
    let srv = fake::start(Script {
        method: fake::Method::Native,
        ..Script::new(USER, PASSWORD, Arc::new(answer_one))
    })
    .unwrap();
    let server = srv.server();
    let mut s = session();
    let nav = json!({"kind": "singlestore", "server": server, "database": "shop"});
    let e = s.execute("source.navigate", &nav).unwrap_err();
    assert!(e.contains("MySQL") && e.contains("source.credentials"), "{e}");
    for bad in [
        json!({"kind": "singlestore", "server": server}),
        json!({"kind": "singlestore", "server": server, "database": "shop", "query": "SELECT 1"}),
        json!({"kind": "singlestore", "server": "DSN=shop", "database": "shop"}),
        json!({"kind": "singlestore", "server": "a b", "database": "shop"}),
        json!({"kind": "singlestore", "server": server, "database": "\u{0}"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    assert!(srv.seen().logins.is_empty());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "mysql", "server": server, "user": USER, "password": PASSWORD}),
    );
    let nav = run(&mut s, "source.navigate", nav);
    assert_eq!(
        (nav["kind"].as_str(), &nav["allow_connectors"]),
        (Some("singlestore"), &json!(["mysql"])),
        "{nav}"
    );
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["orders", "recent"], "{nav}");
    assert_eq!(items[1]["kind"], "View", "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("SingleStoreODBC.Contents(\"{server}\", \"shop\")"))
            && m.contains("orders_Table = Source{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["mysql"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["mysql"]}),
    );
    let dir = TempDir::new("engine-singlestore-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["mysql"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    assert!(
        srv.seen()
            .logins
            .iter()
            .all(|(u, d, tls, _)| u == USER && d == "shop" && *tls)
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "mysql")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "database", "{source}");
}
