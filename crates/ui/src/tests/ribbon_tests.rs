//! The ribbon built from the command registry, its contextual tabs, menus and shortcuts, and the
//! M11.3 coverage test: every engine command is reachable from the UI's own tables.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use bicraft_engine::Session;
use egui::{Event, Key, Modifiers, PointerButton, Pos2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, right_click, steps};
use super::{frame, harness, shell_app, shop_snapshot};
use crate::App;
use crate::app::Tab;
use crate::model_view::Sel;
use crate::registry::{self, At, Tab as RTab};
use crate::ribbon::{self, VisualSel};
use crate::ribbon_layout::{self, Item};
use crate::shell::{Caps, Shell};

/// A model with a table, a measure and a report of two pages, a card on the first.
fn rich_session() -> Session {
    let mut s = Session::new();
    let sales = r#"#table({"Category", "Amount"}, {{"Wheels", 100}, {"Toys", 5}})"#;
    for (id, p) in [
        ("model.new", json!({"name": "Shop"})),
        (
            "table.add",
            json!({"name": "Sales", "partition": {"source_type": "m", "expression": sales}}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Category", "data_type": "string"}),
        ),
        (
            "column.add",
            json!({"table": "Sales", "name": "Amount", "data_type": "double"}),
        ),
        (
            "measure.add",
            json!({"table": "Sales", "name": "Total", "expression": "SUM(Sales[Amount])"}),
        ),
        ("report.new", json!({})),
        ("page.add", json!({"display_name": "Second"})),
    ] {
        s.execute(id, &p).unwrap();
    }
    let page = s.report.as_ref().unwrap().pages[0].name.clone();
    s.execute(
        "visual.add",
        &json!({"page": page, "visual_type": "card", "x": 100, "y": 100, "width": 300, "height": 200,
                "fields": [{"role": "Values", "field": "[Total]"}]}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn rich_app(lang: &str) -> Harness<'static, App> {
    rich_app_at(lang, (1280.0, 800.0))
}

pub(super) fn rich_app_at(lang: &str, size: (f32, f32)) -> Harness<'static, App> {
    rich_app_in(lang, size, engine_shell(Caps::DESKTOP, rich_session), harness)
}

/// A face for the characters the bundled ones lack, each as wide as the em dash; for pictures to
/// read, the font file `BICRAFT_SURFACES_FONT` names (`FILE` or `FILE#INDEX` in a collection).
pub(super) fn em_wide() -> crate::shell::FindFaces {
    use bicraft_render::fallback::{FoundFace, stand_in};
    crate::shell::FindFaces {
        find: Box::new(|ask, found| {
            if let Ok(font) = std::env::var("BICRAFT_SURFACES_FONT") {
                let (file, index) = font.split_once('#').unwrap_or((&font, "0"));
                let face = FoundFace {
                    name: "pictures".into(),
                    data: Arc::new(std::fs::read(file).unwrap()),
                    index: index.parse().unwrap(),
                };
                return found(vec![(Arc::new(face), ask.chars)]);
            }
            let data = stand_in("Em wide", &ask.chars, '\u{2014}').unwrap();
            let face = FoundFace {
                name: "em wide".into(),
                data: Arc::new(data),
                index: 0,
            };
            found(vec![(Arc::new(face), ask.chars)]);
        }),
        on_server: false,
    }
}

/// [`rich_app_at`] in Japanese or Chinese, whose characters the bundled faces lack: each is as
/// wide as the em dash, one em, as in every font of these languages.
fn rich_app_em_wide(lang: &str, size: (f32, f32)) -> Harness<'static, App> {
    let mut shell = engine_shell(Caps::DESKTOP, rich_session);
    shell.find_faces = Some(em_wide());
    let mut h = rich_app_in(lang, size, shell, super::language_ui_tests::boxes_allowed);
    steps(&mut h, 20);
    assert_ne!(h.state().lang, crate::i18n::Lang::En, "the face is found");
    h
}

fn rich_app_in(
    lang: &str,
    size: (f32, f32),
    shell: Shell,
    harness: fn(App, (f32, f32)) -> Harness<'static, App>,
) -> Harness<'static, App> {
    let mut app = App::new(lang, shell).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, size);
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h
}

fn pages(app: &App) -> usize {
    app.page_names().len()
}

fn visuals(app: &App) -> usize {
    app.loaded
        .as_ref()
        .and_then(|l| {
            l.snap
                .pointer("/report/pages/0/visuals")?
                .as_array()
                .map(Vec::len)
        })
        .unwrap_or(0)
}

fn press(h: &mut Harness<'_, App>, key: Key, modifiers: Modifiers) {
    for pressed in [true, false] {
        h.event_modifiers(
            Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            },
            modifiers,
        );
    }
    steps(h, 3);
}

/// Where report position (`x`, `y`) of the page shown is on the screen.
fn on_page(app: &App, x: f32, y: f32) -> Pos2 {
    let p = app.placed.unwrap();
    p.rect.min + egui::vec2(x, y) * p.zoom
}

fn click_at(h: &mut Harness<'_, App>, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    for pressed in [true, false] {
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.step();
}

/// The ribbon's menu button that holds the command named `label` on the tab shown.
fn menu_of(app: &App, label: &str) -> Option<String> {
    let l = app.lang;
    let holds = |ids: &[&str]| {
        ids.iter()
            .any(|id| registry::find(id).is_some_and(|c| c.text(l) == label))
    };
    ribbon_layout::groups(app.ribbon_tab)
        .iter()
        .flat_map(|g| g.items)
        .find_map(|item| match item {
            Item::Menu(m) if holds(m.ids) => Some(m.text(l).to_string()),
            Item::Split(id, ids) if holds(ids) => {
                let name = registry::find(id)?.text(l);
                Some(crate::tr!(l, "{name} options", "Options : {name}", name))
            }
            _ => None,
        })
}

/// Clicks `label`, a command of a ribbon menu: opens the menu, then takes its item.
pub(super) fn pick(h: &mut Harness<'_, App>, label: &str) {
    let menu = menu_of(h.state(), label).unwrap_or_else(|| panic!("no ribbon menu has {label}"));
    tab_node(h, &menu).click();
    steps(h, 3);
    h.get_all_by_label(label).last().unwrap().click();
    steps(h, 4);
}

pub(super) fn show_ribbon(h: &mut Harness<'_, App>, tab: RTab) {
    if let Some(v) = ribbon::view_of(tab) {
        h.state_mut().show_tab(v);
    }
    h.state_mut().ribbon_tab = tab;
    steps(h, 3);
}

