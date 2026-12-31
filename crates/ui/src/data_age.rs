//! The age of the rows a project keeps, in the window (gap G270): the status bar says when the data
//! was read, or that a table has none (over a database or the web, or over files no folder was allowed
//! for), and opens the dialog that says why the rows are out of date, reads them again or removes them.
//! A refresh refused because its queries reach a source nobody allowed opens the same dialog, once per open
//! report. It is one question, whatever a refresh needs: the sources and the folder of the files (gaps G618, G814).
//! [`unread`] is what every other place says of rows the engine may not read, in the stead of its refusal.
//!
//! The engine tells it all in the snapshot's `model.data_state` (`crates/engine/src/kept_data.rs`).
//!
//! Role: authorize connector (ui)

use egui::{RichText, Ui};
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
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
    /// The folder that holds the files a refresh reads, once known.
    folder: Option<String>,
}

/// The way to rows the engine may not read yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unread {
    /// A refresh of this window reads them, asking for what it needs.
    Load,
    /// Nobody can allow it here: who can, and how.
    Elsewhere(&'static str),
}

/// The way on when `error` is the engine refusing to read rows nobody allowed; `None`: `error` is another one.
pub(crate) fn unread(app: &App, error: &str) -> Option<Unread> {
    if crate::file_access::blocked(error) {
        return Some(match crate::file_access::can_allow(app) {
            true => Unread::Load,
            false => Unread::Elsewhere(elsewhere(app)),
        });
    }
    (blocked(error) && app.local_session()).then_some(Unread::Load)
}

/// How the files of a report are allowed where the window cannot do it.
pub(crate) fn elsewhere(app: &App) -> &'static str {
    let l = app.lang;
    if app.shell.no_commands {
        l.t(
            "The report reads files. Start this page again with their folder: bicraft-cli view FILE --data-root FOLDER",
            "Le rapport lit des fichiers. Relancez cette page avec leur dossier : bicraft-cli view FICHIER --data-root DOSSIER",
        )
    } else {
        l.t(
            "The report reads files, and a folder of files is allowed in the desktop app only: load the data there, then save.",
            "Le rapport lit des fichiers, et un dossier de fichiers ne s'autorise que dans l'application de bureau : \
             chargez-y les données, puis enregistrez.",
        )
    }
}

/// Says that rows are not loaded, with the way to them.
pub(crate) fn unread_note(app: &mut App, ui: &mut Ui, way: Unread) {
    let l = app.lang;
    let color = Tokens::of(app.prefs.theme).text_dim;
    ui.horizontal_wrapped(|ui| {
        ui.label(
            RichText::new(l.t("The data is not loaded.", "Les données ne sont pas chargées.")).color(color),
        );
        match way {
            Unread::Load => {
                if ui.button(l.t("Load data", "Charger les données")).clicked() {
                    crate::ribbon::invoke(app, REFRESH, json!({}));
                }
            }
            Unread::Elsewhere(how) => {
                ui.label(RichText::new(how).color(color));
            }
        }
    });
}

fn state(app: &App) -> Option<&Value> {
    let v = app.loaded.as_ref()?.snap.pointer("/model/data_state")?;
    v.is_object().then_some(v)
}

/// Whether the open PBIX shows rows older than its model: read by another value of a parameter, say.
fn older(app: &App) -> bool {
    let snap = app.loaded.as_ref().map(|l| &l.snap);
    snap.is_some_and(|s| s.pointer("/model/older_rows") == Some(&Value::Bool(true)))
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

/// Whether a refresh reads local files, and no folder was allowed.
fn files(s: &Value) -> bool {
    s.get("files").and_then(Value::as_bool).unwrap_or(false)
}

/// Opens the dialog on the refresh `params`.
fn open(app: &mut App, params: Value) {
    let d = &mut app.cmd.data_age;
    (d.open, d.params, d.folder) = (true, params, None);
    if state(app).is_some_and(files) && crate::file_access::can_allow(app) {
        app.run(
            Call {
                id: "sources.list",
                params: json!({}),
            },
            Then::DataFolder,
        );
    }
}

/// The answer of `sources.list`: the folder to name.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    app.cmd.data_age.folder = r.ok().and_then(|v| crate::file_access::folder_of(&v));
}

/// `2026-12-24T01:23:45Z` as `2026-12-24 01:23 UTC`.
pub(crate) fn when(iso: &str) -> String {
    match (iso.get(..10), iso.get(11..16)) {
        (Some(day), Some(time)) => format!("{day} {time} UTC"),
        _ => iso.to_string(),
    }
}

/// What the status bar says of the open file's rows: nothing when no refresh kept any and no
/// table needs one.
pub fn label(app: &App) -> Option<String> {
    let l = app.lang;
    if older(app) {
        return Some(l.t("Data out of date", "Données périmées").to_string());
    }
    let s = state(app)?;
    if !list(s, "missing").is_empty() {
        return Some(l.t("Data not loaded", "Données non chargées").to_string());
    }
    // Desktop's rows, some older than the model
    if text(s, "from") != "bicraft-data" {
        let stale = !list(s, "stale").is_empty();
        return stale.then(|| l.t("Data out of date", "Données périmées").to_string());
    }
    let at = when(text(s, "read_at"));
    Some(if list(s, "stale").is_empty() {
        format!("{} {at}", l.t("Data read", "Données lues"))
    } else {
        format!("{} {at}", l.t("Data out of date, read", "Données périmées, lues"))
    })
}

