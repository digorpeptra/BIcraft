//! Get data › SQL database in Fabric, Fabric SQL analytics endpoint, OneLake Files, Amazon Athena,
//! Delta Sharing, OpenSearch Project, Amazon OpenSearch Service, Elasticsearch and FHIR (G21, G58)
//! through the accessibility tree, on an engine session whose connectors talk to the scripted fakes
//! of `bicraft-sqlserver` (its TDS server and Fabric REST API), `bicraft-azstorage`,
//! `bicraft-athena`, `bicraft-deltasharing`, `bicraft-opensearch` (also in its Elasticsearch mode)
//! and `bicraft-fhir` (never a real service): each entry's fields,
//! Connect storing the credential typed (kept out of the history) then running `source.navigate`
//! with the entry's kind, the function the Navigator's items write, a preview and Load; and Data
//! source settings editing the Athena, Delta Sharing and OpenSearch credentials.

use std::path::Path;
use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::get_data_ui_tests::{
    click, count_sent, has_table, item_m, last_sent, listed, preview_rows, previewed, session, sql_answer,
    text_input, type_into, until,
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

fn connect_off(h: &Harness<'_, App>) -> bool {
    h.get_by_label("Connect").accesskit_node().is_disabled()
}

/// Checks the item `name` (its check box beside the preview), runs Load and waits for `table`.
fn load(h: &mut Harness<'_, App>, name: &str, table: &str) {
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some(&*format!("Load {name}")))
        .click();
    steps(h, 3);
    click(h, "Load");
    until(h, "the table is in the model", |a| has_table(a, table));
}

/// Picks `item` in the combo box labelled `combo`.
fn pick(h: &mut Harness<'_, App>, combo: &str, item: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).click();
    steps(h, 3);
    h.get_by_label(item).click();
    steps(h, 3);
}

// tokens of the fake Fabric API and TDS server only
const FABRIC_TOKEN: &str = "eyJ.ui-fabric-api-token.sig";
const FABRIC_SQL_TOKEN: &str = "eyJ.ui-fabric-sql-token.sig";

/// Get data › SQL database in Fabric and Fabric SQL analytics endpoint: no credential field (the
/// Microsoft Entra sign-in the session holds); Connect waits for both ids, sends no credential and
/// lists the database's tables through `source.navigate {kind: fabric_sql}`, each a
/// `FabricSql.Contents()` query that previews and loads with the SQL Server connector; the
/// analytics endpoint names a lakehouse and its type (`{kind: fabric_sql_analytics}`,
/// `OneLake.SqlAnalytics`).
#[test]
fn the_fabric_sql_entries_list_and_load_with_the_sign_in() {
    use bicraft_sqlserver::fake::{self, Script};
    use bicraft_sqlserver::fake_fabric::{self, Item};
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == FABRIC_SQL_TOKEN)),
        ..Script::new("unused", "unused-pw", Arc::new(sql_answer))
    })
    .unwrap();
    let endpoint = srv.server();
    let mut lake = Item::new("w-2", "Lakehouse", "lh-1", "Sales", &endpoint);
    lake.status = "Success".into();
    let api = fake_fabric::start(fake_fabric::Script::new(
        FABRIC_TOKEN,
        &[("w-2", "Retail")],
        vec![Item::new("w-2", "SQLDatabase", "sd-1", "Sales", &endpoint), lake],
    ))
    .unwrap();
    let api_url = api.api();
    let held = endpoint.clone();
    let mut h = new_app("en-US", move |s| {
        s.sql_settings = Some(bicraft_engine::SqlSettings {
            extra_roots: bicraft_sqlserver::tls::pem_certificates(fake::CA_PEM).unwrap(),
            fabric_api: api_url.clone(),
            ..bicraft_engine::SqlSettings::default()
        });
        // the tokens the Microsoft Entra sign-ins would have given
        let token = |t: &str| bicraft_engine::SqlCredential::AccessToken(bicraft_engine::SqlPassword::new(t));
        s.sql_credentials
            .set(bicraft_sqlserver::fabric::API_HOST, token(FABRIC_TOKEN));
        s.sql_credentials.set(&held, token(FABRIC_SQL_TOKEN));
    });
    click(&mut h, "Get data");
    click(&mut h, "SQL database in Fabric");
    for field in ["User name", "Password", "Access token"] {
        assert!(!has_field(&h, field), "{field}");
    }
    type_into(&mut h, "Workspace ID", "w-2");
    assert!(connect_off(&h), "a database id is needed");
    type_into(&mut h, "SQL database ID", "sd-1");
    click(&mut h, "Connect");
    until(&mut h, "the items", |a| listed(a, 2));
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "fabric_sql", "workspace": "w-2", "database": "sd-1"})
    );
    // a flat list of the database's tables and views, named as the database names them
    let m = item_m(h.state(), "Orders");
    assert!(
        m.contains("FabricSql.Contents(){[workspaceId=\"w-2\"]}[Data]{[sqlDatabaseId=\"sd-1\"]}[Data]"),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Orders  (table)"))
        .click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["sqlserver"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, "Orders", "Orders");

    click(&mut h, "Get data");
    click(&mut h, "Fabric SQL analytics endpoint");
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("Lakehouse"));
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("Warehouse"));
    type_into(&mut h, "Workspace ID", "w-2");
    type_into(&mut h, "Item name", "Sales");
    click(&mut h, "Connect");
    until(&mut h, "the endpoint's items", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "fabric_sql_analytics", "workspace": "w-2", "database": "Sales", "artifact_type": "Lakehouse"})
    );
    let m = item_m(h.state(), "Orders");
    assert!(
        m.contains("OneLake.SqlAnalytics(\"w-2\", \"Sales\", \"Lakehouse\")"),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Orders  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the endpoint's preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    assert!(!secret_kept(&h, FABRIC_TOKEN) && !secret_kept(&h, FABRIC_SQL_TOKEN));
    assert!(srv.seen().auth.iter().all(|a| a == "token"));
}

