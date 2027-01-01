//! The Power Query editor's Transform and Add column tabs and Home's Keep rows and Remove rows
//! menus (`pq_tabs.rs`, docs/gaps.md G67), through the accessibility tree on an engine session:
//! each item runs `query.apply_step` with its kind, the forms ask the step's values, and the
//! preview shows the evaluated step. A date column's filter menu writes `#date` literals.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::pq_editor::{EditorTab, FilterMenu, Form};
use crate::registry::Tab as RTab;
use crate::shell::Caps;

const SALES: &str = "let\n    Source = #table(type table [Product = text, Qty = Int64.Type, City = text, Day = date], {{\"Bike\", 2, \"Paris\", #date(2024, 1, 31)}, {\"Car\", 1, \"Lyon\", #date(2024, 2, 1)}, {\"Pen\", 9, \"Paris\", #date(2024, 2, 1)}}),\n    Kept = Table.SelectRows(Source, each [Qty] > 0)\nin\n    Kept";

fn session() -> Session {
    session_of(SALES)
}

pub(super) fn session_of(m: &str) -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.import", json!({"name": "Sales", "m": m})),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

pub(super) fn opened(lang: &str) -> Harness<'static, App> {
    opened_with(lang, session)
}

pub(super) fn opened_with(
    lang: &str,
    make: impl Fn() -> Session + Send + Sync + 'static,
) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1500.0, 950.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() && h.state().loaded.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h.state_mut().ribbon_tab = RTab::Home;
    steps(&mut h, 3);
    click(
        &mut h,
        if lang == "fr-FR" {
            "Transformer les données"
        } else {
            "Transform data"
        },
    );
    until(&mut h, "the steps", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.step.is_some())
    });
    h
}

pub(super) fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    steps(h, 3);
}

/// The last node labelled `label` (an editor tab or column header shares a main window label).
pub(super) fn last(h: &mut Harness<'_, App>, label: &str) {
    h.get_all_by_label(label).last().expect(label).click();
    steps(h, 3);
}

pub(super) fn type_into(h: &mut Harness<'_, App>, label: &str, text: &str) {
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
        .click();
    steps(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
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

pub(super) fn until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..400 {
        if done(h.state()) {
            steps(h, 2);
            return;
        }
        h.step();
    }
    panic!("never: {what}");
}

pub(super) fn editor(h: &Harness<'_, App>) -> crate::pq_editor::Editor {
    h.state().cmd.pq.clone().expect("the editor is open")
}

/// The preview once read: (columns, rows).
pub(super) fn preview(h: &mut Harness<'_, App>) -> (Vec<String>, Vec<Vec<Value>>) {
    until(h, "the preview", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| !e.busy && matches!(e.preview, Some(Ok(_))))
    });
    match &editor(h).preview {
        Some(Ok(p)) => (p.columns.iter().map(|c| c.0.clone()).collect(), p.rows.clone()),
        other => panic!("{other:?}"),
    }
}

pub(super) fn last_step(h: &Harness<'_, App>) -> String {
    editor(h).step.unwrap_or_default()
}

/// The editor ribbon's Format menu (in the band of its Transpose button).
fn ribbon_format<'a>(h: &'a Harness<'_, App>) -> egui_kittest::Node<'a> {
    let band = h.get_by_label("Transpose").rect();
    h.get_all_by_label("Format")
        .find(|n| {
            let r = n.rect();
            r.min.y >= band.min.y - 1.0 && r.max.y <= band.min.y + crate::widgets::RIBBON_H
        })
        .expect("the ribbon's Format")
}

#[test]
fn home_remove_rows_asks_how_many_and_keep_rows_keeps_a_range() {
    let mut h = opened("en-US");
    preview(&mut h);
    click(&mut h, "Remove rows");
    click(&mut h, "Remove top rows");
    assert!(matches!(editor(&h).form, Some(Form::Params { .. })));
    type_into(&mut h, "Number of rows", "2");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").expect("OK runs query.apply_step");
    assert_eq!(p["step"], json!({"kind": "remove_top_rows", "count": 2}));
    let (_, rows) = preview(&mut h);
    assert_eq!(rows.len(), 1);
    assert_eq!(last_step(&h), "Removed Top Rows");
    click(&mut h, "Kept");
    preview(&mut h);
    click(&mut h, "Keep rows");
    click(&mut h, "Keep range of rows");
    type_into(&mut h, "First row", "2");
    type_into(&mut h, "Number of rows", "1");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(p["step"], json!({"kind": "keep_range", "first": 2, "count": 1}));
    assert_eq!(p["after"], "Kept");
    let (_, rows) = preview(&mut h);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0][0], json!("Car"));
    // a word that is not a number is refused in the window
    click(&mut h, "Remove rows");
    click(&mut h, "Remove bottom rows");
    type_into(&mut h, "Number of rows", "many");
    let before = h.state().sent.len();
    click(&mut h, "OK");
    assert_eq!(h.state().sent.len(), before);
    assert!(editor(&h).problem.is_some());
}

#[test]
fn transform_tab_formats_text_in_place_and_merges_columns() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Transform");
    assert_eq!(editor(&h).tab, EditorTab::Transform);
    // the main ribbon and the formula bar have a Format too: the editor ribbon's is in
    // Transpose's band
    assert!(ribbon_format(&h).accesskit_node().is_disabled());
    last(&mut h, "City");
    ribbon_format(&h).click();
    steps(&mut h, 3);
    click(&mut h, "UPPERCASE");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "column_op", "op": "upper", "columns": ["City"], "add": false})
    );
    let (cols, rows) = preview(&mut h);
    let city = cols.iter().position(|c| c == "City").unwrap();
    assert_eq!(rows[1][city], json!("LYON"));
    assert_eq!(last_step(&h), "Uppercased Text");
    // Extract › First characters asks its count
    last(&mut h, "Product");
    click(&mut h, "Extract");
    click(&mut h, "First characters");
    type_into(&mut h, "Count", "2");
    click(&mut h, "OK");
    let (cols, rows) = preview(&mut h);
    let product = cols.iter().position(|c| c == "Product").unwrap();
    assert_eq!(rows[0][product], json!("Bi"));
    // Merge columns needs two columns picked, in click order
    last(&mut h, "City");
    h.get_all_by_label("Product")
        .last()
        .unwrap()
        .click_modifiers(Modifiers::COMMAND);
    steps(&mut h, 3);
    assert_eq!(editor(&h).columns.len(), 2, "{:?}", editor(&h).columns);
    click(&mut h, "Merge columns");
    type_into(&mut h, "Separator", "-");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(p["step"]["kind"], "merge_columns");
    assert_eq!(p["step"]["delimiter"], "-");
    let (cols, rows) = preview(&mut h);
    let merged = cols
        .iter()
        .position(|c| c == "Merged")
        .expect("the merged column");
    assert_eq!(rows[0][merged], json!("PARIS-Bi"));
}

