//! Get data › Google BigQuery (G21, G58) through `Session::execute`, against the scripted fake
//! REST server of `bicraft-bigquery` (feature `fake-server`): the token kept in memory only, the
//! Navigator's tables and views and the M it writes, preview, load and refresh with
//! `allow_connectors: ["bigquery"]`, the folded statement, privacy levels and Data source
//! settings, and the refusals (no token, another connector allowed); and `GoogleBigQueryAad.Database`,
//! its Microsoft Entra token exchanged at the fake STS.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_bigquery::fake::{self, Reply, Script, Table};
use bicraft_engine::{BigQuerySettings, Session};

const TOKEN: &str = "ya29.engine-bigquery-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

const COLS: [(&str, &str); 2] = [("id", "INTEGER"), ("qty", "INT64")];

fn answer(q: &str) -> Reply {
    if q.starts_with("SELECT `id`, `qty` FROM `proj-1`.`shop`.`orders`") {
        let rows = [vec![Some("1"), Some("3")], vec![Some("2"), Some("5")]];
        let n = q
            .rsplit_once(" LIMIT ")
            .and_then(|(_, n)| n.parse::<usize>().ok())
            .unwrap_or(rows.len());
        return Reply::rows(&COLS, &rows[..n.min(rows.len())]);
    }
    Reply::error(400, "invalidQuery", &format!("the fake cannot run `{q}`"))
}

fn server() -> fake::FakeServer {
    let mut view = Table::new("proj-1", "shop", "recent", &COLS);
    view.kind = "VIEW".into();
    let tables = vec![Table::new("proj-1", "shop", "orders", &COLS), view];
    fake::start(Script::new(TOKEN, &["proj-1"], tables, Arc::new(answer))).unwrap()
}

/// A session whose BigQuery requests go to the fake server.
fn session(root: String) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.bigquery_settings = Some(BigQuerySettings {
        api_root: root,
        ..BigQuerySettings::default()
    });
    s
}

#[test]
fn bigquery_from_get_data_to_refresh() {
    let srv = server();
    let mut s = session(srv.root());
    let browse = json!({"kind": "bigquery"});
    // no token in the session (nor, in tests, in the environment): refused before any request
    if bicraft_env::var(bicraft_bigquery::TOKEN_ENV).is_err() {
        let e = s.execute("source.navigate", &browse).unwrap_err();
        assert!(e.contains("BigQuery") && e.contains("source.credentials"), "{e}");
        assert!(srv.seen().requests.is_empty());
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "bigquery", "token": TOKEN}),
    );
    assert_eq!(
        (c["kind"].as_str(), c["stored"].as_bool()),
        (Some("bigquery"), Some(true)),
        "{c}"
    );
    assert!(!c.to_string().contains(TOKEN));
    assert!(!format!("{:?}", s.bigquery_credentials).contains(TOKEN));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["bigquery"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["proj-1.shop.orders", "proj-1.shop.recent"], "{nav}");
    assert_eq!(items[1]["kind"], "View", "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    for want in [
        "Source = GoogleBigQuery.Database()",
        "#\"proj-1\" = Source{[Name=\"proj-1\"]}[Data]",
        "shop_Schema = #\"proj-1\"{[Name=\"shop\",Kind=\"Schema\"]}[Data]",
        "orders_Table = shop_Schema{[Name=\"orders\",Kind=\"Table\"]}[Data]",
    ] {
        assert!(m.contains(want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("clickhouse")).is_err());
    let preview = run(&mut s, "query.preview", p("bigquery"));
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let kept = format!(
        "let\n    T = {},\n    Kept = Table.FirstN(T, 1)\nin\n    Kept",
        m.replace('\n', "\n    ")
    );
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": kept, "allow_connectors": ["bigquery"]}),
    );
    assert_eq!(
        n["native"], "SELECT `id`, `qty` FROM `proj-1`.`shop`.`orders` LIMIT 1",
        "{n}"
    );

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Orders", "m": m}], "allow_connectors": ["bigquery"]}),
    );
    let dir = TempDir::new("engine-bigquery-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("shop.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Orders"], "allow_connectors": ["bigquery"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Orders"}));
    assert_eq!(rows["rows"], json!([[1, 3], [2, 5]]), "{rows}");
    let seen = srv.seen();
    assert!(seen.signed.iter().all(|ok| *ok), "{:?}", seen.requests);
    assert!(seen.requests.iter().all(|(_, t)| !t.contains(TOKEN)));
    // the queries ran in the first project listed (no BillingProject)
    assert!(
        seen.queries.iter().all(|(p, _)| p == "proj-1"),
        "{:?}",
        seen.queries
    );

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["kind"] == "bigquery")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(source["credential"], "token", "{source}");
    assert_eq!(source["source"], "GoogleBigQuery", "{source}");
    assert_eq!(
        source["functions"],
        json!(["GoogleBigQuery.Database"]),
        "{source}"
    );
    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "bigquery", "source": "GoogleBigQuery", "level": "private"}),
    );
    assert_eq!(level["kind"], "bigquery", "{level}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "bigquery", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(!s.bigquery_credentials.google.has());
}

