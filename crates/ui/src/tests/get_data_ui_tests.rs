//! Home › Get data and Home › Enter data through the accessibility tree (egui_kittest, no GPU),
//! on an engine session (ROADMAP M11, gaps G58 and G59): the source gallery, Connect running
//! `source.navigate`, the Navigator's check boxes and `query.preview`, Load running one
//! `source.load`; the Enter data grid with a TSV paste, a column type and Load running
//! `table.enter_data`; the Data pane's Edit data reading `table.entered_data` back and OK
//! replacing the table.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

/// A folder of our own with a CSV file and a JSON file.
pub(super) fn sources(tag: &str) -> crate::tempdir::TempDir {
    let dir = crate::tempdir::TempDir::new(&format!("ui-get-data-{tag}"));
    std::fs::write(dir.join("sales.csv"), "Product,Amount\nBike,100\nCar,1000\n").unwrap();
    std::fs::write(
        dir.join("shop.json"),
        r#"{"shop": "North", "orders": [{"id": 1, "qty": 2}, {"id": 2, "qty": 5}]}"#,
    )
    .unwrap();
    dir
}

/// An empty model, and `Prices` made by Enter data.
pub(super) fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.enter_data",
            json!({"name": "Prices", "columns": ["Item", "Price"], "rows": [["Pen", "2"], ["Ink", "7"]]}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

pub(super) fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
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

pub(super) fn click(h: &mut Harness<'_, App>, label: &str) {
    // Get data's sources scroll: an entry below the list's edge is brought into view first (only
    // those, as a scroll request outside a scroll area would move the list)
    let source = crate::get_data::Source::ALL.iter().any(|s| {
        [crate::i18n::Lang::En, crate::i18n::Lang::Fr]
            .iter()
            .any(|l| s.text(*l) == label)
    });
    if source {
        // (the source read last is open already: its name heads its page too)
        h.get_all_by_label(label).next().unwrap().scroll_to_me();
        steps(h, 3);
        h.get_all_by_label(label).next().unwrap().click();
        steps(h, 3);
        return;
    }
    // Data source settings is in Transform data's menu
    if ["Data source settings", "Paramètres de source de données"].contains(&label) {
        super::ribbon_tests::pick(h, label);
        return;
    }
    // the ribbon's Get data and Enter data come first: an empty page offers them too
    if [
        "Get data",
        "Obtenir des données",
        "Enter data",
        "Entrer des données",
    ]
    .contains(&label)
    {
        h.get_all_by_label(label).next().unwrap().click();
    } else {
        h.get_by_label(label).click();
    }
    steps(h, 3);
}

pub(super) fn text_input(r: Role) -> bool {
    matches!(
        r,
        Role::TextInput | Role::PasswordInput | Role::MultilineTextInput
    )
}

pub(super) fn type_into(h: &mut Harness<'_, App>, label: &str, text: &str) {
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label))
        .click();
    steps(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some(label))
        .type_text(text);
    steps(h, 2);
}

pub(super) fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

pub(super) fn count_sent(h: &Harness<'_, App>, id: &str) -> usize {
    h.state().sent.iter().filter(|c| c.id == id).count()
}

/// Steps until `done` holds.
pub(super) fn until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..400 {
        if done(h.state()) {
            steps(h, 2);
            return;
        }
        h.step();
    }
    panic!("never: {what} (status: {:?})", h.state().error);
}

fn tables(h: &Harness<'_, App>) -> Vec<String> {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string))
        .collect()
}

#[test]
fn get_data_connects_a_text_file_previews_it_and_loads_it() {
    let dir = sources("csv");
    let mut h = app("en-US");
    click(&mut h, "Get data");
    assert!(h.state().cmd.get_data.is_some(), "the gallery is open");
    assert!(h.state().form.is_none(), "no form: the gallery");
    assert_eq!(
        count_sent(&h, "source.navigate"),
        0,
        "a click opens the dialog only"
    );
    click(&mut h, "Text/CSV");
    type_into(&mut h, "File path", &dir.join("sales.csv").display().to_string());
    click(&mut h, "Connect");
    assert_eq!(
        last_sent(&h, "source.navigate").map(|p| p["kind"].clone()),
        Some(json!("csv"))
    );
    // one item: checked and previewed at once
    until(&mut h, "the preview", |a| {
        a.cmd
            .get_data
            .as_ref()
            .and_then(|d| d.nav.as_ref())
            .is_some_and(|n| matches!(n.preview, Some(Ok(_))))
    });
    let n = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.clone())
        .unwrap();
    assert_eq!(n.checked.len(), 1);
    match &n.preview {
        Some(Ok(p)) => {
            assert_eq!(p.columns.first().map(|c| c.0.as_str()), Some("Product"));
            assert_eq!(p.rows.len(), 2);
        }
        other => panic!("{other:?}"),
    }
    h.get_by_label("Bike");
    // Transform data is there, enabled with an item ticked (the last: the ribbon has one too)
    let t = h
        .get_all_by_label("Transform data")
        .last()
        .expect("Transform data");
    assert!(!t.accesskit_node().is_disabled());
    // the window keeps its size (a full-height separator in a row made it grow every frame)
    let window = |h: &Harness<'_, App>| {
        h.ctx
            .memory(|m| m.area_rect(egui::Id::unique("bicraft-get-data")))
    };
    let before = window(&h);
    steps(&mut h, 3);
    assert_eq!(window(&h), before, "the Navigator grows");
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert_eq!(p["tables"][0]["name"], "sales", "{p}");
    until(&mut h, "the dialog closes", |a| a.cmd.get_data.is_none());
    until(&mut h, "the table is in the model", |a| {
        a.loaded.as_ref().is_some_and(|l| {
            l.snap
                .pointer("/model/tables")
                .and_then(Value::as_array)
                .is_some_and(|t| t.iter().any(|t| t["name"] == "sales"))
        })
    });
    assert_eq!(count_sent(&h, "source.load"), 1, "one batch");
}

#[test]
fn the_navigator_ticks_and_previews_items_and_goes_back() {
    let dir = sources("json");
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "JSON");
    type_into(&mut h, "File path", &dir.join("shop.json").display().to_string());
    click(&mut h, "Connect");
    until(&mut h, "the items", |a| {
        a.cmd
            .get_data
            .as_ref()
            .and_then(|d| d.nav.as_ref())
            .is_some_and(|n| n.items.len() > 1)
    });
    // several items: none ticked, Load disabled
    assert!(h.get_by_label("Load").accesskit_node().is_disabled());
    h.get_by_label("Load orders").click();
    steps(&mut h, 3);
    let n = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.clone())
        .unwrap();
    let orders = n.items.iter().position(|i| i.name == "orders").unwrap();
    assert!(n.checked.contains(&orders), "{:?}", n.checked);
    // a click on the name previews it
    let before = count_sent(&h, "query.preview");
    h.get_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("orders  (")))
        .click();
    steps(&mut h, 3);
    assert_eq!(count_sent(&h, "query.preview"), before + 1);
    until(&mut h, "the preview", |a| {
        a.cmd
            .get_data
            .as_ref()
            .and_then(|d| d.nav.as_ref())
            .is_some_and(|n| matches!(n.preview, Some(Ok(_))))
    });
    h.get_by_label("qty");
    // Back: the gallery again, with its path
    click(&mut h, "Back");
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(d.nav.is_none());
    assert!(d.path.ends_with("shop.json"));
    // Escape closes it, nothing loaded
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    assert!(h.state().cmd.get_data.is_none());
    assert_eq!(count_sent(&h, "source.load"), 0);
}

#[test]
fn the_gallery_reads_an_xml_file_and_lists_its_nested_tables() {
    let dir = sources("xml");
    std::fs::write(
        dir.join("shop.xml"),
        r#"<shop name="North"><order id="1"><qty>2</qty></order><order id="2"><qty>5</qty></order></shop>"#,
    )
    .unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "XML");
    type_into(&mut h, "File path", &dir.join("shop.xml").display().to_string());
    click(&mut h, "Connect");
    until(&mut h, "the items", |a| listed(a, 2));
    let sent = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(sent["kind"], "xml", "{sent}");
    let n = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.clone())
        .unwrap();
    let names: Vec<&str> = n.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["shop", "shop/order"]);
    h.get_by_label("Load shop/order");
}

#[test]
fn the_gallery_reads_an_access_database_and_loads_a_table() {
    let dir = sources("access");
    let db = dir.join("items.accdb");
    std::fs::copy(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../access/tests/data/items.accdb"),
        &db,
    )
    .unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Access database");
    type_into(&mut h, "File path", &db.display().to_string());
    click(&mut h, "Connect");
    until(&mut h, "the items", |a| listed(a, 14));
    let sent = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(sent["kind"], "access", "{sent}");
    let n = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.clone())
        .unwrap();
    let names: Vec<&str> = n.items.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Blobs",
            "Codes",
            "Empty",
            "Files",
            "Items",
            "BigItems",
            "ByCode",
            "CodesAndItems",
            "CodeTitles",
            "CountByFlag",
            "DropNothing",
            "Flags",
            "LikeItems",
            "TopPrices"
        ]
    );
    click(&mut h, "Load Items");
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert_eq!(p["tables"][0]["name"], "Items", "{p}");
    until(&mut h, "the table is in the model", |a| has_table(a, "Items"));
}

#[test]
fn enter_data_takes_a_paste_and_a_type_and_loads_one_table() {
    let mut h = app("en-US");
    click(&mut h, "Enter data");
    assert!(h.state().cmd.enter_data.is_some(), "the grid is open");
    assert_eq!(
        count_sent(&h, "table.enter_data"),
        0,
        "a click opens the grid only"
    );
    type_into(&mut h, "Name", "Stock");
    // a paste of three lines from a spreadsheet
    h.event(Event::Paste("Item\tQty\nPen\t3\nInk\t12\n".into()));
    steps(&mut h, 3);
    let g = h.state().cmd.enter_data.clone().unwrap();
    assert_eq!(g.columns.len(), 2);
    assert_eq!(g.rows.len(), 3, "{:?}", g.rows);
    click(&mut h, "Use first row as headers");
    let g = h.state().cmd.enter_data.clone().unwrap();
    assert_eq!(
        g.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["Item", "Qty"]
    );
    assert_eq!(g.rows.len(), 2);
    // Qty as a decimal number
    click(&mut h, "Column 2 type");
    click(&mut h, "Decimal number");
    // a row added, then removed
    click(&mut h, "Add row");
    assert_eq!(h.state().cmd.enter_data.as_ref().map(|g| g.rows.len()), Some(3));
    click(&mut h, "Remove row 3");
    assert_eq!(h.state().cmd.enter_data.as_ref().map(|g| g.rows.len()), Some(2));
    click(&mut h, "Load");
    let p = last_sent(&h, "table.enter_data").expect("Load runs table.enter_data");
    assert_eq!(p["name"], "Stock", "{p}");
    assert_eq!(p["columns"][1], json!({"name": "Qty", "type": "number"}), "{p}");
    assert_eq!(p["rows"], json!([["Pen", "3"], ["Ink", "12"]]), "{p}");
    until(&mut h, "the grid closes", |a| a.cmd.enter_data.is_none());
    until(&mut h, "Stock is in the model", |a| {
        a.loaded.as_ref().is_some_and(|l| {
            l.snap
                .pointer("/model/tables")
                .and_then(Value::as_array)
                .is_some_and(|t| t.iter().any(|t| t["name"] == "Stock"))
        })
    });
    assert!(tables(&h).contains(&"Prices".to_string()));
}

