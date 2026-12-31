//! Get data › PostgreSQL database (G21, G58) through `Session::execute`, against the scripted fake
//! server of `bicraft-postgres` (feature `fake-server`): credentials kept in memory only, the
//! Navigator's tables and views, preview, load and refresh with `allow_connectors:
//! ["postgresql"]`, folding indicators and native queries, privacy levels, and the refusals (no
//! credentials, readers, server mode without network).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{PgSettings, ServerConfig, Session};
use bicraft_postgres::fake::{self, FakeServer, Reply, Script};
use bicraft_postgres::types::oid;
use bicraft_postgres::{sql, tls};

const USER: &str = "reader";
const PASSWORD: &str = "s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == sql::OBJECTS {
        return Reply::rows(
            &[
                ("nspname", oid::NAME),
                ("relname", oid::NAME),
                ("relkind", oid::TEXT),
            ],
            &[
                &[Some("public"), Some("orders"), Some("r")],
                &[Some("public"), Some("recent"), Some("v")],
            ],
        );
    }
    if q == "SELECT * FROM \"public\".\"orders\" LIMIT 0"
        || q.starts_with("SELECT \"id\", \"qty\" FROM \"public\".\"orders\"")
    {
        return Reply::rows(
            &[("id", oid::INT4), ("qty", oid::INT8)],
            &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]],
        );
    }
    Reply::Error("42P01".into(), format!("relation in `{q}` does not exist"))
}

fn fake_server() -> FakeServer {
    fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap()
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

fn credentials(s: &mut Session, srv: &FakeServer) -> Value {
    run(
        s,
        "source.credentials",
        json!({"kind": "postgresql", "server": srv.server(), "user": USER, "password": PASSWORD}),
    )
}

#[test]
fn credentials_then_navigator_preview_load_and_refresh() {
    let srv = fake_server();
    let mut s = session();
    let c = credentials(&mut s, &srv);
    assert_eq!(c["stored"], true);
    assert_eq!(c["kind"], "postgresql");
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.pg_credentials).contains(PASSWORD));

    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "postgresql", "server": srv.server(), "database": "shop"}),
    );
    assert_eq!(nav["kind"], "postgresql");
    assert_eq!(nav["allow_connectors"], json!(["postgresql"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["public.orders", "public.recent"]);
    assert_eq!(items[1]["kind"], "View");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(m.contains("PostgreSQL.Database("), "{m}");
    assert!(m.contains(r#"[Schema="public",Item="orders"]"#), "{m}");

    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["postgresql"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["postgresql"]}),
    );
    let dir = TempDir::new("engine-postgres-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["postgresql"]}),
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
    assert!(texts.contains("PostgreSQL.Database("));
    assert!(!texts.contains(PASSWORD));
    assert!(
        srv.seen()
            .logins
            .iter()
            .all(|(u, d, tls)| u == USER && d == "shop" && *tls)
    );

    // the source is listed with its credential kind, and takes a privacy level
    let settings = run(&mut s, "source.settings", json!({}));
    let pg = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "postgresql")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(pg["credential"], "database", "{pg}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "postgresql", "source": srv.server(), "level": "private"}),
    );
    assert_eq!(level["kind"], "postgresql", "{level}");
}

#[test]
fn folding_indicators_and_native_queries() {
    let srv = fake_server();
    let mut s = session();
    credentials(&mut s, &srv);
    let server = srv.server();
    let m = format!(
        "let\n    Source = PostgreSQL.Database(\"{server}\", \"shop\"),\n    \
         public_orders = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data],\n    \
         Kept = Table.FirstN(public_orders, 5),\n    \
         Typed = Table.TransformColumnTypes(Kept, {{{{\"qty\", type text}}}})\nin\n    Typed"
    );
    let v = run(
        &mut s,
        "query.folding",
        json!({"expression": m, "allow_connectors": ["postgresql"]}),
    );
    let got: Vec<&str> = v["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["folding"].as_str().unwrap())
        .collect();
    assert_eq!(got, ["folded", "folded", "folded", "partial"], "{v}");
    assert_eq!(v["connectors"], json!(["postgresql"]));
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": m, "step": "Kept", "allow_connectors": ["postgresql"]}),
    );
    let text = n["native"].as_str().unwrap();
    assert_eq!(
        text, "SELECT \"id\", \"qty\" FROM \"public\".\"orders\" LIMIT 5",
        "{n}"
    );
    let q = format!("PostgreSQL.Database(\"{server}\", \"shop\", [Query=\"SELECT 1 AS x\"])");
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": q, "allow_connectors": ["postgresql"]}),
    );
    assert_eq!(n["native"], "SELECT 1 AS x", "{n}");
}

