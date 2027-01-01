//! Get data › SQL database in Fabric, Fabric SQL analytics endpoint, OneLake Files, Amazon Athena,
//! Delta Sharing, OpenSearch Project, Amazon OpenSearch Service, Elasticsearch, FHIR and Intune
//! Data Warehouse (v2) (G21, G58) through the accessibility tree, on an engine session whose
//! connectors talk to the scripted fakes of `bicraft-sqlserver` (its TDS server and Fabric REST
//! API), `bicraft-azstorage`, `bicraft-athena`, `bicraft-deltasharing`, `bicraft-opensearch` (also
//! in its Elasticsearch mode), `bicraft-fhir` and `bicraft-webdata` (its Intune Data Warehouse),
//! never a real service: each entry's fields, Connect storing the credential typed (kept out of
//! the history) then running `source.navigate` with the entry's kind, the function the
//! Navigator's items write, a preview and Load; Data source settings editing the Athena,
//! Delta Sharing and OpenSearch credentials; and the shared Sign in with Microsoft Entra ID
//! section (FHIR, BigQuery (Microsoft Entra ID), OData feed, Dataverse, Intune, Common Data
//! Service (legacy), Business Central, the Fabric entries) against `bicraft-auth`'s local
//! provider.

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
pub(super) fn new_app(
    lang: &str,
    setup: impl Fn(&mut bicraft_engine::Session) + 'static,
) -> Harness<'static, App> {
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
pub(super) fn secret_kept(h: &Harness<'_, App>, secret: &str) -> bool {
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

pub(super) fn connect_off(h: &Harness<'_, App>) -> bool {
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
            .set(bicraft_sqlserver::fabric::API_HOST, token(FABRIC_TOKEN))
            .unwrap();
        s.sql_credentials.set(&held, token(FABRIC_SQL_TOKEN)).unwrap();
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
fn athena() -> (bicraft_athena::fake::FakeServer, crate::tempdir::TempPath) {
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
    let ini = crate::tempdir::TempPath::new("ui-athena", "odbc.ini");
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
/// and access token, and from the Intune Data Warehouse's feed URL to its days of history and
/// access token.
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
    assert!(focused(&h, "Key column name"));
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
    click(&mut h, "Intune Data Warehouse (v2)");
    start(&mut h, "Feed URL");
    tab(&mut h);
    assert!(
        h.get_by_role_and_label(Role::ComboBox, "Days of history")
            .is_focused()
    );
    tab(&mut h);
    assert!(focused(&h, "Access token"));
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
    field(&h, "Nom de la colonne clé");
    pick(&mut h, "Authentification", "De base");
    field(&h, "Nom d'utilisateur");
    field(&h, "Mot de passe");
    click(&mut h, "FHIR");
    field(&h, "Requête de recherche");
    field(&h, "Jeton d'accès");
    h.get_by_label("Compte professionnel");
    click(&mut h, "Entrepôt de données Intune (v2)");
    field(&h, "URL du flux");
    field(&h, "Jeton d'accès");
    pick(&mut h, "Jours d'historique", "7 jours");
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

/// Get data › Intune Data Warehouse (v2): the feed URL, the days of history and an organizational
/// account's token; Connect refuses a URL without its scheme before anything runs, then stores
/// the token for the feed (`source.credentials {kind: web, url, authentication: organizational}`,
/// out of the history, the field emptied), lists the collections through `source.navigate {kind:
/// intune, url, max_history_days}`, each an `IntuneV2.Contents(url, [maxHistoryDays = n])` query
/// that previews (the days applied by the warehouse) and loads through the OData connector, every
/// request with the token.
#[test]
fn the_intune_entry_stores_the_token_and_loads_a_collection() {
    use bicraft_webdata::fake;
    let srv = fake::start_intune().unwrap();
    let url = srv.url(&format!("{}?api-version=v1.0", fake::INTUNE_FEED));
    let mut h = new_app("en-US", |_| {});
    click(&mut h, "Get data");
    click(&mut h, "Intune Data Warehouse (v2)");
    assert!(connect_off(&h));
    password_field(&h, "Access token");
    type_into(
        &mut h,
        "Feed URL",
        "fef.example.test/ReportingService/DataWarehouseFEService",
    );
    click(&mut h, "Connect");
    let problem = h.state().cmd.get_data.as_ref().and_then(|d| d.problem.clone());
    assert!(
        problem.is_some_and(|p| p.contains("https://"))
            && count_sent(&h, "source.navigate") == 0
            && count_sent(&h, "source.credentials") == 0,
        "a URL without its scheme is refused before anything runs"
    );
    type_into(&mut h, "Feed URL", &url);
    pick(&mut h, "Days of history", "2 days");
    type_into(&mut h, "Access token", fake::INTUNE_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["url"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("web"), Some(url.as_str()), Some("organizational")),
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
    until(&mut h, "the collections", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "intune", "url": url, "max_history_days": 2})
    );
    let m = item_m(h.state(), "dates");
    assert!(
        m.contains(&format!("IntuneV2.Contents(\"{url}\", [maxHistoryDays = 2])")),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("dates  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["odata"])
    );
    // the warehouse keeps the last two of its five days
    assert_eq!(preview_rows(h.state()), 2);
    load(&mut h, "dates", "dates");
    assert!(!secret_kept(&h, fake::INTUNE_TOKEN));
    let bearer = format!("Bearer {}", fake::INTUNE_TOKEN);
    let seen = srv.seen();
    assert!(
        !seen.is_empty()
            && seen
                .iter()
                .all(|r| r.header("Authorization") == Some(bearer.as_str()))
    );
}

/// A session whose sign-ins are remembered in a memory store, never the user's.
pub(super) fn memory_sign_ins(s: &mut bicraft_engine::Session) {
    s.sign_ins = bicraft_engine::signin::SignIns::with_store(Arc::new(
        bicraft_auth::signin_store::MemoryStore::default(),
    ));
}

/// The Get data sign-in's state (`pending`, `signed_in`, `failed`).
pub(super) fn sign_in_state(a: &App) -> Option<String> {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.sign_in.state.as_ref())
        .map(|s| s.state.clone())
}

/// Types the fake provider's application, tenant and authority, runs Sign in with Microsoft
/// Entra ID, plays the browser on the page it opened and waits for the account.
fn sign_in_in_the_browser(h: &mut Harness<'_, App>, p: &bicraft_auth::fake_provider::FakeProvider) {
    use bicraft_auth::fake_provider::{self, ACCOUNT, CLIENT_ID};
    type_into(h, "Application ID", CLIENT_ID);
    type_into(h, "Tenant", "contoso.example");
    type_into(h, "Authority", &p.authority());
    click(h, "Sign in with Microsoft Entra ID");
    until(h, "the sign-in page", |a| {
        a.cmd
            .get_data
            .as_ref()
            .is_some_and(|d| d.sign_in.opened.is_some())
    });
    let page = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.sign_in.opened.clone())
        .unwrap_or_default();
    assert!(page.starts_with(&p.authority()), "{page}");
    h.get_by_label("Open the sign-in page again");
    assert_eq!(fake_provider::browse(&page).unwrap(), 200);
    until(h, "signed in", |a| {
        sign_in_state(a).as_deref() == Some("signed_in")
    });
    steps(h, 2);
    h.get_by_label(&format!("Signed in as {ACCOUNT}"));
}

/// Get data › FHIR › Sign in with Microsoft Entra ID: `source.sign_in {kind: fhir, url}` with the
/// application, tenant and authority typed (the browser flow, remembered), the page opened, the
/// sign-in followed until the account shows; Connect then stores no credential and the server
/// receives the sign-in's token, its audience the server's base URL; previews and Load read with
/// it, and no issued token reaches the command history.
#[test]
fn the_fhir_entry_signs_in_with_microsoft_entra_id() {
    use bicraft_fhir::fake::{self, Script};
    let p = Arc::new(bicraft_auth::fake_provider::start().unwrap());
    let resources = vec![
        json!({"resourceType": "Location", "id": "l1", "status": "active"}),
        json!({"resourceType": "Location", "id": "l2", "status": "inactive"}),
    ];
    let srv = fake::start(Script::new(None, &["Location"], resources)).unwrap();
    let url = srv.url();
    let mut h = new_app("en-US", |s| {
        memory_sign_ins(s);
        s.fhir_settings = Some(bicraft_engine::FhirSettings {
            encrypt: false,
            page_size: None,
            ..bicraft_engine::FhirSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "FHIR");
    // no server typed: nothing to sign in to
    assert!(
        h.get_by_label("Sign in with Microsoft Entra ID")
            .accesskit_node()
            .is_disabled()
    );
    type_into(&mut h, "URL", &url);
    sign_in_in_the_browser(&mut h, &p);
    let sent = last_sent(&h, "source.sign_in").expect("Sign in runs source.sign_in");
    assert_eq!(
        (
            sent["kind"].as_str(),
            sent["url"].as_str(),
            sent["flow"].as_str(),
            sent["remember"].as_bool(),
            sent["client_id"].as_str()
        ),
        (
            Some("fhir"),
            Some(url.as_str()),
            Some("browser"),
            Some(true),
            Some(bicraft_auth::fake_provider::CLIENT_ID)
        ),
        "{sent}"
    );
    click(&mut h, "Connect");
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    until(&mut h, "the resource types", |a| listed(a, 1));
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Location"));
    let scope = format!("{url}/user_impersonation");
    let asked = srv.requests();
    assert!(
        !asked.is_empty()
            && asked
                .iter()
                .all(|r| r.token.as_deref().is_some_and(|t| p.valid(t, &scope))),
        "{asked:?}"
    );
    assert!(p.issued().iter().all(|t| !secret_kept(&h, t)));
}

// tokens of the fake STS and BigQuery server only
const BQ_ENTRA: &str = "eyJ.ui-bigquery-entra-token.sig";
const BQ_GOOGLE: &str = "ya29.ui-bigquery-google-token";
const BQ_AUDIENCE: &str = "//iam.googleapis.com/locations/global/workforcePools/bq-pool/providers/entra";
const BQ_SCOPE: &str = "api://bq-federation/.default";

fn bigquery_answer(q: &str) -> bicraft_bigquery::fake::Reply {
    use bicraft_bigquery::fake::Reply;
    if q.starts_with("SELECT `id`, `qty` FROM `proj-1`.`shop`.`orders`") {
        let rows = [vec![Some("1"), Some("3")], vec![Some("2"), Some("5")]];
        return Reply::rows(&[("id", "INT64"), ("qty", "INT64")], &rows);
    }
    Reply::error(400, "invalidQuery", &format!("the fake cannot run `{q}`"))
}

/// Get data › Google BigQuery (Microsoft Entra ID), next to Google BigQuery: Connect waits for the
/// billing project; a pasted Entra token is stored for `GoogleBigQueryAad` (out of the history,
/// the field emptied); the advanced options go to `source.navigate {kind: bigquery_entra}` and
/// into the function's record; Sign in with Microsoft Entra ID asks for the scope typed
/// (`source.sign_in {kind: bigquery, scope}`) and replaces the pasted token; the fake STS
/// exchanges the sign-in's token, and the table previews and loads in the billing project.
#[test]
fn the_bigquery_entra_entry_signs_in_and_loads() {
    use bicraft_bigquery::fake;
    let p = Arc::new(bicraft_auth::fake_provider::start().unwrap());
    let cols = [("id", "INT64"), ("qty", "INT64")];
    let mut script = fake::Script::new(
        BQ_GOOGLE,
        &["proj-1"],
        vec![fake::Table::new("proj-1", "shop", "orders", &cols)],
        Arc::new(bigquery_answer),
    );
    script.sts = Some(fake::Sts {
        subject_token: BQ_ENTRA.into(),
        audience: BQ_AUDIENCE.into(),
    });
    let check = Arc::clone(&p);
    script.subject_check = Some(Arc::new(move |t: &str| t == BQ_ENTRA || check.valid(t, BQ_SCOPE)));
    let srv = fake::start(script).unwrap();
    let (root, sts) = (srv.root(), srv.sts_url());
    let mut h = new_app("en-US", move |s| {
        memory_sign_ins(s);
        s.bigquery_settings = Some(bicraft_engine::BigQuerySettings {
            api_root: root.clone(),
            sts_url: sts.clone(),
            ..bicraft_engine::BigQuerySettings::default()
        });
    });
    click(&mut h, "Get data");
    // the entry sits right after Google BigQuery's
    let after = crate::get_data::Source::ALL
        .iter()
        .position(|s| *s == crate::get_data::Source::BigQuery)
        .and_then(|i| crate::get_data::Source::ALL.get(i + 1).copied());
    assert_eq!(after, Some(crate::get_data::Source::BigQueryEntra));
    click(&mut h, "Google BigQuery (Microsoft Entra ID)");
    assert!(connect_off(&h));
    password_field(&h, "Access token");
    type_into(&mut h, "Billing project ID", "bill-7");
    type_into(&mut h, "Audience URI", BQ_AUDIENCE);
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Use Storage API"))
        .click();
    steps(&mut h, 2);
    type_into(&mut h, "Connection timeout (seconds)", "0");
    click(&mut h, "Connect");
    let problem = h.state().cmd.get_data.as_ref().and_then(|d| d.problem.clone());
    assert!(
        problem.is_some_and(|p| p.contains("86400")) && count_sent(&h, "source.navigate") == 0,
        "a timeout out of range is refused before anything runs"
    );
    type_into(&mut h, "Connection timeout (seconds)", "30");
    type_into(&mut h, "Command timeout (seconds)", "90");
    type_into(&mut h, "Access token", BQ_ENTRA);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (c["kind"].as_str(), c["server"].as_str()),
        (Some("bigquery"), Some("GoogleBigQueryAad")),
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
    until(&mut h, "the items", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({
            "kind": "bigquery_entra",
            "billing_project": "bill-7",
            "audience": BQ_AUDIENCE,
            "use_storage_api": false,
            "connection_timeout": 30,
            "command_timeout": 90,
        })
    );
    let m = item_m(h.state(), "proj-1.shop.orders");
    assert!(
        m.contains(&format!(
            "GoogleBigQueryAad.Database(\"bill-7\", [BYOID_AudienceUri=\"{BQ_AUDIENCE}\", UseStorageApi=false, ConnectionTimeout=#duration(0, 0, 0, 30), CommandTimeout=#duration(0, 0, 1, 30)])"
        )),
        "{m}"
    );
    assert!(!secret_kept(&h, BQ_ENTRA));

    // the sign-in: its scope is required, then it replaces the pasted token
    click(&mut h, "Back");
    assert!(
        h.get_by_label("Sign in with Microsoft Entra ID")
            .accesskit_node()
            .is_disabled()
    );
    type_into(&mut h, "Scope", BQ_SCOPE);
    sign_in_in_the_browser(&mut h, &p);
    let sent = last_sent(&h, "source.sign_in").expect("Sign in runs source.sign_in");
    assert_eq!(
        (sent["kind"].as_str(), sent["scope"].as_str()),
        (Some("bigquery"), Some(BQ_SCOPE)),
        "{sent}"
    );
    let stored = count_sent(&h, "source.credentials");
    click(&mut h, "Connect");
    assert_eq!(count_sent(&h, "source.credentials"), stored);
    until(&mut h, "the items again", |a| listed(a, 1));
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["bigquery"])
    );
    assert_eq!(preview_rows(h.state()), 2);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    let last = seen
        .exchanges
        .last()
        .and_then(|(f, _)| f.get("subject_token").cloned())
        .unwrap_or_default();
    assert!(p.valid(&last, BQ_SCOPE), "the sign-in's token is exchanged");
    assert!(seen.signed.iter().all(|ok| *ok), "{:?}", seen.requests);
    assert!(
        !seen.queries.is_empty() && seen.queries.iter().all(|(q, _)| q == "bill-7"),
        "{:?}",
        seen.queries
    );
    assert!(p.issued().iter().all(|t| !secret_kept(&h, t)));
}

/// A control Tab should reach: its role and its label.
type Stop = (fn(Role) -> bool, &'static str);

/// Tab moves through every field of the BigQuery (Microsoft Entra ID) and FHIR entries, the
/// sign-in's included, then through the sign-in of the Fabric (its host first) and OData entries.
#[test]
fn the_entra_sign_in_fields_take_tab() {
    let mut h = new_app("en-US", |_| {});
    let focused = |h: &Harness<'_, App>, role: fn(Role) -> bool, label: &str| {
        h.get_by(|n| role(n.role()) && n.label().as_deref() == Some(label))
            .is_focused()
    };
    let tab = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::NONE, Key::Tab);
        steps(h, 2);
    };
    let radio = |r: Role| r == Role::RadioButton;
    let check = |r: Role| r == Role::CheckBox;
    let button = |r: Role| r == Role::Button;
    let sign_in: [Stop; 6] = [
        (radio, "In the browser"),
        (radio, "With a device code"),
        (text_input, "Application ID"),
        (text_input, "Tenant"),
        (text_input, "Authority"),
        (text_input, "Scope"),
    ];
    click(&mut h, "Get data");
    click(&mut h, "Google BigQuery (Microsoft Entra ID)");
    type_into(&mut h, "Scope", BQ_SCOPE);
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Billing project ID"))
        .click();
    steps(&mut h, 2);
    let bigquery: [Stop; 5] = [
        (text_input, "Audience URI"),
        (check, "Use Storage API"),
        (text_input, "Connection timeout (seconds)"),
        (text_input, "Command timeout (seconds)"),
        (text_input, "Access token"),
    ];
    let end: [Stop; 2] = [
        (check, "Stay signed in (kept in this computer's credential store)"),
        (button, "Sign in with Microsoft Entra ID"),
    ];
    for (role, next) in bigquery.iter().chain(sign_in.iter()).chain(end.iter()) {
        tab(&mut h);
        assert!(focused(&h, *role, next), "{next}");
    }
    click(&mut h, "FHIR");
    type_into(&mut h, "URL", "https://fhir.example.test/r4");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Access token"))
        .click();
    steps(&mut h, 2);
    for (role, next) in sign_in.iter().take(5).chain(end.iter()) {
        tab(&mut h);
        assert!(focused(&h, *role, next), "{next}");
    }
    // the Fabric entries pick the host first
    click(&mut h, "SQL database in Fabric");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("SQL database ID"))
        .click();
    steps(&mut h, 2);
    let fabric: [Stop; 2] = [
        (radio, "api.fabric.microsoft.com"),
        (radio, "fabric.microsoft.com"),
    ];
    for (role, next) in fabric.iter().chain(sign_in.iter().take(5)).chain(end.iter()) {
        tab(&mut h);
        assert!(focused(&h, *role, next), "{next}");
    }
    // OData: the feed, its authentication, then the sign-in
    click(&mut h, "OData feed");
    type_into(&mut h, "Feed URL", "https://odata.example.test/feed/");
    tab(&mut h);
    assert!(
        h.get_by_role_and_label(Role::ComboBox, "Authentication")
            .is_focused()
    );
    for (role, next) in sign_in.iter().take(5).chain(end.iter()) {
        tab(&mut h);
        assert!(focused(&h, *role, next), "{next}");
    }
}