/// Ctrl+V as both shells deliver it: the OS or page clipboard's text in one `Paste` event, line
/// ends `\n`, a spreadsheet's copy ending in a line break.
#[test]
fn ctrl_v_fills_the_grid_from_the_selected_cell_and_grows_it() {
    let mut h = app("en-US");
    let status = h.state().status.clone();
    click(&mut h, "Enter data");
    // nothing focused, over the Report view: the grid takes the paste, not the canvas
    h.key_press_modifiers(Modifiers::COMMAND, Key::V);
    h.event(Event::Paste("a\tb\nc\td\n".into()));
    steps(&mut h, 6);
    assert_eq!(h.state().status, status, "the canvas did not read the paste");
    let g = h.state().cmd.enter_data.clone().unwrap();
    assert_eq!(g.rows, [["a", "b"], ["c", "d"]]);
    // from the selected cell, three columns wide and two rows deep: the grid grows
    h.get_by_label("Row 2, Column2").click();
    steps(&mut h, 2);
    h.event(Event::Paste("x\ty\tz\nu\tv\tw\n".into()));
    steps(&mut h, 3);
    let g = h.state().cmd.enter_data.clone().unwrap();
    assert_eq!(g.columns.len(), 4);
    assert_eq!(
        g.rows,
        [
            vec!["a", "b", "", ""],
            vec!["c", "x", "y", "z"],
            vec!["", "u", "v", "w"]
        ]
    );
    // one cell copied from a spreadsheet goes into the edited cell, without its line break
    type_into(&mut h, "Row 1, Column1", "");
    h.event(Event::Paste("Pen\n".into()));
    steps(&mut h, 3);
    let g = h.state().cmd.enter_data.clone().unwrap();
    assert_eq!(
        g.rows.first().and_then(|r| r.first()).map(String::as_str),
        Some("Pen")
    );
    // a single word into the Name box goes into the box
    type_into(&mut h, "Name", "");
    h.event(Event::Paste("Stock\n".into()));
    steps(&mut h, 3);
    let g = h.state().cmd.enter_data.clone().unwrap();
    assert_eq!(g.name, "Stock");
    assert_eq!(g.rows.len(), 3, "the grid kept its rows");
}

#[test]
fn edit_data_reads_the_table_back_and_replaces_it() {
    let mut h = app("en-US");
    h.state_mut().show_tab(crate::app::Tab::Report);
    steps(&mut h, 3);
    h.get_by_label("Prices").click_secondary();
    steps(&mut h, 3);
    click(&mut h, "Edit data");
    assert_eq!(
        last_sent(&h, "table.entered_data"),
        Some(json!({"name": "Prices"}))
    );
    until(&mut h, "the grid is filled", |a| {
        a.cmd
            .enter_data
            .as_ref()
            .is_some_and(|g| !g.busy && !g.rows.is_empty())
    });
    let g = h.state().cmd.enter_data.clone().unwrap();
    assert_eq!(g.edit.as_deref(), Some("Prices"));
    assert_eq!(
        g.columns.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
        ["Item", "Price"]
    );
    assert_eq!(g.rows, [["Pen", "2"], ["Ink", "7"]]);
    type_into(&mut h, "Row 2, Price", "8");
    click(&mut h, "OK");
    let p = last_sent(&h, "table.enter_data").expect("OK runs table.enter_data");
    assert_eq!(p["replace"], true, "{p}");
    assert_eq!(p["rows"][1], json!(["Ink", "8"]), "{p}");
    until(&mut h, "the grid closes", |a| a.cmd.enter_data.is_none());
}

/// Get data › SQLite database (issue #22): the file's tables listed through the ODBC query
/// Desktop runs with a SQLite driver, read by BIcraft without one, and a table loaded.
#[test]
fn the_gallery_reads_a_sqlite_database_and_loads_a_table() {
    use bicraft_sqlite::{DatabaseBuilder, Value as V};
    let dir = sources("sqlite");
    let db = dir.join("shop.db");
    let mut b = DatabaseBuilder::new(4096).unwrap();
    b.create_table("items", "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT)")
        .unwrap();
    for (i, name) in [(1, "Pen"), (2, "Ink")] {
        b.insert("items", i, vec![V::Null, V::Text(name.into())]).unwrap();
    }
    std::fs::write(&db, b.finish().unwrap()).unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "SQLite database");
    type_into(&mut h, "File path", &db.display().to_string());
    click(&mut h, "Connect");
    until(&mut h, "the items", |a| listed(a, 1));
    let sent = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(sent["kind"], "sqlite", "{sent}");
    let n = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.clone())
        .unwrap();
    assert_eq!(n.items[0].name, "items");
    assert!(n.items[0].error.is_none(), "{:?}", n.items[0]);
    // a single item comes ticked
    if !n.checked.contains(&0) {
        click(&mut h, "Load items");
    }
    steps(&mut h, 3);
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert!(
        p["tables"][0]["m"]
            .as_str()
            .is_some_and(|m| m.contains("Odbc.DataSource(")),
        "{p}"
    );
}

/// Get data › DuckDB database (issue #30): the file's tables listed through the ODBC query
/// Desktop runs with DuckDB's driver, read by BIcraft without one, and a table loaded; a `.db`
/// file is read as DuckDB when picked from this entry.
#[test]
fn the_gallery_reads_a_duckdb_database_and_loads_a_table() {
    use std::io::Read;
    let dir = sources("duckdb");
    let db = dir.join("shop.db");
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../duckdb/tests/fixtures/rowgroups.duckdb.gz");
    let mut bytes = Vec::new();
    flate2::read::GzDecoder::new(std::fs::File::open(fixture).unwrap())
        .read_to_end(&mut bytes)
        .unwrap();
    std::fs::write(&db, bytes).unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "DuckDB database");
    type_into(&mut h, "File path", &db.display().to_string());
    click(&mut h, "Connect");
    until(&mut h, "the items", |a| listed(a, 2));
    let sent = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(sent["kind"], "duckdb", "{sent}");
    let n = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.clone())
        .unwrap();
    assert_eq!(n.items[0].name, "big");
    assert!(n.items[0].error.is_none(), "{:?}", n.items[0]);
    // drawn as a tree, a folder for the database then its schema
    open_folders(&mut h, &["shop", "main"]);
    tree_item(&h, "big  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    h.get_by_label("Load big").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert!(
        p["tables"][0]["m"]
            .as_str()
            .is_some_and(|m| m.contains("Odbc.DataSource(\"driver={DuckDB Driver};")),
        "{p}"
    );
}

#[test]
fn the_dialogs_speak_french() {
    let mut h = app("fr-FR");
    click(&mut h, "Obtenir des données");
    h.get_by_label("Texte/CSV");
    h.get_by_label("Base de données Access");
    h.get_by_label("Base de données SQLite");
    h.get_by_label("Base de données DuckDB");
    h.get_by_label("Se connecter");
    // the gallery's entry (the ribbon has a button of the same name)
    h.query_all_by_label("Entrer des données").last().unwrap().click();
    steps(&mut h, 3);
    assert!(h.state().cmd.get_data.is_none());
    assert!(
        h.state().cmd.enter_data.is_some(),
        "the gallery's Enter data opens the grid"
    );
    h.get_by_label("Ajouter une colonne");
    h.get_by_label("Colonne 1 type");
}

/// The answers of the fake `Sales` database of the SQL Server tests.
pub(super) fn sql_answer(q: &str) -> Option<Vec<u8>> {
    use bicraft_sqlserver::fake::tok;
    let orders = |rows: &[(i32, i32)]| {
        let mut t = tok::columns(&[("id", tok::INT), ("qty", tok::INT)]);
        for (id, qty) in rows {
            t.extend_from_slice(&tok::row(&[&tok::int(Some(*id)), &tok::int(Some(*qty))]));
        }
        t
    };
    if q == bicraft_sqlserver::sql::objects(None) {
        let mut t = tok::columns(&[
            ("name", tok::NVARCHAR),
            ("name", tok::NVARCHAR),
            ("type", tok::NVARCHAR),
        ]);
        for (s, o, k) in [("dbo", "Orders", "U "), ("dbo", "Recent", "V ")] {
            t.extend_from_slice(&tok::row(&[
                &tok::nvarchar(Some(s)),
                &tok::nvarchar(Some(o)),
                &tok::nvarchar(Some(k)),
            ]));
        }
        return Some(t);
    }
    Some(match q {
        "SELECT TOP (0) * FROM [dbo].[Orders]" | "SELECT TOP (0) [id], [qty] FROM [dbo].[Orders]" => {
            orders(&[])
        }
        "SELECT [id], [qty] FROM [dbo].[Orders]" => orders(&[(1, 3), (2, 5)]),
        _ => return None,
    })
}

/// The app on a session that trusts the fake server's test CA.
fn sql_app(lang: &str) -> (bicraft_sqlserver::fake::FakeServer, Harness<'static, App>) {
    use bicraft_sqlserver::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(sql_answer),
    ))
    .unwrap();
    let make = || {
        let mut s = session();
        s.sql_settings = Some(bicraft_engine::SqlSettings {
            extra_roots: bicraft_sqlserver::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::SqlSettings::default()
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
    (srv, h)
}

#[test]
fn get_data_sql_server_logs_in_lists_previews_and_loads() {
    let (srv, mut h) = sql_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "SQL Server database");
    // Connect waits for a server and a database
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "Sales");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    // the login goes to the session, then the Navigator lists the tables and views
    let c = last_sent(&h, "source.credentials").expect("Connect stores the login");
    assert_eq!(c["user"], "reader", "{c}");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(
        d.sql.password.is_empty(),
        "the password field is emptied once sent"
    );
    assert!(!format!("{d:?}").contains("s3cret!"));
    until(&mut h, "the items", |a| {
        a.cmd
            .get_data
            .as_ref()
            .and_then(|d| d.nav.as_ref())
            .is_some_and(|n| n.items.len() == 2)
    });
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "sqlserver", "{p}");
    assert_eq!(p["database"], "Sales", "{p}");
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Recent  (view)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Orders  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["sqlserver"]), "{p}");
    until(&mut h, "the preview", |a| {
        a.cmd
            .get_data
            .as_ref()
            .and_then(|d| d.nav.as_ref())
            .is_some_and(|n| matches!(n.preview, Some(Ok(_))))
    });
    h.get_by_label("qty");
    h.get_by_label("Load Orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert_eq!(p["allow_connectors"], json!(["sqlserver"]), "{p}");
    assert_eq!(p["tables"][0]["name"], "Orders", "{p}");
    until(&mut h, "the dialog closes", |a| a.cmd.get_data.is_none());
    until(&mut h, "the table is in the model", |a| {
        a.loaded.as_ref().is_some_and(|l| {
            l.snap
                .pointer("/model/tables")
                .and_then(Value::as_array)
                .is_some_and(|t| t.iter().any(|t| t["name"] == "Orders"))
        })
    });
    assert!(srv.seen().logins.iter().all(|(u, _)| u == "reader"));
}

#[test]
fn a_refused_login_stays_in_the_gallery_and_the_palette_opens_it() {
    let (srv, mut h) = sql_app("en-US");
    // the palette's Data source credentials without a server: the gallery, on SQL Server
    assert!(crate::get_data::intercept(
        h.state_mut(),
        "source.credentials",
        &json!({})
    ));
    // the dialog, centred, settles in a few frames (its source list scrolls)
    steps(&mut h, 6);
    assert_eq!(
        h.state().cmd.get_data.as_ref().map(|d| d.source),
        Some(crate::get_data::Source::Sql)
    );
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "Sales");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "wrong");
    click(&mut h, "Connect");
    until(&mut h, "the refusal", |a| {
        a.cmd
            .get_data
            .as_ref()
            .is_some_and(|d| !d.busy && d.problem.is_some())
    });
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(d.nav.is_none(), "still the gallery");
    let problem = d.problem.unwrap_or_default();
    assert!(
        problem.contains("Login failed") || problem.contains("credentials"),
        "{problem}"
    );
}

#[test]
fn the_sql_server_entry_speaks_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Base de données SQL Server");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Serveur"));
    h.get_by(|n| n.role() == Role::PasswordInput && n.label().as_deref() == Some("Mot de passe"));
    h.get_by(|n| n.role() == Role::MultilineTextInput && n.label().as_deref() == Some("Instruction SQL"));
}

