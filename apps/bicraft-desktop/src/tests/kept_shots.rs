//! Screenshots of File › Options › Kept on this computer (G976) drawn with wgpu (`--features gpu-tests`), saved into
//! `BICRAFT_DESKTOP_SHOTS` when set: light, dark and French, over a folder of the test's.

use std::path::PathBuf;

use bicraft_ui::theme::Brightness;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::redact_shots::{hub, save};
use super::{Temp, ready, wait};
use crate::App;

#[test]
fn kept_screenshots() {
    let shots = bicraft_env::var_os("BICRAFT_DESKTOP_SHOTS").map(PathBuf::from);
    for (lang, name, theme, total, remove) in [
        (
            "en-US",
            "light",
            Brightness::Light,
            "64.1 MB, 4 files",
            "Remove: Files already checked",
        ),
        (
            "en-US",
            "dark",
            Brightness::Dark,
            "64.1 MB, 4 files",
            "Remove: Files already checked",
        ),
        (
            "fr-FR",
            "light",
            Brightness::Light,
            "64,1 Mo, 4 fichiers",
            "Supprimer : Fichiers déjà vérifiés",
        ),
    ] {
        // (a window keeps its own last state as it closes: a folder for each)
        let dir = Temp::new("kept-shots");
        let path = hub(dir.path());
        // each begins as its kind does and names no source: the window that opens removes what it cannot read
        let of = |head: &[u8], size: usize| [head, &vec![0u8; size]].concat();
        for (file, bytes) in [
            (
                format!("tables/{}.rows", "0a".repeat(32)),
                of(b"BCTABLE\x03", 43 << 20),
            ),
            (
                format!("tables/{}.rows", "0b".repeat(32)),
                of(b"BCTABLE\x03", 12 << 20),
            ),
            (
                format!("aggregations/{}.aggs", "0a".repeat(16)),
                of(b"BCAGGS\x00\x03", 9 << 20),
            ),
            (
                format!("last-state/{}.last", "0a".repeat(32)),
                of(
                    &[b"BCLAST\x00\x02".as_slice(), &[0; 32], &[2, 0, 0, 0], b"[]"].concat(),
                    90_000,
                ),
            ),
        ] {
            let f = dir.path().join("kept").join(file);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, bytes).unwrap();
        }
        let mut app = crate::app(lang, None).with_sync_render();
        app.set_theme(theme);
        app.open_path(&path);
        let mut h = Harness::builder()
            .with_size(egui::vec2(1100.0, 760.0))
            .with_pixels_per_point(2.0)
            .wgpu()
            .build_ui_state(
                |ui, app: &mut App| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        wait(&mut h, "the first snapshot", ready);
        bicraft_ui::options_dialog::open(h.state_mut(), bicraft_ui::options_dialog::Page::Kept);
        wait(&mut h, "the list", |a: &App| {
            matches!(a.cmd.kept, bicraft_ui::kept_page::Kept::Said(_))
        });
        h.step();
        h.step();
        h.get_by_label(total);
        h.get_by_label(remove);
        save(&mut h, &shots, &format!("kept-{name}-{lang}"));
    }
}