/// The sign-in entries' names in French: BigQuery (Microsoft Entra ID), FHIR, OData, Fabric.
#[test]
fn the_entra_sign_in_entries_speak_french() {
    let mut h = new_app("fr-FR", |_| {});
    let field = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label));
    };
    click(&mut h, "Obtenir des données");
    click(&mut h, "Google BigQuery (Microsoft Entra ID)");
    for f in [
        "ID du projet de facturation",
        "URI d'audience",
        "Délai de connexion (secondes)",
        "Délai de la commande (secondes)",
        "Jeton d'accès",
        "ID d'application",
        "Locataire",
        "Autorité",
        "Étendue",
    ] {
        field(&h, f);
    }
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Utiliser l'API Storage"));
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("Avec un code d'appareil"));
    h.get_by_label("Options avancées");
    h.get_by_label("Se connecter avec Microsoft Entra ID");
    click(&mut h, "FHIR");
    field(&h, "ID d'application");
    assert!(
        h.query_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Étendue"))
            .is_none(),
        "FHIR's scope is its server's"
    );
    h.get_by_label("Se connecter avec Microsoft Entra ID");
    click(&mut h, "Flux OData");
    field(&h, "ID d'application");
    h.get_by_label("Se connecter avec Microsoft Entra ID");
    click(&mut h, "Base de données SQL dans Fabric");
    h.get_by_label("Se connecter à");
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("fabric.microsoft.com"));
    h.get_by_label("Se connecter avec Microsoft Entra ID");
}

