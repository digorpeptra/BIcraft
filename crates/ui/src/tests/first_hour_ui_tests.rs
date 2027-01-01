//! The first hour of a new user (G618), on engine sessions over files: what the walk through a whole
//! report stumbled on, each held by the step that no longer does.

use std::path::Path;
use std::sync::Arc;

use bicraft_engine::Session;
use egui::{Event, Key};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell_for, steps};
use super::get_data_ui_tests::last_sent;
use super::harness;
use crate::App;
use crate::app::Then;
use crate::get_data::Source;
use crate::shell::Caps;
use crate::source::Origin;
use crate::tempdir::TempDir;

/// The app on the project `pbip` as after a restart; its sessions are made ready by `ready`.
fn opened(pbip: &Path, ready: impl Fn(&mut Session) + 'static) -> Harness<'static, App> {
    let shell = engine_shell_for(Caps::DESKTOP, move |o| {
        let mut s = Session::new();
        ready(&mut s);
        if let Origin::Local { path, .. } = o {
            s.execute("file.open", &json!({"path": path})).unwrap();
        }
        s
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    let dir = pbip.parent().unwrap().to_path_buf();
    app.shell.pick_folder = Some(Box::new(move |_, slot| {
        *slot.borrow_mut() = Some(Some(dir.clone()));
    }));
    app.open_path(pbip);
    let mut h = harness(app, (1400.0, 1000.0));
    steps(&mut h, 10);
    h
}

/// `Shop.pbip` in `dir`, saved by a session that ran `commands`.
fn project(dir: &TempDir, commands: &[(&str, Value)]) -> std::path::PathBuf {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    for (id, p) in commands {
        s.execute(id, p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let pbip = dir.join("Shop.pbip");
    s.execute("file.save_as", &json!({"path": pbip})).unwrap();
    pbip
}

/// The load of `dir/orders.csv` into the table `orders`.
fn orders(dir: &TempDir) -> (&'static str, Value) {
    let csv = dir.join("orders.csv");
    std::fs::write(&csv, "Product,Amount\nMug,20\nLamp,30\n").unwrap();
    let mut s = Session::new();
    let nav = s.execute("source.navigate", &json!({"path": csv})).unwrap();
    let load =
        json!({"tables": [{"name": "orders", "m": nav["items"][0]["m"]}], "data_root": nav["data_root"]});
    ("source.load", load)
}

fn typed(h: &mut Harness<'_, App>, text: &str) {
    h.event(Event::Text(text.into()));
    steps(h, 2);
}

#[test]
fn the_name_of_a_new_report_is_typed_at_once() {
    let app = App::new("en-US", engine_shell_for(Caps::DESKTOP, |_| Session::new())).with_sync_render();
    let mut h = harness(app, (1400.0, 1000.0));
    steps(&mut h, 3);
    h.get_by_label("Blank report").click();
    steps(&mut h, 4);
    typed(&mut h, "Shop");
    let name = h.state().backstage.as_ref().and_then(|b| b.new_name.clone());
    assert_eq!(name.as_deref(), Some("Shop"));
}

/// A new report speaks the interface's language: its page's name, and how its model writes numbers.
#[test]
fn a_new_report_is_in_the_language_of_the_window() {
    let p = |tag| crate::actions::project_new("d", "n", tag).params;
    assert_eq!(p("de")["page"], "Seite 1");
    assert_eq!(p("de-AT")["culture"], "de-AT");
    assert_eq!(
        (&p("en-US")["page"], &p("en-US")["culture"]),
        (&json!("Page 1"), &json!("en-US"))
    );
}

/// A file picked is read without another click, and Load reads its rows into the project: opened
/// again, the report has them.
#[test]
fn a_file_picked_is_read_and_its_rows_stay_with_the_project() {
    let dir = TempDir::new("ui-first-hour-load");
    let (_, load) = orders(&dir);
    assert!(load["data_root"].is_string());
    let csv = dir.join("orders.csv");
    let pbip = project(&dir, &[("report.new", json!({}))]);
    let mut h = opened(&pbip, |_| ());
    h.state_mut().shell.pick_data = Some(Box::new(move |_, _, _, slot| {
        *slot.borrow_mut() = Some(Some(csv.clone()));
    }));
    crate::get_data::open(h.state_mut());
    h.state_mut().cmd.get_data.as_mut().unwrap().source = Source::Csv;
    steps(&mut h, 2);
    h.get_by_label("Browse…").click();
    steps(&mut h, 6);
    let d = h.state().cmd.get_data.as_ref().unwrap();
    assert!(d.nav.is_some(), "{:?}", d.problem);
    h.get_by_label("Load").click();
    steps(&mut h, 10);
    assert_eq!(h.state().status, "2 rows loaded", "{:?}", h.state().cmd.result);
    assert_eq!(
        last_sent(&h, "model.refresh").unwrap()["tables"],
        json!(["orders"])
    );
    assert!(h.state().cmd.result.is_none(), "no window to close");
    crate::ribbon::invoke(h.state_mut(), "file.save", json!({}));
    steps(&mut h, 6);
    let mut s = Session::new();
    s.execute("file.open", &json!({"path": pbip})).unwrap();
    let q = json!({"query": "EVALUATE orders"});
    let v = s.execute("dax.evaluate", &q).unwrap();
    assert_eq!(v["results"][0]["rows"].as_array().map(Vec::len), Some(2), "{v}");
}

#[test]
fn a_click_on_a_database_goes_on_to_its_first_box() {
    let dir = TempDir::new("ui-first-hour-focus");
    let pbip = project(&dir, &[]);
    let mut h = opened(&pbip, |_| ());
    crate::get_data::open(h.state_mut());
    steps(&mut h, 3);
    let at = h.get_by_label("PostgreSQL database").rect().center();
    super::click(&mut h, at);
    steps(&mut h, 3);
    typed(&mut h, "db.example");
    assert_eq!(h.state().cmd.get_data.as_ref().unwrap().sql.server, "db.example");
}

/// The report opened again: the Power Query editor asks for the folder of the file, then shows its
/// rows; a query changed there is read again by Close & Apply.
#[test]
fn the_query_editor_asks_for_the_files_and_close_reads_what_changed() {
    let dir = TempDir::new("ui-first-hour-query");
    let load = orders(&dir);
    let pbip = project(&dir, &[load]);
    let mut h = opened(&pbip, |_| ());
    crate::pq_editor::open(h.state_mut(), Vec::new(), None);
    steps(&mut h, 12);
    let rows = |h: &Harness<'_, App>| match h.state().cmd.pq.as_ref().unwrap().preview.as_ref() {
        Some(Ok(p)) => p.rows.len(),
        _ => 0,
    };
    assert_eq!(rows(&h), 0);
    h.get_by_label("Allow").click();
    steps(&mut h, 12);
    assert_eq!(rows(&h), 2);
    // the steps of a file, none of which a source could do, say nothing of it
    let e = h.state().cmd.pq.as_ref().unwrap();
    assert!(
        matches!(&e.queries[0].folding, Some(Ok(f)) if !f.is_empty()),
        "{:?}",
        e.queries[0].folding
    );
    assert!(h.query_all_by_label("Not folded").next().is_none());
    // Refresh does not ask for the same folder again
    crate::ribbon::invoke(h.state_mut(), "model.refresh", json!({}));
    steps(&mut h, 8);
    assert!(h.state().cmd.file_access.is_none());
    assert!(h.state().cmd.result.is_none() && h.state().cmd.told.is_some());
    let e = h.state_mut().cmd.pq.as_mut().unwrap();
    e.queries[0].draft = e.queries[0].draft.replace("Int64.Type", "type text");
    crate::pq_editor::close_and_apply(h.state_mut());
    steps(&mut h, 12);
    assert!(h.state().cmd.pq.is_none());
    assert_eq!(
        last_sent(&h, "model.refresh").unwrap()["tables"],
        json!(["orders"])
    );
    assert_eq!(h.state().status, "2 rows loaded", "{:?}", h.state().cmd.result);
}

#[test]
fn a_table_whose_rows_were_not_read_offers_to_load_them() {
    let dir = TempDir::new("ui-first-hour-table");
    let load = orders(&dir);
    let pbip = project(&dir, &[load]);
    let mut h = opened(&pbip, |_| ());
    crate::data_view::open_table(h.state_mut(), "orders");
    steps(&mut h, 12);
    assert!(h.query_by_label_contains("data_root").is_none());
    h.get_by_label("Load data").click();
    steps(&mut h, 6);
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 12);
    assert_eq!(h.state().cmd.data.rows(), Some(2));
}

/// A database's report opened again: Refresh asks for the user name and the password it lacks, and
/// goes on once they are given.
#[test]
fn a_refresh_without_a_sign_in_asks_for_it_and_goes_on() {
    use bicraft_postgres::fake::{self, Reply, Script};
    use bicraft_postgres::types::oid;
    let answer = |q: &str| {
        if q == bicraft_postgres::sql::OBJECTS {
            let cols = [
                ("nspname", oid::NAME),
                ("relname", oid::NAME),
                ("relkind", oid::TEXT),
            ];
            return Reply::rows(&cols, &[&[Some("public"), Some("stores"), Some("r")]]);
        }
        Reply::rows(
            &[("id", oid::INT4), ("city", oid::TEXT)],
            &[&[Some("1"), Some("Lyon")]],
        )
    };
    let srv = fake::start(Script::new("reader", "s3cret", Arc::new(answer))).unwrap();
    let trusted = |s: &mut Session| {
        s.pg_settings = Some(bicraft_postgres::Settings {
            extra_roots: bicraft_postgres::tls::pem_certificates(fake::CA_PEM).unwrap(),
            ..Default::default()
        });
    };
    let dir = TempDir::new("ui-first-hour-sign-in");
    let m = format!(
        "let Source = PostgreSQL.Database(\"{}\", \"shop\"), \
         T = Source{{[Schema=\"public\",Item=\"stores\"]}}[Data] in T",
        srv.server()
    );
    let mut s = Session::new();
    trusted(&mut s);
    let pbip = dir.join("Shop.pbip");
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "source.credentials",
            json!({"kind": "postgresql", "server": srv.server(), "user": "reader", "password": "s3cret"}),
        ),
        (
            "source.load",
            json!({"tables": [{"name": "stores", "m": m}], "allow_connectors": ["postgresql"]}),
        ),
        ("file.save_as", json!({"path": pbip})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    let mut h = opened(&pbip, trusted);
    crate::ribbon::invoke(h.state_mut(), "model.refresh", json!({}));
    steps(&mut h, 8);
    h.get_by_label("Allow and refresh").click();
    steps(&mut h, 10);
    let d = h.state().cmd.source_settings.as_ref().expect("the sign-in");
    assert!(d.edit.is_some());
    typed(&mut h, "reader");
    h.key_press(Key::Tab);
    steps(&mut h, 2);
    typed(&mut h, "s3cret");
    h.key_press(Key::Enter);
    steps(&mut h, 14);
    assert!(h.state().cmd.source_settings.is_none());
    assert!(h.state().cmd.result.is_none(), "no window to close");
    let (_, v) = h.state().cmd.told.clone().expect("the refresh went on");
    assert_eq!(v["tables"][0]["rows"], 1);
    // and Close & Apply reads a changed query from the database again
    crate::pq_editor::open(h.state_mut(), Vec::new(), None);
    steps(&mut h, 12);
    let e = h.state_mut().cmd.pq.as_mut().unwrap();
    e.queries[0].draft = e.queries[0]
        .draft
        .replace("\"shop\")", "\"shop\", [CommandTimeout = #duration(0, 0, 5, 0)])");
    crate::pq_editor::close_and_apply(h.state_mut());
    steps(&mut h, 14);
    let problem = h.state().cmd.pq.as_ref().and_then(|e| e.problem.clone());
    assert_eq!(problem, None);
    assert_eq!(h.state().status, "1 row loaded", "{:?}", h.state().cmd.result);
}

/// `Sales = …` typed after the `Measure = ` proposed names the measure Sales.
#[test]
fn a_new_measure_takes_the_name_typed_after_the_one_proposed() {
    let dir = TempDir::new("ui-first-hour-measure");
    let load = orders(&dir);
    let pbip = project(&dir, &[load]);
    let mut h = opened(&pbip, |_| ());
    crate::formula::new_measure(h.state_mut(), Some("orders".into()));
    steps(&mut h, 3);
    typed(&mut h, "Sales =");
    typed(&mut h, " SUM(orders[Amount])");
    assert_eq!(h.state().formula.text, "Sales = SUM(orders[Amount])");
    h.key_press(Key::Enter);
    steps(&mut h, 6);
    assert_eq!(last_sent(&h, "measure.add").unwrap()["name"], "Sales");
    // a formula stays one: comparisons, variables, functions
    crate::formula::new_measure(h.state_mut(), Some("orders".into()));
    steps(&mut h, 3);
    typed(&mut h, "VAR a = 1 RETURN a = 1");
    assert_eq!(h.state().formula.text, "Measure = VAR a = 1 RETURN a = 1");
}

/// A visual's title is found by its name from the tab that does not hold it.
#[test]
fn the_format_search_finds_the_title_from_the_visual_tab() {
    let dir = TempDir::new("ui-first-hour-format");
    let fields = json!([{"role": "Category", "field": "orders[Product]"}, {"role": "Y", "field": "Sum(orders[Amount])"}]);
    let pbip = project(
        &dir,
        &[
            orders(&dir),
            ("report.new", json!({})),
            (
                "visual.add",
                json!({"page": "Page 1", "visual_type": "clusteredColumnChart", "x": 20, "y": 20, "width": 400,
                       "height": 300, "fields": fields}),
            ),
        ],
    );
    let mut h = opened(&pbip, |_| ());
    let page = &h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0];
    let name = |v: &Value| v["name"].as_str().unwrap().to_string();
    let (page, visual) = (name(page), name(&page["visuals"][0]));
    crate::canvas::select(h.state_mut(), &page, &[visual]);
    h.state_mut().panes.format.tab = crate::format_pane::Tab::Format;
    h.state_mut().panes.format.search = "title".into();
    steps(&mut h, 4);
    let title = h.get_by_label("Title Text").rect();
    let legend = h.get_by_label("Legend Title text").rect();
    assert!(title.min.y < legend.min.y, "the card of that name comes first");
    // its empty box shows the title the chart writes by itself
    let drawn = super::viewer_ui_tests::drawn(&h);
    assert!(drawn.contains("Sum of Amount by Product"), "{drawn:?}");
}

/// Products filters the orders, Targets nothing: a many-to-many between them filters the targets,
/// and the window says which way.
#[test]
fn a_many_to_many_filters_the_table_that_filters_nothing() {
    let csv = |name: &str, text: &str| ("table.import", json!({"name": name, "csv": text}));
    let dir = TempDir::new("ui-first-hour-many");
    let pbip = project(
        &dir,
        &[
            csv("Orders", "Product,Amount\n1,20\n2,30\n1,5\n"),
            csv("Products", "Product,Category\n1,Toys\n2,Toys\n"),
            csv("Targets", "Category,Year\nToys,2024\nToys,2025\n"),
            (
                "relationship.add",
                json!({"from": "Orders[Product]", "to": "Products[Product]"}),
            ),
        ],
    );
    let mut h = opened(&pbip, |_| ());
    let end = |t: &str| (t.to_string(), "Category".to_string());
    crate::relationships_dialog::open_new(h.state_mut(), [end("Products"), end("Targets")]);
    steps(&mut h, 8);
    h.get_by_label("OK").click();
    steps(&mut h, 6);
    let p = last_sent(&h, "relationship.add").unwrap();
    assert_eq!(
        (&p["from"], &p["to"]),
        (&json!("Targets[Category]"), &json!("Products[Category]"))
    );
    let rels = &h.state().loaded.as_ref().unwrap().snap["model"]["relationships"];
    assert_eq!(rels.as_array().map(Vec::len), Some(2));
}

/// A relationship drawn moves the cards: the whole diagram stays in the window, unless its reader
/// moved it.
#[test]
fn the_diagram_stays_in_the_window_when_a_relationship_moves_its_cards() {
    let csv = |name: &str| {
        (
            "table.import",
            json!({"name": name, "csv": "Key,A,B,C\n1,2,3,4\n2,3,4,5\n"}),
        )
    };
    let dir = TempDir::new("ui-first-hour-diagram");
    let pbip = project(&dir, &[csv("One"), csv("Two"), csv("Three"), csv("Four")]);
    let mut h = opened(&pbip, |_| ());
    h.set_size(egui::vec2(1000.0, 800.0));
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 6);
    let run = |h: &mut Harness<'_, App>, from: &str, to: &str| {
        h.state_mut().model_view.run = Some(("relationship.add", json!({"from": from, "to": to})));
        steps(h, 8);
    };
    run(&mut h, "One[Key]", "Two[Key]");
    let m = &h.state().model_view;
    let d = m.diagram().unwrap();
    for c in &d.cards {
        assert!(
            m.canvas.contains(m.screen_pos(c.rect.min)) && m.canvas.contains(m.screen_pos(c.rect.max)),
            "{} is out of the window",
            c.name
        );
    }
    let at = m.canvas.center();
    h.state_mut().model_view.zoom_about(at, 1.5);
    steps(&mut h, 2);
    let zoom = |h: &Harness<'_, App>| h.state().model_view.zoom;
    let mine = zoom(&h);
    run(&mut h, "One[A]", "Three[A]");
    assert_eq!(zoom(&h), mine);
}

