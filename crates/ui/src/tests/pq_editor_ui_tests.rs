//! Home › Transform data, the Power Query editor, through the accessibility tree (egui_kittest,
//! no GPU), on an engine session (ROADMAP M11 lot 12): the queries listed by `query.list`, the
//! applied steps, the preview at a step (`query.preview {step}`), the transform buttons and forms
//! adding steps (`query.apply_step`), the formula bar (`query.edit_step`), renaming and deleting
//! a step, Close & Apply (`query.apply`, one undo step), and the Navigator's Transform data;
//! the Advanced editor, the column headers' type and filter menus, new, duplicated, referenced,
//! renamed and deleted queries, and the question asked before changes are discarded.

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
use crate::registry::Tab as RTab;
use crate::shell::Caps;

const SALES: &str = "let\n    // typed in\n    Source = #table(type table [Product = text, Qty = Int64.Type, City = text], {{\"Bike\", 2, \"Paris\"}, {\"Car\", 1, \"Lyon\"}, {\"Pen\", 9, \"Paris\"}}),\n    Kept = Table.SelectRows(Source, each [Qty] > 0)\nin\n    Kept";

/// Table Sales loaded by a two-step query, shared query Cities.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        ("table.import", json!({"name": "Sales", "m": SALES})),
        (
            "expression.add",
            json!({"name": "Cities", "expression": "#table(type table [City = text, Country = text], {{\"Paris\", \"FR\"}, {\"Lyon\", \"FR\"}})"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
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
    h
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    steps(h, 3);
}

/// A click on preview column header `label` (drawn after the queries list).
fn header(h: &mut Harness<'_, App>, label: &str) {
    h.get_all_by_label(label).last().expect("the header").click();
    steps(h, 3);
}

fn type_into(h: &mut Harness<'_, App>, label: &str, text: &str) {
    // a one-line or a multiline field
    let field = |role: Role, name: Option<String>| {
        matches!(role, Role::TextInput | Role::MultilineTextInput) && name.as_deref() == Some(label)
    };
    h.get_by(|n| field(n.role(), n.label())).click();
    steps(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| field(n.role(), n.label())).type_text(text);
    steps(h, 2);
}

fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

fn count_sent(h: &Harness<'_, App>, id: &str) -> usize {
    h.state().sent.iter().filter(|c| c.id == id).count()
}

/// No query changed and no change was refused: what is typed in the formula bar is previewed only
/// (`query.edit_step` alone changes nothing, `pq_live`).
fn nothing_applied(h: &Harness<'_, App>) {
    let e = editor(h);
    assert!(!e.has_changes(), "a query changed");
    assert_eq!(e.problem, None, "a change was refused");
}

fn until(h: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
    for _ in 0..400 {
        if done(h.state()) {
            steps(h, 2);
            return;
        }
        h.step();
    }
    panic!("never: {what}");
}

fn editor(h: &Harness<'_, App>) -> crate::pq_editor::Editor {
    h.state().cmd.pq.clone().expect("the editor is open")
}

/// The preview's column names, once it is read.
pub(super) fn preview_columns(h: &mut Harness<'_, App>) -> Vec<String> {
    until(h, "the preview", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| !e.busy && matches!(e.preview, Some(Ok(_))))
    });
    match &editor(h).preview {
        Some(Ok(p)) => p.columns.iter().map(|c| c.0.clone()).collect(),
        other => panic!("{other:?}"),
    }
}

fn step_names(h: &Harness<'_, App>) -> Vec<String> {
    let e = editor(h);
    e.selected
        .and_then(|i| e.queries.get(i))
        .and_then(|q| q.steps.clone())
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.name)
        .collect()
}

fn table_columns(h: &Harness<'_, App>, table: &str) -> Vec<String> {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/tables").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .find(|t| t["name"] == table)
        .and_then(|t| t["columns"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|c| c["name"].as_str().map(str::to_string))
        .collect()
}

/// Opens the editor with Home › Transform data, on Sales at its last step.
pub(super) fn opened(lang: &str, button: &str) -> Harness<'static, App> {
    let mut h = app(lang);
    click(&mut h, button);
    assert_eq!(count_sent(&h, "query.list"), 1);
    until(&mut h, "the steps", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.step.is_some())
    });
    h
}

#[test]
fn transform_data_lists_the_queries_their_steps_and_previews_the_last_step() {
    let mut h = opened("en-US", "Transform data");
    let e = editor(&h);
    let names: Vec<&str> = e.queries.iter().map(|q| q.name.as_str()).collect();
    assert_eq!(names, ["Sales", "Cities"]);
    assert_eq!(e.selected, Some(0));
    assert_eq!(step_names(&h), ["Source", "Kept"]);
    assert_eq!(e.step.as_deref(), Some("Kept"));
    assert_eq!(e.formula, "Table.SelectRows(Source, each [Qty] > 0)");
    assert_eq!(preview_columns(&mut h), ["Product", "Qty", "City"]);
    assert_eq!(last_sent(&h, "query.preview").unwrap()["step"], "Kept");
    h.get_by_label("Applied steps");
    h.get_by_label("Pen");
    // another query: its steps are read
    click(&mut h, "Cities");
    until(&mut h, "Cities' step", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| e.step.as_deref() == Some("Source"))
    });
    assert_eq!(preview_columns(&mut h), ["City", "Country"]);
}

/// The editor holds every preview read: a frame draws the state the app holds, not a copy.
#[test]
fn a_frame_does_not_copy_the_editor() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    let queries = |h: &Harness<'_, App>| h.state().cmd.pq.as_ref().unwrap().queries.as_ptr();
    let before = queries(&h);
    h.step();
    assert_eq!(queries(&h), before);
}

#[test]
fn a_click_on_a_step_previews_the_query_at_it() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    let before = count_sent(&h, "query.preview");
    click(&mut h, "Source");
    assert_eq!(count_sent(&h, "query.preview"), before + 1);
    assert_eq!(last_sent(&h, "query.preview").unwrap()["step"], "Source");
    assert!(editor(&h).formula.starts_with("#table(type table"));
    preview_columns(&mut h);
}

#[test]
fn remove_columns_adds_a_step_after_the_one_shown() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    // a transform needs a column picked first
    assert!(h.get_by_label("Remove columns").accesskit_node().is_disabled());
    click(&mut h, "City");
    assert_eq!(editor(&h).columns, ["City"]);
    click(&mut h, "Remove columns");
    let p = last_sent(&h, "query.apply_step").expect("Remove columns runs query.apply_step");
    assert_eq!(p["step"], json!({"kind": "remove_columns", "columns": ["City"]}));
    assert_eq!(p["after"], "Kept");
    assert_eq!(preview_columns(&mut h), ["Product", "Qty"]);
    assert_eq!(step_names(&h), ["Source", "Kept", "Removed Columns"]);
    assert_eq!(editor(&h).step.as_deref(), Some("Removed Columns"));
    assert!(editor(&h).queries[0].changed());
    // nothing written yet
    assert_eq!(table_columns(&h, "Sales"), ["Product", "Qty", "City"]);
}

#[test]
fn filter_rows_asks_its_comparison_and_value() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Qty");
    click(&mut h, "Filter rows");
    assert!(matches!(
        editor(&h).form,
        Some(crate::pq_editor::Form::Filter { .. })
    ));
    type_into(&mut h, "Value", "2");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").expect("OK runs query.apply_step");
    // a number for a number column
    assert_eq!(
        p["step"],
        json!({"kind": "filter_rows", "column": "Qty", "op": "equals", "value": 2.0})
    );
    preview_columns(&mut h);
    assert_eq!(step_names(&h).last().map(String::as_str), Some("Filtered Rows"));
    match &editor(&h).preview {
        Some(Ok(p)) => assert_eq!(p.rows.len(), 1),
        other => panic!("{other:?}"),
    }
    assert!(editor(&h).form.is_none());
}

#[test]
fn rename_change_type_and_sort_columns() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Product");
    click(&mut h, "Rename column");
    type_into(&mut h, "New name", "Item");
    click(&mut h, "OK");
    assert_eq!(preview_columns(&mut h), ["Item", "Qty", "City"]);
    click(&mut h, "Qty");
    click(&mut h, "Change type");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "change_type", "columns": [{"column": "Qty", "type": "text"}]})
    );
    preview_columns(&mut h);
    click(&mut h, "Item");
    click(&mut h, "Sort descending");
    preview_columns(&mut h);
    assert_eq!(
        step_names(&h),
        ["Source", "Kept", "Renamed Columns", "Changed Type", "Sorted Rows"]
    );
    match &editor(&h).preview {
        Some(Ok(p)) => assert_eq!(p.rows[0][0], json!("Pen")),
        other => panic!("{other:?}"),
    }
}

