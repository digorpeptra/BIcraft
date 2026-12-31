//! The surfaces that show an answer of the engine, measured as [`super::every_surface_ui_tests`] measures the
//! others (docs/dev/interface.md §7, "Every surface"): the Power Query editor's tabs, and the form or the menu
//! that each button of them opens; the Navigator with its tables and a preview; the notes of an import.
//! In every language that needs no font of the system: no text cut or drawn over another, no control
//! out of its window, the contrast in the three themes.
//! Role: check dialog and pane (ui)

use std::collections::BTreeSet;

use egui::{Key, Rect, Role};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};

use super::backstage_tests::steps;
use super::contrast_ui_tests::{THEMES, low};
use super::every_surface_ui_tests::{offered, outside, texts};
use crate::App;
use crate::i18n::Lang;
use crate::pq_editor::{Editor, EditorTab};
use crate::theme::Brightness;

/// The languages the test window has the letters of.
fn langs() -> Vec<Lang> {
    Lang::all().into_iter().filter(|l| !l.needs_face()).collect()
}

/// What is wrong in the window as it is: its words, and its colours in the three themes when `colours`.
fn wrong(h: &mut Harness<'_, App>, what: &str, colours: bool) -> BTreeSet<String> {
    let tag = h.state().lang.tag();
    let mut out: BTreeSet<String> = texts(h).into_iter().chain(outside(h)).collect();
    if colours {
        for theme in THEMES {
            h.state_mut().prefs.theme = theme;
            steps(h, 3);
            out.extend(
                low(h)
                    .into_iter()
                    .map(|(pair, at)| format!("{}: {pair} {at}", theme.name())),
            );
        }
        h.state_mut().prefs.theme = Brightness::Light;
        steps(h, 3);
    }
    out.into_iter().map(|x| format!("{tag}, {what}: {x}")).collect()
}

/// The buttons of the ribbon of the editor's tab, by their place in the tree: those of its window over the
/// formula of the step, its tabs left out.
fn ribbon_buttons(h: &Harness<'_, App>) -> Vec<(usize, String)> {
    let l = h.state().lang;
    let formula = h.get_by_label(l.t("Formula of the step", "Formule de l'étape"));
    let (below, id) = (formula.rect().top(), formula.accesskit_node().locate().0.0);
    // the window's own ribbon is drawn behind the editor's
    let window: BTreeSet<u64> = h.ctx.viewport(|v| {
        let mut layers = v.prev_pass.widgets.layers();
        let mine = layers.find(|(_, all)| all.iter().any(|w| w.id.value() == id));
        mine.into_iter()
            .flat_map(|(_, all)| all.iter().map(|w| w.id.value()))
            .collect()
    });
    let all = h.root().children_recursive().enumerate();
    all.filter(|(_, n)| {
        let a = n.accesskit_node();
        let mine = a.role() == Role::Button && window.contains(&a.locate().0.0);
        // (it writes a file where the tests run)
        let mine = mine && a.label().as_deref() != Some(l.t("Export results", "Exporter les résultats"));
        mine && !a.is_disabled() && a.raw_bounds().is_some() && n.rect().bottom() < below
    })
    .map(|(i, n)| (i, n.accesskit_node().label().unwrap_or_default()))
    .collect()
}

fn editor(h: &Harness<'_, App>) -> Option<Editor> {
    h.state().cmd.pq.clone()
}

/// Reads tab `tab` of the Power Query editor and what each button over the preview opens, and gives how
/// many forms that was.
fn forms_are_readable(tab: EditorTab) -> usize {
    let mut h = super::pq_editor_ui_tests::opened("en-US", "Transform data");
    super::pq_editor_ui_tests::preview_columns(&mut h);
    let prefs = h.state().prefs.clone();
    let mut found = BTreeSet::new();
    let mut forms = 0;
    for (n, lang) in langs().into_iter().enumerate() {
        h.state_mut().lang = lang;
        // a column picked, as the transforms ask
        if let Some(e) = h.state_mut().cmd.pq.as_mut() {
            e.tab = tab;
            e.columns = vec!["Product".into()];
        }
        steps(&mut h, 4);
        let saved = editor(&h).unwrap();
        found.extend(wrong(&mut h, &format!("{tab:?}"), n == 0));
        let there = h
            .query_all_by_label(lang.t("Applied steps", "Étapes appliquées"))
            .next()
            .is_some();
        assert!(there, "{} {tab:?}: the editor is hidden", lang.tag());
        // the buttons, spread over the languages
        let buttons = ribbon_buttons(&h);
        assert!(!buttons.is_empty(), "{tab:?}");
        for (k, (at, name)) in buttons.into_iter().enumerate() {
            if k % langs().len() != n && n != 0 {
                continue;
            }
            let back = |h: &mut Harness<'_, App>| {
                egui::Popup::close_all(&h.ctx);
                h.state_mut().cmd.pq = Some(saved.clone());
                // (the View tab folds panes for good)
                h.state_mut().prefs = prefs.clone();
                // (a button of the window's own title bar opens the File views or the palette)
                h.state_mut().backstage = None;
                steps(h, 3);
            };
            let push = |h: &mut Harness<'_, App>| {
                if let Some(b) = h.root().children_recursive().nth(at) {
                    b.click_accesskit();
                }
                steps(h, 4);
            };
            let form = |h: &Harness<'_, App>| editor(h).is_some_and(|e| e.form.is_some());
            push(&mut h);
            let menu = egui::Popup::is_any_open(&h.ctx);
            // a form, a menu, a question, another editor
            forms += usize::from(form(&h));
            found.extend(wrong(&mut h, &format!("{tab:?} › {name}"), n == 0));
            let items = if menu { offered(&h) } else { Vec::new() };
            back(&mut h);
            // the form each entry of its menu opens
            for (k, item) in items.into_iter().enumerate() {
                if k % langs().len() != n && n != 0 {
                    continue;
                }
                push(&mut h);
                if let Some(b) = h.query_all_by_label(&item).last() {
                    b.click_accesskit();
                }
                steps(&mut h, 4);
                if form(&h) {
                    forms += 1;
                    found.extend(wrong(&mut h, &format!("{tab:?} › {name} › {item}"), n == 0));
                }
                back(&mut h);
            }
        }
    }
    let all: Vec<String> = found.into_iter().collect();
    assert!(all.is_empty(), "{}:\n{}", all.len(), all.join("\n"));
    forms
}

