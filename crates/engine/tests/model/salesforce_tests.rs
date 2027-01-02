//! Get data › Salesforce Objects and Salesforce Reports (G21, G58) through `Session::execute`,
//! against the scripted fake Salesforce server of `bicraft-salesforce` (feature `fake-server`),
//! which is also the org's OAuth server: the sign-in in the browser (PKCE, the consumer key, the
//! `api` scope), remembered and renewed in a later session; the access token entered for the
//! session instead; the Navigator's objects and reports and the M it writes; preview, load and
//! refresh with `allow_connectors: ["salesforce"]`; privacy levels and Data source settings keyed
//! by the login URL; and the refusals (no token, another connector allowed, a login URL that is
//! not Salesforce's). Sign-ins are remembered in a memory store, never in the user's credential
//! store.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::tempdir::TempDir;
use bicraft_auth::signin_store::MemoryStore;
use bicraft_engine::Session;
use bicraft_engine::signin::SignIns;
use bicraft_salesforce::fake::{self, FakeServer, Object, Report, Script};

const TOKEN: &str = "00Dfake!engine-salesforce-token";

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

fn server() -> FakeServer {
    let account = Object::new(
        "Account",
        &[("Id", "id"), ("Name", "string"), ("NumberOfEmployees", "int")],
        vec![
            json!({"Id": "001A00000000001", "Name": "Acme", "NumberOfEmployees": 120}),
            json!({"Id": "001A00000000002", "Name": "Globex", "NumberOfEmployees": null}),
        ],
    );
    let report = Report::new(
        "00OA0000001abcD",
        "Open deals",
        &[
            ("NAME", "Opportunity Name", "string"),
            ("AMOUNT", "Amount", "currency"),
        ],
        vec![vec![
            json!("Big deal"),
            json!({"amount": 5000.0, "currency": "EUR"}),
        ]],
    );
    fake::start(Script::new(TOKEN, vec![account], vec![report])).unwrap()
}

/// A session with `store` for its remembered sign-ins.
fn session(store: &Arc<MemoryStore>) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Sales"}));
    s.sign_ins = SignIns::with_store(store.clone());
    s
}

/// The salesforce row of `source.settings`.
fn row(s: &mut Session, key: &str) -> Value {
    let v = run(s, "source.settings", json!({}));
    v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == "salesforce" && r["key"] == key)
        .cloned()
        .unwrap_or_else(|| panic!("no salesforce {key} in {v}"))
}