/// Get data finds a source by any word of its name or of what it says of itself, and Enter goes on to its first
/// box (gap G468).
#[test]
fn a_source_is_found_by_its_words() {
    let dir = TempDir::new("ui-first-hour-search");
    let pbip = project(&dir, &[]);
    let mut h = opened(&pbip, |_| ());
    crate::get_data::open(h.state_mut());
    steps(&mut h, 3);
    let search = "Search sources";
    h.get_by_label(search).focus();
    steps(&mut h, 2);
    typed(&mut h, "zzz");
    steps(&mut h, 2);
    h.get_by_label("No source found");
    h.state_mut().cmd.get_data.as_mut().unwrap().search.clear();
    steps(&mut h, 2);
    typed(&mut h, "postgresql database");
    steps(&mut h, 2);
    assert!(h.query_by_label("MySQL database").is_none());
    h.key_press(egui::Key::Enter);
    steps(&mut h, 4);
    let d = h.state().cmd.get_data.as_ref().unwrap();
    assert_eq!(d.source, Source::Postgres);
    typed(&mut h, "db.example");
    assert_eq!(h.state().cmd.get_data.as_ref().unwrap().sql.server, "db.example");
}

/// Get data opens on the source read last, and a workbook given to it is still read as a workbook.
#[test]
fn get_data_opens_on_the_source_read_last() {
    let dir = TempDir::new("ui-first-hour-last");
    orders(&dir);
    let pbip = project(&dir, &[]);
    let mut h = opened(&pbip, |_| ());
    crate::get_data::open(h.state_mut());
    let d = h.state_mut().cmd.get_data.as_mut().unwrap();
    assert_eq!(d.source, Source::Excel);
    d.path = dir.join("orders.csv").display().to_string();
    crate::get_data::connect(h.state_mut());
    steps(&mut h, 6);
    let kept = h.state().prefs.data_source.clone();
    assert_eq!(
        crate::prefs::Prefs::from_json(&h.state().prefs.to_json()).data_source,
        kept
    );
    // (as the ribbon's button opens it)
    h.state_mut().cmd.get_data = None;
    crate::ribbon::invoke(h.state_mut(), "source.navigate", json!({}));
    let d = h.state_mut().cmd.get_data.as_mut().unwrap();
    assert_eq!(d.source, Source::Csv);
    d.path = dir.join("other.xlsx").display().to_string();
    crate::get_data::connect(h.state_mut());
    assert_eq!(h.state().cmd.get_data.as_ref().unwrap().source, Source::Excel);
}

