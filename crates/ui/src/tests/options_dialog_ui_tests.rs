//! The Options dialog (`options_dialog.rs`) through the accessibility tree (egui_kittest, no
//! GPU), over an engine session: File › Options and settings › Options opens it, the list shows
//! one page at a time, a change waits for OK and Cancel or Escape drop it, the keyboard reaches
//! the list and OK, and the search finds every option by its words in English and French.

use std::path::Path;

use bicraft_engine::Session;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use super::report_settings_ui_tests::{click_option, ok, open_options, open_page};
use crate::App;
use crate::i18n::Lang;
use crate::options_dialog::{Control, ITEMS, Page, search};
use crate::shell::Caps;

fn session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Region", "Amount"}, {{"North", 100}, {"South", 50}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Region", "data_type": "string"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    // (never written: the report has no file)
    s.set_kept_folder("no-such-folder".into());
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    h
}

fn sent(h: &Harness<'_, App>, id: &str) -> Vec<Value> {
    h.state()
        .sent
        .iter()
        .filter(|c| c.id == id)
        .map(|c| c.params.clone())
        .collect()
}

fn setting(h: &Harness<'_, App>, key: &str) -> Value {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer(&format!("/report/settings/{key}")))
        .cloned()
        .unwrap_or(Value::Null)
}

fn page(h: &Harness<'_, App>) -> Option<Page> {
    h.state().cmd.options.as_ref().map(|d| d.page)
}

const REPORT: &str = "Report settings, current file";

#[test]
fn choosing_a_page_shows_it_and_nothing_applies_before_ok() {
    let mut h = app("en-US");
    open_options(&mut h, "File", "Options and settings");
    // the file's data load first; one page at a time
    h.get_by_label("Autodetect new relationships after data is loaded");
    assert!(
        h.query_by_label("Let report readers personalize the visuals")
            .is_none()
    );
    h.get_by_label(REPORT).click();
    steps(&mut h, 3);
    assert_eq!(page(&h), Some(Page::ReportSettings));
    h.get_by_label("Let report readers personalize the visuals");
    assert!(
        h.query_by_label("Autodetect new relationships after data is loaded")
            .is_none()
    );
    // a change waits for OK
    click_option(&mut h, "Let report readers personalize the visuals");
    steps(&mut h, 3);
    assert!(sent(&h, "report.settings").is_empty());
    assert_eq!(setting(&h, "personalize_visuals"), json!(false));
    h.get_by_label("1 change, applied by OK");
    // Cancel drops it
    h.get_by_label("Cancel").click();
    steps(&mut h, 3);
    assert!(h.state().cmd.options.is_none());
    assert!(sent(&h, "report.settings").is_empty());
    // Escape too
    open_page(&mut h, "File", "Options and settings", REPORT);
    assert!(h.state().cmd.options.as_ref().unwrap().pending.is_empty());
    click_option(&mut h, "Let report readers personalize the visuals");
    steps(&mut h, 2);
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(h.state().cmd.options.is_none());
    assert!(sent(&h, "report.settings").is_empty());
    // a change taken back is no change
    open_page(&mut h, "File", "Options and settings", REPORT);
    click_option(&mut h, "Let report readers personalize the visuals");
    steps(&mut h, 2);
    click_option(&mut h, "Let report readers personalize the visuals");
    steps(&mut h, 2);
    assert!(h.state().cmd.options.as_ref().unwrap().pending.is_empty());
    // OK runs one command with every value changed
    click_option(&mut h, "Let report readers personalize the visuals");
    steps(&mut h, 2);
    click_option(&mut h, "Let visuals drill through to pages of other reports");
    steps(&mut h, 2);
    h.get_by_label("2 changes, applied by OK");
    ok(&mut h);
    assert_eq!(
        sent(&h, "report.settings"),
        vec![json!({"personalize_visuals": true, "cross_report_drillthrough": true})]
    );
    assert_eq!(setting(&h, "personalize_visuals"), json!(true));
    assert_eq!(setting(&h, "cross_report_drillthrough"), json!(true));
}

#[test]
fn the_keyboard_reaches_the_page_list_and_ok() {
    let mut h = app("en-US");
    open_options(&mut h, "File", "Options and settings");
    // the list has the focus, on the page shown
    assert!(h.get_by_label("Data load, current file").is_focused());
    // Tab goes through the list and the page to OK, never out of the dialog
    let mut saw_list = false;
    let mut saw_ok = false;
    for _ in 0..80 {
        h.key_press(Key::Tab);
        steps(&mut h, 1);
        saw_list |= h.get_by_label("Report settings, current file").is_focused();
        if h.get_by_label("OK").is_focused() {
            saw_ok = true;
            break;
        }
    }
    assert!(saw_list, "Tab reaches the page list");
    assert!(saw_ok, "Tab reaches OK");
    assert!(h.state().cmd.options.is_some());
    // Ctrl+F: the search box
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    steps(&mut h, 3);
    assert!(h.get_by_label("Search settings").is_focused());
    // Escape with an empty box cancels
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(h.state().cmd.options.is_none());
    // Enter on a focused page row opens it; Enter with nothing focused is OK
    open_options(&mut h, "File", "Options and settings");
    h.get_by_label(REPORT).focus();
    steps(&mut h, 2);
    h.key_press(Key::Enter);
    steps(&mut h, 3);
    assert_eq!(page(&h), Some(Page::ReportSettings));
    click_option(&mut h, "Let report readers personalize the visuals");
    steps(&mut h, 2);
    // nothing focused
    if let Some(id) = h.ctx.memory(|m| m.focused()) {
        h.ctx.memory_mut(|m| m.surrender_focus(id));
    }
    h.key_press(Key::Enter);
    steps(&mut h, 4);
    assert!(h.state().cmd.options.is_none(), "Enter is OK");
    assert_eq!(setting(&h, "personalize_visuals"), json!(true));
}