/// The Navigator's preview: its column names and its rows.
fn preview_of(a: &App) -> (Vec<String>, Vec<Vec<serde_json::Value>>) {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.preview.as_ref())
        .and_then(|p| p.as_ref().ok())
        .map(|p| (p.columns.iter().map(|c| c.0.clone()).collect(), p.rows.clone()))
        .unwrap_or_default()
}

/// Get data › Elasticsearch › Key column name: Connect sends the name typed, trimmed
/// (`source.navigate {kind: elasticsearch, url, key_column}`), each item writes
/// `ElasticSearch.Database(url, "ID")`, and the preview's first column holds the documents'
/// identifiers, read through the fake cluster's search API (a point in time opened, then closed).
#[test]
fn the_elasticsearch_entry_reads_document_ids_into_the_key_column() {
    use bicraft_opensearch::fake::{self, Auth, Index, Script};
    let rows: Vec<Vec<serde_json::Value>> = (1..=3)
        .map(|i: i64| vec![json!(format!("North{i}")), json!(i * 10)])
        .collect();
    let srv = fake::start(Script::elasticsearch(
        vec![Index::new(
            "orders",
            &[("region", "keyword"), ("amount", "long")],
            &rows,
        )],
        Auth::None,
    ))
    .unwrap();
    let url = format!("http://127.0.0.1:{}", srv.port());
    let mut h = new_app("en-US", |_| {});
    click(&mut h, "Get data");
    click(&mut h, "Elasticsearch");
    type_into(&mut h, "URL", &url);
    type_into(&mut h, "Key column name", " ID ");
    click(&mut h, "Connect");
    until(&mut h, "the index", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "elasticsearch", "url": url, "key_column": "ID"})
    );
    let m = item_m(h.state(), "orders");
    assert!(
        m.contains(&format!("ElasticSearch.Database(\"{url}\", \"ID\")")),
        "{m}"
    );
    until(&mut h, "the preview", previewed);
    let (columns, rows) = preview_of(h.state());
    assert_eq!(columns, ["ID", "region", "amount"]);
    let ids: Vec<&serde_json::Value> = rows.iter().filter_map(|r| r.first()).collect();
    assert_eq!(ids, [&json!("orders-1"), &json!("orders-2"), &json!("orders-3")]);
    assert_eq!(srv.seen().pits_opened, ["orders"]);
    assert_eq!(srv.open_pits(), 0);
}