/// The properties of a measure open with its own values: what is left as it is is not sent, and an emptied box
/// clears its property (gap G468).
#[test]
fn a_properties_form_shows_what_the_object_holds() {
    let dir = TempDir::new("ui-first-hour-properties");
    let sales = "#table(type table [Amount = number], {{1}})";
    let pbip = project(
        &dir,
        &[
            ("table.import", json!({"name": "Sales", "m": sales})),
            (
                "measure.add",
                json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])",
                       "format_string": "0.00", "description": "All of it"}),
            ),
            (
                "measure.add",
                json!({"table": "Sales", "name": "Rows", "expression": "COUNTROWS(Sales)"}),
            ),
        ],
    );
    let mut h = opened(&pbip, |_| ());
    crate::form::open(
        h.state_mut(),
        "measure.set",
        json!({"name": "Total", "table": "Sales"}),
    );
    steps(&mut h, 3);
    let shown = |h: &Harness<'_, App>, name: &str| {
        let form = h.state().form.as_ref().unwrap();
        form.input(name).unwrap().text.clone()
    };
    assert_eq!(shown(&h, "expression"), "SUM(Sales[Amount])");
    assert_eq!(shown(&h, "format_string"), "0.00");
    let form = h.state_mut().form.as_mut().unwrap();
    form.input_mut("description").unwrap().text.clear();
    form.input_mut("display_folder").unwrap().text = "Figures".into();
    crate::form::run(h.state_mut());
    steps(&mut h, 6);
    let sent = last_sent(&h, "measure.set").unwrap();
    assert_eq!(sent["description"], Value::Null);
    assert_eq!(sent["display_folder"], "Figures");
    assert!(
        sent.get("expression").is_none() && sent.get("format_string").is_none(),
        "{sent}"
    );
    let r = h.state().form.as_ref().unwrap().result.clone().unwrap();
    assert!(r.is_ok(), "{r:?}");
    // another measure picked shows its own values
    h.state_mut()
        .form
        .as_mut()
        .unwrap()
        .input_mut("name")
        .unwrap()
        .text = "Rows".into();
    steps(&mut h, 2);
    assert_eq!(shown(&h, "expression"), "COUNTROWS(Sales)");
    assert_eq!(shown(&h, "display_folder"), "");
}