/// Selects what the contextual `tab` needs: the card on the canvas, the table or its measure.
pub(super) fn select_for(h: &mut Harness<'_, App>, tab: RTab) {
    let page = h.state().page_names()[0].0.clone();
    let card = h
        .state()
        .loaded
        .as_ref()
        .and_then(|l| {
            l.snap
                .pointer("/report/pages/0/visuals/0/name")?
                .as_str()
                .map(str::to_string)
        })
        .unwrap();
    match tab {
        RTab::Format | RTab::Visual => {
            h.state_mut().show_tab(Tab::Report);
            h.state_mut().cmd.visual = Some(VisualSel { page, visual: card });
        }
        RTab::Table => {
            h.state_mut().show_tab(Tab::Model);
            h.state_mut().model_view.sel = Some(Sel::Table("Sales".into()));
        }
        RTab::Measure => {
            h.state_mut().show_tab(Tab::Model);
            h.state_mut().model_view.sel = Some(Sel::Measure {
                table: "Sales".into(),
                name: "Total".into(),
            });
        }
        _ => {}
    }
    steps(h, 2);
}

/// The UI's own sources (name, text): not the tests, which may name ids that are not commands,
/// nor the registry, which names every command.
fn ui_sources() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    std::fs::read_dir(&dir)
        .expect("crates/ui/src")
        .filter_map(|entry| {
            let path = entry.expect("an entry").path();
            let name = path.file_name()?.to_str()?.to_string();
            let source = name.ends_with(".rs") && !name.contains("test");
            (source && !["registry_table.rs", "registry.rs"].contains(&name.as_str()))
                .then(|| (name, std::fs::read_to_string(&path).expect("a source file")))
        })
        .collect()
}

/// The commands whose pane does the job with others or by itself: the Problems pane shows what
/// the checks find, the Format pane moves a visual with `visual.move` and splits one by its
/// Small multiples well. The palette opens the pane ([`ribbon::invoke`]) or shows the answer.
const PANE_DOES_IT: [&str; 4] = [
    "model.validate",
    "report.validate",
    "visual.set_position",
    "visual.small_multiples",
];

/// ROADMAP M11.3, AGENTS.md §9: every command in `COMMANDS` is reachable from the UI's own
/// tables (a ribbon button of a tab the tab row draws, a context-menu item, the File view, or the
/// palette for palette-placed commands), and every id those tables name is a command. A command
/// placed in the title row or in a pane is one the sources that draw them name. It fails listing
/// the missing ids.
#[test]
fn every_command_has_a_button() {
    let ribbon: BTreeSet<&str> = ribbon::ribbon_ids().into_iter().collect();
    let menus: BTreeSet<&str> = crate::menus::ids().into_iter().collect();
    let file: BTreeSet<&str> = crate::backstage::IDS.iter().copied().collect();
    // the command palette's own entries (M11.2): every command, whatever its place
    let palette: BTreeSet<&str> = crate::palette::entries().into_iter().collect();
    let engine: BTreeSet<&str> = bicraft_engine::COMMANDS.iter().map(|c| c.id).collect();
    let sources: String = ui_sources().into_iter().map(|(_, text)| text).collect();
    let mut missing = Vec::new();
    for c in bicraft_engine::COMMANDS {
        let reached = match c.place.at {
            bicraft_engine::At::Ribbon {
                tab: bicraft_engine::Tab::File,
                ..
            } => file.contains(c.id),
            bicraft_engine::At::Ribbon { .. } => ribbon.contains(c.id),
            // the Power Query editor's own ribbon, queries list and steps' menus
            bicraft_engine::At::Menu(bicraft_engine::Menu::QueryEditor) => {
                crate::pq_editor::COMMANDS.contains(&c.id)
            }
            bicraft_engine::At::Menu(_) => menus.contains(c.id),
            bicraft_engine::At::TitleRow | bicraft_engine::At::Pane(_) => {
                sources.contains(&format!("\"{}\"", c.id)) || PANE_DOES_IT.contains(&c.id)
            }
            bicraft_engine::At::Palette => palette.contains(c.id),
        };
        if !reached || !palette.contains(c.id) {
            missing.push(c.id);
        }
    }
    assert!(missing.is_empty(), "commands without a button: {missing:?}");
    let mut unknown: Vec<&str> = ribbon
        .iter()
        .chain(&menus)
        .chain(&file)
        .chain(crate::actions::IDS)
        .chain(crate::perf_pane::COMMANDS)
        .chain(crate::pq_editor::COMMANDS)
        .filter(|id| !engine.contains(*id))
        .copied()
        .collect();
    unknown.dedup();
    assert!(unknown.is_empty(), "buttons without a command: {unknown:?}");
}

/// The other direction for the panes and dialogs (Format, Filters, Selection, Bookmarks, Sync
/// slicers, the fx dialog, the Data view…), which run commands from their own code rather than
/// from the ribbon's tables: every string literal of the UI's sources shaped like a command id
/// (`namespace.name`, the namespace one of the engine's) names an engine command, so a button
/// never sends an id the CLI and the MCP server would not know.
#[test]
fn every_command_id_the_ui_names_is_an_engine_command() {
    let engine: BTreeSet<&str> = bicraft_engine::COMMANDS.iter().map(|c| c.id).collect();
    let spaces: BTreeSet<&str> = engine.iter().filter_map(|id| id.split('.').next()).collect();
    let mut unknown = Vec::new();
    let sources = ui_sources();
    for (name, text) in &sources {
        for lit in text.split('"').skip(1).step_by(2) {
            let Some((space, rest)) = lit.split_once('.') else {
                continue;
            };
            let shaped = !rest.is_empty()
                && lit.len() <= 60
                && lit
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.');
            if shaped && spaces.contains(space) && !engine.contains(lit) {
                unknown.push(format!("{name}: {lit}"));
            }
        }
    }
    assert!(
        sources.len() > 20,
        "the UI's sources were read ({} files)",
        sources.len()
    );
    unknown.sort();
    unknown.dedup();
    assert!(
        unknown.is_empty(),
        "ids that are not engine commands: {unknown:?}"
    );
}