#[test]
fn without_credentials_it_says_what_to_do_and_readers_are_refused() {
    let srv = fake_server();
    let mut s = session();
    let p = json!({"kind": "postgresql", "server": srv.server(), "database": "shop"});
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
    assert!(srv.seen().logins.is_empty());
    // a wrong password is the server's refusal, never the password itself
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "postgresql", "server": srv.server(), "user": USER, "password": "nope-pw"}),
    );
    let e = s.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("28P01") && !e.contains("nope-pw"), "{e}");
    for bad in [
        json!({"kind": "postgresql", "server": "a b", "user": USER}),
        json!({"kind": "postgresql", "server": "h", "user": ""}),
        json!({"kind": "postgresql", "server": "h", "user": "u", "authentication": "windows"}),
    ] {
        assert!(s.execute("source.credentials", &bad).is_err(), "{bad}");
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "postgresql", "server": srv.server(), "clear": true}),
    );
    assert_eq!(c["cleared"], true);
    assert!(s.pg_credentials.get(&srv.server()).is_none());

    let tried = srv.seen().logins.len();
    assert!(s.reader_check("source.navigate", &p).is_err());
    assert!(!s.runs_shared("source.navigate", &p));
    let dir = TempDir::new("engine-postgres-server");
    let mut server = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut server, "model.new", json!({"name": "M"}));
    let e = server.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("network"), "{e}");
    assert_eq!(srv.seen().logins.len(), tried);
}

/// Get data › ODBC with psqlODBC's driver: the Navigator lists the database through the
/// PostgreSQL connector with its credentials, each item an `Odbc.DataSource` query that previews
/// and loads; Data source settings list the server as a PostgreSQL source; a password in the
/// connection string, readers and server mode without network are refused.
#[test]
fn odbc_get_data_runs_through_the_postgresql_connector() {
    let srv = fake_server();
    let mut s = session();
    credentials(&mut s, &srv);
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!("driver={{PostgreSQL Unicode}};server={host};port={port};database=shop");
    let p = json!({"kind": "odbc", "connection_string": cs});
    let nav = run(&mut s, "source.navigate", p.clone());
    assert_eq!(
        nav["credentials"],
        json!({"kind": "postgresql", "server": server}),
        "{nav}"
    );
    assert_eq!(nav["allow_connectors"], json!(["postgresql"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["public.orders", "public.recent"]);
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains("Odbc.DataSource(") && m.contains(r#"[Schema="public",Item="orders"]"#),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["postgresql"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["postgresql"]}),
    );
    let settings = run(&mut s, "source.settings", json!({}));
    let pg = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "postgresql")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert!(pg.to_string().contains("Odbc.DataSource"), "{pg}");
    // a password in the connection string: refused, never shown
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "odbc", "connection_string": format!("{cs};pwd=Hunter2")}),
        )
        .unwrap_err();
    assert!(e.contains("credential") && !e.contains("Hunter2"), "{e}");
    let tried = srv.seen().logins.len();
    assert!(s.reader_check("source.navigate", &p).is_err());
    let dir = TempDir::new("engine-odbc-server");
    let mut server_mode = Session::server(ServerConfig::new(dir.path()).unwrap());
    run(&mut server_mode, "model.new", json!({"name": "M"}));
    let e = server_mode.execute("source.navigate", &p).unwrap_err();
    assert!(e.contains("network"), "{e}");
    assert_eq!(srv.seen().logins.len(), tried);
}

