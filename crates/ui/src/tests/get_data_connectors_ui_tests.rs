//! Get data › Azure Cost Management, Microsoft Outlook Calendar, AtScale cubes and SQL Server
//! Analysis Services database (G21, G58) through the accessibility tree, on an engine session
//! whose connectors talk to the scripted fakes of `bicraft-resourcegraph` (its Cost Management
//! API), `bicraft-webdata` (its Microsoft Graph) and `bicraft-xmla` (its XML for Analysis
//! endpoint, also in its AtScale mode), never a real service: each entry's fields, Connect storing
//! the credential typed (kept out of the history) then running `source.navigate` with the entry's
//! kind, the function the Navigator's items write, a preview and Load, or for a cube the reason it
//! does not load as it is, then its fields chosen in the Navigator's tree making it a view that
//! previews and loads; Tab order and French names; and the shared Sign in with Microsoft
//! Entra ID section on the entries that gained it (each signing in for its own source). Get data ›
//! Smartsheet against `bicraft-webdata`'s fake Smartsheet API (the region sent, the pasted token
//! out of the history, Navigator, preview, Load, its workspaces and folders opened as levels),
//! Data source settings editing and clearing the AtScale and Analysis Services endpoints'
//! credentials, never showing a secret held; Get data › Azure Synapse Analytics workspace against
//! `bicraft-sqlserver`'s fake Azure Resource Manager and TDS server (each level opened, a pool's
//! table previewed and loaded, both sign-ins) and Data Virtuality LDW against `bicraft-postgres`'s
//! fake server (its function, the login out of the history, preview, Load). Get data › SIS-CC
//! SDMX against `bicraft-webdata`'s fake SDMX service (the call as one item, checked and
//! previewed at once, then loaded), Cognite Data Fusion (OData) against its fake Cognite OData
//! service and Power BI datamarts against `bicraft-sqlserver`'s fake TDS server (Navigator,
//! preview, Load, each sign-in's host), with Tab order and French names.

use std::sync::Arc;

use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::get_data_service_ui_tests::{connect_off, memory_sign_ins, new_app, secret_kept};
use super::get_data_ui_tests::{
    click, count_sent, has_table, item_m, last_sent, listed, preview_rows, previewed, text_input, type_into,
    until,
};
use crate::App;

/// Clicks the Navigator's item shown as `label` (its name and kind).
fn pick_item(h: &mut Harness<'_, App>, label: &str) {
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
        .click();
    steps(h, 3);
}

/// Clicks the radio button `label`.
fn radio(h: &mut Harness<'_, App>, label: &str) {
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some(label))
        .click();
    steps(h, 3);
}

/// The Navigator's items: (name, kind).
fn items(a: &App) -> Vec<(String, String)> {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .map(|n| n.items.iter().map(|i| (i.name.clone(), i.kind.clone())).collect())
        .unwrap_or_default()
}

/// The Navigator's preview error, if the item shown has one.
fn preview_error(a: &App) -> Option<String> {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.preview.as_ref())
        .and_then(|p| p.as_ref().err().cloned())
}

/// Whether the service form's secret field is empty (the secret was sent, not kept).
fn secret_empty(a: &App) -> bool {
    a.cmd
        .get_data
        .as_ref()
        .is_some_and(|d| d.service.secret.is_empty())
}

// the token of the fake Cost Management API only
const COST_TOKEN: &str = "eyJ.ui-cost-management-token.sig";

/// Get data › Azure Cost Management: Connect waits for the scope value and the months, then lists
/// the enrollment's tables through `source.navigate {kind: costmanagement, scope, scope_value,
/// months, start_date, end_date}` without a request; an item writes
/// `AzureCostManagement.Tables` with the dates, previews across the fake's pages with Azure
/// Resource Graph's token and loads.
#[test]
fn the_cost_management_entry_lists_the_tables_previews_and_loads() {
    use bicraft_resourcegraph::fake::cost as fake_cost;
    let mut script = fake_cost::Script::new(COST_TOKEN).list(
        "reservationTransactions",
        vec![
            json!({"eventDate": "2026-01-02T00:00:00Z", "quantity": 1, "description": "first"}),
            json!({"eventDate": "2026-01-03T00:00:00Z", "quantity": 2, "description": "second"}),
            json!({"eventDate": "2026-01-04T00:00:00Z", "quantity": 3, "description": "third"}),
        ],
    );
    script.page_size = 2;
    let srv = fake_cost::start(script).unwrap();
    let endpoint = srv.url();
    let mut h = new_app("en-US", move |s| {
        s.resourcegraph_settings = Some(bicraft_engine::ResourceGraphSettings {
            endpoint: endpoint.clone(),
            encrypt: false,
            ..bicraft_engine::ResourceGraphSettings::default()
        });
        // the token Azure Resource Graph's sign-in would have given
        s.execute(
            "source.credentials",
            &json!({"kind": "resourcegraph", "token": COST_TOKEN}),
        )
        .unwrap();
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure Cost Management");
    assert!(connect_off(&h));
    type_into(&mut h, "Scope value", "100");
    assert!(connect_off(&h), "the months are required");
    type_into(&mut h, "Number of months", "x");
    click(&mut h, "Connect");
    assert_eq!(count_sent(&h, "source.navigate"), 0, "months must be a number");
    type_into(&mut h, "Number of months", "0");
    type_into(&mut h, "Start date", "2026-01-01");
    type_into(&mut h, "End date", "2026-01-31");
    click(&mut h, "Connect");
    until(&mut h, "the tables", |a| {
        items(a).iter().any(|(n, _)| n == "RI transactions")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "costmanagement", "scope": "Enrollment Number", "scope_value": "100", "months": 0,
               "start_date": "2026-01-01", "end_date": "2026-01-31"})
    );
    assert!(
        srv.seen().requests.is_empty(),
        "the tables are listed without a request"
    );
    let m = item_m(h.state(), "RI transactions");
    assert!(
        m.contains(
            "AzureCostManagement.Tables(\"Enrollment Number\", \"100\", 0, [startDate = #date(2026, 1, 1)"
        ) && m.contains("Source{[Key=\"ritransactions\"]}[Data]"),
        "{m}"
    );
    pick_item(&mut h, "RI transactions  (table)");
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 3);
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load RI transactions"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "RI transactions")
    });
    assert!(!secret_kept(&h, COST_TOKEN));
}

/// Get data › Microsoft Outlook Calendar: nothing to type; Connect sends Learn's two options
/// (`source.navigate {kind: outlook_calendar, hierarchical, column_view}`): without hierarchical
/// navigation and with every column, one Events item; with it, the signed-in user's calendars,
/// each writing `MicrosoftGraphCalendar.Contents`, previewed from the fake Graph with the token
/// held for it; Load names the record columns the model does not take.
#[test]
fn the_outlook_entry_lists_and_previews_the_calendars() {
    use bicraft_webdata::fake;
    let srv = fake::start_outlook().unwrap();
    let root = srv.url(fake::GRAPH_ROOT);
    let mut h = new_app("en-US", move |s| {
        s.graph_root = Some(root.clone());
        // the token Microsoft Graph's sign-in would have given, for the fake's root
        s.execute(
            "source.credentials",
            &json!({"kind": "web", "url": root, "authentication": "bearer", "token": fake::OUTLOOK_TOKEN}),
        )
        .unwrap();
    });
    click(&mut h, "Get data");
    click(&mut h, "Microsoft Outlook Calendar");
    assert!(!connect_off(&h), "nothing to type");
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Hierarchical navigation"))
        .click();
    steps(&mut h, 3);
    radio(&mut h, "All");
    click(&mut h, "Connect");
    until(&mut h, "the events", |a| listed(a, 1));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "outlook_calendar", "hierarchical": false, "column_view": "All"})
    );
    click(&mut h, "Back");
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Hierarchical navigation"))
        .click();
    steps(&mut h, 3);
    radio(&mut h, "Basic");
    click(&mut h, "Connect");
    until(&mut h, "the calendars", |a| listed(a, 3));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "outlook_calendar", "hierarchical": true, "column_view": "Basic"})
    );
    let m = item_m(h.state(), "Calendar");
    assert!(m.contains("MicrosoftGraphCalendar.Contents("), "{m}");
    pick_item(&mut h, "Calendar  (table)");
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 3);
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load Calendar"))
        .click();
    steps(&mut h, 3);
    // its start, end, location and organizer are records, which the model does not take: Load
    // says so instead of loading part of the table
    click(&mut h, "Load");
    until(&mut h, "the reason the table does not load", |a| {
        a.cmd
            .get_data
            .as_ref()
            .and_then(|d| d.problem.as_deref())
            .is_some_and(|p| p.contains("record"))
    });
    assert!(!has_table(h.state(), "Calendar"));
}

/// A synthetic cube of the database `catalog`, with the perspective `Lite`.
fn cube(catalog: &str, name: &str) -> bicraft_xmla::fake::Cube {
    use bicraft_xmla::fake;
    fake::Cube {
        catalog: catalog.into(),
        name: name.into(),
        perspectives: vec!["Lite".into()],
        levels: vec![fake::Level {
            dimension: "[Customer]".into(),
            hierarchy: "[Customer].[City]".into(),
            unique_name: "[Customer].[City].[City]".into(),
            members: vec!["Lyon".into()],
        }],
        measures: vec![fake::Measure {
            unique_name: "[Measures].[Units]".into(),
            name: "Units".into(),
            data_type: 20,
            xsd: "xsd:long".into(),
            folder: String::new(),
        }],
        facts: vec![fake::Fact {
            members: vec!["Lyon".into()],
            values: vec![Some(2.0)],
        }],
    }
}