/// Every ribbon tab draws its groups over their names and a button for each of its commands,
/// found by its label in the accessibility tree, the commands of a menu once it is open, in
/// English and French; the contextual tabs appear with their selection.
#[test]
fn every_ribbon_button_is_drawn() {
    for (lang, l) in [("en-US", crate::i18n::Lang::En), ("fr-FR", crate::i18n::Lang::Fr)] {
        let mut h = rich_app_at(lang, (2400.0, 900.0));
        for tab in ribbon::TABS
            .into_iter()
            .chain([RTab::Format, RTab::Visual, RTab::Table, RTab::Measure])
        {
            if tab.contextual() {
                select_for(&mut h, tab);
            }
            // (a click on the tab shown folds the ribbon)
            if h.state().ribbon_tab != tab {
                tab_node(&h, tab.caption(l)).click();
                steps(&mut h, 3);
            }
            assert_eq!(h.state().ribbon_tab, tab, "{lang}: {tab:?} not shown");
            let drawn = |h: &Harness<'_, App>, text: &str| {
                assert!(
                    h.query_all_by_label(text).count() >= 1,
                    "{lang}: {tab:?} has no {text}"
                );
            };
            let text = |id: &str| registry::find(id).unwrap().text(l);
            for group in ribbon_layout::groups(tab) {
                if !group.shows(h.state()) {
                    continue;
                }
                let name = registry::group_text(group.name, l);
                let suffix = l.t("(group)", "(groupe)");
                drawn(&h, &format!("{name} {suffix}"));
                for item in group.items {
                    let (menu, ids) = match item {
                        Item::Big(id) => (None, vec![*id]),
                        Item::Small(ids) => (None, ids.to_vec()),
                        Item::Split(id, ids) => {
                            drawn(&h, text(id));
                            let arrow = match l {
                                crate::i18n::Lang::Fr => format!("Options : {}", text(id)),
                                _ => format!("{} options", text(id)),
                            };
                            (Some(arrow), ids.to_vec())
                        }
                        Item::Menu(m) => (Some(m.text(l).to_string()), m.ids.to_vec()),
                        Item::Own(..) => continue,
                    };
                    if let Some(button) = &menu {
                        tab_node(&h, button).click();
                        steps(&mut h, 3);
                    }
                    for id in ids {
                        drawn(&h, text(id));
                    }
                    if menu.is_some() {
                        h.key_press(egui::Key::Escape);
                        steps(&mut h, 3);
                        if tab.contextual() {
                            select_for(&mut h, tab);
                            show_ribbon(&mut h, tab);
                        }
                    }
                }
            }
        }
    }
}

/// Every group the ribbons draw, the main window's and the Power Query editor's, has its French
/// name (without one, [`registry::group_text`] shows the English).
#[test]
fn every_group_name_has_its_french() {
    let mut names: BTreeSet<String> = registry::Tab::ALL
        .into_iter()
        .flat_map(ribbon_layout::groups)
        .map(|g| g.name.to_string())
        .collect();
    for (_, text) in ui_sources() {
        let calls = text.split("group_text(\"").skip(1);
        names.extend(calls.filter_map(|s| s.split('"').next()).map(str::to_string));
    }
    assert!(names.contains("Data preview"), "the sources were read");
    names.retain(|n| registry::group_fr(n).is_none());
    assert!(names.is_empty(), "no French name: {names:?}");
}

/// The ribbon's tabs drawn wider than a window `width` wide, among `tabs` in the views that change
/// them: the Data view's Table tab, the View tab with the mobile layout.
fn wider_than_the_window(lang: &str, width: f32, tabs: &[RTab]) -> Vec<String> {
    let mut wide = Vec::new();
    let em_wide = matches!(lang, "ja-JP" | "zh-Hans");
    let open = if em_wide { rich_app_em_wide } else { rich_app_at };
    let mut h = open(lang, (width, 860.0));
    let l = h.state().lang;
    let mut check = |h: &mut Harness<'_, App>, what: String| {
        // a face for characters not seen yet comes a few frames later, and a group folds once it
        // has been drawn whole
        steps(h, if em_wide { 6 } else { 4 });
        let right = l.t("Scroll the ribbon right", "Faire défiler le ruban vers la droite");
        if h.query_by_label(right).is_some() {
            wide.push(format!("{lang} {what} at {width}"));
        }
    };
    for tab in tabs {
        if tab.contextual() {
            select_for(&mut h, *tab);
        }
        show_ribbon(&mut h, *tab);
        check(&mut h, format!("{tab:?}"));
        match tab {
            RTab::View => {
                h.state_mut().show_tab(Tab::Report);
                h.state_mut().mobile.on = true;
                show_ribbon(&mut h, *tab);
                check(&mut h, "View, mobile layout".into());
                h.state_mut().mobile.on = false;
            }
            RTab::Table => {
                h.state_mut().show_tab(Tab::Data);
                h.state_mut().cmd.data.table = Some("Sales".into());
                steps(&mut h, 6);
                h.state_mut().cmd.data.column = Some("Category".into());
                show_ribbon(&mut h, *tab);
                check(&mut h, "Table, a column of the Data view".into());
            }
            _ => {}
        }
    }
    wide
}

/// Every tab fits the usual windows, with no arrow to scroll the ribbon: one 1440 wide in the
/// seven languages and one from 1000 wide too.
#[test]
fn the_ribbon_fits_the_usual_windows() {
    let all: Vec<RTab> = ribbon::TABS
        .into_iter()
        .chain([RTab::Format, RTab::Visual, RTab::Table, RTab::Measure])
        .collect();
    let mut wide = Vec::new();
    for lang in ["en-US", "fr-FR", "de-DE", "es-ES", "ja-JP", "pt-BR", "zh-Hans"] {
        wide.extend(wider_than_the_window(lang, 1440.0, &all));
    }
    for lang in ["en-US", "fr-FR", "de-DE", "es-ES", "ja-JP", "pt-BR", "zh-Hans"] {
        for width in [1000.0, 1100.0, 1280.0] {
            wide.extend(wider_than_the_window(lang, width, &all));
        }
    }
    assert!(wide.is_empty(), "wider than the window: {wide:#?}");
}

/// A group folded for lack of room shows its buttons under its own, and they run.
#[test]
fn a_folded_group_opens_on_its_buttons() {
    let mut h = rich_app_at("fr-FR", (1000.0, 860.0));
    show_ribbon(&mut h, RTab::View);
    steps(&mut h, 4);
    let pane = "Synchroniser les segments";
    assert!(h.query_by_label(pane).is_none(), "folded");
    h.get_by_role_and_label(egui::Role::Button, "Afficher les volets")
        .click();
    steps(&mut h, 3);
    h.get_by_label(pane).click();
    steps(&mut h, 3);
    assert!(h.state().prefs.panes.sync, "the pane opens");
    h.state_mut().prefs.panes.sync = false;
    // with room again, the buttons are back in the ribbon
    h.set_size(egui::vec2(1600.0, 860.0));
    steps(&mut h, 4);
    assert!(h.query_by_label(pane).is_some());
}

