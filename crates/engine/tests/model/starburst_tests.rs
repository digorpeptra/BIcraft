//! Get data › Starburst (G21, G58) through `Session::execute`, against the scripted fake Trino
//! coordinator of `bicraft-trino` (feature `fake-server`): credentials kept in memory only, the
//! Navigator's tables and views and the M it writes, preview, load and refresh with
//! `allow_connectors: ["starburst"]`, the folded statement, privacy levels and Data source
//! settings, and the refusals (no credentials, another connector allowed).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{Session, StarburstSettings};
use bicraft_trino::fake::{self, Reply, Script};

const USER: &str = "reader";
const PASSWORD: &str = "Star-s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == bicraft_trino::sql::CATALOGS {
        return Reply::rows(&[("Catalog", "varchar")], &[vec![json!("tpch")]]);
    }
    if q.starts_with("SELECT schema_name FROM \"tpch\"") {
        return Reply::rows(&[("schema_name", "varchar")], &[vec![json!("sf1")]]);
    }
    if q.starts_with("SELECT table_name, table_type FROM \"tpch\"") {
        return Reply::rows(
            &[("table_name", "varchar"), ("table_type", "varchar")],
            &[
                vec![json!("orders"), json!("BASE TABLE")],
                vec![json!("recent"), json!("VIEW")],
            ],
        );
    }
    let cols = [("id", "integer"), ("qty", "bigint")];
    if q.starts_with("SELECT column_name, data_type FROM \"tpch\"") {
        let rows: Vec<Vec<Value>> = cols.iter().map(|(n, t)| vec![json!(n), json!(t)]).collect();
        return Reply::rows(&[("column_name", "varchar"), ("data_type", "varchar")], &rows);
    }
    if q.starts_with("SELECT \"id\", \"qty\" FROM \"tpch\".\"sf1\".\"orders\"") {
        let rows = [vec![json!(1), json!(3)], vec![json!(2), json!(5)]];
        let n = if q.ends_with(" WHERE 1 = 0") {
            0
        } else {
            q.rsplit_once(" LIMIT ")
                .and_then(|(_, n)| n.parse::<usize>().ok())
                .unwrap_or(rows.len())
        };
        return Reply::rows(&cols, &rows[..n.min(rows.len())]);
    }
    Reply::error("TABLE_NOT_FOUND", &format!("the fake cannot run `{q}`"))
}

/// A session that reaches the fake coordinator over plain HTTP, the password sent anyway.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.starburst_settings = Some(StarburstSettings {
        encrypt: false,
        password_over_http: true,
        ..StarburstSettings::default()
    });
    s
}

#[test]
fn starburst_from_get_data_to_refresh() {
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
    let port = srv.port();
    let mut s = session();
    let browse = json!({"kind": "starburst", "server": "127.0.0.1", "port": port});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("Starburst") && e.contains("source.credentials"), "{e}");
    assert!(srv.seen().queries.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "starburst", "server": "127.0.0.1", "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("starburst"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.starburst_credentials).contains(PASSWORD));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["starburst"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["tpch.sf1.orders", "tpch.sf1.recent"], "{nav}");
    assert_eq!(items[1]["kind"], "View", "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    for want in [
        format!("Source = StarburstPresto.Contents(\"127.0.0.1\", {port})"),
        "tpch_Database = Source{[Name=\"tpch\",Kind=\"Database\"]}[Data]".to_string(),
        "sf1_Schema = tpch_Database{[Name=\"sf1\",Kind=\"Schema\"]}[Data]".to_string(),
        "orders_Table = sf1_Schema{[Name=\"orders\",Kind=\"Table\"]}[Data]".to_string(),
    ] {
        assert!(m.contains(&want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("clickhouse")).is_err());
    let preview = run(&mut s, "query.preview", p("starburst"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let kept = format!(
        "let\n    T = {},\n    Kept = Table.FirstN(T, 1)\nin\n    Kept",
        m.replace('\n', "\n    ")
    );
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": kept, "allow_connectors": ["starburst"]}),
    );
    assert_eq!(
        n["native"], "SELECT \"id\", \"qty\" FROM \"tpch\".\"sf1\".\"orders\" LIMIT 1",
        "{n}"
    );

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["starburst"]}),
    );
    let dir = TempDir::new("engine-starburst-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["starburst"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5]]), "{rows}");
    let seen = srv.seen();
    assert!(
        seen.requests
            .iter()
            .all(|r| r.user == USER && r.authorization == Some(true)),
        "{:?}",
        seen.requests
    );
    assert!(seen.requests.iter().all(|r| !r.target.contains(PASSWORD)));

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "starburst")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "database", "{source}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "starburst", "source": "127.0.0.1", "level": "private"}),
    );
    assert_eq!(level["kind"], "starburst", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "starburst", "server": "127.0.0.1", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.starburst_credentials.get("127.0.0.1").is_none());
}

/// A throwaway access token the fake accepts.
const TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.e30.engine-entra";

#[test]
fn starburst_entra_signs_in_with_a_token_from_navigator_to_refresh() {
    let mut script = Script::new(USER, PASSWORD, Arc::new(answer));
    script.token = Some(TOKEN.into());
    let srv = fake::start(script).unwrap();
    let port = srv.port();
    let mut s = session();
    // the coordinator's own Entra application names the scope: none is guessed
    let e = s
        .execute(
            "source.sign_in",
            &json!({"kind": "starburst", "server": "127.0.0.1", "client_id": "00000000-0000-0000-0000-000000000001"}),
        )
        .unwrap_err();
    assert!(e.contains("scope"), "{e}");
    // a refused token: a credential error that never shows it
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "starburst", "server": "127.0.0.1", "authentication": "token", "token": "eyJ.wrong-token"}),
    );
    let browse = json!({"kind": "starburst_entra", "server": "127.0.0.1", "port": port});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(e.contains("401") && !e.contains("wrong-token"), "{e}");

    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "starburst", "server": "127.0.0.1", "authentication": "token", "token": TOKEN}),
    );
    assert_eq!(c["authentication"], "token", "{c}");
    assert!(!c.to_string().contains(TOKEN));
    assert!(!format!("{:?}", s.starburst_credentials).contains(TOKEN));
    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["kind"], "starburst_entra", "{nav}");
    let items = nav["items"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!("Source = StarburstAad.Contents(\"127.0.0.1\", {port})")),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["starburst"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["starburst"]}),
    );
    let dir = TempDir::new("engine-starburst-entra-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["starburst"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5]]), "{rows}");
    // the token alone, no user name or password
    let seen = srv.seen();
    let ok: Vec<_> = seen
        .requests
        .iter()
        .filter(|r| r.authorization == Some(true))
        .collect();
    assert!(
        !ok.is_empty() && ok.iter().all(|r| r.bearer && r.user.is_empty()),
        "{:?}",
        seen.requests
    );

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "starburst")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "token", "{source}");
    assert!(!settings.to_string().contains(TOKEN));
}