/// `BillingProject` and a project of its own: the Navigator lists that project alone, writes the
/// option into its M, and the queries run in the billing project.
#[test]
fn a_billing_project_runs_the_queries() {
    let srv = server();
    let mut s = session(srv.root());
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "bigquery", "token": TOKEN}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "bigquery", "project": "proj-1", "billing_project": "bill-7"}),
    );
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains("Source = GoogleBigQuery.Database([BillingProject=\"bill-7\"])"),
        "{m}"
    );
    // the project was named: no projects.list
    assert!(
        srv.seen()
            .requests
            .iter()
            .all(|(_, t)| !t.ends_with("/projects?maxResults=1000")),
        "{:?}",
        srv.seen().requests
    );
    run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["bigquery"]}),
    );
    assert_eq!(srv.seen().queries.last().map(|(p, _)| p.as_str()), Some("bill-7"));
    for bad in [
        json!({"kind": "bigquery", "server": "x"}),
        json!({"kind": "sqlserver", "server": "h", "project": "p"}),
        json!({"kind": "bigquery", "project": "a\nb"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
}

/// A Microsoft Entra access token as the fake STS expects it (a JWT naming tenant `tenant-1`).
const ENTRA: &str = "eyJhbGciOiJSUzI1NiJ9.eyJ0aWQiOiJ0ZW5hbnQtMSIsImF1ZCI6ImFwaTovL2JxIn0.c2lnbmVk";
const AUDIENCE: &str = "//iam.googleapis.com/locations/global/workforcePools/bq-pool/providers/entra";

/// Google BigQuery (Microsoft Entra ID): refused without an Entra token before any request; with
/// a pasted one, the Navigator writes `GoogleBigQueryAad.Database`, and preview reads the rows
/// with the Google token the STS gave for it, in the billing project.
#[test]
fn bigquery_entra_exchanges_the_entra_token_for_get_data() {
    let mut view = Table::new("proj-1", "shop", "recent", &COLS);
    view.kind = "VIEW".into();
    let mut script = Script::new(
        TOKEN,
        &["proj-1"],
        vec![Table::new("proj-1", "shop", "orders", &COLS), view],
        Arc::new(answer),
    );
    script.sts = Some(fake::Sts {
        subject_token: ENTRA.into(),
        audience: AUDIENCE.into(),
    });
    let srv = fake::start(script).unwrap();
    let mut s = session(srv.root());
    if let Some(st) = s.bigquery_settings.as_mut() {
        st.sts_url = srv.sts_url();
    }
    let browse = json!({"kind": "bigquery_entra", "billing_project": "bill-7", "audience": AUDIENCE});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(
        e.contains("Microsoft Entra") && e.contains("source.sign_in"),
        "{e}"
    );
    assert!(srv.seen().requests.is_empty() && srv.seen().exchanges.is_empty());
    // the sign-in names the scope of the Entra application the workforce pool trusts
    let e = s
        .execute(
            "source.sign_in",
            &json!({"kind": "bigquery", "client_id": "00000000-0000-0000-0000-000000000001"}),
        )
        .unwrap_err();
    assert!(e.contains("scope"), "{e}");

    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "bigquery", "server": "GoogleBigQueryAad", "token": ENTRA}),
    );
    assert_eq!(c["server"], "GoogleBigQueryAad", "{c}");
    assert!(!c.to_string().contains(ENTRA) && !format!("{:?}", s.bigquery_credentials).contains(ENTRA));
    assert!(
        !s.bigquery_credentials.google.has(),
        "the Entra token is not the Google one"
    );

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(
        (nav["kind"].as_str(), nav["allow_connectors"].clone()),
        (Some("bigquery_entra"), json!(["bigquery"])),
        "{nav}"
    );
    let m = nav["items"][0]["m"].as_str().unwrap().to_string();
    assert!(
        m.contains(&format!(
            "Source = GoogleBigQueryAad.Database(\"bill-7\", [BYOID_AudienceUri=\"{AUDIENCE}\"])"
        )),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["bigquery"]}),
    );
    assert_eq!(preview["rows"], json!([[1, 3], [2, 5]]), "{preview}");
    let seen = srv.seen();
    assert!(
        !seen.exchanges.is_empty() && seen.signed.iter().all(|ok| *ok),
        "{seen:?}"
    );
    assert!(
        seen.queries.iter().all(|(p, _)| p == "bill-7"),
        "{:?}",
        seen.queries
    );

    let settings = run(&mut s, "source.settings", json!({}));
    let source = settings["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["source"] == "GoogleBigQueryAad")
        .cloned()
        .unwrap_or_else(|| panic!("{settings}"));
    assert_eq!(
        (source["kind"].as_str(), source["credential"].as_str()),
        (Some("bigquery"), Some("token"))
    );
    for bad in [
        json!({"kind": "bigquery_entra"}),
        json!({"kind": "bigquery_entra", "billing_project": "b", "audience": "https://evil.example/"}),
        json!({"kind": "bigquery", "audience": AUDIENCE}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "bigquery", "server": "GoogleBigQueryAad", "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(!s.bigquery_credentials.entra.has());
}
