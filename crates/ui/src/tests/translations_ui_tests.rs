//! The translation spreadsheets' dialogs through the accessibility tree (egui_kittest, no GPU,
//! G150): Modeling › Export translations writes the file the Save dialog names; Import
//! translations takes the upload, previews the one change and applies it as one
//! `translations.import`, the result said in a live region and the status bar; the French labels.

use std::path::Path;

use bicraft_engine::Session;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::{Caps, Picked};

/// Sales(Amount, City) with a fr-FR culture that translates City.
fn session() -> Session {
    let mut s = Session::new();
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.import",
            json!({"name": "Sales", "csv": "Amount,City\n1.5,Lille\n2,Nice\n"}),
        ),
        ("culture.add", json!({"name": "fr-FR"})),
        (
            "translation.set",
            json!({"culture": "fr-FR", "object": {"table": "Sales", "column": "City"}, "property": "caption", "value": "Ville"}),
        ),
        ("report.new", json!({})),
    ] {
        s.execute(id, &p).unwrap();
    }
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str, save_to: Option<&Path>, upload: Option<Vec<u8>>) -> Harness<'static, App> {
    let mut shell = engine_shell(Caps::DESKTOP, session);
    if let Some(p) = save_to {
        let p = p.to_path_buf();
        shell.pick_save = Some(Box::new(move |_, _, _, _, slot| {
            *slot.borrow_mut() = Some(Some(p.clone()))
        }));
    }
    if let Some(bytes) = upload {
        shell.upload = Some(Box::new(move |_, _, exts, _, slot| {
            assert_eq!(exts, ["xlsx", "csv"]);
            *slot.borrow_mut() = Some(Picked::File {
                name: "fr.csv".into(),
                bytes: bytes.clone(),
            });
        }));
    }
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    // wide enough for the Model tab's Translations group, French labels included
    let mut h = harness(app, (2200.0, 900.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h.state_mut().ribbon_tab = RTab::Model;
    steps(&mut h, 2);
    h
}

fn click(h: &mut Harness<'_, App>, label: &str) {
    h.get_by_label(label).click();
    steps(h, 6);
}

fn last_sent(h: &Harness<'_, App>, id: &str) -> Option<Value> {
    h.state()
        .sent
        .iter()
        .rev()
        .find(|c| c.id == id)
        .map(|c| c.params.clone())
}

#[test]
fn export_writes_the_file_the_save_dialog_names() {
    let dir = std::env::temp_dir().join(format!("bicraft-ui-translations-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let out = dir.join("fr.csv");
    let mut h = app("en-US", Some(&out), None);
    super::ribbon_tests::pick(&mut h, "Export translations");
    assert!(h.state().cmd.translations_export.is_some());
    h.get_by_label(".csv (UTF-8, comma-separated)").click();
    steps(&mut h, 2);
    h.get_by_label("Only the rows missing a translation").click();
    steps(&mut h, 2);
    click(&mut h, "Export…");
    let p = last_sent(&h, "translations.export").expect("translations.export was not sent");
    assert_eq!(p["cultures"], json!(["fr-FR"]));
    assert_eq!(p["format"], "csv");
    assert_eq!(p["missing_only"], true);
    h.get_by_label_contains("Written:");
    let text = std::fs::read_to_string(&out).unwrap();
    assert!(
        text.contains("column,'Sales'[Amount],caption,Amount,\r\n"),
        "{text}"
    );
    assert!(!text.contains("Ville"), "missing only: {text}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn import_previews_then_applies_one_change() {
    let csv = "Kind,Object,Property,Default,fr-FR\r\ncolumn,'Sales'[City],caption,City,Cité\r\ncolumn,'Sales'[Gone],caption,Gone,X\r\n";
    let mut h = app("en-US", None, Some(csv.as_bytes().to_vec()));
    super::ribbon_tests::pick(&mut h, "Import translations");
    assert!(h.state().cmd.translations_import.is_some(), "the dialog is open");
    // Apply waits for a preview
    assert!(last_sent(&h, "translations.import").is_none());
    click(&mut h, "Choose a file…");
    steps(&mut h, 6);
    let p = last_sent(&h, "translations.import").expect("the preview was not sent");
    assert_eq!(p["preview"], true);
    assert_eq!(p["format"], "csv");
    h.get_by_label_contains(
        "1 translation(s) to set, 0 culture(s) to add; 1 row(s) for objects no longer in the model",
    );
    h.get_by_label_contains("fr-FR · column 'Sales'[City] · caption: Ville → Cité");
    click(&mut h, "Apply");
    steps(&mut h, 6);
    let p = last_sent(&h, "translations.import").unwrap();
    assert!(p.get("preview").is_none(), "{p}");
    assert!(p["data"].is_string());
    assert!(
        h.state().status.contains("Set 1 translation(s)"),
        "{}",
        h.state().status
    );
    // said in the dialog's live region and in the status bar
    assert_eq!(h.get_all_by_label_contains("Undo reverts the import").count(), 2);
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn the_dialogs_speak_french() {
    let mut h = app("fr-FR", None, None);
    super::ribbon_tests::pick(&mut h, "Exporter les traductions");
    h.get_by_label("Seulement les lignes sans traduction");
    h.state_mut().cmd.translations_export = None;
    steps(&mut h, 2);
    super::ribbon_tests::pick(&mut h, "Importer les traductions");
    h.get_by_label_contains("Les cellules vides ne changent rien");
    h.get_by_label("Aperçu");
}
