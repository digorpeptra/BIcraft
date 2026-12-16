//! Get data › ClickHouse (G21, G58) through `Session::execute`, against the scripted fake HTTP
//! server of `bicraft-clickhouse` (feature `fake-server`): credentials kept in memory only, the
//! Navigator's tables and views and the M it writes, preview, load and refresh with
//! `allow_connectors: ["clickhouse"]`, the folded statement, privacy levels and Data source
//! settings, and the refusals (no credentials, another connector allowed).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_clickhouse::fake::{self, Reply, Script};
use bicraft_engine::{ClickHouseSettings, Session};

const USER: &str = "reader";
const PASSWORD: &str = "Click-s3cret!";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(q: &str) -> Reply {
    if q == bicraft_clickhouse::sql::DATABASES {
        return Reply::rows(&[("name", "String")], &[vec![json!("shop")]]);
    }
    if q.starts_with("SELECT name, engine FROM system.tables WHERE database = 'shop'") {
        return Reply::rows(
            &[("name", "String"), ("engine", "String")],
            &[
                vec![json!("orders"), json!("MergeTree")],
                vec![json!("recent"), json!("View")],
            ],
        );
    }
    let cols = [("id", "UInt32"), ("qty", "Nullable(Int64)")];
    if q == "SELECT * FROM `shop`.`orders` LIMIT 0" || q.ends_with(" WHERE 1 = 0") {
        return Reply::rows(&cols, &[]);
    }
    if q.starts_with("SELECT `id`, `qty` FROM `shop`.`orders`") {
        let rows = [vec![json!(1), json!("3")], vec![json!(2), json!("5")]];
        let n = q
            .rsplit_once(" LIMIT ")
            .and_then(|(_, n)| n.parse::<usize>().ok())
            .unwrap_or(rows.len());
        return Reply::rows(&cols, &rows[..n.min(rows.len())]);
    }
    Reply::error(60, "UNKNOWN_TABLE", &format!("the fake cannot run `{q}`"))
}

/// A session that reaches the fake server over plain HTTP.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.clickhouse_settings = Some(ClickHouseSettings {
        encrypt: false,
        ..ClickHouseSettings::default()
    });
    s
}

#[test]
fn clickhouse_from_get_data_to_refresh() {
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
    let port = srv.port();
    let mut s = session();
    let browse = json!({"kind": "clickhouse", "server": "127.0.0.1", "port": port});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(
        e.contains("ClickHouse") && e.contains("source.credentials"),
        "{e}"
    );
    assert!(srv.seen().queries.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "clickhouse", "server": "127.0.0.1", "user": USER, "password": PASSWORD}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("clickhouse"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(PASSWORD));
    assert!(!format!("{:?}", s.clickhouse_credentials).contains(PASSWORD));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["clickhouse"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["shop.orders", "shop.recent"], "{nav}");
    assert_eq!(items[1]["kind"], "View", "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    for want in [
        format!("Source = ClickHouse.Database(\"127.0.0.1\", {port})"),
        "shop_Database = Source{[Name=\"shop\",Kind=\"Database\"]}[Data]".to_string(),
        "orders_Table = shop_Database{[Name=\"orders\",Kind=\"Table\"]}[Data]".to_string(),
    ] {
        assert!(m.contains(&want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("saphana")).is_err());
    let preview = run(&mut s, "query.preview", p("clickhouse"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let kept = format!(
        "let\n    T = {},\n    Kept = Table.FirstN(T, 1)\nin\n    Kept",
        m.replace('\n', "\n    ")
    );
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": kept, "allow_connectors": ["clickhouse"]}),
    );
    assert_eq!(
        n["native"], "SELECT `id`, `qty` FROM `shop`.`orders` LIMIT 1",
        "{n}"
    );

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["clickhouse"]}),
    );
    let dir = TempDir::new("engine-clickhouse-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["clickhouse"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5]]), "{rows}");
    let seen = srv.seen();
    assert!(
        seen.sign_ins.iter().all(|(u, ok)| u == USER && *ok),
        "{:?}",
        seen.sign_ins
    );
    assert!(seen.targets.iter().all(|t| !t.contains(PASSWORD)));

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "clickhouse")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "database", "{source}");
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "clickhouse", "source": "127.0.0.1", "level": "private"}),
    );
    assert_eq!(level["kind"], "clickhouse", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "clickhouse", "server": "127.0.0.1", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.clickhouse_credentials.get("127.0.0.1").is_none());
}

/// Get data › ODBC with ClickHouse's driver and no database: the Navigator lists each database's
/// tables through the ClickHouse connector, named `database.table`, each `m` a
/// `{[Name, Kind]}[Data]` step per level over `Odbc.DataSource` that previews; a SQL statement is
/// refused with the reason (the connector runs none), before any request.
#[test]
fn odbc_get_data_lists_the_clickhouse_databases() {
    let srv = fake::start(Script::new(USER, PASSWORD, Arc::new(answer))).unwrap();
    let port = srv.port();
    let mut s = session();
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "clickhouse", "server": "127.0.0.1", "user": USER, "password": PASSWORD}),
    );
    let cs = format!("Driver={{ClickHouse ODBC Driver (Unicode)}};Host=127.0.0.1;Port={port}");
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "odbc", "connection_string": cs}),
    );
    assert_eq!(nav["allow_connectors"], json!(["clickhouse"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["shop.orders", "shop.recent"], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    for want in [
        "Source = Odbc.DataSource(",
        "shop_Database = Source{[Name=\"shop\",Kind=\"Database\"]}[Data]",
        "orders_Table = shop_Database{[Name=\"orders\",Kind=\"Table\"]}[Data]",
    ] {
        assert!(m.contains(want), "{want}\n{m}");
    }
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["clickhouse"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let before = srv.seen().queries.len();
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "odbc", "connection_string": cs, "query": "SELECT 1"}),
        )
        .unwrap_err();
    assert!(e.contains("native SQL statement"), "{e}");
    assert_eq!(srv.seen().queries.len(), before);
}
