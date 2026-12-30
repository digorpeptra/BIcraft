//! What the app says beside an amount past the largest one Power BI holds (`past_currency` in a visual's data, a query's
//! result and an export's; docs/formats/dax-functions.md, "Past the largest amount"): the names of the values, then
//! one sentence, with a warning sign. On a page the drawing says it (`bicraft_render::past`).
//!
//! Role: format visual warning (ui)

use egui::{Color32, Label, RichText, Sense, Ui, vec2};
use serde_json::Value;

use crate::i18n::Lang;
use crate::icons::{self, Icon};

/// What is said of `v`, an answer or a visual's data; `None`: it names no such value.
pub fn said(v: &Value, l: Lang) -> Option<String> {
    let names = v.get("past_currency")?.as_array()?.iter();
    let names: Vec<&str> = names.filter_map(Value::as_str).take(8).collect();
    let words = l.t(
        "Past the largest amount Power BI can hold (922 trillion): Power BI Desktop shows another value here",
        "Au-delà du plus grand montant que contient Power BI (922 billions) : Power BI Desktop affiche ici une autre valeur",
    );
    (!names.is_empty()).then(|| format!("{} — {words}", crate::app::clip(&names.join(", "), 200)))
}

/// Shows it under what it is about.
pub fn show(ui: &mut Ui, v: Option<&str>, ink: Color32) {
    let Some(text) = v else { return };
    ui.horizontal_top(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(14.0, 14.0), Sense::hover());
        icons::paint(ui.painter(), r, Icon::Warning, ink, false);
        ui.add(Label::new(RichText::new(text).color(ink)).wrap());
    });
}