#[test]
fn transform_tab_dates_rounding_fill_and_table_shapes() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Transform");
    last(&mut h, "Day");
    click(&mut h, "Date");
    click(&mut h, "Year");
    let (cols, rows) = preview(&mut h);
    let day = cols.iter().position(|c| c == "Day").unwrap();
    assert_eq!(rows[0][day], json!(2024));
    assert_eq!(last_step(&h), "Extracted Year");
    last(&mut h, "Qty");
    click(&mut h, "Standard");
    click(&mut h, "Multiply");
    type_into(&mut h, "Value", "1,5");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(p["step"]["number"], json!(1.5));
    let (cols, rows) = preview(&mut h);
    let qty = cols.iter().position(|c| c == "Qty").unwrap();
    assert_eq!(rows[0][qty], json!(3));
    click(&mut h, "Reverse rows");
    let (_, rows) = preview(&mut h);
    assert_eq!(rows[0][0], json!("Pen"));
    click(&mut h, "Move");
    click(&mut h, "To beginning");
    let (cols, _) = preview(&mut h);
    assert_eq!(cols.first().map(String::as_str), Some("Qty"));
    click(&mut h, "Fill");
    click(&mut h, "Down");
    assert_eq!(
        last_sent(&h, "query.apply_step").unwrap()["step"],
        json!({"kind": "fill_down", "columns": ["Qty"]})
    );
    preview(&mut h);
    assert_eq!(last_step(&h), "Filled Down");
}

#[test]
fn add_column_tab_adds_index_conditional_and_extracted_columns() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Add column");
    assert_eq!(editor(&h).tab, EditorTab::AddColumn);
    click(&mut h, "Index column");
    click(&mut h, "From 1");
    let (cols, rows) = preview(&mut h);
    assert_eq!(cols.last().map(String::as_str), Some("Index"));
    assert_eq!(rows[2].last(), Some(&json!(3)));
    last(&mut h, "Qty");
    click(&mut h, "Conditional column");
    assert!(matches!(editor(&h).form, Some(Form::Conditional { .. })));
    type_into(&mut h, "New column name", "Size");
    if let Some(Form::Conditional { rules, .. }) = h.state_mut().cmd.pq.as_mut().and_then(|e| e.form.as_mut())
    {
        // "is greater than"
        rules[0].op = 2;
    }
    steps(&mut h, 2);
    type_into(&mut h, "Value", "5");
    type_into(&mut h, "Output", "big");
    type_into(&mut h, "Else", "small");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "conditional_column", "name": "Size", "rules": [
            {"column": "Qty", "op": "greater", "value": 5.0, "output": "big"}], "otherwise": "small"})
    );
    let (cols, rows) = preview(&mut h);
    let size = cols.iter().position(|c| c == "Size").unwrap();
    assert_eq!(
        rows.iter().map(|r| r[size].clone()).collect::<Vec<_>>(),
        [json!("small"), json!("small"), json!("big")]
    );
    // its gear, and another column in place of the value of Else (G67)
    click(&mut h, "Step settings");
    click(&mut h, "Else: a column");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.edit_step").unwrap();
    let first = cols[0].clone();
    assert_eq!(p["settings"]["otherwise"], json!({ "column": first }));
    let (_, rows) = preview(&mut h);
    assert_eq!(rows[0][size], rows[0][0]);
    click(&mut h, "Step settings");
    h.get_by_label("Else: a value");
    click(&mut h, "Cancel");
    last(&mut h, "Day");
    click(&mut h, "Date");
    click(&mut h, "Name of month");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "column_op", "op": "month_name", "columns": ["Day"], "add": true})
    );
    let (cols, rows) = preview(&mut h);
    assert_eq!(cols.last().map(String::as_str), Some("Month Name"));
    assert_eq!(rows[0].last(), Some(&json!("January")));
    assert_eq!(last_step(&h), "Inserted Month Name");
    click(&mut h, "Duplicate column");
    let (cols, _) = preview(&mut h);
    assert_eq!(cols.last().map(String::as_str), Some("Day - Copy"));
}

#[test]
fn a_date_columns_filter_menu_writes_date_literals() {
    let mut h = opened("en-US");
    preview(&mut h);
    click(&mut h, "Filter Day");
    until(&mut h, "the values", |a| {
        a.cmd
            .pq
            .as_ref()
            .and_then(|e| e.filter.as_ref())
            .is_some_and(|f| matches!(f.values, Some(Ok(_))))
    });
    let f = editor(&h).filter.unwrap();
    assert_eq!(f.date_kind.as_deref(), Some("date"));
    let values: Vec<Value> = match &f.values {
        Some(Ok(v)) => v.iter().map(|x| x.0.clone()).collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(values, [json!("2024-01-31"), json!("2024-02-01")]);
    if let Some(f) = h.state_mut().cmd.pq.as_mut().and_then(|e| e.filter.as_mut())
        && let Some(Ok(v)) = f.values.as_mut()
    {
        v[0].1 = false;
    }
    steps(&mut h, 2);
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "filter_values", "column": "Day", "values": [{"date": "2024-02-01"}], "exclude": false})
    );
    let (_, rows) = preview(&mut h);
    assert_eq!(rows.len(), 2);
}