/// The status bar's button. A reading view has it for rows that are not there, and no other word on their age.
pub fn button(app: &mut App, ui: &mut Ui) {
    let missing = state(app).is_some_and(|s| !list(s, "missing").is_empty());
    if app.chrome.reading() && !missing {
        return;
    }
    let Some(label) = label(app) else { return };
    let l = app.lang;
    // a PBIX keeps one set of rows, in itself: there is only to read them again
    if older(app) {
        let r = ui.button(label).on_hover_text(l.t(
            "Some rows were read before a parameter or a query changed: refresh the data",
            "Des lignes ont été lues avant qu'un paramètre ou une requête change : actualiser les données",
        ));
        if r.clicked()
            && let Some(c) = crate::registry::find(REFRESH)
        {
            crate::ribbon::send(app, c, json!({}));
        }
        return;
    }
    let on = app.cmd.data_age.open;
    let r = ui.add(egui::Button::selectable(on, label)).on_hover_text(l.t(
        "When this project's data was read from its sources; refresh it or remove it",
        "Quand les données de ce projet ont été lues dans leurs sources ; les actualiser ou les supprimer",
    ));
    if r.clicked() {
        if on {
            app.cmd.data_age.open = false;
        } else {
            open(app, json!({}));
        }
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
        run(app, params, needs, None);
    } else {
        open(app, params);
    }
    true
}

/// Opens the question on a refresh refused for its files when it reaches sources to allow too: one question
/// for both. False: only the files are to be allowed.
pub(crate) fn ask_with_files(app: &mut App, params: &Value) -> bool {
    let needs = state(app).map(|s| list(s, "connectors").to_vec());
    let given = list(params, "allow_connectors");
    let here = report(app);
    let known = app.cmd.data_age.allowed.as_ref().filter(|(r, _)| *r == here);
    let to_ask = |c: &Value| !given.contains(c) && known.is_none_or(|(_, k)| !k.contains(c));
    let asks = needs.is_some_and(|n| n.iter().any(to_ask));
    if asks {
        open(app, params.clone());
    }
    asks
}

/// The refresh `params` with the connectors `needs` and the files of `folder` allowed.
fn run(app: &mut App, mut params: Value, needs: Vec<Value>, folder: Option<String>) {
    if !params.is_object() {
        params = json!({});
    }
    if let Some(f) = folder {
        params["data_root"] = json!(f);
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
        "older" => l.t(
            "its query changed since: the rows shown are older",
            "sa requête a changé depuis : les lignes affichées sont plus anciennes",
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
    let files = files(&s) && app.cmd.data_age.params.get("data_root").is_none();
    let can_allow = crate::file_access::can_allow(app);
    let folder = app.cmd.data_age.folder.clone();
    // a page that only follows the file runs no refresh, whatever it reads
    let runs = match app.shell.no_commands {
        true => crate::ribbon::state(app, REFRESH),
        false => Ok(()),
    };
    let elsewhere = elsewhere(app);
    let (mut open, mut refresh, mut forget, mut close, mut choose) = (true, false, false, false, false);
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
                } else if text(&s, "from") == "cache.abf" {
                    ui.label(l.t(
                        "This project shows the data Power BI Desktop saved with it.",
                        "Ce projet affiche les données que Power BI Desktop a enregistrées avec lui.",
                    ));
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
                if files {
                    ui.add_space(4.0);
                    match &folder {
                        Some(f) => {
                            ui.label(l.t(
                                "A refresh reads files in this folder:",
                                "Une actualisation lit des fichiers de ce dossier :",
                            ));
                            ui.label(RichText::new(crate::app::clip(f, 400)).strong().color(t.text));
                        }
                        None => {
                            ui.label(match can_allow {
                                true => l.t(
                                    "A refresh reads files of this computer. Choose the folder that holds them.",
                                    "Une actualisation lit des fichiers de cet ordinateur. Choisissez le dossier qui les contient.",
                                ),
                                false => elsewhere,
                            });
                        }
                    }
                    if can_allow {
                        ui.add_space(4.0);
                        ui.label(RichText::new(crate::file_access::trust(l)).color(t.text_dim));
                    }
                }
            });
            let other = l.t("Choose a folder…", "Choisir un dossier…");
            let pick = files && can_allow;
            let primary = widgets::Primary {
                label: match sources.is_empty() {
                    _ if pick && folder.is_none() => other,
                    true if !pick => l.t("Refresh", "Actualiser"),
                    _ => l.t("Allow and refresh", "Autoriser et actualiser"),
                },
                enabled: (!files || can_allow) && runs.is_ok(),
                why: match &runs {
                    Err(why) if !files => why,
                    _ => elsewhere,
                },
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
                choose = pick && folder.is_some() && ui.button(other).clicked();
                forget = read
                    && runs.is_ok()
                    && ui
                        .button(l.t("Remove the kept data", "Supprimer les données gardées"))
                        .clicked();
            });
            match pick && folder.is_none() {
                true => choose = footer.ok(),
                false => refresh = footer.ok(),
            }
            close = footer.cancel.clicked();
        });
    let picked = app.pick_folder_at(egui::Id::unique("bicraft-data-age-folder"), choose);
    let refresh = refresh || picked.is_some();
    if refresh {
        let params = std::mem::take(&mut app.cmd.data_age.params);
        let folder = picked.map(|p| p.display().to_string()).or(folder);
        run(
            app,
            params,
            list(&s, "connectors").to_vec(),
            folder.filter(|_| files),
        );
    } else if forget && let Some(c) = crate::registry::find(FORGET) {
        crate::ribbon::send(app, c, json!({}));
    }
    app.cmd.data_age.open = open && !close && !refresh && !forget && !crate::keyboard::escape(ctx);
}
