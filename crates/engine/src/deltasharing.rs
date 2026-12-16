//! The Delta Sharing connector of the session (G21): the bearer tokens, held in memory for the
//! session by `source.credentials {kind: deltasharing, url, token}` (never written to a file, a
//! journal, a log or an answer), and the connector `allow_connectors: ["deltasharing"]` registers
//! (`refresh::connectors`).
//!
//! A server's token is looked up by its URL (`bicraft_deltasharing::key`): the token entered for
//! the session, else the environment variable `BICRAFT_DELTA_SHARING_TOKEN`, else the profile file
//! `BICRAFT_DELTA_SHARING_PROFILE` names when its endpoint is that server (an expired profile is
//! refused). It is read when the first request runs. See docs/formats/delta-sharing.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_deltasharing::{DeltaSharingConnector, Settings, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most servers a session keeps a token for.
const MAX_SERVERS: usize = 1000;

/// Bearer tokens by server, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct DeltaSharingTokens(Arc<Mutex<HashMap<String, Token>>>);

impl std::fmt::Debug for DeltaSharingTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "DeltaSharingTokens({n} servers)")
    }
}

impl DeltaSharingTokens {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Token>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    /// Keeps `token` for the server `url`.
    pub fn set(&self, url: &str, token: Token) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_deltasharing::key(url);
        if m.len() >= MAX_SERVERS && !m.contains_key(&k) {
            return Err(format!("tokens are kept for {MAX_SERVERS} servers at most"));
        }
        m.insert(k, token);
        Ok(())
    }

    pub fn clear(&self, url: &str) -> bool {
        self.map().remove(&bicraft_deltasharing::key(url)).is_some()
    }

    /// The token of a server by its key ([`bicraft_deltasharing::key`]).
    pub fn get(&self, key: &str) -> Option<Token> {
        self.map().get(key).cloned()
    }

    /// The servers a token is kept for (their keys), sorted.
    pub fn sources(&self) -> Vec<String> {
        let mut v: Vec<String> = self.map().keys().cloned().collect();
        v.sort();
        v
    }
}

/// The token of the profile file `BICRAFT_DELTA_SHARING_PROFILE` names, when its endpoint is the
/// server `key`.
fn profile_token(key: &str) -> Option<Result<Token, String>> {
    let path = bicraft_env::var_os(bicraft_deltasharing::PROFILE_ENV).filter(|p| !p.is_empty())?;
    let read = || -> Result<Option<Token>, String> {
        let env = bicraft_deltasharing::PROFILE_ENV;
        let len = std::fs::metadata(&path).map_err(|e| format!("{env}: {e}"))?.len();
        if len > bicraft_deltasharing::answer::MAX_PROFILE as u64 {
            return Err(format!("{env}: the profile file is too large"));
        }
        let bytes = std::fs::read(&path).map_err(|e| format!("{env}: {e}"))?;
        let p = bicraft_deltasharing::read_profile(&bytes).map_err(|e| format!("{env}: {e}"))?;
        if bicraft_deltasharing::key(&p.endpoint) != key {
            return Ok(None);
        }
        if p.expired() {
            return Err(format!(
                "{env}: the profile's bearer token expired ({}); ask the data provider for a new profile file",
                p.expiration.as_deref().unwrap_or("")
            ));
        }
        Ok(Token::new(&p.token))
    };
    read().transpose()
}

/// The token of the server `key`: the session's, else the environment's.
fn credential(store: &DeltaSharingTokens, key: &str) -> Result<Token, String> {
    if let Some(t) = store.get(key) {
        return Ok(t);
    }
    if let Some(t) = bicraft_env::var(bicraft_deltasharing::TOKEN_ENV)
        .ok()
        .and_then(|v| Token::new(&v))
    {
        return Ok(t);
    }
    if let Some(t) = profile_token(key) {
        return t;
    }
    Err(format!(
        "no bearer token for the Delta Sharing server `{key}`: enter the token of the provider's profile file in \
         Data source settings (source.credentials {{kind: deltasharing, url, token}}), or set {} (the token) or {} \
         (the profile file) in the shell that runs bicraft; tokens are kept in memory only, never stored",
        bicraft_deltasharing::TOKEN_ENV,
        bicraft_deltasharing::PROFILE_ENV
    ))
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<DeltaSharingConnector>, String> {
    crate::sandbox::require_network(s, "the Delta Sharing connector")?;
    let settings = match &s.deltasharing_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.deltasharing_tokens.clone();
    Ok(Arc::new(DeltaSharingConnector::new(
        Arc::new(move |key: &str| credential(&store, key)),
        settings,
    )))
}

/// The server URL a command names (`url`), checked.
pub(crate) fn url_param(p: &Value) -> Result<&str, String> {
    let url = str_param(p, "url")?.trim();
    bicraft_deltasharing::server(url)?;
    Ok(url)
}

/// `source.credentials {kind: deltasharing, url, authentication?: token, token, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "authentication", "token", "clear"])?;
    let url = url_param(p)?;
    let shown = bicraft_deltasharing::key(url);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.deltasharing_tokens.clear(url);
        return Ok(json!({"kind": "deltasharing", "url": shown, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("token" | "bearer" | "key") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Delta Sharing (expected token: the bearer token of the \
                 provider's profile file; bicraft does not sign in with OIDC)"
            ));
        }
    }
    let token = match p.get("token") {
        Some(Value::String(t)) => {
            Token::new(t).ok_or("`token` must hold the bearer token (at most 8 KiB, no control character)")?
        }
        None | Some(Value::Null) => return Err("`token` must hold the bearer token".into()),
        Some(_) => return Err("`token` must be text".into()),
    };
    s.deltasharing_tokens.set(url, token)?;
    Ok(json!({
        "kind": "deltasharing",
        "url": shown,
        "authentication": "token",
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_by_server_and_debug() {
        let c = DeltaSharingTokens::default();
        let t = Token::new("dss-secret-of-the-test").unwrap();
        c.set("https://Sharing.example.com/delta-sharing/", t).unwrap();
        assert!(
            c.get(&bicraft_deltasharing::key(
                "https://sharing.example.com/delta-sharing"
            ))
            .is_some()
        );
        assert!(
            c.get(&bicraft_deltasharing::key(
                "https://other.example.com/delta-sharing"
            ))
            .is_none()
        );
        assert!(!format!("{c:?}").contains("dss-secret"));
        assert_eq!(c.sources(), ["https://sharing.example.com/delta-sharing"]);
        assert!(c.clear("https://sharing.example.com/delta-sharing"));
        assert!(c.sources().is_empty());
    }
}