#[test]
fn filter_values_of_datetime_columns_are_datetime_literals() {
    let f = FilterMenu {
        column: "At".into(),
        ty: "dateTime".into(),
        values: Some(Ok(vec![
            (json!("2024-01-31"), true),
            (json!("2024-02-01T10:30:00"), true),
            (json!("2024-03-01"), false),
        ])),
        incomplete: false,
        search: String::new(),
        date_kind: Some("datetime".into()),
    };
    assert_eq!(
        crate::pq_editor::filter_step(&f).unwrap()["values"],
        json!([{"datetime": "2024-03-01T00:00:00"}])
    );
    assert_eq!(
        crate::pq_editor::date_value(&json!("2024-02-01T10:30:00"), Some("datetime")),
        json!({"datetime": "2024-02-01T10:30:00"})
    );
    assert_eq!(crate::pq_editor::date_value(&json!(3), Some("date")), json!(3));
    assert_eq!(crate::pq_editor::date_value(&json!("x"), None), json!("x"));
}

#[test]
fn the_step_settings_gear_reopens_the_form_and_rewrites_the_step() {
    let mut h = opened("en-US");
    preview(&mut h);
    // Kept is `Table.SelectRows(Source, each [Qty] > 0)`: a filter's settings
    match &editor(&h).form {
        None => {}
        other => panic!("{other:?}"),
    }
    click(&mut h, "Step settings");
    match editor(&h).form {
        Some(Form::Filter { column, op, value }) => {
            assert_eq!(column, "Qty");
            assert_eq!(crate::pq_editor::OPS[op].0, "greater");
            assert_eq!(value, "0");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(editor(&h).editing.as_deref(), Some("Kept"));
    type_into(&mut h, "Value", "5");
    let added = h
        .state()
        .sent
        .iter()
        .filter(|c| c.id == "query.apply_step")
        .count();
    click(&mut h, "OK");
    let p = last_sent(&h, "query.edit_step").expect("OK runs query.edit_step");
    assert_eq!(p["step"], "Kept");
    assert_eq!(
        p["settings"],
        json!({"kind": "filter_rows", "column": "Qty", "op": "greater", "value": 5.0})
    );
    assert_eq!(
        h.state()
            .sent
            .iter()
            .filter(|c| c.id == "query.apply_step")
            .count(),
        added,
        "no step is added"
    );
    let (_, rows) = preview(&mut h);
    assert_eq!(rows.len(), 1);
    assert!(editor(&h).editing.is_none());
    // Remove rows writes settings the gear reads back
    click(&mut h, "Remove rows");
    click(&mut h, "Remove top rows");
    type_into(&mut h, "Number of rows", "1");
    click(&mut h, "OK");
    preview(&mut h);
    click(&mut h, "Step settings");
    match editor(&h).form {
        Some(Form::Params { fields, .. }) => assert_eq!(fields[0].value, "1"),
        other => panic!("{other:?}"),
    }
    click(&mut h, "Cancel");
    assert!(editor(&h).editing.is_none());
    // the Source step has none
    click(&mut h, "Source");
    preview(&mut h);
    assert!(h.get_by_label("Step settings").accesskit_node().is_disabled());
}

#[test]
fn the_new_tabs_speak_french() {
    let mut h = opened("fr-FR");
    preview(&mut h);
    h.get_by_label("Supprimer les lignes");
    h.get_by_label("Conserver les lignes");
    last(&mut h, "Transformer");
    assert_eq!(editor(&h).tab, EditorTab::Transform);
    h.get_by_label("Transposer");
    h.get_by_label("Remplissage");
    h.get_by_label("Arrondi");
    last(&mut h, "Ajouter une colonne");
    assert_eq!(editor(&h).tab, EditorTab::AddColumn);
    h.get_by_label("Colonne conditionnelle");
    h.get_by_label("Colonne d'index");
    h.get_by_label("Dupliquer la colonne");
}

#[test]
fn number_scientific_information_date_and_between_delimiters_items() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Transform");
    last(&mut h, "Qty");
    click(&mut h, "Scientific");
    click(&mut h, "Square");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "column_op", "op": "power", "number": 2, "columns": ["Qty"], "add": false})
    );
    let (cols, rows) = preview(&mut h);
    let qty = cols.iter().position(|c| c == "Qty").unwrap();
    assert_eq!(
        rows.iter().map(|r| r[qty].clone()).collect::<Vec<_>>(),
        [json!(4), json!(1), json!(81)]
    );
    assert_eq!(last_step(&h), "Calculated Power");
    last(&mut h, "Information");
    click(&mut h, "Is even");
    let (_, rows) = preview(&mut h);
    assert_eq!(
        rows.iter().map(|r| r[qty].clone()).collect::<Vec<_>>(),
        [json!(true), json!(false), json!(false)]
    );
    last(&mut h, "Add column");
    last(&mut h, "Day");
    click(&mut h, "Date");
    click(&mut h, "Start of quarter");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "column_op", "op": "start_of_quarter", "columns": ["Day"], "add": true})
    );
    let (cols, _) = preview(&mut h);
    assert_eq!(cols.last().map(String::as_str), Some("Start of Quarter"));
    last(&mut h, "Product");
    click(&mut h, "Extract");
    click(&mut h, "Text between delimiters");
    type_into(&mut h, "Start delimiter", "B");
    type_into(&mut h, "End delimiter", "e");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(p["step"]["op"], "between_delimiters");
    assert_eq!(p["step"]["end"], "e");
    let (cols, rows) = preview(&mut h);
    assert_eq!(cols.last().map(String::as_str), Some("Text Between Delimiters"));
    assert_eq!(rows[0].last(), Some(&json!("ik")));
}

