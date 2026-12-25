//! The age of the rows a project keeps, in the window (gap G270): the status bar says when the data
//! was read, or that a table over a database or the web has none, and opens the dialog that says
//! why the rows are out of date, reads them again or removes them. A refresh refused because its
//! queries reach a source nobody allowed opens the same dialog, once per open report.
//!
//! The engine tells it all in the snapshot's `model.data_state` (`crates/engine/src/kept_data.rs`).
//!
//! Role: authorize connector (ui)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::i18n::Lang;
use crate::theme::Tokens;
use crate::widgets;

const REFRESH: &str = "model.refresh";
const FORGET: &str = "model.forget_data";
/// What the engine says of a source whose connector was not allowed (`bicraft_data::Error::ExternalSource`).
pub const REFUSED: &str = "external source, not evaluated";
/// Sources and tables named at most.
const LISTED: usize = 8;

/// The dialog, while it is open, and what the user allowed.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DataAge {
    pub open: bool,
    /// The refresh to run once allowed: the one refused, or all tables.
    params: Value,
    /// The report (its path) whose connectors were allowed, and those.
    allowed: Option<(Value, Vec<Value>)>,
}

fn state(app: &App) -> Option<&Value> {
    let v = app.loaded.as_ref()?.snap.pointer("/model/data_state")?;
    v.is_object().then_some(v)
}

fn list<'a>(v: &'a Value, key: &str) -> &'a [Value] {
    v.get(key).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Whether `error` is the engine refusing a source whose connector was not allowed.
pub fn blocked(error: &str) -> bool {
    error.contains(REFUSED)
}

/// The open report, as the permission names it.
pub(crate) fn report(app: &App) -> Value {
    let path = app.loaded.as_ref().and_then(|l| l.snap.pointer("/source/path"));
    path.cloned().unwrap_or(Value::Null)
}

/// `2026-12-24T01:23:45Z` as `2026-12-24 01:23 UTC`.
fn when(iso: &str) -> String {
    match (iso.get(..10), iso.get(11..16)) {
        (Some(day), Some(time)) => format!("{day} {time} UTC"),
        _ => iso.to_string(),
    }
}

/// What the status bar says of the open project's rows: nothing when no refresh kept any and no
/// table needs one.
pub fn label(app: &App) -> Option<String> {
    let l = app.lang;
    let s = state(app)?;
    if !list(s, "missing").is_empty() {
        return Some(l.t("Data not loaded", "Données non chargées").to_string());
    }
    if text(s, "from") != "bicraft-data" {
        return None;
    }
    let at = when(text(s, "read_at"));
    Some(if list(s, "stale").is_empty() {
        format!("{} {at}", l.t("Data read", "Données lues"))
    } else {
        format!("{} {at}", l.t("Data out of date, read", "Données périmées, lues"))
    })
}

/// The status bar's button.
pub fn button(app: &mut App, ui: &mut Ui) {
    let Some(label) = label(app) else { return };
    let l = app.lang;
    let on = app.cmd.data_age.open;
    let r = ui.add(egui::Button::selectable(on, label)).on_hover_text(l.t(
        "When this project's data was read from its sources; refresh it or remove it",
        "Quand les données de ce projet ont été lues dans leurs sources ; les actualiser ou les supprimer",
    ));
    if r.clicked() {
        app.cmd.data_age.open = !on;
        app.cmd.data_age.params = json!({});
    }
}

/// Follows a refresh refused for want of a connector: runs it again when the user allowed this
/// report's sources before, else asks. False: the answer is shown as any other.
pub fn refused(app: &mut App, id: &str, answer: &Result<Value, String>) -> bool {
    if id != REFRESH || !matches!(answer, Err(e) if blocked(e)) {
        return false;
    }
    let needs = state(app)
        .map(|s| list(s, "connectors").to_vec())
        .unwrap_or_default();
    let params = app.cmd.refreshed.clone();
    let given = list(&params, "allow_connectors");
    // allowed already: the refusal is of something else (a script), which its message says
    if needs.iter().all(|c| given.contains(c)) {
        return false;
    }
    app.cmd.result = None;
    let here = report(app);
    let known = app.cmd.data_age.allowed.as_ref();
    if known.is_some_and(|(r, c)| *r == here && needs.iter().all(|n| c.contains(n))) {
        run(app, params, needs);
    } else {
        app.cmd.data_age.open = true;
        app.cmd.data_age.params = params;
    }
    true
}

