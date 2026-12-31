//! The offer to repair a report whose groups BIcraft 0.9.0 and before saved shifted (gap G645): a
//! banner over the views with Repair, which runs `report.repair`, and Not now. Nothing changes until
//! Repair is clicked; the change is an ordinary edit, undone as one.
//!
//! Role: edit report (ui)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::theme::{self, Tokens};

const REPAIR: &str = "report.repair";

/// The groups of the open report saved shifted (`report.shifted_groups` of the snapshot).
fn shifted(app: &App) -> u64 {
    app.loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/report/shifted_groups"))
        .and_then(Value::as_u64)
        .unwrap_or(0)
}

/// The banner, unless it was put off for this document or its reader may not edit.
pub fn banner(app: &mut App, ui: &mut Ui) {
    if shifted(app) == 0 || app.cmd.repair_later || crate::ribbon::state(app, REPAIR).is_err() {
        return;
    }
    let l = app.lang;
    let t = Tokens::of(app.prefs.theme);
    let (mut repair, mut later) = (false, false);
    egui::Panel::top("bicraft-repair-banner")
        .frame(
            egui::Frame::NONE
                .fill(t.accent_soft)
                .inner_margin(egui::Margin::symmetric(12, 6)),
        )
        .show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(
                    RichText::new(l.t(
                        "Some groups of visuals were saved out of place by an old version, and are drawn so.",
                        "Des groupes de visuels ont été enregistrés décalés par une ancienne version, et sont dessinés ainsi.",
                    ))
                    .font(theme::bold(13.0))
                    .color(t.text),
                );
                ui.add_space(12.0);
                repair = ui.button(l.t("Repair", "Réparer")).clicked();
                later = ui.button(l.t("Not now", "Plus tard")).clicked();
            });
        });
    if repair {
        crate::panes::exec(app, REPAIR, json!({}));
    }
    app.cmd.repair_later |= later;
}