#[test]
fn statistics_and_parse_menus_add_their_steps() {
    let mut h = opened("en-US");
    preview(&mut h);
    // Add column › Statistics: a column of each row's statistic over the columns picked
    last(&mut h, "Add column");
    last(&mut h, "Qty");
    last(&mut h, "Statistics");
    click(&mut h, "Maximum");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "statistics", "op": "max", "columns": ["Qty"], "add": true})
    );
    let (cols, rows) = preview(&mut h);
    assert_eq!(cols.last().map(String::as_str), Some("Maximum"));
    assert_eq!(rows[2].last().and_then(Value::as_f64), Some(9.0));
    assert_eq!(last_step(&h), "Inserted Maximum");
    // Parse › JSON and Parse › XML read each text
    last(&mut h, "Transform");
    last(&mut h, "City");
    last(&mut h, "Parse");
    click(&mut h, "JSON");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "column_op", "op": "parse_json", "columns": ["City"], "add": false})
    );
    last(&mut h, "Parse");
    assert!(!h.get_by_label("XML").accesskit_node().is_disabled());
    click(&mut h, "XML");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "column_op", "op": "parse_xml", "columns": ["City"], "add": false})
    );
    // Transform › Statistics reads one column: two picked, the menu is greyed
    preview(&mut h);
    last(&mut h, "Qty");
    h.get_all_by_label("Product")
        .last()
        .unwrap()
        .click_modifiers(Modifiers::COMMAND);
    steps(&mut h, 3);
    assert_eq!(editor(&h).columns.len(), 2);
    assert!(
        h.get_all_by_label("Statistics")
            .last()
            .unwrap()
            .accesskit_node()
            .is_disabled()
    );
    // one column: the query becomes its statistic, previewed as one value
    last(&mut h, "Qty");
    last(&mut h, "Statistics");
    click(&mut h, "Sum");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "statistics", "op": "sum", "columns": ["Qty"], "add": false})
    );
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["scalar"], true);
    let (cols, rows) = preview(&mut h);
    assert_eq!(cols, ["Value"]);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].first().and_then(Value::as_f64), Some(12.0));
    assert_eq!(last_step(&h), "Calculated Sum");
}

#[test]
fn statistics_and_parse_speak_french() {
    let mut h = opened("fr-FR");
    preview(&mut h);
    last(&mut h, "Transformer");
    last(&mut h, "Qty");
    last(&mut h, "Statistiques");
    h.get_by_label("Écart type");
    h.get_by_label("Compter les valeurs distinctes");
}

/// Desktop 2.161.851.0's editor opens the settings of a Pivot column and an Append step
/// (`crates/engine/tests/desktop/pq_g67.json`): the gear reopens their forms filled with the
/// settings `query.steps` reads back.
#[test]
fn the_gear_reopens_pivot_and_append_filled() {
    use crate::pq_editor::AGGS;
    let pivot = json!({"kind": "pivot", "column": "Region", "values": "Qty", "aggregate": "sum"});
    let sum = AGGS.iter().position(|a| a.0 == "sum").unwrap() + 1;
    match crate::pq_tabs::settings_form(&pivot, crate::i18n::Lang::En) {
        Some((Form::Pivot { values, agg }, cols)) => {
            assert_eq!(
                (values.as_str(), agg, cols),
                ("Qty", sum, vec!["Region".to_string()])
            );
        }
        other => panic!("{:?}", other.map(|x| x.1)),
    }
    let none = json!({"kind": "pivot", "column": "Region", "values": "Qty", "aggregate": "none"});
    assert!(matches!(
        crate::pq_tabs::settings_form(&none, crate::i18n::Lang::En),
        Some((Form::Pivot { agg: 0, .. }, _))
    ));
    let append = json!({"kind": "append", "others": ["Items"]});
    assert!(matches!(
        crate::pq_tabs::settings_form(&append, crate::i18n::Lang::En),
        Some((Form::Append { other }, _)) if other == "Items"
    ));
}

/// The gear's five step kinds Desktop opens a gear on (docs/gaps.md G67): Choose columns, a
/// filter's value list, Year and Is even added as columns and Custom column, each as BIcraft
/// writes it.
const GEARS: &str = "let\n    Source = #table(type table [Product = text, Qty = Int64.Type, City = text, Day = date], {{\"Bike\", 2, \"Paris\", #date(2024, 1, 31)}, {\"Car\", 1, \"Lyon\", #date(2024, 2, 1)}, {\"Pen\", 9, \"Paris\", #date(2025, 2, 1)}, {\"Cup\", 4, \"Nice\", #date(2025, 3, 1)}}),\n    Chosen = Table.SelectColumns(Source,{\"Qty\", \"City\", \"Day\"}),\n    #\"In cities\" = Table.SelectRows(Chosen, each ([City] = \"Paris\" or [City] = \"Lyon\")),\n    #\"Added year\" = Table.AddColumn(#\"In cities\", \"Year\", each Date.Year([Day]), Int64.Type),\n    #\"Added even\" = Table.AddColumn(#\"Added year\", \"Even\", each Number.IsEven([Qty]), type logical),\n    #\"Added twice\" = Table.AddColumn(#\"Added even\", \"Twice\", each [Qty] * 2)\nin\n    #\"Added twice\"";

fn gear_session() -> Session {
    session_of(GEARS)
}

/// Clicks the check box labelled `label` (a column or value of the open list).
fn tick(h: &mut Harness<'_, App>, label: &str) {
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some(label))
        .click();
    steps(h, 3);
}

/// The selected query's draft.
pub(super) fn draft(h: &Harness<'_, App>) -> String {
    let e = editor(h);
    e.selected
        .and_then(|i| e.queries.get(i))
        .map(|q| q.draft.clone())
        .unwrap_or_default()
}

/// Selects step `step` and opens its settings (its form, or its filter menu).
pub(super) fn gear(h: &mut Harness<'_, App>, step: &str) {
    click(h, step);
    preview(h);
    click(h, "Step settings");
    assert_eq!(editor(h).editing.as_deref(), Some(step));
}

/// OK in the open form or filter menu, then the step's new M once rewritten.
pub(super) fn ok_rewrites(h: &mut Harness<'_, App>, step: &str, before: &str) -> Value {
    click(h, "OK");
    let p = last_sent(h, "query.edit_step").expect("OK runs query.edit_step");
    assert_eq!(p["step"], step);
    preview(h);
    assert!(editor(h).editing.is_none());
    assert_ne!(draft(h), before, "the step is rewritten");
    p["settings"].clone()
}