/// A session that reaches the fake endpoint over plain HTTP.
fn plain_xmla(s: &mut bicraft_engine::Session) {
    s.xmla_settings = Some(bicraft_engine::XmlaSettings {
        encrypt: false,
        ..bicraft_engine::XmlaSettings::default()
    });
}

/// The cube items' check boxes: (label, enabled).
fn load_boxes(h: &Harness<'_, App>, names: &[&str]) -> Vec<bool> {
    names
        .iter()
        .map(|n| {
            let label = format!("Load {n}");
            !h.get_by(|x| x.role() == Role::CheckBox && x.label().as_deref() == Some(label.as_str()))
                .accesskit_node()
                .is_disabled()
        })
        .collect()
}

// the fake XMLA endpoint's credentials only
const ATSCALE_TOKEN: &str = "ui-atscale-api-token";
const AS_USER: &str = "analyst";
const AS_PASSWORD: &str = "ui-xmla-password";

/// Get data › AtScale cubes: the endpoint's URL and an API token, sent to `source.credentials
/// {kind: atscale, authentication: token}` (out of the history, the field emptied), then the
/// catalogs' cubes and perspectives (`source.navigate {kind: atscale, server}`), each writing
/// `AtScale.Cubes`: their check boxes are off and a click shows why a cube does not load as it is.
#[test]
fn the_atscale_entry_stores_the_token_and_lists_cubes_that_do_not_load_as_they_are() {
    use bicraft_xmla::fake::{self, Request, Script};
    let c = cube("Sales Insights", "Internet Sales");
    let srv = fake::start(Script::bearer(
        ATSCALE_TOKEN,
        Arc::new(move |r: &Request| {
            c.answer(r).unwrap_or(fake::Reply::Fault {
                code: 1,
                text: "unexpected".into(),
            })
        }),
    ))
    .unwrap();
    let url = srv.atscale_url();
    let mut h = new_app("en-US", plain_xmla);
    click(&mut h, "Get data");
    click(&mut h, "AtScale cubes");
    assert!(connect_off(&h));
    assert!(
        h.query_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("Anonymous"))
            .is_none(),
        "AtScale takes a user name and password or an API token"
    );
    assert!(
        h.query_by_label("Sign in with Microsoft Entra ID").is_none(),
        "AtScale's own sign-in"
    );
    type_into(&mut h, "Server", &url);
    radio(&mut h, "API token");
    type_into(&mut h, "API token", ATSCALE_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (
            c["kind"].as_str(),
            c["server"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("atscale"), Some(url.as_str()), Some("token")),
        "{c}"
    );
    assert!(!secret_kept(&h, ATSCALE_TOKEN));
    assert!(secret_empty(h.state()));
    until(&mut h, "the cubes", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "atscale", "server": url})
    );
    assert_eq!(
        items(h.state()),
        [
            ("Sales Insights.Internet Sales".to_string(), "Cube".to_string()),
            ("Sales Insights.Lite".to_string(), "Perspective".to_string())
        ]
    );
    assert!(item_m(h.state(), "Sales Insights.Lite").contains("AtScale.Cubes("));
    assert_eq!(
        load_boxes(&h, &["Sales Insights.Internet Sales", "Sales Insights.Lite"]),
        [false, false]
    );
    let previews = count_sent(&h, "query.preview");
    pick_item(&mut h, "Sales Insights.Lite  (perspective)");
    let why = preview_error(h.state()).unwrap_or_default();
    assert!(why.contains("Cube.Transform"), "{why}");
    assert_eq!(count_sent(&h, "query.preview"), previews, "nothing to preview");
    assert!(h.get_by_label("Load").accesskit_node().is_disabled());
}

/// Get data › SQL Server Analysis Services database: the URL of msmdpump.dll and a user name and
/// password, sent to `source.credentials {kind: analysisservices, authentication: basic}` (the
/// password out of the history), then the Navigator of every database's cubes and perspectives
/// read from the fake XMLA endpoint (`source.navigate {kind: analysisservices, server}`), then one
/// database's (`database`), each writing `AnalysisServices.Database(s)` and not loadable as it is.
#[test]
fn the_analysis_services_entry_lists_the_cubes_of_the_fake_endpoint() {
    use bicraft_xmla::fake::{self, Reply, Request, Script};
    let c = cube("Shop", "Sales");
    let srv = fake::start(Script::basic(
        AS_USER,
        AS_PASSWORD,
        Arc::new(move |r: &Request| {
            if r.method == "Discover" && r.request_type == "DBSCHEMA_CATALOGS" {
                return Reply::rowset(&[("CATALOG_NAME", "xsd:string")], &[vec!["Shop"]]);
            }
            c.answer(r).unwrap_or(Reply::Fault {
                code: 1,
                text: "unexpected".into(),
            })
        }),
    ))
    .unwrap();
    let url = srv.url();
    let mut h = new_app("en-US", plain_xmla);
    click(&mut h, "Get data");
    click(&mut h, "SQL Server Analysis Services database");
    assert!(connect_off(&h));
    type_into(&mut h, "Server", "bi.example.com");
    click(&mut h, "Connect");
    assert_eq!(count_sent(&h, "source.navigate"), 0, "a URL is required");
    type_into(&mut h, "Server", &url);
    type_into(&mut h, "User name", AS_USER);
    type_into(&mut h, "Password", AS_PASSWORD);
    click(&mut h, "Connect");
    let sent = last_sent(&h, "source.credentials").expect("Connect stores the login");
    assert_eq!(
        (
            sent["kind"].as_str(),
            sent["authentication"].as_str(),
            sent["user"].as_str()
        ),
        (Some("analysisservices"), Some("basic"), Some(AS_USER)),
        "{sent}"
    );
    assert!(!secret_kept(&h, AS_PASSWORD));
    assert!(secret_empty(h.state()));
    until(&mut h, "the cubes", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "analysisservices", "server": url})
    );
    assert_eq!(
        items(h.state()),
        [
            ("Shop.Sales".to_string(), "Cube".to_string()),
            ("Shop.Lite".to_string(), "Perspective".to_string())
        ]
    );
    assert!(item_m(h.state(), "Shop.Sales").contains("AnalysisServices.Databases("));
    assert_eq!(load_boxes(&h, &["Shop.Sales", "Shop.Lite"]), [false, false]);
    pick_item(&mut h, "Shop.Sales  (cube)");
    let why = preview_error(h.state()).unwrap_or_default();
    assert!(why.contains("Cube.Transform"), "{why}");
    // one database: its cubes, through AnalysisServices.Database
    click(&mut h, "Back");
    type_into(&mut h, "Database", "Shop");
    type_into(&mut h, "Password", AS_PASSWORD);
    click(&mut h, "Connect");
    until(&mut h, "the database's cubes", |a| {
        listed(a, 2) && item_m(a, "Shop.Lite").contains("AnalysisServices.Database(")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "analysisservices", "server": url, "database": "Shop"})
    );
    assert!(srv.seen().iter().all(|x| x.authorized));
}

/// A cube of the database `Shop`: `[Customer]` (hierarchy City, level City) and `[Product]`
/// (Color), the measures Units (display folder Volume) and Amount.
fn field_cube() -> bicraft_xmla::fake::Cube {
    use bicraft_xmla::fake;
    let level = |dimension: &str, hierarchy: &str, members: &[&str]| fake::Level {
        dimension: dimension.into(),
        hierarchy: hierarchy.into(),
        unique_name: format!("{hierarchy}.{}", &hierarchy[hierarchy.rfind('[').unwrap_or(0)..]),
        members: members.iter().map(|m| m.to_string()).collect(),
    };
    let measure = |name: &str, folder: &str| fake::Measure {
        unique_name: format!("[Measures].[{name}]"),
        name: name.into(),
        data_type: 20,
        xsd: "xsd:long".into(),
        folder: folder.into(),
    };
    let fact = |city: &str, color: &str, units: f64| fake::Fact {
        members: vec![city.into(), color.into()],
        values: vec![Some(units), Some(units * 10.0)],
    };
    fake::Cube {
        catalog: "Shop".into(),
        name: "Sales".into(),
        perspectives: Vec::new(),
        levels: vec![
            level("[Customer]", "[Customer].[City]", &["Lyon", "Paris"]),
            level("[Product]", "[Product].[Color]", &["Red", "Blue"]),
        ],
        measures: vec![measure("Units", "Volume"), measure("Amount", "")],
        facts: vec![
            fact("Paris", "Red", 3.0),
            fact("Paris", "Blue", 4.0),
            fact("Lyon", "Red", 2.0),
        ],
    }
}

/// Lists the cubes of the fake endpoint's database `Shop` in the Navigator (in `lang`).
fn cube_navigator(lang: &str) -> (Harness<'static, App>, String, bicraft_xmla::fake::FakeServer) {
    use bicraft_xmla::fake::{self, Reply, Request, Script};
    let c = field_cube();
    let srv = fake::start(Script::basic(
        AS_USER,
        AS_PASSWORD,
        Arc::new(move |r: &Request| {
            c.answer(r).unwrap_or(Reply::Fault {
                code: 1,
                text: "unexpected".into(),
            })
        }),
    ))
    .unwrap();
    let url = srv.url();
    let fr = lang.starts_with("fr");
    let mut h = new_app(lang, plain_xmla);
    click(&mut h, if fr { "Obtenir des données" } else { "Get data" });
    click(
        &mut h,
        if fr {
            "Base de données SQL Server Analysis Services"
        } else {
            "SQL Server Analysis Services database"
        },
    );
    type_into(&mut h, if fr { "Serveur" } else { "Server" }, &url);
    type_into(&mut h, if fr { "Base de données" } else { "Database" }, "Shop");
    type_into(
        &mut h,
        if fr { "Nom d'utilisateur" } else { "User name" },
        AS_USER,
    );
    type_into(&mut h, if fr { "Mot de passe" } else { "Password" }, AS_PASSWORD);
    click(&mut h, if fr { "Se connecter" } else { "Connect" });
    until(&mut h, "the cube", |a| listed(a, 1));
    (h, url, srv)
}