/// Get data › OData feed › Sign in with Microsoft Entra ID: `source.sign_in {kind: odata, url}`
/// for the feed typed, the page opened and the sign-in followed until the account shows;
/// Connect (anonymous: nothing stored) then lists the entity sets and previews one through a
/// server that answers only the sign-in's token for its host (`<base>/.default`), and no issued
/// token reaches the command history.
#[test]
fn the_odata_entry_signs_in_with_microsoft_entra_id() {
    let p = Arc::new(bicraft_auth::fake_provider::start().unwrap());
    let p2 = Arc::clone(&p);
    let srv = bicraft_webdata::fake::start(Arc::new(move |r, base| {
        let scope = format!("{base}/.default");
        let signed = r
            .header("authorization")
            .and_then(|h| h.strip_prefix("Bearer "))
            .is_some_and(|t| p2.valid(t, &scope));
        if signed {
            bicraft_webdata::fake::shop(r, base)
        } else {
            bicraft_webdata::fake::Reply::status(401)
        }
    }))
    .unwrap();
    let feed = srv.url("/odata/");
    let mut h = new_app("en-US", memory_sign_ins);
    click(&mut h, "Get data");
    click(&mut h, "OData feed");
    assert!(
        h.get_by_label("Sign in with Microsoft Entra ID")
            .accesskit_node()
            .is_disabled(),
        "no feed typed: nothing to sign in to"
    );
    type_into(&mut h, "Feed URL", &feed);
    sign_in_in_the_browser(&mut h, &p);
    let sent = last_sent(&h, "source.sign_in").expect("Sign in runs source.sign_in");
    assert_eq!(
        (sent["kind"].as_str(), sent["url"].as_str(), sent["flow"].as_str()),
        (Some("odata"), Some(feed.as_str()), Some("browser")),
        "{sent}"
    );
    assert!(sent.get("scope").is_none(), "the engine's default: {sent}");
    click(&mut h, "Connect");
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    until(&mut h, "the entity sets", |a| listed(a, 2));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Products  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert!(preview_rows(h.state()) > 0);
    assert!(p.issued().iter().all(|t| !secret_kept(&h, t)));
}

