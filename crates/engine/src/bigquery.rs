//! The Google BigQuery connector of the session (G21): its access token, held in memory for the
//! session by `source.credentials {kind: bigquery}` (never written to a file, a journal, a log
//! or an answer), and the connector `allow_connectors: ["bigquery"]` registers
//! (`refresh::connectors`).
//!
//! `GoogleBigQuery.Database` names no server, so a session holds one token for every BigQuery
//! call; without one it reads `BICRAFT_BIGQUERY_TOKEN`. `GoogleBigQueryAad.Database` signs in
//! with Microsoft Entra ID: its one source, `GoogleBigQueryAad`, takes the Entra access token
//! `source.credentials {kind: bigquery, server: GoogleBigQueryAad, token}` stored, else the
//! session's Entra sign-in `source.sign_in {kind: bigquery, scope}`, and the connector exchanges
//! it for a Google token at Google's STS. Tokens are read when a source makes its first request.
//! See docs/formats/bigquery.md.
//!
//! Role: connect connector

use std::sync::{Arc, Mutex};

use bicraft_bigquery::{BigQueryConnector, Settings, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};

#[derive(Default)]
struct Slots {
    /// The Google access token of `GoogleBigQuery.Database`.
    google: Option<Token>,
    /// The Microsoft Entra access token of `GoogleBigQueryAad.Database`.
    entra: Option<Token>,
}

/// The session's BigQuery tokens, shared by its connectors.
#[derive(Clone, Default)]
pub struct BigQueryCredentials(Arc<Mutex<Slots>>);

impl std::fmt::Debug for BigQueryCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let said = |has: bool| if has { "a token" } else { "none" };
        write!(
            f,
            "BigQueryCredentials(google: {}, entra: {})",
            said(self.has()),
            said(self.has_entra())
        )
    }
}

impl BigQueryCredentials {
    fn slot(&self) -> std::sync::MutexGuard<'_, Slots> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, t: Token) {
        self.slot().google = Some(t);
    }

    pub fn clear(&self) -> bool {
        self.slot().google.take().is_some()
    }

    pub fn has(&self) -> bool {
        self.slot().google.is_some()
    }

    /// Stores the Microsoft Entra access token of `GoogleBigQueryAad.Database`.
    pub fn set_entra(&self, t: Token) {
        self.slot().entra = Some(t);
    }

    pub fn clear_entra(&self) -> bool {
        self.slot().entra.take().is_some()
    }

    pub fn has_entra(&self) -> bool {
        self.slot().entra.is_some()
    }

    fn get(&self) -> Option<Token> {
        self.slot().google.clone()
    }

    fn get_entra(&self) -> Option<Token> {
        self.slot().entra.clone()
    }
}

/// The name sign-ins, credentials and privacy levels key `GoogleBigQueryAad` by.
pub(crate) fn aad_key() -> String {
    bicraft_data::privacy::normalize("bigquery", bicraft_bigquery::SOURCE_AAD)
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

/// The Microsoft Entra token of `GoogleBigQueryAad.Database`: the session's, else its sign-in's.
fn entra_token(store: &BigQueryCredentials, sign_ins: &crate::signin::SignIns) -> Result<Token, String> {
    if let Some(t) = store.get_entra() {
        return Ok(t);
    }
    match sign_ins.access_token("bigquery", &aad_key()) {
        Some(t) => {
            t.and_then(|t| Token::new(t.expose()).ok_or_else(|| "the sign-in gave an empty token".into()))
        }
        None => Err(format!(
            "no Microsoft Entra token for Google BigQuery (Microsoft Entra ID): sign in with your organizational \
             account (source.sign_in {{kind: bigquery, scope}}, the scope of the Entra application your Google \
             workforce pool trusts) or enter an access token (source.credentials {{kind: bigquery, server: {}, \
             token}}); tokens are kept in memory only, never stored",
            bicraft_bigquery::SOURCE_AAD
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<BigQueryConnector>, String> {
    crate::sandbox::require_network(s, "the Google BigQuery connector")?;
    let settings = match &s.bigquery_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.bigquery_credentials.clone();
    let entra = s.bigquery_credentials.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(
        BigQueryConnector::new(Arc::new(move || token(&store)), settings)
            .with_entra(Arc::new(move || entra_token(&entra, &sign_ins))),
    ))
}

/// `source.credentials {kind: bigquery, token?, clear?}` (`server`, when given, must be
/// `GoogleBigQuery`: one BigQuery source per session), or `{kind: bigquery, server:
/// GoogleBigQueryAad, token?, clear?}` (a Microsoft Entra access token).
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "authentication", "token", "clear"])?;
    let server = opt_str(p, "server")?.map(str::trim).unwrap_or("");
    let entra = server.eq_ignore_ascii_case(bicraft_bigquery::SOURCE_AAD);
    if !server.is_empty() && !entra && !server.eq_ignore_ascii_case(bicraft_bigquery::SOURCE) {
        return Err(format!(
            "Google BigQuery has two sources, `{}` and `{}` (Microsoft Entra ID); `server` names nothing else",
            bicraft_bigquery::SOURCE,
            bicraft_bigquery::SOURCE_AAD
        ));
    }
    let source = if entra {
        bicraft_bigquery::SOURCE_AAD
    } else {
        bicraft_bigquery::SOURCE
    };
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = if entra {
            s.bigquery_credentials.clear_entra()
        } else {
            s.bigquery_credentials.clear()
        };
        return Ok(json!({"kind": "bigquery", "server": source, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("token") | Some("organizational") => {}
        Some("bearer") if entra => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Google BigQuery (expected token: {})",
                if entra {
                    "a Microsoft Entra access token"
                } else {
                    "an OAuth access token"
                }
            ));
        }
    }
    let text = match p.get("token") {
        Some(Value::String(t)) => t.as_str(),
        _ => return Err("`token` must be text (an access token)".into()),
    };
    // a token travels in an HTTP header or form: no line breaks or other control characters
    if text.len() > 8192 || text.chars().any(char::is_control) {
        return Err("`token` is longer than 8192 bytes or holds a control character".into());
    }
    let t = Token::new(text).ok_or("`token` is empty")?;
    if entra {
        s.bigquery_credentials.set_entra(t);
        return Ok(json!({
            "kind": "bigquery",
            "server": source,
            "authentication": "token",
            "stored": true,
            "note": "the Microsoft Entra token is exchanged for a Google token as given until it expires: bicraft \
                     does not renew a token entered here (source.sign_in {kind: bigquery, scope} signs in and renews)",
        }));
    }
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
