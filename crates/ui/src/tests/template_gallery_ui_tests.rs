//! File › New's report templates (`template_gallery.rs`): the gallery lists every built-in
//! template, a category narrows it, the arrow keys move the focus from card to card, and picking
//! a card replaces the document with the template (`template.new`), after asking when it has
//! unsaved changes. The source is an engine session run in the test, so the command is the real
//! one.

use std::path::Path;

use bicraft_engine::Session;
use egui::Key;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;

use super::backstage_tests::{engine_shell, report_session, steps};
use super::harness;
use crate::App;
use crate::shell::Caps;

fn app(make: impl Fn() -> Session + 'static) -> Harness<'static, App> {
    let mut app = App::new("en-US", engine_shell(Caps::DESKTOP, make));
    app.open_path(Path::new("r.pbip"));
    let mut h = harness(app, (1280.0, 2000.0));
    steps(&mut h, 6);
    h.get_by_label("File").click();
    steps(&mut h, 3);
    h
}

fn english() -> Vec<bicraft_templates::Template> {
    bicraft_templates::list(bicraft_templates::Lang::En)
}

fn template(id: &str) -> bicraft_templates::Template {
    english().into_iter().find(|t| t.id == id).unwrap()
}

fn shows(h: &Harness<'_, App>, t: &bicraft_templates::Template) -> bool {
    h.query_by_label_contains(&format!("{}. ", t.name)).is_some()
}

#[test]
fn file_new_lists_the_templates_and_creates_one() {
    let mut h = app(|| report_session(1));
    h.get_by_label("Report templates");
    let all = english();
    assert_eq!(all.len(), 14);
    for t in &all {
        assert!(shows(&h, t), "{} missing", t.name);
    }

    // a category narrows the gallery
    h.get_by_label("Operations").click();
    steps(&mut h, 3);
    let (inside, outside): (Vec<_>, Vec<_>) = all.iter().partition(|t| t.category == "operations");
    assert!(!inside.is_empty() && !outside.is_empty());
    assert!(inside.iter().all(|t| shows(&h, t)));
    assert!(outside.iter().all(|t| !shows(&h, t)));

    // the arrow keys move the focus to the next card and back
    let plant = template("plant");
    let card = format!("{}. ", plant.name);
    h.get_by_label_contains(&card).focus();
    steps(&mut h, 2);
    assert!(h.get_by_label_contains(&card).is_focused());
    h.key_press(Key::ArrowRight);
    steps(&mut h, 2);
    assert!(!h.get_by_label_contains(&card).is_focused());
    // the next card in reading order (the gallery's order is the list's)
    let at = inside.iter().position(|t| t.id == "plant").unwrap();
    let next = inside[at + 1];
    assert!(h.get_by_label_contains(&format!("{}. ", next.name)).is_focused());
    h.key_press(Key::ArrowLeft);
    steps(&mut h, 2);
    assert!(h.get_by_label_contains(&card).is_focused());

    // Enter picks it: the document becomes the template, and the File view closes
    h.key_press(Key::Enter);
    steps(&mut h, 8);
    assert!(h.state().sent.iter().any(|c| c.id == "template.new"));
    assert!(h.state().backstage.is_none());
    assert!(h.state().confirm.is_none());
    let pages: Vec<String> = h.state().page_names().into_iter().map(|p| p.1).collect();
    assert_eq!(pages, plant.pages);
}

#[test]
fn a_template_asks_before_replacing_unsaved_changes() {
    let mut h = app(|| {
        let mut s = report_session(1);
        s.dirty = true;
        s
    });
    let retail = template("retail");
    h.get_by_label_contains(&format!("{}. ", retail.name)).click();
    steps(&mut h, 3);
    // Cancel keeps the document
    h.get_by_label("Cancel").click();
    steps(&mut h, 3);
    assert!(h.state().confirm.is_none());
    assert!(!h.state().sent.iter().any(|c| c.id == "template.new"));
    assert_eq!(h.state().page_names().len(), 1);

    h.get_by_label_contains(&format!("{}. ", retail.name)).click();
    steps(&mut h, 3);
    h.get_by_label("Replace without saving").click();
    steps(&mut h, 8);
    assert!(h.state().sent.iter().any(|c| c.id == "template.new"));
    let pages: Vec<String> = h.state().page_names().into_iter().map(|p| p.1).collect();
    assert_eq!(pages, retail.pages);
    assert!(h.state().backstage.is_none(), "the new report is shown");
}

/// The start screen reads the pictures of the cards in view only: the others wait to be scrolled
/// to, though each already has its place and its name.
#[test]
fn a_cards_picture_is_read_once_in_view() {
    let app = App::new("en-US", engine_shell(Caps::DESKTOP, || report_session(1)));
    let mut h = harness(app, (1280.0, 700.0));
    steps(&mut h, 3);
    let pictures = |h: &Harness<'_, App>| {
        let textures = h.ctx.tex_manager();
        let textures = textures.read();
        let cards = textures.allocated();
        cards
            .filter(|(_, t)| t.name.starts_with("bicraft-template-"))
            .count()
    };
    let all = english();
    assert!(all.iter().all(|t| shows(&h, t)));
    let first = pictures(&h);
    assert!(first < all.len(), "{first}");
    let last = all.last().unwrap();
    h.get_by_label_contains(&format!("{}. ", last.name))
        .scroll_to_me();
    steps(&mut h, 20);
    assert!(pictures(&h) > first);
}
