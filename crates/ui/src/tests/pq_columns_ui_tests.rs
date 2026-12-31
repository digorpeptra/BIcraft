//! The Power Query editor's Split column by positions and by a change of kind of character, Copy on
//! a column's header, the View tab's switches and Combine files (docs/gaps.md G67), through the
//! accessibility tree on an engine session. `BICRAFT_FRAME_SHOTS=DIR` writes what they look like.

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::pq_tabs_ui_tests::*;
use crate::App;
use crate::tempdir::TempDir;

const CODES: &str = "let\n    Source = #table(type table [Code = text, Note = text, Qty = Int64.Type], {{\"redGreen12\", \"a  b \", 1}, {\"DE10aB\", \"x#(tab)y#(lf)z\", 2}, {null, null, null}})\nin\n    Source";

fn codes() -> Session {
    session_of(CODES)
}

/// The window as it looks now, drawn in software: the PNG `name` of `BICRAFT_FRAME_SHOTS`.
pub(super) fn shot(h: &mut Harness<'_, App>, name: &str) {
    let Ok(dir) = bicraft_env::var("BICRAFT_FRAME_SHOTS") else {
        return;
    };
    let mut o = crate::offscreen::Offscreen::new(egui::vec2(1500.0, 950.0), 1.0).unwrap();
    // (the fonts and the theme go to the context they are drawn in)
    h.state_mut().fonts = false;
    h.state_mut().applied = None;
    let mut out = o.frame(h.state_mut());
    for _ in 0..5 {
        out = o.frame(h.state_mut());
    }
    let img = o.draw(&out).unwrap();
    let [w, high] = img.resolution();
    let rgba: Vec<u8> = img.pixels().iter().flat_map(egui::Color32::to_array).collect();
    let size = tiny_skia::IntSize::from_wh(w as u32, high as u32).unwrap();
    let png = tiny_skia::Pixmap::from_vec(rgba, size)
        .unwrap()
        .encode_png()
        .unwrap();
    std::fs::write(std::path::Path::new(&dir).join(name), png).unwrap();
}

/// What the last frame put on the clipboard.
fn copied(h: &Harness<'_, App>) -> Option<String> {
    h.output().platform_output.commands.iter().find_map(|c| match c {
        egui::OutputCommand::CopyText(t) => Some(t.clone()),
        _ => None,
    })
}

#[test]
fn split_by_positions_reads_back_in_its_gear() {
    let mut h = opened_with("en-US", codes);
    preview(&mut h);
    pick(&mut h, &["Code"]);
    click(&mut h, "Split column");
    click(&mut h, "By positions");
    let field = "Positions (from 0, separated by commas)";
    // positions that do not go up are refused in the window, and nothing is sent
    type_into(&mut h, field, "0, 3, 2");
    click(&mut h, "OK");
    assert!(last_sent(&h, "query.apply_step").is_none());
    assert!(editor(&h).problem.is_some_and(|p| p.contains("Positions")));
    type_into(&mut h, field, "0, 3, 8");
    shot(&mut h, "pq-split-positions.png");
    click(&mut h, "OK");
    assert_eq!(
        values(&mut h, "Code.2"),
        [json!("Green"), json!("0aB"), Value::Null]
    );
    let step = last_step(&h);
    let before = draft(&h);
    gear(&mut h, &step);
    type_into(&mut h, field, "0, 2");
    let settings = ok_rewrites(&mut h, &step, &before);
    assert_eq!(settings["positions"], json!([0, 2]));
    assert_eq!(values(&mut h, "Code.1"), [json!("re"), json!("DE"), Value::Null]);
}

#[test]
fn split_where_characters_change_counts_the_columns_and_takes_text_only() {
    let mut h = opened_with("en-US", codes);
    preview(&mut h);
    // from the header's menu, by keyboard
    let head = h.get_all_by_label("Code").last().expect("the header");
    head.focus();
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::SHIFT, Key::F10);
    steps(&mut h, 3);
    click(&mut h, "Split where");
    click(&mut h, "Digit to non-digit");
    // `DE10aB` is cut once
    let e = editor(&h);
    let Some(crate::pq_editor::Form::Params { fields, .. }) = &e.form else {
        panic!("no form: {:?}", e.form)
    };
    assert_eq!(fields[0].value, "2");
    click(&mut h, "OK");
    assert_eq!(
        values(&mut h, "Code.1"),
        [json!("redGreen12"), json!("DE10"), Value::Null]
    );
    pick(&mut h, &["Qty"]);
    click(&mut h, "Split column");
    let numbers = h.get_by_label("Lowercase to uppercase");
    assert!(numbers.accesskit_node().is_disabled(), "a number is not split");
}