#[test]
fn group_by_merge_and_append_use_their_forms() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "City");
    click(&mut h, "Merge queries");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(p["step"]["kind"], "merge");
    assert_eq!(p["step"]["other"], "Cities");
    assert_eq!(preview_columns(&mut h), ["Product", "Qty", "City", "Cities"]);
    header(&mut h, "Cities");
    click(&mut h, "Expand column");
    // the nested columns read from the data, all ticked; City unticked
    until(&mut h, "the nested columns", |a| {
        matches!(
            a.cmd.pq.as_ref().and_then(|e| e.form.as_ref()),
            Some(crate::pq_editor::Form::Expand { names: Some(Ok(l)), .. }) if l.len() == 2
        )
    });
    let p = last_sent(&h, "query.expand_columns").expect("Expand reads the nested columns");
    assert_eq!(p["column"], "Cities");
    assert!(h.query_by_label("(Select all columns)").is_some());
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some("City"))
        .click();
    steps(&mut h, 3);
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(p["step"]["columns"], json!(["Country"]));
    assert_eq!(p["step"]["record"], false);
    assert_eq!(
        preview_columns(&mut h),
        ["Product", "Qty", "City", "Cities.Country"]
    );
    click(&mut h, "City");
    click(&mut h, "Group by");
    click(&mut h, "OK");
    assert_eq!(preview_columns(&mut h), ["City", "Count"]);
    click(&mut h, "Append queries");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(p["step"], json!({"kind": "append", "others": ["Cities"]}));
    preview_columns(&mut h);
    assert_eq!(
        step_names(&h)[2..],
        [
            "Merged Queries",
            "Expanded Cities",
            "Grouped Rows",
            "Appended Query"
        ]
    );
}

#[test]
fn the_formula_bar_edits_the_step_shown() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    type_into(
        &mut h,
        "Formula of the step",
        "Table.SelectRows(Source, each [Qty] > 5)",
    );
    click(&mut h, "Apply formula");
    let p = last_sent(&h, "query.edit_step").expect("Apply formula runs query.edit_step");
    assert_eq!(p["step"], "Kept");
    assert_eq!(p["formula"], "Table.SelectRows(Source, each [Qty] > 5)");
    preview_columns(&mut h);
    match &editor(&h).preview {
        Some(Ok(p)) => assert_eq!(p.rows.len(), 1),
        other => panic!("{other:?}"),
    }
    // the rest of the text is the user's
    assert_eq!(editor(&h).queries[0].draft, SALES.replace("> 0)", "> 5)"));
}

#[test]
fn rename_and_delete_a_step() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Rename step");
    type_into(&mut h, "New step name", "Positive");
    click(&mut h, "Rename");
    let p = last_sent(&h, "query.edit_step").unwrap();
    assert_eq!(p["new_name"], "Positive");
    preview_columns(&mut h);
    assert_eq!(step_names(&h), ["Source", "Positive"]);
    click(&mut h, "Delete step");
    let p = last_sent(&h, "query.remove_step").expect("Delete step runs query.remove_step");
    assert_eq!(p["step"], "Positive");
    preview_columns(&mut h);
    assert_eq!(step_names(&h), ["Source"]);
    // one step left: it cannot go
    assert!(h.get_by_label("Delete step").accesskit_node().is_disabled());
    click(&mut h, "Insert step after");
    preview_columns(&mut h);
    assert_eq!(step_names(&h), ["Source", "Custom"]);
    assert_eq!(editor(&h).formula, "Source");
}

#[test]
fn close_and_apply_writes_the_query_back_in_one_undo_step() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "City");
    click(&mut h, "Remove columns");
    preview_columns(&mut h);
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").expect("Close & Apply runs query.apply");
    assert_eq!(
        p["queries"].as_array().map(Vec::len),
        Some(1),
        "only the changed query: {p}"
    );
    assert_eq!(p["queries"][0]["name"], "Sales");
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
    until(&mut h, "the table follows its query", |a| {
        a.loaded.as_ref().is_some_and(|l| {
            l.snap
                .pointer("/model/tables/0/columns")
                .and_then(Value::as_array)
                .is_some_and(|c| c.len() == 2)
        })
    });
    assert_eq!(table_columns(&h, "Sales"), ["Product", "Qty"]);
    assert_eq!(count_sent(&h, "query.apply"), 1);
}

/// A query somebody else changed while the window was open is replaced only once the window said so.
#[test]
fn a_query_changed_meanwhile_is_not_replaced_unseen() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "City");
    click(&mut h, "Remove columns");
    preview_columns(&mut h);
    let theirs = r##"#table({"Product"}, {{"Bike"}})"##;
    let call = crate::actions::Call {
        id: "partition.set",
        params: json!({"table": "Sales", "expression": theirs}),
    };
    h.state_mut().run(call, crate::app::Then::Nothing);
    steps(&mut h, 4);
    click(&mut h, "Close & Apply");
    until(&mut h, "the window says so", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.clash)
    });
    assert!(
        h.query_by_label_contains("Someone else changed a query")
            .is_some()
    );
    assert_eq!(table_columns(&h, "Sales").len(), 3, "nothing was applied");
    click(&mut h, "Close & Apply");
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
    until(&mut h, "the table follows", |a| {
        let snap = a
            .loaded
            .as_ref()
            .map(|l| l.snap.pointer("/model/tables/0/columns").cloned());
        snap.flatten()
            .is_some_and(|c| c.as_array().map(Vec::len) == Some(2))
    });
}

#[test]
fn the_navigators_transform_data_opens_the_items_as_new_queries() {
    let dir = crate::tempdir::TempDir::new("ui-pq");
    std::fs::write(dir.join("stock.csv"), "Item,Count\nBike,4\nCar,2\n").unwrap();
    let mut h = app("en-US");
    click(&mut h, "Get data");
    // the ribbon's Transform data out of the way
    h.state_mut().ribbon_tab = RTab::Insert;
    steps(&mut h, 2);
    click(&mut h, "Text/CSV");
    type_into(&mut h, "File path", &dir.join("stock.csv").display().to_string());
    click(&mut h, "Connect");
    until(&mut h, "the item", |a| {
        a.cmd
            .get_data
            .as_ref()
            .and_then(|d| d.nav.as_ref())
            .is_some_and(|n| n.checked.len() == 1)
    });
    click(&mut h, "Transform data");
    assert!(h.state().cmd.get_data.is_none(), "the Navigator closes");
    assert_eq!(count_sent(&h, "source.load"), 0, "nothing is loaded yet");
    until(&mut h, "the new query's step", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.step.is_some())
    });
    let e = editor(&h);
    let q = e.selected.and_then(|i| e.queries.get(i)).unwrap();
    assert_eq!(q.name, "stock");
    assert_eq!(q.source, "new");
    assert_eq!(preview_columns(&mut h), ["Item", "Count"]);
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").unwrap();
    assert_eq!(p["queries"][0]["name"], "stock");
    assert!(p["data_root"].as_str().is_some());
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
    until(&mut h, "the table is loaded", |a| {
        a.loaded.as_ref().is_some_and(|l| {
            l.snap
                .pointer("/model/tables")
                .and_then(Value::as_array)
                .is_some_and(|t| t.iter().any(|t| t["name"] == "stock"))
        })
    });
}

fn checkbox(h: &mut Harness<'_, App>, label: &str) {
    h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some(label))
        .click();
    steps(h, 3);
}

fn query_names(h: &Harness<'_, App>) -> Vec<String> {
    editor(h).queries.iter().map(|q| q.name.clone()).collect()
}

#[test]
fn the_advanced_editor_shows_the_whole_query_and_takes_it_only_when_it_parses() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Advanced editor");
    assert_eq!(editor(&h).advanced.as_deref(), Some(SALES));
    // a text that does not parse: the error shown, the draft as it was
    type_into(&mut h, "Query M", "let Source = in Source");
    click(&mut h, "Done");
    assert_eq!(
        last_sent(&h, "query.steps").unwrap()["expression"],
        "let Source = in Source"
    );
    until(&mut h, "the check", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy)
    });
    let e = editor(&h);
    assert!(e.problem.is_some(), "the parse error is shown");
    assert!(e.advanced.is_some(), "the Advanced editor stays open");
    assert_eq!(e.queries[0].draft, SALES);
    // a text that parses: taken as the draft, its steps listed
    let m = "let\n    Source = #table({\"A\"}, {{1}, {2}}),\n    Big = Table.SelectRows(Source, each [A] > 1)\nin\n    Big";
    type_into(&mut h, "Query M", m);
    click(&mut h, "Done");
    assert_eq!(preview_columns(&mut h), ["A"]);
    let e = editor(&h);
    assert!(e.advanced.is_none());
    assert_eq!(e.queries[0].draft, m);
    assert_eq!(step_names(&h), ["Source", "Big"]);
    assert!(e.queries[0].changed());
}

/// The editor's Format button (several "Format" labels may be on screen: the editor's is
/// drawn last).
fn click_format(h: &mut Harness<'_, App>, label: &str) {
    h.get_all_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
        .last()
        .expect("a Format button")
        .click();
    steps(h, 3);
}