/// A Microsoft Entra token of the fake OneLake account: no secret.
const ONELAKE_TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.ui-onelake-token";
/// The token typed in the entry: no secret either.
const ONELAKE_TYPED: &str = "eyJ0eXAiOiJKV1QifQ.ui-onelake-typed";

/// Get data › OneLake Files: a path and an access token; Connect stores the token as the Azure
/// Storage account `onelake`'s (`source.credentials {kind: azurestorage, account: onelake,
/// authentication: token}`, out of the history, the field emptied), lists the folder through
/// `source.navigate {kind: onelake, path}` over `OneLake.Contents(path)`, and its CSV files,
/// appended, preview and load with the Azure Storage connector. The fake account is addressed
/// by its loopback URL, under which the session holds its token (as a sign-in would): the token
/// typed is kept under `onelake`, the real endpoint's account.
#[test]
fn the_onelake_entry_stores_the_token_and_loads_the_csv_files() {
    use bicraft_azstorage::fake::{self, Blob, Script};
    let srv = fake::start(Script::new(
        "onelake",
        "dGhlIFVJIHRlc3QncyBmYWtlIG9uZWxha2Uga2V5",
        ONELAKE_TOKEN,
        vec![(
            "ws-sales".into(),
            vec![
                Blob::new(
                    "Orders.Lakehouse/Files/sales.csv",
                    b"Region,Amount\r\nNorth,10\r\nSouth,32\r\n",
                    "text/csv",
                ),
                Blob::new(
                    "Orders.Lakehouse/Tables/t/part.parquet",
                    b"PAR1",
                    "application/octet-stream",
                ),
            ],
        )],
    ))
    .unwrap();
    let account = srv.account_url();
    let mut h = new_app("en-US", move |s| {
        s.azstorage_settings = Some(bicraft_engine::AzStorageSettings {
            encrypt: false,
            onelake_url: account.clone(),
            ..bicraft_engine::AzStorageSettings::default()
        });
        s.execute(
            "source.credentials",
            &json!({"kind": "azurestorage", "account": account, "authentication": "token", "token": ONELAKE_TOKEN}),
        )
        .unwrap();
    });
    click(&mut h, "Get data");
    click(&mut h, "OneLake Files");
    password_field(&h, "Access token");
    assert!(connect_off(&h));
    let path = "/ws-sales/Orders.Lakehouse/Files";
    type_into(&mut h, "Path", path);
    type_into(&mut h, "Access token", ONELAKE_TYPED);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["account"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("azurestorage"), Some("onelake"), Some("token")),
        "{c}"
    );
    assert!(c["token"].is_null(), "the history keeps no token: {c}");
    assert!(
        h.state()
            .cmd
            .get_data
            .as_ref()
            .is_some_and(|d| d.service.secret.is_empty())
    );
    until(&mut h, "the items", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "onelake", "path": path})
    );
    let combined = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.items.iter().find(|i| i.kind == "Combined"))
        .map(|i| i.name.clone())
        .expect("the CSV files appended");
    assert!(
        item_m(h.state(), &combined).contains(&format!("OneLake.Contents(\"{path}\")")),
        "{combined}"
    );
    h.get_by(|n| {
        n.role() == Role::Button
            && n.label()
                .is_some_and(|l| l.starts_with(&format!("{combined}  (")))
    })
    .click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["azurestorage"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, &combined, &combined);
    assert!(!secret_kept(&h, ONELAKE_TYPED));
    assert!(
        srv.seen()
            .requests
            .iter()
            .all(|r| r.authorized && r.auth == "token")
    );
}