/// Whether the fields of the Navigator's first item are read.
fn fields_read(a: &App) -> bool {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.cubes.get(&0))
        .is_some_and(|c| matches!(c.fields, Some(Ok(_))))
}

/// The error of the Navigator's first item (why it does not load).
fn first_error(a: &App) -> Option<String> {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.items.first())
        .and_then(|i| i.error.clone())
}

/// The preview's column names.
fn preview_columns(a: &App) -> Vec<String> {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.preview.as_ref())
        .and_then(|p| p.as_ref().ok())
        .map(|p| p.columns.iter().map(|(n, _)| n.clone()).collect())
        .unwrap_or_default()
}

/// Presses `key` alone.
fn press(h: &mut Harness<'_, App>, key: Key) {
    h.key_press_modifiers(Modifiers::NONE, key);
    steps(h, 3);
}

/// A cube's fields in the Navigator (G21, G58): a click on the cube lists its dimensions,
/// hierarchies, levels and measures (`source.navigate {view}`) as a closed tree; the keyboard
/// opens a dimension and its hierarchy and Space checks a level, which gives the item its
/// `Cube.Transform` query, ticks it and previews it; unchecking it makes it not loadable again; a
/// measure checked in its display folder adds a column; Load writes the table into the model.
#[test]
fn a_cubes_fields_choose_its_view_which_previews_and_loads() {
    let (mut h, url, _srv) = cube_navigator("en-US");
    assert_eq!(load_boxes(&h, &["Shop.Sales"]), [false]);
    pick_item(&mut h, "Shop.Sales  (cube)");
    until(&mut h, "the cube's fields", fields_read);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "analysisservices", "server": url, "database": "Shop",
               "view": {"database": "Shop", "cube": "Sales", "view": "Sales"}, "fields": []})
    );
    let tree = |h: &Harness<'_, App>, label: &str| {
        h.query_by(|n| n.role() == Role::TreeItem && n.label().as_deref() == Some(label))
            .is_some()
    };
    assert!(tree(&h, "Customer  (dimension)") && tree(&h, "Measures  (measures)"));
    assert!(!tree(&h, "City  (hierarchy)"), "folders start closed");
    // the keyboard: open Customer and its hierarchy, check the level
    h.get_by(|n| n.role() == Role::TreeItem && n.label().as_deref() == Some("Customer  (dimension)"))
        .focus();
    steps(&mut h, 2);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowDown);
    assert!(
        h.get_by(|n| n.role() == Role::TreeItem && n.label().as_deref() == Some("City  (hierarchy)"))
            .is_focused()
    );
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowDown);
    let level = |h: &Harness<'_, App>| {
        h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("City  (level)"))
            .accesskit_node()
            .toggled()
    };
    assert_eq!(level(&h), Some(egui::accesskit::Toggled::False));
    press(&mut h, Key::Space);
    until(&mut h, "the level's preview", |a| {
        first_error(a).is_none() && previewed(a)
    });
    assert_eq!(level(&h), Some(egui::accesskit::Toggled::True));
    assert!(item_m(h.state(), "Shop.Sales").contains("Cube.Transform("));
    assert_eq!(preview_columns(h.state()), ["Customer.City"]);
    assert_eq!(load_boxes(&h, &["Shop.Sales"]), [true], "a view of fields loads");
    // no field: the cube is not loadable again
    press(&mut h, Key::Space);
    until(&mut h, "the reason again", |a| first_error(a).is_some());
    assert!(h.get_by_label("Load").accesskit_node().is_disabled());
    press(&mut h, Key::Space);
    until(&mut h, "the level again", |a| {
        first_error(a).is_none() && previewed(a)
    });
    // a measure of a display folder
    for folder in ["Measures  (measures)", "Volume  (folder)"] {
        h.get_by(|n| n.role() == Role::TreeItem && n.label().as_deref() == Some(folder))
            .click();
        steps(&mut h, 3);
    }
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Units  (measure)"))
        .click();
    steps(&mut h, 2);
    until(&mut h, "the measure's column", |a| preview_columns(a).len() == 2);
    assert_eq!(preview_columns(h.state()), ["Customer.City", "Units"]);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap()["fields"],
        json!(["[Customer].[City].[City]", "[Measures].[Units]"])
    );
    assert_eq!(preview_rows(h.state()), 2);
    click(&mut h, "Load");
    until(&mut h, "the cube's table", |a| has_table(a, "Shop.Sales"));
}

/// The cube's fields in French and by Tab: the item's label, then each row of its open tree,
/// then the Navigator's next control; every row named after its caption and its kind in French.
#[test]
fn a_cubes_fields_take_tab_and_speak_french() {
    let (mut h, _url, _srv) = cube_navigator("fr-FR");
    pick_item(&mut h, "Shop.Sales  (cube)");
    until(&mut h, "the cube's fields", fields_read);
    for folder in ["Customer  (dimension)", "Mesures  (mesures)"] {
        h.get_by(|n| n.role() == Role::TreeItem && n.label().as_deref() == Some(folder))
            .click();
        steps(&mut h, 3);
    }
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Shop.Sales  (cube)"))
        .focus();
    steps(&mut h, 2);
    let stops: [(Role, &str); 6] = [
        (Role::TreeItem, "Customer  (dimension)"),
        (Role::TreeItem, "City  (hiérarchie)"),
        (Role::TreeItem, "Product  (dimension)"),
        (Role::TreeItem, "Mesures  (mesures)"),
        (Role::CheckBox, "Amount  (mesure)"),
        (Role::TreeItem, "Volume  (dossier)"),
    ];
    for (role, label) in stops {
        press(&mut h, Key::Tab);
        assert!(
            h.get_by(|n| n.role() == role && n.label().as_deref() == Some(label))
                .is_focused(),
            "{label}"
        );
    }
}

type Stop = (fn(Role) -> bool, &'static str);

/// Tab moves through every field of the four new entries, the sign-in's included where they have
/// it.
#[test]
fn the_new_entries_fields_take_tab() {
    let mut h = new_app("en-US", |_| {});
    let tab = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::NONE, Key::Tab);
        steps(h, 2);
    };
    let radio = |r: Role| r == Role::RadioButton;
    let check = |r: Role| r == Role::CheckBox;
    let button = |r: Role| r == Role::Button;
    let walk = |h: &mut Harness<'_, App>, stops: &[Stop]| {
        for (role, next) in stops {
            tab(h);
            assert!(
                h.get_by(|n| role(n.role()) && n.label().as_deref() == Some(*next))
                    .is_focused(),
                "{next}"
            );
        }
    };
    let sign_in: [Stop; 7] = [
        (radio, "In the browser"),
        (radio, "With a device code"),
        (text_input, "Application ID"),
        (text_input, "Tenant"),
        (text_input, "Authority"),
        (check, "Stay signed in (kept in this computer's credential store)"),
        (button, "Sign in with Microsoft Entra ID"),
    ];
    let start = |h: &mut Harness<'_, App>, entry: &str, field: &str| {
        click(h, entry);
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(field))
            .click();
        steps(h, 2);
    };
    click(&mut h, "Get data");
    start(&mut h, "Azure Cost Management", "Scope value");
    let cost: [Stop; 3] = [
        (text_input, "Number of months"),
        (text_input, "Start date"),
        (text_input, "End date"),
    ];
    walk(&mut h, &cost);
    walk(&mut h, &sign_in);
    // Outlook Calendar: its options, then the sign-in
    click(&mut h, "Microsoft Outlook Calendar");
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Hierarchical navigation"))
        .focus();
    steps(&mut h, 2);
    walk(&mut h, &[(radio, "Basic"), (radio, "All")]);
    walk(&mut h, &sign_in);
    // AtScale: the URL, the credential's kind and fields; no Entra sign-in
    start(&mut h, "AtScale cubes", "Server");
    walk(
        &mut h,
        &[
            (radio, "User name and password"),
            (radio, "API token"),
            (text_input, "User name"),
            (text_input, "Password"),
        ],
    );
    // Analysis Services: the URL, the database, the credential, then the sign-in (its button
    // takes focus once the endpoint's URL is typed)
    click(&mut h, "SQL Server Analysis Services database");
    type_into(&mut h, "Server", "https://bi.example.test/olap/msmdpump.dll");
    walk(
        &mut h,
        &[
            (text_input, "Database"),
            (radio, "User name and password"),
            (radio, "Access token"),
            (radio, "Anonymous"),
            (text_input, "User name"),
            (text_input, "Password"),
        ],
    );
    walk(&mut h, &sign_in);
}

