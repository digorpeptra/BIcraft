//! `Python.Execute` and `R.Execute` in the session's evaluations: the script connectors
//! `allow_connectors: ["python"]` and `["r"]` register (`bicraft-scripts`,
//! `docs/formats/scripts.md`).
//!
//! Role: create connector
//!
//! A script runs only when the command's caller names its family in `allow_connectors`, and
//! never in server mode. The interpreter is the one of `BICRAFT_PYTHON_HOME` or
//! `BICRAFT_R_HOME` (its home directory, as Desktop's Python and R scripting options), else the
//! `python` (`python3`) or `Rscript` the PATH finds. A command starts a script once, however many
//! of its evaluations read it ([`crate::call_scope::scripts_kept`]).

use std::path::PathBuf;
use std::sync::Arc;

use bicraft_data::connect::Connector;
use bicraft_scripts::{Language, ScriptConnector, Settings};

use crate::Session;

/// The environment variable with the Python home directory.
pub const PYTHON_HOME_ENV: &str = "BICRAFT_PYTHON_HOME";
/// The environment variable with the R home directory.
pub const R_HOME_ENV: &str = "BICRAFT_R_HOME";

/// The connector of `language` for this session.
pub(crate) fn connector(s: &Session, language: Language) -> Result<Arc<dyn Connector>, String> {
    if s.server_config().is_some() {
        return Err(format!(
            "server mode: {} scripts ({}) never run on a server",
            language.label(),
            language.function()
        ));
    }
    let env = match language {
        Language::Python => PYTHON_HOME_ENV,
        Language::R => R_HOME_ENV,
    };
    let home = bicraft_env::var_os(env)
        .filter(|h| !h.is_empty())
        .map(PathBuf::from);
    #[cfg(test)]
    let home = tests::HOME.with(|h| h.borrow().clone()).or(home);
    Ok(Arc::new(ScriptConnector::keeping(
        language,
        Settings {
            home,
            ..Settings::default()
        },
        crate::call_scope::scripts_now(),
    )))
}

#[cfg(test)]
#[path = "scripting_tests.rs"]
mod tests;