/// The type of a column that the step shown already types can be replaced there: a second step would convert values
/// the first one has converted (gap G618).
#[test]
fn a_type_changed_twice_can_replace_the_first() {
    let dir = TempDir::new("ui-first-hour-type");
    let load = orders(&dir);
    let pbip = project(&dir, &[load]);
    let run = |answer: &str| {
        let mut h = opened(&pbip, |_| ());
        crate::pq_editor::open(h.state_mut(), Vec::new(), None);
        steps(&mut h, 12);
        h.get_by_label("Allow").click();
        steps(&mut h, 12);
        let text = json!({"kind": "change_type", "columns": [{"column": "Amount", "type": "text"}]});
        crate::pq_editor::transform(h.state_mut(), text);
        steps(&mut h, 3);
        h.get_by_label(answer).click();
        steps(&mut h, 12);
        let e = h.state().cmd.pq.as_ref().unwrap();
        assert!(e.confirm.is_none(), "answered");
        e.queries[e.selected.unwrap()].draft.clone()
    };
    let types = |m: &str| m.matches("Table.TransformColumnTypes").count();
    let replaced = run("Replace the type");
    assert_eq!(types(&replaced), 1, "{replaced}");
    assert!(replaced.contains("{\"Amount\", type text}"), "{replaced}");
    assert_eq!(types(&run("Add a step")), 2);
}