#[test]
fn the_gear_reopens_choose_columns_value_lists_new_columns_and_custom_columns() {
    let mut h = opened_with("en-US", gear_session);
    preview(&mut h);

    // Choose columns lists the columns of the step it reads, those it keeps ticked
    gear(&mut h, "Chosen");
    until(&mut h, "the columns", |a| {
        matches!(
            &a.cmd.pq.as_ref().and_then(|e| e.form.clone()),
            Some(Form::Choose {
                names: Some(Ok(_)),
                ..
            })
        )
    });
    match editor(&h).form {
        Some(Form::Choose {
            names: Some(Ok(list)),
            ..
        }) => assert_eq!(
            list,
            [("Product", false), ("Qty", true), ("City", true), ("Day", true)]
                .map(|(n, on)| (n.to_string(), on))
        ),
        other => panic!("{other:?}"),
    }
    let before = draft(&h);
    tick(&mut h, "Product");
    let v = ok_rewrites(&mut h, "Chosen", &before);
    assert_eq!(
        v,
        json!({"kind": "keep_columns", "columns": ["Qty", "City", "Day", "Product"]})
    );
    assert!(
        draft(&h).contains("Chosen = Table.SelectColumns(Source,{\"Qty\", \"City\", \"Day\", \"Product\"})"),
        "{}",
        draft(&h)
    );
    click(&mut h, "Chosen");
    let (columns, _) = preview(&mut h);
    assert!(columns.contains(&"Product".to_string()), "{columns:?}");

    // a value-list filter reopens its column's filter menu, ticked as the step keeps them
    gear(&mut h, "In cities");
    until(&mut h, "the values", |a| {
        a.cmd
            .pq
            .as_ref()
            .and_then(|e| e.filter.as_ref())
            .is_some_and(|f| matches!(f.values, Some(Ok(_))))
    });
    let f = editor(&h).filter.expect("the filter menu");
    assert_eq!(f.column, "City");
    let ticked: Vec<(String, bool)> = match f.values {
        Some(Ok(v)) => v
            .into_iter()
            .map(|(x, on)| (x.as_str().unwrap_or_default().to_string(), on))
            .collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(
        ticked,
        [("Lyon", true), ("Nice", false), ("Paris", true)].map(|(n, on)| (n.to_string(), on))
    );
    let before = draft(&h);
    tick(&mut h, "Lyon");
    let v = ok_rewrites(&mut h, "In cities", &before);
    assert_eq!(
        v,
        json!({"kind": "filter_values", "column": "City", "values": ["Paris"], "exclude": false})
    );
    click(&mut h, "In cities");
    let (_, rows) = preview(&mut h);
    assert_eq!(rows.len(), 2, "Paris only: {rows:?}");

    // Year and Is even added as columns ask their new column's name
    for (step, name, new) in [("Added year", "Year", "Yr"), ("Added even", "Even", "Is even")] {
        gear(&mut h, step);
        match editor(&h).form {
            Some(Form::Params { fields, .. }) => {
                let x = fields.iter().find(|x| x.key == "name").expect("the name");
                assert_eq!(x.value, name);
            }
            other => panic!("{other:?}"),
        }
        let before = draft(&h);
        type_into(&mut h, "New column name", new);
        let v = ok_rewrites(&mut h, step, &before);
        assert_eq!(v["name"], new, "{v}");
        click(&mut h, step);
        let (columns, _) = preview(&mut h);
        assert!(
            columns.contains(&new.to_string()) && !columns.contains(&name.to_string()),
            "{columns:?}"
        );
    }

    // Custom column reopens with its name, formula and type
    gear(&mut h, "Added twice");
    match editor(&h).form {
        Some(Form::Custom { name, formula, ty }) => {
            assert_eq!((name.as_str(), formula.as_str(), ty), ("Twice", "[Qty] * 2", 0));
        }
        other => panic!("{other:?}"),
    }
    let before = draft(&h);
    type_into(&mut h, "Formula (M, each row)", "[Qty] * 3");
    let v = ok_rewrites(&mut h, "Added twice", &before);
    assert_eq!(
        v,
        json!({"kind": "add_column", "name": "Twice", "formula": "[Qty] * 3"})
    );
    let (columns, rows) = preview(&mut h);
    let at = columns.iter().position(|c| c == "Twice").expect("Twice");
    let qty = columns.iter().position(|c| c == "Qty").expect("Qty");
    for r in &rows {
        assert_eq!(r[at].as_f64(), r[qty].as_f64().map(|q| q * 3.0), "{r:?}");
    }
    // its type reads back into the form
    let typed = json!({"kind": "add_column", "name": "T", "formula": "[Qty]", "type": "decimal"});
    let decimal = crate::pq_editor::TYPES
        .iter()
        .position(|x| x.0 == "decimal")
        .unwrap()
        + 1;
    assert!(matches!(
        crate::pq_tabs::settings_form(&typed, crate::i18n::Lang::En),
        Some((Form::Custom { ty, .. }, _)) if ty == decimal
    ));
}

fn field_value(h: &Harness<'_, App>, label: &str) -> String {
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
        .value()
        .unwrap_or_default()
}

fn greyed(h: &Harness<'_, App>, label: &str) -> bool {
    h.get_all_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
        .last()
        .expect(label)
        .accesskit_node()
        .is_disabled()
}

fn idle(h: &mut Harness<'_, App>) {
    until(h, "the editor idle", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy)
    });
}

/// Column from examples: nothing is added before the formula of what is typed is found and
/// shown; examples nothing gives say so; OK adds the column the form showed.
#[test]
fn column_from_examples_shows_its_formula_before_adding_it() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Add column");
    last(&mut h, "Column from examples");
    assert!(greyed(&h, "OK") && greyed(&h, "Find the formula"));
    type_into(&mut h, "Row 1", "zebra 42");
    click(&mut h, "Find the formula");
    let found = |a: &App| match a.cmd.pq.as_ref().and_then(|e| e.form.clone()) {
        Some(Form::Examples(f)) => f.found.filter(|_| !f.searching),
        _ => None,
    };
    until(&mut h, "the answer", |a| found(a).is_some());
    assert!(found(h.state()).unwrap().is_err());
    assert!(greyed(&h, "OK"));
    h.get_by_label_contains("No formula BIcraft tries gives these examples");
    // from the keyboard: Enter looks for the formula
    type_into(&mut h, "Row 1", "BIKE-PARIS");
    assert!(greyed(&h, "OK"), "the answer is of other examples");
    h.key_press(Key::Enter);
    steps(&mut h, 3);
    until(&mut h, "the formula", |a| found(a).is_some_and(|f| f.is_ok()));
    let f = found(h.state()).unwrap().unwrap();
    assert_eq!(f.formula, "Text.Upper([Product]) & \"-\" & Text.Upper([City])");
    h.get_by_label_contains(&format!("Formula found: {}", f.formula));
    assert!(!field_value(&h, "New column name").is_empty());
    type_into(&mut h, "New column name", "Key");
    click(&mut h, "OK");
    idle(&mut h);
    let (columns, rows) = preview(&mut h);
    assert_eq!(columns.last().map(String::as_str), Some("Key"));
    let key: Vec<Value> = rows.iter().map(|r| r.last().cloned().unwrap()).collect();
    assert_eq!(key, f.values);
    assert_eq!(key[2], "PEN-PARIS");
}

