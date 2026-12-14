//! The Exasol connector of the session (G21): its credentials, held in memory for the session by
//! `source.credentials {kind: exasol}` (never written to a file, a journal, a log or an answer),
//! the connector `allow_connectors: ["exasol"]` registers (`refresh::connectors`), and
//! `source.navigate {kind: exasol}`.
//!
//! A server's credentials are looked up by its normalized name (its hosts and port, lower case),
//! then in the environment variables `BICRAFT_EXASOL_USER` / `BICRAFT_EXASOL_PASSWORD`. They are
//! read when a connection opens. See docs/formats/exasol.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_data::{Limits, SourceOptions};
use bicraft_exasol::{Credential, ExasolConnector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct ExasolCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for ExasolCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "ExasolCredentials({n} servers)")
    }
}

impl ExasolCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Credential>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, server: &str, c: Credential) {
        self.map().insert(key(server), c);
    }

    pub fn clear(&self, server: &str) -> bool {
        self.map().remove(&key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        self.map().get(&key(server)).cloned()
    }
}

/// The name credentials are kept under: the hosts and port, lower case.
pub(crate) fn key(server: &str) -> String {
    bicraft_exasol::server::key(server)
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &ExasolCredentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_exasol::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(bicraft_exasol::PASSWORD_ENV).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no Exasol credentials for `{server}`: enter them in Get data › Exasol (source.credentials), \
             or set {} and {} in the shell that runs bicraft; they are kept in memory only, never stored",
            bicraft_exasol::USER_ENV,
            bicraft_exasol::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<ExasolConnector>, String> {
    crate::sandbox::require_network(s, "the Exasol connector")?;
    let settings = match &s.exasol_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.exasol_credentials.clone();
    Ok(Arc::new(ExasolConnector::new(
        Arc::new(move |server: &str| credential(&store, server)),
        settings,
    )))
}

/// `source.credentials {kind: exasol, server, user, password?, authentication?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let server = str_param(p, "server")?;
    bicraft_exasol::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.exasol_credentials.clear(server);
        return Ok(json!({"kind": "exasol", "server": key(server), "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Exasol (expected database: a user name and password)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 128 || user.contains('\0') {
        return Err("`user` must be an Exasol user name of 1 to 128 characters".into());
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.is_empty() {
        return Err("`password` is required: Exasol signs in with a user name and its password".into());
    }
    // the password is encrypted whole with the server's RSA key: a 1024-bit key holds 117 bytes
    if password.len() > 117 || password.contains('\0') {
        return Err("`password` is longer than 117 bytes or holds a NUL character".into());
    }
    s.exasol_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": "exasol", "server": key(server), "authentication": "database", "stored": true}))
}

/// `source.navigate {kind: exasol, server, encrypted?: bool (default true)}`: the tables and
/// views of each schema of an Exasol cluster through the connector, each item's `m` the navigation
/// query of `Exasol.Database(server, "Yes" | "No")`.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "encrypted"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_exasol::server::parse(server)?;
    let encrypted = opt_bool(p, "encrypted")?.unwrap_or(true);
    let (connectors, _) = crate::refresh::connectors(s, &["exasol".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (items, stopped) = bicraft_data::m::navigate::exasol(server, encrypted, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    Ok(json!({
        "kind": "exasol",
        "server": server,
        "encrypted": encrypted,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["exasol"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" EXA1..3.corp:8564 "), "exa1..3.corp:8564");
        assert_eq!(key("srv"), "srv:8563");
        let c = ExasolCredentials::default();
        c.set(
            "srv",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("SRV:8563").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
    }
}