/// The four new entries in French: their names, fields and options.
#[test]
fn the_new_entries_speak_french() {
    let mut h = new_app("fr-FR", |_| {});
    let field = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label));
    };
    let role = |h: &Harness<'_, App>, r: Role, label: &str| {
        h.get_by(|n| n.role() == r && n.label().as_deref() == Some(label));
    };
    click(&mut h, "Obtenir des données");
    click(&mut h, "Azure Cost Management");
    for f in [
        "Valeur de l'étendue",
        "Nombre de mois",
        "Date de début",
        "Date de fin",
    ] {
        field(&h, f);
    }
    role(&h, Role::RadioButton, "Numéro d'inscription");
    role(&h, Role::RadioButton, "Étendue saisie manuellement");
    h.get_by_label("Se connecter avec Microsoft Entra ID");
    click(&mut h, "Calendrier Microsoft Outlook");
    role(&h, Role::CheckBox, "Navigation hiérarchique");
    role(&h, Role::RadioButton, "De base");
    role(&h, Role::RadioButton, "Toutes");
    h.get_by_label("Affichage des colonnes");
    click(&mut h, "Cubes AtScale");
    field(&h, "Serveur");
    role(&h, Role::RadioButton, "Nom d'utilisateur et mot de passe");
    role(&h, Role::RadioButton, "Jeton d'API");
    click(&mut h, "Base de données SQL Server Analysis Services");
    field(&h, "Serveur");
    field(&h, "Base de données");
    role(&h, Role::RadioButton, "Jeton d'accès");
    role(&h, Role::RadioButton, "Anonyme");
    h.get_by_label("Se connecter avec Microsoft Entra ID");
}

/// Sign in with Microsoft Entra ID on the entries that gained it runs `source.sign_in` for each
/// one's own source, with the engine's default scope (none sent) but Starburst's, which its
/// coordinator's application names: the cluster typed (Azure Data Explorer), Azure Resource
/// Manager's one source (Azure Resource Graph, Azure Cost Management), the storage account typed
/// and OneLake's, the Analysis Services endpoint typed (a server name refused before anything
/// runs) and Microsoft Graph (Outlook Calendar).
#[test]
fn the_newly_covered_entries_sign_in_for_their_own_source() {
    let p = bicraft_auth::fake_provider::start().unwrap();
    let mut h = new_app("en-US", memory_sign_ins);
    let sign_in = |h: &mut Harness<'_, App>| -> Option<Value> {
        let before = count_sent(h, "source.sign_in");
        click(h, "Sign in with Microsoft Entra ID");
        (count_sent(h, "source.sign_in") > before)
            .then(|| last_sent(h, "source.sign_in"))
            .flatten()
    };
    // (kind, server, account, url, scope) of a source.sign_in sent
    let what = |v: Option<Value>| {
        v.map(|v| {
            let t = |k: &str| v[k].as_str().map(str::to_string);
            (t("kind"), t("server"), t("account"), t("url"), t("scope"))
        })
    };
    let some = |kind: &str, server: Option<&str>, account: Option<&str>, url: Option<&str>| {
        Some((
            Some(kind.to_string()),
            server.map(str::to_string),
            account.map(str::to_string),
            url.map(str::to_string),
            None,
        ))
    };
    let off = |h: &Harness<'_, App>| {
        h.get_by_label("Sign in with Microsoft Entra ID")
            .accesskit_node()
            .is_disabled()
    };
    click(&mut h, "Get data");
    click(&mut h, "Azure Data Explorer (Kusto)");
    type_into(&mut h, "Application ID", bicraft_auth::fake_provider::CLIENT_ID);
    type_into(&mut h, "Authority", &p.authority());
    assert!(off(&h), "no cluster typed");
    let cluster = "https://help.kusto.example.test";
    type_into(&mut h, "Cluster", cluster);
    assert_eq!(what(sign_in(&mut h)), some("kusto", Some(cluster), None, None));
    click(&mut h, "Azure Resource Graph");
    assert_eq!(what(sign_in(&mut h)), some("resourcegraph", None, None, None));
    click(&mut h, "Azure Cost Management");
    assert_eq!(what(sign_in(&mut h)), some("resourcegraph", None, None, None));
    click(&mut h, "Azure Blob Storage");
    assert!(off(&h), "no account typed");
    type_into(&mut h, "Account name or URL", "contosodata");
    assert_eq!(
        what(sign_in(&mut h)),
        some("azurestorage", None, Some("contosodata"), None)
    );
    click(&mut h, "OneLake Files");
    assert_eq!(
        what(sign_in(&mut h)),
        some("azurestorage", None, Some("onelake"), None)
    );
    click(&mut h, "Starburst (Microsoft Entra ID)");
    type_into(&mut h, "Server", "starburst.example.test");
    assert!(off(&h), "no scope typed: Starburst has no default");
    type_into(&mut h, "Scope", "api://starburst-app/.default");
    let sent = what(sign_in(&mut h));
    assert_eq!(
        sent,
        Some((
            Some("starburst".into()),
            Some("starburst.example.test".into()),
            None,
            None,
            Some("api://starburst-app/.default".into())
        ))
    );
    click(&mut h, "SQL Server Analysis Services database");
    type_into(&mut h, "Server", "bi.example.test");
    assert_eq!(sign_in(&mut h), None, "a server name, not the endpoint's URL");
    let endpoint = "https://bi.example.test/olap/msmdpump.dll";
    type_into(&mut h, "Server", endpoint);
    assert_eq!(
        what(sign_in(&mut h)),
        some("analysisservices", Some(endpoint), None, None)
    );
    click(&mut h, "Microsoft Outlook Calendar");
    assert_eq!(
        what(sign_in(&mut h)),
        some("odata", None, None, Some("https://graph.microsoft.com/"))
    );
    // AtScale signs in with its own credential only
    click(&mut h, "AtScale cubes");
    assert!(h.query_by_label("Sign in with Microsoft Entra ID").is_none());
}

// the fake Smartsheet API's token only
const SMARTSHEET_TOKEN: &str = "ui-smartsheet-synthetic-token";

/// Get data › Smartsheet: nothing to type but the token; the hint says Desktop's OAuth sign-in is
/// not available. Connect stores the pasted token (`source.credentials {kind: smartsheet}`, out of
/// the history, the field emptied), then lists the EU region's workspaces, sheets and reports
/// (`source.navigate {kind: smartsheet, region: EU}`) from the fake API's EU root only; a
/// workspace opens rather than loads, a sheet writes `SmartsheetGlobal.Contents("EU")`, previews
/// and loads under its own name.
#[test]
fn the_smartsheet_entry_sends_the_region_and_token_then_lists_previews_and_loads() {
    use bicraft_webdata::fake::smartsheet::{EU_PATH, US_PATH, start_smartsheet};
    let srv = start_smartsheet(SMARTSHEET_TOKEN).unwrap();
    let roots = (srv.url(US_PATH), srv.url(EU_PATH));
    let mut h = new_app("en-US", move |s| s.smartsheet_roots = Some(roots.clone()));
    click(&mut h, "Get data");
    click(&mut h, "Smartsheet");
    assert!(
        !connect_off(&h),
        "the token may come from the session or the environment"
    );
    assert!(
        h.query_all_by_label_contains("OAuth sign-in to Smartsheet is not available")
            .next()
            .is_some(),
        "the entry says a pasted token replaces Desktop's sign-in"
    );
    assert!(h.query_by_label("Sign in with Microsoft Entra ID").is_none());
    radio(&mut h, "EU");
    type_into(&mut h, "Access token", SMARTSHEET_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(c["kind"], "smartsheet", "{c}");
    assert!(!secret_kept(&h, SMARTSHEET_TOKEN));
    assert!(secret_empty(h.state()));
    until(&mut h, "the sheets", |a| {
        items(a).iter().any(|(n, _)| n == "Sheets › Tasks")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "smartsheet", "region": "EU"})
    );
    let seen = srv.seen();
    assert!(
        !seen.is_empty() && seen.iter().all(|r| r.path().starts_with(EU_PATH)),
        "the EU region's host only"
    );
    assert!(seen.iter().all(|r| !r.target.contains(SMARTSHEET_TOKEN)));
    // a workspace has no query: it opens on what it holds
    let nav = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.clone())
        .unwrap();
    let workspaces: Vec<_> = nav.items.iter().filter(|i| i.kind == "Workspace").collect();
    assert!(!workspaces.is_empty());
    assert!(
        workspaces
            .iter()
            .all(|i| i.error.is_none() && i.m.is_empty() && i.open.is_some()),
        "{workspaces:?}"
    );
    let m = item_m(h.state(), "Sheets › Tasks");
    assert!(m.contains("SmartsheetGlobal.Contents(\"EU\")"), "{m}");
    pick_item(&mut h, "Sheets › Tasks  (sheet)");
    until(&mut h, "the preview", previewed);
    assert!(preview_rows(h.state()) >= 3);
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load Sheets › Tasks"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Tasks"));
    assert!(!has_table(h.state(), "Sheets › Tasks"));
    let load = last_sent(&h, "source.load").unwrap();
    assert_eq!(load["allow_connectors"], json!(["smartsheet"]), "{load}");
    assert!(!secret_kept(&h, SMARTSHEET_TOKEN));
}

/// Clicks `item` of the combo box `combo`.
fn pick(h: &mut Harness<'_, App>, combo: &str, item: &str) {
    h.get_by_role_and_label(Role::ComboBox, combo).click();
    steps(h, 3);
    h.get_by_label(item).click();
    steps(h, 3);
}

// synthetic endpoints and credentials, never real ones
const ATSCALE_URL: &str = "https://atscale.example.test:10502/xmla/default";
const PUMP_URL: &str = "https://bi.example.test/olap/msmdpump.dll";
const SETTINGS_TOKEN: &str = "ui-settings-atscale-token";
const SETTINGS_PASSWORD: &str = "ui-settings-xmla-password";

/// The app with an AtScale API token and an Analysis Services login held for the session.
fn cube_settings_app(lang: &str) -> Harness<'static, App> {
    new_app(lang, |s| {
        for p in [
            json!({"kind": "atscale", "server": ATSCALE_URL, "authentication": "token", "token": SETTINGS_TOKEN}),
            json!({"kind": "analysisservices", "server": PUMP_URL, "user": AS_USER, "password": SETTINGS_PASSWORD}),
        ] {
            s.execute("source.credentials", &p).unwrap();
        }
    })
}

