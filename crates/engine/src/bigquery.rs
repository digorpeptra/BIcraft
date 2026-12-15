//! The Google BigQuery connector of the session (G21): its access token, held in memory for the
//! session by `source.credentials {kind: bigquery}` (never written to a file, a journal, a log
//! or an answer), and the connector `allow_connectors: ["bigquery"]` registers
//! (`refresh::connectors`).
//!
//! `GoogleBigQuery.Database` names no server, so a session holds one token for every BigQuery
//! call; without one it reads `BICRAFT_BIGQUERY_TOKEN`. The token is read when a source makes
//! its first request. See docs/formats/bigquery.md.
//!
//! Role: connect connector

use std::sync::{Arc, Mutex};

use bicraft_bigquery::{BigQueryConnector, Settings, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};

/// The session's BigQuery token, shared by its connectors.
#[derive(Clone, Default)]
pub struct BigQueryCredentials(Arc<Mutex<Option<Token>>>);

impl std::fmt::Debug for BigQueryCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "BigQueryCredentials({})",
            if self.has() { "a token" } else { "none" }
        )
    }
}

impl BigQueryCredentials {
    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Token>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, t: Token) {
        *self.slot() = Some(t);
    }

    pub fn clear(&self) -> bool {
        self.slot().take().is_some()
    }

    pub fn has(&self) -> bool {
        self.slot().is_some()
    }

    fn get(&self) -> Option<Token> {
        self.slot().clone()
    }
}

/// The session's token, else the environment's.
fn token(store: &BigQueryCredentials) -> Result<Token, String> {
    store
        .get()
        .or_else(|| Token::from_env(bicraft_bigquery::TOKEN_ENV))
        .ok_or_else(|| {
            format!(
                "no Google BigQuery access token: enter one in Get data › Google BigQuery \
             (source.credentials), or set {} in the shell that runs bicraft; it is kept in memory \
             only, never stored",
                bicraft_bigquery::TOKEN_ENV
            )
        })
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<BigQueryConnector>, String> {
    crate::sandbox::require_network(s, "the Google BigQuery connector")?;
    let settings = match &s.bigquery_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.bigquery_credentials.clone();
    Ok(Arc::new(BigQueryConnector::new(
        Arc::new(move || token(&store)),
        settings,
    )))
}

/// `source.credentials {kind: bigquery, token?, clear?}` (`server`, when given, must be
/// `GoogleBigQuery`: one BigQuery source per session).
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "authentication", "token", "clear"])?;
    if let Some(server) = opt_str(p, "server")?
        && !server.trim().is_empty()
        && !server.trim().eq_ignore_ascii_case(bicraft_bigquery::SOURCE)
    {
        return Err(format!(
            "Google BigQuery has one source, `{}`; `server` names nothing else",
            bicraft_bigquery::SOURCE
        ));
    }
    let source = bicraft_bigquery::SOURCE;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.bigquery_credentials.clear();
        return Ok(json!({"kind": "bigquery", "server": source, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("token") | Some("organizational") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Google BigQuery (expected token: an OAuth access token)"
            ));
        }
    }
    let text = match p.get("token") {
        Some(Value::String(t)) => t.as_str(),
        _ => return Err("`token` must be text (an OAuth access token)".into()),
    };
    // a token travels in an HTTP header: no line breaks or other control characters
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err("`token` is longer than 8192 bytes or holds a control character".into());
    }
    let t = Token::new(text).ok_or("`token` is empty")?;
    s.bigquery_credentials.set(t);
    Ok(json!({"kind": "bigquery", "server": source, "authentication": "token", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_token_is_kept_hidden_and_cleared() {
        let mut s = Session::new();
        let r = source_credentials(&mut s, &json!({"kind": "bigquery", "token": "ya29.hunter2"})).unwrap();
        assert_eq!(r["stored"], true);
        assert!(!r.to_string().contains("hunter2"));
        assert!(!format!("{:?}", s.bigquery_credentials).contains("hunter2"));
        assert!(s.bigquery_credentials.has());
        for bad in [
            json!({"kind": "bigquery"}),
            json!({"kind": "bigquery", "token": " "}),
            json!({"kind": "bigquery", "token": "a\nb"}),
            json!({"kind": "bigquery", "token": "t", "server": "other"}),
            json!({"kind": "bigquery", "token": "t", "authentication": "basic"}),
        ] {
            assert!(source_credentials(&mut s, &bad).is_err(), "{bad}");
        }
        let r = source_credentials(&mut s, &json!({"kind": "bigquery", "clear": true})).unwrap();
        assert_eq!(r["cleared"], true);
        assert!(!s.bigquery_credentials.has());
    }
}
