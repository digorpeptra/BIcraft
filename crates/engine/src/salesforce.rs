//! The Salesforce Objects and Salesforce Reports connector of the session (G21): its access
//! tokens, held in memory for the session by `source.credentials {kind: salesforce}` (never
//! written to a file, a journal, a log or an answer), and the connector
//! `allow_connectors: ["salesforce"]` registers (`refresh::connectors`).
//!
//! An org's token is looked up by its login URL (`bicraft_salesforce::key`): the token entered
//! for the session, else the sign-in of `source.sign_in {kind: salesforce}` (OAuth with the
//! user's own connected app, renewed with its refresh token when due, `signin.rs`), else the
//! environment variable `BICRAFT_SALESFORCE_TOKEN`. It is read when the first request runs. See
//! docs/formats/salesforce.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_salesforce::{SalesforceConnector, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str};

/// Most login URLs a session keeps a token for.
const MAX_LOGINS: usize = 1000;

/// Access tokens by login URL, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct SalesforceTokens(Arc<Mutex<HashMap<String, Token>>>);

impl std::fmt::Debug for SalesforceTokens {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "SalesforceTokens({n} logins)")
    }
}

impl SalesforceTokens {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Token>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, login: &str, t: Token) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_salesforce::key(login);
        if m.len() >= MAX_LOGINS && !m.contains_key(&k) {
            return Err(format!("tokens are kept for {MAX_LOGINS} login URLs at most"));
        }
        m.insert(k, t);
        Ok(())
    }

    pub fn clear(&self, login: &str) -> bool {
        self.map().remove(&bicraft_salesforce::key(login)).is_some()
    }

    pub fn get(&self, login: &str) -> Option<Token> {
        self.map().get(&bicraft_salesforce::key(login)).cloned()
    }
}

/// The login URL a command names (`url`), production's when it names none; checked.
pub(crate) fn login_param(p: &Value) -> Result<String, String> {
    let url = opt_str(p, "url")?
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .unwrap_or(bicraft_salesforce::DEFAULT_LOGIN);
    bicraft_salesforce::login_url(url)
}

/// The token of the login URL `key`: the session's, else its sign-in's access token, else the
/// environment's.
fn token(store: &SalesforceTokens, sign_ins: &crate::signin::SignIns, key: &str) -> Result<Token, String> {
    if let Some(t) = store.get(key) {
        return Ok(t);
    }
    if let Some(t) = sign_ins.access_token("salesforce", key) {
        return t.and_then(|t| Token::new(t.expose()));
    }
    match bicraft_env::var(bicraft_salesforce::TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Token::new(&t),
        _ => Err(format!(
            "no Salesforce access token for `{key}`: sign in with your Salesforce account (source.sign_in \
             {{kind: salesforce, url, client_id}}: your connected app's consumer key), enter an access token in \
             Get data › Salesforce Objects (source.credentials), or set {} in the shell that runs bicraft; tokens \
             are kept in memory only, never stored",
            bicraft_salesforce::TOKEN_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<SalesforceConnector>, String> {
    crate::sandbox::require_network(s, "the Salesforce connector")?;
    let settings = s.salesforce_settings.clone().unwrap_or_default();
    let store = s.salesforce_tokens.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(SalesforceConnector::new(
        Arc::new(move |key: &str| token(&store, &sign_ins, key)),
        settings,
    )))
}

/// `source.credentials {kind: salesforce, url?, token?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "url", "authentication", "token", "clear"])?;
    let login = login_param(p)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.salesforce_tokens.clear(&login);
        return Ok(json!({"kind": "salesforce", "url": login, "stored": false, "cleared": cleared}));
    }
    match p.get("authentication").and_then(Value::as_str) {
        None => {}
        Some(a) if a.eq_ignore_ascii_case("token") || a.eq_ignore_ascii_case("bearer") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Salesforce (expected token: an OAuth access token; \
                 source.sign_in {{kind: salesforce}} signs in with a Salesforce account)"
            ));
        }
    }
    let t = Token::new(p.get("token").and_then(Value::as_str).ok_or("missing `token`")?)?;
    s.salesforce_tokens.set(&login, t)?;
    Ok(json!({
        "kind": "salesforce",
        "url": login,
        "authentication": "token",
        "stored": true,
        "note": "the token is used as given until it expires: bicraft does not renew a token entered here \
                 (source.sign_in {kind: salesforce} signs in and renews)",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = SalesforceTokens::default();
        c.set("https://Login.Salesforce.com/", Token::new("hunter2").unwrap())
            .unwrap();
        assert!(c.get("https://login.salesforce.com").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("https://LOGIN.salesforce.com"));
        assert!(c.get("https://login.salesforce.com").is_none());
    }
}