/// Data source settings' rows of `kind`: their credential.
fn held(a: &App, kind: &str) -> Option<Option<String>> {
    a.cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.rows.as_ref())
        .and_then(|rows| rows.iter().find(|r| r.kind == kind))
        .map(|r| r.credential.clone())
}

/// Selects the row starting `row` and opens Edit Permissions.
fn edit_row(h: &mut Harness<'_, App>, row: &str) {
    h.get_by_label_contains(row).click();
    steps(h, 3);
    click(h, "Edit Permissions…");
}

/// Whether the open Edit Permissions shows no secret (the one held is never read back).
fn no_secret_shown(a: &App) -> bool {
    a.cmd
        .source_settings
        .as_ref()
        .and_then(|d| d.edit.as_ref())
        .is_some_and(|e| e.token.is_empty() && e.sql_password.is_empty())
}

/// Data source settings › Edit Permissions of an AtScale endpoint (a user name and password or
/// an API token, no anonymous access) and of an Analysis Services endpoint (also anonymous
/// access): each opens on the kind held without showing its secret, OK sends `source.credentials`
/// with the endpoint and the kind (the secret out of the history), Clear Permissions forgets it.
#[test]
fn data_source_settings_edit_and_clear_the_cube_endpoints_credentials() {
    let mut h = cube_settings_app("en-US");
    click(&mut h, "Data source settings");
    until(&mut h, "both endpoints", |a| {
        held(a, "atscale").is_some() && held(a, "analysisservices").is_some()
    });
    assert_eq!(held(h.state(), "atscale"), Some(Some("token".into())));
    assert_eq!(held(h.state(), "analysisservices"), Some(Some("basic".into())));

    edit_row(&mut h, "AtScale · ");
    assert!(no_secret_shown(h.state()));
    assert_eq!(
        h.state()
            .cmd
            .source_settings
            .as_ref()
            .and_then(|d| d.edit.as_ref())
            .map(|e| e.cube_auth),
        Some(crate::get_data::CubeAuth::Token),
        "opens on the kind held"
    );
    // the kinds offered: no anonymous access (the list closes again)
    h.get_by_role_and_label(Role::ComboBox, "Authentication").click();
    steps(&mut h, 3);
    h.get_by_label("User name and password");
    assert!(
        h.query_by(|n| n.label().as_deref() == Some("Anonymous"))
            .is_none(),
        "AtScale has no anonymous access"
    );
    h.get_by_role_and_label(Role::ComboBox, "Authentication").click();
    steps(&mut h, 3);
    type_into(&mut h, "API token", "another-ui-atscale-token");
    click(&mut h, "OK");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (
            c["kind"].as_str(),
            c["server"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("atscale"), Some(ATSCALE_URL), Some("token")),
        "{c}"
    );
    assert!(!secret_kept(&h, "another-ui-atscale-token"));

    until(&mut h, "the list again", |a| {
        held(a, "analysisservices").is_some()
    });
    edit_row(&mut h, "Analysis Services · ");
    assert!(no_secret_shown(h.state()));
    pick(&mut h, "Authentication", "Anonymous");
    click(&mut h, "OK");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (
            c["kind"].as_str(),
            c["server"].as_str(),
            c["authentication"].as_str()
        ),
        (Some("analysisservices"), Some(PUMP_URL), Some("anonymous")),
        "{c}"
    );
    until(&mut h, "anonymous held", |a| {
        held(a, "analysisservices") == Some(Some("anonymous".into()))
    });
    edit_row(&mut h, "Analysis Services · ");
    pick(&mut h, "Authentication", "User name and password");
    type_into(&mut h, "User name", AS_USER);
    type_into(&mut h, "Password", "another-ui-xmla-password");
    click(&mut h, "OK");
    let c = last_sent(&h, "source.credentials").unwrap();
    assert_eq!(
        (c["authentication"].as_str(), c["user"].as_str()),
        (Some("basic"), Some(AS_USER)),
        "{c}"
    );
    assert!(!secret_kept(&h, "another-ui-xmla-password"));
    until(&mut h, "basic held", |a| {
        held(a, "analysisservices") == Some(Some("basic".into()))
    });

    h.get_by_label_contains("AtScale · ").click();
    steps(&mut h, 3);
    click(&mut h, "Clear Permissions");
    assert_eq!(
        last_sent(&h, "source.credentials").unwrap(),
        json!({"kind": "atscale", "server": ATSCALE_URL, "clear": true})
    );
    until(&mut h, "the AtScale credential forgotten", |a| {
        held(a, "atscale").is_none() && held(a, "analysisservices").is_some()
    });
    assert!(!secret_kept(&h, SETTINGS_TOKEN) && !secret_kept(&h, SETTINGS_PASSWORD));
}

/// Tab moves through the Smartsheet entry's region and token, and through an Analysis Services
/// endpoint's Edit Permissions (its kind, user name, password, then the privacy level).
#[test]
fn the_smartsheet_entry_and_the_cube_credential_forms_take_tab() {
    let mut h = cube_settings_app("en-US");
    let tab = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::NONE, Key::Tab);
        steps(h, 2);
    };
    let focused = |h: &Harness<'_, App>, role: fn(Role) -> bool, label: &str| {
        h.get_by(|n| role(n.role()) && n.label().as_deref() == Some(label))
            .is_focused()
    };
    let radio_role: fn(Role) -> bool = |r| r == Role::RadioButton;
    let combo: fn(Role) -> bool = |r| r == Role::ComboBox;
    click(&mut h, "Get data");
    click(&mut h, "Smartsheet");
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("US"))
        .focus();
    steps(&mut h, 2);
    tab(&mut h);
    assert!(focused(&h, radio_role, "EU"));
    tab(&mut h);
    assert!(focused(&h, text_input, "Access token"));
    click(&mut h, "Cancel");

    click(&mut h, "Data source settings");
    until(&mut h, "the list", |a| held(a, "analysisservices").is_some());
    edit_row(&mut h, "Analysis Services · ");
    h.get_by_role_and_label(Role::ComboBox, "Authentication").focus();
    steps(&mut h, 2);
    for (role, next) in [
        (text_input as fn(Role) -> bool, "User name"),
        (text_input, "Password"),
        (combo, "Privacy level"),
    ] {
        tab(&mut h);
        assert!(focused(&h, role, next), "{next}");
    }
}

/// The Smartsheet entry and the cube endpoints' credential forms in French.
#[test]
fn the_smartsheet_entry_and_the_cube_credential_forms_speak_french() {
    let mut h = cube_settings_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Smartsheet");
    h.get_by_label("Région");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Jeton d'accès"));
    assert!(
        h.query_all_by_label_contains(
            "La connexion OAuth de Power BI Desktop à Smartsheet n'est pas disponible"
        )
        .next()
        .is_some()
    );
    // Get data closes (its Cancel: in French the ribbon's Undo is also "Annuler")
    h.state_mut().cmd.get_data = None;
    steps(&mut h, 2);
    click(&mut h, "Paramètres de source de données");
    until(&mut h, "the list", |a| {
        held(a, "atscale").is_some() && held(a, "analysisservices").is_some()
    });
    h.get_by_label_contains("AtScale · ").click();
    steps(&mut h, 3);
    click(&mut h, "Modifier les autorisations…");
    h.get_by_role_and_label(Role::ComboBox, "Authentification");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Jeton d'API"));
    if let Some(d) = h.state_mut().cmd.source_settings.as_mut() {
        d.edit = None;
    }
    steps(&mut h, 2);
    h.get_by_label_contains("Analysis Services · ").click();
    steps(&mut h, 3);
    click(&mut h, "Modifier les autorisations…");
    for f in ["Nom d'utilisateur", "Mot de passe"] {
        h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(f));
    }
}

// tokens of the fake Azure Resource Manager and TDS server only
const ARM_TOKEN: &str = "eyJ.ui-synapse-arm-token.sig";
const SYNAPSE_SQL_TOKEN: &str = "eyJ.ui-synapse-sql-token.sig";

/// The fake TDS server's answers as a Synapse SQL endpoint: the serverless pool's databases,
/// then the Get data tests' `Orders` and `Recent`.
fn synapse_answer(q: &str) -> Option<Vec<u8>> {
    use bicraft_sqlserver::fake::tok;
    if q == bicraft_sqlserver::sql::databases() {
        let mut t = tok::columns(&[("name", tok::NVARCHAR)]);
        for d in ["master", "Sales"] {
            t.extend_from_slice(&tok::row(&[&tok::nvarchar(Some(d))]));
        }
        return Some(t);
    }
    super::get_data_ui_tests::sql_answer(q)
}

