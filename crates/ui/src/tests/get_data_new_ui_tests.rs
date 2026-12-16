//! Get data › Oracle database, IBM Netezza, Starburst (Microsoft Entra ID), Azure Cosmos DB v2,
//! Dynamics 365 Business Central (on-premises), Active Directory, Amazon S3 and OLE DB (G21, G58)
//! through the accessibility tree, on an engine session whose connectors talk to the scripted
//! fakes of `bicraft-oracle`, `bicraft-postgres`, `bicraft-trino`, `bicraft-cosmosdb`,
//! `bicraft-webdata`, `bicraft-ldap`, `bicraft-amazons3` and `bicraft-sqlserver` (never a real
//! server): each entry's fields, Connect storing the credential typed (kept out of the history)
//! then running `source.navigate` with the entry's kind, the function the Navigator's items
//! write, a preview and Load.

use std::path::Path;
use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::get_data_ui_tests::{
    click, count_sent, has_table, item_m, last_sent, listed, open_folders, preview_rows, previewed, session,
    sql_answer, starburst_answer, text_input, tree_item, type_into, until,
};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// The app on the tests' model, on the Home tab; `setup` points the session's connectors at the
/// fakes.
fn new_app(lang: &str, setup: impl Fn(&mut bicraft_engine::Session) + 'static) -> Harness<'static, App> {
    let make = move || {
        let mut s = session();
        setup(&mut s);
        s
    };
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().loaded.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h.state_mut().ribbon_tab = RTab::Home;
    steps(&mut h, 3);
    h
}

/// Whether a parameter the app sent holds `secret` (the history keeps none).
fn secret_kept(h: &Harness<'_, App>, secret: &str) -> bool {
    h.state()
        .sent
        .iter()
        .any(|c| c.params.to_string().contains(secret))
}

/// Whether a field labelled `label` is in the gallery.
fn has_field(h: &Harness<'_, App>, label: &str) -> bool {
    h.query_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label))
        .is_some()
}

fn password_field(h: &Harness<'_, App>, label: &str) {
    h.get_by(|n| n.role() == Role::PasswordInput && n.label().as_deref() == Some(label));
}

/// Checks the item `name` (its check box beside the preview), runs Load and waits for `table`.
fn load(h: &mut Harness<'_, App>, name: &str, table: &str) {
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some(&*format!("Load {name}")))
        .click();
    steps(h, 3);
    click(h, "Load");
    until(h, "the table is in the model", |a| has_table(a, table));
}

const ORACLE_USER: &str = "REPORTER";
/// The fake Oracle server's password: a test value, no secret.
const ORACLE_PASSWORD: &str = "ui-fake-oracle-pw";

fn oracle_answer(q: &str) -> bicraft_oracle::fake::Reply {
    use bicraft_oracle::fake::{Col, Reply};
    use bicraft_oracle::types::ora;
    if q == bicraft_oracle::sql::objects() {
        let c = |n: &str| Col::new(n, ora::VARCHAR);
        return Reply::rows(
            &[c("OWNER"), c("TABLE_NAME"), c("KIND")],
            &[
                &[Some("SHOP"), Some("ORDERS"), Some("TABLE")],
                &[Some("SHOP"), Some("RECENT"), Some("VIEW")],
            ],
        );
    }
    let cols = [Col::new("ID", ora::VARCHAR), Col::new("QTY", ora::BINARY_DOUBLE)];
    if q.ends_with(" WHERE 1 = 0") && q.contains("FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[]);
    }
    if q.starts_with("SELECT \"ID\", \"QTY\" FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[&[Some("a"), Some("3")], &[Some("b"), Some("5")]]);
    }
    Reply::error(942, "ORA-00942: table or view does not exist")
}