/// Get data › ODBC's sign-in (`source.credentials {kind: odbc}`): the user name and password are
/// kept as the PostgreSQL connector's for the server the connection string reaches, so the
/// Navigator then lists through them; a driver BIcraft does not stand in for is refused.
#[test]
fn odbc_credentials_are_kept_for_the_server_the_string_reaches() {
    let srv = fake_server();
    let mut s = session();
    let server = srv.server();
    let (host, port) = server.rsplit_once(':').unwrap();
    let cs = format!("driver={{PostgreSQL Unicode}};server={host};port={port};database=shop");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "odbc", "connection_string": cs, "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("postgresql"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(PASSWORD));
    assert!(s.pg_credentials.get(&server).is_some());
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "odbc", "connection_string": cs}),
    );
    assert_eq!(nav["items"].as_array().map(Vec::len), Some(2), "{nav}");
    let e = s
        .execute(
            "source.credentials",
            &json!({"kind": "odbc", "connection_string": "driver={Other Driver};server=x", "user": USER}),
        )
        .unwrap_err();
    assert!(e.contains("Other Driver"), "{e}");
}

/// The fake server's answers in its Vertica mode: Vertica's catalog listing, then the same tables.
fn vertica_answer(q: &str) -> Reply {
    if q == sql::VERTICA_OBJECTS {
        return Reply::rows(
            &[
                ("table_schema", oid::VARCHAR),
                ("table_name", oid::VARCHAR),
                ("?column?", oid::VARCHAR),
            ],
            &[
                &[Some("public"), Some("orders"), Some("TABLE")],
                &[Some("public"), Some("recent"), Some("VIEW")],
            ],
        );
    }
    // a description reads no rows, as a server answers `LIMIT 0`
    match (q.strip_suffix(" LIMIT 0"), answer(q)) {
        (Some(_), Reply::Rows { columns, .. }) => Reply::Rows {
            columns,
            rows: Vec::new(),
        },
        (_, other) => other,
    }
}

