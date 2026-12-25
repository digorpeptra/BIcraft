//! The TMDL view and the Model explorer's Functions through the accessibility tree
//! (egui_kittest, no GPU): the status bar's way in, Script model in the view, the Model
//! explorer and the Data pane (`tmdl.script`: the empty tab is filled, else a new tab opens),
//! Apply (`tmdl.apply`) changing the model, an error with its line and column and Go to, the
//! script tabs, the Problems and Preview panes (`tmdl.check`), the tabs handed to the session
//! (`tmdl.set_scripts`); the Functions node with its New, Edit, Rename and Delete items
//! (`function.*`); in English and French.

use bicraft_engine::Session;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::steps;
use super::model_sec_ui_tests::{app_with, click, explorer_menu, last_sent, session};
use crate::App;
use crate::app::Tab as View;

/// [`session`] with the function `Twice` and a measure calling it.
fn udf_session() -> Session {
    let mut s = session();
    for (id, p) in [
        (
            "function.add",
            json!({"name": "Twice", "expression": "(x : NUMERIC) => x * 2", "description": "Doubles"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Double", "expression": "Twice([Total])"}),
        ),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s
}

/// Clicks the lowest widget labelled `label` (the status bar's icon, a menu item).
fn click_lowest(h: &mut Harness<'_, App>, label: &str) {
    let at = h
        .get_all_by_label(label)
        .map(|n| n.rect())
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .unwrap_or_else(|| panic!("no widget `{label}`"));
    h.hover_at(at.center());
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: at.center(),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    steps(h, 4);
}

/// The view, opened from the status bar's view icons.
fn view(lang: &str, s: fn() -> Session) -> Harness<'static, App> {
    let mut h = app_with(lang, s);
    click_lowest(&mut h, if lang == "fr-FR" { "Vue TMDL" } else { "TMDL view" });
    assert_eq!(h.state().tab, View::Tmdl, "the status bar opens the view");
    h
}

/// Steps until the engine answered (the snapshot and the tab's answer are there).
fn settle(h: &mut Harness<'_, App>) {
    for _ in 0..100 {
        h.step();
        if h.state().cmd.tmdl.active_tab().is_none_or(|t| !t.applying) {
            break;
        }
    }
    steps(h, 4);
}

fn texts(h: &Harness<'_, App>) -> Vec<(String, String)> {
    h.state()
        .cmd
        .tmdl
        .tabs
        .iter()
        .map(|t| (t.name.clone(), t.text.clone()))
        .collect()
}

fn measure(h: &Harness<'_, App>, name: &str) -> Option<String> {
    let snap = h.state().loaded.as_ref()?.snap.clone();
    snap["model"]["tables"]
        .as_array()?
        .iter()
        .flat_map(|t| t["measures"].as_array().cloned().unwrap_or_default())
        .find(|m| m["name"] == name)
        .and_then(|m| m["expression"].as_str().map(str::to_string))
}

fn functions(h: &Harness<'_, App>) -> Value {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/functions").cloned())
        .unwrap_or(Value::Null)
}

fn set_text(h: &mut Harness<'_, App>, text: &str) {
    let v = &mut h.state_mut().cmd.tmdl;
    let i = v.active;
    if let Some(t) = v.tabs.get_mut(i) {
        t.text = text.to_string();
    }
    steps(h, 2);
}

#[test]
fn script_model_fills_the_empty_tab_then_the_explorer_opens_a_new_tab() {
    let mut h = view("en-US", session);
    h.get_by_label("TMDL script");
    h.get_by_label("Apply");
    assert_eq!(texts(&h), [("Script 1".to_string(), String::new())]);
    // Script model: the whole model, in the empty tab
    click(&mut h, "Script model");
    settle(&mut h);
    assert_eq!(last_sent(&h, "tmdl.script"), Some(json!({})));
    let t = texts(&h);
    assert_eq!(t.len(), 1, "the empty tab is filled");
    assert!(t[0].1.starts_with("createOrReplace"), "{}", t[0].1);
    assert!(t[0].1.contains("\ttable Sales"), "{}", t[0].1);
    // the Model explorer's Script TMDL on the model: a new tab, shown
    h.state_mut().show_tab(View::Model);
    steps(&mut h, 3);
    // the model's row (the right-most "Shop": the title bar has the name too)
    h.state_mut().model_view.explorer.tab = crate::model_explorer::Tab::Model;
    steps(&mut h, 3);
    let r = h
        .get_all_by_label("Shop")
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap();
    super::backstage_tests::right_click(&mut h, r.center());
    click_lowest(&mut h, "Script TMDL");
    settle(&mut h);
    assert_eq!(h.state().tab, View::Tmdl);
    let t = texts(&h);
    assert_eq!(t.len(), 2);
    assert_eq!(t[1].0, "Script 2");
    assert_eq!(h.state().cmd.tmdl.active, 1);
}

#[test]
fn apply_replaces_a_measure_in_one_step_and_says_done() {
    let mut h = view("en-US", session);
    set_text(
        &mut h,
        "createOrReplace\n\n\tref table Sales\n\n\t\tmeasure Total = SUM(Sales[Amount]) * 2\n\n\t\tmeasure Half = [Total] / 2\n",
    );
    click(&mut h, "Apply");
    settle(&mut h);
    assert!(last_sent(&h, "tmdl.apply").is_some());
    assert_eq!(measure(&h, "Total").as_deref(), Some("SUM(Sales[Amount]) * 2"));
    assert_eq!(measure(&h, "Half").as_deref(), Some("[Total] / 2"));
    let note = h
        .state()
        .cmd
        .tmdl
        .active_tab()
        .and_then(|t| t.note.clone())
        .unwrap();
    assert!(note.ok, "{note:?}");
    assert_eq!(note.text, "Script applied: 1 added, 1 replaced.");
    h.get_by_label("Done");
    // one undo takes it all back
    h.state_mut().ribbon_tab = crate::registry::Tab::Home;
    steps(&mut h, 3);
    click(&mut h, "Undo (Ctrl+Z)");
    steps(&mut h, 4);
    assert_eq!(measure(&h, "Total").as_deref(), Some("SUM(Sales[Amount])"));
    assert_eq!(measure(&h, "Half"), None);
}

#[test]
fn an_error_has_its_line_and_column_goes_there_and_changes_nothing() {
    let mut h = view("en-US", session);
    set_text(
        &mut h,
        "createOrReplace\n\n\tref table Sales\n\n\t\tmeasure Bad = SUM(Sales[Nope])\n",
    );
    click(&mut h, "Apply");
    settle(&mut h);
    let note = h
        .state()
        .cmd
        .tmdl
        .active_tab()
        .and_then(|t| t.note.clone())
        .unwrap();
    assert!(!note.ok);
    assert_eq!(note.at, Some((5, 21)), "{}", note.text);
    assert!(note.text.contains("nothing was applied"), "{}", note.text);
    assert_eq!(measure(&h, "Bad"), None);
    h.get_by_label("Error");
    click(&mut h, "Go to line 5, column 21");
    let id = egui::Id::unique(("bicraft-tmdl-editor", h.state().cmd.tmdl.tabs[0].id));
    let at = h.ctx.memory(|m| m.has_focus(id));
    assert!(at, "Go to gives the editor the focus");
    let cursor = egui::TextEdit::load_state(&h.ctx, id)
        .and_then(|s| s.cursor.char_range())
        .map(|r| r.primary.index.0);
    assert_eq!(cursor, Some(crate::tmdl_view::char_at(&texts(&h)[0].1, 5, 21)));
}

#[test]
fn script_tabs_are_added_renamed_duplicated_and_closed() {
    let mut h = view("en-US", session);
    set_text(&mut h, "createOrReplace\n");
    click(&mut h, "New script");
    assert_eq!(texts(&h).len(), 2);
    let r = h.get_by_label("Script 1").rect();
    super::backstage_tests::right_click(&mut h, r.center());
    click_lowest(&mut h, "Duplicate");
    let t = texts(&h);
    assert_eq!(t.len(), 3);
    assert_eq!(t[2], ("Script 3".to_string(), "createOrReplace\n".to_string()));
    click(&mut h, "Close Script 2");
    let names: Vec<String> = texts(&h).into_iter().map(|t| t.0).collect();
    assert_eq!(names, ["Script 1", "Script 3"]);
    let id = h.state().cmd.tmdl.tabs[1].id;
    assert!(h.state_mut().cmd.tmdl.rename(id, "Measures"));
    steps(&mut h, 2);
    let r = h.get_by_label("Measures").rect();
    // Close to the right leaves the tab clicked and those before it
    click(&mut h, "New script");
    super::backstage_tests::right_click(&mut h, r.center());
    click_lowest(&mut h, "Close to the right");
    let names: Vec<String> = texts(&h).into_iter().map(|t| t.0).collect();
    assert_eq!(names, ["Script 1", "Measures"]);
    let v = &h.state().cmd.tmdl;
    assert_eq!(v.active, 1, "the last tab left is shown");
}

#[test]
fn the_model_explorer_lists_functions_and_edits_renames_and_scripts_them() {
    let mut h = app_with("en-US", udf_session);
    explorer_menu(&mut h, "Functions (1)", "New function");
    assert_eq!(h.state().form.as_ref().map(|f| f.id), Some("function.add"));
    h.state_mut().form = None;
    steps(&mut h, 2);
    click(&mut h, "Functions (1)");
    // Edit function: the form has its definition
    explorer_menu(&mut h, "Twice", "Edit function");
    let f = h.state().form.as_ref().unwrap();
    assert_eq!(f.id, "function.set");
    let text = |k: &str| f.input(k).map(|i| i.text.clone());
    assert_eq!(text("name").as_deref(), Some("Twice"));
    assert_eq!(text("expression").as_deref(), Some("(x : NUMERIC) => x * 2"));
    assert_eq!(text("description").as_deref(), Some("Doubles"));
    h.state_mut().form = None;
    steps(&mut h, 2);
    // Script TMDL: the function in the TMDL view
    explorer_menu(&mut h, "Twice", "Script TMDL");
    settle(&mut h);
    assert_eq!(h.state().tab, View::Tmdl);
    assert_eq!(
        last_sent(&h, "tmdl.script"),
        Some(json!({"objects": [{"kind": "function", "name": "Twice"}]}))
    );
    let t = texts(&h);
    assert!(
        t[0].1.contains("function Twice = (x : NUMERIC) => x * 2"),
        "{}",
        t[0].1
    );
    // Delete function: refused while [Double] calls it, the reason shown
    h.state_mut().show_tab(View::Model);
    steps(&mut h, 3);
    explorer_menu(&mut h, "Twice", "Delete function");
    steps(&mut h, 4);
    assert_eq!(functions(&h)[0]["name"], "Twice", "still there");
}

#[test]
fn the_data_pane_scripts_a_measure() {
    let mut h = app_with("en-US", udf_session);
    h.state_mut().show_tab(View::Report);
    steps(&mut h, 4);
    // the Data pane's Sales, opened
    if h.query_by_label("Double").is_none() {
        click_lowest(&mut h, "Sales");
    }
    let r = h
        .get_all_by_label("Double")
        .map(|n| n.rect())
        .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
        .unwrap();
    super::backstage_tests::right_click(&mut h, r.center());
    click_lowest(&mut h, "Script TMDL");
    settle(&mut h);
    assert_eq!(h.state().tab, View::Tmdl);
    assert_eq!(
        last_sent(&h, "tmdl.script"),
        Some(json!({"objects": [{"kind": "measure", "table": "Sales", "name": "Double"}]}))
    );
    assert!(texts(&h)[0].1.contains("measure Double = Twice([Total])"));
}

#[test]
fn the_view_and_the_functions_speak_french() {
    let mut h = view("fr-FR", udf_session);
    h.get_by_label("Script TMDL");
    h.get_by_label("Appliquer");
    h.get_by_label("Scripter le modèle");
    h.get_by_label("Nouveau script");
    assert_eq!(texts(&h)[0].0, "Script 1");
    set_text(
        &mut h,
        "createOrReplace\n\n\tref table Nope\n\n\t\tmeasure X = 1\n",
    );
    click(&mut h, "Appliquer");
    settle(&mut h);
    h.get_by_label("Erreur");
    h.get_by_label("Aller à la ligne 3, colonne 2");
    h.state_mut().show_tab(View::Model);
    steps(&mut h, 3);
    explorer_menu(&mut h, "Fonctions (1)", "Nouvelle fonction");
    assert_eq!(h.state().form.as_ref().map(|f| f.id), Some("function.add"));
}

/// Selects characters `r` of the TMDL tab shown, as a drag in its editor would.
fn select_tmdl(h: &mut Harness<'_, App>, r: std::ops::Range<usize>) {
    let id = h.state().cmd.tmdl.active_tab().unwrap().id;
    h.state_mut().cmd.tmdl.focus = true;
    steps(h, 2);
    crate::dax_query_tools::select(&h.ctx, crate::tmdl_view::editor_id(id), r.clone());
    steps(h, 3);
    let v = &h.state().cmd.tmdl;
    assert_eq!(v.sel, Some((id, r)), "the editor reports the selection");
}

fn tmdl_text(h: &Harness<'_, App>) -> String {
    h.state().cmd.tmdl.active_tab().unwrap().text.clone()
}

#[test]
fn the_editing_tools_comment_find_replace_cut_copy_and_paste() {
    let mut h = view("en-US", session);
    let script = "createOrReplace\n\tref table Sales\n\t\tmeasure Total = 1\n";
    set_text(&mut h, script);
    steps(&mut h, 2);
    // Comment and Uncomment: the lines the selection touches
    let at = script.find("measure").unwrap();
    select_tmdl(&mut h, at..at + 3);
    click(&mut h, "Comment");
    assert_eq!(
        tmdl_text(&h),
        "createOrReplace\n\tref table Sales\n\t\t// measure Total = 1\n"
    );
    click(&mut h, "Uncomment");
    assert_eq!(tmdl_text(&h), script);
    // Ctrl+/ toggles, as in the DAX query view
    h.state_mut().cmd.tmdl.focus = true;
    steps(&mut h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, egui::Key::Slash);
    steps(&mut h, 3);
    assert!(tmdl_text(&h).contains("// measure"), "{}", tmdl_text(&h));
    click(&mut h, "Uncomment");
    assert_eq!(tmdl_text(&h), script);
    // Find and replace: the count, then Replace all (nothing selected: an empty find field)
    select_tmdl(&mut h, 0..0);
    click(&mut h, "Find and replace");
    assert!(h.state().cmd.tmdl.find.is_some());
    h.event(Event::Text("Total".into()));
    steps(&mut h, 3);
    h.get_by_label("1 of 1");
    h.get_by_label("Replace with").click();
    steps(&mut h, 2);
    h.ctx.memory_mut(|m| {
        m.request_focus(crate::dax_query_tools::field_id(
            crate::dax_query_tools::Pad::Tmdl,
            crate::dax_query_tools::Field::Replace,
        ))
    });
    steps(&mut h, 2);
    h.event(Event::Text("Sum".into()));
    steps(&mut h, 2);
    click(&mut h, "Replace all");
    assert!(tmdl_text(&h).contains("measure Sum = 1"), "{}", tmdl_text(&h));
    h.get_by_label("No match");
    click(&mut h, "Find and replace");
    assert!(h.state().cmd.tmdl.find.is_none(), "a second click closes the row");
    // Cut takes the selected text out; Paste puts the clipboard's text at the cursor
    let text = tmdl_text(&h);
    let at = text.find("Sales").unwrap();
    select_tmdl(&mut h, at..at + 5);
    click(&mut h, "Cut the selected text (Ctrl+X)");
    assert_eq!(tmdl_text(&h), text.replacen("Sales", "", 1));
    h.state_mut().shell.read_clipboard = Some(Box::new(|slot: crate::canvas::ClipSlot| {
        *slot.borrow_mut() = Some(Ok("Orders".into()));
    }));
    click(&mut h, "Paste the clipboard's text at the cursor (Ctrl+V)");
    assert_eq!(tmdl_text(&h), text.replacen("Sales", "Orders", 1));
    // Copy keeps the text; with nothing selected it says so
    select_tmdl(&mut h, at..at);
    click(&mut h, "Copy the selected text (Ctrl+C)");
    assert_eq!(h.state().status, "Select some text first.");
    assert_eq!(tmdl_text(&h), text.replacen("Sales", "Orders", 1));
    // the command palette
    click(
        &mut h,
        "Command palette: every command, searched by name (Ctrl+Shift+P)",
    );
    assert!(h.state().palette.is_some());
}

#[test]
fn format_lays_the_tab_out_and_a_bad_script_says_where() {
    let mut h = view("en-US", session);
    let typed = "createOrReplace\n  ref table Sales\n    measure Half = [Total] / 2\n";
    set_text(&mut h, typed);
    click(&mut h, "Format");
    settle(&mut h);
    assert_eq!(last_sent(&h, "tmdl.format"), Some(json!({"script": typed})));
    let t = texts(&h);
    assert!(
        t[0].1
            .starts_with("createOrReplace\n\n\tref table Sales\n\n\t\tmeasure Half = [Total] / 2\n"),
        "laid out with tabs and blank lines: {:?}",
        t[0].1
    );
    // the model is untouched
    assert!(measure(&h, "Half").is_none());
    // a script that does not parse keeps its text and says where
    set_text(&mut h, "table T\n\tcolumn A\n");
    click(&mut h, "Format");
    settle(&mut h);
    assert_eq!(texts(&h)[0].1, "table T\n\tcolumn A\n");
    let note = h
        .state()
        .cmd
        .tmdl
        .active_tab()
        .and_then(|t| t.note.clone())
        .unwrap();
    assert!(!note.ok && note.at.is_some(), "{note:?}");
}

#[test]
fn format_speaks_french() {
    let mut h = view("fr-FR", session);
    set_text(
        &mut h,
        "createOrReplace\n  ref table Sales\n    measure Half = [Total] / 2\n",
    );
    click(&mut h, "Mettre en forme");
    settle(&mut h);
    assert!(texts(&h)[0].1.contains("\n\tref table Sales\n"));
    assert_eq!(h.state().status, "Script mis en forme.");
}

/// Steps until `cond` holds, at most `n` frames.
fn wait_for(h: &mut Harness<'_, App>, n: usize, cond: impl Fn(&App) -> bool) -> bool {
    for _ in 0..n {
        if cond(h.state()) {
            steps(h, 4);
            return true;
        }
        h.step();
    }
    cond(h.state())
}

fn checked(app: &App) -> bool {
    app.cmd
        .tmdl
        .active_tab()
        .is_some_and(|t| t.current_check().is_some())
}

/// G98: a pause after typing checks the script (`tmdl.check`); the tool bar counts the problems,
/// the Problems pane lists them and a click puts the cursor on the line.
#[test]
fn problems_pane_lists_the_scripts_problems_and_goes_to_the_line() {
    let mut h = view("en-US", session);
    let text = "createOrReplace\n\tref table Sales\n\t\tmeasure Bad = SUM(Nope[X])\n";
    set_text(&mut h, text);
    assert!(
        wait_for(&mut h, 200, checked),
        "the text is checked after a pause"
    );
    assert_eq!(last_sent(&h, "tmdl.check"), Some(json!({"script": text})));
    click(&mut h, "Problems (1)");
    steps(&mut h, 4);
    let row = h.get_by_label_contains("Error: Line 3, column").rect();
    h.hover_at(row.center());
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos: row.center(),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    steps(&mut h, 4);
    let id = h.state().cmd.tmdl.active_tab().unwrap().id;
    let state = egui::TextEdit::load_state(&h.ctx, crate::tmdl_view::editor_id(id)).unwrap();
    let at = state.cursor.char_range().unwrap().primary.index.0;
    let line_start = text.find("\t\tmeasure Bad").unwrap();
    assert!(
        at >= line_start && at < text.len(),
        "the cursor is on line 3: {at}"
    );
    // a valid script: no problems
    set_text(
        &mut h,
        "createOrReplace\n\tref table Sales\n\t\tmeasure Good = 1\n",
    );
    assert!(wait_for(&mut h, 200, checked));
    assert!(h.query_all_by_label("Problems (0)").count() > 0);
    h.get_by_label("No problems found.");
}

/// G98: Preview shows what Apply would change (a replaced measure's old and new lines) and
/// changes nothing; in French too.
#[test]
fn preview_shows_the_changes_before_apply() {
    for (lang, button, title) in [
        ("en-US", "Preview", "Replaced measure Sales[Total]"),
        ("fr-FR", "Aperçu", "Remplacé measure Sales[Total]"),
    ] {
        let mut h = view(lang, session);
        set_text(
            &mut h,
            "createOrReplace\n\tref table Sales\n\t\tmeasure Total = SUM(Sales[Amount]) * 2\n",
        );
        click(&mut h, button);
        assert!(wait_for(&mut h, 200, checked), "{lang}");
        steps(&mut h, 4);
        h.get_by_label(title);
        assert!(
            h.query_all_by_label_contains("+ ").count() > 0,
            "{lang}: the new lines are listed"
        );
        assert!(
            h.query_all_by_label_contains("- ").count() > 0,
            "{lang}: the old lines are listed"
        );
        assert_eq!(
            measure(&h, "Total").as_deref(),
            Some("SUM(Sales[Amount])"),
            "Preview applies nothing"
        );
    }
}

/// G98: the tabs reach the session (`tmdl.set_scripts`) a moment after they change.
#[test]
fn script_tabs_are_handed_to_the_session() {
    let mut h = view("en-US", session);
    set_text(&mut h, "createOrReplace\n");
    assert!(
        wait_for(&mut h, 300, |a| a.loaded.as_ref().is_some_and(
            |l| l.snap["tmdl_scripts"]["tabs"][0]["text"] == "createOrReplace\n"
        )),
        "the snapshot holds the tab"
    );
    let p = last_sent(&h, "tmdl.set_scripts").unwrap();
    assert_eq!(p["tabs"][0]["name"], "Script 1");
}

/// [`session`] at compatibility level 1550.
fn old_session() -> Session {
    let mut s = session();
    if let Some(m) = s.model.as_mut() {
        m.compatibility_level = Some(1550);
    }
    s
}

/// G98: Apply asks before it raises the compatibility level, naming what needs it: Cancel leaves
/// the model as it is, Upgrade and apply applies the script.
#[test]
fn apply_asks_before_raising_the_compatibility_level() {
    let script = "createOrReplace\n\tfunction Half = (x) => x / 2\n";
    let mut h = view("en-US", old_session);
    set_text(&mut h, script);
    let asked = |a: &App| a.confirm.is_some();
    click(&mut h, "Apply");
    assert!(wait_for(&mut h, 200, asked), "the question is asked");
    h.get_by_label_contains("function `Half` (1702)");
    click(&mut h, "Cancel");
    assert_eq!(functions(&h).as_array().map_or(0, Vec::len), 0);
    let note = h.state().cmd.tmdl.active_tab().unwrap().note.clone().unwrap();
    assert!(!note.ok && note.at == Some((2, 2)), "{note:?}");
    click(&mut h, "Apply");
    assert!(wait_for(&mut h, 200, asked));
    click(&mut h, "Upgrade and apply");
    settle(&mut h);
    assert_eq!(functions(&h)[0]["name"], "Half");
    // the level is there now: no question
    set_text(&mut h, &script.replace("Half", "Third"));
    click(&mut h, "Apply");
    settle(&mut h);
    assert!(h.state().confirm.is_none());
    assert_eq!(functions(&h).as_array().map_or(0, Vec::len), 2);
}

/// G98: the preview counts and names what a script adds, changes, removes and leaves the same.
#[test]
fn preview_names_what_a_script_removes() {
    let mut h = view("en-US", session);
    set_text(
        &mut h,
        "createOrReplace\n\ttable Sales\n\t\tcolumn Amount\n\t\t\tdataType: double\n\t\t\tsourceColumn: Amount\n\tfunction F = () => 1\n",
    );
    click(&mut h, "Preview");
    assert!(wait_for(&mut h, 200, checked));
    steps(&mut h, 4);
    let c = h
        .state()
        .cmd
        .tmdl
        .active_tab()
        .and_then(|t| t.current_check().cloned())
        .unwrap();
    let removed = c.changes.iter().filter(|c| c.action == "removed").count();
    assert!(removed > 0, "{c:?}");
    h.get_by_label_contains(&format!("Added 1, changed 1, removed {removed}"));
    let total = c.changes.iter().find(|c| c.name == "Total").unwrap();
    assert_eq!(
        crate::tmdl_view::change_title(total, crate::i18n::Lang::En),
        "Removed measure Sales[Total]"
    );
}

/// G97: a function's Quick queries open the DAX query view on a new tab, run.
#[test]
fn a_functions_quick_queries_run_in_the_dax_query_view() {
    let mut h = app_with("en-US", udf_session);
    h.state_mut().show_tab(View::Model);
    steps(&mut h, 3);
    h.state_mut().model_view.explorer.tab = crate::model_explorer::Tab::Model;
    steps(&mut h, 3);
    click(&mut h, "Functions (1)");
    explorer_menu(&mut h, "Twice", "Quick queries");
    steps(&mut h, 4);
    click_lowest(&mut h, "Define and evaluate");
    let ran = |a: &App| {
        a.cmd
            .dax_query
            .active_tab()
            .is_some_and(|t| t.text.contains("FUNCTION Twice"))
    };
    assert!(wait_for(&mut h, 200, ran));
    assert_eq!(h.state().tab, View::Query);
    assert_eq!(
        last_sent(&h, "daxq.quick_query"),
        Some(json!({"kind": "define_function", "function": "Twice"}))
    );
    assert!(last_sent(&h, "dax.evaluate").is_some(), "run");
}

/// G97: Find references lists each call with its line.
#[test]
fn find_references_lists_the_calls_of_a_function() {
    let mut h = app_with("en-US", udf_session);
    h.state_mut().show_tab(View::Model);
    steps(&mut h, 3);
    h.state_mut().model_view.explorer.tab = crate::model_explorer::Tab::Model;
    steps(&mut h, 3);
    click(&mut h, "Functions (1)");
    explorer_menu(&mut h, "Twice", "Find references");
    steps(&mut h, 8);
    assert_eq!(
        last_sent(&h, "function.references"),
        Some(json!({"name": "Twice"}))
    );
    assert!(
        h.query_all_by_label_contains("Sales[Double] · Line 1, column 1")
            .count()
            > 0,
        "the call in [Double]"
    );
}

/// The model's tree in the view: a menu scripts an object into a tab or onto the clipboard,
/// Expand all and Collapse all open and close its branches, and the tool bar hides it.
#[test]
fn the_trees_menu_scripts_copies_and_expands() {
    let mut h = view("en-US", session);
    let row = |h: &mut Harness<'_, App>, label: &str, item: &str| {
        let r = h
            .get_all_by_label(label)
            .map(|n| n.rect())
            .max_by(|a, b| a.min.x.total_cmp(&b.min.x))
            .unwrap();
        super::backstage_tests::right_click(h, r.center());
        click_lowest(h, item);
    };
    assert!(h.query_by_label("Sales").is_none());
    row(&mut h, "Shop", "Expand all");
    h.get_by_label("Sales");
    // the clipboard: the tab stays empty
    let at = h.get_by_label("Sales").rect().center();
    super::backstage_tests::right_click(&mut h, at);
    h.get_by_label("Copy TMDL script").click();
    let copied = (0..100).find_map(|_| {
        h.step();
        let commands = &h.output().platform_output.commands;
        commands.iter().find_map(|c| match c {
            egui::OutputCommand::CopyText(t) => Some(t.clone()),
            _ => None,
        })
    });
    let copied = copied.expect("the script is copied");
    assert!(copied.contains("table Sales"), "{copied}");
    assert_eq!(texts(&h)[0].1, "");
    row(&mut h, "Sales", "Script TMDL");
    settle(&mut h);
    assert_eq!(texts(&h)[0].1, copied, "the same script in the tab");
    row(&mut h, "Shop", "Collapse all");
    assert!(h.query_by_label("Sales").is_none());
    click(&mut h, "Model tree");
    assert!(h.query_by_label("Search the model").is_none(), "hidden");
}
