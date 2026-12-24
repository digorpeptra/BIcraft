//! What the views show when there is nothing yet: a model with no tables offers Get data and
//! Enter data, an empty page says how to add a visual.
//! Role: describe model (ui)

use egui::{Align, Layout, Rect, RichText, Stroke, Ui, UiBuilder, vec2};
use serde_json::{Value, json};

use crate::app::App;
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets::{self, Why};

/// The two ways on from a model with no tables: command, English and French label.
const WAYS: [(&str, &str, &str); 2] = [
    ("source.navigate", "Get data", "Obtenir des données"),
    ("table.enter_data", "Enter data", "Entrer des données"),
];

/// Whether each of the two ways can run, and why not.
pub type Ways = [Result<(), String>; 2];

pub fn ways(app: &App) -> Ways {
    WAYS.map(|(id, _, _)| crate::ribbon::state(app, id))
}

/// Whether `model` has no tables.
pub fn no_tables(model: &Value) -> bool {
    model
        .get("tables")
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty)
}

/// The sentence and its two buttons, centred; the command of the one clicked.
pub fn model(ui: &mut Ui, l: Lang, ways: &Ways) -> Option<&'static str> {
    let mut clicked = None;
    ui.vertical_centered(|ui| {
        let text = l.t("The model has no tables yet", "Le modèle n'a pas encore de table");
        ui.add(egui::Label::new(RichText::new(text).font(crate::fonts::semibold_px(16.0))).wrap());
        ui.add_space(10.0);
        for (i, ((id, en, fr), way)) in WAYS.iter().zip(ways).enumerate() {
            let label = l.t(en, fr);
            let why = way.as_ref().err().map_or("", String::as_str);
            let r = if i == 0 {
                widgets::primary(ui, label, way.is_ok(), why)
            } else {
                let button = egui::Button::new(label).min_size(vec2(0.0, 26.0));
                ui.add_enabled(way.is_ok(), button).why_disabled(why)
            };
            if r.clicked() {
                clicked = Some(*id);
            }
            ui.add_space(4.0);
        }
    });
    clicked
}

/// [`model`] in a view of the app, `top` points down: a click runs its command.
pub fn show(app: &mut App, ui: &mut Ui, top: f32) {
    ui.add_space(top);
    let ways = ways(app);
    if let Some(id) = model(ui, app.lang, &ways) {
        crate::ribbon::invoke(app, id, json!({}));
    }
}

/// Over the page drawn at `rect`, when it has nothing on it: a card saying how to go on.
pub fn page(app: &mut App, ui: &mut Ui, rect: Rect) {
    let Some(snap) = app.loaded.as_ref().map(|x| x.snap.clone()) else {
        return;
    };
    let at = format!("/report/pages/{}/visuals", app.active_page());
    let empty = snap
        .pointer(&at)
        .and_then(Value::as_array)
        .is_some_and(Vec::is_empty);
    if !empty || app.chrome.reading() || crate::ribbon::state(app, "visual.add").is_err() {
        return;
    }
    // the part of the page in sight
    let seen = rect.intersect(ui.clip_rect());
    let w = (seen.width() - 16.0).clamp(200.0, 380.0);
    let card = Rect::from_center_size(seen.center(), vec2(w, 140.0));
    let mut child = ui.new_child(
        UiBuilder::new()
            .max_rect(card)
            .layout(Layout::top_down(Align::Center)),
    );
    let t = Tokens::of(app.prefs.theme);
    egui::Frame::NONE
        .fill(t.card)
        .stroke(Stroke::new(1.0, t.separator))
        .corner_radius(8.0)
        .inner_margin(14.0)
        .show(&mut child, |ui| {
            if snap.get("model").is_some_and(no_tables) {
                show(app, ui, 0.0);
                return;
            }
            let text = app.lang.t(
                "Pick a visual in the Visualizations pane, or drag a field from the Data pane onto the page.",
                "Choisissez un visuel dans le volet Visualisations, ou faites glisser un champ du volet Données sur la page.",
            );
            ui.add(egui::Label::new(RichText::new(text).color(t.text)).wrap());
        });
}
