//! The IBM Db2 connector of the session (G21): its credentials, held in memory for the session
//! by `source.credentials {kind: db2}` (never written to a file, a journal, a log or an
//! answer), and the connector `allow_connectors: ["db2"]` registers (`refresh::connectors`).
//!
//! A server's credentials are looked up by its normalized name (`host:port`), then in the
//! environment variables `BICRAFT_DB2_USER` / `BICRAFT_DB2_PASSWORD`. They are read when a
//! connection opens. See docs/formats/db2.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_db2::{Credential, Db2Connector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct Db2Credentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for Db2Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "Db2Credentials({n} servers)")
    }
}

impl Db2Credentials {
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

/// The name credentials are kept under: `host:port`, lower case.
pub(crate) fn key(server: &str) -> String {
    bicraft_db2::server::key(server)
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &Db2Credentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_db2::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(bicraft_db2::PASSWORD_ENV).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no Db2 credentials for `{server}`: enter them in Get data › IBM Db2 database \
             (source.credentials), or set {} and {} in the shell that runs bicraft; they are kept in \
             memory only, never stored",
            bicraft_db2::USER_ENV,
            bicraft_db2::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<Db2Connector>, String> {
    crate::sandbox::require_network(s, "the Db2 connector")?;
    let settings = match &s.db2_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.db2_credentials.clone();
    Ok(Arc::new(Db2Connector::new(
        Arc::new(move |server: &str| credential(&store, server)),
        settings,
    )))
}

/// `source.credentials {kind: db2, server, user, password?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let server = str_param(p, "server")?;
    bicraft_db2::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.db2_credentials.clear(server);
        return Ok(json!({"kind": "db2", "server": key(server), "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Db2 (expected database: a user name and password)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 255 || user.contains('\0') {
        return Err("`user` must be a Db2 user id of 1 to 255 characters".into());
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.is_empty() {
        return Err("`password` is required: Db2 signs in with a user id and its password".into());
    }
    if password.chars().count() > 1024 || password.contains('\0') {
        return Err("`password` is longer than 1024 characters or holds a NUL character".into());
    }
    s.db2_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": "db2", "server": key(server), "authentication": "database", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" DB.example.com:50001 "), "db.example.com:50001");
        assert_eq!(key("srv"), "srv:50000");
        let c = Db2Credentials::default();
        c.set(
            "srv",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("SRV:50000").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
    }
}