#[test]
fn copy_takes_the_picked_columns_with_their_names() {
    let mut h = opened_with("en-US", codes);
    preview(&mut h);
    pick(&mut h, &["Qty", "Note"]);
    h.get_all_by_label("Note").last().expect("Note").click_secondary();
    steps(&mut h, 3);
    h.get_all_by_label("Copy").last().expect("Copy").click();
    let mut text = None;
    for _ in 0..4 {
        h.step();
        text = text.or_else(|| copied(&h));
    }
    // the table's order, a cell with a tab or a line break between quotes
    let expected = "Note\tQty\r\na  b \t1\r\n\"x\ty\nz\"\t2\r\n\t";
    assert_eq!(text.as_deref(), Some(expected));
    assert!(editor(&h).said.is_some_and(|t| t.contains('3')));
    // Ctrl+C does the same
    h.event(Event::Copy);
    let mut text = None;
    for _ in 0..4 {
        h.step();
        text = text.or_else(|| copied(&h));
    }
    assert_eq!(text.as_deref(), Some(expected));
}

#[test]
fn the_view_switches_change_the_window_and_are_kept() {
    let mut h = opened_with("en-US", codes);
    preview(&mut h);
    last(&mut h, "View");
    assert!(h.query_by_label("Applied steps").is_some());
    let tick = |h: &mut Harness<'_, App>, label: &str| {
        h.get_by(|n| n.role() == Role::CheckBox && n.label().as_deref() == Some(label))
            .click();
        steps(h, 3);
    };
    tick(&mut h, "Query settings");
    tick(&mut h, "Formula bar");
    assert!(h.query_by_label("Applied steps").is_none());
    assert!(h.query_by_label("Formula of the step").is_none());
    assert!(h.query_by_label("a·· b·").is_none());
    tick(&mut h, "Show whitespace");
    tick(&mut h, "Monospaced");
    assert!(h.query_by_label("a··b·").is_some());
    assert!(h.query_by_label("x→y↵z").is_some());
    shot(&mut h, "pq-view-switches.png");
    // kept for the next window
    let kept = crate::prefs::Prefs::from_json(&h.state().prefs.to_json()).pq_look;
    assert_eq!(kept, editor(&h).look);
    assert!(kept.whitespace && !kept.settings);
}

/// A session on a folder of two files, whose list is the query `Sales`.
fn files() -> (TempDir, Harness<'static, App>) {
    let dir = TempDir::new("ui-combine");
    std::fs::write(
        dir.path().join("2024-01.csv"),
        "Day,Shop,Units\n2024-01-05,Lyon,3\n",
    )
    .unwrap();
    std::fs::write(
        dir.path().join("2024-02.csv"),
        "Day,Shop,Units\n2024-02-01,Nice,4\n2024-02-02,Lyon,5\n",
    )
    .unwrap();
    let path = dir.path().display().to_string();
    let root = path.clone();
    let make = move || {
        let mut s = Session::new();
        let m = format!("let\n    Source = Folder.Files(\"{path}\")\nin\n    Source");
        for (id, p) in [
            ("model.new", json!({"name": "Shop"})),
            (
                "table.import",
                json!({"name": "Sales", "m": m, "data_root": path}),
            ),
            ("report.new", json!({})),
        ] {
            s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"));
        }
        s.dirty = false;
        s.report_dirty = false;
        s
    };
    let mut h = opened_with("en-US", make);
    if let Some(e) = h.state_mut().cmd.pq.as_mut() {
        e.data_root = Some(root);
    }
    (dir, h)
}