/// The form of Add a sparkline picks its colours as the Format pane's cards do: a swatch that
/// opens on the theme's colours, not a text box.
#[test]
fn a_sparklines_colour_is_picked_as_a_cards() {
    let mut h = rich_app("en-US");
    crate::form::open(h.state_mut(), "visual.add_sparkline", json!({}));
    steps(&mut h, 4);
    let name = crate::form::field_label("visual.add_sparkline", "color", crate::i18n::Lang::En);
    let hex = |h: &Harness<'_, App>| {
        h.state()
            .form
            .as_ref()
            .unwrap()
            .input("color")
            .unwrap()
            .text
            .clone()
    };
    assert!(
        h.query_by_role_and_label(egui::Role::TextInput, &name).is_none(),
        "no text box"
    );
    h.get_by_role_and_label(egui::Role::Button, &name)
        .click_accesskit();
    steps(&mut h, 3);
    let swatch = format!("{name} #118DFF");
    h.get_by_label(&swatch).click();
    steps(&mut h, 3);
    assert_eq!(hex(&h), "#118DFF");
    // left out again: the command's own colour
    h.get_by_label(&format!("{name}: clear")).click_accesskit();
    steps(&mut h, 3);
    assert_eq!(hex(&h), "");
}

/// The title row: Save says when there are unsaved changes and saves; Undo and Redo act, greyed
/// with nothing left, History is in Undo's menu; the theme button's menu has high contrast
/// and Settings opens the options.
#[test]
fn the_title_row_saves_undoes_and_opens_the_settings() {
    let mut h = rich_app("en-US");
    let node = |h: &Harness<'_, App>, name: &str| {
        let n = h
            .get_all_by_label_contains(name)
            .min_by(|a, b| a.rect().min.y.total_cmp(&b.rect().min.y))
            .unwrap();
        assert!(
            n.rect().max.y <= crate::app::TITLE_H,
            "{name} is in the title row"
        );
        (n.accesskit_node().is_disabled(), n.rect().center())
    };
    assert!(node(&h, "Redo (").0, "nothing to redo");
    assert!(h.query_by_label_contains("unsaved changes").is_none());
    let n = pages(h.state());
    press(&mut h, Key::M, Modifiers::COMMAND);
    assert_eq!(pages(h.state()), n + 1);
    assert!(!node(&h, "Save, unsaved changes").0);
    for (button, left) in [("Undo (", n), ("Redo (", n + 1)] {
        let (off, at) = node(&h, button);
        assert!(!off, "{button}");
        click_at(&mut h, at);
        steps(&mut h, 4);
        assert_eq!(pages(h.state()), left, "{button}");
    }
    h.get_by_label("Undo options").click();
    steps(&mut h, 2);
    h.get_by_label("History").click();
    steps(&mut h, 4);
    assert_eq!(h.state().cmd.result.as_ref().map(|r| r.0), Some("edit.history"));
    close_all(&mut h);
    h.get_by_label("Theme options").click();
    steps(&mut h, 2);
    h.get_by_label("High contrast").click();
    steps(&mut h, 2);
    assert_eq!(
        h.state().prefs.theme,
        crate::theme::Brightness::HighContrast,
        "the menu's theme"
    );
    h.get_by_label("Settings").click();
    steps(&mut h, 2);
    assert!(h.state().cmd.options.is_some());
    close_all(&mut h);
    let (_, save) = node(&h, "Save, unsaved changes");
    click_at(&mut h, save);
    // a model that has no file yet: the File view asks where
    let page = h.state().backstage.as_ref().map(|b| (b.page, b.task));
    let save_as = (crate::backstage::Page::Export, crate::backstage::Task::SaveAs);
    assert_eq!(page, Some(save_as));
}

/// The Measure tab renames the measure where its name is typed, and the Visual tab's Show as a
/// table opens the visual with its data.
#[test]
fn the_measure_and_visual_tabs_act_on_their_selection() {
    let mut h = rich_app_at("en-US", (1440.0, 860.0));
    select_for(&mut h, RTab::Measure);
    show_ribbon(&mut h, RTab::Measure);
    h.get_by_label("Measure name").click();
    steps(&mut h, 2);
    press(&mut h, Key::A, Modifiers::COMMAND);
    h.event(Event::Text("Grand total".into()));
    press(&mut h, Key::Enter, Modifiers::NONE);
    steps(&mut h, 4);
    let model = h.state().loaded.as_ref().unwrap().snap["model"].to_string();
    assert!(model.contains("Grand total"), "{:?}", h.state().error);
    select_for(&mut h, RTab::Visual);
    show_ribbon(&mut h, RTab::Visual);
    h.get_by_label("Show as a table").click();
    steps(&mut h, 4);
    let focus = h.state().last_action.clone().expect("an action");
    assert_eq!(focus["action"], "show_table");
}

/// View › Show panes opens and closes each of its five panes.
#[test]
fn show_panes_toggles_the_five_panes() {
    use crate::panes::{Pane, shown};
    let mut h = rich_app_at("en-US", (1440.0, 860.0));
    for (label, pane) in [
        ("Filters", Pane::Filters),
        ("Bookmarks", Pane::Bookmarks),
        ("Selection", Pane::Selection),
        ("Performance analyzer", Pane::Perf),
        ("Sync slicers", Pane::Sync),
    ] {
        show_ribbon(&mut h, RTab::View);
        let before = shown(h.state(), pane);
        for now in [!before, before] {
            tab_node(&h, label).click();
            steps(&mut h, 4);
            assert_eq!(shown(h.state(), pane), now, "{label}");
            assert_eq!(h.state().ribbon_tab, RTab::View, "{label} keeps the tab");
        }
    }
}

/// A command that a pane does opens the pane, not a form of parameters: the type and the
/// analytics of a visual, its filters, the properties of a table and a measure, the check.
#[test]
fn a_pane_that_does_the_job_opens_instead_of_a_form() {
    use crate::format_pane::Tab as Format;
    use crate::panes::{Pane, shown};
    let mut h = rich_app_at("en-US", (1440.0, 860.0));
    let mut run = |tab: RTab, id: &str| {
        close_all(&mut h);
        h.state_mut().prefs.panes = Default::default();
        select_for(&mut h, tab);
        show_ribbon(&mut h, tab);
        let rev = revision(h.state());
        let p = ribbon::prefill(h.state(), registry::find(id).unwrap(), None);
        ribbon::invoke(h.state_mut(), id, p);
        steps(&mut h, 4);
        let a = h.state();
        assert!(a.form.is_none(), "{id} opens a form");
        assert_eq!((revision(a), &a.error), (rev, &None), "{id}");
        (
            [Pane::Build, Pane::Filters, Pane::Selection, Pane::Problems].map(|p| shown(a, p)),
            a.panes.format.tab,
            a.tab,
        )
    };
    let (panes, tab, _) = run(RTab::Visual, "visual.set_type");
    assert!(panes[0] && tab == Format::Build);
    let (panes, tab, _) = run(RTab::Visual, "visual.analytics");
    assert!(panes[0] && tab == Format::Analytics);
    assert!(run(RTab::Visual, "visual.filter").0[1]);
    for id in ["visual.set_position", "visual.small_multiples"] {
        let (panes, tab, _) = run(RTab::Visual, id);
        assert!(panes[0] && tab == Format::Format, "{id}");
    }
    for (tab, id) in [
        (RTab::Table, "table.set"),
        (RTab::Table, "table.set_storage_mode"),
        (RTab::Measure, "measure.set"),
    ] {
        assert_eq!(run(tab, id).2, Tab::Model, "{id}");
    }
    close_all(&mut h);
    show_ribbon(&mut h, RTab::Analyze);
    h.get_by_label("Check").click();
    steps(&mut h, 4);
    assert!(shown(h.state(), Pane::Problems));
}

