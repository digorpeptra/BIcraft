//! L3: `Python.Execute` and `R.Execute` of BIcraft's Power Query evaluator, run by the user's own
//! Python or R.
//!
//! Registered in [`bicraft_data::SourceOptions::connectors`] only when the caller explicitly
//! allows script execution (`allow_connectors: ["python"]`, `["r"]`; never in server mode), a
//! [`ScriptConnector`] runs the script of an M step with the interpreter of the home directory
//! the user set ([`Settings::home`]), else the `python` (`python3`) or `Rscript` the PATH finds.
//! BIcraft ships no interpreter. Each table of the arguments record becomes a data frame named
//! by its field (pandas for Python, base R for R), and every data frame the script leaves comes
//! back as a table ([`exchange`] gives the file format, [`run`] the process). See
//! docs/formats/scripts.md.
//!
//! Role: connect connector

#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable
)]

pub mod exchange;
mod process;
pub mod run;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use bicraft_data::connect::{Arg, ConnectError, ConnectErrorKind, Connector, RemoteRows, ScriptRun, Source};

/// The script language of a connector.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    Python,
    R,
}

impl Language {
    /// The M function that runs it.
    pub fn function(self) -> &'static str {
        match self {
            Language::Python => "Python.Execute",
            Language::R => "R.Execute",
        }
    }

    /// The name `allow_connectors` allows it by.
    pub fn connector(self) -> &'static str {
        match self {
            Language::Python => "python",
            Language::R => "r",
        }
    }

    /// Its name in messages.
    pub fn label(self) -> &'static str {
        match self {
            Language::Python => "Python",
            Language::R => "R",
        }
    }

    /// BIcraft's wrapper script.
    pub fn wrapper(self) -> &'static str {
        match self {
            Language::Python => include_str!("wrapper.py"),
            Language::R => include_str!("wrapper.R"),
        }
    }
}

/// How scripts run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Settings {
    /// The interpreter's home directory (Python: the folder of `python.exe`, or of `bin/python3`;
    /// R: the folder holding `bin/Rscript`). `None`: the one the PATH finds.
    pub home: Option<PathBuf>,
    /// The longest a script may run, whatever the evaluation's own deadline.
    pub timeout: Duration,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            home: None,
            timeout: Duration::from_secs(30 * 60),
        }
    }
}

/// The connector of one script language.
#[derive(Debug, Clone)]
pub struct ScriptConnector {
    language: Language,
    settings: Settings,
    runs: Arc<run::Runs>,
}

impl ScriptConnector {
    pub fn new(language: Language, settings: Settings) -> Self {
        Self::keeping(language, settings, Arc::default())
    }

    /// A connector that starts no script `runs` holds, and keeps there what it runs.
    pub fn keeping(language: Language, settings: Settings, runs: Arc<run::Runs>) -> Self {
        Self {
            language,
            settings,
            runs,
        }
    }
}

impl Connector for ScriptConnector {
    fn name(&self) -> &'static str {
        self.language.connector()
    }

    fn handles(&self, function: &str) -> bool {
        function == self.language.function()
    }

    fn open(&self, function: &str, _: &[Arg]) -> Result<Box<dyn Source>, ConnectError> {
        Err(ConnectError::new(
            ConnectErrorKind::Unsupported,
            format!("`{function}` runs a script, it opens no source"),
        ))
    }

    fn runs_script(&self, function: &str) -> bool {
        self.handles(function)
    }

    fn run_script(
        &self,
        function: &str,
        script: &str,
        inputs: &[(String, RemoteRows)],
        caps: &ScriptRun,
    ) -> Result<Vec<(String, RemoteRows)>, ConnectError> {
        if !self.handles(function) {
            return Err(ConnectError::new(
                ConnectErrorKind::Unsupported,
                format!("`{function}` is not {}", self.language.function()),
            ));
        }
        run::run(&self.runs, self.language, &self.settings, script, inputs, caps)
    }
}
