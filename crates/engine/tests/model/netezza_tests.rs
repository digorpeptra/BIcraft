//! IBM Netezza (G21) through `Session::execute`, against the scripted fake server of
//! `bicraft-postgres` (feature `fake-server`): credentials kept in memory only, the flat
//! Navigator and the M it writes, preview with `allow_connectors: ["netezza"]`, the folded
//! query, Data source settings and privacy levels, and the refusals (no credentials, a wrong
//! password never echoed).

use std::sync::Arc;

use serde_json::{Value, json};

use bicraft_engine::{PgSettings, Session};
use bicraft_postgres::fake::netezza::{self as nzfake, Col, FakeServer, Reply, Script};
use bicraft_postgres::{fake, sql, tls};

const USER: &str = "reporter";
const PASSWORD: &str = "Nz-s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == sql::NETEZZA_OBJECTS {
        let c = |n| (n, Col::Varchar);
        return Reply::text(
            &[c("SCHEMA"), c("TABLENAME"), c("?COLUMN?")],
            &[
                &[Some("ADMIN"), Some("ORDERS"), Some("TABLE")],
                &[Some("ADMIN"), Some("RECENT"), Some("VIEW")],
            ],
        );
    }
    let cols = [("ID", Col::Int8), ("QTY", Col::Int4)];
    if q.contains("FROM \"ADMIN\".\"ORDERS\"") {
        let rows: &[&[Option<&str>]] = if q.ends_with("LIMIT 0") {
            &[]
        } else {
            &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]
        };
        return Reply::records(&cols, rows);
    }
    Reply::Error(format!("Relation in `{q}` does not exist"))
}

fn fake_server() -> FakeServer {
    nzfake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
}

/// A session that trusts the fake server's test CA.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.pg_settings = Some(PgSettings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..PgSettings::default()
    });
    s
}

#[test]
fn netezza_credentials_navigator_preview_and_settings() {
    let srv = fake_server();
    let mut s = session();
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "netezza", "server": srv.server(), "user": USER, "password": PASSWORD}),
    );
    assert_eq!(c["stored"], true);
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.netezza_credentials).contains(PASSWORD));

    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "netezza", "server": srv.server(), "database": "shop"}),
    );
    assert_eq!(nav["allow_connectors"], json!(["netezza"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["ADMIN.ORDERS", "ADMIN.RECENT"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("Netezza.Database(\"{}\", \"shop\")", srv.server())),
        "{m}"
    );
    assert!(m.contains(r#"{[Schema="ADMIN",Item="ORDERS"]}[Data]"#), "{m}");
    // the database name is sent in upper case (NormalizeDatabaseName's default)
    assert!(srv.seen().databases.iter().all(|d| d == "SHOP"));

    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["netezza"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let kept = format!("let\n    T = {m},\n    Kept = Table.FirstN(T, 5)\nin\n    Kept");
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": kept, "allow_connectors": ["netezza"]}),
    );
    assert_eq!(
        n["native"], "SELECT \"ID\", \"QTY\" FROM \"ADMIN\".\"ORDERS\" LIMIT 5",
        "{n}"
    );
    // without the connector allowed the query does not reach the server
    let asked = srv.seen().queries.len();
    assert!(s.execute("query.preview", &json!({"expression": m})).is_err());
    assert_eq!(srv.seen().queries.len(), asked);

    // a loaded table's source is listed with its credential kind, and takes a privacy level
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["netezza"]}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let nz = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "netezza")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(nz["credential"], "database", "{nz}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "netezza", "source": srv.server(), "level": "private"}),
    );
    assert_eq!(level["kind"], "netezza", "{level}");
}

#[test]
fn netezza_without_credentials_or_with_a_wrong_password() {
    let srv = fake_server();
    let mut s = session();
    let p = json!({"kind": "netezza", "server": srv.server(), "database": "shop"});
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "netezza", "server": srv.server(), "user": USER, "password": "nope-pw"}),
    );
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("refused") && !e.contains("nope-pw"), "{e}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "netezza", "server": srv.server(), "clear": true}),
    );
    assert_eq!(c["cleared"], true);
    assert!(s.netezza_credentials.get(&srv.server()).is_none());
}