#[test]
fn format_lays_out_the_advanced_editors_text_and_the_formula() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Advanced editor");
    type_into(&mut h, "Query M", "let a=1, // one\nb=a+1 in b");
    click_format(&mut h, "Format");
    assert_eq!(
        last_sent(&h, "m.format").expect("Format runs m.format")["expression"],
        "let a=1, // one\nb=a+1 in b"
    );
    until(&mut h, "the formatted text", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy)
    });
    let e = editor(&h);
    assert_eq!(
        e.advanced.as_deref(),
        Some("let\n    a = 1, // one\n    b = a + 1\nin\n    b")
    );
    // nothing is taken until Done
    assert_eq!(e.queries[0].draft, SALES);
    assert!(e.problem.is_none());
    // a text that does not parse stays as typed, the error shown
    type_into(&mut h, "Query M", "let a = in a");
    click_format(&mut h, "Format");
    until(&mut h, "the refusal", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy)
    });
    let e = editor(&h);
    assert_eq!(e.advanced.as_deref(), Some("let a = in a"));
    assert!(e.problem.is_some());
    click(&mut h, "Cancel");
    click(&mut h, "Discard");
    // the formula bar: the step's formula formatted, not applied
    type_into(
        &mut h,
        "Formula of the step",
        "Table.SelectRows(Source,each [Qty]>5)",
    );
    click_format(&mut h, "Format");
    until(&mut h, "the formatted formula", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy)
    });
    assert_eq!(editor(&h).formula, "Table.SelectRows(Source, each [Qty] > 5)");
    nothing_applied(&h);
}

/// The labels of an M editor's open completion list.
fn m_list(a: &crate::m_box::MAssist) -> Vec<String> {
    a.completion
        .as_ref()
        .map(|(items, _, _)| items.iter().map(|i| i.label.clone()).collect())
        .unwrap_or_default()
}

/// M11.35: the Advanced editor and the formula bar complete M (the catalogue's functions, the
/// steps, the queries, the preview's columns inside `[ ]`), show the signature of the call
/// being typed and say what the name under the pointer is.
#[test]
fn the_m_editors_complete_sign_and_describe() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Advanced editor");
    type_into(&mut h, "Query M", "let\n    S = Table.SelectR");
    assert_eq!(
        m_list(&editor(&h).m_advanced).first().map(String::as_str),
        Some("Table.SelectRows")
    );
    assert!(
        h.query_all_by_label("function").next().is_some(),
        "the list says what each item is"
    );
    h.key_press(Key::Enter);
    steps(&mut h, 3);
    let e = editor(&h);
    assert_eq!(e.advanced.as_deref(), Some("let\n    S = Table.SelectRows("));
    assert!(e.m_advanced.completion.is_none());
    // the signature of the call being typed
    assert!(
        h.query_by_label("Table.SelectRows(table, condition)").is_some(),
        "the signature shows"
    );
    // the preview's columns inside [ ], the window's queries, Esc closes the list
    type_into(&mut h, "Query M", "let\n    S = Table.SelectRows(Sales, each [Q");
    assert_eq!(m_list(&editor(&h).m_advanced), vec!["Qty"]);
    h.key_press(Key::Tab);
    steps(&mut h, 3);
    assert_eq!(
        editor(&h).advanced.as_deref(),
        Some("let\n    S = Table.SelectRows(Sales, each [Qty]")
    );
    type_into(&mut h, "Query M", "let\n    S = Cit");
    assert_eq!(m_list(&editor(&h).m_advanced), vec!["Cities"]);
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    assert!(editor(&h).m_advanced.completion.is_none());
    assert!(
        editor(&h).advanced.is_some(),
        "Esc closes the list, not the editor"
    );
    // what the name under the pointer is
    type_into(&mut h, "Query M", "Table.RowCount(Sales)");
    let r = h
        .get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some("Query M"))
        .rect();
    h.hover_at(r.left_top() + egui::vec2(12.0, 10.0));
    steps(&mut h, 2);
    assert!(
        h.query_by_label("Table.RowCount(table)").is_some(),
        "the hover shows the signature"
    );
    click(&mut h, "Cancel");
    click(&mut h, "Discard");
    // the formula bar: the steps before the one shown, the signature
    type_into(&mut h, "Formula of the step", "Table.SelectRows(Sou");
    let e = editor(&h);
    assert_eq!(m_list(&e.m_formula).first().map(String::as_str), Some("Source"));
    h.key_press(Key::Enter);
    steps(&mut h, 3);
    assert_eq!(editor(&h).formula, "Table.SelectRows(Source");
    type_into(&mut h, "Formula of the step", "Text.Upper(");
    assert!(h.query_by_label("Text.Upper(text, optional culture)").is_some());
    nothing_applied(&h);
}

#[test]
fn a_column_headers_type_menu_changes_its_type() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Change type of Qty");
    click(&mut h, "Text");
    let p = last_sent(&h, "query.apply_step").expect("the type menu runs query.apply_step");
    assert_eq!(
        p["step"],
        json!({"kind": "change_type", "columns": [{"column": "Qty", "type": "text"}]})
    );
    assert_eq!(p["after"], "Kept");
    preview_columns(&mut h);
    assert_eq!(step_names(&h).last().map(String::as_str), Some("Changed Type"));
}

#[test]
fn a_column_headers_filter_menu_lists_its_values_and_filters_by_them() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Filter City");
    let p = last_sent(&h, "query.preview").unwrap();
    assert_eq!(p["limit"], 1000, "the values of the first 1000 rows");
    assert_eq!(p["step"], "Kept");
    until(&mut h, "the values", |a| {
        a.cmd
            .pq
            .as_ref()
            .and_then(|e| e.filter.as_ref())
            .is_some_and(|f| matches!(f.values, Some(Ok(_))))
    });
    let f = editor(&h).filter.unwrap();
    let values: Vec<Value> = match f.values {
        Some(Ok(v)) => v.into_iter().map(|x| x.0).collect(),
        other => panic!("{other:?}"),
    };
    assert_eq!(values, [json!("Lyon"), json!("Paris")]);
    checkbox(&mut h, "Lyon");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").expect("OK runs query.apply_step");
    assert_eq!(
        p["step"],
        json!({"kind": "filter_values", "column": "City", "values": ["Paris"], "exclude": false})
    );
    preview_columns(&mut h);
    match &editor(&h).preview {
        Some(Ok(p)) => assert_eq!(p.rows.len(), 2),
        other => panic!("{other:?}"),
    }
    assert!(editor(&h).filter.is_none());
    // Text filters › begins with… asks its value, as Filter rows does
    click(&mut h, "Filter Product");
    click(&mut h, "Text filters");
    click(&mut h, "begins with…");
    match editor(&h).form {
        Some(crate::pq_editor::Form::Filter { column, op, .. }) => {
            assert_eq!(column, "Product");
            assert_eq!(crate::pq_editor::OPS[op].0, "begins_with");
        }
        other => panic!("{other:?}"),
    }
    assert!(editor(&h).filter.is_none());
    type_into(&mut h, "Value", "B");
    click(&mut h, "OK");
    let p = last_sent(&h, "query.apply_step").unwrap();
    assert_eq!(
        p["step"],
        json!({"kind": "filter_rows", "column": "Product", "op": "begins_with", "value": "B"})
    );
}

#[test]
fn new_duplicate_and_reference_queries_join_the_drafts() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Duplicate");
    let p = last_sent(&h, "query.new").expect("Duplicate runs query.new");
    assert_eq!(p["kind"], "duplicate");
    assert_eq!(p["of"], "Sales");
    assert_eq!(p["expression"], SALES);
    preview_columns(&mut h);
    assert_eq!(query_names(&h), ["Sales", "Cities", "Sales (2)"]);
    assert_eq!(editor(&h).selected, Some(2));
    // the queries list's entry (the window is drawn over the Data pane)
    h.get_all_by_label("Sales").last().expect("Sales").click();
    steps(&mut h, 3);
    preview_columns(&mut h);
    click(&mut h, "Reference");
    preview_columns(&mut h);
    let e = editor(&h);
    assert_eq!(e.queries[3].name, "Sales (3)");
    assert_eq!(e.queries[3].draft, "let\n    Source = Sales\nin\n    Source");
    click(&mut h, "New query");
    assert_eq!(last_sent(&h, "query.new").unwrap()["kind"], "blank");
    until(&mut h, "the blank query", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.queries.len() == 5 && !e.busy)
    });
    assert_eq!(editor(&h).queries[4].name, "Query1");
    // nothing in the model until Close & Apply
    assert_eq!(count_sent(&h, "query.apply"), 0);
    assert!(editor(&h).has_changes());
}

#[test]
fn rename_and_delete_queries_in_the_drafts_then_close_and_apply_once() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Rename query");
    type_into(&mut h, "New query name", "Orders");
    click(&mut h, "Rename");
    let p = last_sent(&h, "query.rename").expect("Rename runs query.rename");
    assert_eq!(p["name"], "Sales");
    assert_eq!(p["new_name"], "Orders");
    assert_eq!(p["queries"].as_array().map(Vec::len), Some(2));
    until(&mut h, "the rename", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.queries[0].name == "Orders")
    });
    assert!(editor(&h).queries[0].renamed());
    // Cities from its context menu: asked first
    h.get_by_label("Cities").click_secondary();
    steps(&mut h, 3);
    // the context menu's entry (drawn last)
    header(&mut h, "Delete query");
    assert_eq!(editor(&h).confirm, Some(crate::pq_editor::Confirm::Delete(1)));
    assert_eq!(query_names(&h), ["Orders", "Cities"]);
    click(&mut h, "Keep it");
    assert!(editor(&h).confirm.is_none());
    h.get_by_label("Cities").click_secondary();
    steps(&mut h, 3);
    header(&mut h, "Delete query");
    click(&mut h, "Delete");
    assert_eq!(query_names(&h), ["Orders"]);
    assert_eq!(editor(&h).removed, ["Cities"]);
    preview_columns(&mut h);
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").expect("Close & Apply runs query.apply");
    assert_eq!(p["renamed"], json!([{"name": "Sales", "new_name": "Orders"}]));
    assert_eq!(p["removed"], json!(["Cities"]));
    assert_eq!(p["queries"], json!([]));
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
    until(&mut h, "the table is renamed", |a| {
        a.loaded
            .as_ref()
            .is_some_and(|l| l.snap.pointer("/model/tables/0/name") == Some(&json!("Orders")))
    });
    assert_eq!(count_sent(&h, "query.apply"), 1);
}