/// What is typed in Column from examples stays while the preview is read again, and a formula found
/// at one step is not added after another.
#[test]
fn examples_stay_while_the_preview_is_read_and_belong_to_their_step() {
    let mut h = opened("en-US");
    preview(&mut h);
    crate::pq_editor::select_step(h.state_mut(), "Source");
    preview(&mut h);
    crate::pq_editor::select_step(h.state_mut(), "Kept");
    preview(&mut h);
    last(&mut h, "Add column");
    last(&mut h, "Column from examples");
    type_into(&mut h, "Row 1", "BIKE");
    let form = |a: &App| match a.cmd.pq.as_ref().and_then(|e| e.form.clone()) {
        Some(Form::Examples(f)) => f,
        other => panic!("{other:?}"),
    };
    // a slow source: frames are drawn before the preview is there again
    let read = h.state_mut().cmd.pq.as_mut().unwrap().preview.take();
    steps(&mut h, 2);
    h.state_mut().cmd.pq.as_mut().unwrap().preview = read;
    steps(&mut h, 2);
    assert_eq!(form(h.state()).typed.first().map(String::as_str), Some("BIKE"));
    click(&mut h, "Find the formula");
    until(&mut h, "the formula", |a| form(a).current().is_some());
    assert!(!greyed(&h, "OK"));
    crate::pq_editor::select_step(h.state_mut(), "Source");
    steps(&mut h, 2);
    preview(&mut h);
    assert!(greyed(&h, "OK"), "the formula was found after Kept");
}

const WITH_FUNCTION: &str = "let\n    Source = (product as text, factor as number, optional unit as text) => product & \" \" & Text.From(factor) & (unit ?? \"\")\nin\n    Source";

/// Invoke custom function: the function queries and a control per parameter, a column named like
/// a parameter offered first; OK adds the column, and the step's gear opens the form again.
#[test]
fn invoke_custom_function_asks_each_parameter() {
    let mut h = opened_with("en-US", || {
        let mut s = session();
        s.execute(
            "expression.add",
            &json!({"name": "Label it", "expression": WITH_FUNCTION}),
        )
        .unwrap();
        s
    });
    preview(&mut h);
    last(&mut h, "Add column");
    last(&mut h, "Invoke custom function");
    let form = |a: &App| match a.cmd.pq.as_ref().and_then(|e| e.form.clone()) {
        Some(Form::Invoke(f)) => Some(f),
        _ => None,
    };
    until(&mut h, "the functions", |a| {
        form(a).is_some_and(|f| f.arguments.len() == 3)
    });
    let f = form(h.state()).unwrap();
    assert_eq!(f.function, "Label it");
    assert_eq!(
        (f.arguments[0].from, f.arguments[0].column.as_str()),
        (0, "Product")
    );
    // factor: a value, refused while it is no number
    h.get_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some("factor (number)"))
        .click();
    steps(&mut h, 3);
    last(&mut h, "Value");
    type_into(&mut h, "Value of factor", "x");
    click(&mut h, "OK");
    assert_eq!(last_sent(&h, "query.apply_step"), None);
    type_into(&mut h, "Value of factor", "2");
    type_into(&mut h, "New column name", "Label");
    click(&mut h, "OK");
    idle(&mut h);
    let (columns, rows) = preview(&mut h);
    assert_eq!(columns.last().map(String::as_str), Some("Label"));
    assert_eq!(rows[0].last(), Some(&json!("Bike 2")));
    let step = last_sent(&h, "query.apply_step").unwrap()["step"].clone();
    // the unit left empty is not given
    assert_eq!(step["arguments"], json!([{"column": "Product"}, {"value": 2.0}]));
    let name = last_step(&h);
    crate::pq_editor::step_settings(h.state_mut(), &name, crate::i18n::Lang::En);
    until(&mut h, "the functions read again", |a| {
        form(a).is_some_and(|f| f.arguments.len() == 3)
    });
    click(&mut h, "OK");
    idle(&mut h);
    let again = last_sent(&h, "query.edit_step").unwrap()["settings"].clone();
    assert_eq!(again["arguments"], step["arguments"]);
}

/// Add column › Standard: with two columns picked, the operation runs between them; with three,
/// only Add and Multiply can; with one, it asks a value as before.
#[test]
fn standard_runs_between_the_columns_picked() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Add column");
    let pick = |h: &mut Harness<'_, App>, columns: &[&str]| {
        h.state_mut().cmd.pq.as_mut().unwrap().columns = columns.iter().map(|c| c.to_string()).collect();
        steps(h, 2);
        last(h, "Standard");
    };
    pick(&mut h, &["Qty", "Qty", "Qty"]);
    assert!(greyed(&h, "Subtract") && !greyed(&h, "Multiply"));
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    pick(&mut h, &["Qty"]);
    last(&mut h, "Multiply");
    assert!(matches!(editor(&h).form, Some(Form::Params { .. })));
    click(&mut h, "Cancel");
    pick(&mut h, &["Qty", "Qty"]);
    last(&mut h, "Multiply");
    idle(&mut h);
    let (columns, rows) = preview(&mut h);
    assert_eq!(columns.last().map(String::as_str), Some("Multiplication"));
    assert_eq!(rows[2].last(), Some(&json!(81)));
}