// credentials of the fake Athena endpoint only, not AWS's
const ATHENA_KEY_ID: &str = "AKIAFAKEATHENAUITEST1";
const ATHENA_SECRET: &str = "fake-athena-ui-secret/for+tests+only";
const ATHENA_DSN_SECRET: &str = "wrong-athena-ui-dsn-secret";

/// An Athena endpoint holding `AwsDataCatalog.sales.orders`, and a DSN `Shop` that reaches it with
/// a wrong key of its own, written in an `odbc.ini` under the test's own folder.
fn athena() -> (bicraft_athena::fake::FakeServer, std::path::PathBuf) {
    use bicraft_athena::fake::{self, Column, Script, Table};
    let orders = Table {
        name: "orders".into(),
        columns: vec![
            Column::typed("region", "string", "varchar"),
            Column::new("amount", "bigint"),
        ],
        rows: vec![
            vec![Some("North".into()), Some("10".into())],
            vec![Some("South".into()), Some("32".into())],
        ],
        ..Table::default()
    };
    let srv = fake::start(Script::new(
        ATHENA_KEY_ID,
        ATHENA_SECRET,
        vec![("AwsDataCatalog".into(), vec![("sales".into(), vec![orders])])],
    ))
    .unwrap();
    // one folder per fake endpoint (its port is in its address)
    let port: String = srv.endpoint().chars().filter(char::is_ascii_digit).collect();
    let dir = std::env::temp_dir().join(format!("bicraft-ui-athena-{}-{port}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let ini = dir.join("odbc.ini");
    std::fs::write(
        &ini,
        format!(
            "[Shop]\nAwsRegion=us-east-1\nAuthenticationType=IAM Credentials\nUID={ATHENA_KEY_ID}\nPWD={ATHENA_DSN_SECRET}\nEndpointOverride={}\n",
            srv.endpoint()
        ),
    )
    .unwrap();
    (srv, ini)
}

fn athena_settings(ini: &Path) -> bicraft_engine::AmazonAthenaSettings {
    bicraft_engine::AmazonAthenaSettings {
        encrypt: false,
        odbc_ini: Some(ini.to_path_buf()),
        poll_interval: std::time::Duration::from_millis(1),
        ..bicraft_engine::AmazonAthenaSettings::default()
    }
}

/// Get data › Amazon Athena: a DSN and an access key that replaces the DSN's own (wrong) one;
/// Connect stores it (`source.credentials {kind: amazonathena, dsn}`, the secret out of the
/// history and the field emptied), lists the catalogs' tables through `source.navigate {kind:
/// amazonathena, dsn}`, each an `AmazonAthena.Databases(dsn)` query that previews and loads with
/// every request signed by the key typed.
#[test]
fn the_athena_entry_signs_with_the_key_typed_and_loads() {
    let (srv, ini) = athena();
    let settings = athena_settings(&ini);
    let mut h = new_app("en-US", move |s| {
        s.amazonathena_settings = Some(settings.clone());
    });
    click(&mut h, "Get data");
    click(&mut h, "Amazon Athena");
    password_field(&h, "Secret access key");
    password_field(&h, "Session token");
    assert!(connect_off(&h), "a DSN is needed");
    type_into(&mut h, "DSN", "Shop");
    type_into(&mut h, "Access key ID", ATHENA_KEY_ID);
    type_into(&mut h, "Secret access key", ATHENA_SECRET);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the key");
    assert_eq!(
        (c["kind"].as_str(), c["dsn"].as_str(), c["access_key_id"].as_str()),
        (Some("amazonathena"), Some("Shop"), Some(ATHENA_KEY_ID)),
        "{c}"
    );
    assert!(
        c["secret_access_key"].is_null() && c.get("session_token").is_none(),
        "{c}"
    );
    assert!(
        h.state()
            .cmd
            .get_data
            .as_ref()
            .is_some_and(|d| d.service.secret.is_empty())
    );
    until(&mut h, "the tables", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "amazonathena", "dsn": "Shop"})
    );
    let m = item_m(h.state(), "AwsDataCatalog.sales.orders");
    assert!(m.contains("AmazonAthena.Databases(\"Shop\")"), "{m}");
    // the one table comes checked and previewed
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["amazonathena"])
    );
    assert_eq!(preview_rows(h.state()), 2);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    assert!(!secret_kept(&h, ATHENA_SECRET));
    assert!(srv.seen().requests.iter().all(|r| r.authorized));
    let _ = std::fs::remove_dir_all(ini.parent().unwrap_or(&ini));
}

