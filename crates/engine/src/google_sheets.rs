//! The Google Sheets connector of the session (G21): its Google access token, held in memory for
//! the session by `source.credentials {kind: googlesheets}` (never written to a file, a journal,
//! a log or an answer), and the connector `allow_connectors: ["googlesheets"]` registers
//! (`refresh::connectors`).
//!
//! Role: connect connector
//!
//! The token is a Google OAuth access token, as the Google BigQuery connector takes one
//! (`bigquery.rs`), here for a Drive read scope (`drive.readonly`): a session holds one for every
//! spreadsheet; without one it reads `BICRAFT_GOOGLE_SHEETS_TOKEN`. The token is read when a
//! spreadsheet is exported. See docs/formats/google-sheets.md.

use std::sync::{Arc, Mutex};

use bicraft_webdata::GoogleSheetsConnector;
use bicraft_webdata::auth::Secret;
use bicraft_webdata::google_sheets::{self as sheets, TokenProvider};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};

/// The environment variable holding a token when the session has none.
pub const TOKEN_ENV: &str = "BICRAFT_GOOGLE_SHEETS_TOKEN";
/// The environment variable naming another Drive API root (tests, private endpoints).
pub const API_ROOT_ENV: &str = "BICRAFT_GOOGLE_SHEETS_API_ROOT";

/// The session's Google Sheets token, shared by its connectors.
#[derive(Clone, Default)]
pub struct GoogleSheetsCredentials(Arc<Mutex<Option<Secret>>>);

impl std::fmt::Debug for GoogleSheetsCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "GoogleSheetsCredentials({})",
            if self.has() { "a token" } else { "none" }
        )
    }
}

impl GoogleSheetsCredentials {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Secret>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, t: Secret) {
        *self.slot() = Some(t);
    }

    pub fn clear(&self) -> bool {
        self.slot().take().is_some()
    }

    pub fn has(&self) -> bool {
        self.slot().is_some()
    }

    fn get(&self) -> Option<Secret> {
        self.slot().clone()
    }
}

/// The session's token, else the environment's.
fn token(store: &GoogleSheetsCredentials) -> Result<Secret, String> {
    store
        .get()
        .or_else(|| {
            bicraft_env::var(TOKEN_ENV)
                .ok()
                .filter(|t| !t.trim().is_empty())
                .map(|t| Secret::new(t.trim()))
        })
        .ok_or_else(|| {
            format!(
                "no Google Sheets access token: enter one in Get data › Google Sheets \
                 (source.credentials), or set {TOKEN_ENV} in the shell that runs bicraft; it is kept \
                 in memory only, never stored"
            )
        })
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<GoogleSheetsConnector>, String> {
    crate::sandbox::require_network(s, "the Google Sheets connector")?;
    let root = match &s.google_sheets_api_root {
        Some(r) => r.clone(),
        None => match bicraft_env::var(API_ROOT_ENV) {
            Ok(v) if !v.trim().is_empty() => v,
            _ => sheets::DEFAULT_API_ROOT.to_string(),
        },
    };
    let store = s.google_sheets_credentials.clone();
    let provider: TokenProvider = Arc::new(move || token(&store));
    GoogleSheetsConnector::new(bicraft_webdata::Settings::default(), &root, provider)
        .map(Arc::new)
        .map_err(|e| format!("the Google Drive API root: {e}"))
}

/// `source.credentials {kind: googlesheets, token?, clear?}`: one token for every spreadsheet
/// (`url` or `server`, when given, must be a Google Sheets URL: Data source settings names its
/// row's spreadsheet).
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "server", "authentication", "token", "clear"])?;
    // the spreadsheet a row of Data source settings names (`server` or `url`): checked only
    for key in ["url", "server"] {
        if let Some(url) = opt_str(p, key)?
            && !url.trim().is_empty()
        {
            sheets::spreadsheet_id(url).map_err(|e| e.message)?;
        }
    }
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.google_sheets_credentials.clear();
        return Ok(json!({"kind": "googlesheets", "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("token") | Some("organizational") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Google Sheets (expected token: a Google OAuth \
                 access token)"
            ));
        }
    }
    let text = match p.get("token") {
        Some(Value::String(t)) => t.trim(),
        _ => return Err("`token` must be text (a Google OAuth access token)".into()),
    };
    // a token travels in an HTTP header: no line breaks or other control characters
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err("`token` is longer than 8192 bytes or holds a control character".into());
    }
    if text.is_empty() {
        return Err("`token` is empty".into());
    }
    s.google_sheets_credentials.set(Secret::new(text));
    Ok(json!({"kind": "googlesheets", "authentication": "token", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_kept_hidden_and_cleared() {
        let mut s = Session::new();
        let r =
            source_credentials(&mut s, &json!({"kind": "googlesheets", "token": "ya29.hunter2"})).unwrap();
        assert_eq!(r["stored"], true);
        assert!(!r.to_string().contains("hunter2"));
        assert!(!format!("{:?}", s.google_sheets_credentials).contains("hunter2"));
        assert!(s.google_sheets_credentials.has());
        for bad in [
            json!({"kind": "googlesheets"}),
            json!({"kind": "googlesheets", "token": " "}),
            json!({"kind": "googlesheets", "token": "a\nb"}),
            json!({"kind": "googlesheets", "token": "t", "url": "https://example.com/x"}),
            json!({"kind": "googlesheets", "token": "t", "authentication": "basic"}),
            json!({"kind": "googlesheets", "token": "t", "server": "x"}),
        ] {
            assert!(source_credentials(&mut s, &bad).is_err(), "{bad}");
        }
        let r = source_credentials(&mut s, &json!({"kind": "googlesheets", "clear": true})).unwrap();
        assert_eq!(r["cleared"], true);
        assert!(!s.google_sheets_credentials.has());
    }
}