/// Tools › Start and Stop diagnostics: Stop shows the evaluations made between the two, under
/// their query's name; a window opened while they run offers Stop.
#[test]
fn diagnostics_over_a_session_from_the_tools_tab() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Tools");
    assert!(greyed(&h, "Stop diagnostics"));
    last(&mut h, "Start diagnostics");
    until(&mut h, "the recording", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.recording.running)
    });
    assert!(greyed(&h, "Start diagnostics"));
    crate::pq_editor::refresh_preview(h.state_mut());
    preview(&mut h);
    // the window closed and opened again: the recording still runs
    crate::pq_editor::open(h.state_mut(), Vec::new(), None);
    until(&mut h, "the steps", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.step.is_some())
    });
    last(&mut h, "Tools");
    until(&mut h, "the recording seen again", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.recording.running)
    });
    last(&mut h, "Stop diagnostics");
    until(&mut h, "the evaluations", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.recording.shown)
    });
    let r = editor(&h).recording;
    assert!(!r.running && !r.evaluations.is_empty());
    assert_eq!(
        (r.evaluations[0].query.as_str(), r.evaluations[0].rows),
        ("Sales", Some(3))
    );
    h.get_all_by_label_contains("Sales › Kept")
        .next()
        .expect("the evaluation is shown");
    // another tab and back: what was recorded is still there, until it is closed
    last(&mut h, "Home");
    last(&mut h, "Tools");
    steps(&mut h, 5);
    assert!(editor(&h).recording.shown);
    click(&mut h, "Close diagnostics");
    assert!(!editor(&h).recording.shown);
    last(&mut h, "Home");
    last(&mut h, "Tools");
    steps(&mut h, 5);
    assert!(!editor(&h).recording.shown);
}

/// The palette's Start, Stop and Recorded diagnostics do what they say and open the window on it:
/// a recording stopped from there is not lost without a word.
#[test]
fn diagnostics_from_the_palette_show_the_recording() {
    let mut h = opened("en-US");
    preview(&mut h);
    h.state_mut().cmd.pq = None;
    let run = |h: &mut Harness<'_, App>, id: &str| {
        crate::ribbon::invoke(h.state_mut(), id, json!({}));
        steps(h, 5);
        until(h, "the window", |a| {
            a.cmd
                .pq
                .as_ref()
                .is_some_and(|e| e.tab == EditorTab::Tools && e.step.is_some())
        });
    };
    run(&mut h, "query.diagnostics");
    assert!(!editor(&h).recording.shown, "nothing was recorded");
    run(&mut h, "query.start_diagnostics");
    assert!(editor(&h).recording.running && !greyed(&h, "Stop diagnostics"));
    crate::pq_editor::refresh_preview(h.state_mut());
    preview(&mut h);
    h.state_mut().cmd.pq = None;
    run(&mut h, "query.stop_diagnostics");
    let r = editor(&h).recording;
    assert!(r.shown && !r.running && !r.evaluations.is_empty());
    h.state_mut().cmd.pq = None;
    run(&mut h, "query.diagnostics");
    assert!(editor(&h).recording.shown);
}

const PRICES: &str = "let\n    Source = #table({\"Code\", \"Price\", \"Rate\", \"Qty\"}, {{\"FR75\", \"10\", \"0.5\", \"2\"}, {\"DE10\", \"20\", \"1.5\", \"3\"}})\nin\n    Source";

/// A model with text columns to type and a function query.
fn prices() -> Session {
    let mut s = session_of(PRICES);
    let p = json!({"name": "Net", "expression": "(price as number, rate as number) => price * (1 - rate)"});
    s.execute("expression.add", &p).unwrap_or_else(|e| panic!("{e}"));
    s.dirty = false;
    s
}

/// The values of the preview's column `name`.
pub(super) fn values(h: &mut Harness<'_, App>, name: &str) -> Vec<Value> {
    let (cols, rows) = preview(h);
    let at = cols.iter().position(|c| c == name);
    let at = at.unwrap_or_else(|| panic!("no column {name}: {cols:?}"));
    rows.iter().map(|r| r[at].clone()).collect()
}

/// Picks the preview's columns `names`, in that order.
pub(super) fn pick(h: &mut Harness<'_, App>, names: &[&str]) {
    for (i, n) in names.iter().enumerate() {
        let node = h.get_all_by_label(n).last().expect("the header");
        if i == 0 {
            node.click();
        } else {
            node.click_modifiers(Modifiers::COMMAND);
        }
        steps(h, 3);
    }
    assert_eq!(editor(h).columns, names);
}

/// Picks `option` in the drop-down list labelled `list`.
fn choose(h: &mut Harness<'_, App>, list: &str, option: &str) {
    h.get_by(|n| n.role() == Role::ComboBox && n.label().as_deref() == Some(list))
        .click();
    steps(h, 3);
    last(h, option);
}

#[test]
fn detect_data_type_types_every_column_or_the_columns_picked() {
    let mut h = opened_with("en-US", prices);
    preview(&mut h);
    last(&mut h, "Transform");
    pick(&mut h, &["Price"]);
    click(&mut h, "Detect data type");
    until(&mut h, "the step", |a| {
        a.sent.iter().any(|c| c.id == "query.apply_step")
    });
    assert_eq!(values(&mut h, "Price"), [json!(10), json!(20)]);
    assert_eq!(values(&mut h, "Rate"), [json!("0.5"), json!("1.5")]);
    assert_eq!(last_step(&h), "Changed Type");
    // no column picked: all of them
    click(&mut h, "Source");
    preview(&mut h);
    last(&mut h, "Price");
    assert!(editor(&h).columns.is_empty());
    click(&mut h, "Detect data type");
    let p = last_sent(&h, "query.detect_types").expect("the types are read");
    assert_eq!(p["step"], "Source");
    assert!(p.get("columns").is_none());
    until(&mut h, "the second step", |a| {
        a.sent.iter().filter(|c| c.id == "query.apply_step").count() == 2
    });
    assert_eq!(values(&mut h, "Rate"), [json!(0.5), json!(1.5)]);
}