#[test]
fn closing_with_changes_asks_first() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "City");
    click(&mut h, "Remove columns");
    preview_columns(&mut h);
    click(&mut h, "Discard changes");
    assert_eq!(editor(&h).confirm, Some(crate::pq_editor::Confirm::Close));
    click(&mut h, "Keep editing");
    assert!(editor(&h).confirm.is_none());
    assert!(editor(&h).queries[0].changed(), "the draft is kept");
    click(&mut h, "Discard changes");
    click(&mut h, "Discard");
    assert!(h.state().cmd.pq.is_none());
    assert_eq!(count_sent(&h, "query.apply"), 0);
    // without changes, Close closes at once
    click(&mut h, "Transform data");
    until(&mut h, "the steps", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.step.is_some())
    });
    click(&mut h, "Close");
    assert!(h.state().cmd.pq.is_none());
}

#[test]
fn the_editor_speaks_french() {
    let mut h = opened("fr-FR", "Transformer les données");
    preview_columns(&mut h);
    h.get_by_label("Étapes appliquées");
    h.get_by_label("Fermer");
    h.get_by_label("Supprimer les colonnes");
    h.get_by_label("Renommer l'étape");
    h.get_by_label("Éditeur avancé");
    assert!(h.get_all_by_label("Mettre en forme").next().is_some());
    h.get_by_label("Nouvelle requête");
    h.get_by_label("Dupliquer");
    h.get_by_label("Filtrer City");
    h.get_by_label("Modifier le type de Qty");
}

/// Opens the editor's View tab (its label is also the main ribbon's: the editor's is drawn last).
fn view_tab(h: &mut Harness<'_, App>) {
    header(h, "View");
    assert_eq!(editor(h).tab, crate::pq_editor::EditorTab::View);
}

fn profiled(h: &mut Harness<'_, App>) -> crate::pq_editor::Profile {
    until(h, "the profile", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| matches!(e.profiled, Some(Ok(_))))
    });
    match editor(h).profiled {
        Some(Ok(p)) => p,
        other => panic!("{other:?}"),
    }
}

#[test]
fn view_column_quality_and_distribution_profile_each_column_under_its_header() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    view_tab(&mut h);
    assert_eq!(count_sent(&h, "query.profile"), 0, "profiling is off at first");
    click(&mut h, "Column quality");
    let p = last_sent(&h, "query.profile").expect("Column quality runs query.profile");
    assert_eq!(p["step"], "Kept");
    assert_eq!(p["full"], false);
    assert!(p.get("column").is_none());
    let pr = profiled(&mut h);
    assert_eq!(pr.rows, 3);
    let qty = pr.columns.iter().find(|c| c.name == "Qty").expect("Qty");
    assert_eq!((qty.valid, qty.error, qty.empty), (1.0, 0.0, 0.0));
    h.get_by_label("Quality of Qty: Valid 100%, Error 0%, Empty 0%");
    assert!(h.query_by_label_contains("Distribution of Qty").is_none());
    click(&mut h, "Column distribution");
    profiled(&mut h);
    // Paris twice, Lyon once
    h.get_by_label("Distribution of City: 2 distinct, 1 unique");
    // another step: profiled again
    let before = count_sent(&h, "query.profile");
    click(&mut h, "Source");
    assert_eq!(count_sent(&h, "query.profile"), before + 1);
    assert_eq!(last_sent(&h, "query.profile").unwrap()["step"], "Source");
    // both off: no profile
    click(&mut h, "Column quality");
    click(&mut h, "Column distribution");
    assert!(editor(&h).profiled.is_none());
    assert!(h.query_by_label_contains("Quality of").is_none());
}

#[test]
fn view_column_profile_shows_the_picked_columns_statistics_in_a_bottom_pane() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    view_tab(&mut h);
    click(&mut h, "Column profile");
    profiled(&mut h);
    h.get_by_label("Click a column header to see its profile.");
    header(&mut h, "Qty");
    let p = last_sent(&h, "query.profile").unwrap();
    assert_eq!(p["column"], "Qty");
    let pr = profiled(&mut h);
    let stats = &pr.column.expect("the column profile")["statistics"];
    assert_eq!(stats["max"], 9.0);
    h.get_by_label("Column statistics · Qty");
    h.get_by_label("Value distribution");
    h.get_by_label("Standard deviation");
}

#[test]
fn profiling_reads_the_top_1000_rows_until_the_entire_data_set_is_asked() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    view_tab(&mut h);
    click(&mut h, "Column quality");
    profiled(&mut h);
    click(&mut h, "Profile the entire data set");
    assert_eq!(last_sent(&h, "query.profile").unwrap()["full"], true);
    profiled(&mut h);
    // the status line under the preview switches back
    click(&mut h, "Column profiling based on the entire data set");
    assert_eq!(last_sent(&h, "query.profile").unwrap()["full"], false);
    profiled(&mut h);
    h.get_by_label("Column profiling based on top 1000 rows");
}

#[test]
fn the_column_profile_command_opens_the_editor_with_profiling_on() {
    let mut h = app("en-US");
    assert!(crate::pq_editor::intercept(
        h.state_mut(),
        "query.profile",
        &json!({})
    ));
    until(&mut h, "the steps", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.step.is_some())
    });
    let e = editor(&h);
    assert_eq!(e.tab, crate::pq_editor::EditorTab::View);
    assert!(e.quality && e.distribution && e.profile);
    profiled(&mut h);
    // a call with its values is the command's, not the window's
    assert!(!crate::pq_editor::intercept(
        h.state_mut(),
        "query.profile",
        &json!({"name": "Sales"})
    ));
}

#[test]
fn the_view_tab_speaks_french() {
    let mut h = opened("fr-FR", "Transformer les données");
    preview_columns(&mut h);
    header(&mut h, "Affichage");
    click(&mut h, "Qualité de colonne");
    profiled(&mut h);
    h.get_by_label("Qualité de Qty : Valide 100 %, Erreur 0 %, Vide 0 %");
    h.get_by_label("Profiler l'ensemble du jeu de données");
    h.get_by_label("Profilage de colonne basé sur les 1000 premières lignes");
    h.get_by_label("Distribution de colonne");
    h.get_by_label("Profil de colonne");
    h.get_by_label("Modifications de l'étape");
}

fn graph(h: &mut Harness<'_, App>) -> crate::pq_deps::Graph {
    until(h, "the dependencies", |a| {
        a.cmd
            .pq
            .as_ref()
            .and_then(|e| e.deps.as_ref())
            .is_some_and(|d| matches!(d.graph, Some(Ok(_))))
    });
    match editor(h).deps.and_then(|d| d.graph) {
        Some(Ok(g)) => g,
        other => panic!("{other:?}"),
    }
}

fn zoom(h: &Harness<'_, App>) -> f32 {
    editor(h).deps.expect("the dependencies view").zoom
}

#[test]
fn view_query_dependencies_draws_the_queries_and_the_tables_they_load() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    view_tab(&mut h);
    assert_eq!(count_sent(&h, "query.dependencies"), 0);
    click(&mut h, "Query dependencies");
    let p = last_sent(&h, "query.dependencies").expect("the button runs query.dependencies");
    let names: Vec<&str> = p["queries"]
        .as_array()
        .expect("the drafts")
        .iter()
        .filter_map(|q| q["name"].as_str())
        .collect();
    assert!(names.contains(&"Sales") && names.contains(&"Cities"), "{p}");
    let g = graph(&mut h);
    assert!(
        g.edges
            .iter()
            .any(|&(a, b)| g.nodes[a].name == "Sales" && g.nodes[b].kind == "model_table"),
        "{g:?}"
    );
    h.get_by_label("Query (loaded) Sales");
    h.get_by_label("Model table Sales");
    h.get_by_label("Query Cities");
    // zoom and fit
    let fitted = zoom(&h);
    click(&mut h, "Zoom in");
    assert!(zoom(&h) > fitted);
    click(&mut h, "Zoom out");
    click(&mut h, "Zoom out");
    assert!(zoom(&h) < fitted);
    click(&mut h, "Fit");
    assert!((zoom(&h) - fitted).abs() < 0.01, "{} {fitted}", zoom(&h));
    // closed: back to the preview
    click(&mut h, "Close dependencies");
    assert!(editor(&h).deps.is_none());
    h.get_by_label("Applied steps");
}