/// The fake sharing server's token only.
const DELTA_TOKEN: &str = "fake-delta-sharing-ui-token";

/// A Parquet file of `orders` with the ids `ids`.
fn orders_file(name: &str, ids: &[i64]) -> bicraft_deltasharing::fake::File {
    use bicraft_parquet::write;
    let bytes = write::File::new()
        .column(write::Column::int64("Id", ids.iter().map(|i| Some(*i)).collect()))
        .column(write::Column::double(
            "Amount",
            ids.iter().map(|i| Some(*i as f64 * 10.0)).collect(),
        ))
        .to_bytes();
    bicraft_deltasharing::fake::File::new(name, bytes)
}

/// Get data › Delta Sharing: the server's URL, an optional share and the bearer token; Connect
/// stores the token (`source.credentials {kind: deltasharing, url}`, out of the history), lists
/// the share's tables through `source.navigate {kind: deltasharing, url, share}`, each a
/// `DeltaSharing.Contents(url)` query whose Parquet files preview and load.
#[test]
fn the_delta_sharing_entry_stores_the_token_and_loads_a_table() {
    use bicraft_deltasharing::fake::{self, Script, Table};
    let orders = Table::new(
        "sales",
        "eu",
        "orders",
        &[("Id", "long"), ("Region", "string"), ("Amount", "double")],
    )
    .partitioned_by("Region")
    .file(orders_file("a.parquet", &[1, 2]).partition("Region", Some("North")))
    .file(orders_file("b.parquet", &[3]).partition("Region", Some("South")));
    let srv = fake::start(Script::new(
        DELTA_TOKEN,
        vec![orders, Table::new("hr", "people", "staff", &[("Id", "long")])],
    ))
    .unwrap();
    let url = srv.endpoint();
    let mut h = new_app("en-US", |s| {
        s.deltasharing_settings = Some(bicraft_engine::DeltaSharingSettings {
            encrypt: false,
            ..bicraft_engine::DeltaSharingSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Delta Sharing");
    password_field(&h, "Bearer token");
    assert!(connect_off(&h));
    type_into(&mut h, "URL", &url);
    type_into(&mut h, "Share", "sales");
    type_into(&mut h, "Bearer token", DELTA_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (c["kind"].as_str(), c["url"].as_str()),
        (Some("deltasharing"), Some(url.as_str())),
        "{c}"
    );
    assert!(c["token"].is_null(), "{c}");
    until(&mut h, "the share's table", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "deltasharing", "url": url, "share": "sales"})
    );
    let m = item_m(h.state(), "sales.eu.orders");
    assert!(m.contains(&format!("DeltaSharing.Contents(\"{url}\")")), "{m}");
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["deltasharing"])
    );
    assert_eq!(preview_rows(h.state()), 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    assert!(!secret_kept(&h, DELTA_TOKEN));
}

// credentials of the fake OpenSearch cluster only
const OS_USER: &str = "reader";
const OS_PASSWORD: &str = "os-ui-pass-for-tests";
const OS_KEY_ID: &str = "AKIAFAKEOSUITEST0001";
const OS_SECRET: &str = "fake-opensearch-ui-secret";

fn opensearch(auth: bicraft_opensearch::fake::Auth) -> bicraft_opensearch::fake::FakeServer {
    use bicraft_opensearch::fake::{self, Index, Script};
    let rows: Vec<Vec<serde_json::Value>> = (1..=5)
        .map(|i: i64| vec![json!(format!("North{i}")), json!(i * 10)])
        .collect();
    fake::start(Script::new(
        vec![Index::new(
            "orders",
            &[("region", "keyword"), ("amount", "long")],
            &rows,
        )],
        auth,
    ))
    .unwrap()
}

fn opensearch_session(s: &mut bicraft_engine::Session) {
    s.opensearch_settings = Some(bicraft_engine::OpenSearchSettings {
        credentials_over_http: true,
        fetch_size: 2,
        ..bicraft_engine::OpenSearchSettings::default()
    });
}

/// Get data › OpenSearch Project: a server, a port, SSL off and a Basic credential; Connect stores
/// it (`source.credentials {kind: opensearch, authentication: basic}`, the password out of the
/// history), lists the indexes through `source.navigate {kind: opensearch, server, port, use_ssl}`,
/// each an `OpenSearchProject.Contents` query that previews across cursor pages and loads.
#[test]
fn the_opensearch_entry_signs_in_with_basic_and_loads_an_index() {
    let srv = opensearch(bicraft_opensearch::fake::Auth::Basic {
        user: OS_USER.into(),
        password: OS_PASSWORD.into(),
    });
    let port = srv.port();
    let mut h = new_app("en-US", opensearch_session);
    click(&mut h, "Get data");
    click(&mut h, "OpenSearch Project");
    assert!(connect_off(&h));
    // anonymous by default: no credential field
    assert!(!has_field(&h, "User name") && !has_field(&h, "Password"));
    type_into(&mut h, "Server", "127.0.0.1");
    type_into(&mut h, "Port", &port.to_string());
    let ssl = h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Encrypted (SSL)"));
    assert!(
        ssl.accesskit_node()
            .toggled()
            .is_some_and(|t| t == egui::accesskit::Toggled::True)
    );
    ssl.click();
    steps(&mut h, 3);
    pick(&mut h, "Authentication", "Basic");
    type_into(&mut h, "User name", OS_USER);
    type_into(&mut h, "Password", OS_PASSWORD);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the credential");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["server"].as_str(),
            c["authentication"].as_str(),
            c["user"].as_str()
        ),
        (
            Some("opensearch"),
            Some("127.0.0.1"),
            Some("basic"),
            Some(OS_USER)
        ),
        "{c}"
    );
    assert!(c["password"].is_null(), "{c}");
    until(&mut h, "the index", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "opensearch", "server": "127.0.0.1", "port": port, "use_ssl": false})
    );
    let m = item_m(h.state(), "orders");
    assert!(
        m.contains(&format!(
            "OpenSearchProject.Contents(\"127.0.0.1\", {port}, false)"
        )),
        "{m}"
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["opensearch"])
    );
    assert_eq!(preview_rows(h.state()), 5);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    assert!(!secret_kept(&h, OS_PASSWORD));
}

