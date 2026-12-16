//! The Oracle Database connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: oracle}` (never written to a file, a journal, a log or
//! an answer), and the connector `allow_connectors: ["oracle"]` registers (`refresh::connectors`).
//!
//! A server's credentials are looked up by its normalized name (`host:port/service`, lower case),
//! then in the environment variables `BICRAFT_ORACLE_USER` / `BICRAFT_ORACLE_PASSWORD`. They are
//! read when a connection opens. See docs/formats/oracle.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_oracle::{Credential, OracleConnector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct OracleCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for OracleCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "OracleCredentials({n} servers)")
    }
}

impl OracleCredentials {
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

/// The name credentials are kept under: `host:port/service`, lower case.
pub(crate) fn key(server: &str) -> String {
    bicraft_oracle::server::key(server)
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &OracleCredentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_oracle::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(bicraft_oracle::PASSWORD_ENV).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no Oracle credentials for `{server}`: enter them with source.credentials {{kind: oracle}}, \
             or set {} and {} in the shell that runs bicraft; they are kept in memory only, never stored",
            bicraft_oracle::USER_ENV,
            bicraft_oracle::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<OracleConnector>, String> {
    crate::sandbox::require_network(s, "the Oracle connector")?;
    let settings = match &s.oracle_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.oracle_credentials.clone();
    Ok(Arc::new(OracleConnector::new(
        Arc::new(move |server: &str| credential(&store, server)),
        settings,
    )))
}

/// `source.credentials {kind: oracle, server, user, password?, authentication?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let server = str_param(p, "server")?;
    bicraft_oracle::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.oracle_credentials.clear(server);
        return Ok(json!({"kind": "oracle", "server": key(server), "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Oracle (expected database: a user name and password; \
                 Windows and Kerberos sign-in are not supported)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 128 || user.contains('\0') {
        return Err("`user` must be an Oracle user name of 1 to 128 characters".into());
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.is_empty() {
        return Err("`password` is required: Oracle signs in with a user name and its password".into());
    }
    if password.len() > 1024 || password.contains('\0') {
        return Err("`password` is longer than 1024 bytes or holds a NUL character".into());
    }
    s.oracle_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": "oracle", "server": key(server), "authentication": "database", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" DB.corp:1522/Sales "), "db.corp:1522/sales");
        assert_eq!(key("db"), "db:1521");
        let c = OracleCredentials::default();
        c.set(
            "db/pdb1",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("DB:1521/PDB1").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("db/pdb1"));
        assert!(c.get("db/pdb1").is_none());
    }
}