#[test]
fn count_rows_and_convert_to_list_make_the_query_a_value() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Transform");
    let list = |h: &Harness<'_, App>| h.get_by_label("Convert to list").accesskit_node().is_disabled();
    assert!(list(&h), "no column picked");
    pick(&mut h, &["City", "Qty"]);
    assert!(list(&h), "two columns picked");
    pick(&mut h, &["City"]);
    click(&mut h, "Convert to list");
    assert_eq!(
        values(&mut h, "List"),
        [json!("Paris"), json!("Lyon"), json!("Paris")]
    );
    click(&mut h, "Kept");
    preview(&mut h);
    click(&mut h, "Count rows");
    assert_eq!(values(&mut h, "Value"), [json!(3)]);
    assert_eq!(last_step(&h), "Counted Rows");
}

#[test]
fn standard_over_several_columns_reads_them_in_click_order() {
    let mut h = opened_with("en-US", || {
        session_of(
            "let Source = #table(type table [A = number, B = number, C = number], {{7, 2, 1}, {9, 3, 4}}) in Source",
        )
    });
    preview(&mut h);
    last(&mut h, "Add column");
    pick(&mut h, &["B", "A"]);
    click(&mut h, "Standard");
    assert!(h.query_by_label("Percentage").is_none(), "it takes a value");
    click(&mut h, "Subtract");
    assert_eq!(values(&mut h, "Subtraction"), [json!(-5), json!(-6)]);
    click(&mut h, "Source");
    preview(&mut h);
    pick(&mut h, &["A", "B", "C"]);
    click(&mut h, "Standard");
    assert!(h.get_by_label("Divide").accesskit_node().is_disabled());
    click(&mut h, "Multiply");
    assert_eq!(values(&mut h, "Multiplication"), [json!(14), json!(108)]);
}

/// The button waits for another query that is a function; the columns named like its parameters are
/// offered first.
#[test]
fn invoke_custom_function_needs_a_function_and_offers_its_parameters_columns() {
    let mut h = opened("en-US");
    preview(&mut h);
    last(&mut h, "Add column");
    let button = "Invoke custom function";
    assert!(
        h.get_by_label(button).accesskit_node().is_disabled(),
        "no function"
    );

    let mut h = opened_with("en-US", prices);
    preview(&mut h);
    last(&mut h, "Transform");
    click(&mut h, "Detect data type");
    until(&mut h, "the types", |a| {
        a.sent.iter().any(|c| c.id == "query.apply_step")
    });
    preview(&mut h);
    last(&mut h, "Add column");
    click(&mut h, button);
    let form = |a: &App| match a.cmd.pq.as_ref().and_then(|e| e.form.clone()) {
        Some(Form::Invoke(f)) => Some(f),
        _ => None,
    };
    until(&mut h, "the functions", |a| {
        form(a).is_some_and(|f| f.arguments.len() == 2)
    });
    let f = form(h.state()).unwrap();
    assert_eq!(f.function, "Net");
    let columns: Vec<&str> = f.arguments.iter().map(|a| a.column.as_str()).collect();
    assert_eq!(columns, ["Price", "Rate"]);
    choose(&mut h, "rate (number)", "Value");
    type_into(&mut h, "Value of rate", "0.25");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"]["arguments"],
        json!([{"column": "Price"}, {"value": 0.25}])
    );
    assert_eq!(values(&mut h, "Net"), [json!(7.5), json!(15)]);
}

#[test]
fn split_by_number_of_characters_and_its_gear() {
    let mut h = opened_with("en-US", prices);
    preview(&mut h);
    pick(&mut h, &["Code"]);
    click(&mut h, "Split column");
    click(&mut h, "By number of characters");
    click(&mut h, "OK");
    assert_eq!(values(&mut h, "Code.2"), [json!("75"), json!("10")]);
    let step = last_step(&h);
    let before = draft(&h);
    gear(&mut h, &step);
    type_into(&mut h, "Number of characters", "3");
    ok_rewrites(&mut h, &step, &before);
    assert_eq!(values(&mut h, "Code.1"), [json!("FR7"), json!("DE1")]);
}

#[test]
fn group_by_takes_several_aggregations_and_its_gear_reopens_them() {
    let mut h = opened("en-US");
    preview(&mut h);
    pick(&mut h, &["City"]);
    click(&mut h, "Group by");
    click(&mut h, "Add aggregation");
    if let Some(e) = h.state_mut().cmd.pq.as_mut()
        && let Some(Form::Group { aggs }) = e.form.as_mut()
    {
        assert_eq!(aggs.len(), 2);
        aggs[1].name = "Total".into();
        aggs[1].column = "Qty".into();
    }
    steps(&mut h, 2);
    click(&mut h, "OK");
    assert_eq!(values(&mut h, "Count"), [json!(2), json!(1)]);
    assert_eq!(values(&mut h, "Total"), [json!(11), json!(1)]);
    let step = last_step(&h);
    let before = draft(&h);
    gear(&mut h, &step);
    click(&mut h, "Remove aggregation 1");
    let settings = ok_rewrites(&mut h, &step, &before);
    assert_eq!(
        settings["aggregations"],
        json!([{"name": "Total", "op": "sum", "column": "Qty"}])
    );
}

#[test]
fn go_to_column_picks_it_and_brings_it_into_view() {
    let mut h = opened_with("en-US", || {
        let names: Vec<String> = (1..=14)
            .map(|i| format!("\"A column with a long name, number {i}\""))
            .collect();
        session_of(&format!(
            "let Source = #table({{{}}}, {{{{1..14}}}}) in Source",
            names.join(", ")
        ))
    });
    preview(&mut h);
    let screen = h.ctx.content_rect();
    let x = |h: &Harness<'_, App>| {
        h.get_by_label("A column with a long name, number 12")
            .rect()
            .center()
            .x
    };
    assert!(x(&h) > screen.max.x, "out of view");
    last(&mut h, "View");
    click(&mut h, "Go to column");
    // the list's item: the header of the same name is still out of view
    let item = h
        .get_all_by_label("A column with a long name, number 12")
        .find(|n| screen.contains(n.rect().center()));
    item.expect("the column is listed").click();
    steps(&mut h, 30);
    assert_eq!(editor(&h).columns, ["A column with a long name, number 12"]);
    let at = h
        .get_all_by_label("A column with a long name, number 12")
        .last()
        .unwrap()
        .rect()
        .center()
        .x;
    assert!(screen.min.x < at && at < screen.max.x, "{at}");
}