/// The answers of the fake `shop` database of the PostgreSQL test.
pub(super) fn pg_answer(q: &str) -> bicraft_postgres::fake::Reply {
    use bicraft_postgres::fake::Reply;
    use bicraft_postgres::types::oid;
    // Amazon Redshift's listing gives the same rows (its `table_type` read as the kind)
    if q == bicraft_postgres::sql::OBJECTS || q == bicraft_postgres::sql::REDSHIFT_OBJECTS {
        return Reply::rows(
            &[
                ("nspname", oid::NAME),
                ("relname", oid::NAME),
                ("relkind", oid::TEXT),
            ],
            &[
                &[Some("public"), Some("orders"), Some("r")],
                &[Some("public"), Some("recent"), Some("v")],
            ],
        );
    }
    if q.contains("FROM \"public\".\"orders\"") {
        return Reply::rows(
            &[("id", oid::INT4), ("qty", oid::INT8)],
            &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]],
        );
    }
    Reply::Error("42P01".into(), format!("relation in `{q}` does not exist"))
}

#[test]
fn get_data_postgresql_signs_in_lists_and_previews() {
    use bicraft_postgres::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(pg_answer),
    ))
    .unwrap();
    let make = || {
        let mut s = session();
        // its certificate is signed by an authority the system does not know
        s.pg_settings = Some(bicraft_engine::PgSettings::default());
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
    click(&mut h, "Get data");
    click(&mut h, "PostgreSQL database");
    h.get_by_label("PostgreSQL user");
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    let ca = concat!(env!("CARGO_MANIFEST_DIR"), "/../postgres/testdata/ca.pem");
    type_into(&mut h, "Authority's file", ca);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "postgresql", "{c}");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "postgresql", "{p}");
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("public.recent  (view)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("public.orders  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["postgresql"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("qty");
    assert!(
        srv.seen()
            .logins
            .iter()
            .all(|(u, d, tls)| u == "reader" && d == "shop" && *tls)
    );
    // the rows of a new table are shown from memory, a save writes them (G854)
    click(&mut h, "Load public.orders");
    click(&mut h, "Load");
    until(&mut h, "the rows", |a| a.status.contains("2 rows loaded"));
    let p = last_sent(&h, "model.refresh").unwrap();
    assert_eq!(
        (&p["hold"], &p["allow_connectors"]),
        (&json!(true), &json!(["postgresql"])),
        "{p}"
    );
    assert!(h.state().cmd.result.is_none(), "no window to close");
}

/// The answers of the fake `shop` database of the MySQL test.
fn mysql_answer(q: &str) -> bicraft_mysql::fake::Reply {
    use bicraft_mysql::fake::{Col, Reply};
    use bicraft_mysql::types::field;
    if q == bicraft_mysql::sql::OBJECTS || q == bicraft_mysql::sql::OBJECTS_ONE {
        let c = |n: &str| Col::new(n, field::VAR_STRING);
        return Reply::rows(
            &[c("TABLE_SCHEMA"), c("TABLE_NAME"), c("TABLE_TYPE")],
            &[
                &[Some("shop"), Some("orders"), Some("BASE TABLE")],
                &[Some("shop"), Some("recent"), Some("VIEW")],
            ],
        );
    }
    let cols = [Col::new("id", field::LONG), Col::new("qty", field::LONGLONG)];
    if q.ends_with(" LIMIT 0") && q.contains("FROM `shop`.`orders`") {
        return Reply::rows(&cols, &[]);
    }
    if q.contains("FROM `shop`.`orders`") {
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(1146, "42S02", &format!("Table in `{q}` doesn't exist"))
}

#[test]
fn get_data_mysql_signs_in_lists_and_previews() {
    use bicraft_mysql::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(mysql_answer),
    ))
    .unwrap();
    let make = || {
        let mut s = session();
        s.mysql_settings = Some(bicraft_engine::MySqlSettings {
            extra_roots: bicraft_mysql::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::MySqlSettings::default()
        });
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
    click(&mut h, "Get data");
    click(&mut h, "MySQL database");
    h.get_by_label("MySQL user");
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "mysql", "{c}");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "mysql", "{p}");
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("shop.recent  (view)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("shop.orders  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["mysql"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("qty");
    assert!(
        srv.seen()
            .logins
            .iter()
            .all(|(u, d, tls, _)| u == "reader" && d == "shop" && *tls)
    );
}

/// Rows the Navigator's preview shows.
pub(super) fn preview_rows(a: &App) -> usize {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.preview.as_ref())
        .and_then(|p| p.as_ref().ok())
        .map_or(0, |p| p.rows.len())
}

/// The `m` of the Navigator's item `name`.
pub(super) fn item_m(a: &App, name: &str) -> String {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .and_then(|n| n.items.iter().find(|i| i.name == name))
        .map(|i| i.m.clone())
        .unwrap_or_default()
}

/// Azure SQL database, Azure Synapse Analytics SQL and Azure SQL Managed Instance (G21): each
/// entry runs the SQL Server connector and writes Desktop's `Sql.Database(server, database)`
/// navigation query, whose preview reads the fake server's rows.
#[test]
fn the_azure_sql_entries_write_sql_database_and_read_rows() {
    for entry in [
        "Azure SQL database",
        "Azure Synapse Analytics SQL",
        "Azure SQL Managed Instance",
    ] {
        let (srv, mut h) = sql_app("en-US");
        click(&mut h, "Get data");
        click(&mut h, entry);
        h.get_by_label("SQL Server login");
        type_into(&mut h, "Server", &srv.server());
        type_into(&mut h, "Database", "Sales");
        type_into(&mut h, "User name", "reader");
        type_into(&mut h, "Password", "s3cret!");
        click(&mut h, "Connect");
        let c = last_sent(&h, "source.credentials").expect("Connect stores the login");
        assert_eq!(c["kind"], "sqlserver", "{entry}: {c}");
        until(&mut h, "the items", |a| listed(a, 2));
        let p = last_sent(&h, "source.navigate").unwrap();
        assert_eq!(p["kind"], "sqlserver", "{entry}: {p}");
        let m = item_m(h.state(), "Orders");
        assert!(
            m.contains(&format!("Sql.Database(\"{}\", \"Sales\")", srv.server())),
            "{entry}: {m}"
        );
        h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Orders  (table)"))
            .click();
        steps(&mut h, 3);
        until(&mut h, "the preview", previewed);
        assert_eq!(preview_rows(h.state()), 2, "{entry}");
        assert!(srv.seen().logins.iter().all(|(u, _)| u == "reader"));
    }
}

/// An app on `make`'s session, on the Home tab.
pub(super) fn app_on(make: fn() -> Session) -> Harness<'static, App> {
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

/// A stand-in for a Microsoft Entra access token: longer than any password field held before.
fn entra_token() -> String {
    format!("eyJ0eXAiOiJKV1Qi.{}.sig", "a".repeat(2000))
}

