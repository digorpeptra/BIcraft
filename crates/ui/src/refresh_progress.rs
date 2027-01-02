//! How far a refresh has come, in its window: a bar, how many tables were begun of those it loads, what it reads or
//! writes now and for how long it has run. The engine says each table it begins ([`Update::Loading`]); a server,
//! whose page hears of some only, counts them too ([`Update::Begun`]). How many there are is the
//! snapshot's tables; for a refresh of some of them, the bar gives way to the count.
//!
//! [`Update::Loading`]: crate::source::Update::Loading
//! [`Update::Begun`]: crate::source::Update::Begun
//!
//! Role: render step (ui)

use egui::{RichText, Ui};
use serde_json::Value;

use crate::App;
use crate::i18n::Lang;
use crate::theme::Tokens;

const REFRESH: &[&str] = &[crate::data_load::REFRESH];

/// What is known of the refresh that runs.
#[derive(Debug, Default)]
pub struct Progress {
    /// The command, and when the window first showed it.
    call: Option<(u64, f64)>,
    /// The tables it said it began.
    begun: Vec<String>,
    /// How many a server counted.
    counted: usize,
    /// The tables are read and the file is put together.
    file: bool,
}

/// The refresh begins table `name`.
pub(crate) fn begins(app: &mut App, name: &str) {
    let p = &mut app.cmd.progress;
    if !p.begun.iter().any(|t| t == name) {
        p.begun.push(name.to_string());
    }
}

/// A server began `n` tables so far.
pub(crate) fn counted(app: &mut App, n: usize) {
    let p = &mut app.cmd.progress;
    p.counted = p.counted.max(n);
}

/// The file is put together.
pub(crate) fn writes_the_file(app: &mut App) {
    app.cmd.progress.file = true;
}

/// A new refresh starts from nothing.
pub(crate) fn restart(app: &mut App) {
    app.cmd.progress = Progress::default();
}

/// What the window shows of it.
pub(crate) struct Shown {
    begun: usize,
    of: Option<usize>,
    file: bool,
    now: String,
    seconds: u64,
}

/// How many tables the file is written with: those a query loads, then the calculated ones, the hidden ones and
/// the calendars. `None` for a refresh of some tables only: what it recalculates beside them is not known here.
fn tables(app: &App) -> Option<usize> {
    if app.cmd.refreshed.get("tables").is_some() {
        return None;
    }
    let all = app.loaded.as_ref()?.snap.pointer("/model/tables")?;
    let holds_rows = |t: &&Value| t.get("storage_mode").and_then(Value::as_str) != Some("directQuery");
    let n = all.as_array()?.iter().filter(holds_rows).count();
    Some(n).filter(|n| *n > 0)
}

/// The refresh that runs, at `time` of the window; `None`: none does.
pub(crate) fn shown(app: &mut App, time: f64) -> Option<Shown> {
    let tag = app.oldest_call(REFRESH)?;
    let of = tables(app);
    let now = app.status.clone();
    let p = &mut app.cmd.progress;
    let since = match p.call {
        Some((t, since)) if t == tag => since,
        _ => {
            p.call = Some((tag, time));
            time
        }
    };
    let begun = p.counted.max(p.begun.len());
    Some(Shown {
        begun,
        // (never "9 of 8")
        of: of.map(|n| n.max(begun)),
        file: p.file,
        now,
        seconds: (time - since).max(0.0) as u64,
    })
}

/// The share of the work that is done: a table begun is not read yet, and the file comes last.
fn share(s: &Shown) -> Option<f32> {
    let of = s.of?;
    let done = if s.file { of } else { s.begun.saturating_sub(1) };
    Some(done as f32 / of.saturating_add(1) as f32)
}

/// `m:ss`.
fn clock(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

/// Draws it.
pub(crate) fn show(ui: &mut Ui, s: &Shown, l: Lang, t: &Tokens) {
    let begun = s.begun.to_string();
    let line = match s.of {
        Some(of) => {
            let of = of.to_string();
            crate::tr!(l, "Table {begun} of {of}", "Table {begun} sur {of}", begun, of)
        }
        None => crate::tr!(l, "Tables begun: {begun}", "Tables commencées : {begun}", begun),
    };
    if let Some(share) = share(s) {
        ui.add(
            egui::ProgressBar::new(share)
                .fill(t.accent)
                .desired_height(10.0)
                .animate(false),
        );
        ui.add_space(4.0);
    }
    ui.horizontal(|ui| {
        ui.spinner();
        ui.label(RichText::new(line).strong().color(t.text));
        ui.label(RichText::new(clock(s.seconds)).monospace().color(t.text_dim));
    });
    if !s.now.is_empty() {
        ui.label(RichText::new(&s.now).color(t.text));
    }
    ui.add_space(4.0);
    ui.label(
        RichText::new(l.t(
            "Refreshing: the file is written once every table has loaded",
            "Actualisation : le fichier est écrit une fois toutes les tables chargées",
        ))
        .color(t.text_dim),
    );
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_millis(500));
}
