//! The FHIR connector of the session (G21): the organizational account's bearer tokens, held in
//! memory for the session by `source.credentials {kind: fhir, url, authentication:
//! organizational, token}` (never written to a file, a journal, a log or an answer), and the
//! connector `allow_connectors: ["fhir"]` registers (`refresh::connectors`).
//!
//! A server is signed in to with the token entered for its base URL (`bicraft_fhir::key`), else
//! the access token of its organizational account's sign-in (`source.sign_in {kind: fhir, url}`,
//! renewed when due, `signin.rs`), else anonymously, the two kinds Microsoft Learn lists for the
//! FHIR connector (Anonymous, Organizational account). See docs/formats/fhir.md.
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_fhir::{Credential, FhirConnector, Settings, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{Kept, KeptBy};
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Bearer tokens by server, shared by the connectors of the session.
pub type FhirTokens = Kept<Servers>;

/// What [`FhirTokens`] are kept by.
pub struct Servers;

impl KeptBy for Servers {
    type Held = Token;
    const NAME: &'static str = "FhirTokens";
    const WHAT: &'static str = "tokens";

    fn key(source: &str) -> String {
        bicraft_fhir::key(source)
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<FhirConnector>, String> {
    crate::sandbox::require_network(s, "the FHIR connector")?;
    let settings = match &s.fhir_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.fhir_tokens.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(FhirConnector::new(
        Arc::new(move |key: &str| {
            if let Some(t) = store.get(key) {
                return Ok(Credential::Bearer(t));
            }
            // the sign-in to this very server: its token goes nowhere else
            match sign_ins.access_token("fhir", key) {
                Some(Ok(t)) => Token::new(t.expose()).map(Credential::Bearer).ok_or_else(|| {
                    format!("the sign-in to {key} gave an access token that cannot be sent: sign in again")
                }),
                Some(Err(reason)) => Err(reason),
                None => Ok(Credential::Anonymous),
            }
        }),
        settings,
    )))
}

/// The server URL a command names (`url`), checked.
pub(crate) fn url_param(p: &Value) -> Result<&str, String> {
    let url = str_param(p, "url")?.trim();
    bicraft_fhir::server(url)?;
    Ok(url)
}

/// `source.credentials {kind: fhir, url, authentication?: organizational | anonymous, token?,
/// clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "authentication", "token", "clear"])?;
    let url = url_param(p)?;
    let shown = bicraft_fhir::key(url);
    let authentication = opt_str(p, "authentication")?.map(str::to_ascii_lowercase);
    let anonymous = match authentication.as_deref() {
        None | Some("organizational" | "organizational account" | "oauth" | "aad" | "entra") => false,
        Some("anonymous") => true,
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for FHIR (expected anonymous or organizational: Microsoft Learn \
                 lists these two kinds for the FHIR connector; bicraft does not sign in with a user name and password, \
                 a key or Windows)"
            ));
        }
    };
    if anonymous || opt_bool(p, "clear")?.unwrap_or(false) {
        if anonymous && p.get("token").is_some_and(|t| !t.is_null()) {
            return Err("anonymous access takes no `token`".into());
        }
        let cleared = s.fhir_tokens.clear(url);
        return Ok(json!({
            "kind": "fhir",
            "url": shown,
            "authentication": "anonymous",
            "stored": false,
            "cleared": cleared,
        }));
    }
    let token = match p.get("token") {
        Some(Value::String(t)) => Token::new(t).ok_or(
            "`token` must hold the organizational account's access token (at most 16 KiB, no space or control \
             character)",
        )?,
        None | Some(Value::Null) => return Err("`token` must hold the organizational account's access token".into()),
        Some(_) => return Err("`token` must be text".into()),
    };
    s.fhir_tokens.set(url, token)?;
    Ok(json!({
        "kind": "fhir",
        "url": shown,
        "authentication": "organizational",
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_by_server_and_debug() {
        let c = FhirTokens::default();
        let t = Token::new("fhir-secret-of-the-test").unwrap();
        c.set("https://Fhir.example.com/r4/", t).unwrap();
        assert!(c.get(&bicraft_fhir::key("https://fhir.example.com/r4")).is_some());
        assert!(
            c.get(&bicraft_fhir::key("https://other.example.com/r4"))
                .is_none()
        );
        assert!(!format!("{c:?}").contains("fhir-secret"));
        assert_eq!(c.sources(), ["https://fhir.example.com/r4"]);
        assert!(c.clear("https://fhir.example.com/r4"));
        assert!(c.sources().is_empty());
    }
}