#[test]
fn the_query_dependencies_command_opens_the_editor_on_the_diagram() {
    let mut h = app("en-US");
    assert!(crate::pq_editor::intercept(
        h.state_mut(),
        "query.dependencies",
        &json!({})
    ));
    let g = graph(&mut h);
    assert!(g.nodes.iter().any(|n| n.name == "Cities"), "{g:?}");
    assert_eq!(editor(&h).tab, crate::pq_editor::EditorTab::View);
    // a call with its queries is the command's, not the window's
    assert!(!crate::pq_editor::intercept(
        h.state_mut(),
        "query.dependencies",
        &json!({"queries": []})
    ));
}

#[test]
fn the_dependencies_view_speaks_french() {
    let mut h = opened("fr-FR", "Transformer les données");
    preview_columns(&mut h);
    header(&mut h, "Affichage");
    click(&mut h, "Dépendances de requête");
    graph(&mut h);
    h.get_by_label("Requête (chargée) Sales");
    h.get_by_label("Table du modèle Sales");
    h.get_by_label("Zoom avant");
    h.get_by_label("Ajuster");
    h.get_by_label("Fermer les dépendances");
}

#[test]
fn the_ribbon_groups_icon_buttons_in_one_band() {
    // as the main ribbon: small icon buttons stacked in columns, big ones for the main actions,
    // every button in one band of the ribbon's height (no wrapped rows of text buttons)
    let h = opened("en-US", "Transform data");
    let r = |l: &str| h.get_by_label(l).rect();
    let (remove, keep, rename) = (r("Remove columns"), r("Keep columns"), r("Rename column"));
    assert!((remove.min.x - keep.min.x).abs() < 1.0, "{remove:?} {keep:?}");
    assert!(keep.min.y > remove.max.y - 1.0 && rename.min.y > keep.max.y - 1.0);
    let close = r("Close");
    assert!(
        close.height() > 2.0 * remove.height(),
        "Close is a big button: {close:?}"
    );
    let labels = [
        "Close",
        "Advanced editor",
        "Change type",
        "Filter rows",
        "Remove duplicates",
        "Group by",
        "Append queries",
        "Pivot column",
        "Custom column",
    ];
    let top = labels.iter().map(|l| r(l).min.y).fold(f32::MAX, f32::min);
    let bottom = labels.iter().map(|l| r(l).max.y).fold(f32::MIN, f32::max);
    assert!(bottom - top <= crate::widgets::RIBBON_H, "{top} {bottom}");
    // each group has its name under its buttons, as in the main window
    let name = r("Rows (group)");
    assert!(name.min.y >= bottom - 1.0, "{name:?} {bottom}");
}

#[test]
fn include_in_report_refresh_waits_for_close_and_apply() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    assert!(editor(&h).queries[0].include, "Sales is refreshed");
    h.get_all_by_label("Sales")
        .last()
        .expect("Sales")
        .click_secondary();
    steps(&mut h, 3);
    click(&mut h, "Include in report refresh");
    assert!(!editor(&h).queries[0].include);
    assert_eq!(
        count_sent(&h, "query.set_refresh"),
        0,
        "nothing is applied at once"
    );
    assert!(editor(&h).has_changes());
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").expect("Close & Apply runs query.apply");
    assert_eq!(p["includes"], json!([{"name": "Sales", "include": false}]));
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
    // reopened: the model has it
    click(&mut h, "Transform data");
    until(&mut h, "the queries", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| !e.busy && !e.queries.is_empty())
    });
    assert!(!editor(&h).queries[0].include);
    assert!(!editor(&h).has_changes());
}

#[test]
fn query_groups_and_enable_load_wait_for_close_and_apply() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    let sent = h.state().sent.len();
    // New group, from the list's buttons: in the window only
    click(&mut h, "New group");
    type_into(&mut h, "New group name", "Staging");
    click(&mut h, "OK");
    assert_eq!(editor(&h).groups, ["Staging"]);
    // Sales moved into it from its menu (the queries list's entry, drawn over the Data pane)
    h.get_all_by_label("Sales")
        .last()
        .expect("Sales")
        .click_secondary();
    steps(&mut h, 3);
    header(&mut h, "Move to group");
    header(&mut h, "Staging");
    steps(&mut h, 3);
    assert_eq!(editor(&h).queries[0].group.as_deref(), Some("Staging"));
    assert!(
        h.query_by_label("Staging [1]").is_some(),
        "the group's row counts it"
    );
    assert!(h.query_by_label("Other queries [1]").is_some());
    // Enable load of the shared query Cities
    h.get_by_label("Cities").click_secondary();
    steps(&mut h, 3);
    click(&mut h, "Enable load");
    assert!(editor(&h).queries[1].load);
    // nothing reached the model yet: the changes wait for Close & Apply
    assert!(
        h.state().sent[sent..]
            .iter()
            .all(|c| !c.id.starts_with("query_group.")
                && c.id != "query.set_group"
                && c.id != "query.set_load"),
        "nothing is applied at once"
    );
    assert!(editor(&h).has_changes());
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").expect("Close & Apply runs query.apply");
    assert_eq!(p["groups"], json!([{"op": "add", "folder": "Staging"}]));
    assert_eq!(p["moves"], json!([{"name": "Sales", "group": "Staging"}]));
    assert_eq!(p["loads"], json!([{"name": "Cities", "load": true}]));
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
    assert_eq!(table_columns(&h, "Cities"), ["City", "Country"]);
    // reopened: the model has them; deleting the group waits too, Sales leaves it
    click(&mut h, "Transform data");
    until(&mut h, "the groups", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| e.groups == ["Staging"] && !e.busy)
    });
    h.get_by_label("Staging [1]").click_secondary();
    steps(&mut h, 3);
    header(&mut h, "Delete group");
    assert!(editor(&h).groups.is_empty());
    assert!(editor(&h).queries[0].group.is_none());
    assert_eq!(query_names(&h), ["Sales", "Cities"]);
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").expect("Close & Apply runs query.apply");
    assert_eq!(p["groups"], json!([{"op": "remove", "folder": "Staging"}]));
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
}

#[test]
fn closing_without_applying_drops_the_group_and_load_changes() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "New group");
    type_into(&mut h, "New group name", "Staging");
    click(&mut h, "OK");
    h.get_by_label("Cities").click_secondary();
    steps(&mut h, 3);
    click(&mut h, "Enable load");
    click(&mut h, "Discard changes");
    click(&mut h, "Discard");
    assert!(h.state().cmd.pq.is_none());
    assert_eq!(count_sent(&h, "query.apply"), 0);
    // reopened: the model's groups and load, unchanged
    click(&mut h, "Transform data");
    until(&mut h, "the queries", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.queries.len() == 2 && !e.busy)
    });
    assert!(editor(&h).groups.is_empty());
    assert!(!editor(&h).queries[1].load);
    assert!(!editor(&h).has_changes());
}

#[test]
fn a_french_editor_writes_french_step_names() {
    let mut h = opened("fr-FR", "Transformer les données");
    preview_columns(&mut h);
    click(&mut h, "City");
    click(&mut h, "Supprimer les colonnes");
    let p = last_sent(&h, "query.apply_step").expect("Remove columns runs query.apply_step");
    assert_eq!(p["ui_language"], "fr");
    until(&mut h, "the new step", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| e.step.as_deref() == Some("Colonnes supprimées"))
    });
}

/// A press at `from`, a move in steps and a release at `to` (a drag and drop).
fn drag(h: &mut Harness<'_, App>, from: egui::Pos2, to: egui::Pos2) {
    h.hover_at(from);
    h.step();
    h.event(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Modifiers::NONE,
    });
    h.step();
    for k in 1..=10 {
        h.event(egui::Event::PointerMoved(from + (to - from) * (k as f32 / 10.0)));
        h.step();
    }
    h.event(egui::Event::PointerButton {
        pos: to,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Modifiers::NONE,
    });
    steps(h, 4);
}

fn center(h: &Harness<'_, App>, label: &str) -> egui::Pos2 {
    h.get_all_by_label(label)
        .last()
        .unwrap_or_else(|| panic!("{label}"))
        .rect()
        .center()
}

/// A query dragged onto a group's row joins it, onto Other queries leaves it; a group dragged
/// onto a sibling takes its place, Alt+Shift+arrows and the menu's Move up / Move down do the
/// same by keyboard; Close & Apply writes the order.
#[test]
fn queries_drag_into_groups_and_groups_take_their_order() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    for g in ["Facts", "Lookups"] {
        click(&mut h, "New group");
        type_into(&mut h, "New group name", g);
        click(&mut h, "OK");
    }
    assert_eq!(editor(&h).groups, ["Facts", "Lookups"]);
    let (from, to) = (center(&h, "Sales"), center(&h, "Lookups [0]"));
    drag(&mut h, from, to);
    assert_eq!(editor(&h).queries[0].group.as_deref(), Some("Lookups"));
    let (from, to) = (center(&h, "Lookups [1]"), center(&h, "Facts [0]"));
    drag(&mut h, from, to);
    assert_eq!(editor(&h).groups, ["Lookups", "Facts"]);
    // by keyboard: the focused group's row, Alt+Shift+↓
    h.get_by_label("Lookups [1]").focus();
    h.step();
    h.key_press_modifiers(Modifiers::ALT | Modifiers::SHIFT, Key::ArrowDown);
    steps(&mut h, 3);
    assert_eq!(editor(&h).groups, ["Facts", "Lookups"]);
    // its menu's Move up
    h.get_by_label("Lookups [1]").click_secondary();
    steps(&mut h, 3);
    click(&mut h, "Move up");
    assert_eq!(editor(&h).groups, ["Lookups", "Facts"]);
    // dropped on Other queries, Sales leaves its group
    let (from, to) = (center(&h, "Sales *"), center(&h, "Other queries [1]"));
    drag(&mut h, from, to);
    assert_eq!(editor(&h).queries[0].group, None);
    assert_eq!(
        count_sent(&h, "query_group.order"),
        0,
        "nothing is applied at once"
    );
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").expect("Close & Apply runs query.apply");
    let ops = p["groups"].as_array().unwrap();
    assert_eq!(
        ops.last(),
        Some(&json!({"op": "order", "folder": "Lookups", "position": 0}))
    );
    until(&mut h, "the editor closes", |a| a.cmd.pq.is_none());
    click(&mut h, "Transform data");
    until(&mut h, "the groups", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.groups.len() == 2 && !e.busy)
    });
    assert_eq!(editor(&h).groups, ["Lookups", "Facts"]);
}

