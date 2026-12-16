//! The Analysis Services connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: analysisservices}` (never written to a file, a journal,
//! a log or an answer), and the connector `allow_connectors: ["analysisservices"]` registers
//! (`refresh::connectors`).
//!
//! An endpoint's credential is looked up by its URL (`bicraft_xmla::key`): the one entered for
//! the session (Basic, an access token, or anonymous), else the organizational sign-in of
//! `source.sign_in {kind: analysisservices}` (renewed when due, `signin.rs`), else the
//! environment variables `BICRAFT_ANALYSISSERVICES_USER` / `_PASSWORD`, then
//! `BICRAFT_ANALYSISSERVICES_TOKEN`. It is read when the first request runs. See
//! docs/formats/xmla.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_xmla::{Credential, Secret, Settings, XmlaConnector};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most endpoints a session keeps a credential for.
const MAX_ENDPOINTS: usize = 1000;

/// Credentials by endpoint, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct XmlaCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for XmlaCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "XmlaCredentials({n} endpoints)")
    }
}

impl XmlaCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Credential>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, server: &str, c: Credential) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_xmla::key(server);
        if m.len() >= MAX_ENDPOINTS && !m.contains_key(&k) {
            return Err(format!(
                "credentials are kept for {MAX_ENDPOINTS} endpoints at most"
            ));
        }
        m.insert(k, c);
        Ok(())
    }

    pub fn clear(&self, server: &str) -> bool {
        self.map().remove(&bicraft_xmla::key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        self.map().get(&bicraft_xmla::key(server)).cloned()
    }
}

/// The credential of the endpoint `key`: the session's, else its sign-in's access token, else
/// the environment's.
fn credential(
    store: &XmlaCredentials,
    sign_ins: &crate::signin::SignIns,
    key: &str,
) -> Result<Credential, String> {
    if let Some(c) = store.get(key) {
        return Ok(c);
    }
    if let Some(t) = sign_ins.access_token("analysisservices", key) {
        return t.and_then(|t| Secret::token(t.expose()).map(Credential::Token));
    }
    let user = bicraft_env::var(bicraft_xmla::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    if let Some(user) = user {
        let password = bicraft_env::var(bicraft_xmla::PASSWORD_ENV).unwrap_or_default();
        return Credential::basic(&user, &password);
    }
    match bicraft_env::var(bicraft_xmla::TOKEN_ENV) {
        Ok(t) if !t.trim().is_empty() => Secret::token(&t).map(Credential::Token),
        _ => Err(format!(
            "no Analysis Services credentials for `{key}`: enter a user name and password, an access token, or \
             anonymous access (source.credentials {{kind: analysisservices}}), sign in with an organizational \
             account (source.sign_in {{kind: analysisservices, scope}}), or set {} and {} in the shell that runs \
             bicraft; they are kept in memory only, never stored",
            bicraft_xmla::USER_ENV,
            bicraft_xmla::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<XmlaConnector>, String> {
    crate::sandbox::require_network(s, "the Analysis Services connector")?;
    let settings = match &s.xmla_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.xmla_credentials.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(XmlaConnector::new(
        Arc::new(move |key: &str| credential(&store, &sign_ins, key)),
        settings,
    )))
}

/// `source.credentials {kind: analysisservices, server, authentication?: basic | token |
/// anonymous, user?, password?, token?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "server",
            "authentication",
            "user",
            "password",
            "token",
            "clear",
        ],
    )?;
    let server = str_param(p, "server")?;
    bicraft_xmla::endpoint(server)?;
    let endpoint = bicraft_xmla::key(server);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.xmla_credentials.clear(server);
        return Ok(
            json!({"kind": "analysisservices", "server": endpoint, "stored": false, "cleared": cleared}),
        );
    }
    let auth = match opt_str(p, "authentication")?.map(str::to_ascii_lowercase) {
        Some(a) => a,
        None if p.get("token").is_some() => "token".into(),
        None => "basic".into(),
    };
    let c = match auth.as_str() {
        "basic" | "database" => {
            let password = match p.get("password") {
                None | Some(Value::Null) => "",
                Some(Value::String(pw)) => pw.as_str(),
                Some(_) => return Err("`password` must be text".into()),
            };
            Credential::basic(str_param(p, "user")?, password)?
        }
        "token" | "bearer" => Credential::Token(Secret::token(str_param(p, "token")?)?),
        "anonymous" => Credential::Anonymous,
        "windows" => {
            return Err(
                "Windows sign-in to Analysis Services is not supported by bicraft (it has no Kerberos or NTLM \
                 client): use Basic over HTTPS, an access token, or anonymous access"
                    .into(),
            );
        }
        other => {
            return Err(format!(
                "unknown `authentication` `{other}` for Analysis Services (expected basic, token or anonymous)"
            ));
        }
    };
    let kind = c.kind();
    s.xmla_credentials.set(server, c)?;
    Ok(json!({"kind": "analysisservices", "server": endpoint, "authentication": kind, "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = XmlaCredentials::default();
        c.set(
            "HTTPS://BI.example.com/olap/msmdpump.dll",
            Credential::basic("u", "hunter2").unwrap(),
        )
        .unwrap();
        assert!(c.get("https://bi.example.com:443/olap/msmdpump.dll/").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("https://bi.example.com/olap/msmdpump.dll"));
        assert!(c.get("https://bi.example.com/olap/msmdpump.dll").is_none());
    }
}
