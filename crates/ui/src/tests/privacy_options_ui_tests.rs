//! File › Options and settings › Options › Current file › Privacy (`options_dialog.rs`) through the
//! accessibility tree (egui_kittest, no GPU), over an engine session: the choice, once OK is
//! clicked, runs `source.firewall` and the page reads the file's value back from the snapshot, in
//! English and French.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use super::report_settings_ui_tests::open_page;
use crate::App;
use crate::shell::Caps;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    s.dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("m.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    h
}

fn ignored(h: &Harness<'_, App>) -> Value {
    h.state()
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/ignore_privacy_levels"))
        .cloned()
        .unwrap_or(Value::Null)
}

fn sent(h: &Harness<'_, App>) -> Vec<Value> {
    h.state()
        .sent
        .iter()
        .filter(|c| c.id == "source.firewall")
        .map(|c| c.params.clone())
        .collect()
}

#[test]
fn the_privacy_choice_runs_its_command_and_reads_back() {
    for (lang, file, options, page, ok, ignore, combine) in [
        (
            "en-US",
            "File",
            "Options and settings",
            "Privacy, current file",
            "OK",
            "Ignore the privacy levels: data of any source may be sent to another source",
            "Combine data according to each source's privacy level",
        ),
        (
            "fr-FR",
            "Fichier",
            "Options et paramètres",
            "Confidentialité, fichier actuel",
            "OK",
            "Ignorer les niveaux de confidentialité : les données d'une source peuvent être envoyées à une autre source",
            "Combiner les données selon le niveau de confidentialité de chaque source",
        ),
    ] {
        let mut h = app(lang);
        open_page(&mut h, file, options, page);
        assert_eq!(ignored(&h), json!(false), "{lang}");
        h.get_by_label(ignore).click();
        steps(&mut h, 3);
        assert!(sent(&h).is_empty(), "{lang}: nothing before OK");
        h.get_by_label(ok).click();
        steps(&mut h, 6);
        assert_eq!(sent(&h), vec![json!({"ignore_privacy_levels": true})], "{lang}");
        assert_eq!(
            ignored(&h),
            json!(true),
            "{lang}: the snapshot reads the file's value"
        );
        open_page(&mut h, file, options, page);
        h.get_by_label(combine).click();
        steps(&mut h, 3);
        h.get_by_label(ok).click();
        steps(&mut h, 6);
        assert_eq!(ignored(&h), json!(false), "{lang}");
        assert_eq!(sent(&h).len(), 2, "{lang}");
    }
}

/// A file's option to ignore the levels waits for the user's choice, and the levels the user
/// sets are kept in the settings and set again in the next local session.
#[test]
fn a_files_option_waits_for_the_user_and_levels_are_kept_in_the_settings() {
    let mut app = App::new(
        "en-US",
        engine_shell(Caps::DESKTOP, || {
            let mut s = session();
            if let Some(m) = s.model.as_mut() {
                m.extra
                    .insert("dataAccessOptions".into(), json!({"fastCombine": true}));
            }
            s
        }),
    )
    .with_sync_render();
    let kept = json!({"kind": "web", "source": "https://a.example", "level": "public"});
    app.prefs.privacy = crate::prefs::Prefs::from_json(&json!({ "privacy": [kept.clone()] })).privacy;
    app.open_path(Path::new("m.pbip"));
    let mut h = harness(app, (1400.0, 900.0));
    steps(&mut h, 6);
    let replayed: Vec<Value> = h
        .state()
        .sent
        .iter()
        .filter(|c| c.id == "source.privacy")
        .map(|c| c.params.clone())
        .collect();
    assert_eq!(replayed, vec![kept], "the kept level is set in the new session");

    open_page(&mut h, "File", "Options and settings", "Privacy, current file");
    assert_eq!(ignored(&h), json!(true), "the file asks");
    h.get_by_label_contains("This file asks to ignore the privacy levels. They are still enforced");

    h.state_mut().run(
        crate::actions::Call {
            id: "source.privacy",
            params: json!({"kind": "file", "source": "C:/data", "level": "private"}),
        },
        crate::app::Then::Nothing,
    );
    steps(&mut h, 6);
    let levels: Vec<&str> = h.state().prefs.privacy.iter().map(|l| l.level.as_str()).collect();
    assert_eq!(levels, vec!["public", "private"]);
}