/// Cancel in the Advanced editor closes it at once when nothing changed, else asks first.
#[test]
fn cancel_in_the_advanced_editor_asks_before_dropping_its_changes() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    click(&mut h, "Advanced editor");
    click(&mut h, "Cancel");
    assert!(editor(&h).advanced.is_none(), "nothing changed: closed");
    click(&mut h, "Advanced editor");
    type_into(&mut h, "Query M", "let Source = 1 in Source");
    click(&mut h, "Cancel");
    assert!(editor(&h).advanced.is_some(), "asked first");
    assert!(
        h.query_by_label_contains("Discard these changes?").is_some(),
        "the question is in the tree"
    );
    click(&mut h, "Keep editing");
    let e = editor(&h);
    assert_eq!(e.advanced.as_deref(), Some("let Source = 1 in Source"));
    assert!(e.confirm.is_none());
    click(&mut h, "Cancel");
    click(&mut h, "Discard");
    let e = editor(&h);
    assert!(e.advanced.is_none());
    assert!(!e.has_changes(), "the query is as it was");
}

/// Waits for the preview of the step shown, whatever it holds.
fn previewed(h: &mut Harness<'_, App>) -> crate::pq_editor::Editor {
    until(h, "the preview", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy && e.preview.is_some())
    });
    editor(h)
}

#[test]
fn error_values_in_the_preview_show_their_step_row_value_and_a_fix() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    type_into(
        &mut h,
        "Formula of the step",
        "Table.TransformColumnTypes(Source, {{\"Product\", type number}})",
    );
    click(&mut h, "Apply formula");
    let e = previewed(&mut h);
    assert!(last_sent(&h, "query.preview").unwrap()["explain"] == true);
    assert_eq!(e.error_counts, [("Product".to_string(), 3)]);
    let c = e.error_context.expect("where the error starts");
    assert_eq!(c.step, "Kept");
    assert_eq!((c.row, c.column.as_deref()), (Some(0), Some("Product")));
    assert_eq!(c.value.as_deref(), Some("\"Bike\""));
    assert_eq!(c.kind, "type_change");
    h.get_by_label("Where the error starts");
    h.get_by_label("Row 1, column “Product”, value read: \"Bike\"");
    h.get_by_label("Suggested fix");
}

#[test]
fn a_failing_step_shows_where_it_fails_and_names_the_closest_column_in_french() {
    let mut h = opened("fr-FR", "Transformer les données");
    preview_columns(&mut h);
    type_into(
        &mut h,
        "Formule de l'étape",
        "Table.RenameColumns(Source, {{\"Prodct\", \"Item\"}})",
    );
    click(&mut h, "Appliquer la formule");
    let e = previewed(&mut h);
    assert!(matches!(e.preview, Some(Err(_))), "{:?}", e.preview);
    let c = e.error_context.expect("where the error starts");
    assert_eq!(c.step, "Kept");
    assert_eq!(c.kind, "missing_column");
    assert_eq!(c.closest.as_deref(), Some("Product"));
    h.get_by_label("Où l'erreur commence");
    h.get_by_label("Correction suggérée");
    h.get_by_label(
        "Aucune colonne “Prodct” n'arrive à cette étape : une étape précédente ou la source l'a renommée ou supprimée. La colonne la plus proche est “Product”.",
    );
}

#[test]
fn the_column_profile_draws_a_histogram_whose_ranges_filter_the_step() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    view_tab(&mut h);
    click(&mut h, "Column profile");
    profiled(&mut h);
    header(&mut h, "Qty");
    let pr = profiled(&mut h);
    let hist = &pr.column.expect("the column profile")["histogram"];
    assert_eq!(hist["kind"], "number");
    h.get_by_label("Histogram");
    // Qty is 2, 1 and 9: a bar per range, each labelled with its range and count
    let bar = h.get_by_label_contains("2 – 3: 1 row");
    assert_eq!(bar.accesskit_node().role(), Role::Button);
    bar.click();
    steps(&mut h, 3);
    let p = last_sent(&h, "query.apply_step").expect("a range filters the step");
    assert_eq!(
        p["step"],
        json!({"kind": "filter_rows", "column": "Qty", "op": "greater_or_equal", "value": 2,
            "and": {"op": "less", "value": 3}})
    );
    // the text column has no histogram
    header(&mut h, "City");
    profiled(&mut h);
    assert!(h.query_by_label("Histogram").is_none());
}

fn diffed(h: &mut Harness<'_, App>) -> Result<Value, String> {
    until(h, "the step changes", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| e.diffed.is_some())
    });
    editor(h).diffed.expect("the step changes")
}

#[test]
fn view_step_changes_compares_the_step_shown_with_the_one_before_it() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    view_tab(&mut h);
    assert_eq!(count_sent(&h, "query.step_diff"), 0, "off at first");
    click(&mut h, "Step changes");
    let p = last_sent(&h, "query.step_diff").expect("Step changes runs query.step_diff");
    assert_eq!(p["step"], "Kept");
    let v = diffed(&mut h).expect("Kept against Source");
    assert_eq!(v["previous"], "Source");
    // Kept keeps every row (Qty > 0)
    h.get_by_label("0 rows removed, 0 rows added");
    h.get_by_label("Columns unchanged");
    h.get_by_label("Step changes · Kept against Source");
    // the first step has none before it: said in the pane
    click(&mut h, "Source");
    assert_eq!(last_sent(&h, "query.step_diff").unwrap()["step"], "Source");
    let err = diffed(&mut h).expect_err("no step before Source");
    assert!(err.contains("first step"), "{err}");
    assert!(h.query_by_label_contains("first step").is_some());
    // off: nothing more is read
    let before = count_sent(&h, "query.step_diff");
    click(&mut h, "Step changes");
    click(&mut h, "Kept");
    assert_eq!(count_sent(&h, "query.step_diff"), before);
}

/// The lowest widget labelled `label` (the open menu's item) clicked.
fn click_lowest(h: &mut Harness<'_, App>, label: &str) {
    h.get_all_by_label(label)
        .max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .unwrap_or_else(|| panic!("no `{label}`"))
        .click();
    steps(h, 3);
}

/// Shift+F10 on the focused widget.
fn menu_key(h: &mut Harness<'_, App>) {
    for pressed in [true, false] {
        h.event_modifiers(
            egui::Event::Key {
                key: Key::F10,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers: Modifiers::SHIFT,
            },
            Modifiers::SHIFT,
        );
        h.step();
    }
    steps(h, 3);
}

/// A query's menu copies its M and opens the Advanced editor on it; a step's menu (a right click,
/// or Shift+F10 on the focused step) renames it, inserts a step after it and deletes it.
#[test]
fn the_queries_and_the_steps_menus_copy_edit_rename_insert_and_delete() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    let cities = editor(&h).queries[1].draft.clone();
    h.get_by_label("Cities").click_secondary();
    steps(&mut h, 3);
    h.get_all_by_label("Copy")
        .max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
        .expect("Copy")
        .click();
    h.step();
    let copied = h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    });
    // under its name, which Paste gives the query again
    assert_eq!(copied, Some(format!("// Cities\n{cities}")));
    steps(&mut h, 2);
    h.get_by_label("Cities").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Advanced editor");
    let e = editor(&h);
    assert_eq!((e.selected, e.advanced), (Some(1), Some(cities)));
    if let Some(e) = h.state_mut().cmd.pq.as_mut() {
        e.advanced = None;
    }
    crate::pq_editor::select_query(h.state_mut(), 0);
    until(&mut h, "Sales at Kept", |a| {
        a.cmd
            .pq
            .as_ref()
            .is_some_and(|e| e.selected == Some(0) && e.step.as_deref() == Some("Kept"))
    });
    preview_columns(&mut h);
    // Rename on Source: shown, its name field open
    h.get_by_label("Source").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Rename");
    let e = editor(&h);
    assert_eq!(
        (e.step.as_deref(), e.rename.as_deref()),
        (Some("Source"), Some("Source"))
    );
    if let Some(e) = h.state_mut().cmd.pq.as_mut() {
        e.rename = None;
    }
    preview_columns(&mut h);
    // Insert step after Kept, from the keyboard
    let pane_button = h.get_by_label("Insert step after").rect();
    h.get_by_label("Kept").focus();
    steps(&mut h, 2);
    menu_key(&mut h);
    // the menu's item, not the pane's own button below the list
    let items: Vec<_> = h.get_all_by_label("Insert step after").collect();
    assert_eq!(items.len(), 2, "the step's menu is open");
    items
        .into_iter()
        .find(|n| n.rect() != pane_button)
        .expect("the menu's item")
        .click();
    steps(&mut h, 3);
    preview_columns(&mut h);
    assert_eq!(step_names(&h), ["Source", "Kept", "Custom"]);
    // Delete on Custom
    h.get_by_label("Custom").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Delete");
    preview_columns(&mut h);
    assert_eq!(last_sent(&h, "query.remove_step").unwrap()["step"], "Custom");
    assert_eq!(step_names(&h), ["Source", "Kept"]);
}

