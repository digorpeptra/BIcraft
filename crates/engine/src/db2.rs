//! The IBM Db2 connector of the session (G21): its credentials, held in memory for the session
//! by `source.credentials {kind: db2}` (never written to a file, a journal, a log or an
//! answer), and the connector `allow_connectors: ["db2"]` registers (`refresh::connectors`).
//! IBM Informix runs over the same DRDA client ([`Drda::Informix`]: `source.credentials {kind:
//! informix}`, `allow_connectors: ["informix"]`), with credentials of its own.
//!
//! A server's credentials are looked up by its normalized name (`host:port`), then in the
//! environment variables `BICRAFT_DB2_USER` / `BICRAFT_DB2_PASSWORD` (Informix:
//! `BICRAFT_INFORMIX_USER` / `_PASSWORD`). They are read when a connection opens. See
//! docs/formats/db2.md.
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

/// The connectors of the DRDA client: IBM Db2's and IBM Informix's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drda {
    Db2,
    Informix,
}

impl Drda {
    /// The connector's name, credential kind and family.
    fn kind(self) -> &'static str {
        match self {
            Drda::Db2 => "db2",
            Drda::Informix => "informix",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Drda::Db2 => "Db2",
            Drda::Informix => "Informix",
        }
    }

    /// The variables of the user and the password.
    fn env(self) -> (&'static str, &'static str) {
        match self {
            Drda::Db2 => (bicraft_db2::USER_ENV, bicraft_db2::PASSWORD_ENV),
            Drda::Informix => (bicraft_db2::INFORMIX_USER_ENV, bicraft_db2::INFORMIX_PASSWORD_ENV),
        }
    }

    fn store(self, s: &Session) -> &Db2Credentials {
        match self {
            Drda::Db2 => &s.db2_credentials,
            Drda::Informix => &s.informix_credentials,
        }
    }

    fn parse(self, server: &str) -> Result<(), String> {
        match self {
            Drda::Db2 => bicraft_db2::server::parse(server).map(|_| ()),
            Drda::Informix => bicraft_db2::server::parse_informix(server).map(|_| ()),
        }
    }
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(drda: Drda, store: &Db2Credentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    let (user_env, password_env) = drda.env();
    let user = bicraft_env::var(user_env).ok().filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(password_env).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no {label} credentials for `{server}`: enter them in Get data › IBM {label} database \
             (source.credentials), or set {user_env} and {password_env} in the shell that runs bicraft; \
             they are kept in memory only, never stored",
            label = drda.label()
        )),
    }
}

/// The Db2 connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<Db2Connector>, String> {
    connector_of(s, Drda::Db2)
}

/// The Informix connector of the session (the DRDA client's TLS settings, Informix's credentials).
pub(crate) fn informix_connector(s: &Session) -> Result<Arc<Db2Connector>, String> {
    connector_of(s, Drda::Informix)
}

fn connector_of(s: &Session, drda: Drda) -> Result<Arc<Db2Connector>, String> {
    crate::sandbox::require_network(s, &format!("the {} connector", drda.label()))?;
    let settings = match &s.db2_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = drda.store(s).clone();
    let credentials = Arc::new(move |server: &str| credential(drda, &store, server));
    Ok(Arc::new(match drda {
        Drda::Db2 => Db2Connector::new(credentials, settings),
        Drda::Informix => Db2Connector::informix(credentials, settings),
    }))
}

/// `source.credentials {kind: db2 | informix, server, user, password?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value, drda: Drda) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let (kind, label) = (drda.kind(), drda.label());
    let server = str_param(p, "server")?;
    drda.parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = drda.store(s).clear(server);
        return Ok(json!({"kind": kind, "server": key(server), "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for {label} (expected database: a user name and password)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 255 || user.contains('\0') {
        return Err(format!("`user` must be a {label} user id of 1 to 255 characters"));
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.is_empty() {
        return Err(format!(
            "`password` is required: {label} signs in with a user id and its password"
        ));
    }
    if password.chars().count() > 1024 || password.contains('\0') {
        return Err("`password` is longer than 1024 characters or holds a NUL character".into());
    }
    drda.store(s).set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": kind, "server": key(server), "authentication": "database", "stored": true}))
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