/// Azure Database for PostgreSQL (G21): the entry signs in with a `user@server` name and an Entra
/// token as the password (sent inside TLS only), writes `AzurePostgreSQL.Database`, and loads
/// the fake server's rows into the model; it offers no SQL statement.
#[test]
fn the_azure_postgresql_entry_writes_its_function_and_loads_rows() {
    use bicraft_postgres::fake;
    let token = entra_token();
    let srv = fake::start(fake::Script {
        method: fake::Method::Cleartext,
        ..fake::Script::new("reader@pg-shop", &token, std::sync::Arc::new(pg_answer))
    })
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.pg_settings = Some(bicraft_engine::PgSettings {
            extra_roots: bicraft_postgres::tls::pem_certificates(bicraft_postgres::fake::CA_PEM).unwrap(),
            ..bicraft_engine::PgSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure Database for PostgreSQL");
    h.get_by_label("PostgreSQL user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", "reader@pg-shop");
    type_into(&mut h, "Password", &token);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(
        (c["kind"].as_str(), c["user"].as_str()),
        (Some("postgresql"), Some("reader@pg-shop")),
        "{c}"
    );
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "azure_postgresql", "{p}");
    let m = item_m(h.state(), "public.orders");
    assert!(
        m.contains(&format!(
            "AzurePostgreSQL.Database(\"{}\", \"shop\")",
            srv.server()
        )),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("public.orders  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load public.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "public orders")
    });
    let seen = srv.seen();
    assert!(
        seen.logins
            .iter()
            .all(|(u, d, tls)| u == "reader@pg-shop" && d == "shop" && *tls)
    );
    assert!(!seen.cleartext.is_empty() && seen.cleartext.iter().all(|p| *p == token));
}

/// Azure HorizonDB (G21): the entry signs in through the PostgreSQL connector with SCRAM-SHA-256
/// inside TLS, writes `AzureHorizonDB.Database`, and loads the fake server's rows into the model;
/// it offers no SQL statement.
#[test]
fn the_azure_horizondb_entry_writes_its_function_and_loads_rows() {
    use bicraft_postgres::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(pg_answer),
    ))
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.pg_settings = Some(bicraft_engine::PgSettings {
            extra_roots: bicraft_postgres::tls::pem_certificates(bicraft_postgres::fake::CA_PEM).unwrap(),
            ..bicraft_engine::PgSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure HorizonDB");
    h.get_by_label("PostgreSQL user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "postgresql", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "azure_horizondb", "{p}");
    let m = item_m(h.state(), "public.orders");
    assert!(
        m.contains(&format!(
            "AzureHorizonDB.Database(\"{}\", \"shop\")",
            srv.server()
        )),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("public.orders  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load public.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "public orders")
    });
    let seen = srv.seen();
    assert!(
        !seen.logins.is_empty()
            && seen
                .logins
                .iter()
                .all(|(u, d, tls)| u == "reader" && d == "shop" && *tls)
    );
    assert!(seen.auth.iter().all(|a| a == "ok Scram"), "{:?}", seen.auth);
}

/// Amazon Redshift (G21): the entry signs in through the PostgreSQL connector (TLS only),
/// writes `AmazonRedshift.Database(server, database, [Implementation="2.0"])` then the schema and
/// table steps of Power Query's connector, and loads the fake server's rows into the model; it
/// offers no SQL statement.
#[test]
fn the_amazon_redshift_entry_writes_its_function_and_loads_rows() {
    use bicraft_postgres::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(pg_answer),
    ))
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.pg_settings = Some(bicraft_engine::PgSettings {
            extra_roots: bicraft_postgres::tls::pem_certificates(bicraft_postgres::fake::CA_PEM).unwrap(),
            ..bicraft_engine::PgSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "Amazon Redshift");
    h.get_by_label("Amazon Redshift user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "dev");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "postgresql", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "amazon_redshift", "{p}");
    let m = item_m(h.state(), "public.orders");
    assert!(
        m.contains(&format!(
            "Source = AmazonRedshift.Database(\"{}\", \"dev\", [Implementation=\"2.0\"])",
            srv.server()
        )) && m.contains("public = Source{[Name=\"public\"]}[Data]")
            && m.contains("orders1 = public{[Name=\"orders\"]}[Data]"),
        "{m}"
    );
    open_folders(&mut h, &["public"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load public.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    assert!(
        !seen.logins.is_empty()
            && seen
                .logins
                .iter()
                .all(|(u, d, tls)| u == "reader" && d == "dev" && *tls)
    );
    // every value asked for in text format
    assert!(
        seen.formats.iter().flatten().all(|f| *f == 0),
        "{:?}",
        seen.formats
    );
}

/// Azure Database for MySQL (G21): as PostgreSQL's, over `AzureDatabaseForMySQL.Database` and
/// `mysql_clear_password` inside TLS.
#[test]
fn the_azure_mysql_entry_writes_its_function_and_loads_rows() {
    use bicraft_mysql::fake;
    let token = entra_token();
    let srv = fake::start(fake::Script {
        method: fake::Method::Clear,
        ..fake::Script::new("reader@my-shop", &token, std::sync::Arc::new(mysql_answer))
    })
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.mysql_settings = Some(bicraft_engine::MySqlSettings {
            extra_roots: bicraft_mysql::tls::pem_certificates(bicraft_mysql::fake::CA_PEM).unwrap(),
            ..bicraft_engine::MySqlSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure Database for MySQL");
    h.get_by_label("MySQL user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", "reader@my-shop");
    type_into(&mut h, "Password", &token);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "mysql", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "azure_mysql", "{p}");
    let m = item_m(h.state(), "shop.orders");
    assert!(
        m.contains(&format!(
            "AzureDatabaseForMySQL.Database(\"{}\", \"shop\")",
            srv.server()
        )),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("shop.orders  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load shop.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "shop orders")
    });
    let seen = srv.seen();
    assert!(
        seen.logins
            .iter()
            .all(|(u, d, tls, _)| u == "reader@my-shop" && d == "shop" && *tls)
    );
    assert!(!seen.cleartext.is_empty() && seen.cleartext.iter().all(|p| *p == token));
}

/// MariaDB (G21): the entry takes a server, an optional database and a login, no SQL statement;
/// with the database left empty it signs in through the MySQL client (the fake's MariaDB mode),
/// lists every database's tables with `MariaDB.Contents(server)` and its `Name`/`Kind` steps,
/// previews and loads a table.
#[test]
fn the_mariadb_entry_lists_every_database_and_loads_rows() {
    use bicraft_mysql::fake;
    let srv = fake::start(fake::Script {
        method: fake::Method::Native,
        mariadb: true,
        ..fake::Script::new("reader", "s3cret!", std::sync::Arc::new(mysql_answer))
    })
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.mysql_settings = Some(bicraft_engine::MySqlSettings {
            extra_roots: bicraft_mysql::tls::pem_certificates(bicraft_mysql::fake::CA_PEM).unwrap(),
            ..bicraft_engine::MySqlSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "MariaDB");
    h.get_by_label("MariaDB user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "mariadb", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "mariadb", "{p}");
    assert!(p.get("database").is_none(), "{p}");
    let m = item_m(h.state(), "shop.orders");
    assert!(
        m.contains(&format!("Source = MariaDB.Contents(\"{}\")", srv.server()))
            && m.contains("shop_Database = Source{[Name=\"shop\",Kind=\"Database\"]}[Data]")
            && m.contains("orders_Table = shop_Database{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    open_folders(&mut h, &["shop"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load shop.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    assert!(
        !seen.logins.is_empty()
            && seen
                .logins
                .iter()
                .all(|(u, d, tls, _)| u == "reader" && d.is_empty() && *tls),
        "{:?}",
        seen.logins
    );
}

/// SingleStore (G21): the entry signs in through the MySQL connector (credentials of kind
/// `mysql`), writes `SingleStoreODBC.Contents(server, database)` then the table's `Name`/`Kind`
/// step, and loads the fake server's rows into the model; it offers no SQL statement.
#[test]
fn the_singlestore_entry_writes_its_function_and_loads_rows() {
    use bicraft_mysql::fake;
    let srv = fake::start(fake::Script {
        method: fake::Method::Native,
        ..fake::Script::new("reader", "s3cret!", std::sync::Arc::new(mysql_answer))
    })
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.mysql_settings = Some(bicraft_engine::MySqlSettings {
            extra_roots: bicraft_mysql::tls::pem_certificates(bicraft_mysql::fake::CA_PEM).unwrap(),
            ..bicraft_engine::MySqlSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "SingleStore");
    h.get_by_label("SingleStore user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "mysql", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "singlestore", "{p}");
    let m = item_m(h.state(), "orders");
    assert!(
        m.contains(&format!(
            "Source = SingleStoreODBC.Contents(\"{}\", \"shop\")",
            srv.server()
        )) && m.contains("orders_Table = Source{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    h.get_by(|n| {
        matches!(n.role(), Role::Button | Role::TreeItem) && n.label().as_deref() == Some("orders  (table)")
    })
    .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    assert!(
        !seen.logins.is_empty()
            && seen
                .logins
                .iter()
                .all(|(u, d, tls, _)| u == "reader" && d == "shop" && *tls),
        "{:?}",
        seen.logins
    );
}

/// The answers of the fake `shop` database in the fake server's Vertica mode: Vertica's catalog
/// listing, then the PostgreSQL test's rows.
fn vertica_answer(q: &str) -> bicraft_postgres::fake::Reply {
    use bicraft_postgres::fake::Reply;
    use bicraft_postgres::types::oid;
    if q == bicraft_postgres::sql::VERTICA_OBJECTS {
        return Reply::rows(
            &[
                ("table_schema", oid::VARCHAR),
                ("table_name", oid::VARCHAR),
                ("?column?", oid::VARCHAR),
            ],
            &[
                &[Some("public"), Some("orders"), Some("TABLE")],
                &[Some("public"), Some("recent"), Some("VIEW")],
            ],
        );
    }
    // a description reads no rows, as a server answers `LIMIT 0`
    match (q.strip_suffix(" LIMIT 0"), pg_answer(q)) {
        (Some(_), Reply::Rows { columns, .. }) => Reply::Rows {
            columns,
            rows: Vec::new(),
        },
        (_, other) => other,
    }
}

/// Vertica (G21): the entry takes a server, a database and a login, no SQL statement; it signs
/// in through the PostgreSQL connector's client in its Vertica mode (the fake's SHA-512 sign-in),
/// writes `Vertica.Database(server, database)` then the schema and table steps by `Name` and
/// `Kind`, previews and loads a table.
#[test]
fn the_vertica_entry_writes_its_function_and_loads_rows() {
    use bicraft_postgres::fake;
    let srv = fake::start(fake::Script {
        method: fake::Method::Sha512,
        vertica: true,
        ..fake::Script::new("reader", "s3cret!", std::sync::Arc::new(vertica_answer))
    })
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.pg_settings = Some(bicraft_engine::PgSettings {
            extra_roots: bicraft_postgres::tls::pem_certificates(bicraft_postgres::fake::CA_PEM).unwrap(),
            ..bicraft_engine::PgSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "Vertica");
    h.get_by_label("Vertica user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "shop");
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "vertica", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "vertica", "{p}");
    let m = item_m(h.state(), "public.orders");
    assert!(
        m.contains(&format!(
            "Source = Vertica.Database(\"{}\", \"shop\")",
            srv.server()
        )) && m.contains("public_Schema = Source{[Name=\"public\",Kind=\"Schema\"]}[Data]")
            && m.contains("orders_Table = public_Schema{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    open_folders(&mut h, &["public"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load public.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    assert!(!seen.vertica_startups.is_empty());
    assert!(
        !seen.logins.is_empty()
            && seen
                .logins
                .iter()
                .all(|(u, d, tls)| u == "reader" && d == "shop" && *tls)
    );
}

/// The Vertica entry's names in French.
#[test]
fn the_vertica_entry_speaks_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Vertica");
    h.get_by_label("Utilisateur Vertica");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Base de données"));
}

/// The Azure entries' names in French.
#[test]
fn the_azure_entries_speak_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    for entry in [
        "Base de données Azure SQL",
        "Azure Synapse Analytics SQL",
        "Azure SQL Managed Instance",
        "Azure Database pour PostgreSQL",
        "Azure Database pour MySQL",
    ] {
        click(&mut h, entry);
        h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Serveur"));
    }
}

/// The answers of the fake `SAMPLE` database of the Db2 test.
fn db2_answer(q: &str) -> bicraft_db2::fake::Reply {
    use bicraft_db2::fake::{Col, Reply};
    use bicraft_db2::types::sqltype;
    if q == bicraft_db2::sql::OBJECTS_LUW {
        let c = |n: &str| Col::new(n, sqltype::VARCHAR).not_null();
        return Reply::rows(
            &[c("TABSCHEMA"), c("TABNAME"), c("TYPE")],
            &[
                &[Some("SHOP"), Some("ORDERS"), Some("T")],
                &[Some("SHOP"), Some("RECENT"), Some("V")],
            ],
        );
    }
    let cols = [Col::new("ID", sqltype::INTEGER), Col::new("QTY", sqltype::BIGINT)];
    if q.contains("FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(-204, "42704", "SHOP.NOTHERE")
}

#[test]
fn get_data_db2_signs_in_lists_and_previews() {
    use bicraft_db2::fake;
    let srv = fake::start(fake::Script::new(
        "db2inst1",
        "s3cret!",
        "SAMPLE",
        std::sync::Arc::new(db2_answer),
    ))
    .unwrap();
    let make = || {
        let mut s = session();
        s.db2_settings = Some(bicraft_engine::Db2Settings {
            extra_roots: bicraft_db2::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::Db2Settings::default()
        });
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
    click(&mut h, "Get data");
    click(&mut h, "IBM Db2 database");
    h.get_by_label("Db2 user");
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "sample");
    type_into(&mut h, "User name", "db2inst1");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "db2", "{c}");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "db2", "{p}");
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("SHOP.RECENT  (view)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("SHOP.ORDERS  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["db2"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("QTY");
    assert!(
        srv.seen()
            .logins
            .iter()
            .all(|(u, d)| u == "db2inst1" && d == "SAMPLE")
    );
}

/// The answers of the fake Informix `stores` database of the Informix test: `systables`, then
/// `shop.orders` in Informix's SQL (its names unquoted).
fn informix_answer(q: &str) -> bicraft_db2::fake::Reply {
    use bicraft_db2::fake::{Col, Reply};
    use bicraft_db2::types::sqltype;
    if q == bicraft_db2::sql::OBJECTS_INFORMIX {
        let c = |n: &str| Col::new(n, sqltype::CHAR).length(32);
        return Reply::rows(
            &[
                c("owner"),
                c("tabname"),
                Col::new("tabtype", sqltype::CHAR).length(1),
            ],
            &[
                &[Some("shop"), Some("orders"), Some("T")],
                &[Some("shop"), Some("recent"), Some("V")],
            ],
        );
    }
    let cols = [Col::new("id", sqltype::INTEGER), Col::new("qty", sqltype::BIGINT)];
    if q.contains(" FROM shop.orders") {
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(-206, "42S02", "nothere")
}

/// IBM Informix (G21): the entry signs in, writes `Informix.Database(server, database)` and
/// Desktop's Schema/Item step, and loads the fake Informix server's rows (DRDA, the Db2
/// connector's client) into the model.
#[test]
fn the_informix_entry_writes_its_function_and_loads_rows() {
    use bicraft_db2::fake;
    let srv = fake::start(fake::Script::informix(
        "ifxuser",
        "s3cret!",
        "stores",
        std::sync::Arc::new(informix_answer),
    ))
    .unwrap();
    let mut h = app_on(|| {
        let mut s = session();
        s.db2_settings = Some(bicraft_engine::Db2Settings {
            extra_roots: bicraft_db2::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::Db2Settings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "IBM Informix database");
    h.get_by_label("Informix user");
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "Database", "stores");
    type_into(&mut h, "User name", "ifxuser");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "informix", "{c}");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "informix", "{p}");
    let m = item_m(h.state(), "shop.orders");
    assert!(
        m.contains(&format!(
            "Source = Informix.Database(\"{}\", \"stores\")",
            srv.server()
        )) && m.contains("Source{[Schema=\"shop\",Item=\"orders\"]}[Data]"),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("shop.recent  (view)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("shop.orders  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["informix"]), "{p}");
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load shop.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| {
        has_table(a, "shop orders")
    });
    let seen = srv.seen();
    assert!(!seen.logins.is_empty() && seen.logins.iter().all(|(u, d)| u == "ifxuser" && d == "stores"));
    assert!(
        seen.queries
            .contains(&bicraft_db2::sql::OBJECTS_INFORMIX.to_string())
    );
    // the preview's row limit in Informix's SQL
    assert!(
        seen.queries
            .iter()
            .any(|q| q.starts_with("SELECT FIRST 51 id, qty FROM shop.orders"))
    );
    assert!(
        !seen.queries.iter().any(|q| fake::not_informix(q)),
        "{:?}",
        seen.queries
    );
}

/// The answers of the fake SAP HANA server of the SAP HANA test.
fn hana_answer(q: &str) -> bicraft_hana::fake::Reply {
    use bicraft_hana::fake::{Col, Reply};
    use bicraft_hana::types::code;
    if q == bicraft_hana::sql::OBJECTS {
        let c = |n: &str| Col::new(n, code::NVARCHAR);
        return Reply::rows(
            &[c("SCHEMA_NAME"), c("TABLE_NAME"), c("KIND")],
            &[
                &[Some("SHOP"), Some("ORDERS"), Some("TABLE")],
                &[Some("SHOP"), Some("RECENT"), Some("VIEW")],
            ],
        );
    }
    let cols = [Col::new("ID", code::INT), Col::new("QTY", code::BIGINT)];
    // the columns alone: the client refuses rows to a description
    if q == bicraft_hana::sql::columns("\"SHOP\".\"ORDERS\"")
        || (q.ends_with(" WHERE 1 = 0") && q.contains("FROM \"SHOP\".\"ORDERS\""))
    {
        return Reply::rows(&cols, &[]);
    }
    if q.contains("FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(259, "HY000", "invalid table name")
}

#[test]
fn get_data_sap_hana_signs_in_lists_and_previews() {
    use bicraft_hana::fake;
    let srv = fake::start(fake::Script::new(
        "READER",
        "s3cret!",
        std::sync::Arc::new(hana_answer),
    ))
    .unwrap();
    let make = || {
        let mut s = session();
        s.hana_settings = Some(bicraft_engine::HanaSettings {
            extra_roots: bicraft_hana::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::HanaSettings::default()
        });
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
    click(&mut h, "Get data");
    click(&mut h, "SAP HANA database");
    h.get_by_label("SAP HANA user");
    // the function takes the server alone: no database to type
    assert!(h.query_by_label("Database").is_none());
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "User name", "READER");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "saphana", "{c}");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "saphana", "{p}");
    assert_eq!(p.get("database"), None, "{p}");
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("SHOP.RECENT  (view)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("SHOP.ORDERS  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["saphana"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("QTY");
    assert!(srv.seen().logins.iter().all(|u| u == "READER"));
}

/// The answers of the fake Exasol server of the Exasol test.
fn exasol_answer(q: &str) -> bicraft_exasol::fake::Reply {
    use bicraft_exasol::fake::{Col, Reply};
    if q == bicraft_exasol::sql::OBJECTS {
        let c = Col::varchar;
        return Reply::rows(
            &[c("TABLE_SCHEMA"), c("TABLE_NAME"), c("KIND")],
            &[
                &["\"SHOP\"", "\"ORDERS\"", "\"TABLE\""],
                &["\"SHOP\"", "\"RECENT\"", "\"VIEW\""],
            ],
        );
    }
    let cols = [Col::decimal("ID", 18, 0), Col::decimal("QTY", 18, 0)];
    if q.ends_with(" WHERE 1 = 0") && q.contains("FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[]);
    }
    if q.contains("FROM \"SHOP\".\"ORDERS\"") {
        return Reply::rows(&cols, &[&["1", "3"], &["2", "5"]]);
    }
    Reply::error("42000", "object not found")
}

#[test]
fn get_data_exasol_signs_in_lists_and_previews() {
    use bicraft_exasol::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(exasol_answer),
    ))
    .unwrap();
    let make = || {
        let mut s = session();
        s.exasol_settings = Some(bicraft_engine::ExasolSettings {
            extra_roots: bicraft_exasol::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::ExasolSettings::default()
        });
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
    click(&mut h, "Get data");
    click(&mut h, "Exasol");
    h.get_by_label("Exasol user");
    // the function takes the server and the encryption: no database, no statement
    assert!(h.query_by_label("Database").is_none());
    assert!(h.query_by_label("SQL statement").is_none());
    h.get_by_label("Encrypted (TLS)");
    type_into(&mut h, "Server", &srv.server());
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "exasol", "{c}");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "exasol", "{p}");
    assert_eq!(p["encrypted"], true, "{p}");
    assert_eq!(p.get("database"), None, "{p}");
    open_folders(&mut h, &["SHOP"]);
    tree_item(&h, "RECENT  (view)");
    tree_item(&h, "ORDERS  (table)").click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["exasol"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("QTY");
    assert!(srv.seen().logins.iter().all(|u| u == "reader"));
}

/// The answers of the fake HiveServer2 server of the Spark, Impala and Hive LLAP tests.
fn hive_answer(q: &str) -> bicraft_hive::fake::Reply {
    use bicraft_hive::fake::{Col, Reply};
    use bicraft_hive::types::id;
    let cols = [Col::new("id", id::INT), Col::new("qty", id::BIGINT)];
    if q.contains("FROM `shop`.`orders`") {
        if q.ends_with(" LIMIT 0") {
            return Reply::rows(&cols, &[]);
        }
        return Reply::rows(&cols, &[&[Some("1"), Some("3")], &[Some("2"), Some("5")]]);
    }
    Reply::error(10001, "42S02", "Table not found")
}

/// Get data › `entry` against a fake HiveServer2 server in `mode`, signed in by `sign_in` (which
/// fills the login fields), up to the preview of `shop.orders` (with `database`, Hive LLAP's, the
/// database typed and its tables listed by name alone); returns the server and what was sent to
/// source.credentials and source.navigate.
fn hive_get_data(
    entry: &str,
    mode: bicraft_hive::fake::Mode,
    database: Option<&str>,
    sign_in: &dyn Fn(&mut Harness<'static, App>),
) -> (bicraft_hive::fake::FakeServer, Value, Value, Value) {
    use bicraft_hive::fake::{self, Script};
    let srv = fake::start(
        Script::new(mode, "analyst", "s3cret!", std::sync::Arc::new(hive_answer))
            .tables(&[("shop", "orders", "TABLE"), ("shop", "recent", "VIEW")]),
    )
    .unwrap();
    let make = || {
        let mut s = session();
        s.hive_settings = Some(bicraft_engine::HiveSettings {
            extra_roots: bicraft_hive::pem_certificates(fake::CA_PEM).unwrap(),
            ..bicraft_engine::HiveSettings::default()
        });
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
    click(&mut h, "Get data");
    click(&mut h, entry);
    // no statement to type; Spark and Impala take the server alone, Hive LLAP its database too
    assert!(h.query_by_label("SQL statement").is_none());
    match database {
        Some(db) => type_into(&mut h, "Database", db),
        None => assert!(h.query_by_label("Database").is_none()),
    }
    type_into(&mut h, "Server", &srv.server());
    sign_in(&mut h);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the credential");
    assert_eq!(c["password"], Value::Null, "the history keeps no password: {c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let nav = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(nav.get("database").and_then(Value::as_str), database, "{nav}");
    // Impala's databases are folders of the Navigator's tree; Spark's flat list names them
    let tree = entry == "Impala";
    let prefix = if database.is_some() || tree { "" } else { "shop." };
    let recent = format!("{prefix}recent  (view)");
    let orders = format!("{prefix}orders  (table)");
    let role = if tree {
        open_folders(&mut h, &["shop"]);
        Role::TreeItem
    } else {
        Role::Button
    };
    h.get_by(|n| n.role() == role && n.label().as_deref() == Some(recent.as_str()));
    h.get_by(|n| n.role() == role && n.label().as_deref() == Some(orders.as_str()))
        .click();
    steps(&mut h, 3);
    let preview = last_sent(&h, "query.preview").unwrap();
    until(&mut h, "the preview", previewed);
    h.get_by_label("qty");
    (srv, c, nav, preview)
}

#[test]
fn get_data_spark_over_http_signs_in_lists_and_previews() {
    let (srv, c, nav, preview) = hive_get_data("Spark", bicraft_hive::fake::Mode::Http, None, &|h| {
        h.get_by_label("Spark user");
        h.get_by_label("HTTP").click();
        steps(h, 2);
        type_into(h, "User name", "analyst");
        type_into(h, "Password", "s3cret!");
    });
    assert_eq!(c["kind"], "spark", "{c}");
    assert_eq!(nav["kind"], "spark", "{nav}");
    assert_eq!(nav["protocol"], "http", "{nav}");
    assert_eq!(preview["allow_connectors"], json!(["spark"]), "{preview}");
    let seen = srv.seen();
    assert!(!seen.logins.is_empty() && seen.logins.iter().all(|u| u == "analyst"));
}

#[test]
fn get_data_impala_anonymous_lists_and_previews() {
    let (srv, c, nav, preview) = hive_get_data("Impala", bicraft_hive::fake::Mode::NoSasl, None, &|h| {
        h.get_by_label("Impala user");
        assert!(h.query_by_label("HTTP").is_none());
        h.get_by_label("Anonymous access (no user name)").click();
        steps(h, 2);
    });
    assert_eq!(c["kind"], "impala", "{c}");
    assert_eq!(c["authentication"], "anonymous", "{c}");
    assert_eq!(nav["kind"], "impala", "{nav}");
    assert_eq!(nav.get("protocol"), None, "{nav}");
    assert_eq!(preview["allow_connectors"], json!(["impala"]), "{preview}");
    assert!(srv.seen().logins.is_empty());
}

#[test]
fn get_data_hive_llap_standard_signs_in_lists_its_database_and_previews() {
    let (srv, c, nav, preview) =
        hive_get_data("Hive LLAP", bicraft_hive::fake::Mode::Sasl, Some("shop"), &|h| {
            h.get_by_label("Hive LLAP user");
            assert!(h.query_by_label("Anonymous access (no user name)").is_none());
            h.get_by_label("Thrift transport");
            type_into(h, "User name", "analyst");
            type_into(h, "Password", "s3cret!");
        });
    assert_eq!(c["kind"], "hivellap", "{c}");
    assert_eq!(nav["kind"], "hivellap", "{nav}");
    assert_eq!(nav["protocol"], "standard", "{nav}");
    assert_eq!(preview["allow_connectors"], json!(["hivellap"]), "{preview}");
    let seen = srv.seen();
    assert!(!seen.logins.is_empty() && seen.logins.iter().all(|u| u == "analyst"));
    // the Navigator and the preview each list the call's database only
    assert!(
        seen.table_patterns.iter().all(|p| p == "shop"),
        "{:?}",
        seen.table_patterns
    );
}

#[test]
fn get_data_azure_hive_llap_signs_in_over_https_lists_and_previews() {
    let (srv, c, nav, preview) = hive_get_data(
        "Azure HDInsight Interactive Query",
        bicraft_hive::fake::Mode::Http,
        Some("shop"),
        &|h| {
            h.get_by_label("Hive LLAP user");
            assert!(h.query_by_label("Thrift transport").is_none());
            type_into(h, "User name", "analyst");
            type_into(h, "Password", "s3cret!");
        },
    );
    assert_eq!(c["kind"], "azurehivellap", "{c}");
    assert_eq!(nav["kind"], "azurehivellap", "{nav}");
    assert_eq!(nav.get("protocol"), None, "{nav}");
    assert_eq!(preview["allow_connectors"], json!(["azurehivellap"]), "{preview}");
    assert!(srv.seen().logins.iter().all(|u| u == "analyst"));
}

/// Whether the Navigator lists `n` items.
pub(super) fn listed(a: &App, n: usize) -> bool {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .is_some_and(|nav| nav.items.len() == n)
}

pub(super) fn previewed(a: &App) -> bool {
    a.cmd
        .get_data
        .as_ref()
        .and_then(|d| d.nav.as_ref())
        .is_some_and(|n| matches!(n.preview, Some(Ok(_))))
}

pub(super) fn has_table(a: &App, name: &str) -> bool {
    a.loaded.as_ref().is_some_and(|l| {
        l.snap
            .pointer("/model/tables")
            .and_then(Value::as_array)
            .is_some_and(|t| t.iter().any(|t| t["name"] == name))
    })
}

#[test]
fn get_data_web_reads_a_json_url_previews_and_loads() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Web");
    assert!(h.get_by_label("Connect").accesskit_node().is_disabled());
    type_into(&mut h, "URL", &srv.url("/data.json"));
    click(&mut h, "Connect");
    let p = last_sent(&h, "source.navigate").expect("Connect runs source.navigate");
    assert_eq!(p, json!({"kind": "web", "url": srv.url("/data.json")}));
    until(&mut h, "the item", |a| listed(a, 1));
    // one item: checked and previewed at once
    until(&mut h, "the preview", previewed);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["web"]), "{p}");
    h.get_by_label("score");
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert_eq!(p["allow_connectors"], json!(["web"]), "{p}");
    assert_eq!(p["tables"][0]["name"], "data", "{p}");
    until(&mut h, "the dialog closes", |a| a.cmd.get_data.is_none());
    until(&mut h, "the table is in the model", |a| has_table(a, "data"));
}

#[test]
fn get_data_odata_lists_entity_sets_previews_and_loads() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "OData feed");
    type_into(&mut h, "Feed URL", &srv.url("/odata/"));
    click(&mut h, "Connect");
    until(&mut h, "the entity sets", |a| listed(a, 2));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Categories  (table)"));
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Products  (table)"))
        .click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["allow_connectors"], json!(["odata"]), "{p}");
    until(&mut h, "the preview", previewed);
    h.get_by_label("InStock");
    h.get_by_label("Load Products").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert_eq!(p["allow_connectors"], json!(["odata"]), "{p}");
    until(&mut h, "the dialog closes", |a| a.cmd.get_data.is_none());
    until(&mut h, "the table is in the model", |a| has_table(a, "Products"));
}

/// Load says which columns it left out, those a model cannot hold: the nested ones of an entity
/// set here; a table that has none says nothing of the kind.
#[test]
fn load_names_the_columns_it_left_out() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "OData feed");
    type_into(&mut h, "Feed URL", &srv.url("/sales/"));
    click(&mut h, "Connect");
    until(&mut h, "the sets", |a| listed(a, 3));
    h.get_by_label("Load Customers").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table", |a| has_table(a, "Customers"));
    let said = h.state().status.clone();
    assert!(said.contains("Address") && said.contains("Orders"), "{said}");
    assert!(!said.contains("Name"), "{said}");
}

#[test]
fn a_web_page_or_a_bad_address_stays_in_the_gallery() {
    let srv = bicraft_webdata::fake::start_shop().unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Web");
    type_into(&mut h, "URL", "example.com/data.json");
    click(&mut h, "Connect");
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(d.problem.is_some_and(|p| p.contains("http")));
    assert_eq!(count_sent(&h, "source.navigate"), 0);
    type_into(&mut h, "URL", &srv.url("/page.html"));
    click(&mut h, "Connect");
    until(&mut h, "the refusal", |a| {
        a.cmd
            .get_data
            .as_ref()
            .is_some_and(|d| !d.busy && d.problem.is_some())
    });
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(d.nav.is_none(), "still the gallery");
    assert!(d.problem.unwrap_or_default().contains("HTML"));
}

#[test]
fn the_web_entries_speak_french() {
    let mut h = app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Flux OData");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("URL du flux"));
    click(&mut h, "Web");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("URL"));
    h.get_by_label("Se connecter");
}

/// The answers of the fake ClickHouse server of the ClickHouse test: database `shop`, its table
/// `orders` and view `recent`.
fn clickhouse_answer(q: &str) -> bicraft_clickhouse::fake::Reply {
    use bicraft_clickhouse::fake::Reply;
    use serde_json::json;
    if q == bicraft_clickhouse::sql::DATABASES {
        return Reply::rows(&[("name", "String")], &[vec![json!("shop")]]);
    }
    if q.starts_with("SELECT name, engine FROM system.tables WHERE database = 'shop'") {
        return Reply::rows(
            &[("name", "String"), ("engine", "String")],
            &[
                vec![json!("orders"), json!("MergeTree")],
                vec![json!("recent"), json!("View")],
            ],
        );
    }
    let cols = [("id", "UInt32"), ("qty", "Nullable(Int64)")];
    if q == "SELECT * FROM `shop`.`orders` LIMIT 0" || q.ends_with(" WHERE 1 = 0") {
        return Reply::rows(&cols, &[]);
    }
    if q.starts_with("SELECT `id`, `qty` FROM `shop`.`orders`") {
        return Reply::rows(&cols, &[vec![json!(1), json!("3")], vec![json!(2), json!("5")]]);
    }
    Reply::error(60, "UNKNOWN_TABLE", &format!("the fake cannot run `{q}`"))
}

/// Get data › ClickHouse: a server with its port, no database (every database is listed) and a
/// login; the Navigator writes `ClickHouse.Database(server, port)` then the database and table
/// steps by `Name` and `Kind`, previews and loads a table.
#[test]
fn the_clickhouse_entry_writes_its_function_and_loads_rows() {
    use bicraft_clickhouse::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(clickhouse_answer),
    ))
    .unwrap();
    let port = srv.port();
    let mut h = app_on(|| {
        let mut s = session();
        s.clickhouse_settings = Some(bicraft_engine::ClickHouseSettings {
            encrypt: false,
            ..bicraft_engine::ClickHouseSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "ClickHouse");
    h.get_by_label("ClickHouse user");
    assert!(h.query_by_label("SQL statement").is_none());
    type_into(&mut h, "Server", &format!("127.0.0.1:{port}"));
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "clickhouse", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "clickhouse", "{p}");
    assert!(p.get("database").is_none(), "{p}");
    let m = item_m(h.state(), "shop.orders");
    assert!(
        m.contains(&format!("Source = ClickHouse.Database(\"127.0.0.1\", {port})"))
            && m.contains("shop_Database = Source{[Name=\"shop\",Kind=\"Database\"]}[Data]")
            && m.contains("orders_Table = shop_Database{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    open_folders(&mut h, &["shop"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load shop.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    assert!(!seen.sign_ins.is_empty() && seen.sign_ins.iter().all(|(u, ok)| u == "reader" && *ok));
}

/// The ClickHouse entry's names in French.
#[test]
fn the_clickhouse_entry_speaks_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "ClickHouse");
    h.get_by_label("Utilisateur ClickHouse");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Base de données"));
}

/// The Google BigQuery entry's names in French.
#[test]
fn the_bigquery_entry_speaks_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Google BigQuery");
    for label in ["Projet de facturation", "Projet", "Jeton d'accès"] {
        h.get_by(|n| {
            matches!(n.role(), Role::TextInput | Role::PasswordInput) && n.label().as_deref() == Some(label)
        });
    }
}

/// The answers of the fake Trino coordinator of the Starburst test: catalog `tpch`, its schema
/// `sf1`, its table `orders` and view `recent`.
pub(super) fn starburst_answer(q: &str) -> bicraft_trino::fake::Reply {
    use bicraft_trino::fake::Reply;
    use serde_json::json;
    if q == bicraft_trino::sql::CATALOGS {
        return Reply::rows(&[("Catalog", "varchar")], &[vec![json!("tpch")]]);
    }
    if q.starts_with("SELECT schema_name FROM \"tpch\"") {
        return Reply::rows(&[("schema_name", "varchar")], &[vec![json!("sf1")]]);
    }
    if q.starts_with("SELECT table_name, table_type FROM \"tpch\"") {
        return Reply::rows(
            &[("table_name", "varchar"), ("table_type", "varchar")],
            &[
                vec![json!("orders"), json!("BASE TABLE")],
                vec![json!("recent"), json!("VIEW")],
            ],
        );
    }
    let cols = [("id", "integer"), ("qty", "bigint")];
    if q.starts_with("SELECT column_name, data_type FROM \"tpch\"") {
        let rows: Vec<Vec<serde_json::Value>> = cols.iter().map(|(n, t)| vec![json!(n), json!(t)]).collect();
        return Reply::rows(&[("column_name", "varchar"), ("data_type", "varchar")], &rows);
    }
    if q.starts_with("SELECT \"id\", \"qty\" FROM \"tpch\".\"sf1\".\"orders\"") {
        if q.ends_with(" WHERE 1 = 0") {
            return Reply::rows(&cols, &[]);
        }
        return Reply::rows(&cols, &[vec![json!(1), json!(3)], vec![json!(2), json!(5)]]);
    }
    Reply::error("TABLE_NOT_FOUND", &format!("the fake cannot run `{q}`"))
}

/// Get data › Starburst: a server with its port, no catalog (every catalog is listed) and a
/// login; the Navigator writes `StarburstPresto.Contents(host, port)` then the catalog, schema
/// and table steps by `Name` and `Kind`, previews and loads a table.
#[test]
fn the_starburst_entry_writes_its_function_and_loads_rows() {
    use bicraft_trino::fake;
    let srv = fake::start(fake::Script::new(
        "reader",
        "s3cret!",
        std::sync::Arc::new(starburst_answer),
    ))
    .unwrap();
    let port = srv.port();
    let mut h = app_on(|| {
        let mut s = session();
        s.starburst_settings = Some(bicraft_engine::StarburstSettings {
            encrypt: false,
            password_over_http: true,
            ..bicraft_engine::StarburstSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "Starburst");
    h.get_by_label("Starburst user");
    assert!(h.query_by_label("SQL statement").is_none());
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Catalog"));
    type_into(&mut h, "Server", &format!("127.0.0.1:{port}"));
    type_into(&mut h, "User name", "reader");
    type_into(&mut h, "Password", "s3cret!");
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the user");
    assert_eq!(c["kind"], "starburst", "{c}");
    until(&mut h, "the items", |a| listed(a, 2));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p["kind"], "starburst", "{p}");
    assert!(p.get("catalog").is_none() && p.get("database").is_none(), "{p}");
    let m = item_m(h.state(), "tpch.sf1.orders");
    assert!(
        m.contains(&format!(
            "Source = StarburstPresto.Contents(\"127.0.0.1\", {port})"
        )) && m.contains("tpch_Database = Source{[Name=\"tpch\",Kind=\"Database\"]}[Data]")
            && m.contains("sf1_Schema = tpch_Database{[Name=\"sf1\",Kind=\"Schema\"]}[Data]")
            && m.contains("orders_Table = sf1_Schema{[Name=\"orders\",Kind=\"Table\"]}[Data]"),
        "{m}"
    );
    open_folders(&mut h, &["tpch", "sf1"]);
    tree_item(&h, "orders  (table)").click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    h.get_by_label("Load tpch.sf1.orders").click();
    steps(&mut h, 3);
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "orders"));
    let seen = srv.seen();
    assert!(
        !seen.requests.is_empty()
            && seen
                .requests
                .iter()
                .all(|r| r.user == "reader" && r.authorization == Some(true))
    );
}

/// The Starburst entry's names in French.
#[test]
fn the_starburst_entry_speaks_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Starburst");
    h.get_by_label("Utilisateur Starburst");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Catalogue"));
}

const KUSTO_TOKEN: &str = "eyJ0eXAiOiJKV1QiLCJhbGciOiJub25lIn0.ui-kusto-token";

/// The answers of the fake Kusto server of the Azure Data Explorer test: database `Shop` and its
/// table `Orders`.
fn kusto_answer(db: &str, q: &str, mgmt: bool) -> bicraft_kusto::fake::Reply {
    use bicraft_kusto::fake::Reply;
    if mgmt && q == ".show tables" && db == "Shop" {
        return Reply::rows(
            &[("TableName", "string"), ("DatabaseName", "string")],
            &[vec![json!("Orders"), json!("Shop")]],
        );
    }
    if !mgmt && db == "Shop" && q.starts_with("['Orders']") {
        let rows = if q.ends_with("| take 0") {
            Vec::new()
        } else {
            vec![vec![json!(1), json!(3)], vec![json!(2), json!(5)]]
        };
        return Reply::rows(&[("id", "long"), ("qty", "long")], &rows);
    }
    Reply::error("General_BadRequest", &format!("the fake cannot run `{q}`"))
}

/// Get data › Azure Data Explorer: a cluster, a database and an access token, no warehouse; the
/// token goes to `source.credentials {kind: kusto}`, the Navigator writes
/// `AzureDataExplorer.Contents(cluster, database)` then the table by `Name`, previews and loads it,
/// every request carrying the token.
#[test]
fn the_kusto_entry_sends_its_token_and_loads_rows() {
    use bicraft_kusto::fake;
    let srv = fake::start(fake::Script::new(KUSTO_TOKEN, std::sync::Arc::new(kusto_answer))).unwrap();
    let cluster = srv.cluster();
    let mut h = app_on(|| {
        let mut s = session();
        s.kusto_settings = Some(bicraft_engine::KustoSettings {
            encrypt: false,
            ..bicraft_engine::KustoSettings::default()
        });
        s
    });
    click(&mut h, "Get data");
    click(&mut h, "Azure Data Explorer (Kusto)");
    assert!(h.query_by_label("Warehouse").is_none());
    type_into(&mut h, "Cluster", &cluster);
    type_into(&mut h, "Database", "Shop");
    type_into(&mut h, "Access token", KUSTO_TOKEN);
    click(&mut h, "Connect");
    let c = last_sent(&h, "source.credentials").expect("Connect stores the token");
    assert_eq!(
        (c["kind"].as_str(), c["server"].as_str()),
        (Some("kusto"), Some(cluster.as_str())),
        "{c}"
    );
    until(&mut h, "the items", |a| listed(a, 1));
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        (p["kind"].as_str(), p["database"].as_str()),
        (Some("kusto"), Some("Shop")),
        "{p}"
    );
    assert!(
        p.get("warehouse").is_none() && p.get("http_path").is_none(),
        "{p}"
    );
    let m = item_m(h.state(), "Shop.Orders");
    assert!(
        m.contains(&format!(
            "Source = AzureDataExplorer.Contents(\"https://{cluster}\", \"Shop\")"
        )) && m.contains("Orders_Table = Source{[Name=\"Orders\"]}[Data]"),
        "{m}"
    );
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Shop.Orders  (table)"))
        .click();
    steps(&mut h, 3);
    until(&mut h, "the preview", previewed);
    assert_eq!(preview_rows(h.state()), 2);
    // the one item of a database comes checked
    click(&mut h, "Load");
    until(&mut h, "the table is in the model", |a| has_table(a, "Orders"));
    let seen = srv.seen();
    assert!(!seen.requests.is_empty() && seen.requests.iter().all(|r| r.authorized));
}

/// Dataverse (G21): the entry takes the environment's domain alone (no database, login or token
/// field), Connect runs `source.navigate {kind: dataverse, server}` without storing credentials,
/// and without a Microsoft Entra sign-in the refusal stays in the gallery, nothing sent to the
/// server.
#[test]
fn the_dataverse_entry_navigates_with_its_domain_alone() {
    let (srv, mut h) = sql_app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Dataverse");
    for field in ["Database", "User name", "Password", "Access token"] {
        assert!(h.query_by_label(field).is_none(), "{field}");
    }
    type_into(&mut h, "Environment domain", &srv.server());
    click(&mut h, "Connect");
    until(&mut h, "the refusal", |a| {
        a.cmd
            .get_data
            .as_ref()
            .is_some_and(|d| !d.busy && d.problem.is_some())
    });
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"kind": "dataverse", "server": srv.server()}));
    assert!(last_sent(&h, "source.credentials").is_none());
    assert!(h.state().cmd.get_data.as_ref().is_some_and(|d| d.nav.is_none()));
    assert!(srv.seen().logins.is_empty());
}