/// Get data › Dataverse › Sign in with Microsoft Entra ID: `source.sign_in {kind: sqlserver,
/// server}` for the environment typed (the engine's scope: the environment's own URL, Azure SQL's
/// for this test server), then Connect lists the environment's tables and previews one through
/// the SQL Server connector, every login with the sign-in's token.
#[test]
fn the_dataverse_entry_signs_in_with_microsoft_entra_id() {
    use bicraft_sqlserver::fake::{self, Script};
    let p = Arc::new(bicraft_auth::fake_provider::start().unwrap());
    let p2 = Arc::clone(&p);
    let srv = fake::start(Script {
        token: Some(Arc::new(move |t: &str| {
            p2.valid(t, bicraft_auth::signin::AZURE_SQL_SCOPE)
        })),
        ..Script::new("unused", "unused-pw", Arc::new(sql_answer))
    })
    .unwrap();
    let server = srv.server();
    let mut h = new_app("en-US", |s| {
        memory_sign_ins(s);
        s.sql_settings = Some(bicraft_engine::SqlSettings {
            extra_roots: bicraft_sqlserver::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::SqlSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Dataverse");
    assert!(
        h.get_by_label("Sign in with Microsoft Entra ID")
            .accesskit_node()
            .is_disabled()
    );
    type_into(&mut h, "Environment domain", &server);
    sign_in_in_the_browser(&mut h, &p);
    let sent = last_sent(&h, "source.sign_in").expect("Sign in runs source.sign_in");
    assert_eq!(
        (sent["kind"].as_str(), sent["server"].as_str()),
        (Some("sqlserver"), Some(server.as_str())),
        "{sent}"
    );
    click(&mut h, "Connect");
    until(&mut h, "the tables", |a| listed(a, 2));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Orders  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    let auth = srv.seen().auth;
    assert!(!auth.is_empty() && auth.iter().all(|a| a == "token"), "{auth:?}");
    assert!(p.issued().iter().all(|t| !secret_kept(&h, t)));
}

/// Sign in with Microsoft Entra ID on the Intune, Common Data Service (legacy), Business Central
/// and Fabric entries runs `source.sign_in` for each one's own source: the feed or environment
/// typed (a URL without its scheme refused before anything runs), Business Central's API, and
/// the Fabric host picked (the REST API by default, or the SQL endpoints').
#[test]
fn each_entra_entry_signs_in_for_its_own_source() {
    let p = bicraft_auth::fake_provider::start().unwrap();
    let mut h = new_app("en-US", memory_sign_ins);
    let sign_in = |h: &mut Harness<'_, App>| {
        let before = count_sent(h, "source.sign_in");
        click(h, "Sign in with Microsoft Entra ID");
        if count_sent(h, "source.sign_in") == before {
            return None;
        }
        let v = last_sent(h, "source.sign_in").unwrap_or_default();
        Some((
            v["kind"].as_str().map(str::to_string),
            v["url"].as_str().or(v["server"].as_str()).map(str::to_string),
        ))
    };
    let some = |kind: &str, at: &str| Some((Some(kind.to_string()), Some(at.to_string())));
    click(&mut h, "Get data");
    click(&mut h, "Intune Data Warehouse (v2)");
    type_into(&mut h, "Application ID", bicraft_auth::fake_provider::CLIENT_ID);
    type_into(&mut h, "Authority", &p.authority());
    let feed = "https://fef.example.test/ReportingService/DataWarehouseFEService?api-version=v1.0";
    type_into(&mut h, "Feed URL", feed);
    assert_eq!(sign_in(&mut h), some("web", feed));
    click(&mut h, "Common Data Service (legacy)");
    type_into(&mut h, "Environment URL", "org.crm.example.test");
    assert_eq!(sign_in(&mut h), None, "a URL without its scheme");
    let problem = h.state().cmd.get_data.as_ref().and_then(|d| d.problem.clone());
    assert!(problem.is_some_and(|p| p.contains("https://")));
    type_into(&mut h, "Environment URL", "https://org.crm.example.test/");
    assert_eq!(sign_in(&mut h), some("web", "https://org.crm.example.test/"));
    click(&mut h, "Dynamics 365 Business Central");
    assert_eq!(
        sign_in(&mut h),
        some("web", "https://api.businesscentral.dynamics.com/")
    );
    click(&mut h, "SQL database in Fabric");
    assert_eq!(sign_in(&mut h), some("sqlserver", "api.fabric.microsoft.com"));
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("fabric.microsoft.com"))
        .click();
    steps(&mut h, 2);
    assert_eq!(sign_in(&mut h), some("sqlserver", "fabric.microsoft.com"));
    click(&mut h, "Fabric SQL analytics endpoint");
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("api.fabric.microsoft.com"))
        .click();
    steps(&mut h, 2);
    assert_eq!(sign_in(&mut h), some("sqlserver", "api.fabric.microsoft.com"));
}

/// Get data › Warehouse in Fabric and Lakehouse in Fabric: nothing to type; the workspaces, then a workspace's items,
/// then an item's tables open one from the other, and a table previews and loads.
#[test]
fn the_fabric_item_entries_open_level_by_level() {
    use bicraft_sqlserver::fake::{self, Script};
    use bicraft_sqlserver::fake_fabric::{self, Item};
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == FABRIC_SQL_TOKEN)),
        ..Script::new("unused", "unused-pw", Arc::new(sql_answer))
    })
    .unwrap();
    let endpoint = srv.server();
    let mut lake = Item::new("w-2", "Lakehouse", "lh-1", "Raw", &endpoint);
    lake.status = "Success".into();
    let api = fake_fabric::start(fake_fabric::Script::new(
        FABRIC_TOKEN,
        &[("w-1", "Empty"), ("w-2", "Retail")],
        vec![Item::new("w-2", "Warehouse", "wh-1", "Sales", &endpoint), lake],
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
        let token = |t: &str| bicraft_engine::SqlCredential::AccessToken(bicraft_engine::SqlPassword::new(t));
        s.sql_credentials
            .set(bicraft_sqlserver::fabric::API_HOST, token(FABRIC_TOKEN))
            .unwrap();
        s.sql_credentials.set(&held, token(FABRIC_SQL_TOKEN)).unwrap();
    });
    for (entry, kind, item, id, function) in [
        (
            "Warehouse in Fabric",
            "fabric_warehouse",
            "Sales",
            "wh-1",
            "Fabric.Warehouse()",
        ),
        (
            "Lakehouse in Fabric",
            "fabric_lakehouse",
            "Raw",
            "lh-1",
            "Lakehouse.Contents()",
        ),
    ] {
        click(&mut h, "Get data");
        click(&mut h, entry);
        click(&mut h, "Connect");
        until(&mut h, "the workspaces", |a| listed(a, 2));
        assert_eq!(last_sent(&h, "source.navigate").unwrap(), json!({"kind": kind}));
        let open = |h: &mut Harness<'_, App>, name: &str| {
            h.get_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with(name)))
                .click();
            steps(h, 3);
        };
        open(&mut h, "Retail");
        until(&mut h, "its items", |a| listed(a, 1));
        open(&mut h, item);
        until(&mut h, "the tables", |a| listed(a, 2));
        assert_eq!(
            last_sent(&h, "source.navigate").unwrap(),
            json!({"kind": kind, "workspace": "w-2", "database": id})
        );
        let m = item_m(h.state(), "Orders");
        assert!(m.contains(function) && m.contains(id), "{m}");
        h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Orders  (table)"))
            .click();
        steps(&mut h, 3);
        until(&mut h, "the preview", previewed);
        assert_eq!(preview_rows(h.state()), 2);
        load(&mut h, "Orders", "Orders");
    }
}
