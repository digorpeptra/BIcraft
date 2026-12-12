//! Screenshots of Home › Transform data's menu, its Edit parameters dialog and a page tab's menu
//! on the report's landing page (G127, G129), drawn with wgpu (`--features gpu-tests`), saved into
//! `BICRAFT_DESKTOP_SHOTS` when set, in English (light and dark) and French; the accessibility
//! tree is read beside each one.

use std::path::{Path, PathBuf};

use bicraft_engine::Session;
use bicraft_ui::registry::Tab as RTab;
use egui::{Event, Modifiers, PointerButton};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::json;

use super::{Temp, build_shop, ready, wait};
use crate::App;

fn save(h: &mut Harness<'_, App>, dir: &Option<PathBuf>, name: &str) {
    let img = h.render().unwrap();
    assert!(img.width() > 0 && img.height() > 0);
    let Some(dir) = dir else { return };
    std::fs::create_dir_all(dir).unwrap();
    let size = tiny_skia::IntSize::from_wh(img.width(), img.height()).unwrap();
    let pm = tiny_skia::Pixmap::from_vec(img.as_raw().clone(), size).unwrap();
    pm.save_png(dir.join(format!("{name}.png"))).unwrap();
}

/// The shop fixture with two parameters (Region from a list, Year a number) and Second as the
/// landing page.
fn shop(dir: &Path) -> PathBuf {
    let mut s = Session::new();
    let shop = build_shop(&mut s);
    let run = |s: &mut Session, id: &str, p: serde_json::Value| {
        s.execute(id, &p).unwrap_or_else(|e| panic!("{id}: {e}"))
    };
    run(
        &mut s,
        "expression.add",
        json!({"name": "Region", "expression": r#""North" meta [IsParameterQuery = true, List = {"North", "South"}, Type = "Text", IsParameterQueryRequired = true]"#}),
    );
    run(
        &mut s,
        "expression.add",
        json!({"name": "Year", "expression": r#"2025 meta [IsParameterQuery = true, Type = "Number", IsParameterQueryRequired = true]"#}),
    );
    let second = s
        .report
        .as_ref()
        .and_then(|r| r.pages.iter().find(|p| p.name != shop.page))
        .map(|p| p.name.clone())
        .unwrap();
    run(&mut s, "page.set_landing", json!({"page": second}));
    let path = dir.join("ui-left.pbip");
    run(&mut s, "file.save_as", json!({"path": path}));
    path
}

fn right_click(h: &mut Harness<'_, App>, pos: egui::Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.step();
}

#[test]
fn transform_menu_parameters_and_landing_page_screenshots() {
    let shots = bicraft_env::var_os("BICRAFT_DESKTOP_SHOTS").map(PathBuf::from);
    let dir = Temp::new("ui-left-shots");
    let path = shop(dir.path());
    for (lang, suffix, dark) in [
        ("en-US", "en", false),
        ("fr-FR", "fr", false),
        ("en-US", "dark", true),
    ] {
        let fr = suffix == "fr";
        let t = |en: &'static str, f: &'static str| if fr { f } else { en };
        let mut app = crate::app(lang, None).with_sync_render();
        app.open_path(&path);
        let mut h = Harness::builder()
            .with_size(egui::vec2(1400.0, 860.0))
            .wgpu()
            .build_ui_state(
                |ui, app: &mut App| {
                    app.logic(ui.ctx());
                    app.ui(ui);
                },
                app,
            );
        if dark {
            h.state_mut().set_theme(bicraft_ui::theme::Brightness::Dark);
        }
        wait(&mut h, "the first snapshot", ready);
        h.state_mut().ribbon_tab = RTab::Home;
        h.step();
        h.step();
        // Home › Transform data's arrow: its menu
        h.get_by_label(t("Transform data options", "Options de Transformer les données"))
            .click();
        h.step();
        h.step();
        let edit = t("Edit parameters", "Modifier les paramètres");
        assert!(h.query_by_label(edit).is_some(), "the menu offers {edit}");
        save(&mut h, &shots, &format!("ui-left-transform-menu-{suffix}"));
        // its Edit parameters: the dialog, a box per parameter named after it
        h.get_by_label(edit).click();
        wait(&mut h, "the parameters", |a| {
            a.cmd.param_edit.as_ref().is_some_and(|d| d.rows.is_some())
        });
        h.step();
        for name in ["Region", "Year"] {
            // the Data pane may name the query too
            assert!(
                h.query_all_by_label(name).next().is_some(),
                "a box labelled {name}"
            );
        }
        save(&mut h, &shots, &format!("ui-left-edit-parameters-{suffix}"));
        h.state_mut().cmd.param_edit = None;
        h.step();
        h.step();
        // the landing page's tab: its accessible name says so, its menu clears it
        let landing = format!("Second ({})", t("landing page", "page d'arrivée"));
        let tab = h
            .get_all_by_label(&landing)
            .map(|n| n.rect())
            .max_by(|a, b| a.center().y.total_cmp(&b.center().y))
            .unwrap_or_else(|| panic!("no tab `{landing}`"));
        right_click(&mut h, tab.center());
        let clear = t("Clear landing page", "Ne plus toujours ouvrir sur cette page");
        assert!(h.query_by_label(clear).is_some(), "the menu offers {clear}");
        save(&mut h, &shots, &format!("ui-left-landing-tab-{suffix}"));
        assert!(h.state().error.is_none(), "{:?}", h.state().error);
    }
}
