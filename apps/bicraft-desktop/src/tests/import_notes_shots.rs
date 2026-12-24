//! Screenshots of the Import notes dialog, its status bar button and Redact a copy's list of what
//! would be replaced (G103, G104) drawn with wgpu (`--features gpu-tests`), saved into
//! `BICRAFT_DESKTOP_SHOTS` when set: light, dark and French.

use std::path::PathBuf;

use bicraft_ui::backstage::{Backstage, Page, Task};
use bicraft_ui::theme::Brightness;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::redact_shots::{hub, save};
use super::{Temp, ready, wait};
use crate::App;

fn opened(lang: &str, b: Brightness, path: &std::path::Path) -> Harness<'static, App> {
    let mut app = crate::app(lang, None).with_sync_render();
    app.set_theme(b);
    app.open_path(path);
    Harness::builder()
        .with_size(egui::vec2(1400.0, 860.0))
        .wgpu()
        .build_ui_state(
            |ui, app: &mut App| {
                app.logic(ui.ctx());
                app.ui(ui);
            },
            app,
        )
}

#[test]
fn import_notes_screenshots() {
    let shots = bicraft_env::var_os("BICRAFT_DESKTOP_SHOTS").map(PathBuf::from);
    let dir = Temp::new("import-notes-shots");
    let lake = dir.path().join("model.json");
    let doc = json!({"name": "Lake", "schemas": ["x"], "entities": [
        {"$type": "LocalEntity", "name": "Orders", "schemas": ["x"], "attributes": [{"name": "Id", "dataType": "int64"}]},
        {"$type": "ReferenceEntity", "name": "Clients", "source": "Customers", "modelId": "m"}]});
    std::fs::write(&lake, doc.to_string()).unwrap();
    let project = hub(dir.path());
    for (lang, name, b, title, preview, shown) in [
        (
            "en-US",
            "light",
            Brightness::Light,
            "In the file, but not in the model",
            "Show what would be replaced",
            "would be replaced ·",
        ),
        (
            "fr-FR",
            "dark",
            Brightness::Dark,
            "Dans le fichier, mais pas dans le modèle",
            "Afficher ce qui serait remplacé",
            "seraient remplacées ·",
        ),
    ] {
        let mut h = opened(lang, b, &lake);
        wait(&mut h, "the snapshot", |a: &App| a.loaded.is_some());
        for _ in 0..4 {
            h.step();
        }
        h.get_by_label(title);
        assert!(h.state().status.contains("model.json"), "{}", h.state().status);
        save(&mut h, &shots, &format!("import-notes-{name}-{lang}"));

        let mut h = opened(lang, b, &project);
        wait(&mut h, "the first snapshot", ready);
        let mut bs = Backstage::new(Page::Export);
        bs.task = Task::Redact;
        h.state_mut().backstage = Some(bs);
        h.step();
        h.step();
        h.get_by_label(preview).click();
        wait(&mut h, "the list", |a: &App| {
            matches!(&a.output, Some(("redact", Some(Ok(_)))))
        });
        h.step();
        h.step();
        h.get_by_label_contains(shown);
        save(&mut h, &shots, &format!("redact-preview-{name}-{lang}"));
    }
}
