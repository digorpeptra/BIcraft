//! Get data › Snowflake, Databricks, Google BigQuery, Google Sheets, Google Analytics and Salesforce (G58, G21) through the accessibility tree, on an engine session
//! whose connectors talk to the fakes of `testsupport/`, `bicraft-bigquery` and `bicraft-salesforce` and `bicraft-webdata` (never a real
//! account): the gallery shows the entries, Connect runs `source.credentials` with the token typed (kept out of the history),
//! then `source.navigate`; an item previews with the connector allowed; Data source settings lists
//! the host with its token, sends a new one on OK and clears it.

use std::path::Path;

use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::get_data_ui_tests::{
    click, has_table, last_sent, listed, open_folders, tree_item, type_into, until,
};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

#[path = "../../../../testsupport/fake_databricks.rs"]
mod fake_databricks;
#[path = "../../../../testsupport/fake_snowflake.rs"]
mod fake_snowflake;

const SF_HOST: &str = "ui-acct.snowflakecomputing.com";
const SF_TOKEN: &str = "ui-snowflake-pat-0000";
const DB_HOST: &str = "dbc-ui.cloud.databricks.com";
const DB_TOKEN: &str = "ui-databricks-token-0000";

/// The app on an empty model whose session sends `host`'s requests to `base`.
fn cloud_app(setup: impl Fn(&mut bicraft_engine::Session) + 'static) -> Harness<'static, App> {
    let make = move || {
        let mut s = bicraft_engine::Session::new();
        s.execute("model.new", &json!({"name": "Shop"})).unwrap();
        s.execute("report.new", &json!({})).unwrap();
        s.dirty = false;
        s.report_dirty = false;
        setup(&mut s);
        s
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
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

fn token_kept(h: &Harness<'_, App>, token: &str) -> bool {
    h.state()
        .sent
        .iter()
        .any(|c| c.params.to_string().contains(token))
}

fn previewed(a: &App) -> bool {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .is_some_and(|n| matches!(n.preview, Some(Ok(_))))
}

fn rows(a: &App) -> Vec<crate::source_settings::Row> {
    a.cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.rows.clone())
        .unwrap_or_default()
}

#[test]
fn get_data_snowflake_stores_the_token_lists_and_previews() {
    let mut tables = std::collections::HashMap::new();
    tables.insert(
        "SALES.PUBLIC.ORDERS".to_string(),
        fake_snowflake::FakeTable::new(
            &[
                ("ID", "fixed", Some(18), Some(0)),
                ("QTY", "fixed", Some(18), Some(0)),
            ],
            vec![vec![json!("1"), json!("3")], vec![json!("2"), json!("5")]],
        ),
    );
    let mut view = fake_snowflake::FakeTable::new(&[("ID", "fixed", Some(18), Some(0))], vec![]);
    view.kind = "VIEW".into();
    tables.insert("SALES.PUBLIC.RECENT".to_string(), view);
    let srv = fake_snowflake::FakeServer::start(fake_snowflake::Account {
        token: SF_TOKEN.into(),
        warehouse: "COMPUTE_WH".into(),
        tables,
        ..fake_snowflake::Account::default()
    });
    let base = srv.base.clone();
    let mut h = cloud_app(move |s| s.fake_snowflake_endpoint(SF_HOST, &base));
    click(&mut h, "Get data");
    // both cloud entries are in the gallery
    h.get_by_label("Databricks");
    click(&mut h, "Snowflake");
    type_into(&mut h, "Server", SF_HOST);
    type_into(&mut h, "Warehouse", "COMPUTE_WH");
    type_into(&mut h, "Access token", SF_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(c["kind"], "snowflake", "{c}");
    assert_eq!(c["server"], SF_HOST, "{c}");
    assert_eq!(c["token"], Value::Null, "the history keeps no token: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "snowflake", "server": SF_HOST, "warehouse": "COMPUTE_WH"})
    );
    let ids: Vec<&str> = h.state().sent.iter().map(|c| c.id).collect();
    let cred = ids.iter().position(|i| *i == "source.credentials");
    let nav = ids.iter().position(|i| *i == "source.navigate");
    assert!(cred < nav, "credentials first, then the Navigator: {ids:?}");
    open_folders(&mut h, &["SALES", "PUBLIC"]);
    tree_item(&h, "RECENT  (view)");
    tree_item(&h, "ORDERS  (table)").click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["snowflake"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("QTY");
    let bearer = format!("Bearer {SF_TOKEN}");
    assert!(
        srv.requests()
            .iter()
            .all(|r| r.header("authorization") == Some(bearer.as_str()))
    );
    assert!(!token_kept(&h, SF_TOKEN));
    // Data source settings: the host with its token; a new token on OK; Clear Permissions
    click(&mut h, "Cancel");
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| !rows(a).is_empty());
    let r = rows(h.state());
    let row = r
        .iter()
        .find(|r| r.kind == "snowflake")
        .expect("the host is listed");
    assert_eq!(row.credential.as_deref(), Some("token"));
    click(&mut h, &format!("Snowflake · {SF_HOST}"));
    click(&mut h, "Edit Permissions…");
    type_into(&mut h, "Access token", "ui-snowflake-pat-0001");
    click(&mut h, "OK");
    let p = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(p["kind"], "snowflake", "{p}");
    assert_eq!(p["token"], Value::Null, "{p}");
    assert!(!token_kept(&h, "ui-snowflake-pat-0001"));
    until(&mut h, "the list again", |a| !rows(a).is_empty());
    click(&mut h, &format!("Snowflake · {SF_HOST}"));
    click(&mut h, "Clear Permissions");
    let p = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(p, json!({"kind": "snowflake", "server": SF_HOST, "clear": true}));
    until(&mut h, "the token is cleared", |a| {
        !rows(a).iter().any(|r| r.kind == "snowflake")
    });
}

#[test]
fn get_data_databricks_stores_the_token_lists_and_previews() {
    let mut tables = std::collections::HashMap::new();
    tables.insert(
        "main.shop.orders".to_string(),
        fake_databricks::FakeTable::new(
            &[("id", "BIGINT", "bigint"), ("qty", "BIGINT", "bigint")],
            vec![vec![json!("1"), json!("3")], vec![json!("2"), json!("5")]],
        ),
    );
    let srv = fake_databricks::FakeServer::start(fake_databricks::Warehouse {
        token: DB_TOKEN.into(),
        warehouse_id: "0123abcd".into(),
        tables,
        ..fake_databricks::Warehouse::default()
    });
    let base = srv.base.clone();
    let mut h = cloud_app(move |s| s.fake_databricks_endpoint(DB_HOST, &base));
    click(&mut h, "Get data");
    h.get_by_label("Snowflake");
    click(&mut h, "Databricks");
    type_into(&mut h, "Server hostname", DB_HOST);
    type_into(&mut h, "HTTP path", "/sql/1.0/warehouses/0123abcd");
    type_into(&mut h, "Catalog", "main");
    type_into(&mut h, "Access token", DB_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(c["kind"], "databricks", "{c}");
    assert_eq!(c["token"], Value::Null, "{c}");
    until(&mut h, "the items", |a| listed(a, 1));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "databricks", "server": DB_HOST, "http_path": "/sql/1.0/warehouses/0123abcd", "database": "main"})
    );
    open_folders(&mut h, &["main", "shop"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["databricks"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("qty");
    assert!(!token_kept(&h, DB_TOKEN));
}

/// Large results turned off for the workspace, then met (G1308): a question says what allowing them means, and
/// its button allows them and loads.
#[test]
fn a_databricks_result_too_large_asks_and_loads_once_allowed() {
    let mut tables = std::collections::HashMap::new();
    tables.insert(
        "main.shop.orders".to_string(),
        fake_databricks::FakeTable::new(
            &[("id", "BIGINT", "bigint"), ("qty", "BIGINT", "bigint")],
            vec![vec![json!("1"), json!("3")], vec![json!("2"), json!("5")]],
        ),
    );
    let srv = fake_databricks::FakeServer::start(fake_databricks::Warehouse {
        token: DB_TOKEN.into(),
        warehouse_id: "0123abcd".into(),
        tables,
        ..fake_databricks::Warehouse::default()
    });
    let base = srv.base.clone();
    let mut h = cloud_app(move |s| s.fake_databricks_endpoint(DB_HOST, &base));
    click(&mut h, "Get data");
    click(&mut h, "Databricks");
    type_into(&mut h, "Server hostname", DB_HOST);
    type_into(&mut h, "HTTP path", "/sql/1.0/warehouses/0123abcd");
    type_into(&mut h, "Access token", DB_TOKEN);
    const SWITCH: &str = "Large results through the workspace's cloud storage";
    let on = egui_kittest::kittest::NodeT::accesskit_node(&h.get_by_label(SWITCH)).toggled();
    assert_eq!(
        on,
        Some(egui::accesskit::Toggled::True),
        "on by default on this computer"
    );
    click(&mut h, SWITCH);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["external_links"], false, "{c}");
    until(&mut h, "the items", |a| listed(a, 1));
    open_folders(&mut h, &["main", "shop"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    srv.set(|w| w.inline_fails = true);
    let n = h.state_mut().cmd.get_data.as_mut().unwrap().nav.as_mut().unwrap();
    n.checked.insert(0);
    steps(&mut h, 2);
    click(&mut h, "Load");
    until(&mut h, "the question", |a| a.cmd.large_results.is_some());
    steps(&mut h, 2);
    click(&mut h, "Allow and start again");
    until(&mut h, "the table", |a| {
        a.cmd.get_data.is_none() && a.cmd.large_results.is_none()
    });
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["external_links"], true, "{c}");
    assert!(crate::large_results::shown(h.state(), DB_HOST));

    // the query editor's preview, refused the same way, offers the same (G856)
    let off = json!({"kind": "databricks", "server": DB_HOST, "external_links": false});
    let call = crate::actions::Call {
        id: "source.credentials",
        params: off,
    };
    h.state_mut().run(call, crate::app::Then::Nothing);
    steps(&mut h, 4);
    crate::pq_editor::open(h.state_mut(), Vec::new(), None);
    until(&mut h, "the refusal", |a| {
        let e = a.cmd.pq.as_ref();
        e.is_some_and(|e| matches!(&e.preview, Some(Err(x)) if crate::large_results::too_large(x)))
    });
    steps(&mut h, 2);
    click(&mut h, "Allow large results…");
    click(&mut h, "Allow and start again");
    until(&mut h, "the rows", |a| {
        let e = a.cmd.pq.as_ref();
        a.cmd.large_results.is_none() && e.is_some_and(|e| matches!(&e.preview, Some(Ok(_))))
    });
}

const BQ_TOKEN: &str = "ui-bigquery-token-0000";

fn bigquery_answer(q: &str) -> bicraft_bigquery::fake::Reply {
    use bicraft_bigquery::fake::Reply;
    if q.starts_with("SELECT `id`, `qty` FROM `proj-1`.`shop`.`orders`") {
        let rows = [vec![Some("1"), Some("3")], vec![Some("2"), Some("5")]];
        return Reply::rows(&[("id", "INT64"), ("qty", "INT64")], &rows);
    }
    Reply::error(400, "invalidQuery", &format!("the fake cannot run `{q}`"))
}

#[test]
fn get_data_bigquery_stores_the_token_lists_previews_and_loads() {
    use bicraft_bigquery::fake;
    let cols = [("id", "INT64"), ("qty", "INT64")];
    let tables = vec![fake::Table::new("proj-1", "shop", "orders", &cols)];
    let srv = fake::start(fake::Script::new(
        BQ_TOKEN,
        &["proj-0", "proj-1"],
        tables,
        std::sync::Arc::new(bigquery_answer),
    ))
    .unwrap();
    let root = srv.root();
    let mut h = cloud_app(move |s| {
        s.bigquery_settings = Some(bicraft_engine::BigQuerySettings {
            api_root: root.clone(),
            ..bicraft_engine::BigQuerySettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Google BigQuery");
    type_into(&mut h, "Billing project", "proj-1");
    type_into(&mut h, "Project", "proj-1");
    type_into(&mut h, "Access token", BQ_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(c["kind"], "bigquery", "{c}");
    assert_eq!(c["token"], Value::Null, "the history keeps no token: {c}");
    until(&mut h, "the items", |a| listed(a, 1));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "bigquery", "project": "proj-1", "billing_project": "proj-1"})
    );
    open_folders(&mut h, &["proj-1", "shop"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["bigquery"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("qty");
    // the one item is checked already
    h.get_by_label("Load proj-1.shop.orders");
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    assert!(seen.signed.iter().all(|ok| *ok), "{:?}", seen.requests);
    // the billing project typed runs every query
    assert!(
        !seen.queries.is_empty() && seen.queries.iter().all(|(p, _)| p == "proj-1"),
        "{:?}",
        seen.queries
    );
    assert!(!token_kept(&h, BQ_TOKEN));
    // Data source settings: the one BigQuery source with its token; Clear Permissions
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| {
        rows(a).iter().any(|r| r.kind == "bigquery")
    });
    let r = rows(h.state());
    let row = r.iter().find(|r| r.kind == "bigquery").unwrap();
    assert_eq!(row.credential.as_deref(), Some("token"));
    click(&mut h, &format!("Google BigQuery · {}", row.source));
    click(&mut h, "Clear Permissions");
    let p = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(p["kind"], "bigquery", "{p}");
    assert_eq!(p["clear"], true, "{p}");
    until(&mut h, "the token is cleared", |a| {
        !rows(a)
            .iter()
            .any(|r| r.kind == "bigquery" && r.credential.is_some())
    });
}

const GS_TOKEN: &str = "ui-google-sheets-token-0000";

/// Get data › Google Sheets (G21, G58): the spreadsheet's URL and a token; Connect stores the
/// token (kept out of the history), lists the sheets through `source.navigate {kind:
/// googlesheets, url}`, previews and loads with the `googlesheets` connector; Data source
/// settings lists the spreadsheet with its token and clears it.
#[test]
fn get_data_google_sheets_stores_the_token_lists_previews_and_loads() {
    use bicraft_webdata::fake;
    let book = fake::workbook(&[("Orders", &[&["id", "qty"], &["1", "3"], &["2", "5"]])]).unwrap();
    let srv = fake::start_google_drive(book, GS_TOKEN).unwrap();
    let root = srv.url("/drive/v3/");
    let mut h = cloud_app(move |s| s.google_sheets_api_root = Some(root.clone()));
    let url = format!(
        "https://docs.google.com/spreadsheets/d/{}/edit",
        fake::GOOGLE_SHEET_ID
    );
    click(&mut h, "Get data");
    click(&mut h, "Google Sheets");
    type_into(&mut h, "Spreadsheet URL", &url);
    type_into(&mut h, "Access token", GS_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(c["kind"], "googlesheets", "{c}");
    assert_eq!(c["token"], Value::Null, "the history keeps no token: {c}");
    until(&mut h, "the items", |a| listed(a, 1));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"kind": "googlesheets", "url": url}));
    h.get_by_label("Orders  (sheet)").click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["googlesheets"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("qty");
    h.get_by_label("Load Orders");
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Orders"));
    assert!(!token_kept(&h, GS_TOKEN));
    assert!(srv.seen().iter().all(|r| !r.target.contains(GS_TOKEN)));
    // Data source settings: the spreadsheet with its token; Clear Permissions
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| {
        rows(a).iter().any(|r| r.kind == "googlesheets")
    });
    let r = rows(h.state());
    let row = r.iter().find(|r| r.kind == "googlesheets").unwrap();
    assert_eq!(row.credential.as_deref(), Some("token"));
    // the row's label ends with an ellipsis when the URL does not fit
    h.get_by_label_contains(&format!("Google Sheets · {}", &row.source[..40]))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Clear Permissions");
    let p = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(p["kind"], "googlesheets", "{p}");
    assert_eq!(p["clear"], true, "{p}");
    until(&mut h, "the token is cleared", |a| {
        !rows(a)
            .iter()
            .any(|r| r.kind == "googlesheets" && r.credential.is_some())
    });
}

const GA_TOKEN: &str = "ui-google-analytics-token-0000";

/// Get data › Google Analytics (G21, G58): Connect with a token and no property lists the
/// accounts' properties (cubes, not loadable as such); a property, a dimension and a measure give
/// one report table through `source.navigate {kind: googleanalytics, property, dimensions,
/// measures}`, previewed and loaded with the `googleanalytics` connector; Data source settings
/// lists the source with its token and clears it.
#[test]
fn get_data_google_analytics_lists_properties_then_loads_a_report() {
    use bicraft_webdata::fake::google_analytics::{ADMIN_PATH, DATA_PATH, start_google_analytics};
    let srv = start_google_analytics(GA_TOKEN).unwrap();
    let roots = (srv.url(ADMIN_PATH), srv.url(DATA_PATH));
    let mut h = cloud_app(move |s| s.google_analytics_roots = Some(roots.clone()));
    click(&mut h, "Get data");
    click(&mut h, "Google Analytics");
    type_into(&mut h, "Access token", GA_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(c["kind"], "googleanalytics", "{c}");
    assert_eq!(c["token"], Value::Null, "the history keeps no token: {c}");
    until(&mut h, "the properties", |a| listed(a, 4));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "googleanalytics"})
    );
    h.get_by_label("Shop › Shop - GA4  (cube)");
    // a property's report: its id, a dimension and a measure
    click(&mut h, "Back");
    type_into(&mut h, "Property", "2001");
    type_into(&mut h, "Dimensions", "country");
    type_into(&mut h, "Measures", "activeUsers");
    click(&mut h, "Connect");
    until(&mut h, "the report", |a| listed(a, 1));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "googleanalytics", "property": "2001", "dimensions": ["country"], "measures": ["activeUsers"]})
    );
    h.get_by_label("Shop - GA4  (table)").click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["googleanalytics"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("Active users");
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "Shop - GA4")
    });
    assert!(!token_kept(&h, GA_TOKEN));
    assert!(srv.seen().iter().all(|r| !r.target.contains(GA_TOKEN)));
    // Data source settings: the source with its token; Clear Permissions
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| {
        rows(a).iter().any(|r| r.kind == "googleanalytics")
    });
    let r = rows(h.state());
    let row = r.iter().find(|r| r.kind == "googleanalytics").unwrap();
    assert_eq!(row.credential.as_deref(), Some("token"));
    h.get_by_label_contains("Google Analytics · ").click();
    steps(&mut h, 3);
    click(&mut h, "Clear Permissions");
    let p = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(p["kind"], "googleanalytics", "{p}");
    assert_eq!(p["clear"], true, "{p}");
    until(&mut h, "the token is cleared", |a| {
        !rows(a)
            .iter()
            .any(|r| r.kind == "googleanalytics" && r.credential.is_some())
    });
}