/// The app on a session whose Azure Resource Manager is the fake's, listing two workspaces of one
/// subscription (`retail` has the online dedicated pool `Sales` and the paused `Archive`), each
/// SQL endpoint the fake TDS server; the session holds both tokens, as the two sign-ins would.
fn synapse_app(
    lang: &str,
) -> (
    bicraft_sqlserver::fake::FakeServer,
    bicraft_sqlserver::fake_fabric::FakeFabric,
    Harness<'static, App>,
) {
    use bicraft_sqlserver::fake::{self, Script};
    use bicraft_sqlserver::fake_fabric::{self, SynapseWorkspace};
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == SYNAPSE_SQL_TOKEN)),
        ..Script::new("unused", "unused-pw", Arc::new(synapse_answer))
    })
    .unwrap();
    let endpoint = srv.server();
    let ws = |name: &str, pools: &[(&str, &str)]| SynapseWorkspace {
        subscription: "sub-a".into(),
        group: "analytics".into(),
        name: name.into(),
        sql: endpoint.clone(),
        serverless: endpoint.clone(),
        pools: pools
            .iter()
            .map(|(n, s)| (n.to_string(), s.to_string()))
            .collect(),
    };
    let api = fake_fabric::start(fake_fabric::Script {
        subscriptions: vec!["sub-a".into()],
        synapse: vec![
            ws("retail", &[("Sales", "Online"), ("Archive", "Paused")]),
            ws("finance", &[]),
        ],
        ..fake_fabric::Script::new(ARM_TOKEN, &[], Vec::new())
    })
    .unwrap();
    let arm = api.arm();
    let held = endpoint.clone();
    let h = new_app(lang, move |s| {
        s.resourcegraph_settings = Some(bicraft_engine::ResourceGraphSettings {
            endpoint: arm.clone(),
            encrypt: false,
            ..bicraft_engine::ResourceGraphSettings::default()
        });
        s.sql_settings = Some(bicraft_engine::SqlSettings {
            extra_roots: bicraft_sqlserver::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::SqlSettings::default()
        });
        s.execute(
            "source.credentials",
            &json!({"kind": "resourcegraph", "token": ARM_TOKEN}),
        )
        .unwrap();
        s.sql_credentials
            .set(
                &held,
                bicraft_engine::SqlCredential::AccessToken(bicraft_engine::SqlPassword::new(
                    SYNAPSE_SQL_TOKEN,
                )),
            )
            .unwrap();
    });
    (srv, api, h)
}

/// The Navigator's item shown as `label` (its name and kind; a container's ends with ›) is
/// focused.
fn item_focused(h: &Harness<'_, App>, label: &str) -> bool {
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
        .is_focused()
}

/// Get data › Azure Synapse Analytics workspace: nothing to type, the Sign in with Microsoft Entra
/// ID section signing in to Azure Resource Manager or to sql.azuresynapse.net. Connect sends no
/// credential and lists the workspaces (`source.navigate {kind: synapse_workspace}`); a workspace
/// opens on its pools (the paused one refused by name, its box off), the serverless pool on its
/// databases, Up one level comes back with the focus on the first item, and a dedicated pool
/// opens on its tables, whose `Synapse.Contents()` query previews and loads.
#[test]
fn the_synapse_workspace_entry_opens_each_level_then_previews_and_loads() {
    let (srv, api, mut h) = synapse_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Azure Synapse Analytics workspace");
    assert!(!connect_off(&h), "Synapse.Contents() takes nothing");
    h.get_by_label("Sign in with Microsoft Entra ID");
    for target in ["Azure Resource Manager", "sql.azuresynapse.net"] {
        h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some(target));
    }
    click(&mut h, "Connect");
    until(&mut h, "the workspaces", |a| listed(a, 2));
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "synapse_workspace"})
    );
    assert!(h.query_by_label("Up one level").is_none(), "the first level");
    assert!(
        h.query_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load retail"))
            .is_some_and(|n| n.accesskit_node().is_disabled()),
        "a workspace loads nothing itself"
    );

    pick_item(&mut h, "retail  (workspace) ›");
    until(&mut h, "the pools", |a| {
        items(a).iter().any(|(n, _)| n == "Archive")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "synapse_workspace", "workspace": "retail"})
    );
    assert_eq!(
        items(h.state()),
        [
            ("Built-in".to_string(), "ServerlessSqlPool".to_string()),
            ("Sales".into(), "DedicatedSqlPool".into()),
            ("Archive".into(), "DedicatedSqlPool".into()),
        ]
    );
    h.get_by_label_contains("Azure Synapse Analytics workspace › retail");
    // the paused pool: dimmed, its reason on hover, nothing opened
    let archive = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.items.iter().find(|i| i.name == "Archive").cloned())
        .unwrap();
    assert!(
        archive.open.is_none() && archive.error.as_deref().is_some_and(|e| e.contains("Paused")),
        "{archive:?}"
    );
    assert!(item_focused(&h, "Built-in  (serverless SQL pool) ›"));

    pick_item(&mut h, "Built-in  (serverless SQL pool) ›");
    until(&mut h, "the serverless databases", |a| {
        items(a).iter().any(|(n, _)| n == "master")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "synapse_workspace", "workspace": "retail", "pool": "Built-in"})
    );
    click(&mut h, "Up one level");
    until(&mut h, "the pools again", |a| {
        items(a).iter().any(|(n, _)| n == "Archive")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "synapse_workspace", "workspace": "retail"})
    );
    assert!(item_focused(&h, "Built-in  (serverless SQL pool) ›"));

    pick_item(&mut h, "Sales  (dedicated SQL pool) ›");
    until(&mut h, "the pool's tables", |a| {
        items(a).iter().any(|(n, _)| n == "Orders")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "synapse_workspace", "workspace": "retail", "pool": "Sales"})
    );
    let m = item_m(h.state(), "Orders");
    assert!(
        m.contains(
            "Synapse.Contents(){[Name=\"retail\"]}[Data]{[Name=\"Sales\"]}[Data]{[Name=\"Sales\"]}[Data]"
        ),
        "{m}"
    );
    pick_item(&mut h, "Orders  (table)");
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["synapse"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load Orders"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Orders"));
    assert!(!secret_kept(&h, ARM_TOKEN) && !secret_kept(&h, SYNAPSE_SQL_TOKEN));
    assert!(api.seen().signed.iter().all(|s| *s));
    assert!(srv.seen().auth.iter().all(|a| a == "token"));
}

/// The Synapse entry's two sign-ins: Azure Resource Manager's is Azure Resource Graph's
/// (`source.sign_in {kind: resourcegraph}`), the SQL pools' the one kept under
/// sql.azuresynapse.net (`{kind: sqlserver, server: sql.azuresynapse.net}`).
#[test]
fn the_synapse_workspace_entry_signs_in_to_both_hosts() {
    let mut h = new_app("en-US", memory_sign_ins);
    click(&mut h, "Get data");
    click(&mut h, "Azure Synapse Analytics workspace");
    let sign_in = |h: &mut Harness<'_, App>| {
        click(h, "Sign in with Microsoft Entra ID");
        let p = last_sent(h, "source.sign_in").unwrap();
        (s(&p, "kind"), s(&p, "server"))
    };
    assert_eq!(sign_in(&mut h), ("resourcegraph".into(), String::new()));
    radio(&mut h, "sql.azuresynapse.net");
    assert_eq!(
        sign_in(&mut h),
        ("sqlserver".into(), "sql.azuresynapse.net".into())
    );
}

/// `v[k]` as text, empty when absent.
fn s(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// The fake PostgreSQL server's answers as a Data Virtuality server: its `information_schema`
/// listing, then the Get data tests' `public.orders` (described with no rows).
fn datavirtuality_answer(q: &str) -> bicraft_postgres::fake::Reply {
    use bicraft_postgres::fake::Reply;
    use bicraft_postgres::types::oid;
    if q == bicraft_postgres::sql::DATAVIRTUALITY_OBJECTS {
        return Reply::rows(
            &[
                ("table_schema", oid::VARCHAR),
                ("table_name", oid::VARCHAR),
                ("table_type", oid::VARCHAR),
            ],
            &[
                &[Some("public"), Some("orders"), Some("BASE TABLE")],
                &[Some("public"), Some("recent"), Some("VIEW")],
            ],
        );
    }
    match (q.strip_suffix(" LIMIT 0"), super::get_data_ui_tests::pg_answer(q)) {
        (Some(_), Reply::Rows { columns, .. }) => Reply::Rows {
            columns,
            rows: Vec::new(),
        },
        (_, other) => other,
    }
}

// the fake Data Virtuality server's login only
const DV_USER: &str = "reader";
const DV_PASSWORD: &str = "ui-dv-s3cret!";

/// The app on a session that trusts the fake PostgreSQL server's test CA.
fn dv_app(lang: &str) -> (bicraft_postgres::fake::FakeServer, Harness<'static, App>) {
    use bicraft_postgres::fake;
    let srv = fake::start(fake::Script::new(
        DV_USER,
        DV_PASSWORD,
        Arc::new(datavirtuality_answer),
    ))
    .unwrap();
    let h = new_app(lang, |s| {
        s.pg_settings = Some(bicraft_engine::PgSettings {
            extra_roots: bicraft_postgres::tls::pem_certificates(bicraft_postgres::fake::CA_PEM).unwrap(),
            ..bicraft_engine::PgSettings::default()
        });
    });
    (srv, h)
}

/// Get data › Data Virtuality LDW: a server, a database and a login, no SQL statement. Connect
/// stores the login (`source.credentials {kind: datavirtuality}`, the password out of the history
/// and its field emptied), lists the virtual database by schema (`source.navigate {kind:
/// datavirtuality, server, database}`), each table writing `DataVirtuality.Database(server,
/// database)`; a table previews and loads under its own name.
#[test]
fn the_data_virtuality_entry_writes_its_function_previews_and_loads() {
    let (srv, mut h) = dv_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Data Virtuality LDW");
    h.get_by_label("Data Virtuality user");
    assert!(h.query_by_label("SQL statement").is_none());
    assert!(connect_off(&h), "the server and the database are needed");
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "datavirtuality");
    type_into(&mut h, "User name", DV_USER);
    type_into(&mut h, "Password", DV_PASSWORD);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the login");
    assert_eq!(
        (c["kind"].as_str(), c["user"].as_str()),
        (Some("datavirtuality"), Some(DV_USER)),
        "{c}"
    );
    assert!(!secret_kept(&h, DV_PASSWORD));
    assert!(
        h.state()
            .cmd
            .get_data
            .as_ref()
            .is_some_and(|d| d.sql.password.is_empty()),
        "the password field is emptied once sent"
    );
    until(&mut h, "the items", |a| listed(a, 2));
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "datavirtuality", "server": srv.server(), "database": "datavirtuality"})
    );
    let m = item_m(h.state(), "public.orders");
    assert!(
        m.contains(&format!(
            "Source = DataVirtuality.Database(\"{}\", \"datavirtuality\")",
            srv.server()
        )),
        "{m}"
    );
    super::get_data_ui_tests::open_folders(&mut h, &["public"]);
    super::get_data_ui_tests::tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["datavirtuality"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load public.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    assert!(!secret_kept(&h, DV_PASSWORD));
    assert!(
        srv.seen()
            .logins
            .iter()
            .all(|(u, d, tls)| u == DV_USER && d == "datavirtuality" && *tls)
    );
}