/// Get data › Amazon OpenSearch Service: an AWS access key and its region; Connect stores them
/// (`source.credentials {kind: opensearch, authentication: aws_sigv4, region}`, the secret out of
/// the history) and lists the indexes through `source.navigate {kind: amazon_opensearch}`, each an
/// `AmazonOpenSearchService.Contents` query previewed with signed requests.
#[test]
fn the_amazon_opensearch_entry_signs_with_an_aws_key() {
    let srv = opensearch(bicraft_opensearch::fake::Auth::Aws {
        id: OS_KEY_ID.into(),
        secret: OS_SECRET.into(),
        region: "eu-west-3".into(),
    });
    let port = srv.port();
    let mut h = new_app("en-US", opensearch_session);
    click(&mut h, "Get data");
    click(&mut h, "Amazon OpenSearch Service");
    type_into(&mut h, "Server", "127.0.0.1");
    type_into(&mut h, "Port", &port.to_string());
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Encrypted (SSL)"))
        .click();
    steps(&mut h, 3);
    pick(&mut h, "Authentication", "AWS access key");
    password_field(&h, "Session token");
    type_into(&mut h, "Access key ID", OS_KEY_ID);
    type_into(&mut h, "Secret access key", OS_SECRET);
    type_into(&mut h, "Region", "eu-west-3");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the key");
    assert_eq!(
        (
            c["authentication"].as_str(),
            c["access_key_id"].as_str(),
            c["region"].as_str()
        ),
        (Some("aws_sigv4"), Some(OS_KEY_ID), Some("eu-west-3")),
        "{c}"
    );
    assert!(c["secret_access_key"].is_null(), "{c}");
    until(&mut h, "the index", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "amazon_opensearch", "server": "127.0.0.1", "port": port, "use_ssl": false})
    );
    assert!(item_m(h.state(), "orders").contains("AmazonOpenSearchService.Contents("));
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 5);
    assert!(!secret_kept(&h, OS_SECRET));
}