/// Every control of the picker has its role and its name, and the arrows move it (gap G1119).
#[test]
fn a_colour_is_changed_from_the_keyboard() {
    let color = std::rc::Rc::new(std::cell::Cell::new(egui::Color32::from_rgb(200, 40, 40)));
    let (seen, mut checked) = (std::rc::Rc::clone(&color), false);
    let mut h = Harness::builder().with_size((400.0, 500.0)).build_ui(move |ui| {
        if !std::mem::replace(&mut checked, true) {
            ui.ctx().add_plugin(super::named::Named::default());
        }
        let mut c = color.get();
        crate::colour_picker::button(ui, &mut c, "Fill", crate::i18n::Lang::En);
        color.set(c);
    });
    h.get_by_label("Fill").click();
    h.run();
    for name in ["Saturation and brightness", "Hue", "Red", "Green", "Blue"] {
        assert!(
            h.query_by_label(name).is_some() || h.query_all_by_label(name).count() > 0,
            "{name}"
        );
    }
    let before = seen.get();
    h.get_by_label("Hue").focus();
    h.run();
    h.key_press(Key::ArrowRight);
    h.key_press(Key::ArrowRight);
    h.run();
    assert_ne!(seen.get(), before);
}

/// A message of the status bar goes with the next action once it could be read, and by itself after a while (G618).
#[test]
fn a_message_does_not_stay_for_ever() {
    let app = App::new("en-US", engine_shell_for(Caps::DESKTOP, |_| Session::new())).with_sync_render();
    let mut h = harness(app, (1400.0, 1000.0));
    let wait = |h: &mut Harness<'_, App>, secs: f64| {
        let end = h.ctx.input(|i| i.time) + secs;
        while h.ctx.input(|i| i.time) < end {
            h.step();
        }
    };
    let say = |h: &mut Harness<'_, App>| {
        h.state_mut().status = "Diagnostics copied".into();
        h.step();
    };
    say(&mut h);
    h.key_press(Key::ArrowDown);
    wait(&mut h, 2.0);
    assert_eq!(
        h.state().status,
        "Diagnostics copied",
        "not before it could be read"
    );
    wait(&mut h, 8.0);
    assert_eq!(h.state().status, "Diagnostics copied", "nothing was done since");
    h.key_press(Key::ArrowDown);
    steps(&mut h, 2);
    assert_eq!(h.state().status, "");
    say(&mut h);
    wait(&mut h, 40.0);
    assert_eq!(h.state().status, "");
}