/// The contextual tabs follow the selection: a click on a visual shows Format and Visual, a
/// click on nothing or Escape hides them; a table or a measure selected in the Model view shows
/// Table or Measure.
#[test]
fn contextual_tabs_follow_the_selection() {
    let mut h = rich_app("en-US");
    assert!(h.query_by_label("Visual").is_none());
    assert!(h.query_by_label("Format").is_none());
    let pos = on_page(h.state(), 200.0, 200.0);
    click_at(&mut h, pos);
    assert!(h.state().cmd.visual.is_some(), "the card is selected");
    assert_eq!(ribbon::contextual(h.state()), vec![RTab::Format, RTab::Visual]);
    h.get_by_label("Visual").click();
    steps(&mut h, 2);
    assert_eq!(h.state().ribbon_tab, RTab::Visual);
    // the Format tab, and the Visual tab's Format button below it
    assert_eq!(h.query_all_by_label("Format").count(), 2);
    let empty = on_page(h.state(), 1000.0, 600.0);
    click_at(&mut h, empty);
    assert!(h.state().cmd.visual.is_none());
    steps(&mut h, 2);
    assert!(h.query_by_label("Visual").is_none());
    assert!(h.query_by_label("Format").is_none());
    assert_eq!(h.state().ribbon_tab, RTab::Home, "back to the view's tab");
    click_at(&mut h, pos);
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().cmd.visual.is_none());
    select_for(&mut h, RTab::Table);
    assert_eq!(ribbon::contextual(h.state()), vec![RTab::Table]);
    tab_node(&h, "Table");
    select_for(&mut h, RTab::Measure);
    assert_eq!(ribbon::contextual(h.state()), vec![RTab::Measure]);
    tab_node(&h, "Measure");
}

/// A button runs its command on the session: New page adds one (and Undo removes it); a
/// command the session cannot run is greyed and says why.
#[test]
fn buttons_run_their_commands_and_disabled_ones_say_why() {
    let mut h = rich_app("en-US");
    let n = pages(h.state());
    show_ribbon(&mut h, RTab::Home);
    // a command a PBIP-less session cannot run: greyed, with the engine's reason
    assert!(h.get_by_label("Refresh").accesskit_node().is_disabled());
    show_ribbon(&mut h, RTab::Insert);
    tab_node(&h, "New page").click();
    steps(&mut h, 4);
    assert_eq!(pages(h.state()), n + 1);
    assert_eq!(h.state().sent.last().map(|c| c.id), Some("page.add"));
    let undo = h.get_by_label_contains("Undo (");
    assert!(!undo.accesskit_node().is_disabled());
    undo.click();
    steps(&mut h, 4);
    assert_eq!(pages(h.state()), n);
    // the reason is the tooltip of the greyed button
    show_ribbon(&mut h, RTab::Home);
    let why = ribbon::state(h.state(), "model.refresh").expect_err("greyed");
    let rect = h.get_by_label("Refresh").rect();
    h.hover_at(rect.center());
    for _ in 0..30 {
        h.step();
    }
    assert!(
        h.query_all_by_label_contains(&why).count() >= 1,
        "the tooltip says why Refresh is greyed"
    );
}

/// A command that needs values opens the parameters form with what the selection gives; a read
/// command shows its answer.
#[test]
fn forms_and_answers() {
    let mut h = rich_app("en-US");
    show_ribbon(&mut h, RTab::Home);
    h.get_by_label("Get data options").click();
    steps(&mut h, 2);
    h.get_by_label("Import table").click();
    steps(&mut h, 2);
    let f = h.state().form.clone().expect("the form is open");
    assert_eq!(f.id, "table.import");
    assert!(h.state().sent.iter().all(|c| c.id != "table.import"));
    press(&mut h, Key::Escape, Modifiers::NONE);
    assert!(h.state().form.is_none());
    // New measure is written in the formula bar, as in Desktop (no form)
    h.get_by_label("New measure").click();
    steps(&mut h, 2);
    assert!(h.state().form.is_none());
    assert!(h.state().formula.target.as_ref().is_some_and(|t| t.new));
    assert!(h.state().sent.iter().all(|c| c.id != "measure.add"));
    h.state_mut().formula = Default::default();
    // Rename table: the selected table is in the form
    select_for(&mut h, RTab::Table);
    let c = registry::find("table.rename").unwrap();
    let p = ribbon::prefill(h.state(), c, None);
    ribbon::invoke(h.state_mut(), c.id, p);
    steps(&mut h, 2);
    let f = h.state().form.clone().expect("the form is open");
    assert_eq!((f.id, &f.prefill), ("table.rename", &json!({"name": "Sales"})));
    h.state_mut().form = None;
    // a read command: its answer in a window
    ribbon::invoke(h.state_mut(), "model.validate", json!({}));
    steps(&mut h, 4);
    let (id, answer) = h.state().cmd.result.clone().expect("the answer is shown");
    assert_eq!(id, "model.validate");
    assert!(matches!(answer, Some(Ok(Value::Object(_)))), "{answer:?}");
    // in words, without the command's id
    assert!(h.query_by_label("model.validate").is_none());
    h.get_by_label("Details");
}

/// The right-click menus: a visual's (Delete visual removes it), a page tab's (Open on this
/// page), a model table's and the diagram's.
#[test]
fn context_menus_run_their_commands() {
    let mut h = rich_app("en-US");
    let pos = on_page(h.state(), 200.0, 200.0);
    right_click(&mut h, pos);
    assert!(h.state().cmd.visual.is_some());
    h.get_by_label("Sort");
    h.get_by_label("Delete visual").click();
    steps(&mut h, 4);
    assert_eq!(visuals(h.state()), 0, "the card is deleted");
    // a page tab
    let tab = super::backstage_tests::page_tab(&h, "Second");
    right_click(&mut h, tab.center());
    h.get_by_label("Open on this page").click();
    steps(&mut h, 4);
    assert_eq!(h.state().sent.last().map(|c| c.id), Some("page.set_active"));
    // the model diagram: a table card, then the background
    h.state_mut().show_tab(Tab::Model);
    steps(&mut h, 4);
    let head = h.state().model_view.diagram().unwrap().cards[0].head.center();
    let mv = &h.state().model_view;
    let at = mv.canvas.min + mv.pan + head.to_vec2() * mv.zoom;
    right_click(&mut h, at);
    assert_eq!(h.state().model_view.sel, Some(Sel::Table("Sales".into())));
    h.get_by_label("Rename table");
    h.get_by_label("Delete table").click();
    steps(&mut h, 3);
    let f = h.state().form.clone().expect("Delete table asks for its options");
    assert_eq!((f.id, &f.prefill), ("table.remove", &json!({"name": "Sales"})));
}