/// Data source settings edits the credentials of an Amazon Athena DSN (an access key), a Delta
/// Sharing server (a bearer token) and an OpenSearch cluster (anonymous, Basic or an AWS key),
/// each sent through `source.credentials` with its own key (the secrets out of the history), and
/// clears the first two.
#[test]
fn data_source_settings_edit_athena_delta_sharing_and_opensearch() {
    let mut h = new_app("en-US", |s| {
        for p in [
            json!({"kind": "amazonathena", "dsn": "Shop", "access_key_id": ATHENA_KEY_ID, "secret_access_key": ATHENA_SECRET}),
            json!({"kind": "deltasharing", "url": "https://sharing.example.com/delta-sharing", "token": DELTA_TOKEN}),
            json!({"kind": "opensearch", "server": "search.example.com", "authentication": "basic", "user": OS_USER, "password": OS_PASSWORD}),
        ] {
            s.execute("source.credentials", &p).unwrap();
        }
    });
    let rows = |a: &App| {
        a.cmd
            .source_settings
            .as_ref()
            .and_then(|d| d.rows.clone())
            .unwrap_or_default()
    };
    let held = |a: &App, kind: &str| {
        rows(a)
            .iter()
            .find(|r| r.kind == kind)
            .and_then(|r| r.credential.clone())
    };
    let edit = |h: &mut Harness<'static, App>, row: &str| {
        h.get_by_label_contains(row).click();
        steps(h, 3);
        click(h, "Edit Permissions…");
    };
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| rows(a).len() >= 3);
    h.get_by_label("AWS access key");

    edit(&mut h, "Amazon Athena · ");
    type_into(&mut h, "Access key ID", ATHENA_KEY_ID);
    type_into(&mut h, "Secret access key", "another-athena-ui-secret");
    type_into(&mut h, "Session token", "fake-athena-ui-session");
    click(&mut h, "OK");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (c["kind"].as_str(), c["access_key_id"].as_str()),
        (Some("amazonathena"), Some(ATHENA_KEY_ID)),
        "{c}"
    );
    assert!(
        c["dsn"].as_str().is_some_and(|d| d.eq_ignore_ascii_case("shop"))
            && c["secret_access_key"].is_null()
            && c["session_token"].is_null(),
        "{c}"
    );

    until(&mut h, "the list again", |a| held(a, "deltasharing").is_some());
    edit(&mut h, "Delta Sharing · ");
    type_into(&mut h, "Bearer token", "another-delta-ui-token");
    click(&mut h, "OK");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["kind"], "deltasharing", "{c}");
    assert!(
        c["url"]
            .as_str()
            .is_some_and(|u| u.contains("sharing.example.com"))
            && c["token"].is_null(),
        "{c}"
    );

    until(&mut h, "the list again", |a| {
        held(a, "opensearch").as_deref() == Some("basic")
    });
    edit(&mut h, "OpenSearch · ");
    h.get_by_role_and_label(Role::ComboBox, "Authentication");
    pick(&mut h, "Authentication", "Anonymous");
    click(&mut h, "OK");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (
            c["kind"].as_str(),
            c["server"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("opensearch"), Some("search.example.com"), Some("anonymous")),
        "{c}"
    );
    until(&mut h, "anonymous held", |a| {
        held(a, "opensearch").as_deref() == Some("anonymous")
    });

    h.get_by_label_contains("Delta Sharing · ").click();
    steps(&mut h, 3);
    click(&mut h, "Clear Permissions");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (c["kind"].as_str(), c["clear"].as_bool()),
        (Some("deltasharing"), Some(true)),
        "{c}"
    );
    until(&mut h, "the token is cleared", |a| {
        held(a, "deltasharing").is_none()
    });
    h.get_by_label_contains("Amazon Athena · ").click();
    steps(&mut h, 3);
    click(&mut h, "Clear Permissions");
    until(&mut h, "the key is cleared", |a| {
        held(a, "amazonathena").is_none()
    });
    for secret in [
        ATHENA_SECRET,
        DELTA_TOKEN,
        OS_PASSWORD,
        "another-athena-ui-secret",
        "another-delta-ui-token",
    ] {
        assert!(!secret_kept(&h, secret), "{secret}");
    }
}

/// The new entries' fields are reached by keyboard: Tab moves egui's focus from a Fabric
/// workspace id to its SQL database id, from Amazon Athena's DSN to its access key id, secret and
/// session token, from OpenSearch's server to its port, from Elasticsearch's URL to its
/// authentication and from its user name to its password, and from FHIR's URL to its search query
/// and access token.
#[test]
fn the_service_entries_fields_take_tab() {
    let mut h = new_app("en-US", |_| {});
    let focused = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label))
            .is_focused()
    };
    let tab = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::NONE, Key::Tab);
        steps(h, 2);
    };
    let start = |h: &mut Harness<'_, App>, label: &str| {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label))
            .click();
        steps(h, 2);
        assert!(focused(h, label), "{label}");
    };
    click(&mut h, "Get data");
    click(&mut h, "SQL database in Fabric");
    start(&mut h, "Workspace ID");
    tab(&mut h);
    assert!(focused(&h, "SQL database ID"));
    click(&mut h, "Amazon Athena");
    start(&mut h, "DSN");
    for next in ["Access key ID", "Secret access key", "Session token"] {
        tab(&mut h);
        assert!(focused(&h, next), "{next}");
    }
    click(&mut h, "OpenSearch Project");
    start(&mut h, "Server");
    tab(&mut h);
    assert!(focused(&h, "Port"));
    click(&mut h, "Elasticsearch");
    start(&mut h, "URL");
    tab(&mut h);
    assert!(
        h.get_by_role_and_label(Role::ComboBox, "Authentication")
            .is_focused()
    );
    pick(&mut h, "Authentication", "Basic");
    start(&mut h, "User name");
    tab(&mut h);
    assert!(focused(&h, "Password"));
    click(&mut h, "FHIR");
    start(&mut h, "URL");
    for next in ["Search query", "Access token"] {
        tab(&mut h);
        assert!(focused(&h, next), "{next}");
    }
}