const SFDC_TOKEN: &str = "00Dfake!ui-salesforce-token";

#[test]
fn get_data_salesforce_stores_the_token_lists_previews_and_loads() {
    use bicraft_salesforce::fake;
    let account = fake::Object::new(
        "Account",
        &[("Id", "id"), ("Name", "string"), ("NumberOfEmployees", "int")],
        vec![json!({"Id": "001A00000000001", "Name": "Acme", "NumberOfEmployees": 120})],
    );
    let srv = fake::start(fake::Script::new(SFDC_TOKEN, vec![account], vec![])).unwrap();
    let login = srv.login_url();
    let mut h = cloud_app(|_| {});
    click(&mut h, "Get data");
    click(&mut h, "Salesforce objects");
    type_into(&mut h, "Login URL", &login);
    type_into(&mut h, "API version", "48.0");
    type_into(&mut h, "Access token", SFDC_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (c["kind"].as_str(), c["url"].as_str()),
        (Some("salesforce"), Some(login.as_str())),
        "{c}"
    );
    assert_eq!(c["token"], Value::Null, "the history keeps no token: {c}");
    until(&mut h, "the items", |a| listed(a, 1));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "salesforce", "url": login, "reports": false, "api_version": "48.0"})
    );
    // the one object comes checked and previewed (a flat list, no tree)
    until(&mut h, "the preview", previewed);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["salesforce"]), "{p}");
    h.get_by_label("NumberOfEmployees");
    h.get_by_label("Load Account");
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Account"));
    let seen = srv.seen();
    assert!(
        !seen.requests.is_empty() && seen.signed.iter().all(|ok| *ok),
        "{:?}",
        seen.requests
    );
    assert!(!token_kept(&h, SFDC_TOKEN));
    // Data source settings: the org's login URL with its token; Clear Permissions
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| {
        rows(a).iter().any(|r| r.kind == "salesforce")
    });
    let r = rows(h.state());
    let row = r.iter().find(|r| r.kind == "salesforce").unwrap();
    assert_eq!(row.credential.as_deref(), Some("token"));
    click(&mut h, &format!("Salesforce · {}", row.source));
    click(&mut h, "Clear Permissions");
    let p = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (p["kind"].as_str(), p["clear"].as_bool()),
        (Some("salesforce"), Some(true)),
        "{p}"
    );
    until(&mut h, "the token is cleared", |a| {
        !rows(a)
            .iter()
            .any(|r| r.kind == "salesforce" && r.credential.is_some())
    });
}
