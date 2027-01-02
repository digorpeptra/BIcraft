//! A refresh, or a query shown in the Power Query editor, that needs files of this computer asks first. A report reads no local file until a
//! folder is allowed (docs/dev/security.md), so a report opened again cannot refresh its CSV files
//! or workbooks: this dialog says which folder they are in (`sources.list`) and runs
//! `model.refresh {data_root}` with it, or with another one, once the user agrees. The engine keeps
//! the folder as long as the report stays open.
//!
//! Role: authorize path (ui)

use egui::RichText;
use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::theme::Tokens;
use crate::widgets;

const REFRESH: &str = "model.refresh";
/// What the engine says of a file it may not read (`crates/data/src/m/lib/files.rs`).
pub const REFUSED: [&str; 2] = ["file access is disabled", "outside the allowed file roots"];

/// What was refused, to run again once the folder is allowed.
#[derive(Debug, Clone, PartialEq)]
enum After {
    /// `model.refresh` with these parameters.
    Refresh(Value),
    /// The step shown in the Power Query editor.
    Query,
}

/// The question, while it is open.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    after: After,
    /// The folder that holds every file the report names, when there is one.
    pub folder: Option<String>,
    /// The answer is to be remembered for this report.
    remember: bool,
}

/// Whether `error` is the engine refusing a file no allowed folder holds.
pub fn blocked(error: &str) -> bool {
    REFUSED.iter().any(|r| error.contains(r))
}

/// Whether this window may allow a folder: the session runs on this computer.
pub fn can_allow(app: &App) -> bool {
    app.local_session() && app.shell.pick_folder.is_some()
}

/// Whether this window may allow the folder the report names: also that of a server's session its user may
/// refresh, which reads no folder outside its workspace.
pub(crate) fn can_name(app: &App) -> bool {
    let served = !app.local_session() && !app.shell.no_commands;
    can_allow(app) || served && crate::ribbon::state(app, REFRESH).is_ok()
}

/// What allowing a folder means.
pub(crate) fn trust(l: crate::i18n::Lang) -> &'static str {
    l.t(
        "Allow it only if you trust the report. It may read this folder and those inside it until you close it.",
        "N'autorisez que si vous faites confiance au rapport. Il pourra lire ce dossier et ceux qu'il contient jusqu'à sa fermeture.",
    )
}

/// Asks for the folder of the query the Power Query editor shows.
pub fn ask_for_query(app: &mut App) {
    if can_allow(app) {
        ask(app, After::Query);
    }
}

fn ask(app: &mut App, after: After) {
    app.cmd.file_access = Some(Ask {
        after,
        folder: None,
        remember: false,
    });
    app.run(
        Call {
            id: "sources.list",
            params: json!({}),
        },
        Then::FileAccess,
    );
}

/// Opens the question when `answer` is a refresh refused for want of a folder; false: the answer
/// is shown as any other.
pub fn refused(app: &mut App, id: &str, answer: &Result<Value, String>) -> bool {
    let asks = id == REFRESH && can_name(app) && matches!(answer, Err(e) if blocked(e));
    if !asks {
        return false;
    }
    // no folder is picked on a server: the one the report names, or none
    if !can_allow(app) {
        let params = app.cmd.refreshed.clone();
        return params.get("data_root").is_none() && crate::data_age::ask_named(app, params);
    }
    app.cmd.result = None;
    let mut params = std::mem::take(&mut app.cmd.refreshed);
    // allowed in the Power Query editor already: not asked twice
    if let Some((report, folder)) = app.cmd.folder_allowed.take()
        && report == crate::data_age::report(app)
        && params.get("data_root").is_none()
        && let Some(c) = crate::registry::find(REFRESH)
    {
        if !params.is_object() {
            params = json!({});
        }
        params["data_root"] = json!(folder);
        crate::ribbon::send(app, c, params);
        return true;
    }
    if params.get("data_root").is_none() && crate::data_age::run_remembered(app, &params) {
        return true;
    }
    // databases to allow as well: one question for both
    if crate::data_age::ask_with_files(app, &params) {
        return true;
    }
    ask(app, After::Refresh(params));
    true
}

/// The answer of `sources.list`: the folder to propose.
pub fn answer(app: &mut App, r: Result<Value, String>) {
    if let (Some(ask), Ok(v)) = (app.cmd.file_access.as_mut(), r) {
        ask.folder = folder_of(&v);
    }
}

/// The folder that holds every file and folder named in the sources' M: none when a path is
/// computed, or when only a whole disk holds them all.
pub(crate) fn folder_of(sources: &Value) -> Option<String> {
    let mut common: Option<Vec<&str>> = None;
    let list = sources.get("sources").and_then(Value::as_array)?;
    let arguments = list
        .iter()
        .filter_map(|s| s.get("arguments").and_then(Value::as_array));
    for a in arguments.flatten() {
        let is_file = match a.get("role").and_then(Value::as_str) {
            Some("path") => true,
            Some("folder") => false,
            _ => continue,
        };
        let path = a.get("value").and_then(Value::as_str)?;
        let mut parts: Vec<&str> = path.split_inclusive(['/', '\\']).collect();
        if is_file {
            parts.pop();
        }
        let same = |c: &Vec<&str>| {
            c.iter()
                .zip(&parts)
                .take_while(|(a, b)| name(a) == name(b))
                .count()
        };
        let n = common.as_ref().map_or(parts.len(), same);
        parts.truncate(n);
        common = Some(parts);
    }
    let common = common?;
    // `/`, `C:\` and `\\server\` hold no named folder
    let named = common
        .iter()
        .filter(|p| !name(p).is_empty() && !p.contains(':'))
        .count();
    let share = common.first().is_some_and(|p| name(p).is_empty())
        && common.get(1).is_some_and(|p| name(p).is_empty());
    let enough = named > if share { 1 } else { 0 };
    enough.then(|| common.concat())
}