/// Common Data Service (legacy) and Business Central (G21, G58): each entry takes its
/// environment alone (no login or token field, Business Central an optional company), Connect
/// runs `source.navigate` with the connector's kind and nothing else, and without a Microsoft
/// Entra sign-in the refusal stays in the gallery, nothing sent to the service.
#[test]
fn the_dynamics_entries_navigate_with_their_environment_alone() {
    let srv = bicraft_webdata::fake::start_dynamics().unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    click(&mut h, "Common Data Service (legacy)");
    for field in ["User name", "Password", "Access token", "Company"] {
        assert!(h.query_by_label(field).is_none(), "{field}");
    }
    type_into(&mut h, "Environment URL", &srv.url("/"));
    click(&mut h, "Connect");
    let refused = |a: &App| {
        a.cmd
            .get_data
            .as_ref()
            .is_some_and(|d| !d.busy && d.problem.is_some())
    };
    until(&mut h, "the refusal", refused);
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(p, json!({"kind": "dataverse_legacy", "url": srv.url("/")}));
    let d = h.state().cmd.get_data.clone().unwrap();
    assert!(d.nav.is_none() && d.problem.unwrap_or_default().contains("Microsoft Entra"));

    click(&mut h, "Dynamics 365 Business Central");
    for field in ["User name", "Password", "Access token"] {
        assert!(h.query_by_label(field).is_none(), "{field}");
    }
    type_into(&mut h, "Environment", "Production");
    type_into(&mut h, "Company", "CRONUS USA, Inc.");
    click(&mut h, "Connect");
    until(&mut h, "the refusal", refused);
    let p = last_sent(&h, "source.navigate").unwrap();
    assert_eq!(
        p,
        json!({"kind": "business_central", "environment": "Production", "company": "CRONUS USA, Inc."})
    );
    assert!(last_sent(&h, "source.credentials").is_none());
    assert!(srv.seen().is_empty());
}