/// The Navigator's item whose container ids are `within`: its name, and how many items of that
/// name come before it (the fake has two workspaces of one name).
fn container(a: &App, within: &[&str]) -> (String, usize) {
    let n = a.cmd.get_data.as_ref().and_then(|d| d.nav.as_ref()).unwrap();
    let at = n
        .items
        .iter()
        .position(|i| i.open.as_ref().is_some_and(|o| o["within"] == json!(within)))
        .unwrap();
    let name = n.items[at].name.clone();
    let before = n.items[..at].iter().filter(|i| i.name == name).count();
    (name, before)
}

/// Smartsheet's Navigator opens a workspace (`source.navigate {kind: smartsheet, region,
/// within}`) on its folders, sheets and reports, then a folder on its sheets; Up one level comes
/// back, and a sheet loads under its own name.
#[test]
fn the_smartsheet_navigator_opens_workspaces_and_folders() {
    use bicraft_webdata::fake::smartsheet::{EU_PATH, US_PATH, start_smartsheet};
    let srv = start_smartsheet(SMARTSHEET_TOKEN).unwrap();
    let roots = (srv.url(US_PATH), srv.url(EU_PATH));
    let mut h = new_app("en-US", move |s| s.smartsheet_roots = Some(roots.clone()));
    click(&mut h, "Get data");
    click(&mut h, "Smartsheet");
    type_into(&mut h, "Access token", SMARTSHEET_TOKEN);
    click(&mut h, "Connect");
    until(&mut h, "the root", |a| {
        items(a).iter().any(|(n, _)| n == "Sheets › Tasks")
    });
    let (workspace, before) = container(h.state(), &["9001"]);
    let label = format!("{workspace}  (workspace) ›");
    h.query_all_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label.as_str()))
        .nth(before)
        .unwrap()
        .click();
    steps(&mut h, 3);
    until(&mut h, "the workspace's children", |a| {
        items(a).iter().any(|(n, _)| n == "Plans")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "smartsheet", "region": "US", "within": ["9001"]})
    );
    assert_eq!(
        items(h.state()),
        [
            ("Plans".to_string(), "Folder".to_string()),
            ("Tasks".into(), "Sheet".into()),
            ("Open tasks".into(), "Report".into()),
        ]
    );
    assert!(item_focused(&h, "Plans  (folder) ›"));
    pick_item(&mut h, "Plans  (folder) ›");
    until(&mut h, "the folder's sheet", |a| {
        items(a).iter().any(|(n, _)| n == "Budget")
    });
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "smartsheet", "region": "US", "within": ["9001", "7001"]})
    );
    h.get_by_label_contains(&format!("Smartsheet › {workspace} › Plans"));
    click(&mut h, "Up one level");
    until(&mut h, "the workspace again", |a| {
        items(a).iter().any(|(n, _)| n == "Plans")
    });
    pick_item(&mut h, "Tasks  (sheet)");
    until(&mut h, "the preview", previewed);
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load Tasks"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Tasks"));
    assert!(!secret_kept(&h, SMARTSHEET_TOKEN));
}

/// Tab moves through the Synapse entry's sign-in targets, the Data Virtuality entry's fields and
/// the Navigator's Up one level, Search and first item.
#[test]
fn the_synapse_and_data_virtuality_entries_take_tab() {
    let (_srv, _api, mut h) = synapse_app("en-US");
    let tab = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::NONE, Key::Tab);
        steps(h, 2);
    };
    let focused = |h: &Harness<'_, App>, role: fn(Role) -> bool, label: &str| {
        h.get_by(|n| role(n.role()) && n.label().as_deref() == Some(label))
            .is_focused()
    };
    let radio_role: fn(Role) -> bool = |r| r == Role::RadioButton;
    click(&mut h, "Get data");
    click(&mut h, "Azure Synapse Analytics workspace");
    h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some("Azure Resource Manager"))
        .focus();
    steps(&mut h, 2);
    for next in ["sql.azuresynapse.net", "In the browser"] {
        tab(&mut h);
        assert!(focused(&h, radio_role, next), "{next}");
    }
    click(&mut h, "Connect");
    until(&mut h, "the workspaces", |a| listed(a, 2));
    pick_item(&mut h, "retail  (workspace) ›");
    until(&mut h, "the pools", |a| {
        items(a).iter().any(|(n, _)| n == "Archive")
    });
    h.get_by_label("Up one level").focus();
    steps(&mut h, 2);
    tab(&mut h);
    assert!(focused(&h, text_input, "Search"));

    click(&mut h, "Back");
    click(&mut h, "Data Virtuality LDW");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Server"))
        .focus();
    steps(&mut h, 2);
    for next in ["Database", "User name", "Password"] {
        tab(&mut h);
        assert!(focused(&h, text_input, next), "{next}");
    }
}

/// The Synapse and Data Virtuality entries and the Navigator's levels in French.
#[test]
fn the_synapse_and_data_virtuality_entries_speak_french() {
    let (_srv, _api, mut h) = synapse_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Data Virtuality LDW");
    h.get_by_label("Utilisateur Data Virtuality");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Base de données"));
    click(&mut h, "Espace de travail Azure Synapse Analytics");
    h.get_by_label("Se connecter à");
    assert!(
        h.query_all_by_label_contains("Rien à saisir : Se connecter liste vos espaces de travail")
            .next()
            .is_some()
    );
    click(&mut h, "Se connecter");
    until(&mut h, "the workspaces", |a| listed(a, 2));
    pick_item(&mut h, "retail  (espace de travail) ›");
    until(&mut h, "the pools", |a| {
        items(a).iter().any(|(n, _)| n == "Archive")
    });
    h.get_by_label("Niveau supérieur");
    pick_item(&mut h, "Built-in  (pool SQL serverless) ›");
    until(&mut h, "the databases", |a| {
        items(a).iter().any(|(n, _)| n == "master")
    });
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("master  (base de données) ›"));
}

/// Get data › SIS-CC SDMX against `bicraft-webdata`'s fake SDMX service: Connect waits for an
/// http(s) URL, sends no credential and runs `source.navigate {kind: sdmx, url, option,
/// language}` with Learn's display value chosen; the call is the table, so its one item comes
/// checked and previewed at once (`query.preview` with `allow_connectors: ["sdmx"]`, the labels
/// in French), and Load makes it a table named after the dataflow (the next free name). No sign-in section.
#[test]
fn the_sdmx_entry_writes_its_call_previews_and_loads() {
    use bicraft_webdata::fake::sdmx::{DATA_PATH, start_sdmx};
    let srv = start_sdmx().unwrap();
    let url = srv.url(DATA_PATH);
    let mut h = new_app("en-US", |_| {});
    click(&mut h, "Get data");
    click(&mut h, "SIS-CC SDMX");
    assert!(connect_off(&h), "the data query URL is needed");
    assert!(h.query_by_label("Sign in with Microsoft Entra ID").is_none());
    type_into(&mut h, "Data query URL", "ftp://example.org/data");
    click(&mut h, "Connect");
    assert_eq!(count_sent(&h, "source.navigate"), 0, "an http(s) URL only");
    type_into(&mut h, "Data query URL", &url);
    radio(&mut h, "Show labels only");
    type_into(&mut h, "Label language preference", "fr");
    click(&mut h, "Connect");
    until(&mut h, "the one item", |a| listed(a, 1));
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "sdmx", "url": url, "option": "Show labels only", "language": "fr"})
    );
    let m = item_m(h.state(), "PRICES");
    assert!(
        m.contains(&format!("SDMX.Contents(\"{url}\", \"Show labels only\", \"fr\")")),
        "{m}"
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["sdmx"])
    );
    assert!(
        preview_columns(h.state()).iter().any(|c| c == "Fréquence"),
        "{:?}",
        preview_columns(h.state())
    );
    click(&mut h, "Load");
    // the shop model has a `Prices` table: Load takes the next free name
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "PRICES (2)")
    });
}

/// The app on a session that holds the fake Cognite service's Microsoft Entra token for its
/// `/odata` addresses, as a sign-in would.
fn cognite_app(lang: &str) -> (bicraft_webdata::fake::FakeHttp, Harness<'static, App>) {
    use bicraft_webdata::fake;
    let srv = fake::start_cognite().unwrap();
    let odata = srv.url("/odata");
    let h = new_app(lang, move |s| {
        s.execute(
            "source.credentials",
            &json!({"kind": "web", "url": odata, "authentication": "organizational", "token": fake::COGNITE_TOKEN}),
        )
        .unwrap();
    });
    (srv, h)
}

