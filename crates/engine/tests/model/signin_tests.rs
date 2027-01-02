//! Sign-in to data sources with an organizational account (`source.sign_in`, `source.sign_out`;
//! docs/dev/sign-in.md) through `Session::execute`, against a local OAuth 2.0 provider
//! (`bicraft_auth::fake_provider`), the scripted TDS server taking `FEDAUTH` tokens and the test
//! HTTP server of `bicraft-webdata`. No real provider, tenant or service is involved; sign-ins
//! are remembered in a memory store, never in the user's credential store.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use bicraft_auth::fake_provider::{self, ACCOUNT, CLIENT_ID, FakeProvider};
use bicraft_auth::signin::AZURE_SQL_SCOPE;
use bicraft_auth::signin_store::MemoryStore;
use bicraft_engine::signin::SignIns;
use bicraft_engine::{Session, SqlSettings};
use bicraft_sqlserver::fake::{self, FakeServer, Script, tok};
use bicraft_sqlserver::tls;

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, &params)
        .unwrap_or_else(|e| panic!("{id} {params}: {e}"))
}

/// A session with `store` for its remembered sign-ins, trusting the fake TDS server's CA.
fn session(store: &Arc<MemoryStore>) -> Session {
    let mut s = Session::new();
    run(&mut s, "model.new", json!({"name": "Shop"}));
    s.sign_ins = SignIns::with_store(store.clone());
    s.sql_settings = Some(SqlSettings {
        extra_roots: tls::pem_certificates(fake::CA_PEM).unwrap(),
        ..SqlSettings::default()
    });
    s
}

fn answer(q: &str) -> Option<Vec<u8>> {
    (q == "SELECT 7 AS n").then(|| {
        let mut t = tok::columns(&[("n", tok::INT)]);
        t.extend_from_slice(&tok::row(&[&tok::int(Some(7))]));
        t
    })
}

/// A TDS server that takes the provider's Azure SQL tokens only.
fn azure_sql(p: &Arc<FakeProvider>) -> FakeServer {
    let p = Arc::clone(p);
    fake::start(Script {
        token: Some(Arc::new(move |t: &str| p.valid(t, AZURE_SQL_SCOPE))),
        ..Script::new("nobody", "-", Arc::new(answer))
    })
    .unwrap()
}

fn sign_in_params(p: &FakeProvider, source: Value) -> Value {
    let mut v = json!({"client_id": CLIENT_ID, "tenant": "contoso.example", "authority": p.authority()});
    if let (Some(o), Some(src)) = (v.as_object_mut(), source.as_object()) {
        o.extend(src.clone());
    }
    v
}

/// The source's row of `source.settings`.
fn row(s: &mut Session, kind: &str, key: &str) -> Value {
    let v = run(s, "source.settings", json!({}));
    v["sources"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["kind"] == kind && r["key"] == key)
        .cloned()
        .unwrap_or_else(|| panic!("no {kind} {key} in {v}"))
}