/// A step's menu moves it up and down, greyed where it cannot go (a step that reads the first
/// step stays below it), and deletes it with every step after it in one command; by a right
/// click and by Shift+F10.
#[test]
fn the_steps_menu_moves_a_step_and_deletes_until_end() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    // a step after Kept: Source, Kept (reads Source), Custom (reads Kept)
    click(&mut h, "Insert step after");
    preview_columns(&mut h);
    assert_eq!(step_names(&h), ["Source", "Kept", "Custom"]);
    // Kept reads Source, the first step: it cannot go above it, but it can go down
    h.get_by_label("Kept").click_secondary();
    steps(&mut h, 3);
    let disabled = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
            .accesskit_node()
            .is_disabled()
    };
    assert!(disabled(&h, "Move up"));
    assert!(!disabled(&h, "Move down"));
    assert!(!disabled(&h, "Delete until end"));
    // (the open menu lies over the row below)
    let (menu, below) = (h.get_by_label("Move up").rect(), h.get_by_label("Custom").rect());
    assert!(menu.left() < below.center().x, "{menu:?} {below:?}");
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    // Move up on Custom: it reads Source, Kept reads it
    h.get_by_label("Custom").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Move up");
    preview_columns(&mut h);
    assert_eq!(last_sent(&h, "query.move_step").unwrap()["to"], "up");
    assert_eq!(step_names(&h), ["Source", "Custom", "Kept"]);
    assert_eq!(editor(&h).step.as_deref(), Some("Custom"));
    // Move down, from the keyboard
    h.get_by_label("Custom").focus();
    steps(&mut h, 2);
    menu_key(&mut h);
    click_lowest(&mut h, "Move down");
    preview_columns(&mut h);
    assert_eq!(last_sent(&h, "query.move_step").unwrap()["to"], "down");
    assert_eq!(step_names(&h), ["Source", "Kept", "Custom"]);
    // Delete until end on Kept: one command takes Kept and Custom
    h.get_by_label("Kept").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Delete until end");
    preview_columns(&mut h);
    assert_eq!(count_sent(&h, "query.remove_step"), 1);
    let p = last_sent(&h, "query.remove_step").unwrap();
    assert_eq!((&p["step"], &p["until_end"]), (&json!("Kept"), &json!(true)));
    assert_eq!(step_names(&h), ["Source"]);
}

/// Waits until the editor has run its last command.
fn idle(h: &mut Harness<'_, App>) {
    until(h, "the editor idle", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| !e.busy)
    });
}

/// A step's Extract previous makes a query (not loaded) of the steps before it, which the query
/// then reads; a query's Convert to parameter (greyed while it loads), Convert to query and
/// Create function; by a right click and by Shift+F10.
#[test]
fn the_menus_extract_previous_convert_to_parameter_and_create_function() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    let disabled = |h: &Harness<'_, App>, label: &str| {
        h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
            .accesskit_node()
            .is_disabled()
    };
    // nothing comes before the first step
    h.get_by_label("Source").click_secondary();
    steps(&mut h, 3);
    assert!(disabled(&h, "Extract previous"));
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    // Extract previous on Kept, from the keyboard
    h.get_by_label("Kept").focus();
    steps(&mut h, 2);
    menu_key(&mut h);
    click_lowest(&mut h, "Extract previous");
    idle(&mut h);
    assert_eq!(last_sent(&h, "query.extract_previous").unwrap()["step"], "Kept");
    let e = editor(&h);
    let names: Vec<&str> = e.queries.iter().map(|q| q.name.as_str()).collect();
    assert_eq!(names, ["Sales", "Cities", "Query1"]);
    assert!(!e.queries[2].load, "the extracted query is not loaded");
    assert!(
        e.queries[0].draft.contains("Source = Query1,"),
        "{}",
        e.queries[0].draft
    );
    assert_eq!(step_names(&h), ["Source", "Kept"]);
    // a new blank query: loaded, so Convert to parameter is greyed until its load is off
    click(&mut h, "New query");
    idle(&mut h);
    h.get_by_label("Query2 *").click_secondary();
    steps(&mut h, 3);
    assert!(disabled(&h, "Convert to parameter"));
    h.get_by_label("Enable load").click();
    steps(&mut h, 3);
    h.get_by_label("Query2 *").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Convert to parameter");
    idle(&mut h);
    assert_eq!(
        last_sent(&h, "query.convert_parameter").unwrap()["to"],
        "parameter"
    );
    let q = editor(&h).queries[3].clone();
    assert!(q.parameter, "{q:?}");
    assert!(
        q.draft
            .starts_with("\"\" meta [IsParameterQuery=true, Type=\"Text\""),
        "{}",
        q.draft
    );
    // and back, from the keyboard
    h.get_by_label("Query2 *").focus();
    steps(&mut h, 2);
    menu_key(&mut h);
    click_lowest(&mut h, "Convert to query");
    idle(&mut h);
    let q = editor(&h).queries[3].clone();
    assert_eq!((q.parameter, q.draft.as_str()), (false, "\"\""));
    // Create function on Cities: a function query of no parameter, not loaded, tied to Cities,
    // and a group named after it holding both, as Desktop makes it
    h.get_by_label("Cities").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Create function");
    idle(&mut h);
    let e = editor(&h);
    let f = e.queries.last().expect("the function");
    assert_eq!(f.name, "Query3");
    assert!(!f.load);
    assert!(
        f.draft.starts_with("let\n    Source = () => #table("),
        "{}",
        f.draft
    );
    assert_eq!(f.function_of.as_deref(), Some("Cities"));
    assert_eq!(f.group.as_deref(), Some("Query3"));
    let cities = e.queries.iter().find(|q| q.name == "Cities").unwrap();
    assert_eq!(cities.group.as_deref(), Some("Query3"));
    assert_eq!(e.selected, Some(e.queries.len() - 1));
    // Close & Apply ties the function to its sample and moves both to the group
    let call = crate::pq_editor::apply_call(h.state()).expect("a call");
    let fq = call.params["queries"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["name"] == "Query3")
        .unwrap();
    assert_eq!(fq["function_of"], "Cities");
    assert!(
        call.params["moves"]
            .as_array()
            .unwrap()
            .contains(&json!({"name": "Cities", "group": "Query3"})),
        "{}",
        call.params
    );
}