/// Get data › Cognite Data Fusion (OData): its description says Cognite retires the connector on
/// 2026-12-31; Connect waits for the data source identifier, sends no credential and lists the
/// project's entity sets (`source.navigate {kind: cognite, project, environment}`), each writing
/// `Cognite.Contents(project, environment)`; one previews through the OData connector and loads.
#[test]
fn the_cognite_entry_lists_the_entity_sets_previews_and_loads() {
    use bicraft_webdata::fake;
    let (srv, mut h) = cognite_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Cognite Data Fusion (OData)");
    assert!(
        h.query_all_by_label_contains("Cognite retires this connector on 2026-12-31")
            .next()
            .is_some()
    );
    h.get_by_label("Sign in with Microsoft Entra ID");
    assert!(connect_off(&h), "the data source identifier is needed");
    let environment = srv.url("/20230821");
    type_into(&mut h, "Data source identifier", fake::COGNITE_PROJECT);
    type_into(&mut h, "CDF API URL", &environment);
    click(&mut h, "Connect");
    until(&mut h, "the entity sets", |a| listed(a, 2));
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "cognite", "project": fake::COGNITE_PROJECT, "environment": environment})
    );
    let m = item_m(h.state(), "Assets");
    assert!(
        m.contains(&format!(
            "Cognite.Contents(\"{}\", \"{environment}\")",
            fake::COGNITE_PROJECT
        )),
        "{m}"
    );
    pick_item(&mut h, "Assets  (table)");
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["odata"])
    );
    until(&mut h, "the preview", previewed);
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("Load Assets"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Assets"));
    assert!(!secret_kept(&h, fake::COGNITE_TOKEN));
}

// the fake TDS server's Microsoft Entra token only
const DATAMART_TOKEN: &str = "eyJ.ui-datamart-token.sig";

/// The fake TDS server's answers as a datamart endpoint: [`synapse_answer`], each database's
/// listing and tables those of the login's own.
fn datamart_answer(q: &str) -> Option<Vec<u8>> {
    synapse_answer(&q.replace("[Sales].", "").replace("[master].", ""))
}

/// The app on a session whose datamart endpoint is the fake TDS server (its databases `master`
/// and `Sales`, each holding the Get data tests' tables), holding the endpoint's Microsoft Entra
/// token as a sign-in would.
fn datamart_app(lang: &str) -> (bicraft_sqlserver::fake::FakeServer, Harness<'static, App>) {
    use bicraft_sqlserver::fake::{self, Script};
    let srv = fake::start(Script {
        token: Some(Arc::new(|t: &str| t == DATAMART_TOKEN)),
        ..Script::new("unused", "unused-pw", Arc::new(datamart_answer))
    })
    .unwrap();
    let endpoint = srv.server();
    let h = new_app(lang, move |s| {
        s.sql_settings = Some(bicraft_engine::SqlSettings {
            extra_roots: bicraft_sqlserver::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::SqlSettings::default()
        });
        s.sql_credentials
            .set(
                &endpoint,
                bicraft_engine::SqlCredential::AccessToken(bicraft_engine::SqlPassword::new(DATAMART_TOKEN)),
            )
            .unwrap();
    });
    (srv, h)
}

/// Get data › Power BI datamarts: Connect waits for the server, sends no credential and lists
/// the endpoint's databases as the Navigator's folders, their tables inside
/// (`source.navigate {kind: datamarts, server}`), each writing `PowerBI.Datamarts(server)`; a
/// table previews through the SQL Server connector with the endpoint's token and loads under its
/// own name.
#[test]
fn the_datamarts_entry_lists_databases_then_tables_previews_and_loads() {
    let (srv, mut h) = datamart_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Power BI datamarts");
    assert!(connect_off(&h), "the server is needed");
    assert!(
        h.get_by_label("Sign in with Microsoft Entra ID")
            .accesskit_node()
            .is_disabled(),
        "the sign-in is for the endpoint typed"
    );
    type_into(&mut h, "Server", &srv.server());
    click(&mut h, "Connect");
    until(&mut h, "the tables", |a| !items(a).is_empty());
    assert_eq!(count_sent(&h, "source.credentials"), 0);
    assert_eq!(
        last_sent(&h, "source.navigate").unwrap(),
        json!({"kind": "datamarts", "server": srv.server()})
    );
    let names: Vec<String> = items(h.state()).into_iter().map(|(n, _)| n).collect();
    let orders = names
        .iter()
        .find(|n| n.starts_with("Sales.") && n.ends_with("Orders"))
        .cloned()
        .unwrap_or_else(|| panic!("{names:?}"));
    let m = item_m(h.state(), &orders);
    assert!(
        m.contains(&format!("PowerBI.Datamarts(\"{}\")", srv.server()))
            && m.contains("{[Name=\"Sales\",Kind=\"Database\"]}[Data]"),
        "{m}"
    );
    super::get_data_ui_tests::open_folders(&mut h, &["Sales"]);
    super::get_data_ui_tests::tree_item(&h, "Orders  (table)").click();
    steps(&mut h, 3);
    assert_eq!(
        last_sent(&h, "query.preview").unwrap()["allow_connectors"],
        json!(["sqlserver"])
    );
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label(&format!("Load {orders}")).click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Orders"));
    assert!(!secret_kept(&h, DATAMART_TOKEN));
    assert!(srv.seen().auth.iter().all(|a| a == "token"));
}

/// The Cognite entry signs in for the origin of the host serving the project (the connector's
/// default API, the CDF API URL typed, or a data model URL typed as the identifier), the
/// datamarts entry for the endpoint typed (`source.sign_in {kind: sqlserver, server}`).
#[test]
fn the_cognite_and_datamarts_entries_sign_in_for_their_host() {
    let mut h = new_app("en-US", memory_sign_ins);
    let sign_in = |h: &mut Harness<'_, App>| {
        click(h, "Sign in with Microsoft Entra ID");
        let p = last_sent(h, "source.sign_in").unwrap();
        (s(&p, "kind"), s(&p, "url"), s(&p, "server"))
    };
    click(&mut h, "Get data");
    click(&mut h, "Cognite Data Fusion (OData)");
    assert_eq!(
        sign_in(&mut h),
        (
            "odata".into(),
            "https://api.cognitedata.com".into(),
            String::new()
        )
    );
    type_into(
        &mut h,
        "CDF API URL",
        "https://bluefield.cognitedata.com/20230821",
    );
    assert_eq!(
        sign_in(&mut h).1,
        "https://bluefield.cognitedata.com",
        "the API version is not the service's path"
    );
    type_into(
        &mut h,
        "Data source identifier",
        "https://az-eastus-1.cognitedata.com/odata/20230821/projects/p/models/spaces/s/datamodels/m/versions/1",
    );
    assert_eq!(sign_in(&mut h).1, "https://az-eastus-1.cognitedata.com");
    click(&mut h, "Power BI datamarts");
    type_into(&mut h, "Server", "abcyz.xxxx-datamart.pbidedicated.windows.net");
    assert_eq!(
        sign_in(&mut h),
        (
            "sqlserver".into(),
            String::new(),
            "abcyz.xxxx-datamart.pbidedicated.windows.net".into()
        )
    );
}

/// Tab moves through the SDMX entry's URL, its three display formats and its language, the
/// Cognite entry's two fields, and from the datamarts entry's server to its sign-in.
#[test]
fn the_sdmx_cognite_and_datamarts_entries_take_tab() {
    let mut h = new_app("en-US", |_| {});
    let tab = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::NONE, Key::Tab);
        steps(h, 2);
    };
    let focused = |h: &Harness<'_, App>, radio: bool, label: &str| {
        h.get_by(|n| {
            (if radio {
                n.role() == Role::RadioButton
            } else {
                text_input(n.role())
            }) && n.label().as_deref() == Some(label)
        })
        .is_focused()
    };
    click(&mut h, "Get data");
    click(&mut h, "SIS-CC SDMX");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Data query URL"))
        .focus();
    steps(&mut h, 2);
    for (radio, next) in [
        (true, "Show codes and labels"),
        (true, "Show codes only"),
        (true, "Show labels only"),
        (false, "Label language preference"),
    ] {
        tab(&mut h);
        assert!(focused(&h, radio, next), "{next}");
    }
    click(&mut h, "Cognite Data Fusion (OData)");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Data source identifier"))
        .focus();
    steps(&mut h, 2);
    tab(&mut h);
    assert!(focused(&h, false, "CDF API URL"));
    click(&mut h, "Power BI datamarts");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Server"))
        .focus();
    steps(&mut h, 2);
    tab(&mut h);
    assert!(focused(&h, true, "In the browser"));
}

/// The three entries in French: their names, fields and display formats, and the Cognite
/// entry's retirement date.
#[test]
fn the_sdmx_cognite_and_datamarts_entries_speak_french() {
    let mut h = new_app("fr-FR", |_| {});
    click(&mut h, "Obtenir des données");
    click(&mut h, "SIS-CC SDMX");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("URL de la requête de données"));
    h.get_by_label("Format d'affichage");
    for v in [
        "Afficher les codes et les libellés",
        "Afficher les codes seulement",
        "Afficher les libellés seulement",
    ] {
        h.get_by(|n| n.role() == Role::RadioButton && n.label().as_deref() == Some(v));
    }
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Langue de préférence des libellés"));
    click(&mut h, "Cognite Data Fusion (OData)");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Identificateur de source de données"));
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("URL de l'API CDF"));
    assert!(
        h.query_all_by_label_contains("Cognite retire ce connecteur le 31 décembre 2026")
            .next()
            .is_some()
    );
    click(&mut h, "Datamarts Power BI");
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Serveur"));
    h.get_by_label("Se connecter avec Microsoft Entra ID");
}