/// Types `words` in the search box, focused with Ctrl+F.
fn find(h: &mut Harness<'_, App>, name: &str, words: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    steps(h, 2);
    h.get_by_label(name).type_text(words);
    steps(h, 3);
}

#[test]
fn the_search_opens_the_option_found_and_focuses_it() {
    let mut h = app("en-US");
    open_options(&mut h, "File", "Options and settings");
    find(&mut h, "Search settings", "filter TYPES");
    h.get_by_label("1 setting matches");
    // the results replace the list, grouped under their page
    assert!(h.query_by_label("Data load, global").is_none());
    h.get_by_label("Report settings, current file");
    let result = "Allow users to change filter types, Report settings, current file";
    h.get_by_label(result).click();
    steps(&mut h, 4);
    assert_eq!(page(&h), Some(Page::ReportSettings));
    assert!(h.get_by_label("Allow users to change filter types").is_focused());
    assert!(
        h.state().cmd.options.as_ref().unwrap().flash.is_some(),
        "it is marked"
    );
    // Down from the box goes to the results
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    steps(&mut h, 2);
    h.key_press(Key::ArrowDown);
    steps(&mut h, 3);
    assert!(h.get_by_label(result).is_focused());
    // the empty state names the words; Escape in the box clears it, a second one cancels
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    steps(&mut h, 2);
    h.get_by_label("Search settings").type_text("zq");
    steps(&mut h, 3);
    h.get_by_label("No setting matches “filter TYPESzq”");
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert_eq!(h.state().cmd.options.as_ref().map(|d| d.query.as_str()), Some(""));
    h.get_by_label("Data load, global");
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(h.state().cmd.options.is_none());
    // a note of an option BIcraft does not apply is found too
    open_options(&mut h, "File", "Options and settings");
    find(&mut h, "Search settings", "python");
    h.get_by_label("Python home directory and Python IDE, Python scripting, global")
        .click();
    steps(&mut h, 4);
    assert_eq!(page(&h), Some(Page::PythonScripting));
    h.get_by_label_contains(
        "Not applied by BIcraft: BIcraft runs Python scripts in Power Query only when the caller allows them",
    );
}

#[test]
fn the_search_ignores_case_and_accents_and_reads_english_in_french() {
    let mut h = app("fr-FR");
    open_options(&mut h, "Fichier", "Options et paramètres");
    // case, and no accents typed
    find(&mut h, "Rechercher un paramètre", "DETECTER les types");
    let found = "Détecter les types et les en-têtes de colonnes à la lecture des fichiers et des données web, Chargement des données, global";
    h.get_by_label(found);
    // the English label finds the French option
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    find(&mut h, "Rechercher un paramètre", "Personalize visuals");
    h.get_by_label("1 paramètre correspond");
    h.get_by_label("Permettre aux lecteurs du rapport de personnaliser les visuels, Paramètres du rapport, fichier actuel")
        .click();
    steps(&mut h, 4);
    assert_eq!(page(&h), Some(Page::ReportSettings));
    assert!(
        h.get_by_label("Permettre aux lecteurs du rapport de personnaliser les visuels")
            .is_focused()
    );
    // back in the box (Ctrl+F), Escape clears it
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    steps(&mut h, 2);
    h.key_press(Key::Escape);
    steps(&mut h, 2);
    assert!(h.state().cmd.options.is_some());
    find(&mut h, "Rechercher un paramètre", "zzq");
    h.get_by_label("Aucun paramètre ne correspond à « zzq »");
}

#[test]
fn what_bicraft_does_not_apply_is_folded_under_one_line() {
    let mut h = app("en-US");
    crate::options_dialog::open(h.state_mut(), Page::GlobalDataLoad);
    steps(&mut h, 3);
    h.get_by_label("Detect column types and headers when reading files and web data");
    assert!(h.query_by_label("Background data").is_none(), "folded");
    let notes = ITEMS
        .iter()
        .filter(|i| i.page == Page::GlobalDataLoad && i.control == Control::NotApplied)
        .count();
    h.get_by_label(&format!("{notes} options BIcraft does not apply"))
        .click();
    steps(&mut h, 8);
    h.get_by_label("Background data");
}