#[test]
fn the_power_query_editors_home_tab_is_readable() {
    assert!(forms_are_readable(EditorTab::Home) > 0);
}

#[test]
fn the_power_query_editors_transform_tab_is_readable() {
    assert!(forms_are_readable(EditorTab::Transform) > 0);
}

#[test]
fn the_power_query_editors_add_column_tab_is_readable() {
    assert!(forms_are_readable(EditorTab::AddColumn) > 0);
}

#[test]
fn the_power_query_editors_view_and_tools_tabs_are_readable() {
    forms_are_readable(EditorTab::View);
    forms_are_readable(EditorTab::Tools);
}

#[test]
fn a_dialog_filled_with_an_answer_is_readable() {
    let dir = super::get_data_ui_tests::sources("filled");
    let mut found = BTreeSet::new();
    // the Navigator: its items, one ticked and previewed
    let mut h = super::get_data_ui_tests::app("en-US");
    super::get_data_ui_tests::click(&mut h, "Get data");
    super::get_data_ui_tests::click(&mut h, "JSON");
    let path = dir.join("shop.json").display().to_string();
    super::get_data_ui_tests::type_into(&mut h, "File path", &path);
    super::get_data_ui_tests::click(&mut h, "Connect");
    super::get_data_ui_tests::until(&mut h, "the items", |a| {
        let nav = a.cmd.get_data.as_ref().and_then(|d| d.nav.as_ref());
        nav.is_some_and(|n| n.items.len() > 1)
    });
    h.get_by_label("Load orders").click();
    h.get_by(|n| n.role() == Role::Button && n.label().is_some_and(|l| l.starts_with("orders  (")))
        .click();
    super::get_data_ui_tests::until(&mut h, "the preview", |a| {
        let nav = a.cmd.get_data.as_ref().and_then(|d| d.nav.as_ref());
        nav.is_some_and(|n| matches!(n.preview, Some(Ok(_))))
    });
    for (n, lang) in langs().into_iter().enumerate() {
        h.state_mut().lang = lang;
        steps(&mut h, 4);
        found.extend(wrong(&mut h, "Navigator", n == 0));
    }
    // the notes of an import
    let dir = crate::tempdir::TempDir::new("ui-filled-notes");
    let mut h = super::import_notes_ui_tests::opened("en-US", &super::import_notes_ui_tests::cdm(&dir));
    for (n, lang) in langs().into_iter().enumerate() {
        h.state_mut().lang = lang;
        steps(&mut h, 4);
        found.extend(wrong(&mut h, "Import notes", n == 0));
    }
    h.key_press(Key::Escape);
    let all: Vec<String> = found.into_iter().collect();
    assert!(all.is_empty(), "{}:\n{}", all.len(), all.join("\n"));
}

/// The start screen of a window without a file, whose list of recent files is empty or not.
#[test]
fn the_start_screen_is_readable_in_the_smallest_window() {
    let mut found = BTreeSet::new();
    for lang in langs() {
        for size in [(640.0, 420.0), (1920.0, 1080.0)] {
            let shell = super::fixed(crate::shell::Caps::DESKTOP, None);
            let mut h = super::harness(App::new(lang.tag(), shell), size);
            steps(&mut h, 5);
            let screen: Rect = h.ctx.content_rect();
            assert!(
                screen.is_positive() && h.state().backstage.is_some(),
                "the start screen"
            );
            found.extend(wrong(
                &mut h,
                &format!("start screen at {size:?}"),
                lang == Lang::En,
            ));
        }
    }
    let all: Vec<String> = found.into_iter().collect();
    assert!(all.is_empty(), "{}:\n{}", all.len(), all.join("\n"));
}