#[test]
fn salesforce_objects_from_get_data_to_refresh() {
    let srv = server();
    let login = srv.login_url();
    let mut s = session(&Arc::new(MemoryStore::default()));
    let browse = json!({"kind": "salesforce", "url": login, "api_version": "48.0"});
    let e = s.execute("source.navigate", &browse).unwrap_err();
    assert!(
        e.contains("source.credentials") && e.contains("source.sign_in"),
        "{e}"
    );
    assert!(srv.seen().requests.is_empty());
    // a login URL that is not Salesforce's is refused before any request
    let e = s
        .execute(
            "source.navigate",
            &json!({"kind": "salesforce", "url": "https://login.example.com"}),
        )
        .unwrap_err();
    assert!(e.contains("not a Salesforce login URL"), "{e}");

    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "salesforce", "url": login, "token": TOKEN}),
    );
    assert_eq!(
        (c["stored"].as_bool(), c["url"].as_str()),
        (Some(true), Some(login.as_str())),
        "{c}"
    );
    assert!(!c.to_string().contains(TOKEN));
    assert!(!format!("{:?}", s.salesforce_tokens).contains(TOKEN));

    let nav = run(&mut s, "source.navigate", browse);
    assert_eq!(nav["allow_connectors"], json!(["salesforce"]));
    let items = nav["items"].as_array().unwrap();
    let names: Vec<&str> = items.iter().filter_map(|i| i["name"].as_str()).collect();
    assert_eq!(names, ["Account"], "{nav}");
    let m = items[0]["m"].as_str().unwrap().to_string();
    for want in [
        format!("Source = Salesforce.Data(\"{login}\", [ApiVersion=48])"),
        "Account = Source{[Name=\"Account\"]}[Data]".to_string(),
    ] {
        assert!(m.contains(&want), "{want}\n{m}");
    }
    let p = |c: &str| json!({"expression": m, "allow_connectors": [c]});
    assert!(s.execute("query.preview", &p("bigquery")).is_err());
    let preview = run(&mut s, "query.preview", p("salesforce"));
    assert_eq!(
        preview["rows"],
        json!([
            ["001A00000000001", "Acme", 120],
            ["001A00000000002", "Globex", null]
        ]),
        "{preview}"
    );
    let kept = format!(
        "let\n    T = {},\n    Kept = Table.FirstN(Table.SelectColumns(T, {{\"Name\"}}), 1)\nin\n    Kept",
        m.replace('\n', "\n    ")
    );
    let n = run(
        &mut s,
        "query.native",
        json!({"expression": kept, "allow_connectors": ["salesforce"]}),
    );
    assert_eq!(n["native"], "SELECT Name FROM Account LIMIT 1", "{n}");

    run(
        &mut s,
        "source.load",
        json!({"tables": [{"name": "Account", "m": m}], "allow_connectors": ["salesforce"]}),
    );
    let dir = TempDir::new("engine-salesforce-save");
    run(&mut s, "file.save_as", json!({"path": dir.join("sales.pbip")}));
    run(
        &mut s,
        "model.refresh",
        json!({"tables": ["Account"], "allow_connectors": ["salesforce"]}),
    );
    let rows = run(&mut s, "table.rows", json!({"table": "Account"}));
    assert_eq!(rows["rows"].as_array().map(Vec::len), Some(2), "{rows}");
    let seen = srv.seen();
    assert!(seen.signed.iter().all(|x| *x), "{seen:?}");
    // each read asks userinfo for the instance, then calls the API version the query names
    let api: Vec<&str> = seen
        .requests
        .iter()
        .map(|(_, t)| t.as_str())
        .filter(|t| !t.starts_with("/services/oauth2/userinfo"))
        .collect();
    assert!(
        !api.is_empty() && api.iter().all(|t| t.starts_with("/services/data/v48.0/")),
        "{api:?}"
    );

    let level = run(
        &mut s,
        "source.privacy",
        json!({"kind": "salesforce", "source": format!("{login}/"), "level": "organizational"}),
    );
    assert_eq!(level["kind"], "salesforce", "{level}");
    let r = row(&mut s, &login);
    assert_eq!(r["credential"], "token", "{r}");
    assert_eq!(r["privacy"], "organizational", "{r}");
    assert_eq!(r["functions"], json!(["Salesforce.Data"]), "{r}");
    let c = run(
        &mut s,
        "source.credentials",
        json!({"kind": "salesforce", "url": login, "clear": true}),
    );
    assert_eq!(c["cleared"], true, "{c}");
    assert!(s.salesforce_tokens.get(&login).is_none());
}

#[test]
fn salesforce_reports_navigate_and_preview() {
    let srv = server();
    let login = srv.login_url();
    let mut s = session(&Arc::new(MemoryStore::default()));
    run(
        &mut s,
        "source.credentials",
        json!({"kind": "salesforce", "url": login, "token": TOKEN}),
    );
    let nav = run(
        &mut s,
        "source.navigate",
        json!({"kind": "salesforce", "url": login, "reports": true}),
    );
    let item = &nav["items"][0];
    assert_eq!(item["name"], "Open deals", "{nav}");
    let m = item["m"].as_str().unwrap();
    assert!(
        m.contains(&format!("Source = Salesforce.Reports(\"{login}\")"))
            && m.contains("#\"Open deals\" = Source{[Name=\"Open deals\"]}[Data]"),
        "{m}"
    );
    let preview = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["salesforce"]}),
    );
    let names: Vec<&str> = preview["columns"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|c| c["name"].as_str())
        .collect();
    assert_eq!(names, ["Opportunity Name", "Amount"], "{preview}");
    assert_eq!(preview["rows"], json!([["Big deal", 5000]]), "{preview}");
    // the default API version is Learn's 29.0
    assert!(
        srv.seen()
            .requests
            .iter()
            .any(|(_, t)| t == "/services/data/v29.0/analytics/reports/00OA0000001abcD?includeDetails=true")
    );
}