/// The registry's shortcuts: Ctrl+M adds a page, Ctrl+Z undoes it, Delete removes the selected
/// visual, F5 reloads the file (model.refresh needs a PBIP project).
#[test]
fn shortcuts_run_their_commands() {
    let mut h = rich_app("en-US");
    let n = pages(h.state());
    press(&mut h, Key::M, Modifiers::COMMAND);
    assert_eq!(pages(h.state()), n + 1);
    press(&mut h, Key::Z, Modifiers::COMMAND);
    assert_eq!(pages(h.state()), n);
    press(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(
        visuals(h.state()),
        1,
        "Delete without a selection deletes nothing"
    );
    let pos = on_page(h.state(), 200.0, 200.0);
    click_at(&mut h, pos);
    press(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(visuals(h.state()), 0);
    // F5 without a PBIP project: a reload, not model.refresh
    press(&mut h, Key::F5, Modifiers::NONE);
    assert!(h.state().sent.iter().all(|c| c.id != "model.refresh"));
}

/// The ribbon tabs draw the same frames in the desktop and the browser shells, the contextual
/// ones too.
#[test]
fn the_ribbon_tabs_draw_the_same_frames_in_both_shells() {
    let snap = shop_snapshot();
    let card = snap
        .snap
        .pointer("/report/pages/0/visuals/1/name")
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    let page = snap
        .snap
        .pointer("/report/pages/0/name")
        .and_then(Value::as_str)
        .unwrap()
        .to_string();
    for dark in [false, true] {
        let mut desktop = shell_app(Caps::DESKTOP, &snap, "en-US");
        let mut browser = shell_app(Caps::BROWSER, &snap, "en-US");
        for tab in [
            RTab::Home,
            RTab::Insert,
            RTab::Model,
            RTab::Design,
            RTab::Analyze,
            RTab::View,
            RTab::Format,
            RTab::Visual,
            RTab::Table,
            RTab::Measure,
        ] {
            for h in [&mut desktop, &mut browser] {
                if dark {
                    h.state_mut().set_theme(crate::theme::Brightness::Dark);
                }
                match tab {
                    RTab::Format | RTab::Visual => {
                        h.state_mut().show_tab(Tab::Report);
                        h.state_mut().cmd.visual = Some(VisualSel {
                            page: page.clone(),
                            visual: card.clone(),
                        });
                    }
                    RTab::Table => {
                        h.state_mut().show_tab(Tab::Model);
                        h.state_mut().model_view.sel = Some(Sel::Table("Sales".into()));
                    }
                    RTab::Measure => {
                        h.state_mut().show_tab(Tab::Model);
                        h.state_mut().model_view.sel = Some(Sel::Measure {
                            table: "Sales".into(),
                            name: "Total".into(),
                        });
                    }
                    _ => {}
                }
                show_ribbon(h, tab);
                assert_eq!(h.state().ribbon_tab, tab);
            }
            let (a, b) = (frame(&desktop), frame(&browser));
            assert!(a.0 == b.0, "{tab:?} dark={dark}: the meshes differ");
            assert!(a.1 == b.1, "{tab:?}: the font atlases differ");
            assert!(a.2 == b.2, "{tab:?}: the pages differ");
        }
    }
}

/// The view's tab and the ribbon's stay together: a
/// contextual tab whose selection goes away gives way to its view's tab.
#[test]
fn the_ribbon_follows_the_view() {
    assert_eq!(ribbon::tab_of(Tab::Validation), RTab::Analyze);
    assert_eq!(ribbon::view_of(RTab::Visual), Some(Tab::Report));
    assert_eq!(ribbon::view_of(RTab::Format), Some(Tab::Report));
    // the Design tab shows the Report view (themes, the page); the view rail shows the Data view;
    // Analyze keeps the view shown
    assert_eq!(ribbon::view_of(RTab::Design), Some(Tab::Report));
    assert_eq!(ribbon::tab_of(Tab::Data), RTab::Home);
    assert_eq!(ribbon::view_of(RTab::Analyze), None);
    let mut h = rich_app("en-US");
    h.state_mut().show_tab(Tab::Model);
    steps(&mut h, 2);
    assert_eq!(h.state().ribbon_tab, ribbon::tab_of(Tab::Model));
    // every place the registry names is a tab the UI knows
    for c in registry::COMMANDS {
        if let At::Ribbon { tab, .. } = c.at {
            assert!(
                tab == RTab::File || ribbon::TABS.contains(&tab) || tab.contextual(),
                "{}",
                c.id
            );
        }
    }
    assert!(ribbon::chord("Ctrl+Shift+S").is_some_and(|(m, k)| m.shift && m.command && k == Key::S));
    assert_eq!(ribbon::chord("F5").map(|x| x.1), Some(Key::F5));
    assert!(ribbon::chord("Hyper+Nope").is_none());
}

/// The tab row's tab `caption` (the topmost node of that name: a pane may have one too).
pub(super) fn tab_node<'a>(h: &'a Harness<'_, App>, caption: &'a str) -> egui_kittest::Node<'a> {
    h.get_all_by_label(caption)
        .min_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y))
        .unwrap()
}

/// G127: Desktop's places that BIcraft draws besides the registry's: New page on Insert (Pages),
/// Mark as date table on Modeling (Calendars, its dialog on the
/// selected table); the Data tab is gone and Design holds the themes and the page format.
#[test]
fn insert_and_modeling_show_new_page_and_mark_as_date_table() {
    assert!(
        !ribbon::TABS
            .iter()
            .any(|t| t.caption(crate::i18n::Lang::En) == "Data")
    );
    for (id, tab) in [("theme.set", RTab::Design), ("page.format", RTab::Design)] {
        assert!(
            matches!(registry::find(id).map(|c| c.at), Some(At::Ribbon { tab: t, .. }) if t == tab),
            "{id}"
        );
    }
    let mut h = rich_app("en-US");
    show_ribbon(&mut h, RTab::Insert);
    let pages = h.state().page_names().len();
    // the ribbon's button (the topmost: the page tabs' + is lower)
    h.get_all_by_label("New page")
        .min_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y))
        .expect("Insert › New page")
        .click();
    steps(&mut h, 6);
    assert_eq!(h.state().page_names().len(), pages + 1);
    h.state_mut().show_tab(Tab::Model);
    h.state_mut().model_view.sel = Some(Sel::Table("Sales".into()));
    show_ribbon(&mut h, RTab::Model);
    h.get_by_label("Mark as date table").click();
    steps(&mut h, 3);
    let d = h.state().cmd.mark_date.as_ref().expect("its dialog");
    assert_eq!(d.table, "Sales");
}

