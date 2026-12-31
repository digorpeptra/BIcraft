//! Choosing the interface's language (`language.rs`): in Options and on the start screen, kept in
//! the settings, against the system's and `--lang`, and followed by the open sessions. The
//! pseudo-language stands for one no native speaker has read.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::report_settings_ui_tests::{ok, open_page};
use super::{MemStore, fixed, harness};
use crate::App;
use crate::i18n::Lang;
use crate::shell::{Caps, Shell};

fn kept(shell: Shell, v: Value) -> (Shell, MemStore) {
    let store = MemStore::default();
    *store.0.borrow_mut() = v;
    let shell = Shell {
        prefs: Some(Box::new(store.clone())),
        ..shell
    };
    (shell, store)
}

/// [`super::harness`] where a character without a font is a box, as in the app: the list of
/// languages names each in its own letters.
pub(super) fn boxes_allowed(app: App, (w, h): (f32, f32)) -> Harness<'static, App> {
    Harness::builder()
        .with_size(egui::vec2(w, h))
        .allow_missing_glyphs()
        .build_ui_state(
            |ui, app: &mut App| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        )
}

#[test]
fn the_language_chosen_wins_over_the_systems_and_lang_over_both() {
    let start = |system: &str, language: &str, given: bool| {
        let (mut shell, _) = kept(fixed(Caps::DESKTOP, None), json!({ "language": language }));
        shell.lang_given = given;
        App::new(system, shell).lang
    };
    assert_eq!(start("fr-FR", "", false), Lang::Fr);
    assert_eq!(start("fr-FR", "en", false), Lang::En);
    assert_eq!(start("fr-FR", "en", true), Lang::Fr);
    // a language this version does not have, in the settings or in the system
    assert_eq!(start("fr-FR", "tlh", false), Lang::Fr);
    assert_eq!(start("tlh", "", false), Lang::En);
}

#[test]
fn the_start_screen_changes_the_language_and_keeps_it() {
    let (shell, store) = kept(fixed(Caps::DESKTOP, None), Value::Null);
    let mut h = boxes_allowed(App::new("en-US", shell), (1280.0, 900.0));
    steps(&mut h, 4);
    h.get_by_label("Language").click();
    steps(&mut h, 3);
    h.get_by_label("System language (English)");
    h.get_by_label("Français").click();
    steps(&mut h, 3);
    h.get_by_label("Ouvrir un fichier…");
    assert_eq!(store.0.borrow()["language"], "fr");
}

#[test]
fn options_change_the_language_at_ok_and_the_open_session_follows() {
    let (shell, store) = kept(engine_shell(Caps::DESKTOP, Session::new), Value::Null);
    let mut app = App::new("en-US", shell).with_sync_render();
    app.open_path(Path::new("r.pbip"));
    let mut h = boxes_allowed(app, (1400.0, 900.0));
    steps(&mut h, 6);
    open_page(
        &mut h,
        "File",
        "Options and settings",
        "Regional settings, global",
    );
    h.get_by_role_and_label(Role::ComboBox, "Application language")
        .click();
    steps(&mut h, 3);
    h.get_by_label("Français").click();
    steps(&mut h, 3);
    assert_eq!(h.state().lang, Lang::En, "nothing before OK");
    ok(&mut h);
    steps(&mut h, 6);
    assert_eq!(h.state().lang, Lang::Fr);
    assert_eq!(store.0.borrow()["language"], "fr");
    let snap = &h.state().loaded.as_ref().unwrap().snap;
    assert_eq!(snap["ui"]["language"], "fr", "{}", snap["ui"]);
    // the same file is the same tab
    h.state_mut().open_path(Path::new("r.pbip"));
    steps(&mut h, 3);
    assert_eq!(h.state().doc_tabs().0.len(), 1);
}