/// Salesforce gives 2,000 rows of a report at most: the preview and the load say that the others are missing.
#[test]
fn a_report_that_salesforce_cuts_is_told() {
    let deals = |whole: bool| {
        let rows = vec![vec![json!("Big deal")], vec![json!("Small deal")]];
        let mut report = Report::new(
            "00OA0000001abcD",
            "Open deals",
            &[("NAME", "Opportunity Name", "string")],
            rows,
        );
        report.all_data = whole;
        fake::start(Script::new(TOKEN, vec![], vec![report])).unwrap()
    };
    for whole in [true, false] {
        let srv = deals(whole);
        let login = srv.login_url();
        let mut s = session(&Arc::new(MemoryStore::default()));
        run(
            &mut s,
            "source.credentials",
            json!({"kind": "salesforce", "url": login, "token": TOKEN}),
        );
        let m = format!("Salesforce.Reports(\"{login}\"){{[Name=\"Open deals\"]}}[Data]");
        let preview = run(
            &mut s,
            "query.preview",
            json!({"expression": m, "allow_connectors": ["salesforce"]}),
        );
        let told = |v: &Value| {
            v.to_string()
                .contains("only the first 2 rows of the report `Open deals`")
        };
        assert_eq!(told(&preview["cut"]), !whole, "{preview}");
        let dir = crate::tempdir::TempDir::new("engine-salesforce-cut");
        let exported = run(
            &mut s,
            "query.export",
            json!({"expression": m, "allow_connectors": ["salesforce"], "out": dir.join("deals.csv")}),
        );
        assert_eq!(told(&exported["warnings"]), !whole, "{exported}");
        run(
            &mut s,
            "table.import",
            json!({"name": "Deals", "m": "#table(type table [Opportunity Name = text], {})"}),
        );
        run(
            &mut s,
            "partition.set",
            json!({"table": "Deals", "partition": "Deals", "expression": m}),
        );
        let refreshed = run(
            &mut s,
            "model.refresh",
            json!({"tables": ["Deals"], "allow_connectors": ["salesforce"]}),
        );
        assert_eq!(told(&refreshed["warnings"]), !whole, "{refreshed}");
    }
}

#[test]
fn salesforce_sign_in_is_remembered_renewed_and_forgotten() {
    let srv = server();
    let login = srv.login_url();
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    let e = s
        .execute(
            "source.sign_in",
            &json!({"kind": "salesforce", "url": login, "flow": "device", "client_id": fake::CLIENT_ID}),
        )
        .unwrap_err();
    assert!(e.contains("browser only"), "{e}");
    // the connected app's callback URL names its port: the loopback listener takes that one
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let started = run(
        &mut s,
        "source.sign_in",
        json!({"kind": "salesforce", "url": login, "client_id": fake::CLIENT_ID, "redirect_port": port}),
    );
    assert_eq!(
        (started["state"].as_str(), started["source"].as_str()),
        (Some("pending"), Some(login.as_str())),
        "{started}"
    );
    let url = started["authorize_url"].as_str().unwrap();
    assert!(
        url.starts_with(&format!("{login}/services/oauth2/authorize?"))
            && url.contains("code_challenge_method=S256")
            && url.contains(&format!("localhost%3A{port}%2F")),
        "{url}"
    );
    assert_eq!(bicraft_auth::fake_provider::browse(url).unwrap(), 200);
    let end = Instant::now() + Duration::from_secs(30);
    let mut r = row(&mut s, &login);
    while r["sign_in"]["state"] == "pending" && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(50));
        r = row(&mut s, &login);
    }
    assert_eq!(r["sign_in"]["state"], "signed_in", "{r}");
    assert_eq!(r["sign_in"]["account"], fake::ACCOUNT, "{r}");
    let seen = srv.seen();
    assert_eq!(seen.scopes, ["api openid profile offline_access"], "{seen:?}");
    let [(challenge, verifier)] = seen.pkce.as_slice() else {
        panic!("{seen:?}")
    };
    assert_eq!(&bicraft_auth::signin::code_challenge(verifier), challenge);

    // the connector sends the sign-in's token
    let browse = json!({"kind": "salesforce", "url": login});
    let nav = run(&mut s, "source.navigate", browse.clone());
    assert_eq!(nav["items"][0]["name"], "Account", "{nav}");
    assert!(!format!("{started} {r} {:?}", s.sign_ins).contains(TOKEN));
    assert_eq!(store.len(), 1);
    assert!(!store.contains_bytes(TOKEN));

    // a later session renews the access token with the remembered refresh token
    let mut later = session(&store);
    run(&mut later, "source.navigate", browse);
    assert_eq!(srv.seen().grants, ["authorization_code", "refresh_token"]);

    let out = run(
        &mut later,
        "source.sign_out",
        json!({"kind": "salesforce", "url": login}),
    );
    assert_eq!(out["forgotten"], true, "{out}");
    assert_eq!(store.len(), 0);
}
