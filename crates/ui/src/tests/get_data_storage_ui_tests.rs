//! Get data › Azure Blob Storage, Azure Data Lake Storage Gen2, Azure Table Storage and Azure
//! HDInsight (HDFS) (G21, G58) through the accessibility tree, on an engine session whose
//! connector talks to the scripted fake storage server of `bicraft-azstorage` (never a real
//! account): the entries' fields, Connect storing the account key or token typed (kept out of the
//! history, the field emptied) then running `source.navigate`, the Navigator's containers, tables
//! or a container's files and its CSV files appended, their preview and Load; Data source
//! settings showing an account's credential kind and changing it.

use std::path::Path;

use bicraft_azstorage::fake::{self, Blob, Script};
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::json;

use super::backstage_tests::{engine_shell, steps};
use super::get_data_ui_tests::{click, has_table, last_sent, listed, text_input, type_into, until};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// The fake account's key: "the UI test's fake account key" in base64, no secret.
const KEY: &str = "dGhlIFVJIHRlc3QncyBmYWtlIGFjY291bnQga2V5";
const TOKEN: &str = "eyJ0eXAiOiJKV1QifQ.ui-storage-token";

/// Containers `logs` and `raw`; `raw` holds two CSV files and a text file in a folder.
fn script() -> Script {
    let mut sc = Script::new(
        "shopdata",
        KEY,
        TOKEN,
        vec![
            ("logs".into(), vec![Blob::new("a.log", b"x", "text/plain")]),
            (
                "raw".into(),
                vec![
                    Blob::new("north.csv", b"Region,Amount\r\nNorth,10\r\n", "text/csv"),
                    Blob::new(
                        "south.csv",
                        b"Region,Amount\r\nSouth,32\r\nWest,5\r\n",
                        "text/csv",
                    ),
                    Blob::new("2026/eu/notes.txt", b"hello", "text/plain"),
                ],
            ),
        ],
    );
    sc.tables = vec![
        (
            "Customers".into(),
            vec![
                json!({"PartitionKey": "eu", "RowKey": "1", "Timestamp": "2026-12-14T09:30:05Z", "Name": "Contoso"}),
                json!({"PartitionKey": "us", "RowKey": "2", "Timestamp": "2026-12-14T09:30:06Z", "Name": "Fabrikam"}),
                json!({"PartitionKey": "us", "RowKey": "3", "Timestamp": "2026-12-14T09:30:07Z", "Name": "Litware"}),
            ],
        ),
        ("Orders".into(), Vec::new()),
    ];
    sc.page_size = 2;
    sc
}

/// The app on an empty model whose session reaches the fake server over plain HTTP.
fn storage_app(lang: &str) -> Harness<'static, App> {
    let make = || {
        let mut s = bicraft_engine::Session::new();
        s.execute("model.new", &json!({"name": "Shop"})).unwrap();
        s.execute("report.new", &json!({})).unwrap();
        s.dirty = false;
        s.report_dirty = false;
        s.azstorage_settings = Some(bicraft_engine::AzStorageSettings {
            encrypt: false,
            ..bicraft_engine::AzStorageSettings::default()
        });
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

/// Picks `item` in the combo box labelled `combo`.
fn pick(h: &mut Harness<'_, App>, combo: &str, item: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).click();
    steps(h, 3);
    h.get_by_label(item).click();
    steps(h, 3);
}

fn storage_secret_empty(a: &App) -> bool {
    a.cmd
        .get_data
        .as_ref()
        .is_some_and(|d| d.storage.secret.is_empty())
}

fn item_m(a: &App, name: &str) -> String {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.items.iter().find(|i| i.name == name))
        .map(|i| i.m.clone())
        .unwrap_or_default()
}

fn preview_rows(a: &App) -> Option<usize> {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.preview.as_ref())
        .and_then(|p| p.as_ref().ok())
        .map(|p| p.rows.len())
}