/// The new entries' names and fields in French.
#[test]
fn the_service_entries_speak_french() {
    let mut h = new_app("fr-FR", |_| {});
    let field = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label));
    };
    click(&mut h, "Obtenir des données");
    click(&mut h, "Base de données SQL dans Fabric");
    field(&h, "ID de l'espace de travail");
    field(&h, "ID de la base de données SQL");
    click(&mut h, "Point de terminaison d'analytique SQL Fabric");
    field(&h, "Nom de l'élément");
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("Entrepôt"));
    click(&mut h, "Fichiers OneLake");
    field(&h, "Chemin");
    field(&h, "Jeton d'accès");
    click(&mut h, "Amazon Athena");
    field(&h, "ID de clé d'accès");
    field(&h, "Clé d'accès secrète");
    click(&mut h, "Delta Sharing");
    field(&h, "Partage");
    field(&h, "Jeton du porteur");
    click(&mut h, "Amazon OpenSearch Service");
    field(&h, "Serveur");
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Chiffré (SSL)"));
    h.get_by_role_and_label(Role::ComboBox, "Authentification");
    click(&mut h, "Elasticsearch");
    field(&h, "URL");
    pick(&mut h, "Authentification", "De base");
    field(&h, "Nom d'utilisateur");
    field(&h, "Mot de passe");
    click(&mut h, "FHIR");
    field(&h, "Requête de recherche");
    field(&h, "Jeton d'accès");
    h.get_by_label("Compte professionnel");
}

/// Get data › Elasticsearch: the cluster's URL and a Basic credential (no AWS key offered);
/// Connect stores it (`source.credentials {kind: elasticsearch, url, authentication: basic}`, the
/// password out of the history), lists the indexes through `source.navigate {kind:
/// elasticsearch, url}`, each an `ElasticSearch.Database(url)` query that previews across cursor
/// pages and loads.
#[test]
fn the_elasticsearch_entry_signs_in_with_basic_and_loads_an_index() {
    use bicraft_opensearch::fake::{self, Auth, Index, Script};
    let rows: Vec<Vec<serde_json::Value>> = (1..=5)
        .map(|i: i64| vec![json!(format!("North{i}")), json!(i * 10)])
        .collect();
    let srv = fake::start(Script::elasticsearch(
        vec![Index::new(
            "orders",
            &[("region", "keyword"), ("amount", "long")],
            &rows,
        )],
        Auth::Basic {
            user: OS_USER.into(),
            password: OS_PASSWORD.into(),
        },
    ))
    .unwrap();
    let url = format!("http://127.0.0.1:{}", srv.port());
    let mut h = new_app("en-US", |s| {
        s.elasticsearch_settings = Some(bicraft_engine::OpenSearchSettings {
            credentials_over_http: true,
            fetch_size: 2,
            ..bicraft_engine::OpenSearchSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Elasticsearch");
    assert!(connect_off(&h));
    // anonymous by default: no credential field, and no AWS key (Learn lists anonymous and Basic)
    assert!(!has_field(&h, "User name") && !has_field(&h, "Password"));
    h.get_by_role_and_label(Role::ComboBox, "Authentication").click();
    steps(&mut h, 3);
    assert!(h.query_by_label("AWS access key").is_none());
    h.get_by_label("Basic").click();
    steps(&mut h, 3);
    type_into(&mut h, "URL", "127.0.0.1");
    click(&mut h, "Connect");
    let problem = h.state().cmd.get_data.as_ref().and_then(|d| d.problem.clone());
    assert!(
        problem.is_some_and(|p| p.contains("http://")) && count_sent(&h, "source.navigate") == 0,
        "a URL without its scheme is refused before anything runs"
    );
    type_into(&mut h, "URL", &url);
    type_into(&mut h, "User name", OS_USER);
    type_into(&mut h, "Password", OS_PASSWORD);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the credential");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["url"].as_str(),
            c["authentication"].as_str(),
            c["user"].as_str()
        ),
        (
            Some("elasticsearch"),
            Some(url.as_str()),
            Some("basic"),
            Some(OS_USER)
        ),
        "{c}"
    );
    assert!(c["password"].is_null(), "{c}");
    until(&mut h, "the index", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "elasticsearch", "url": url})
    );
    let m = item_m(h.state(), "orders");
    assert!(m.contains(&format!("ElasticSearch.Database(\"{url}\")")), "{m}");
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["elasticsearch"])
    );
    assert_eq!(preview_rows(h.state()), 5);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    assert!(!secret_kept(&h, OS_PASSWORD));
}

