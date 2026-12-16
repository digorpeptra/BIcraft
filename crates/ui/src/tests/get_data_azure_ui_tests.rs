//! Get data › Azure Cosmos DB and Azure Resource Graph (G21, G58) through the accessibility tree,
//! on an engine session whose connectors talk to the scripted fakes of `bicraft-cosmosdb` and
//! `bicraft-resourcegraph` (never a real account): the entries' fields, Connect storing the
//! account key or the token typed (kept out of the history, the field emptied) then running
//! `source.navigate`, the Navigator's items and the function each writes, their preview and Load;
//! Data source settings listing the source with its credential, sending a new one on OK and
//! clearing it.

use std::path::Path;

use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::get_data_ui_tests::{click, has_table, last_sent, listed, text_input, type_into, until};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// The fake Cosmos DB account's key: "the UI test's fake Cosmos DB key" in base64, no secret.
const COSMOS_KEY: &str = "dGhlIFVJIHRlc3QncyBmYWtlIENvc21vcyBEQiBrZXk=";
/// The fake Resource Graph endpoint's token: no secret.
const GRAPH_TOKEN: &str = "ui-test-fake-resource-graph-token";

/// The app on an empty model; `setup` points the session's connectors at the fakes.
fn azure_app(lang: &str, setup: impl Fn(&mut bicraft_engine::Session) + 'static) -> Harness<'static, App> {
    let make = move || {
        let mut s = bicraft_engine::Session::new();
        s.execute("model.new", &json!({"name": "Shop"})).unwrap();
        s.execute("report.new", &json!({})).unwrap();
        s.dirty = false;
        s.report_dirty = false;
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

fn cosmos_session(s: &mut bicraft_engine::Session) {
    s.cosmosdb_settings = Some(bicraft_engine::CosmosDbSettings {
        encrypt: false,
        ..bicraft_engine::CosmosDbSettings::default()
    });
}

fn secret_kept(h: &Harness<'_, App>, secret: &str) -> bool {
    h.state()
        .sent
        .iter()
        .any(|c| c.params.to_string().contains(secret))
}

fn credentials_sent(h: &Harness<'_, App>) -> usize {
    h.state()
        .sent
        .iter()
        .filter(|c| c.id == "source.credentials")
        .count()
}

fn token_empty(a: &App) -> bool {
    a.cmd.get_data.as_ref().is_some_and(|d| d.cloud.token.is_empty())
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

fn rows(a: &App) -> Vec<crate::source_settings::Row> {
    a.cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.rows.clone())
        .unwrap_or_default()
}

/// Picks `item` in the combo box labelled `combo`.
fn pick(h: &mut Harness<'_, App>, combo: &str, item: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).click();
    steps(h, 3);
    h.get_by_label(item).click();
    steps(h, 3);
}

/// Get data › Azure Cosmos DB: the account key goes to `source.credentials {kind: cosmosdb}`
/// (out of the history, the field emptied), the Navigator lists one database's collections, each
/// item's query `DocumentDB.Contents(url, database, collection)`, a collection previews its
/// documents with the `cosmosdb` connector, and Load shows the engine's refusal of the documents'
/// record column in the window. Data source settings lists the account with its key, takes a new
/// one (never shown back) and clears it.
#[test]
fn the_cosmos_db_entry_stores_the_key_lists_and_previews_collections() {
    use bicraft_cosmosdb::fake::{self, Script};
    let srv = fake::start(Script::new(
        COSMOS_KEY,
        vec![
            (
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
            ),
            ("Archive".into(), vec![("Old".into(), Vec::new())]),
        ],
    ))
    .unwrap();
    let url = srv.url();
    // a query of the model names the account, so Data source settings list it (the documents'
    // records expanded, as the Power Query editor's expand step writes them; never run here)
    let named = format!(
        "let\n    Source = DocumentDB.Contents(\"{url}\", \"Shop\", \"Orders\"),\n    \
         Expanded = Table.ExpandRecordColumn(Source, \"Document\", {{\"id\", \"region\"}})\nin\n    Expanded"
    );
    let mut h = azure_app("en-US", move |s| {
        cosmos_session(s);
        s.execute(
            "expression.add",
            &json!({"name": "Orders expanded", "expression": named.as_str()}),
        )
        .unwrap();
        s.dirty = false;
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure Cosmos DB");
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    type_into(&mut h, "URL", &url);
    type_into(&mut h, "Database", "Shop");
    h.get_by(|n| n.role() == Role::PasswordInput && n.label().as_deref() == Some("Account key"));
    type_into(&mut h, "Account key", COSMOS_KEY);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the key");
    assert_eq!(
        (c["kind"].as_str(), c["url"].as_str()),
        (Some("cosmosdb"), Some(url.as_str())),
        "{c}"
    );
    assert!(c["key"].is_null() && !c.to_string().contains(COSMOS_KEY), "{c}");
    assert!(token_empty(h.state()));
    until(&mut h, "the collections", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"kind": "cosmosdb", "url": url, "database": "Shop"}));
    let m = item_m(h.state(), "Shop.Orders");
    assert!(
        m.contains(&format!("DocumentDB.Contents(\"{url}\", \"Shop\", \"Orders\")")),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Shop.Orders  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", |a| preview_rows(a).is_some());
    assert_eq!(preview_rows(h.state()), Some(2));
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["cosmosdb"]), "{p}");
    h.get_by_label("Document");
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load Shop.Orders"))
        .click();
    steps(&mut h, 3);
    // the item's one column holds the documents' records, which a table cannot hold: Load says
    // so in the window (the records are expanded in the Power Query editor first)
    click(&mut h, "Load");
    let problem = |a: &App| a.cmd.get_data.as_ref().and_then(|d| d.problem.clone());
    until(&mut h, "Load's answer", |a| problem(a).is_some());
    let load = last_sent(&h, "source.load").unwrap();
    assert_eq!(load["allow_connectors"], json!(["cosmosdb"]), "{load}");
    assert_eq!(load["tables"][0]["name"], "Shop.Orders", "{load}");
    assert!(
        h.query_all_by(|n| {
            n.value()
                .is_some_and(|v| v.starts_with("⚠") && v.contains("`record` cannot be loaded"))
        })
        .next()
        .is_some(),
        "the refusal is shown in the window"
    );
    assert!(!has_table(h.state(), "Shop.Orders"));
    assert!(!secret_kept(&h, COSMOS_KEY));
    let seen = srv.seen();
    assert!(
        !seen.requests.is_empty() && seen.requests.iter().all(|r| r.authorized),
        "{:?}",
        seen.requests
    );

    // Data source settings: the account with its key, a new key on OK, Clear Permissions
    click(&mut h, "Cancel");
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| {
        rows(a).iter().any(|r| r.kind == "cosmosdb")
    });
    let key = bicraft_cosmosdb::key(&url);
    let row = |h: &mut Harness<'_, App>| {
        h.get_by_label_contains("Azure Cosmos DB · ").click();
        steps(h, 3);
    };
    let held = |a: &App| {
        rows(a)
            .iter()
            .find(|r| r.kind == "cosmosdb")
            .and_then(|r| r.credential.clone())
    };
    assert_eq!(held(h.state()).as_deref(), Some("key"));
    h.get_by_label("Account key");
    row(&mut h);
    click(&mut h, "Edit Permissions…");
    assert!(
        h.query_by(|n| n.role() == Role::PasswordInput && n.value().is_some_and(|v| !v.is_empty()))
            .is_none(),
        "the key held is never shown back"
    );
    type_into(&mut h, "Account key", COSMOS_KEY);
    let before = credentials_sent(&h);
    click(&mut h, "OK");
    assert_eq!(credentials_sent(&h), before + 1, "OK sends the key");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["kind"], "cosmosdb", "{c}");
    assert_eq!(bicraft_cosmosdb::key(c["url"].as_str().unwrap_or("")), key, "{c}");
    assert!(!c.to_string().contains(COSMOS_KEY), "{c}");
    until(&mut h, "the list again", |a| held(a).as_deref() == Some("key"));
    row(&mut h);
    click(&mut h, "Clear Permissions");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c["clear"], true, "{c}");
    until(&mut h, "the key is cleared", |a| held(a).is_none());
}