/// Get data › Azure Blob Storage with a container: the account key goes to `source.credentials
/// {kind: azurestorage}` (not into the history; the field is emptied), the Navigator lists the
/// container's files and its CSV files appended, the combined item previews both files' rows and
/// loads, every request signed with the key.
#[test]
fn the_blob_entry_signs_with_the_key_and_loads_a_containers_csv_files() {
    let srv = fake::start(script()).unwrap();
    let account = srv.account_url();
    let mut h = storage_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Azure Blob Storage");
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    type_into(&mut h, "Account name or URL", &account);
    type_into(&mut h, "Container", "raw");
    h.get_by_role_and_label(Role::ComboBox, "Authentication");
    type_into(&mut h, "Account key", KEY);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the key");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["account"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("azurestorage"), Some(account.as_str()), Some("key")),
        "{c}"
    );
    assert!(c["key"].is_null() && !c.to_string().contains(KEY), "{c}");
    assert!(storage_secret_empty(h.state()));
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "azurestorage", "account": account, "container": "raw"})
    );
    let m = item_m(h.state(), "raw (combined)");
    assert!(
        m.contains(&format!(
            "AzureStorage.Blobs(\"{account}\"){{[Name=\"raw\"]}}[Data]"
        )) && m.contains("Table.Combine"),
        "{m}"
    );
    h.get_by(|n| {
        n.role() == Role::Button && n.label().as_deref() == Some("raw (combined)  (files appended)")
    })
    .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", |a| preview_rows(a).is_some());
    assert_eq!(preview_rows(h.state()), Some(3));
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["azurestorage"]), "{p}");
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load raw (combined)"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "raw (combined)")
    });
    let seen = srv.seen();
    assert!(
        !seen.requests.is_empty() && seen.requests.iter().all(|r| r.auth == "key"),
        "{:?}",
        seen.requests
    );
}

/// Without a container the Navigator lists the account's containers, each its files' loadable
/// columns; an organizational account's token goes to `source.credentials` as a token.
#[test]
fn the_blob_entry_lists_containers_with_a_token() {
    let srv = fake::start(script()).unwrap();
    let account = srv.account_url();
    let mut h = storage_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Azure Blob Storage");
    type_into(&mut h, "Account name or URL", &account);
    pick(&mut h, "Authentication", "Organizational account");
    assert!(h.query_by_label("Account key").is_none());
    type_into(&mut h, "Access token", TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["authentication"], "token", "{c}");
    until(&mut h, "the containers", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"kind": "azurestorage", "account": account}));
    let m = item_m(h.state(), "raw");
    assert!(
        m.contains("Source{[Name=\"raw\"]}[Data]") && m.contains("Removed Other Columns"),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("raw  (file list)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", |a| preview_rows(a).is_some());
    assert_eq!(preview_rows(h.state()), Some(3));
    assert!(srv.seen().requests.iter().all(|r| r.auth == "token"));
}

/// Get data › Azure Data Lake Storage Gen2: a folder's URL; anonymous access stores the
/// anonymous credential, and the Navigator lists the folder's files and its CSV files appended.
#[test]
fn the_data_lake_entry_lists_a_folder_anonymously() {
    let mut sc = script();
    sc.public = true;
    let srv = fake::start(sc).unwrap();
    let url = format!("{}/raw", srv.account_url());
    let mut h = storage_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Azure Data Lake Storage Gen2");
    assert!(h.query_by_label("Container").is_none());
    type_into(&mut h, "URL", &url);
    pick(&mut h, "Authentication", "Anonymous");
    assert!(
        h.query_by(|n| n.role() == Role::PasswordInput).is_none(),
        "no secret field for anonymous access"
    );
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["authentication"], "anonymous", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"kind": "azurestorage", "url": url}));
    assert!(
        item_m(h.state(), "raw").contains(&format!("AzureStorage.DataLake(\"{url}\")")),
        "{}",
        item_m(h.state(), "raw")
    );
    assert!(srv.seen().requests.iter().all(|r| r.auth == "anonymous"));
}