/// The Dataverse entry's names in French.
#[test]
fn the_dataverse_entry_speaks_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Dataverse");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Domaine de l'environnement"));
}

/// The Common Data Service (legacy) and Business Central entries' names in French.
#[test]
fn the_dynamics_entries_speak_french() {
    let mut h = app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Common Data Service (hérité)");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("URL de l'environnement"));
    click(&mut h, "Dynamics 365 Business Central");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Environnement"));
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Société"));
}

/// The Azure Data Explorer entry's names in French.
#[test]
fn the_kusto_entry_speaks_french() {
    let (_srv, mut h) = sql_app("fr-FR");
    click(&mut h, "Obtenir des données");
    click(&mut h, "Azure Data Explorer (Kusto)");
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Cluster"));
    h.get_by(|n| text_input(n.role()) && n.label().as_deref() == Some("Jeton d'accès"));
    assert!(h.query_by_label("Entrepôt").is_none());
}

/// A database item's table is named as Desktop names it, dots turned to spaces (`public.sales`
/// loads as `public sales`, data/tests/desktop/connector_navigator.json); a file's item keeps
/// its name, and a name taken gets its number after the change.
#[test]
fn a_database_item_loads_under_desktops_table_name() {
    use crate::get_data::{Item, table_names};
    let recorded: Value = serde_json::from_str(include_str!(
        "../../../data/tests/desktop/connector_navigator.json"
    ))
    .unwrap();
    let item = |name: &str| {
        Item {
        name: name.into(),
        kind: "Table".into(),
        m: "let\n    Source = PostgreSQL.Database(\"h\", \"d\"),\n    t = Source{[Schema=\"s\",Item=\"t\"]}[Data]\nin\n    t".into(),
        hidden: false,
        error: None,
        warnings: Vec::new(),
        marks: None,
        view: None,
        open: None,
    }
    };
    for c in recorded["connectors"].as_object().unwrap().values() {
        // a flat list records its items, a hierarchical one its folders' items
        let items: Vec<&Value> = match c["items"].as_array() {
            Some(items) => items.iter().collect(),
            None => c["folders"]
                .as_object()
                .unwrap()
                .values()
                .flat_map(|f| f.as_array().unwrap())
                .collect(),
        };
        let shown = items
            .iter()
            .filter_map(|i| i[0].as_str())
            .find(|n| *n == "sales" || *n == "public.sales")
            .unwrap();
        assert_eq!(
            table_names(&[&item(shown)], &[], true),
            [c["loaded"].as_str().unwrap()]
        );
    }
    let (a, b) = (item("public.sales"), item("Sales.2026"));
    assert_eq!(
        table_names(&[&a, &a], &["public sales".into()], true),
        ["public sales (2)", "public sales (3)"]
    );
    assert_eq!(table_names(&[&b], &[], false), ["Sales.2026"]);
}