/// The queries list's menu (G166): Move up and Move down among a group's queries, greyed at its
/// ends and held until Close & Apply writes the order (`query.apply` `order`); a query's
/// Properties (name, description, Enable load, Include in report refresh; the description goes
/// with Close & Apply); Paste by Ctrl+V in the list, the menu's Paste greyed with how to paste
/// where the window cannot read the clipboard; a step's Properties, its description written by
/// `query.edit_step` and shown as the step's tooltip. By a right click and by Shift+F10.
#[test]
fn the_queries_menu_moves_pastes_and_shows_properties() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    // the open menu's item: the lowest button so named (the ribbon has a Paste too)
    let disabled = |h: &Harness<'_, App>, label: &str| {
        h.get_all_by(|n| n.role() == Role::Button && n.label().as_deref() == Some(label))
            .max_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
            .unwrap_or_else(|| panic!("no `{label}`"))
            .accesskit_node()
            .is_disabled()
    };
    let names =
        |h: &Harness<'_, App>| -> Vec<String> { editor(h).queries.iter().map(|q| q.name.clone()).collect() };
    // Sales is the first query: Move up greyed; this shell reads no clipboard from a menu
    h.get_all_by_label("Sales")
        .last()
        .expect("Sales")
        .click_secondary();
    steps(&mut h, 3);
    assert!(disabled(&h, "Move up"));
    assert!(!disabled(&h, "Move down"));
    assert!(disabled(&h, "Paste"));
    click_lowest(&mut h, "Move down");
    idle(&mut h);
    assert_eq!(names(&h), ["Cities", "Sales"]);
    let e = editor(&h);
    assert!(e.reordered && e.has_changes());
    assert_eq!(e.selected, Some(1), "Sales stays selected");
    // and back up, from the keyboard
    h.get_all_by_label("Sales").last().expect("Sales").focus();
    steps(&mut h, 2);
    menu_key(&mut h);
    assert!(disabled(&h, "Move down"), "Sales is the last query");
    click_lowest(&mut h, "Move up");
    idle(&mut h);
    assert_eq!(names(&h), ["Sales", "Cities"]);
    h.get_all_by_label("Cities")
        .last()
        .expect("Cities")
        .click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Move up");
    idle(&mut h);
    assert_eq!(names(&h), ["Cities", "Sales"]);
    // Properties of Cities: its description, Enable load greyed on nothing (a shared query)
    h.get_all_by_label("Cities").last().expect("Cities").focus();
    steps(&mut h, 2);
    menu_key(&mut h);
    click_lowest(&mut h, "Properties…");
    idle(&mut h);
    let p = editor(&h).props.expect("the Properties panel");
    assert_eq!((p.name.as_str(), p.load), ("Cities", false));
    type_into(&mut h, "Description", "Where we sell");
    click(&mut h, "OK");
    idle(&mut h);
    let e = editor(&h);
    assert!(e.props.is_none());
    assert_eq!(e.queries[0].description, "Where we sell");
    // Escape closes it without a change
    h.get_all_by_label("Sales")
        .last()
        .expect("Sales")
        .click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Properties…");
    idle(&mut h);
    type_into(&mut h, "Description", "Not kept");
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    let e = editor(&h);
    assert!(e.props.is_none());
    assert_eq!(e.queries[1].description, "");
    // a step's Properties: its description, written in the query's M
    idle(&mut h);
    h.get_by_label("Kept").click_secondary();
    steps(&mut h, 3);
    click_lowest(&mut h, "Properties…");
    type_into(&mut h, "Description", "Sold ones");
    click(&mut h, "OK");
    idle(&mut h);
    let p = last_sent(&h, "query.edit_step").expect("the step's Properties");
    assert_eq!(
        (&p["step"], &p["description"]),
        (&json!("Kept"), &json!("Sold ones"))
    );
    let e = editor(&h);
    let q = e.queries.get(1).expect("Sales");
    assert!(q.draft.contains("    // Sold ones\n    Kept ="), "{}", q.draft);
    let kept = q.steps.clone().unwrap_or_default();
    assert_eq!(
        kept.iter()
            .find(|r| r.name == "Kept")
            .and_then(|r| r.description.clone()),
        Some("Sold ones".to_string())
    );
    // Paste: Ctrl+V in the list makes a query of the text copied
    h.get_all_by_label("Cities *").last().expect("Cities *").click();
    idle(&mut h);
    let pasted = "#table({\"A\"}, {{1}})";
    h.event(egui::Event::Paste(pasted.into()));
    idle(&mut h);
    assert_eq!(last_sent(&h, "query.new").expect("Paste")["expression"], pasted);
    let e = editor(&h);
    let q = e.queries.last().expect("the query pasted");
    assert_eq!((q.name.as_str(), q.draft.as_str()), ("Query1", pasted));
    // a query copied here comes back under its name, numbered beside the one it was copied from
    h.event(egui::Event::Paste(format!("// Towns\n{pasted}\n")));
    idle(&mut h);
    h.event(egui::Event::Paste(crate::pq_editor::copied_query(
        "Towns", pasted,
    )));
    idle(&mut h);
    let e = editor(&h);
    let last: Vec<(&str, &str)> = e
        .queries
        .iter()
        .skip(3)
        .map(|q| (q.name.as_str(), q.draft.as_str()))
        .collect();
    assert_eq!(last, [("Towns", pasted), ("Towns (2)", pasted)]);
    // Close & Apply writes the order and the description
    click(&mut h, "Close & Apply");
    let p = last_sent(&h, "query.apply").expect("Close & Apply");
    assert_eq!(
        p["order"],
        json!(["Cities", "Sales", "Query1", "Towns", "Towns (2)"])
    );
    assert_eq!(
        p["descriptions"],
        json!([{"name": "Cities", "description": "Where we sell"}])
    );
}

/// A step as Enter data or a pasted table writes it: `rows` lines of M.
fn long_step(rows: usize) -> String {
    let rows: Vec<String> = (0..rows).map(|i| format!("        {{\"P{i}\", {i}}}")).collect();
    format!(
        "let\n    Source = #table(type table [Product = text, Qty = Int64.Type], {{\n{}\n    }})\nin\n    Source",
        rows.join(",\n")
    )
}

/// The app in a window of `size` with the editor open on a query whose only step has `rows` lines.
fn opened_long(size: (f32, f32), rows: usize) -> Harness<'static, App> {
    let m = long_step(rows);
    let session = move || {
        let mut s = Session::new();
        for (id, p) in [
            ("model.new", json!({"name": "Shop"})),
            ("table.import", json!({"name": "Sales", "m": m})),
            ("report.new", json!({})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        s
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, size);
    until(&mut h, "the file", |a| a.shown.is_some() && a.loaded.is_some());
    crate::pq_editor::open_on(h.state_mut(), None);
    preview_columns(&mut h);
    steps(&mut h, 3);
    h
}

#[test]
fn a_long_formula_keeps_the_editor_in_its_window() {
    // the short windows are the ones where the panes had a negative height
    for size in [(1440.0, 860.0), (1100.0, 700.0), (700.0, 440.0)] {
        let mut h = opened_long(size, 360);
        // where the panes start: right under the bar
        let panes = |h: &Harness<'_, App>| h.get_by_label("Applied steps").rect().min.y;
        let shown = |h: &Harness<'_, App>| {
            for l in ["Transform", "Close", "Applied steps", "Format"] {
                let r = h.get_all_by_label(l).last().expect(l).rect();
                assert!(r.min.y >= 0.0 && r.max.y <= size.1, "{size:?} {l}: {r:?}");
            }
        };
        shown(&h);
        let folded = panes(&h);
        click(&mut h, "Expand the formula bar");
        shown(&h);
        let open = panes(&h);
        assert!(open > folded && open - folded < size.1 / 4.0, "{folded} {open}");
        click(&mut h, "Collapse the formula bar");
        assert!((panes(&h) - folded).abs() < 1.0);
    }
}

/// The last node named `label` is inside a window `height` high.
fn inside(h: &Harness<'_, App>, label: &str, height: f32) {
    let r = h.get_all_by_label(label).last().expect(label).rect();
    assert!(r.min.y >= 0.0 && r.max.y <= height, "{label}: {r:?}");
}

#[test]
fn a_long_query_description_scrolls_in_its_field() {
    let mut h = opened_long((1100.0, 700.0), 3);
    crate::pq_editor::open_props(h.state_mut(), 0);
    if let Some(p) = h.state_mut().cmd.pq.as_mut().and_then(|e| e.props.as_mut()) {
        p.description = "a line\n".repeat(200);
    }
    steps(&mut h, 3);
    for l in ["OK", "Applied steps", "P0"] {
        inside(&h, l, 700.0);
    }
}

#[test]
fn a_long_step_description_scrolls_in_its_field() {
    let mut h = opened_long((1100.0, 700.0), 3);
    crate::pq_editor::open_step_props(h.state_mut(), "Source");
    if let Some(p) = h.state_mut().cmd.pq.as_mut().and_then(|e| e.step_props.as_mut()) {
        p.description = "a line\n".repeat(200);
    }
    steps(&mut h, 3);
    inside(&h, "OK", 700.0);
}

#[test]
fn the_m_of_a_failing_step_leaves_room_for_the_preview() {
    let mut h = opened_long((1100.0, 700.0), 3);
    if let Some(e) = h.state_mut().cmd.pq.as_mut() {
        e.error_counts = vec![("Qty".into(), 1)];
        e.error_context = Some(crate::pq_editor::ErrorContext {
            step: "Source".into(),
            expression: "{1},\n".repeat(200),
            ..Default::default()
        });
    }
    steps(&mut h, 3);
    inside(&h, "P0", 700.0);
}

#[test]
fn every_tab_keeps_the_panes_where_they_are() {
    let mut h = opened("en-US", "Transform data");
    preview_columns(&mut h);
    let top = |h: &Harness<'_, App>| h.get_by_label("Applied steps").rect().min.y;
    let home = top(&h);
    for tab in ["Transform", "Add column", "View", "Tools"] {
        h.get_all_by_label(tab).last().expect(tab).click();
        steps(&mut h, 3);
        assert!((top(&h) - home).abs() < 1.0, "{tab}: {} {home}", top(&h));
    }
}

#[test]
fn a_ribbon_wider_than_the_editor_has_an_arrow_to_the_rest() {
    let mut h = opened_long((900.0, 700.0), 3);
    // the editor's ribbon is drawn after the main window's, which has the same arrows
    let seen = |h: &Harness<'_, App>| {
        h.get_all_by_label("Custom column")
            .last()
            .expect("the button")
            .rect()
            .max
            .x
            < 880.0
    };
    assert!(!seen(&h));
    for _ in 0..3 {
        if let Some(b) = h.query_all_by_label("Scroll the ribbon right").last() {
            b.click();
        }
        steps(&mut h, 3);
    }
    assert!(seen(&h));
}

#[test]
fn the_previews_numbers_line_up_on_the_right() {
    let h = opened_long((1440.0, 860.0), 60);
    let r = |l: &str| h.get_all_by_label(l).last().expect(l).rect();
    let (one, three) = (r("7"), r("47"));
    assert!(
        (one.max.x - three.max.x).abs() < 1.0 && one.min.x > three.min.x,
        "{one:?} {three:?}"
    );
    let (one, three) = (r("P7"), r("P47"));
    assert!((one.min.x - three.min.x).abs() < 1.0, "{one:?} {three:?}");
}
