//! The ClickHouse connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: clickhouse}` (never written to a file, a journal, a log
//! or an answer), and the connector `allow_connectors: ["clickhouse"]` registers
//! (`refresh::connectors`).
//!
//! A server's credentials are looked up by its host (any port: `ClickHouse.Database` takes the
//! port apart), then in the environment variables `BICRAFT_CLICKHOUSE_USER` /
//! `BICRAFT_CLICKHOUSE_PASSWORD`. They are read when the first statement runs. See
//! docs/formats/clickhouse.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_clickhouse::{ClickHouseConnector, Credential, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by host, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct ClickHouseCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for ClickHouseCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "ClickHouseCredentials({n} servers)")
    }
}

impl ClickHouseCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Credential>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, server: &str, c: Credential) {
        self.map().insert(bicraft_clickhouse::key(server), c);
    }

    pub fn clear(&self, server: &str) -> bool {
        self.map().remove(&bicraft_clickhouse::key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        self.map().get(&bicraft_clickhouse::key(server)).cloned()
    }
}

/// The credentials of `host`: the session's, else the environment's.
fn credential(store: &ClickHouseCredentials, host: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(host) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_clickhouse::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(bicraft_clickhouse::PASSWORD_ENV).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no ClickHouse credentials for `{host}`: enter them in Get data › ClickHouse \
             (source.credentials), or set {} and {} in the shell that runs bicraft; they are kept in \
             memory only, never stored",
            bicraft_clickhouse::USER_ENV,
            bicraft_clickhouse::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<ClickHouseConnector>, String> {
    crate::sandbox::require_network(s, "the ClickHouse connector")?;
    let settings = match &s.clickhouse_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.clickhouse_credentials.clone();
    Ok(Arc::new(ClickHouseConnector::new(
        Arc::new(move |host: &str| credential(&store, host)),
        settings,
    )))
}

/// `source.credentials {kind: clickhouse, server, user, password?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let server = str_param(p, "server")?;
    let host = bicraft_clickhouse::host(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.clickhouse_credentials.clear(server);
        return Ok(json!({"kind": "clickhouse", "server": host, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") | Some("basic") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for ClickHouse (expected database: a user name and password)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 255 || user.chars().any(char::is_control) {
        return Err("`user` must be a ClickHouse user name of 1 to 255 characters".into());
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    // a password travels in an HTTP header: no line breaks or other control characters
    if password.chars().count() > 1024 || password.chars().any(char::is_control) {
        return Err("`password` is longer than 1024 characters or holds a control character".into());
    }
    s.clickhouse_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": "clickhouse", "server": host, "authentication": "database", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = ClickHouseCredentials::default();
        c.set(
            "CH.example.com",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("https://ch.example.com:8443").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("ch.example.com"));
        assert!(c.get("ch.example.com").is_none());
    }
}