/// A test shared access signature (its `sig` is no signature of anything).
const SAS: &str =
    "sv=2022-11-02&ss=b&srt=sco&sp=rl&se=2027-01-01T00%3A00%3A00Z&sig=dWktdGVzdC1zaWduYXR1cmU%3D";

/// A shared access signature typed in the Data Lake entry goes to `source.credentials` as `sas`
/// (out of the history, the field emptied), and every request carries it in its query string.
#[test]
fn the_data_lake_entry_sends_a_shared_access_signature() {
    let mut sc = script();
    sc.sas = Some(SAS.into());
    let srv = fake::start(sc).unwrap();
    let url = format!("{}/raw", srv.account_url());
    let mut h = storage_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Azure Data Lake Storage Gen2");
    type_into(&mut h, "URL", &url);
    pick(&mut h, "Authentication", "Shared access signature (SAS)");
    type_into(&mut h, "SAS token", &format!("?{SAS}"));
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["authentication"], "sas", "{c}");
    assert!(!c.to_string().contains("dWktdGVzdC"), "{c}");
    assert!(storage_secret_empty(h.state()));
    until(&mut h, "the items", |a| listed(a, 2));
    let seen = srv.seen();
    assert!(
        !seen.requests.is_empty() && seen.requests.iter().all(|r| r.authorized && r.auth == "sas"),
        "{:?}",
        seen.requests
    );
}

/// The entries' names in French.
#[test]
fn the_storage_entries_speak_french() {
    let mut h = storage_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Azure Blob Storage");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Nom ou URL du compte"));
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Conteneur"));
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Clé de compte"));
    h.get_by_role_and_label(Role::ComboBox, "Authentification");
    click(&mut h, "Azure Data Lake Storage Gen2");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("URL"));
    click(&mut h, "Azure Table Storage");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Nom ou URL du compte"));
    assert!(h.query_by_label("Conteneur").is_none());
    click(&mut h, "Azure HDInsight (HDFS)");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Conteneur"));
}

fn source_rows(a: &App) -> Vec<crate::source_settings::Row> {
    a.cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.rows.clone())
        .unwrap_or_default()
}