/// A language not reviewed has a link to its file beside the choice in Options, and the start
/// screen carries no note about it.
#[test]
fn a_language_not_reviewed_links_to_its_file_in_options_only() {
    for (lang, link) in [("fr", Some("Améliorer cette traduction")), ("en", None)] {
        let mut h = harness(App::new(lang, fixed(Caps::DESKTOP, None)), (1280.0, 900.0));
        steps(&mut h, 4);
        for note in [
            "Traduction automatique",
            "Automatic translation",
            "Améliorer cette",
            "Improve this",
        ] {
            assert!(
                h.query_by_label_contains(note).is_none(),
                "{lang}: {note} on the start screen"
            );
        }
        let page = crate::options_dialog::Page::GlobalRegional;
        crate::options_dialog::open(h.state_mut(), page);
        steps(&mut h, 4);
        match link {
            Some(link) => assert!(h.query_by_label(link).is_some(), "{lang}"),
            None => assert!(h.query_by_label_contains("Improve this").is_none(), "{lang}"),
        }
    }
}

/// A language whose letters no font has: English, which can be read, and the setting stays.
#[test]
fn a_language_without_a_font_gives_way_to_english() {
    let (mut shell, store) = kept(fixed(Caps::DESKTOP, None), json!({"language": "ja"}));
    shell.find_faces = Some(crate::shell::FindFaces {
        find: Box::new(|_, found| found(Vec::new())),
        on_server: false,
    });
    let app = App::new("ja-JP", shell);
    assert_eq!(app.lang.tag(), "ja");
    let mut h = boxes_allowed(app, (1280.0, 900.0));
    steps(&mut h, 6);
    assert_eq!(h.state().lang, Lang::En);
    assert!(
        h.state().status.contains("No installed font"),
        "{}",
        h.state().status
    );
    assert_eq!(store.0.borrow()["language"], "ja");
    // chosen again, it still cannot be read
    h.state_mut().set_language("ja");
    steps(&mut h, 3);
    assert_eq!(h.state().lang, Lang::En);
}

/// In the page of a server's reader, whose words the server writes: a language chosen is told to the
/// server and the report asked again; one the site gives is used without being kept as the reader's.
#[test]
fn a_servers_reader_tells_the_server_the_language_chosen() {
    use std::cell::RefCell;
    use std::rc::Rc;

    use crate::source::{Driver, Request, Running, Server};

    struct Asked(Rc<RefCell<Vec<String>>>);
    impl Driver for Asked {
        fn request(&self, r: Request) {
            let said = match r {
                Request::Command { id, .. } => id,
                Request::Reload => "asked again".into(),
                _ => return,
            };
            self.0.borrow_mut().push(said);
        }
    }
    let log = Rc::new(RefCell::new(Vec::new()));
    let (asked, told) = (Rc::clone(&log), Rc::clone(&log));
    let shell = Shell::new(Caps::BROWSER, move |_, _| {
        Running::Driven(Box::new(Asked(Rc::clone(&asked))))
    });
    let (mut shell, store) = kept(shell, json!({}));
    shell.tell_language = Some(Box::new(move |tag| told.borrow_mut().push(format!("told {tag}"))));
    let mut app = App::new("en-US", shell);
    app.open_server(Server {
        url: "http://127.0.0.1:1".into(),
        workspace: "w".into(),
        token: String::new(),
    });
    let mut h = harness(app, (1000.0, 700.0));
    steps(&mut h, 3);
    log.borrow_mut().clear();
    h.state_mut().set_language("fr");
    assert_eq!(*log.borrow(), ["told fr", "asked again"]);
    assert_eq!(
        (h.state().lang, store.0.borrow()["language"].as_str()),
        (Lang::Fr, Some("fr"))
    );
    log.borrow_mut().clear();
    h.state_mut().speak("en-GB");
    assert_eq!(*log.borrow(), ["told en-GB", "asked again"]);
    assert_eq!(
        (h.state().lang, store.0.borrow()["language"].as_str()),
        (Lang::En, Some("fr"))
    );
}