/// In the browser too, the rows follow the load at once (G618).
#[test]
fn the_browser_reads_the_rows_of_a_table_just_loaded() {
    let dir = TempDir::new("ui-first-hour-browser");
    let (_, load) = orders(&dir);
    let pbip = project(&dir, &[("report.new", json!({}))]);
    let shell = engine_shell_for(Caps::BROWSER, move |_| {
        let mut s = Session::new();
        s.execute("file.open", &json!({"path": pbip})).unwrap();
        s
    });
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_server(crate::source::Server {
        url: String::new(),
        workspace: "ws1".into(),
        token: String::new(),
    });
    let mut h = harness(app, (1400.0, 1000.0));
    steps(&mut h, 8);
    assert!(!h.state().local_session());
    let call = crate::actions::Call {
        id: "source.load",
        params: load.clone(),
    };
    h.state_mut().run(call, Then::Nothing);
    steps(&mut h, 6);
    assert!(crate::data_load::read(
        h.state_mut(),
        vec!["orders".into()],
        &load,
        String::new()
    ));
    steps(&mut h, 8);
    assert_eq!(h.state().status, "2 rows loaded", "{:?}", h.state().cmd.result);
}

/// The two numbers of a table of the model are said in words (G1345).
#[test]
fn the_numbers_of_a_table_of_the_model_are_named() {
    let dir = TempDir::new("ui-first-hour-counts");
    let load = orders(&dir);
    let pbip = project(&dir, &[load, ("report.new", json!({}))]);
    let mut h = opened(&pbip, |_| ());
    h.state_mut().show_tab(crate::app::Tab::Model);
    steps(&mut h, 5);
    assert!(h.query_all_by_label("2 columns, 0 measures").next().is_some());
}