/// Get data › Oracle database: a server and a login, no database; Connect stores the login
/// (`source.credentials {kind: oracle}`, the password out of the history and the field emptied),
/// lists the schemas' tables and views through `source.navigate {kind: oracle}`, each an
/// `Oracle.Database(server)` query that previews and loads with the Oracle connector.
#[test]
fn the_oracle_entry_signs_in_lists_and_loads() {
    use bicraft_oracle::fake::{self, Script};
    let srv = fake::start(Script::new(ORACLE_USER, ORACLE_PASSWORD, Arc::new(oracle_answer))).unwrap();
    let mut h = new_app("en-US", |s| {
        s.oracle_settings = Some(bicraft_engine::OracleSettings {
            extra_roots: bicraft_oracle::tls::pem_certificates(bicraft_oracle::fake::CA_PEM).unwrap(),
            ..bicraft_engine::OracleSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Oracle database");
    h.get_by_label("Oracle user");
    assert!(!has_field(&h, "Database"), "Oracle.Database takes no database");
    h.get_by(|n| n.role() == Role::MultilineTextInput && n.label().as_deref() == Some("SQL statement"));
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    let server = srv.server(false);
    type_into(&mut h, "Server", &server);
    type_into(&mut h, "User name", ORACLE_USER);
    password_field(&h, "Password");
    type_into(&mut h, "Password", ORACLE_PASSWORD);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the login");
    assert_eq!(
        (c["kind"].as_str(), c["server"].as_str(), c["user"].as_str()),
        (Some("oracle"), Some(server.as_str()), Some(ORACLE_USER)),
        "{c}"
    );
    assert!(c["password"].is_null(), "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "oracle", "server": server})
    );
    let m = item_m(h.state(), "SHOP.ORDERS");
    assert!(
        m.contains(&format!("Oracle.Database(\"{server}\")"))
            && m.contains(r#"{[Schema="SHOP",Item="ORDERS"]}[Data]"#),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("SHOP.ORDERS  (table)"))
        .click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["oracle"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, "SHOP.ORDERS", "SHOP ORDERS");
    assert!(!secret_kept(&h, ORACLE_PASSWORD));
    assert!(srv.seen().logins.iter().all(|u| u == ORACLE_USER));
}

const NZ_USER: &str = "reporter";
/// The fake Netezza server's password: a test value, no secret.
const NZ_PASSWORD: &str = "ui-fake-netezza-pw";

fn netezza_answer(q: &str) -> bicraft_postgres::fake::netezza::Reply {
    use bicraft_postgres::fake::netezza::{Col, Reply};
    if q == bicraft_postgres::sql::NETEZZA_OBJECTS {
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

/// Get data › IBM Netezza: a server, a database and a login, no SQL statement; Connect stores the
/// login (`source.credentials {kind: netezza}`) and lists the database through `source.navigate
/// {kind: netezza}`, each item a `Netezza.Database(server, database)` query that previews and
/// loads with the Netezza connector.
#[test]
fn the_netezza_entry_signs_in_lists_and_loads() {
    use bicraft_postgres::fake::netezza::{self as nzfake, Script};
    let srv = nzfake::start(Script::new(NZ_USER, NZ_PASSWORD, Arc::new(netezza_answer))).unwrap();
    let mut h = new_app("en-US", |s| {
        s.pg_settings = Some(bicraft_engine::PgSettings {
            extra_roots: bicraft_postgres::tls::pem_certificates(bicraft_postgres::fake::CA_PEM).unwrap(),
            ..bicraft_engine::PgSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "IBM Netezza");
    h.get_by_label("Netezza user");
    assert!(!has_field(&h, "SQL statement"));
    let server = srv.server();
    type_into(&mut h, "Server", &server);
    assert!(
        h.get_by_label("Connect").accesskit_node().is_disabled(),
        "a database is needed"
    );
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", NZ_USER);
    type_into(&mut h, "Password", NZ_PASSWORD);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the login");
    assert_eq!(
        (c["kind"].as_str(), c["user"].as_str()),
        (Some("netezza"), Some(NZ_USER)),
        "{c}"
    );
    assert!(c["password"].is_null(), "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "netezza", "server": server, "database": "shop"})
    );
    let m = item_m(h.state(), "ADMIN.ORDERS");
    assert!(
        m.contains(&format!("Netezza.Database(\"{server}\", \"shop\")")),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("ADMIN.ORDERS  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, "ADMIN.ORDERS", "ADMIN ORDERS");
    assert!(!secret_kept(&h, NZ_PASSWORD));
}

/// A throwaway access token the fake coordinator accepts: no secret.
const STARBURST_TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.e30.ui-entra";

/// Get data › Starburst (Microsoft Entra ID): the Starburst fields with an access token instead
/// of a login; Connect stores the token (`source.credentials {kind: starburst, authentication:
/// token}`, out of the history, the field emptied), lists every catalog through `source.navigate
/// {kind: starburst_entra}`, each item a `StarburstAad.Contents(host, port)` query, and a table
/// previews and loads with the bearer token alone.
#[test]
fn the_starburst_entra_entry_signs_in_with_a_token_and_loads() {
    use bicraft_trino::fake::{self, Script};
    let mut script = Script::new("reader", "unused-password", Arc::new(starburst_answer));
    script.token = Some(STARBURST_TOKEN.into());
    let srv = fake::start(script).unwrap();
    let port = srv.port();
    let mut h = new_app("en-US", |s| {
        s.starburst_settings = Some(bicraft_engine::StarburstSettings {
            encrypt: false,
            password_over_http: true,
            ..bicraft_engine::StarburstSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Starburst (Microsoft Entra ID)");
    h.get_by_label("Microsoft Entra ID");
    assert!(!has_field(&h, "User name") && !has_field(&h, "SQL statement"));
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Catalog"));
    password_field(&h, "Access token");
    let server = format!("127.0.0.1:{port}");
    type_into(&mut h, "Server", &server);
    type_into(&mut h, "Access token", STARBURST_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["authentication"].as_str(),
            c["server"].as_str()
        ),
        (Some("starburst"), Some("token"), Some(server.as_str())),
        "{c}"
    );
    assert!(c["token"].is_null(), "the history keeps no token: {c}");
    assert!(
        h.state()
            .cmd
            .get_data
            .as_ref()
            .is_some_and(|d| d.sql.password.is_empty())
    );
    until(&mut h, "the items", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "starburst_entra", "server": server})
    );
    let m = item_m(h.state(), "tpch.sf1.orders");
    assert!(
        m.contains(&format!("StarburstAad.Contents(\"127.0.0.1\", {port})")),
        "{m}"
    );
    open_folders(&mut h, &["tpch", "sf1"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, "tpch.sf1.orders", "orders");
    assert!(!secret_kept(&h, STARBURST_TOKEN));
    let seen = srv.seen();
    let signed: Vec<_> = seen
        .requests
        .iter()
        .filter(|r| r.authorization == Some(true))
        .collect();
    assert!(
        !signed.is_empty() && signed.iter().all(|r| r.bearer && r.user.is_empty()),
        "{:?}",
        seen.requests
    );
}

/// The fake Cosmos DB account's key: "the UI test's fake Cosmos DB v2 key" in base64, no secret.
const COSMOS_KEY: &str = "dGhlIFVJIHRlc3QncyBmYWtlIENvc21vcyBEQiB2MiBrZXk=";

/// Get data › Azure Cosmos DB v2: the account's URL and key, no database; Connect stores the key
/// (`source.credentials {kind: cosmosdb}`, out of the history) and lists every database's
/// containers through `source.navigate {kind: cosmosdb_v2}`, each a `CosmosDB.Contents(url)`
/// query whose documents' properties are columns: it previews and loads.
#[test]
fn the_cosmos_db_v2_entry_stores_the_key_and_loads_a_container() {
    use bicraft_cosmosdb::fake::{self, Script};
    let srv = fake::start(Script::new(
        COSMOS_KEY,
        vec![(
            "Shop".into(),
            vec![
                (
                    "Orders".into(),
                    vec![
                        json!({"id": "1", "region": "North", "amount": 10}),
                        json!({"id": "2", "region": "South", "amount": 32.5}),
                    ],
                ),
                ("Customers".into(), vec![json!({"id": "c1", "name": "Ann"})]),
            ],
        )],
    ))
    .unwrap();
    let url = srv.url();
    let mut h = new_app("en-US", |s| {
        s.cosmosdb_settings = Some(bicraft_engine::CosmosDbSettings {
            encrypt: false,
            ..bicraft_engine::CosmosDbSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure Cosmos DB v2");
    assert!(!has_field(&h, "Database"));
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    type_into(&mut h, "URL", &url);
    password_field(&h, "Account key");
    type_into(&mut h, "Account key", COSMOS_KEY);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the key");
    assert_eq!(
        (c["kind"].as_str(), c["url"].as_str()),
        (Some("cosmosdb"), Some(url.as_str())),
        "{c}"
    );
    assert!(c["key"].is_null(), "{c}");
    until(&mut h, "the containers", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "cosmosdb_v2", "url": url})
    );
    let m = item_m(h.state(), "Shop.Orders");
    assert!(m.contains(&format!("CosmosDB.Contents(\"{url}\")")), "{m}");
    open_folders(&mut h, &["Shop"]);
    tree_item(&h, "Orders  (table)").click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["cosmosdb"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("region");
    load(&mut h, "Shop.Orders", "Orders");
    assert!(!secret_kept(&h, COSMOS_KEY));
    assert!(srv.seen().requests.iter().all(|r| r.authorized));
}

/// Get data › Dynamics 365 Business Central (on-premises): Dynamics NAV's fields; Connect waits
/// for the URL and the company, stores the Basic credential for the URL and lists the company's
/// web services through `source.navigate {kind: business_central_onprem}`, each a
/// `Dynamics365BusinessCentralOnPremises.Contents` query that previews and loads through OData.
#[test]
fn the_business_central_onprem_entry_signs_in_and_loads_a_web_service() {
    use bicraft_webdata::fake;
    let srv = fake::start_dynamics().unwrap();
    let url = srv.url("/nav/BC/ODataV4/");
    let mut h = new_app("en-US", |_| {});
    click(&mut h, "Get data");
    click(&mut h, "Dynamics 365 Business Central (on-premises)");
    type_into(&mut h, "URL", &url);
    assert!(
        h.get_by_label("Connect").accesskit_node().is_disabled(),
        "a company is needed"
    );
    type_into(&mut h, "Company", fake::NAV_COMPANY);
    type_into(&mut h, "User name", fake::NAV_USER);
    type_into(&mut h, "Password", fake::NAV_KEY);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the credential");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["authentication"].as_str(),
            c["url"].as_str()
        ),
        (Some("web"), Some("basic"), Some(url.as_str())),
        "{c}"
    );
    until(&mut h, "the web services", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "business_central_onprem", "url": url, "company": fake::NAV_COMPANY})
    );
    assert!(item_m(h.state(), "Customer").contains("Dynamics365BusinessCentralOnPremises.Contents("));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Customer  (table)"))
        .click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["odata"])
    );
    until(&mut h, "the preview", previewed);
    load(&mut h, "Customer", "Customer");
    assert!(!secret_kept(&h, fake::NAV_KEY));
}

const AD_USER: &str = "reader@contoso.test";
/// The fake LDAP server's password: a test value, no secret.
const AD_PASSWORD: &str = "ui-fake-ldap-pw-8";

/// Get data › Active Directory: a domain and an alternate credential; Connect stores it
/// (`source.credentials {kind: activedirectory}`, the password out of the history) and lists each
/// domain's object categories through `source.navigate {kind: activedirectory}`, each an
/// `ActiveDirectory.Domains(domain)` query; a category previews its objects.
#[test]
fn the_active_directory_entry_signs_in_and_lists_the_forest() {
    use bicraft_ldap::fake::{self, Script};
    let srv = fake::start(Script::forest(AD_USER, AD_PASSWORD)).unwrap();
    let port = srv.port;
    let domain = format!("127.0.0.1:{port}");
    let mut h = new_app("en-US", move |s| {
        s.activedirectory_settings = Some(bicraft_engine::ActiveDirectorySettings {
            extra_roots: bicraft_ldap::tls::pem_certificates(bicraft_ldap::fake::CA_PEM).unwrap(),
            servers: vec![("emea.contoso.test".into(), format!("127.0.0.1:{port}"))],
            ..bicraft_engine::ActiveDirectorySettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Active Directory");
    h.get_by_label("Alternate credentials");
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    type_into(&mut h, "Domain", &domain);
    type_into(&mut h, "User name", AD_USER);
    type_into(&mut h, "Password", AD_PASSWORD);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the credential");
    assert_eq!(
        (c["kind"].as_str(), c["domain"].as_str(), c["user"].as_str()),
        (Some("activedirectory"), Some(domain.as_str()), Some(AD_USER)),
        "{c}"
    );
    assert!(c["password"].is_null(), "{c}");
    until(&mut h, "the categories", |a| listed(a, 6));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "activedirectory", "domain": domain})
    );
    let m = item_m(h.state(), "contoso.test.person");
    assert!(
        m.contains(&format!("ActiveDirectory.Domains(\"{domain}\")"))
            && m.contains("{[Name=\"person\"]}[Data]"),
        "{m}"
    );
    open_folders(&mut h, &["contoso.test"]);
    tree_item(&h, "person  (table)").click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["activedirectory"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 3);
    // the objects' `Attributes` records are expanded in the Power Query editor first: Load says
    // so in the window
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load contoso.test.person"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    let problem = |a: &App| a.cmd.get_data.as_ref().and_then(|d| d.problem.clone());
    until(&mut h, "Load's answer", |a| problem(a).is_some());
    let said = problem(h.state()).unwrap_or_default();
    assert!(said.contains("`record` cannot be loaded"), "{said}");
    assert_eq!(
        last_sent(&h, "source.load").unwrap()["allow_connectors"],
        json!(["activedirectory"])
    );
    assert!(!secret_kept(&h, AD_PASSWORD));
}

// credentials of the fake S3 server only, not AWS's
const S3_KEY_ID: &str = "AKIAFAKES3UITEST0001";
const S3_SECRET: &str = "fake-s3-ui-secret/for+tests+only";

/// Get data › Amazon S3: Connect is on with no URL (the access key's buckets); the access key
/// goes to `source.credentials {kind: amazons3}` (the secret out of the history, the field
/// emptied), `source.navigate {kind: amazons3}` lists the buckets, each an
/// `AmazonS3.Storage(){[Name=…]}[Data]` folder table that previews and loads.
#[test]
fn the_amazon_s3_entry_stores_the_key_and_loads_a_bucket() {
    use bicraft_amazons3::fake::{self, Object, Script};
    let srv = fake::start(Script::new(
        S3_KEY_ID,
        S3_SECRET,
        vec![
            ("archive", Vec::new()),
            (
                "sales",
                vec![
                    Object::new("2026/notes.txt", b"hello"),
                    Object::new("total.csv", b"Region,Amount\nNorth,10\n"),
                ],
            ),
        ],
    ))
    .unwrap();
    let endpoint = srv.endpoint();
    let mut h = new_app("en-US", move |s| {
        s.amazons3_settings = Some(bicraft_engine::AmazonS3Settings {
            encrypt: false,
            endpoint: Some(endpoint.clone()),
            ..bicraft_engine::AmazonS3Settings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Amazon S3");
    password_field(&h, "Secret access key");
    password_field(&h, "Session token");
    assert!(!h.get_by_label("Connect").accesskit_node().is_disabled());
    type_into(&mut h, "Access key ID", S3_KEY_ID);
    type_into(&mut h, "Secret access key", S3_SECRET);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the key");
    assert_eq!(
        (c["kind"].as_str(), c["access_key_id"].as_str()),
        (Some("amazons3"), Some(S3_KEY_ID)),
        "{c}"
    );
    assert!(
        c["secret_access_key"].is_null() && c.get("url").is_none() && c.get("session_token").is_none(),
        "{c}"
    );
    assert!(
        h.state()
            .cmd
            .get_data
            .as_ref()
            .is_some_and(|d| d.other.password.is_empty())
    );
    until(&mut h, "the buckets", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "amazons3"})
    );
    assert!(item_m(h.state(), "sales").contains("AmazonS3.Storage()"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("sales  (file list)"))
        .click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["amazons3"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, "sales", "sales");
    assert!(!secret_kept(&h, S3_SECRET));
    assert!(srv.seen().requests.iter().all(|r| r.authorized));
}

/// Get data › OLE DB: a connection string naming a SQL Server provider and no credential field
/// (the SQL Server login the session holds for the server); Connect sends no credential and lists
/// the database's schemas then tables through `source.navigate {kind: oledb}`, each an
/// `OleDb.DataSource` query that previews and loads with the SQL Server connector.
#[test]
fn the_oledb_entry_lists_through_the_sql_server_connector_and_loads() {
    use bicraft_sqlserver::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "ui-fake-sql-pw",
        Arc::new(sql_answer),
    ))
    .unwrap();
    let server = srv.server();
    let held = server.clone();
    let mut h = new_app("en-US", move |s| {
        s.sql_settings = Some(bicraft_engine::SqlSettings {
            extra_roots: bicraft_sqlserver::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::SqlSettings::default()
        });
        // the login the SQL Server entry or Data source settings would have stored
        s.execute(
            "source.credentials",
            &json!({"kind": "sqlserver", "server": held, "user": "reader", "password": "ui-fake-sql-pw"}),
        )
        .unwrap();
    });
    click(&mut h, "Get data");
    click(&mut h, "OLE DB");
    assert!(!has_field(&h, "User name") && !has_field(&h, "Password"));
    h.get_by(|n| n.role() == Role::MultilineTextInput && n.label().as_deref() == Some("SQL statement"));
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    let cs = format!("Provider=MSOLEDBSQL;Data Source={server};Initial Catalog=Sales");
    type_into(&mut h, "Connection string", &cs);
    click(&mut h, "Connect");
    until(&mut h, "the items", |a| listed(a, 2));
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "oledb", "connection_string": cs})
    );
    let m = item_m(h.state(), "dbo.Orders");
    assert!(m.contains("OleDb.DataSource("), "{m}");
    open_folders(&mut h, &["dbo"]);
    tree_item(&h, "Orders  (table)").click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["sqlserver"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, "dbo.Orders", "Orders");
}

/// The new entries' fields are reached by keyboard: Tab moves egui's focus from Amazon S3's access
/// key id to its secret and session token, and from Starburst (Microsoft Entra ID)'s server to
/// its catalog.
#[test]
fn the_new_entries_fields_take_tab() {
    let mut h = new_app("en-US", |_| {});
    let focused = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label))
            .is_focused()
    };
    let tab = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::NONE, Key::Tab);
        steps(h, 2);
    };
    click(&mut h, "Get data");
    click(&mut h, "Amazon S3");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Access key ID"))
        .click();
    steps(&mut h, 2);
    assert!(focused(&h, "Access key ID"));
    tab(&mut h);
    assert!(focused(&h, "Secret access key"));
    tab(&mut h);
    assert!(focused(&h, "Session token"));
    click(&mut h, "Starburst (Microsoft Entra ID)");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Server"))
        .click();
    steps(&mut h, 2);
    tab(&mut h);
    assert!(focused(&h, "Catalog"));
}

/// The new entries' names and fields in French.
#[test]
fn the_new_entries_speak_french() {
    let mut h = new_app("fr-FR", |_| {});
    let field = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label));
    };
    click(&mut h, "Obtenir des données");
    click(&mut h, "Base de données Oracle");
    h.get_by_label("Utilisateur Oracle");
    field(&h, "Serveur");
    click(&mut h, "IBM Netezza");
    h.get_by_label("Utilisateur Netezza");
    field(&h, "Base de données");
    click(&mut h, "Starburst (Microsoft Entra ID)");
    field(&h, "Catalogue");
    field(&h, "Jeton d'accès");
    click(&mut h, "Azure Cosmos DB v2");
    field(&h, "Clé de compte");
    click(&mut h, "Dynamics 365 Business Central (local)");
    field(&h, "Société");
    click(&mut h, "Active Directory");
    field(&h, "Domaine");
    h.get_by_label("Autres informations d'identification");
    click(&mut h, "Amazon S3");
    field(&h, "ID de clé d'accès");
    field(&h, "Clé d'accès secrète");
    field(&h, "Jeton de session");
    click(&mut h, "OLE DB");
    field(&h, "Chaîne de connexion");
}