/// Waits until the source's sign-in is no longer pending.
fn settled(s: &mut Session, kind: &str, key: &str) -> Value {
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        let r = row(s, kind, key);
        if r["sign_in"]["state"] != "pending" || Instant::now() > end {
            return r;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn preview(s: &mut Session, srv: &FakeServer) -> Result<Value, String> {
    s.execute(
        "query.preview",
        &json!({
            "expression": format!("Sql.Database(\"{}\", \"Sales\", [Query=\"SELECT 7 AS n\"])", srv.server()),
            "allow_connectors": ["sqlserver"],
        }),
    )
}

#[test]
fn azure_sql_sign_in_in_the_browser_is_remembered_renewed_and_forgotten() {
    let p = Arc::new(fake_provider::start().unwrap());
    let srv = azure_sql(&p);
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    let key = srv.server();
    // the browser flow: the answer names the page to open
    let started = run(
        &mut s,
        "source.sign_in",
        sign_in_params(&p, json!({"server": key})),
    );
    assert_eq!(started["state"], "pending", "{started}");
    assert_eq!(started["flow"], "browser");
    let url = started["authorize_url"].as_str().unwrap();
    assert!(
        url.contains("code_challenge_method=S256") && url.contains("database.windows.net"),
        "{url}"
    );
    assert_eq!(fake_provider::browse(url).unwrap(), 200);
    let r = settled(&mut s, "sqlserver", &key);
    assert_eq!(r["credential"], "organizational", "{r}");
    assert_eq!(r["sign_in"]["state"], "signed_in", "{r}");
    assert_eq!(r["sign_in"]["account"], ACCOUNT);
    // the connector logs in with the token (FEDAUTH)
    let v = preview(&mut s, &srv).unwrap();
    assert_eq!(v["rows"], json!([[7]]), "{v}");
    assert_eq!(srv.seen().auth, ["token"]);
    // no answer, debug output or remembered record holds an access token
    let issued = p.issued();
    let shown = format!("{} {r} {:?}", started, s.sign_ins);
    assert!(issued.iter().all(|t| !shown.contains(t.as_str())));
    assert_eq!(store.len(), 1);
    assert!(issued.iter().all(|t| !store.contains_bytes(t)));

    // a later session: the remembered refresh token signs in without the browser
    let mut later = session(&store);
    let v = preview(&mut later, &srv).unwrap();
    assert_eq!(v["rows"], json!([[7]]));
    assert_eq!(p.grants(), ["authorization_code", "refresh_token"]);
    assert_eq!(
        row(&mut later, "sqlserver", &key)["sign_in"]["flow"],
        "remembered"
    );

    // revoked at the provider: the next session is told to sign in again, without a token
    p.revoke_all();
    let mut third = session(&store);
    let e = preview(&mut third, &srv).unwrap_err();
    assert!(e.contains("sign in again"), "{e}");
    assert!(p.issued().iter().all(|t| !e.contains(t.as_str())));

    // sign out: the session and the store forget it
    let out = run(&mut s, "source.sign_out", json!({"server": key}));
    assert_eq!(out["signed_out"], true);
    assert_eq!(out["forgotten"], true);
    assert!(store.is_empty());
    let e = preview(&mut s, &srv).unwrap_err();
    assert!(e.contains("source.credentials"), "{e}");
}

/// A Dataverse environment's TDS endpoint: its `account` table, as the Dataverse connector
/// lists it.
/// A refresh that nobody attends: the application signs in by its own secret, again when its token expires, and
/// nothing of it is remembered.
#[test]
fn a_service_signs_in_to_azure_sql_without_anybody() {
    let p = Arc::new(fake_provider::start().unwrap());
    let srv = azure_sql(&p);
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    let proof = |text: &str| bicraft_auth::service::Proof::secret(text).unwrap();
    s.sign_ins = SignIns::with_store(store.clone()).with_service(proof(fake_provider::SECRET));
    let asked = |more: Value| {
        let mut v = sign_in_params(&p, json!({"server": srv.server(), "flow": "service"}));
        v.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        v
    };
    p.set_lifetime(0);
    let r = run(&mut s, "source.sign_in", asked(json!({})));
    assert_eq!(
        (&r["state"], &r["flow"]),
        (&json!("signed_in"), &json!("service")),
        "{r}"
    );
    assert!(!r.to_string().contains(fake_provider::SECRET));
    let before = p.grants().len();
    assert!(
        preview(&mut s, &srv).is_ok(),
        "a token that is over is asked for again"
    );
    let grants = p.grants();
    assert!(
        grants.len() > before && grants.iter().all(|g| g == "client_credentials"),
        "{grants:?}"
    );
    // another session knows nothing of it
    let mut later = session(&store);
    assert!(preview(&mut later, &srv).is_err());
    // what cannot be: any organization, a sign-in kept, a wrong secret
    for (more, says) in [
        (json!({"tenant": "organizations"}), "one tenant"),
        (json!({"remember": true}), "not remembered"),
    ] {
        let e = s.execute("source.sign_in", &asked(more)).unwrap_err();
        assert!(e.contains(says), "{e}");
    }
    let mut wrong = session(&store);
    wrong.sign_ins = SignIns::with_store(store).with_service(proof("another-secret"));
    let e = wrong.execute("source.sign_in", &asked(json!({}))).unwrap_err();
    assert!(
        e.contains("invalid_client") && !e.contains("another-secret"),
        "{e}"
    );
}

fn dataverse_answer(q: &str) -> Option<Vec<u8>> {
    let meta = || tok::columns(&[("name", tok::NVARCHAR)]);
    if q == bicraft_sqlserver::sql::objects(None) {
        let mut t = tok::columns(&[
            ("name", tok::NVARCHAR),
            ("name", tok::NVARCHAR),
            ("type", tok::NVARCHAR),
        ]);
        t.extend_from_slice(&tok::row(&[
            &tok::nvarchar(Some("dbo")),
            &tok::nvarchar(Some("account")),
            &tok::nvarchar(Some("U ")),
        ]));
        return Some(t);
    }
    if q == "SELECT TOP (0) * FROM [dbo].[account]" {
        return Some(meta());
    }
    q.starts_with("SELECT").then(|| {
        let mut t = meta();
        t.extend_from_slice(&tok::row(&[&tok::nvarchar(Some("Contoso"))]));
        t
    })
}

/// `source.navigate {kind: dataverse}`: a SQL Server login is refused before anything is sent;
/// after an Entra sign-in, the environment's tables list with the Dataverse connector's
/// navigation query, which previews through the SQL Server connector.
#[test]
fn dataverse_lists_and_previews_its_tables_after_an_entra_sign_in_only() {
    const SCOPE: &str = "https://org.crm.dynamics.com/.default";
    let p = Arc::new(fake_provider::start().unwrap());
    let p2 = Arc::clone(&p);
    let srv = fake::start(Script {
        token: Some(Arc::new(move |t: &str| p2.valid(t, SCOPE))),
        ..Script::new("reader", "pw", Arc::new(dataverse_answer))
    })
    .unwrap();
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    let key = srv.server();
    let navigate = json!({"kind": "dataverse", "server": key});
    // hostile or incomplete params: an error, nothing sent
    for bad in [
        json!({"kind": "dataverse"}),
        json!({"kind": "dataverse", "server": ""}),
        json!({"kind": "dataverse", "server": 7}),
        json!({"kind": "dataverse", "server": "https://org.crm.dynamics.com/"}),
        json!({"kind": "dataverse", "server": format!("{key}\\inst")}),
        json!({"kind": "dataverse", "server": "x".repeat(70_000)}),
        json!({"kind": "dataverse", "server": key, "database": "db"}),
        json!({"kind": "dataverse", "server": key, "query": "DELETE FROM account"}),
    ] {
        assert!(s.execute("source.navigate", &bad).is_err(), "{bad}");
    }
    run(
        &mut s,
        "source.credentials",
        json!({"server": key, "user": "reader", "password": "pw"}),
    );
    let e = s.execute("source.navigate", &navigate).unwrap_err();
    assert!(e.contains("Microsoft Entra ID"), "{e}");
    assert!(srv.seen().auth.is_empty());

    let started = run(
        &mut s,
        "source.sign_in",
        sign_in_params(&p, json!({"server": key, "scope": SCOPE, "remember": false})),
    );
    assert_eq!(
        fake_provider::browse(started["authorize_url"].as_str().unwrap()).unwrap(),
        200
    );
    let r = settled(&mut s, "sqlserver", &key);
    assert_eq!(r["sign_in"]["state"], "signed_in", "{r}");
    let nav = run(&mut s, "source.navigate", navigate);
    assert_eq!(nav["kind"], "dataverse");
    assert_eq!(nav["allow_connectors"], json!(["sqlserver"]));
    assert_eq!(nav["items"][0]["name"], "account", "{nav}");
    let m = nav["items"][0]["m"].as_str().unwrap();
    assert!(
        m.contains(&format!("CommonDataService.Database(\"{key}\")"))
            && m.contains("{[Schema=\"dbo\",Item=\"account\"]}[Data]"),
        "{m}"
    );
    let v = run(
        &mut s,
        "query.preview",
        json!({"expression": m, "allow_connectors": ["sqlserver"]}),
    );
    assert_eq!(v["rows"], json!([["Contoso"]]), "{v}");
    assert!(srv.seen().auth.iter().all(|a| a == "token"));
}

#[test]
fn web_sign_in_with_a_device_code_sends_a_bearer_token() {
    let p = Arc::new(fake_provider::start().unwrap());
    let p2 = Arc::clone(&p);
    let srv = bicraft_webdata::fake::start(Arc::new(move |r, base| {
        let scope = format!("{base}/.default");
        let ok = r
            .header("authorization")
            .and_then(|h| h.strip_prefix("Bearer "))
            .is_some_and(|t| p2.valid(t, &scope));
        if ok {
            bicraft_webdata::fake::Reply::new(200, "text/csv", "id,name\n1,Ann\n")
        } else {
            bicraft_webdata::fake::Reply::status(401)
        }
    }))
    .unwrap();
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    let site = srv.url("/reports");
    let m = format!("Csv.Document(Web.Contents(\"{}\"))", srv.url("/reports/data.csv"));
    let preview = |s: &mut Session| {
        s.execute(
            "query.preview",
            &json!({"expression": m, "allow_connectors": ["web"]}),
        )
    };
    assert!(preview(&mut s).unwrap_err().contains("401"));
    let started = run(
        &mut s,
        "source.sign_in",
        sign_in_params(&p, json!({"url": site, "flow": "device", "remember": false})),
    );
    assert_eq!(started["state"], "pending", "{started}");
    assert!(
        started["verification_uri"]
            .as_str()
            .unwrap()
            .ends_with("/devicelogin")
    );
    assert!(p.approve(started["user_code"].as_str().unwrap()));
    let r = settled(&mut s, "web", &bicraft_webdata::auth::normalize(&site));
    assert_eq!(r["sign_in"]["state"], "signed_in", "{r}");
    let v = preview(&mut s).unwrap();
    assert!(v["rows"].to_string().contains("Ann"), "{v}");
    // not remembered when asked so
    assert!(store.is_empty());
}

#[test]
fn sign_in_refusals_name_what_is_missing() {
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    for (p, want) in [
        (json!({"server": "db.example"}), "`client_id`"),
        (
            json!({"server": "db.example", "client_id": "x", "flow": "carrier pigeon"}),
            "flow",
        ),
        (
            json!({"server": "db.example", "client_id": "x", "authority": "http://login.example"}),
            "https",
        ),
        (
            json!({"server": "db.example", "client_id": "x", "tenant": "a/b"}),
            "tenant",
        ),
        (
            json!({"server": "db.example", "client_id": "x", "wait": 9999}),
            "wait",
        ),
        (json!({"url": "ftp://x/y", "client_id": "x"}), ""),
        (json!({"kind": "sqlserver", "client_id": "x"}), "server"),
    ] {
        let e = s.execute("source.sign_in", &p).unwrap_err();
        assert!(e.contains(want), "{p}: {e}");
    }
    assert_eq!(
        run(&mut s, "source.sign_out", json!({"server": "db.example"}))["signed_out"],
        false
    );
    // server mode: refused, as credentials are
    let dir = crate::tempdir::TempDir::new("engine-signin-server");
    let mut server = Session::server(bicraft_engine::ServerConfig::new(dir.path()).unwrap());
    assert!(
        server
            .execute("source.sign_in", &json!({"server": "db.example"}))
            .is_err()
    );
    assert!(
        server
            .execute("source.sign_out", &json!({"server": "db.example"}))
            .is_err()
    );
}

/// FHIR: `source.sign_in {kind: fhir, url}` asks for a token whose audience is the server's base
/// URL (scope `<base URL>/user_impersonation`, Learn's FHIR connector page); once signed in, the
/// connector sends that token to that server, and none to another server read anonymously.
#[test]
fn fhir_sign_in_asks_for_the_servers_audience_and_sends_its_token_there_only() {
    use bicraft_engine::FhirSettings;
    use bicraft_fhir::fake as fhir_fake;
    let p = Arc::new(fake_provider::start().unwrap());
    let patients = || vec![json!({"resourceType": "Patient", "id": "a", "gender": "female"})];
    let signed = fhir_fake::start(fhir_fake::Script::new(None, &["Patient"], patients())).unwrap();
    let other = fhir_fake::start(fhir_fake::Script::new(None, &["Patient"], patients())).unwrap();
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    s.fhir_settings = Some(FhirSettings {
        encrypt: false,
        page_size: None,
        ..FhirSettings::default()
    });
    let url = signed.url();
    let started = run(
        &mut s,
        "source.sign_in",
        sign_in_params(&p, json!({"kind": "fhir", "url": format!("{url}/")})),
    );
    assert_eq!(
        (started["kind"].as_str(), started["source"].as_str()),
        (Some("fhir"), Some(url.as_str())),
        "{started}"
    );
    assert_eq!(
        fake_provider::browse(started["authorize_url"].as_str().unwrap()).unwrap(),
        200
    );
    let r = settled(&mut s, "fhir", &url);
    assert_eq!(
        (r["sign_in"]["state"].as_str(), r["credential"].as_str()),
        (Some("signed_in"), Some("organizational")),
        "{r}"
    );
    let read = |s: &mut Session, url: &str| {
        run(
            s,
            "query.preview",
            json!({
                "expression": format!("Fhir.Contents(\"{url}\", null){{[Name=\"Patient\"]}}[Data]"),
                "allow_connectors": ["fhir"],
            }),
        )
    };
    assert_eq!(read(&mut s, &url)["rows"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        read(&mut s, &other.url())["rows"].as_array().map(Vec::len),
        Some(1)
    );
    // the token's audience is the server's base URL, and it went to that server only
    let scope = format!("{url}/user_impersonation");
    let asked = signed.requests();
    assert!(
        !asked.is_empty()
            && asked
                .iter()
                .all(|q| q.token.as_deref().is_some_and(|t| p.valid(t, &scope))),
        "{asked:?}"
    );
    assert!(other.requests().iter().all(|q| !q.bearer));
    let shown = format!("{started} {r} {:?}", s.sign_ins);
    assert!(p.issued().iter().all(|t| !shown.contains(t.as_str())));
}

/// `source.proxy`: the choice is kept with the sign-ins, its password is in no answer, and another proxy
/// never gets it.
#[test]
fn the_networks_proxy_is_kept_with_the_sign_ins() {
    // (the setting is the process's: hosts of these tests are on loopback, which no proxy is asked for)
    let store = Arc::new(MemoryStore::default());
    let mut s = session(&store);
    let set = |s: &mut Session, p: Value| run(s, "source.proxy", p);
    let first = json!({"address": "proxy.example.test:3128", "except": "in.example.test",
        "user": "jane", "password": "hunter2"});
    let r = set(&mut s, first);
    assert_eq!(
        (&r["mode"], &r["remembered"]),
        (&json!("address"), &json!(true)),
        "{r}"
    );
    assert_eq!(
        r["proxies"][0]["address"], "http://proxy.example.test:3128",
        "{r}"
    );
    assert!(!r.to_string().contains("hunter2"), "{r}");
    assert!(store.contains_bytes("hunter2"));
    let sent = |to: &str| {
        let now = bicraft_env::proxy::current().unwrap();
        let login = now.of(true, to).and_then(|p| p.login.clone());
        login.map(|l| l.password)
    };
    assert_eq!(sent("a.example.test").as_deref(), Some("hunter2"));
    assert_eq!(sent("db.in.example.test"), None);

    // the hosts change, the password stays; another address does not get it
    let same = json!({"address": "http://proxy.example.test:3128", "user": "jane"});
    set(&mut s, same);
    assert_eq!(sent("db.in.example.test").as_deref(), Some("hunter2"));
    let r = set(
        &mut s,
        json!({"address": "http://other.example.test:3128", "user": "jane"}),
    );
    assert_eq!(r["proxies"][0]["password_set"], false, "{r}");
    assert_eq!(sent("a.example.test").as_deref(), Some(""));

    for bad in [
        json!({"address": "http://jane:hunter2@proxy.example.test:3128"}),
        json!({"address": "socks4://proxy.example.test:1080"}),
        json!({"password": "hunter2"}),
        json!({"mode": "none", "address": "http://proxy.example.test:3128"}),
    ] {
        let e = s.execute("source.proxy", &bad).unwrap_err().to_string();
        assert!(!e.contains("hunter2"), "{bad}: {e}");
    }
    let r = set(&mut s, json!({"mode": "none"}));
    assert_eq!((&r["mode"], &r["proxies"]), (&json!("none"), &json!([])), "{r}");
    let r = set(&mut s, json!({"mode": "environment"}));
    assert_eq!(
        (&r["mode"], &r["remembered"]),
        (&json!("environment"), &json!(false)),
        "{r}"
    );
    assert!(store.is_empty());
}
