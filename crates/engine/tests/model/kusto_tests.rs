//! Get data › Azure Data Explorer (G21, G58) through `Session::execute`, against the scripted fake
//! Kusto REST server of `bicraft-kusto` (feature `fake-server`): the access token kept in memory
//! only and sent as a bearer token, the Navigator's databases and tables and the M it writes,
//! preview, load and refresh with `allow_connectors: ["kusto"]`, the folded KQL, privacy levels
//! keyed by the cluster's host whether the query names it as a URL or not, Data source settings,
//! and the refusals (no token, another connector allowed).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_engine::{KustoSettings, Session};
use bicraft_kusto::fake::{self, Reply, Script};

const TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJub25lIn0.engine-kusto-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn answer(db: &str, q: &str, mgmt: bool) -> Reply {
    if mgmt && q == ".show databases" {
        return Reply::rows(&[("DatabaseName", "string")], &[vec![json!("Shop")]]);
    }
    if mgmt && q == ".show tables" && db == "Shop" {
        return Reply::rows(
            &[("TableName", "string"), ("DatabaseName", "string")],
            &[vec![json!("Orders"), json!("Shop")]],
        );
    }
    let cols = [("id", "long"), ("qty", "long")];
    if !mgmt && db == "Shop" && q.starts_with("['Orders']") {
        let rows = [vec![json!(1), json!(3)], vec![json!(2), json!(5)]];
        let n = q
            .rsplit_once("| take ")
            .and_then(|(_, n)| n.lines().next()?.trim().parse::<usize>().ok())
            .unwrap_or(rows.len());
        return Reply::rows(&cols, &rows[..n.min(rows.len())]);
    }
    Reply::error("General_BadRequest", &format!("the fake cannot run `{q}`"))
}

/// A session that reaches the fake server over plain HTTP.
fn session() -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.kusto_settings = Some(KustoSettings {
        encrypt: false,
        ..KustoSettings::default()
    });
    s
}

#[test]
fn kusto_from_get_data_to_refresh() {
    let srv = fake::start(Script::new(TOKEN, Arc::new(answer))).unwrap();
    let host = srv.cluster();
    let mut s = session();
    let browse = json!({"kind": "kusto", "server": host});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(
        e.contains("source.credentials") && e.contains("source.sign_in"),
        "{e}"
    );
    assert!(srv.seen().requests.is_empty());
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "kusto", "server": host, "token": TOKEN}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("kusto"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(TOKEN));
    assert!(!format!("{:?}", s.kusto_tokens).contains(TOKEN));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["kusto"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Shop.Orders"], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    for want in [
        format!("Source = AzureDataExplorer.Databases(\"https://{host}\")"),
        "Shop_Database = Source{[Name=\"Shop\"]}[Data]".to_string(),
        "Orders_Table = Shop_Database{[Name=\"Orders\"]}[Data]".to_string(),
    ] {
        assert!(m.contains(&want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("clickhouse")).is_err());
    let preview = run(&mut s, "query.preview", p("kusto"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let kept = format!(
        "let\n    T = {},\n    Kept = Table.FirstN(T, 1)\nin\n    Kept",
        m.replace('\n', "\n    ")
    );
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": kept, "allow_connectors": ["kusto"]}),
    );
    let native = n["native"].as_str().unwrap_or_default();
    assert!(
        native.starts_with("['Orders']") && native.contains("| take 1"),
        "{n}"
    );

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["kusto"]}),
    );
    let dir = TempDir::new("engine-kusto-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["kusto"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5]]), "{rows}");
    let seen = srv.seen();
    assert!(!seen.requests.is_empty());
    assert!(seen.requests.iter().all(|r| r.authorized), "{:?}", seen.requests);

    // the level set for the host applies to the query that names the cluster as a URL
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "kusto", "source": host, "level": "private"}),
    );
    assert_eq!(level["kind"], "kusto", "{level}");
    let settings = run(&mut s, "source.settings", json!({}));
    // one source: the cluster the query names as a URL and the host the level was set for
    let kusto: Vec<&Value> = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "kusto")
        .collect();
    let [source] = kusto.as_slice() else {
        panic!("{settings}")
    };
    assert_eq!(source["credential"], "token", "{source}");
    assert_eq!(source["privacy"], "private", "{source}");
    assert_eq!(
        source["functions"],
        json!(["AzureDataExplorer.Databases"]),
        "{source}"
    );
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "kusto", "server": host, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.kusto_tokens.get(&host).is_none());
}