/// Get data › Azure Table Storage offers the account key and an organizational account only; the
/// key goes to `source.credentials`, the Navigator lists the account's tables, a table previews
/// its entities. Data source settings then shows the account with its account key and changes it
/// to a shared access signature (out of the history), and Clear Permissions forgets it.
#[test]
fn the_table_entry_lists_tables_and_settings_change_the_credential() {
    let srv = fake::start(script()).unwrap();
    let account = srv.account_url();
    let mut h = storage_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Azure Table Storage");
    assert!(h.query_by_label("Container").is_none());
    h.get_by_role_and_label(Role::ComboBox, "Authentication").click();
    steps(&mut h, 3);
    h.get_by_label("Organizational account");
    assert!(h.query_by_label("Shared access signature (SAS)").is_none());
    assert!(h.query_by_label("Anonymous").is_none());
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Account key"))
        .click();
    steps(&mut h, 3);
    type_into(&mut h, "Account name or URL", &account);
    type_into(&mut h, "Account key", KEY);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the key");
    assert_eq!(c["authentication"], "key", "{c}");
    assert!(!c.to_string().contains(KEY), "{c}");
    until(&mut h, "the tables", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "azurestorage", "account": account, "service": "table"})
    );
    assert!(
        item_m(h.state(), "Customers").contains(&format!("AzureStorage.Tables(\"{account}\")")),
        "{}",
        item_m(h.state(), "Customers")
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Customers  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", |a| preview_rows(a).is_some());
    assert_eq!(preview_rows(h.state()), Some(3));
    h.get_by_label("Content");
    assert!(srv.seen().requests.iter().all(|r| r.table && r.auth == "key"));

    // Data source settings: the account's credential kind, then a shared access signature
    click(&mut h, "Cancel");
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| !source_rows(a).is_empty());
    let key = bicraft_azstorage::key(&account);
    let row = format!("Azure Storage · {key}");
    let listed_kind = |a: &App| {
        source_rows(a)
            .iter()
            .find(|r| r.kind == "azurestorage")
            .and_then(|r| r.credential.clone())
    };
    assert_eq!(listed_kind(h.state()).as_deref(), Some("key"));
    h.get_by_label("Account key");
    click(&mut h, &row);
    click(&mut h, "Edit Permissions…");
    let combo = h.get_by_role_and_label(Role::ComboBox, "Authentication");
    assert_eq!(combo.value().as_deref(), Some("Account key"));
    assert!(
        h.query_by(|n| n.role() == Role::PasswordInput && n.value().is_some_and(|v| !v.is_empty()))
            .is_none(),
        "the key held is never shown back"
    );
    pick(&mut h, "Authentication", "Shared access signature (SAS)");
    type_into(&mut h, "SAS token", SAS);
    click(&mut h, "OK");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (
            c["kind"].as_str(),
            c["account"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("azurestorage"), Some(key.as_str()), Some("sas")),
        "{c}"
    );
    assert!(!c.to_string().contains("dWktdGVzdC"), "{c}");
    until(&mut h, "the new kind", |a| {
        listed_kind(a).as_deref() == Some("sas")
    });
    h.get_by_label("Shared access signature (SAS)");
    click(&mut h, &row);
    click(&mut h, "Clear Permissions");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c, json!({"kind": "azurestorage", "account": key, "clear": true}));
    until(&mut h, "the credential is cleared", |a| {
        !source_rows(a).iter().any(|r| r.kind == "azurestorage")
    });
}

/// Get data › Azure HDInsight (HDFS) offers anonymous access and the account key; a container's
/// files list through `HdInsight.Files`.
#[test]
fn the_hdinsight_entry_lists_a_container_anonymously() {
    let mut sc = script();
    sc.public = true;
    let srv = fake::start(sc).unwrap();
    let account = srv.account_url();
    let mut h = storage_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Azure HDInsight (HDFS)");
    type_into(&mut h, "Account name or URL", &account);
    type_into(&mut h, "Container", "raw");
    h.get_by_role_and_label(Role::ComboBox, "Authentication").click();
    steps(&mut h, 3);
    assert!(h.query_by_label("Organizational account").is_none());
    h.get_by_label("Anonymous").click();
    steps(&mut h, 3);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["authentication"], "anonymous", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "azurestorage", "account": account, "container": "raw", "service": "hdinsight"})
    );
    assert!(
        item_m(h.state(), "raw (combined)").contains(&format!("HdInsight.Files(\"{account}\", \"raw\")")),
        "{}",
        item_m(h.state(), "raw (combined)")
    );
    assert!(srv.seen().requests.iter().all(|r| r.auth == "anonymous"));
}

#[test]
fn an_amazon_s3_secret_key_stays_out_of_the_history() {
    // fake values, no secret
    const SECRET: &str = "ui-test-fake-s3-secret-access-key";
    const SESSION: &str = "ui-test-fake-s3-session-token";
    let mut h = storage_app("en-US");
    h.state_mut().run(
        crate::actions::Call {
            id: "source.credentials",
            params: json!({"kind": "amazons3", "access_key_id": "AKIAUITESTFAKEKEY01",
                "secret_access_key": SECRET, "session_token": SESSION}),
        },
        crate::app::Then::Nothing,
    );
    let c = last_sent(&h, "source.credentials").expect("the call is kept");
    assert_eq!(c["access_key_id"], "AKIAUITESTFAKEKEY01", "{c}");
    let text = c.to_string();
    assert!(!text.contains(SECRET) && !text.contains(SESSION), "{c}");
}
