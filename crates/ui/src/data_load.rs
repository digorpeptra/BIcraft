//! The rows of tables just loaded (Get data's Load) or whose queries just changed (Close & Apply):
//! `model.refresh` of those tables follows at once, so that the report shows them and the project
//! keeps them, whether they come from a file or a database. The status bar says how many came. What
//! the refresh needs is asked as for any other ([`crate::data_age`], [`crate::file_access`],
//! [`crate::source_settings`]). A PBIX, a server's workspace and a model never saved are left to
//! Refresh: there a refresh writes the file, or its policy decides.
//!
//! Role: load table (ui)

use serde_json::{Value, json};

use crate::App;
use crate::actions::Call;
use crate::app::Then;
use crate::i18n::Lang;

const REFRESH: &str = "model.refresh";
/// What a refresh says of a report changed since it was saved (`crates/engine/src/refresh.rs`):
/// true of any table just loaded, and the title bar shows it.
const UNSAVED: &str = "the model has unsaved edits";

/// Reads the rows of `tables`; `said` is what the load has to say, kept before their count.
/// False: the open report is one that Refresh reads.
pub fn read(app: &mut App, tables: Vec<String>, from: &Value, said: String) -> bool {
    let project = app
        .loaded
        .as_ref()
        .and_then(|l| l.snap.pointer("/model/data_state"))
        .is_some_and(Value::is_object);
    if tables.is_empty() || !project || !app.local_session() || crate::ribbon::state(app, REFRESH).is_err() {
        return false;
    }
    let mut params = json!({"tables": tables});
    for k in ["data_root", "allow_connectors"] {
        if let Some(v) = from.get(k) {
            params[k] = v.clone();
        }
    }
    app.cmd.refreshed = params.clone();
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
    let quiet = |v: &Value| {
        let mut said = v.get("warnings").and_then(Value::as_array).into_iter().flatten();
        said.all(|w| w.as_str().is_some_and(|w| w.starts_with(UNSAVED)))
    };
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

/// Shows the answer of a refresh in its window, unless it asks for a permission or a sign-in.
pub fn refused(app: &mut App, r: Result<Value, String>) {
    if crate::data_age::refused(app, REFRESH, &r)
        || crate::file_access::refused(app, REFRESH, &r)
        || crate::source_settings::refused(app, REFRESH, &r)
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
