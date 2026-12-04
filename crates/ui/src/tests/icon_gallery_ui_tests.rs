//! Insert › Icons (G147) through the accessibility tree: the ribbon button opens the gallery, the
//! search finds icons by English and French words and the status bar (the live region) says how
//! many, a tile and a theme swatch are picked, Insert runs `icon.add` and the new icon is
//! selected; the French labels and the palette's Find icons opening the gallery with its query.

use std::path::Path;

use bicraft_engine::Session;
use egui::accesskit::Role;
use egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use serde_json::{Value, json};

use super::backstage_tests::{engine_shell, steps};
use super::harness;
use crate::App;
use crate::registry::Tab as RTab;
use crate::shell::Caps;

fn session() -> Session {
    let mut s = Session::new();
    s.execute("model.new", &json!({"name": "Shop"})).unwrap();
    s.execute("report.new", &json!({})).unwrap();
    s.execute(
        "theme.set_colors",
        &json!({"data_colors": ["#AA3300", "#0055CC"], "foreground": "#102030"}),
    )
    .unwrap();
    s.dirty = false;
    s.report_dirty = false;
    s
}

fn app(lang: &str) -> Harness<'static, App> {
    let mut app = App::new(lang, engine_shell(Caps::DESKTOP, session)).with_sync_render();
    app.open_path(Path::new("shop.pbip"));
    let mut h = harness(app, (1400.0, 1000.0));
    for _ in 0..200 {
        h.step();
        if h.state().shown.is_some() {
            break;
        }
    }
    steps(&mut h, 2);
    h.state_mut().ribbon_tab = RTab::Insert;
    steps(&mut h, 3);
    h
}

fn type_into(h: &mut Harness<'_, App>, label: &str, text: &str) {
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
        .click();
    steps(h, 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::A);
    h.get_by(|n| n.role() == Role::TextInput && n.label().as_deref() == Some(label))
        .type_text(text);
    steps(h, 3);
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
fn search_pick_a_theme_colour_and_insert_an_icon() {
    let mut h = app("en-US");
    h.get_by_label("Icons").click();
    steps(&mut h, 3);
    assert!(h.state().cmd.icons.is_some(), "the gallery opens");
    // French words find the English-named icon; the live region says the count
    type_into(&mut h, "Search icons", "maison");
    assert!(h.state().status.contains("icons found"), "{}", h.state().status);
    h.get_by_label("house").click();
    steps(&mut h, 2);
    assert_eq!(
        h.state()
            .cmd
            .icons
            .as_ref()
            .and_then(|g| g.picked.clone())
            .as_deref(),
        Some("house")
    );
    // the second data colour of the theme: theme_color 3
    h.get_by(|n| n.role() == Role::Button && n.label().as_deref() == Some("Theme data colour 2 #0055CC"))
        .click();
    steps(&mut h, 2);
    // the window's Insert (the ribbon's Insert tab has the same name)
    h.get_all_by_label("Insert")
        .max_by(|a, b| a.rect().center().y.total_cmp(&b.rect().center().y))
        .unwrap()
        .click_accesskit();
    steps(&mut h, 8);
    let p = last_sent(&h, "icon.add").expect("icon.add was not sent");
    assert_eq!(p["icon"], "house");
    assert_eq!(p["theme_color"], 3);
    assert!(p.get("color").is_none(), "{p}");
    // inserted in that colour, selected, said, the gallery closed
    let snap = h.state().loaded.as_ref().unwrap().snap.clone();
    let visuals = snap["report"]["pages"][0]["visuals"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let image = visuals
        .iter()
        .find(|v| v["type"] == "image")
        .expect("an image visual");
    assert_eq!(
        h.state().cmd.visual.as_ref().map(|v| v.visual.clone()),
        image["name"].as_str().map(str::to_string),
        "the new icon is selected"
    );
    assert!(
        h.state().status.contains("Icon inserted: house"),
        "{}",
        h.state().status
    );
    assert!(h.state().cmd.icons.is_none());
    assert!(h.state().error.is_none(), "{:?}", h.state().error);
}

#[test]
fn the_gallery_in_french_and_from_the_palette() {
    let mut h = app("fr-FR");
    h.get_by_label("Icônes").click();
    steps(&mut h, 3);
    type_into(&mut h, "Rechercher des icônes", "flèche droite");
    h.get_by_label("arrow-right");
    assert!(
        h.state().status.contains("icônes trouvées"),
        "{}",
        h.state().status
    );
    h.get_by_label("Annuler").click_accesskit();
    steps(&mut h, 2);
    assert!(h.state().cmd.icons.is_none());
    // the palette's Find icons opens the gallery with its query
    crate::ribbon::invoke(h.state_mut(), "icon.search", json!({"query": "graphique"}));
    steps(&mut h, 3);
    let g = h.state().cmd.icons.clone().expect("the gallery opens");
    assert_eq!(g.query, "graphique");
    assert!(last_sent(&h, "icon.add").is_none());
}