/// An item of a hierarchical Navigator whose query navigates `steps` (step, `Name`, `Kind`) from
/// a source, as BIcraft's Navigators write them.
fn nav_item(name: &str, steps: &[(&str, &str, &str)]) -> crate::get_data::Item {
    let mut m = String::from("let\n    Source = Impala.Database(\"h\")");
    let mut of = "Source".to_string();
    for (step, leaf, kind) in steps {
        m.push_str(&format!(
            ",\n    {step} = {of}{{[Name=\"{leaf}\",Kind=\"{kind}\"]}}[Data]"
        ));
        of = step.to_string();
    }
    m.push_str(&format!("\nin\n    {of}"));
    crate::get_data::Item {
        name: name.into(),
        kind: "Table".into(),
        m,
        hidden: false,
        error: None,
        warnings: Vec::new(),
        marks: None,
        view: None,
        open: None,
    }
}

/// A hierarchical Navigator's item loads under its table's own name, as Desktop loaded Impala's
/// `default › sales` as `sales` (data/tests/desktop/connector_navigator.json): two databases'
/// `sales` load as `sales` and `sales (2)`.
#[test]
fn a_hierarchical_navigators_item_loads_under_its_tables_name() {
    let sales = |db: &str| {
        let schema = format!("{db}_Schema");
        nav_item(
            &format!("{db}.sales"),
            &[(&schema, db, "Schema"), ("sales_Table", "sales", "Table")],
        )
    };
    let (a, b) = (sales("default"), sales("ops"));
    let names = crate::get_data::table_names(&[&a, &b], &[], true);
    assert_eq!(names, ["sales", "sales (2)"]);
}

/// A three-level item (catalog › schema › table) loads under its table alone, and a table whose
/// name holds a dot keeps it whole.
#[test]
fn a_three_level_navigators_item_loads_under_its_tables_name() {
    let deep = nav_item(
        "shop.public.orders",
        &[
            ("shop_Database", "shop", "Database"),
            ("public_Schema", "public", "Schema"),
            ("orders_Table", "orders", "Table"),
        ],
    );
    let dotted = nav_item(
        "shop.public.orders.2026",
        &[
            ("shop_Database", "shop", "Database"),
            ("public_Schema", "public", "Schema"),
            ("t", "orders.2026", "Table"),
        ],
    );
    assert_eq!(
        crate::get_data::table_names(&[&deep, &dotted], &[], true),
        ["orders", "orders.2026"]
    );
}

/// An Impala-style Navigator of two databases (`shop`: `recent` and `orders`; `ops`: `events`),
/// as `source.navigate` answers it, open in the dialog.
fn tree_app(lang: &str) -> Harness<'static, App> {
    let mut h = app(lang);
    let item = |db: &str, table: &str, kind: &str| {
        let schema = format!("{db}_Schema");
        let step = format!("{table}_Table");
        let mut it = nav_item(
            &format!("{db}.{table}"),
            &[(&schema, db, "Schema"), (&step, table, "Table")],
        );
        it.m =
            it.m.replace("Impala.Database(\"h\")", "Impala.Database(\"127.0.0.1:9\")");
        it.kind = kind.into();
        it
    };
    crate::get_data::open(h.state_mut());
    let d = h.state_mut().cmd.get_data.as_mut().unwrap();
    d.nav = Some(crate::get_data::Nav {
        path: "127.0.0.1:9".into(),
        data_root: String::new(),
        items: vec![
            item("shop", "recent", "View"),
            item("shop", "orders", "Table"),
            item("ops", "events", "Table"),
        ],
        checked: Default::default(),
        selected: None,
        preview: None,
        search: String::new(),
        connectors: vec!["impala".into()],
        expanded: Default::default(),
        cube_source: Value::Null,
        cubes: Default::default(),
        focus_first: false,
        expand_records: false,
    });
    steps(&mut h, 3);
    h
}

pub(super) fn tree_item<'h>(h: &'h Harness<'_, App>, label: &'h str) -> egui_kittest::Node<'h> {
    h.get_by(|n| n.role() == Role::TreeItem && n.label().as_deref() == Some(label))
}

