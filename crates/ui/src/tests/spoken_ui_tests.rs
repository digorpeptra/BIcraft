//! What the app says of the focus and of the changes away from it: the browser's words
//! (`crate::spoken`), the live region at a chart's points, and the values of the focused chart as
//! a table in the accessibility tree.
//! Role: check accessibility (ui)

use egui::accesskit::Role;
use egui::{Event, Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::NodeT;

use super::backstage_tests::steps;
use super::dialog_footer_ui_tests::{select_chart, shop};
use super::shop_snapshot;
use crate::App;
use crate::spoken::{self, Speaker};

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

/// What was said since the last call.
fn heard(h: &mut Harness<'_, App>) -> String {
    let ctx = h.ctx.clone();
    for _ in 0..4 {
        if let Some(said) = spoken::heard(h.state(), &ctx) {
            return said;
        }
        h.step();
    }
    String::new()
}

fn status(h: &Harness<'_, App>) -> String {
    h.state().status.clone()
}

/// The focus on the chart of the page.
fn on_the_chart(h: &mut Harness<'_, App>) {
    let sel = select_chart(h.state_mut());
    let id = crate::visual_focus::id(&sel.visual);
    h.state_mut().keyboard.keyboard = true;
    steps(h, 2);
    h.ctx.memory_mut(|m| m.request_focus(id));
    steps(h, 3);
}

#[test]
fn the_browser_says_the_focus_and_the_changes_once() {
    let mut h = shop("en-US", &shop_snapshot(), (1440.0, 860.0));
    h.ctx.add_plugin(Speaker::default());
    press(&mut h, Key::F6, Modifiers::CTRL);
    let first = heard(&mut h);
    // its name, what it is, and no tooltip that repeats the name
    assert!(first.contains(", button"), "{first:?}");
    assert_eq!(first.matches("Save").count(), 1, "{first:?}");
    // with the section, which the next frame says: the page's region keeps one text
    assert!(first.contains("Focus: Ribbon"), "{first:?}");
    // nothing moved: nothing is said again, however many frames are drawn
    steps(&mut h, 10);
    assert_eq!(heard(&mut h), "");
    press(&mut h, Key::Tab, Modifiers::NONE);
    let next = heard(&mut h);
    assert!(!next.is_empty() && next != first, "{next:?}");
    // a dialog is named when the focus comes into it, then only its controls
    crate::options_dialog::open(h.state_mut(), crate::options_dialog::Page::GlobalDataLoad);
    steps(&mut h, 8);
    let into = heard(&mut h);
    assert!(into.contains(", dialog, "), "{into:?}");
    press(&mut h, Key::Tab, Modifiers::NONE);
    let inside = heard(&mut h);
    assert!(!inside.is_empty() && !inside.contains(", dialog"), "{inside:?}");
    h.state_mut().cmd.options = None;
    steps(&mut h, 4);
    heard(&mut h);
    // a change away from the focus, once
    h.state_mut().error = Some("The file could not be read.".into());
    steps(&mut h, 6);
    let error = heard(&mut h);
    assert_eq!(error.matches("could not be read").count(), 1, "{error:?}");
    steps(&mut h, 6);
    assert_eq!(heard(&mut h), "");
    // with the pointer, nothing is said
    h.state_mut().keyboard.keyboard = false;
    h.state_mut().status = "Saved".into();
    steps(&mut h, 2);
    assert_eq!(heard(&mut h), "");
}

/// The browser builds egui's accessibility tree while the keyboard is used, and then only.
#[test]
fn the_browsers_tree_follows_the_keyboard() {
    let ctx = egui::Context::default();
    let mut app = App::new("en-US", super::fixed(crate::shell::Caps::BROWSER, None));
    let mut tree = |keyboard: bool| {
        app.keyboard.keyboard = keyboard;
        spoken::listen(&app, &ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |_| ());
        out.textures_delta.clear();
        out.platform_output.accesskit_update.is_some()
    };
    assert!(!tree(false));
    assert!(tree(true));
    assert!(!tree(false));
}

#[test]
fn a_charts_points_are_said_as_the_keyboard_reaches_them() {
    let mut h = shop("en-US", &shop_snapshot(), (1440.0, 860.0));
    on_the_chart(&mut h);
    press(&mut h, Key::ArrowRight, Modifiers::COMMAND);
    let first = status(&h);
    assert!(
        first.contains("Category: ") && first.ends_with("1 of 3"),
        "{first:?}"
    );
    press(&mut h, Key::ArrowRight, Modifiers::NONE);
    let second = status(&h);
    assert!(second.ends_with("2 of 3") && second != first, "{second:?}");
    // said when it moves, not at each frame: another message stays
    h.state_mut().status = "Saved".into();
    steps(&mut h, 5);
    assert_eq!(status(&h), "Saved");
}

#[test]
fn the_focused_chart_reads_as_a_table() {
    let mut h = shop("en-US", &shop_snapshot(), (1440.0, 860.0));
    let table = |h: &Harness<'_, App>| {
        h.root()
            .children_recursive()
            .find(|n| n.accesskit_node().role() == Role::Table)
            .map(|t| {
                t.children()
                    .map(|row| {
                        row.children()
                            .map(|c| {
                                let a = c.accesskit_node();
                                (a.role(), a.label().unwrap_or_default())
                            })
                            .collect::<Vec<_>>()
                    })
                    .collect::<Vec<_>>()
            })
    };
    assert!(table(&h).is_none(), "no visual has the focus");
    on_the_chart(&mut h);
    let rows = table(&h).expect("the chart's values");
    let (head, body) = rows.split_first().unwrap();
    assert!(head.iter().all(|(r, _)| *r == Role::ColumnHeader));
    assert_eq!(head[0].1, "Category");
    let find = |name: &str| {
        body.iter()
            .find(|r| r[0] == (Role::Cell, name.to_string()))
            .map(|r| r[1].1.clone())
    };
    assert_eq!(body.len(), 3);
    assert_eq!(find("Wheels").as_deref(), Some("150"));
    assert_eq!(find("Toys").as_deref(), Some("5"));
}

/// The table a chart reads as says that it holds the first columns only.
#[test]
fn a_wide_visuals_table_says_how_many_columns_it_has() {
    let mut loaded = shop_snapshot();
    let snap = std::sync::Arc::make_mut(&mut loaded.snap);
    for page in snap["report"]["pages"].as_array_mut().unwrap() {
        for v in page["visuals"].as_array_mut().unwrap() {
            let Some(cols) = v
                .pointer_mut("/data/columns")
                .and_then(serde_json::Value::as_array_mut)
            else {
                continue;
            };
            let more = 40 - cols.len();
            for i in 0..more {
                cols.push(
                    serde_json::json!({"name": format!("More {i}"), "role": "Tooltips", "kind": "measure"}),
                );
            }
            for r in v["data"]["rows"].as_array_mut().unwrap() {
                for i in 0..more {
                    r.as_array_mut().unwrap().push(serde_json::json!(i));
                }
            }
        }
    }
    let mut h = shop("en-US", &loaded, (1440.0, 860.0));
    on_the_chart(&mut h);
    let label = h
        .root()
        .children_recursive()
        .find(|n| n.accesskit_node().role() == Role::Table)
        .and_then(|t| t.accesskit_node().label())
        .expect("the chart's values");
    assert!(label.contains("the first 30 of 40 columns"), "{label}");
}