/// The refresh `params` with the connectors `needs` allowed.
fn run(app: &mut App, mut params: Value, needs: Vec<Value>) {
    if !params.is_object() {
        params = json!({});
    }
    if !needs.is_empty() {
        app.cmd.data_age.allowed = Some((report(app), needs.clone()));
        params["allow_connectors"] = Value::Array(needs);
    }
    if let Some(c) = crate::registry::find(REFRESH) {
        crate::ribbon::send(app, c, params);
    }
}

/// Why a table's rows are not today's, in words.
fn why(state: &str, l: Lang) -> Option<&'static str> {
    Some(match state {
        "query_changed" => l.t(
            "its query changed since: its rows are not shown",
            "sa requête a changé depuis : ses lignes ne sont pas affichées",
        ),
        "other_sign_in" => l.t(
            "read under another sign-in than yours",
            "lue sous une autre connexion que la vôtre",
        ),
        "not_kept" => l.t("not loaded yet", "pas encore chargée"),
        _ => return None,
    })
}

/// Draws the dialog when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if !app.cmd.data_age.open {
        return;
    }
    let Some(s) = state(app).cloned() else {
        app.cmd.data_age.open = false;
        return;
    };
    let l = app.lang;
    let t = Tokens::get(ctx);
    let read = text(&s, "from") == "bicraft-data";
    let sources = list(&s, "sources");
    let (mut open, mut refresh, mut forget, mut close) = (true, false, false, false);
    egui::Window::new(l.t("Data of this project", "Données de ce projet"))
        .id(egui::Id::unique("bicraft-data-age"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 460.0);
            widgets::dialog_body(ui, "bicraft-data-age-body", |ui| {
                if read {
                    let at = when(text(&s, "read_at"));
                    ui.label(format!("{} {at}.", l.t("Data read from its sources", "Données lues dans leurs sources")));
                } else {
                    ui.label(l.t(
                        "This project's data was not read from its sources yet.",
                        "Les données de ce projet n'ont pas encore été lues dans leurs sources.",
                    ));
                }
                let stale = list(&s, "tables")
                    .iter()
                    .filter_map(|x| Some((text(x, "table"), why(text(x, "state"), l)?)));
                for (table, why) in stale.clone().take(LISTED) {
                    let table = crate::app::clip(table, 60);
                    ui.label(crate::tr!(l, "{table}: {why}", "{table} : {why}", table, why));
                }
                if stale.count() > LISTED {
                    ui.label("…");
                }
                if !sources.is_empty() {
                    ui.add_space(4.0);
                    ui.label(l.t("A refresh asks these sources:", "Une actualisation interroge ces sources :"));
                    for x in sources.iter().take(LISTED) {
                        let name = crate::app::clip(text(x, "source"), 120);
                        ui.label(RichText::new(name).strong().color(t.text));
                    }
                    if sources.len() > LISTED {
                        ui.label("…");
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new(l.t(
                            "Allow it only if you trust the report: its queries run there with your sign-in. The rows are \
                             kept in the project's folder, for you only and out of git.",
                            "N'autorisez que si vous faites confiance au rapport : ses requêtes s'y exécutent sous votre \
                             connexion. Les lignes sont gardées dans le dossier du projet, pour vous seul et hors de git.",
                        ))
                        .color(t.text_dim),
                    );
                }
            });
            let primary = widgets::Primary {
                label: match sources.is_empty() {
                    false => l.t("Allow and refresh", "Autoriser et actualiser"),
                    true => l.t("Refresh", "Actualiser"),
                },
                enabled: true,
                why: "",
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
                forget = read
                    && ui
                        .button(l.t("Remove the kept data", "Supprimer les données gardées"))
                        .clicked();
            });
            refresh = footer.ok();
            close = footer.cancel.clicked();
        });
    if refresh {
        let params = std::mem::take(&mut app.cmd.data_age.params);
        run(app, params, list(&s, "connectors").to_vec());
    } else if forget && let Some(c) = crate::registry::find(FORGET) {
        crate::ribbon::send(app, c, json!({}));
    }
    app.cmd.data_age.open = open && !close && !refresh && !forget && !crate::keyboard::escape(ctx);
}
