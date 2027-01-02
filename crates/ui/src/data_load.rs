//! The rows of tables just loaded (Get data's Load) or whose queries just changed (Close & Apply):
//! `model.refresh` of those tables follows at once, so that the report shows them and the project
//! keeps them, whether they come from a file or a database. The status bar says how many came. What
//! the refresh needs is asked as for any other ([`crate::data_age`], [`crate::file_access`],
//! [`crate::source_settings`]). The rows of a new table of a database are held in memory, for the visuals to show them
//! at once, until a save writes them into the project (`crates/engine/src/fetched.rs`); so are those of a model never
//! saved, whose files are read when a visual needs them. In a browser, the rows of a project come the same way; a
//! PBIX, or a report never saved, of a server is left to Refresh: no rows are held there.
//!
//! Role: load table (ui)

use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;

pub(crate) const REFRESH: &str = "model.refresh";
/// What a refresh says of a report changed since it was saved (`crates/engine/src/refresh.rs`):
/// true of any table just loaded, and the title bar shows it.
const UNSAVED: &str = "the model has unsaved edits";
/// What it says of a report never saved (`crates/engine/src/fetched.rs`).
const HELD: &str = "the rows are held in memory";

/// Reads the rows of `tables`; `said` is what the load has to say, kept before their count.
/// False: the open report is one that Refresh reads.
pub fn read(app: &mut App, tables: Vec<String>, from: &Value, said: String) -> bool {
    let project = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/data_state"))
        .is_some_and(Value::is_object);
    let snap = app.loaded.as_ref().map(|l| &l.snap);
    let unsaved = snap.is_some_and(|s| s.pointer("/source/kind").and_then(Value::as_str) == Some("none"));
    // (a PBIX holds them until its save, as a report never saved: `crates/engine/src/fetched.rs`)
    let pbix = snap.is_some_and(|s| s.pointer("/source/format").and_then(Value::as_str) == Some("pbix"));
    let connectors = from.get("allow_connectors").and_then(Value::as_array);
    let asked = connectors.is_some_and(|c| !c.is_empty());
    let holds = app.local_session()
        || snap.is_some_and(|s| s.get("holds_rows").and_then(Value::as_bool) == Some(true));
    if tables.is_empty()
        || !(project || ((unsaved || pbix) && asked && holds))
        || crate::ribbon::state(app, REFRESH).is_err()
    {
        return false;
    }
    let mut params = json!({"tables": tables});
    for k in ["data_root", "allow_connectors"] {
        if let Some(v) = from.get(k) {
            params[k] = v.clone();
        }
    }
    // the visuals have the rows of a new table before a file does; a save writes them
    if asked {
        params["hold"] = json!(true);
    }
    app.cmd.refreshed = params.clone();
    crate::refresh_progress::restart(app);
    app.status = app
        .lang
        .t("Loading the data…", "Chargement des données…")
        .to_string();
    app.run(Call { id: REFRESH, params }, Then::Loaded(said));
    true
}

/// The answer of [`read`]: a line in the status bar, or what any refresh shows when it failed or
/// has something to tell.
pub fn answer(app: &mut App, said: String, r: Result<Value, String>) {
    match r {
        Ok(v) if quiet(&v) => {
            app.status = count(&v, &said, app.lang);
        }
        r => {
            app.status = said;
            refused(app, r);
        }
    }
}

/// Whether the answer `v` of a refresh warns of nothing the window does not show already.
fn quiet(v: &Value) -> bool {
    let mut said = v.get("warnings").and_then(Value::as_array).into_iter().flatten();
    said.all(|w| {
        w.as_str()
            .is_some_and(|w| w.starts_with(UNSAVED) || w.starts_with(HELD))
    })
}

/// The answer of a refresh asked for by its button: its window goes and the status bar says how many
/// tables were read, unless it failed or warns of something, which the window shows.
pub fn refreshed(app: &mut App, r: Result<Value, String>) {
    app.cmd.view = None;
    match r {
        Ok(v) if quiet(&v) => {
            app.cmd.result = None;
            let line = crate::ribbon::refresh_summary(&v, app.lang);
            app.status.clone_from(&line);
            app.cmd.told = Some((line, v));
        }
        r => app.cmd.result = Some((REFRESH, Some(r))),
    }
}

/// The status bar's button beside the line of the last refresh, while it is there: each table's
/// result, in the window.
pub fn details(app: &mut App, ui: &mut egui::Ui) {
    let told = app.cmd.told.as_ref();
    let Some((_, v)) = told.filter(|(line, _)| *line == app.status) else {
        return;
    };
    let v = v.clone();
    let l = app.lang;
    let b = ui
        .small_button(l.t("Details", "Détails"))
        .on_hover_text(l.t("What each table gave", "Ce que chaque table a donné"));
    if b.clicked() {
        app.cmd.view = None;
        app.cmd.result = Some((REFRESH, Some(Ok(v))));
    }
}

/// Shows the answer of a refresh in its window, unless it asks for a permission or a sign-in.
pub fn refused(app: &mut App, r: Result<Value, String>) {
    if crate::data_age::refused(app, REFRESH, &r)
        || crate::file_access::refused(app, REFRESH, &r)
        || crate::source_settings::refused(app, REFRESH, &r)
        || crate::large_results::refused(app, REFRESH, &r)
    {
        return;
    }
    app.cmd.view = None;
    app.cmd.result = Some((REFRESH, Some(r)));
}

/// `1,200 rows loaded`, after what the load said.
fn count(v: &Value, said: &str, l: Lang) -> String {
    let rows: u64 = v
        .get("tables")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|t| t.get("rows").and_then(Value::as_u64))
        .fold(0, u64::saturating_add);
    let n = usize::try_from(rows).unwrap_or(usize::MAX);
    let loaded = crate::trn!(
        l,
        n,
        ["{n} row loaded", "{n} rows loaded"],
        ["{n} ligne chargée", "{n} lignes chargées"]
    );
    if said.is_empty() {
        loaded
    } else {
        format!("{said} · {loaded}")
    }
}