/// A name typed without a type in the Save dialog, which starts in the report's folder, takes the one proposed, and the file saved is the first of Recent.
#[test]
fn a_file_saved_as_has_the_type_shown_and_is_recent() {
    let dir = TempDir::new("ui-first-hour-save-as");
    let load = orders(&dir);
    let pbip = project(&dir, &[load, ("report.new", json!({}))]);
    let mut h = opened(&pbip, |_| ());
    let typed = dir.join("Second");
    let starts_in = std::rc::Rc::new(std::cell::RefCell::new(None));
    let asked = starts_in.clone();
    h.state_mut().shell.pick_save = Some(Box::new(move |_, _, _, folder, _, slot| {
        *asked.borrow_mut() = folder.map(Path::to_path_buf);
        *slot.borrow_mut() = Some(Some(typed.clone()));
    }));
    let key = egui::Id::unique("test.save");
    let picked = h
        .state()
        .pick_save_at(key, true, "Save as", "Shop.pbix", &["pbix"]);
    let picked = picked.expect("the file chosen");
    assert_eq!(picked, dir.join("Second.pbix"));
    assert_eq!(starts_in.borrow().as_deref(), pbip.parent());
    let mut call = crate::actions::file_save_as(&picked.to_string_lossy());
    call.params["data_root"] = json!(dir.path());
    h.state_mut().run(call, Then::Nothing);
    steps(&mut h, 10);
    assert!(picked.exists(), "{:?}", h.state().error);
    let first = h.state().prefs.recent[0].path.clone();
    assert_eq!(Path::new(&first), picked);
}

/// A refresh that asks for permission has not failed (it was said to, behind its own question).
#[test]
fn a_refresh_that_asks_is_not_said_to_have_failed() {
    let dir = TempDir::new("ui-first-hour-asks");
    let load = orders(&dir);
    let pbip = project(&dir, &[load, ("report.new", json!({}))]);
    let mut h = opened(&pbip, |_| ());
    crate::ribbon::invoke(h.state_mut(), "model.refresh", json!({}));
    steps(&mut h, 6);
    assert!(h.state().cmd.file_access.is_some());
    let loaded = h.state_mut().loaded.as_mut().unwrap();
    Arc::make_mut(&mut loaded.snap)["last_command"] =
        json!({"id": "model.refresh", "ok": false, "error": "x", "at_ms": u64::MAX});
    steps(&mut h, 2);
    assert!(h.query_by_label_contains("Failed").is_none());
    // the question left without an answer: now it did
    h.state_mut().cmd.file_access = None;
    steps(&mut h, 2);
    assert!(h.query_by_label_contains("Failed").is_some());
}