/// Opens the Navigator tree's folders `folders`, one inside the other (each row is labelled
/// `<name>  (<checked> of <total> checked)`).
pub(super) fn open_folders(h: &mut Harness<'_, App>, folders: &[&str]) {
    for f in folders {
        let head = format!("{f}  (");
        h.get_by(|n| n.role() == Role::TreeItem && n.label().is_some_and(|l| l.starts_with(head.as_str())))
            .click();
        steps(h, 3);
    }
}

fn has_tree_item(h: &Harness<'_, App>, label: &str) -> bool {
    h.query_by(|n| n.role() == Role::TreeItem && n.label().as_deref() == Some(label))
        .is_some()
}

fn expanded(h: &Harness<'_, App>, label: &str) -> Option<bool> {
    tree_item(h, label).accesskit_node().data().is_expanded()
}

/// A hierarchical source's Navigator (G58) shows a closed folder per database, as Desktop does,
/// no flat `database.table` list; a click opens a folder (the accessibility tree says so) and
/// lists its tables by their own names.
#[test]
fn a_hierarchical_navigator_shows_a_closed_folder_per_database() {
    let mut h = tree_app("en-US");
    for folder in ["shop  (0 of 2 checked)", "ops  (0 of 1 checked)"] {
        assert_eq!(expanded(&h, folder), Some(false), "{folder}");
    }
    for table in ["recent  (view)", "orders  (table)", "events  (table)"] {
        assert!(!has_tree_item(&h, table), "{table} shows in a closed folder");
    }
    assert!(h.query_by_label("Load shop.orders").is_none());
    assert!(h.query_by_label("shop.orders  (table)").is_none());
    tree_item(&h, "shop  (0 of 2 checked)").click();
    steps(&mut h, 3);
    assert_eq!(expanded(&h, "shop  (0 of 2 checked)"), Some(true));
    assert_eq!(expanded(&h, "ops  (0 of 1 checked)"), Some(false));
    assert!(has_tree_item(&h, "recent  (view)") && has_tree_item(&h, "orders  (table)"));
    assert!(!has_tree_item(&h, "events  (table)"));
}

/// Checking a table inside a folder counts it on the folder's row, and Load sends `source.load`
/// with its query and its table's own name.
#[test]
fn a_table_checked_in_a_folder_loads_under_its_name() {
    let mut h = tree_app("en-US");
    tree_item(&h, "shop  (0 of 2 checked)").click();
    steps(&mut h, 3);
    h.get_by_label("Load shop.orders").click();
    steps(&mut h, 3);
    assert_eq!(
        tree_item(&h, "orders  (table)").accesskit_node().toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    tree_item(&h, "shop  (1 of 2 checked)");
    let m = h
        .state()
        .cmd
        .get_data
        .as_ref()
        .unwrap()
        .nav
        .as_ref()
        .unwrap()
        .items[1]
        .m
        .clone();
    click(&mut h, "Load");
    let p = last_sent(&h, "source.load").expect("Load runs source.load");
    assert_eq!(p["tables"], json!([{"name": "orders", "m": m}]), "{p}");
    assert_eq!(p["allow_connectors"], json!(["impala"]), "{p}");
}

/// The search finds a table inside a closed folder and opens that folder (BIcraft's choice;
/// Desktop's searches the open folders only); the folders without a match hide.
#[test]
fn the_search_finds_a_table_in_a_closed_folder() {
    let mut h = tree_app("en-US");
    type_into(&mut h, "Search", "events");
    assert!(has_tree_item(&h, "events  (table)"));
    assert_eq!(expanded(&h, "ops  (0 of 1 checked)"), Some(true));
    assert!(!has_tree_item(&h, "shop  (0 of 2 checked)"));
    assert!(!has_tree_item(&h, "orders  (table)"));
}

/// The keyboard walks the tree: Right opens a folder then enters it, Down moves to the next row,
/// Space checks a table, Left goes back to the folder then closes it; the focus moves with the
/// keys (one stop per row).
#[test]
fn the_keyboard_opens_folders_and_checks_tables() {
    let mut h = tree_app("en-US");
    let focused = |h: &Harness<'_, App>, label: &str| tree_item(h, label).accesskit_node().is_focused();
    tree_item(&h, "shop  (0 of 2 checked)").focus();
    steps(&mut h, 2);
    assert!(focused(&h, "shop  (0 of 2 checked)"));
    h.key_press(Key::ArrowRight);
    steps(&mut h, 2);
    assert_eq!(expanded(&h, "shop  (0 of 2 checked)"), Some(true));
    assert!(
        focused(&h, "shop  (0 of 2 checked)"),
        "Right opens without moving"
    );
    h.key_press(Key::ArrowRight);
    steps(&mut h, 2);
    assert!(focused(&h, "recent  (view)"));
    h.key_press(Key::ArrowDown);
    steps(&mut h, 2);
    assert!(focused(&h, "orders  (table)"));
    h.key_press(Key::Space);
    steps(&mut h, 2);
    assert!(
        h.state()
            .cmd
            .get_data
            .as_ref()
            .unwrap()
            .nav
            .as_ref()
            .unwrap()
            .checked
            .contains(&1)
    );
    assert!(focused(&h, "orders  (table)"));
    h.key_press(Key::ArrowLeft);
    steps(&mut h, 2);
    assert!(focused(&h, "shop  (1 of 2 checked)"));
    h.key_press(Key::ArrowLeft);
    steps(&mut h, 2);
    assert_eq!(expanded(&h, "shop  (1 of 2 checked)"), Some(false));
    h.key_press(Key::ArrowDown);
    steps(&mut h, 2);
    assert!(focused(&h, "ops  (0 of 1 checked)"));
}

/// The tree's rows in French.
#[test]
fn the_navigators_tree_speaks_french() {
    let mut h = tree_app("fr-FR");
    tree_item(&h, "shop  (0 sur 2 coché(s))").click();
    steps(&mut h, 3);
    tree_item(&h, "recent  (vue)");
    h.get_by_label("Charger shop.orders");
}

/// A flat list (`{[Schema=…,Item=…]}`, one `{[Name=…]}` step) stays flat; two or more `Name`
/// steps make a tree, their literals read back (quotes, escapes, dots kept whole).
#[test]
fn only_a_hierarchical_navigators_items_make_a_tree() {
    use crate::get_data::Item;
    use crate::nav_tree::tree_path;
    let item = |m: &str| Item {
        name: "x".into(),
        kind: "Table".into(),
        m: m.into(),
        hidden: false,
        error: None,
        warnings: Vec::new(),
        marks: None,
        view: None,
        open: None,
    };
    let flat = item(
        "let\n    Source = Sql.Database(\"h\", \"d\"),\n    t = Source{[Schema=\"dbo\",Item=\"t\"]}[Data]\nin\n    t",
    );
    let one = item(
        "let\n    Source = AzureDataExplorer.Contents(\"c\", \"d\"),\n    t = Source{[Name=\"t\"]}[Data]\nin\n    t",
    );
    // a Synapse database's table: the Name steps reach the database, its tables are listed flat
    let synapse = item(
        "let\n    Source = Synapse.Contents(){[Name=\"w\"]}[Data]{[Name=\"p\"]}[Data]{[Name=\"p\"]}[Data],\n    t = Source{[Schema=\"dbo\",Item=\"t\"]}[Data]\nin\n    t",
    );
    assert_eq!(tree_path(&flat), None);
    assert_eq!(tree_path(&one), None);
    assert_eq!(tree_path(&synapse), None);
    let deep = item(
        "let\n    Source = Snowflake.Databases(\"h\", \"w\"),\n    a = Source{[Name=\"SHOP\",Kind=\"Database\"]}[Data],\n    b = a{[Name = \"PUB#(#)\"\"LIC\"\"\",Kind=\"Schema\"]}[Data],\n    c = b{[Name=\"orders.2026#(tab)\",Kind=\"Table\"]}[Data]\nin\n    c",
    );
    assert_eq!(
        tree_path(&deep),
        Some(vec!["SHOP".into(), "PUB#\"LIC\"".into(), "orders.2026\t".into()])
    );
}

/// Picks `choice` in the list labelled `label`.
fn choose(h: &mut Harness<'_, App>, label: &str, choice: &str) {
    h.get_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some(label))
        .click();
    steps(h, 3);
    h.get_by_label(choice).scroll_to_me();
    steps(h, 3);
    h.get_by_label(choice).click();
    steps(h, 3);
}

#[test]
fn a_file_of_another_country_says_so_and_is_read_in_the_culture_picked() {
    let dir = crate::tempdir::TempDir::new("ui-get-data-country");
    let file = dir.join("umsatz.csv");
    std::fs::write(&file, b"Stadt;Tag\nK\xf6ln;05.01.2026\nUlm;06.02.2026\n").unwrap();
    for (lang, get, source, path, back, connect, culture, said) in [
        (
            "en",
            "Get data",
            "Text/CSV",
            "File path",
            "Back",
            "Connect",
            "Culture",
            "is read as 2026-05-01. It may be 2026-01-05",
        ),
        (
            "fr",
            "Obtenir des données",
            "Texte/CSV",
            "Chemin du fichier",
            "Retour",
            "Se connecter",
            "Culture",
            "est lu 2026-05-01. Ce peut être 2026-01-05",
        ),
    ] {
        let mut h = app(lang);
        click(&mut h, get);
        click(&mut h, source);
        type_into(&mut h, path, &file.display().to_string());
        click(&mut h, connect);
        let previewed = |a: &App| {
            let nav = a.cmd.get_data.as_ref().and_then(|d| d.nav.as_ref());
            nav.is_some_and(|n| n.preview.is_some())
        };
        until(&mut h, "the preview", previewed);
        assert!(h.query_by_label_contains(said).is_some(), "{lang}");
        click(&mut h, back);
        choose(&mut h, culture, "de-DE");
        click(&mut h, connect);
        until(&mut h, "the second preview", previewed);
        assert_eq!(last_sent(&h, "source.navigate").unwrap()["culture"], "de-DE");
        assert!(h.query_by_label_contains(said).is_none(), "{lang}");
    }
}

/// Marks for a missing value: told above the preview, and made blank by one button, which takes them back.
#[test]
fn marks_for_a_missing_value_are_made_blank_in_one_click() {
    let dir = crate::tempdir::TempDir::new("ui-get-data-marks");
    let file = dir.join("rain.csv");
    std::fs::write(&file, "town,rain\nLyon,NA\nNice,3.5\n").unwrap();
    for (lang, get, source, path, connect, blank, keep, said) in [
        (
            "en",
            "Get data",
            "Text/CSV",
            "File path",
            "Connect",
            "Make the marks blank",
            "Keep the marks as text",
            "NA seems to stand for a missing value",
        ),
        (
            "fr",
            "Obtenir des données",
            "Texte/CSV",
            "Chemin du fichier",
            "Se connecter",
            "Vider les marques",
            "Garder les marques en texte",
            "NA semble marquer une valeur manquante",
        ),
    ] {
        let mut h = app(lang);
        click(&mut h, get);
        click(&mut h, source);
        type_into(&mut h, path, &file.display().to_string());
        click(&mut h, connect);
        // the type and the first value of `rain` in the preview shown
        let shown = |a: &App| {
            let nav = a.cmd.get_data.as_ref()?.nav.as_ref()?;
            let p = nav.preview.as_ref()?.as_ref().ok()?;
            Some((p.columns.get(1)?.1.clone(), p.rows.first()?.get(1)?.clone()))
        };
        let kept = |a: &App| shown(a) == Some(("string".into(), json!("NA")));
        until(&mut h, "the marks", kept);
        assert!(h.query_by_label_contains(said).is_some(), "{lang}");
        click(&mut h, blank);
        until(&mut h, "the numbers", |a: &App| {
            shown(a) == Some(("double".into(), Value::Null))
        });
        assert!(h.query_by_label_contains(said).is_none(), "{lang}");
        click(&mut h, keep);
        until(&mut h, "the marks again", kept);
        h.get_by_label(blank);
    }
}