#[test]
fn combine_files_reads_the_example_and_loads_every_file() {
    let (_dir, mut h) = files();
    preview(&mut h);
    click(&mut h, "Combine files");
    until(&mut h, "the example", |a| {
        matches!(&a.cmd.pq.as_ref().and_then(|e| e.form.as_ref()),
            Some(crate::pq_editor::Form::Combine(f)) if f.ready().is_some())
    });
    assert!(h.query_by_label("Lyon").is_some(), "the example's rows are shown");
    shot(&mut h, "pq-combine.png");
    click(&mut h, "OK");
    let (cols, rows) = preview(&mut h);
    assert_eq!(cols, ["Source.Name", "Day", "Shop", "Units"]);
    assert_eq!(rows.len(), 3);
    shot(&mut h, "pq-combined.png");

    // a step added to the sample is made in every file, before anything is applied
    let at = editor(&h)
        .queries
        .iter()
        .position(|q| q.name == "Transform Sample File")
        .expect("the sample");
    crate::pq_editor::select_query(h.state_mut(), at);
    preview(&mut h);
    crate::pq_editor::transform(h.state_mut(), json!({"kind": "remove_top_rows", "count": 1}));
    until(&mut h, "the function", |a| {
        a.cmd.pq.as_ref().is_some_and(|e| {
            let f = e.queries.iter().find(|q| q.function_of.is_some());
            !e.busy && f.is_some_and(|f| f.draft.contains("Removed Top Rows"))
        })
    });
    let sales = editor(&h).queries.iter().position(|q| q.name == "Sales");
    crate::pq_editor::select_query(h.state_mut(), sales.expect("the query"));
    // one row less in each file: a file left without any gives a row of blanks, as M expands it
    assert_eq!(values(&mut h, "Units"), [Value::Null, json!(5)]);
    crate::pq_editor::close_and_apply(h.state_mut());
    until(&mut h, "Close & Apply", |a| {
        a.cmd.pq.as_ref().is_none_or(|e| e.problem.is_some())
    });
    assert!(
        h.state().cmd.pq.is_none(),
        "{:?}",
        h.state().cmd.pq.as_ref().and_then(|e| e.problem.clone())
    );
}

#[test]
fn combine_files_says_why_it_cannot() {
    let mut h = opened_with("en-US", codes);
    preview(&mut h);
    let button = h.get_by_label("Combine files");
    assert!(button.accesskit_node().is_disabled());
}

/// A column the example lacks is told with its file, in the window's language, and kept once asked.
#[test]
fn combine_files_tells_and_keeps_a_column_of_another_file() {
    let (dir, mut h) = files();
    std::fs::write(
        dir.path().join("2024-03.csv"),
        "Day,Shop,Units,Discount\n2024-03-01,Nice,7,2\n",
    )
    .unwrap();
    crate::pq_editor::refresh_preview(h.state_mut());
    preview(&mut h);
    let ready = |a: &App| {
        matches!(&a.cmd.pq.as_ref().and_then(|e| e.form.as_ref()),
            Some(crate::pq_editor::Form::Combine(f)) if f.ready().is_some())
    };
    click(&mut h, "Combine files");
    until(&mut h, "the example", ready);
    steps(&mut h, 3);
    assert!(h.query_by_label_contains("`Discount` of").is_some());
    h.state_mut().lang = crate::i18n::Lang::Fr;
    steps(&mut h, 3);
    assert!(h.query_by_label_contains("est laissée de côté").is_some());
    h.state_mut().lang = crate::i18n::Lang::En;
    steps(&mut h, 3);
    click(&mut h, "Keep the columns only other files have");
    until(&mut h, "the example again", ready);
    assert!(h.query_by_label_contains("is left out").is_none());
    click(&mut h, "OK");
    let (cols, rows) = preview(&mut h);
    assert_eq!(cols, ["Source.Name", "Day", "Shop", "Units", "Discount"]);
    assert_eq!(rows.last().and_then(|r| r.last()), Some(&json!(2)));
}

/// Change type › Using locale…: the culture asked, the texts read in it, and the gear opening it again.
#[test]
fn a_type_is_changed_with_the_culture_of_its_texts() {
    let sales = "let\n    Source = #table({\"Day\"}, {{\"05/01/2026\"}, {\"28/02/2026\"}})\nin\n    Source";
    let mut h = opened_with("en-US", || session_of(sales));
    preview(&mut h);
    click(&mut h, "Change type of Day");
    click(&mut h, "Using locale…");
    steps(&mut h, 3);
    let form = |h: &Harness<'_, App>| match editor(h).form {
        Some(crate::pq_editor::Form::ChangeType { ty, culture }) => (crate::pq_editor::TYPES[ty].0, culture),
        f => panic!("{f:?}"),
    };
    assert_eq!(form(&h), ("date", Some("en-US".to_string())));
    if let Some(crate::pq_editor::Form::ChangeType { culture, .. }) =
        h.state_mut().cmd.pq.as_mut().and_then(|e| e.form.as_mut())
    {
        *culture = Some("fr-FR".into());
    }
    click(&mut h, "OK");
    let days = values(&mut h, "Day");
    assert!(
        days[0].as_str().is_some_and(|d| d.starts_with("2026-01-05")),
        "{days:?}"
    );
    // read back by the gear
    click(&mut h, "Step settings");
    assert_eq!(form(&h), ("date", Some("fr-FR".to_string())));
}
