//! Get data › Azure Blob Storage and Azure Data Lake Storage Gen2 (G21, G58) through the
//! accessibility tree, on an engine session whose connector talks to the scripted fake storage
//! server of `bicraft-azstorage` (never a real account): the entries' fields, Connect storing the
//! account key or token typed (kept out of the history, the field emptied) then running
//! `source.navigate`, the Navigator's containers or a container's files and its CSV files
//! appended, their preview and Load.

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
}
