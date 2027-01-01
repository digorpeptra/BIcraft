//! The status bar's Stop: it ends the refresh, the save, the pictures or the export that runs, and says
//! so until the engine has let go of it. What was stopped changed nothing: the file, the rows and the
//! undo steps are those of before (docs/dev/interface.md, "Stopping a long command").
//!
//! Role: render command (ui)

use egui::{RichText, Ui};

use crate::app::App;
use crate::icons::Icon;
use crate::theme::{self, Tokens};
use crate::widgets;

/// The commands that may take minutes, each of which leaves everything as it was once stopped.
pub const LONG: &[&str] = &[
    "file.save",
    "file.save_as",
    "file.convert",
    "model.refresh",
    "model.refresh_schema",
    "report.render",
    "report.export_pdf",
    "report.print",
    "visual.export_data",
];

/// How long such a command runs before the button comes: a quick one does not make the bar move.
const AFTER: f64 = 0.5;

/// What the status bar knows of the document's long command.
#[derive(Debug, Default)]
pub struct StopUi {
    /// The command, and when it was seen first.
    since: Option<(u64, f64)>,
    /// The command asked to stop.
    asked: Option<u64>,
}

/// Asks the long command that runs to stop; false when there is none.
pub fn stop(app: &mut App) -> bool {
    let Some(tag) = app.oldest_call(LONG) else {
        return false;
    };
    app.cmd.stop.asked = Some(tag);
    app.cancel_call(tag);
    app.status = stopping(app).to_string();
    true
}

fn stopping(app: &App) -> &'static str {
    app.lang.t("Stopping…", "Arrêt en cours…")
}

/// Whether the command that runs was asked to stop: what it says it does is over.
pub(crate) fn asked(app: &App) -> bool {
    app.cmd.stop.asked.is_some() && app.cmd.stop.asked == app.oldest_call(LONG)
}

/// The answer of command `tag`: whether it was stopped, which is no failure to show.
pub(crate) fn answered(app: &mut App, tag: u64, id: &str, error: Option<&String>) -> bool {
    let stop = &mut app.cmd.stop;
    let own = stop.asked.take_if(|t| *t == tag).is_some();
    if stop.since.is_some_and(|(t, _)| t == tag) {
        stop.since = None;
    }
    let stopped = LONG.contains(&id) && error.is_some_and(|e| e.contains(crate::dax_query::CANCELLED));
    if own && !stopped {
        // it was done before it heard: what it did is told, not that it stops
        app.status.clear();
    }
    stopped
}

/// What the status bar says of a command that was stopped.
pub(crate) fn stopped_text(app: &App) -> String {
    app.lang
        .t("Stopped. Nothing was changed.", "Arrêté. Rien n'a été modifié.")
        .to_string()
}

/// The button, beside the message that says what is being done.
pub(crate) fn button(app: &mut App, ui: &mut Ui) {
    let Some(tag) = app.oldest_call(LONG) else {
        app.cmd.stop = StopUi::default();
        return;
    };
    let now = ui.input(|i| i.time);
    let since = match app.cmd.stop.since {
        Some((t, since)) if t == tag => since,
        _ => {
            app.cmd.stop.since = Some((tag, now));
            now
        }
    };
    let left = since + AFTER - now;
    if left > 0.0 {
        ui.request_repaint_after(std::time::Duration::from_secs_f64(left));
        return;
    }
    let l = app.lang;
    if app.cmd.stop.asked == Some(tag) {
        let t = Tokens::get(ui.ctx());
        ui.label(
            RichText::new(stopping(app))
                .font(theme::font(12.0))
                .color(t.text_dim),
        );
        return;
    }
    let r = widgets::small_button(ui, Icon::Close, l.t("Stop", "Arrêter"), true, false).on_hover_text(l.t(
        "Stop what is being done: the file and the data stay as they were",
        "Arrêter l'opération en cours : le fichier et les données restent tels qu'ils étaient",
    ));
    if r.clicked() {
        stop(app);
    }
}