/// A ribbon wider than the window shows that it scrolls: an arrow button at the edge with more
/// beyond, which scrolls it, and then one at the other edge.
#[test]
fn a_narrow_window_shows_the_ribbon_scrolls() {
    let mut h = rich_app_at("en-US", (520.0, 700.0));
    show_ribbon(&mut h, RTab::Home);
    assert!(h.query_by_label("Scroll the ribbon left").is_none());
    h.get_by_label("Scroll the ribbon right").click();
    steps(&mut h, 4);
    assert!(h.query_by_label("Scroll the ribbon left").is_some());
    // a window wide enough for the whole tab: no arrows
    let mut h = rich_app_at("en-US", (2400.0, 700.0));
    show_ribbon(&mut h, RTab::Home);
    assert!(h.query_by_label("Scroll the ribbon right").is_none());
}

fn revision(app: &App) -> u64 {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.get("revision")?.as_u64())
        .unwrap()
}

/// Closes whatever a button opened.
fn close_all(h: &mut Harness<'_, App>) {
    let a = h.state_mut();
    a.cmd = ribbon::DocUi::default();
    a.form = None;
    a.backstage = None;
    a.error = None;
    a.formula = Default::default();
    steps(h, 2);
}

/// Every ribbon button does its work, opens a window or a form, or is greyed: none answers with
/// an error that names a parameter (what a click runs is `ribbon::invoke` with the selection's
/// values).
#[test]
fn no_ribbon_button_answers_with_a_missing_parameter() {
    let mut bad = Vec::new();
    for tab in ribbon::TABS
        .into_iter()
        .chain([RTab::Format, RTab::Visual, RTab::Table, RTab::Measure])
    {
        let mut h = rich_app("en-US");
        let ids: BTreeSet<&str> = ribbon_layout::commands(tab).into_iter().collect();
        for c in ids.into_iter().filter_map(registry::find) {
            // starts another program
            if c.id == "file.open_in_desktop" {
                continue;
            }
            if h.state()
                .loaded
                .as_ref()
                .is_none_or(|l| l.snap["report"]["pages"][0]["visuals"][0].is_null())
            {
                h = rich_app("en-US");
            }
            if tab.contextual() {
                select_for(&mut h, tab);
            }
            show_ribbon(&mut h, tab);
            let p = ribbon::prefill(h.state(), c, None);
            ribbon::invoke(h.state_mut(), c.id, p);
            steps(&mut h, 4);
            let a = h.state();
            let shown = match &a.cmd.result {
                Some((_, Some(Err(e)))) => Some(e.clone()),
                _ => a.error.clone(),
            };
            let asks = |e: &str| {
                e.contains("at least one") || c.form.iter().any(|f| e.contains(&format!("`{}`", f.name)))
            };
            if let Some(e) = shown.filter(|e| asks(e)) {
                bad.push(format!("{}: {e}", c.id));
            }
            close_all(&mut h);
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}

/// Model properties, Interaction settings, Theme colors, Text classes and Change sources open
/// the window that has their settings, and run nothing.
#[test]
fn the_settings_commands_open_their_windows() {
    use crate::options_dialog::Page;
    use crate::theme_dialog::Section;
    let mut h = rich_app("en-US");
    let rev = revision(h.state());
    let mut open = |id: &str| {
        close_all(&mut h);
        let p = ribbon::prefill(h.state(), registry::find(id).unwrap(), None);
        ribbon::invoke(h.state_mut(), id, p);
        steps(&mut h, 4);
        let a = h.state();
        assert_eq!(revision(a), rev, "{id} changed the file");
        assert_eq!(a.error, None, "{id}");
        (
            a.cmd.options.as_ref().map(|d| d.page),
            a.cmd.theme.as_ref().map(|d| d.section),
            a.form.as_ref().map(|f| f.id),
        )
    };
    let options = |p| (Some(p), None, None);
    let theme = |s| (None, Some(s), None);
    assert_eq!(open("model.set"), options(Page::SemanticModel));
    assert_eq!(open("report.settings"), options(Page::ReportSettings));
    assert_eq!(open("theme.set_colors"), theme(Section::NameColors));
    assert_eq!(open("theme.set_text_classes"), theme(Section::Text));
    assert_eq!(open("theme.set_visual_style"), theme(Section::Visuals));
    assert_eq!(open("sources.rebase"), (None, None, Some("sources.rebase")));
}

/// New visual adds a chart where the page is free and selects it, with no form.
#[test]
fn new_visual_adds_a_selected_chart_on_a_free_place() {
    let mut h = rich_app("en-US");
    show_ribbon(&mut h, RTab::Insert);
    h.get_by_label("New visual").click();
    steps(&mut h, 4);
    assert!(h.state().form.is_none());
    let list = h.state().loaded.as_ref().unwrap().snap["report"]["pages"][0]["visuals"].clone();
    let list = list.as_array().unwrap();
    assert_eq!(list.len(), 2);
    let rect = |v: &Value| {
        let n = |k: &str| v[k].as_f64().unwrap() as f32;
        egui::Rect::from_min_size(egui::pos2(n("x"), n("y")), egui::vec2(n("width"), n("height")))
    };
    let new = list.iter().find(|v| v["type"] != "card").unwrap();
    let card = list.iter().find(|v| v["type"] == "card").unwrap();
    assert!(!rect(new).intersects(rect(card)), "over the card");
    assert_eq!(
        rect(new).size(),
        egui::vec2(400.0, 300.0),
        "Desktop's default size"
    );
    let sel = h.state().cmd.visual.clone().expect("the new visual is selected");
    assert_eq!(json!(sel.visual), new["name"]);
}

/// On a page without room for a visual of the usual size a smaller one takes the room there is, and on a full page
/// it covers as little as it can (gap G510).
#[test]
fn a_new_visual_keeps_off_the_others_on_a_page_almost_full() {
    let page = |visuals: Value| json!({"width": 1280, "height": 720, "visuals": visuals});
    let at = |x, y, w, h| json!({"x": x, "y": y, "width": w, "height": h});
    let rect = |v: &Value| {
        let n = |k: &str| v[k].as_f64().unwrap() as f32;
        egui::Rect::from_min_size(egui::pos2(n("x"), n("y")), egui::vec2(n("width"), n("height")))
    };
    let (w, h) = crate::panes::NEW_SIZE;
    // a strip of 300 points is left at the right
    let wide = at(0, 0, 960, 720);
    let new = crate::panes::free_place(&page(json!([wide])), w, h);
    assert!(!new.intersects(rect(&wide)), "{new:?}");
    assert!(new.width() < w && new.max.x <= 1280.0, "{new:?}");
    // nothing is left but a corner less covered
    let full = [at(0, 0, 1280, 500), at(0, 500, 700, 220), at(700, 520, 300, 200)];
    let new = crate::panes::free_place(&page(json!(full)), w, h);
    let over = |r: egui::Rect| -> f32 {
        let parts = full
            .iter()
            .map(|v| rect(v).intersect(r))
            .filter(|o| o.is_positive());
        parts.map(|o| o.area()).sum()
    };
    let corner = egui::Rect::from_min_size(egui::pos2(20.0, 20.0), egui::vec2(w, h));
    assert!(over(new) < over(corner), "{new:?}");
}

/// The commands whose button opens a window over the report.
const OPEN_A_DIALOG: [&str; 28] = [
    "model.set",
    "report.settings",
    "theme.set_colors",
    "theme.customize",
    "model.remove_unused",
    "model.add_date_table",
    "model.replace_dax",
    "model.validate",
    "measure.from_template",
    "measure.quick",
    "parameter.what_if",
    "parameter.fields",
    "parameter.set",
    "relationship.add",
    "relationship.set",
    crate::autodetect::COMMAND,
    "role.set_permission",
    "perspective.add",
    "translations.import",
    "visual.remove_custom",
    "visual.calculation.add",
    "button.add",
    "icon.add",
    "page.format",
    "table.enter_data",
    "source.navigate",
    crate::source_settings::LIST,
    crate::pq_editor::LIST,
];

/// With a dialog open no shortcut acts on what is behind it; closed, they act again. New
/// relationship's window is drawn in another order than the others.
#[test]
fn no_shortcut_acts_behind_an_open_dialog() {
    let mut h = rich_app("en-US");
    let mut bad = Vec::new();
    for id in OPEN_A_DIALOG {
        close_all(&mut h);
        select_for(&mut h, RTab::Visual);
        let c = registry::find(id).unwrap();
        let p = ribbon::prefill(h.state(), c, None);
        ribbon::invoke(h.state_mut(), id, p);
        steps(&mut h, 4);
        assert!(h.state().form.is_none(), "{id} opens a form");
        // (Autodetect's own preview raises it)
        let (sent, before) = (h.state().sent.len(), revision(h.state()));
        for (key, m) in [
            (Key::M, Modifiers::COMMAND),
            (Key::Z, Modifiers::COMMAND),
            (Key::S, Modifiers::COMMAND),
            (Key::Delete, Modifiers::NONE),
            (Key::F5, Modifiers::NONE),
            (Key::P, Modifiers::COMMAND | Modifiers::SHIFT),
        ] {
            press(&mut h, key, m);
        }
        let a = h.state_mut();
        let edits = ["page.add", "edit.undo", "file.save", "visual.remove"];
        let ran = a.sent.iter().skip(sent).any(|c| edits.contains(&c.id));
        if ran || a.palette.take().is_some() || revision(a) != before {
            bad.push(id);
            h = rich_app("en-US");
        }
    }
    assert!(bad.is_empty(), "a key acted behind {bad:#?}");
    close_all(&mut h);
    let before = revision(h.state());
    press(&mut h, Key::M, Modifiers::COMMAND);
    assert!(revision(h.state()) > before, "no dialog: the key acts");
}

/// Remove unused lists the unused objects, removes the ticked ones only, in one undo step, and
/// nothing on Cancel.
#[test]
fn remove_unused_lists_the_objects_and_removes_the_ticked_ones() {
    let make = || {
        let mut s = rich_session();
        for name in ["Old one", "Old ]two"] {
            s.execute(
                "measure.add",
                &json!({"table": "Sales", "name": name, "expression": "1"}),
            )
            .unwrap();
        }
        s
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 6);
    let measures = |h: &Harness<'_, App>| h.state().loaded.as_ref().unwrap().snap["model"].to_string();
    let rev = revision(h.state());
    for button in ["Cancel", "Remove"] {
        show_ribbon(&mut h, RTab::Analyze);
        h.get_by_label("Remove unused").click();
        steps(&mut h, 6);
        assert_eq!(revision(h.state()), rev, "removed before a question");
        h.get_by_label("[Old one]").click();
        steps(&mut h, 2);
        if button == "Cancel" {
            h.get_by_label("Cancel").click();
            steps(&mut h, 4);
            assert_eq!(revision(h.state()), rev);
            assert!(h.state().cmd.result.is_none());
        } else {
            h.get_by_label_contains("Remove (").click();
            steps(&mut h, 4);
        }
    }
    assert_eq!(h.state().error, None);
    assert!(
        measures(&h).contains("Old one"),
        "an unticked measure was removed"
    );
    assert!(!measures(&h).contains("Old ]two"));
    press(&mut h, Key::Z, Modifiers::COMMAND);
    assert!(measures(&h).contains("Old ]two"), "one undo step");
}

/// Delete removes the relationship selected in the Model view, but not from behind the window
/// that edits it.
#[test]
fn delete_spares_the_relationship_behind_its_window() {
    let make = || {
        let mut s = rich_session();
        for (id, p) in [
            ("table.add", json!({"name": "Kinds"})),
            (
                "column.add",
                json!({"table": "Kinds", "name": "Category", "data_type": "string"}),
            ),
            (
                "relationship.add",
                json!({"from": "Sales[Category]", "to": "Kinds[Category]"}),
            ),
        ] {
            s.execute(id, &p).unwrap();
        }
        s
    };
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1280.0, 800.0));
    steps(&mut h, 6);
    let count = |h: &Harness<'_, App>| {
        h.state().loaded.as_ref().unwrap().snap["model"]["relationships"]
            .as_array()
            .map_or(0, Vec::len)
    };
    h.state_mut().show_tab(Tab::Model);
    steps(&mut h, 3);
    h.state_mut().model_view.sel = Some(Sel::Rel(0));
    steps(&mut h, 2);
    crate::relationships_dialog::edit(
        h.state_mut(),
        &json!({"from": "Sales[Category]", "to": "Kinds[Category]"}),
    );
    steps(&mut h, 4);
    assert!(h.state().cmd.rel_edit.is_some());
    press(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(count(&h), 1, "deleted from behind the window");
    h.state_mut().cmd.rel_edit = None;
    h.state_mut().model_view.sel = Some(Sel::Rel(0));
    steps(&mut h, 3);
    press(&mut h, Key::Delete, Modifiers::NONE);
    assert_eq!(count(&h), 0);
}