/// A part of a path without its separator.
fn name(part: &str) -> &str {
    part.trim_end_matches(['/', '\\'])
}

/// Draws the question when it is open.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(mut ask) = app.cmd.file_access.take() else {
        return;
    };
    let l = app.lang;
    let t = Tokens::get(ctx);
    let mut open = true;
    let mut close = false;
    let mut allow = false;
    let mut choose = false;
    let can_remember = crate::data_age::can_remember(app) && ask.after != After::Query;
    egui::Window::new(l.t("Allow access to files", "Autoriser l'accès aux fichiers"))
        .id(egui::Id::unique("bicraft-file-access"))
        .collapsible(false)
        .resizable(false)
        .open(&mut open)
        .anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0))
        .show(ctx, |ui| {
            widgets::dialog_width(ui, 460.0);
            widgets::dialog_body(ui, "bicraft-file-access-body", |ui| {
                let query = ask.after == After::Query;
                ui.label(match ask.folder {
                    Some(_) if query => l.t(
                        "To show this query, the report reads files in this folder:",
                        "Pour afficher cette requête, le rapport lit des fichiers de ce dossier :",
                    ),
                    None if query => l.t(
                        "To show this query, the report reads files of this computer. Choose the folder that holds them.",
                        "Pour afficher cette requête, le rapport lit des fichiers de cet ordinateur. Choisissez le dossier qui les contient.",
                    ),
                    Some(_) => l.t(
                        "To refresh, this report reads files in this folder:",
                        "Pour s'actualiser, ce rapport lit des fichiers de ce dossier :",
                    ),
                    None => l.t(
                        "To refresh, this report reads files of this computer. Choose the folder that holds them.",
                        "Pour s'actualiser, ce rapport lit des fichiers de cet ordinateur. Choisissez le dossier qui les contient.",
                    ),
                });
                if let Some(f) = &ask.folder {
                    ui.add_space(4.0);
                    ui.label(RichText::new(crate::app::clip(f, 400)).strong().color(t.text));
                }
                ui.add_space(4.0);
                ui.label(
                    RichText::new(trust(l)).color(t.text_dim),
                );
                crate::data_age::remember_box(ui, l, can_remember, &mut ask.remember);
            });
            let other = l.t("Choose a folder…", "Choisir un dossier…");
            let primary = widgets::Primary {
                label: match ask.folder {
                    Some(_) if ask.after == After::Query => l.t("Allow", "Autoriser"),
                    Some(_) => l.t("Allow and refresh", "Autoriser et actualiser"),
                    None => other,
                },
                enabled: true,
                why: "",
            };
            let footer = widgets::dialog_footer(ui, Some(primary), l.t("Cancel", "Annuler"), |ui| {
                choose = ask.folder.is_some() && ui.button(other).clicked();
            });
            match ask.folder {
                Some(_) => allow = footer.ok(),
                None => choose = footer.ok(),
            }
            close = footer.cancel.clicked();
        });
    let picked = app.pick_folder_at(egui::Id::unique("bicraft-file-access-folder"), choose);
    let folder = match picked {
        Some(p) => Some(p.display().to_string()),
        None if allow => ask.folder.clone(),
        None => None,
    };
    if let Some(folder) = folder {
        let After::Refresh(mut params) = ask.after else {
            crate::pq_editor::allow_folder(app, folder);
            return;
        };
        if !params.is_object() {
            params = json!({});
        }
        if ask.remember && can_remember {
            crate::data_age::remember(app, Some(folder.clone()));
        }
        params["data_root"] = json!(folder);
        if let Some(c) = crate::registry::find(REFRESH) {
            crate::ribbon::send(app, c, params);
        }
        return;
    }
    if open && !close && !crate::keyboard::escape(ctx) {
        app.cmd.file_access = Some(ask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(paths: &[(&str, Option<&str>)]) -> Option<String> {
        let sources: Vec<Value> = paths
            .iter()
            .map(|(role, value)| json!({"arguments": [{"role": role, "value": value}]}))
            .collect();
        folder_of(&json!({"sources": sources}))
    }

    #[test]
    fn the_folder_proposed_holds_every_file_and_never_a_whole_disk() {
        let file = |p| ("path", Some(p));
        assert_eq!(
            folder(&[file("/data/shop/a.csv")]).as_deref(),
            Some("/data/shop/")
        );
        assert_eq!(
            folder(&[file("/data/shop/a.csv"), ("folder", Some("/data/stock"))]).as_deref(),
            Some("/data/")
        );
        assert_eq!(
            folder(&[file(r"C:\Data\2025\a.csv"), file(r"C:\Data\2026\b.csv")]).as_deref(),
            Some(r"C:\Data\")
        );
        assert_eq!(folder(&[file("/data/a.csv"), file("/home/b.csv")]), None);
        assert_eq!(folder(&[file(r"C:\a.csv")]), None);
        assert_eq!(folder(&[file(r"C:\Data\a.csv"), file(r"D:\Data\b.csv")]), None);
        assert_eq!(
            folder(&[file(r"\\srv\one\a.csv"), file(r"\\srv\two\b.csv")]),
            None
        );
        // a computed path: nobody can tell the folder
        assert_eq!(folder(&[file("/data/shop/a.csv"), ("path", None)]), None);
        assert_eq!(folder(&[]), None);
    }
}