#[test]
fn options_open_with_no_file_on_the_global_pages() {
    let app = App::new("en-US", engine_shell(Caps::DESKTOP, session)).with_sync_render();
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    h.get_by_label("Options and settings").click();
    steps(&mut h, 3);
    h.get_by_label("Options").click();
    steps(&mut h, 4);
    assert_eq!(page(&h), Some(Page::GlobalRegional));
    h.get_by_label("Data load, global");
    assert!(h.query_by_label("Data load, current file").is_none());
    assert!(h.state().backstage.is_some(), "the File view stays");
    // the search offers no option of a file
    find(&mut h, "Search settings", "autodetect");
    h.get_by_label("No setting matches “autodetect”");
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    h.key_press(Key::Escape);
    steps(&mut h, 3);
    assert!(h.state().cmd.options.is_none());
    // the Settings button too
    h.get_by_label("Settings").click();
    steps(&mut h, 4);
    assert_eq!(page(&h), Some(Page::GlobalRegional));
    h.get_by_label("Data load, global");
}

/// Every control and note of every page is found by its own label, in both languages, and its
/// page draws it under that label: the search and the pages read one table.
#[test]
fn every_option_is_found_by_its_own_label_and_drawn_on_its_page() {
    for l in [Lang::En, Lang::Fr] {
        for (i, item) in ITEMS.iter().enumerate().filter(|(_, i)| i.listed()) {
            let label = l.t(item.label.0, item.label.1);
            assert!(search(l, label).contains(&i), "{l:?}: {label}");
        }
    }
    let mut h = app("en-US");
    for p in Page::ALL {
        crate::options_dialog::open(h.state_mut(), p);
        steps(&mut h, 3);
        // what BIcraft does not apply is under one line
        if let Some(fold) = h.query_by_label_contains("BIcraft does not apply") {
            fold.click();
            steps(&mut h, 8);
        }
        for item in ITEMS.iter().filter(|i| i.page == p && i.listed()) {
            // drawn only while the file asks to ignore the privacy levels (privacy tests)
            if item.control == Control::FirewallAsk {
                continue;
            }
            let label = item.label.0;
            assert!(
                h.get_all_by_label(label).next().is_some(),
                "{p:?}: {label} is drawn"
            );
        }
        h.state_mut().cmd.options = None;
        steps(&mut h, 2);
    }
}

/// With no file open, the proxy is set all the same: the first file may be behind it.
#[test]
fn the_proxy_is_set_before_any_file_is_open() {
    let asked = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let to = std::rc::Rc::clone(&asked);
    let mut shell = engine_shell(Caps::DESKTOP, session);
    shell.without_file = Some(Box::new(move |id, p| {
        to.borrow_mut().push((id.to_string(), p.clone()));
        Ok(json!({"mode": "address"}))
    }));
    let mut h = harness(App::new("en-US", shell).with_sync_render(), (1400.0, 900.0));
    steps(&mut h, 3);
    crate::options_dialog::open(h.state_mut(), Page::Network);
    steps(&mut h, 3);
    h.get_by_label("Set the proxy…").click();
    steps(&mut h, 4);
    assert_eq!(h.state().form.as_ref().map(|f| f.id), Some("source.proxy"));
    let params = json!({"address": "http://proxy.example.test:3128"});
    let call = crate::actions::Call {
        id: "source.proxy",
        params: params.clone(),
    };
    assert!(h.state_mut().run(call, crate::app::Then::Form));
    steps(&mut h, 2);
    // (the dialog also asks what is kept on this computer, which needs no file either)
    let set: Vec<_> = asked.take();
    let set: Vec<_> = set
        .iter()
        .filter(|(id, _)| id != crate::kept_page::KEPT)
        .collect();
    assert_eq!(set, [&("source.proxy".to_string(), params)]);
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
    // any other command still needs a file
    let other = crate::actions::Call {
        id: "file.save",
        params: json!({}),
    };
    assert!(!h.state_mut().run(other, crate::app::Then::Nothing));
}

/// The Network page opens the form of the network's proxy, and is there again once the form closes; the
/// password is neither shown nor kept in the window's history.
#[test]
fn the_network_page_opens_the_proxys_form() {
    let mut h = app("en-US");
    crate::options_dialog::open(h.state_mut(), Page::Network);
    steps(&mut h, 3);
    h.get_by_label("Set the proxy…").click();
    steps(&mut h, 4);
    let form = h.state().form.as_ref().map(|f| f.id);
    assert_eq!(form, Some("source.proxy"));
    h.get_by_role_and_label(egui::accesskit::Role::PasswordInput, "Password");
    // (refused before anything is kept: an address with a user name in it)
    let params =
        json!({"address": "http://jane@proxy.example.test:1", "user": "jane", "password": "hunter2"});
    let call = crate::actions::Call {
        id: "source.proxy",
        params,
    };
    h.state_mut().run(call, crate::app::Then::Nothing);
    let sent = &h.state().sent;
    assert_eq!(sent.last().map(|c| c.id), Some("source.proxy"));
    assert!(sent.iter().all(|c| !c.params.to_string().contains("hunter2")));
    h.key_press(Key::Escape);
    steps(&mut h, 4);
    assert!(h.state().form.is_none());
    assert_eq!(page(&h), Some(Page::Network));
}