#[test]
fn vertica_from_get_data_to_refresh() {
    let srv = fake::start(Script {
        method: fake::Method::Sha512,
        vertica: true,
        ..Script::new(USER, PASSWORD, Arc::new(vertica_answer))
    })
    .unwrap();
    let server = srv.server();
    let mut s = session();
    let browse = json!({"kind": "vertica", "server": server, "database": "shop"});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("Vertica") && e.contains("source.credentials"), "{e}");
    assert!(srv.seen().logins.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "vertica", "server": server, "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("vertica"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(PASSWORD));
    assert!(s.pg_credentials.get(&server).is_none() && s.vertica_credentials.get(&server).is_some());

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["vertica"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["public.orders", "public.recent"], "{nav}");
    assert_eq!(items[1]["kind"], "View", "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    for want in [
        format!("Source = Vertica.Database(\"{server}\", \"shop\")"),
        "public_Schema = Source{[Name=\"public\",Kind=\"Schema\"]}[Data]".to_string(),
        "orders_Table = public_Schema{[Name=\"orders\",Kind=\"Table\"]}[Data]".to_string(),
    ] {
        assert!(m.contains(&want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("postgresql")).is_err());
    let preview = run(&mut s, "query.preview", p("vertica"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let e = s
        .execute(
            "query.preview",
            &json!({
                "expression": format!("Value.NativeQuery(Vertica.Database(\"{server}\", \"shop\"), \"SELECT 1\")"),
                "allow_connectors": ["vertica"],
            }),
        )
        .unwrap_err();
    assert!(e.contains("Vertica"), "{e}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["vertica"]}),
    );
    let dir = TempDir::new("engine-vertica-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["vertica"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    let seen = srv.seen();
    assert!(!seen.vertica_startups.is_empty());
    assert!(
        seen.logins
            .iter()
            .all(|(u, d, tls)| u == USER && d == "shop" && *tls)
    );
    assert!(seen.auth.iter().all(|a| a.starts_with("ok")), "{:?}", seen.auth);

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "vertica")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "database", "{source}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "vertica", "source": server, "level": "private"}),
    );
    assert_eq!(level["kind"], "vertica", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "vertica", "server": server, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.vertica_credentials.get(&server).is_none());
}

/// The fake server's answers as a Data Virtuality server: its `information_schema` listing, then
/// the same tables, described with no rows.
fn datavirtuality_answer(q: &str) -> Reply {
    if q == sql::DATAVIRTUALITY_OBJECTS {
        return Reply::rows(
            &[
                ("table_schema", oid::VARCHAR),
                ("table_name", oid::VARCHAR),
                ("table_type", oid::VARCHAR),
            ],
            &[
                &[Some("public"), Some("orders"), Some("BASE TABLE")],
                &[Some("public"), Some("recent"), Some("VIEW")],
            ],
        );
    }
    vertica_answer(q)
}

/// Data Virtuality (G21) through the session: its own credentials, `source.navigate {kind:
/// datavirtuality}`, preview, load and refresh with `allow_connectors: ["datavirtuality"]`, its
/// row in Data source settings, its privacy level.
#[test]
fn data_virtuality_from_navigator_to_refresh() {
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(datavirtuality_answer))).unwrap();
    let server = srv.server();
    let mut s = session();
    let browse = json!({"kind": "datavirtuality", "server": server, "database": "datavirtuality"});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(
        e.contains("Data Virtuality") && e.contains("source.credentials"),
        "{e}"
    );
    assert!(srv.seen().logins.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "datavirtuality", "server": server, "user": USER, "password": PASSWORD}),
    );
    assert_eq!(c["stored"], true, "{c}");
    assert!(!c.to_string().contains(PASSWORD));
    assert!(s.pg_credentials.get(&server).is_none() && s.datavirtuality_credentials.get(&server).is_some());

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["datavirtuality"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["public.orders", "public.recent"], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!(
            "Source = DataVirtuality.Database(\"{server}\", \"datavirtuality\")"
        )),
        "{m}"
    );
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("postgresql")).is_err());
    let preview = run(&mut s, "query.preview", p("datavirtuality"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["datavirtuality"]}),
    );
    let dir = TempDir::new("engine-datavirtuality-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["datavirtuality"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    let seen = srv.seen();
    assert!(seen.prepared.is_empty(), "{:?}", seen.prepared);
    assert!(
        seen.logins
            .iter()
            .all(|(u, d, tls)| u == USER && d == "datavirtuality" && *tls)
    );

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "datavirtuality")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "database", "{source}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "datavirtuality", "source": server, "level": "private"}),
    );
    assert_eq!(level["kind"], "datavirtuality", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "datavirtuality", "server": server, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.datavirtuality_credentials.get(&server).is_none());
}

/// G1239: a preview evaluates its query several times, and sends each statement once.
#[test]
fn one_preview_sends_each_statement_once() {
    let srv = fake_server();
    let table = format!(
        "let Source = PostgreSQL.Database(\"{}\", \"shop\"), \
         T = Source{{[Schema=\"public\",Item=\"orders\"]}}[Data]",
        srv.server()
    );
    let mut sent = Vec::new();
    for rest in [
        " in T",
        // a column of records does not load as it is
        ", R = Table.AddColumn(T, \"r\", each [a = 1]) in R",
        ", R = Table.RenameColumns(T, {{\"nobody\", \"x\"}}) in R",
    ] {
        let mut s = session();
        credentials(&mut s, &srv);
        let before = srv.seen();
        let p = json!({"expression": format!("{table}{rest}"), "allow_connectors": ["postgresql"], "explain": true});
        let answer = s.execute("query.preview", &p).unwrap();
        let after = srv.seen();
        let mut all = after.queries[before.queries.len()..].to_vec();
        all.extend_from_slice(&after.prepared[before.prepared.len()..]);
        // (what a new connection sets up is not a statement of the query)
        all.retain(|q| q.trim_start().to_ascii_uppercase().starts_with("SELECT"));
        let mut once = all.clone();
        once.sort();
        once.dedup();
        assert_eq!(all.len(), once.len(), "{rest}: {all:#?} {answer}");
        sent.push(all.len());
    }
    eprintln!("statements sent: {sent:?}");
}