/// Get data › Azure Resource Graph: the query, a scope with its subscriptions and every record;
/// the token goes to `source.credentials {kind: resourcegraph}` (out of the history), the
/// Navigator's one item writes `AzureResourceGraph.Query`, previews and loads with the
/// `resourcegraph` connector. Data source settings lists the session's one source with its token,
/// takes a new one, offers Sign in… and clears it.
#[test]
fn the_resource_graph_entry_runs_a_query_and_settings_take_its_token() {
    use bicraft_resourcegraph::fake::{self, Script};
    let mut sc = Script::new(
        GRAPH_TOKEN,
        &[("name", "string"), ("cores", "integer")],
        vec![
            vec![json!("vm1"), json!(4)],
            vec![json!("vm2"), json!(8)],
            vec![json!("vm3"), Value::Null],
        ],
    );
    sc.page_size = 2;
    let srv = fake::start(sc).unwrap();
    let endpoint = srv.url();
    let mut h = azure_app("en-US", move |s| {
        s.resourcegraph_settings = Some(bicraft_engine::ResourceGraphSettings {
            endpoint: endpoint.clone(),
            encrypt: false,
            ..bicraft_engine::ResourceGraphSettings::default()
        });
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure Resource Graph");
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    h.get_by(|n| n.role() == Role::MultilineTextInput && n.label().as_deref() == Some("Query"));
    type_into(&mut h, "Query", "Resources | project name, cores");
    pick(&mut h, "Scope", "Subscription");
    type_into(&mut h, "Subscriptions", "sub-a, sub-b");
    h.get_by(|n| {
        n.role() == Role::CheckBox
            && n.label()
                .as_deref()
                .is_some_and(|l| l.starts_with("Every record"))
    })
    .click();
    steps(&mut h, 3);
    type_into(&mut h, "Access token", GRAPH_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(c["kind"], "resourcegraph", "{c}");
    assert!(
        c["token"].is_null() && !c.to_string().contains(GRAPH_TOKEN),
        "{c}"
    );
    assert!(token_empty(h.state()));
    until(&mut h, "the query's item", |a| listed(a, 1));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({
            "kind": "resourcegraph",
            "query": "Resources | project name, cores",
            "scope": "Subscription",
            "subscriptions": "sub-a, sub-b",
            "result_truncated": false,
        })
    );
    let m = item_m(h.state(), "Query");
    assert!(
        m.contains(
            "AzureResourceGraph.Query(\"Resources | project name, cores\", \"Subscription\", \"sub-a, sub-b\", null, \
             [resultTruncated = false])"
        ),
        "{m}"
    );
    // a source of one item comes checked and shown
    until(&mut h, "the preview", |a| preview_rows(a).is_some());
    assert_eq!(preview_rows(h.state()), Some(3));
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["resourcegraph"]), "{p}");
    h.get_by_label("cores");
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Query"));
    assert!(!secret_kept(&h, GRAPH_TOKEN));
    let seen = srv.seen();
    assert!(
        !seen.requests.is_empty() && seen.requests.iter().all(|r| r.authorized),
        "{:?}",
        seen.requests
    );

    // Data source settings: the session's one source, its token, a new one, Sign in…, Clear
    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| {
        rows(a).iter().any(|r| r.kind == "resourcegraph")
    });
    let held = |a: &App| {
        rows(a)
            .iter()
            .find(|r| r.kind == "resourcegraph")
            .and_then(|r| r.credential.clone())
    };
    assert_eq!(held(h.state()).as_deref(), Some("token"));
    let row = "Azure Resource Graph · AzureResourceGraph";
    click(&mut h, row);
    assert!(
        !h.get_by_label("Sign in…").accesskit_node().is_disabled(),
        "Resource Graph signs in with an organizational account"
    );
    click(&mut h, "Edit Permissions…");
    type_into(&mut h, "Access token", GRAPH_TOKEN);
    let before = credentials_sent(&h);
    click(&mut h, "OK");
    assert_eq!(credentials_sent(&h), before + 1, "OK sends the token");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c, json!({"kind": "resourcegraph", "token": null}), "{c}");
    until(&mut h, "the list again", |a| held(a).as_deref() == Some("token"));
    click(&mut h, row);
    click(&mut h, "Clear Permissions");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(c, json!({"kind": "resourcegraph", "clear": true}));
    until(&mut h, "the token is cleared", |a| held(a).is_none());
}

/// The entries' fields in French.
#[test]
fn the_azure_entries_speak_french() {
    let mut h = azure_app("fr-FR", cosmos_session);
    click(&mut h, "Obtenir des données");
    click(&mut h, "Azure Cosmos DB");
    for label in ["URL", "Base de données", "Clé de compte"] {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label));
    }
    click(&mut h, "Azure Resource Graph");
    for label in [
        "Requête",
        "Abonnements",
        "Groupes d'administration",
        "Jeton d'accès",
    ] {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label));
    }
    h.get_by_role_and_label(Role::ComboBox, "Étendue");
}