// a token of the fake FHIR server only
const FHIR_TOKEN: &str = "eyJ.ui-fhir-token.sig";

/// Whether the Navigator warns that a column holds nested values.
fn nested_warning(h: &Harness<'_, App>) -> Option<String> {
    h.query_by(|n| {
        n.label()
            .is_some_and(|l| l.contains("cannot hold: expand or remove these columns"))
    })
    .and_then(|n| n.accesskit_node().label())
}

/// Get data › FHIR: the server's base URL and an organizational account's token; Connect stores
/// the token (`source.credentials {kind: fhir, url, token}`, out of the history, the field
/// emptied), lists the resource types through `source.navigate {kind: fhir, url}`, each a
/// `Fhir.Contents(url, null)` query; a type of plain columns previews, with no warning, and loads.
/// A search query lists its type alone (`search_query`); that type's column of nested values (a
/// list of records) is named in a plain warning before Load, read as a live region.
#[test]
fn the_fhir_entry_stores_the_token_and_loads_a_plain_type() {
    use bicraft_fhir::fake::{self, Script};
    let resources = vec![
        json!({"resourceType": "Patient", "id": "a", "gender": "female", "name": [{"family": "Doe"}]}),
        json!({"resourceType": "Patient", "id": "b", "gender": "male"}),
        json!({"resourceType": "Location", "id": "l1", "status": "active", "name": "North"}),
        json!({"resourceType": "Location", "id": "l2", "status": "inactive", "name": "South"}),
        json!({"resourceType": "Location", "id": "l3", "status": "active", "name": "East"}),
    ];
    let mut script = Script::new(Some(FHIR_TOKEN), &["Patient", "Location"], resources);
    script.page_size = 2;
    let srv = fake::start(script).unwrap();
    let url = srv.url();
    let mut h = new_app("en-US", |s| {
        s.fhir_settings = Some(bicraft_engine::FhirSettings {
            encrypt: false,
            page_size: None,
            ..bicraft_engine::FhirSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "FHIR");
    assert!(connect_off(&h));
    password_field(&h, "Access token");
    type_into(&mut h, "URL", &url);
    type_into(&mut h, "Access token", FHIR_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["url"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("fhir"), Some(url.as_str()), Some("organizational")),
        "{c}"
    );
    assert!(c["token"].is_null(), "{c}");
    assert!(
        h.state()
            .cmd
            .get_data
            .as_ref()
            .is_some_and(|d| d.service.secret.0.is_empty()),
        "the token field is emptied once sent"
    );
    until(&mut h, "the resource types", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "fhir", "url": url})
    );
    let m = item_m(h.state(), "Location");
    assert!(
        m.contains(&format!("Fhir.Contents(\"{url}\", null)"))
            && m.contains("Source{[Name=\"Location\"]}[Data]"),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Location  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["fhir"])
    );
    assert_eq!(preview_rows(h.state()), 3);
    assert!(nested_warning(&h).is_none());
    load(&mut h, "Location", "Location");

    // a search: its type alone, whose column of nested values is named before Load
    click(&mut h, "Get data");
    click(&mut h, "FHIR");
    type_into(&mut h, "URL", &url);
    type_into(&mut h, "Search query", "Patient?gender=female");
    click(&mut h, "Connect");
    until(&mut h, "the searched type", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "fhir", "url": url, "search_query": "Patient?gender=female"})
    );
    assert!(item_m(h.state(), "Patient").contains("\"Patient?gender=female\""));
    until(&mut h, "the search's preview", previewed);
    assert_eq!(preview_rows(h.state()), 1);
    steps(&mut h, 2);
    let warning = nested_warning(&h).expect("the nested column is named");
    assert!(
        warning.contains("name") && warning.contains("expand or remove") && !warning.contains("gender"),
        "{warning}"
    );
    h.get_by(|n| n.role() == Role::Status && n.label().is_some_and(|l| l == warning));
    assert!(!secret_kept(&h, FHIR_TOKEN));
    assert!(srv.requests().iter().all(|r| r.authorized));
}
