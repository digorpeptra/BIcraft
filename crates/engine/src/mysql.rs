//! The MySQL connector of the session (G21): its credentials, held in memory for the session
//! by `source.credentials {kind: mysql}` (never written to a file, a journal, a log or an
//! answer), and the connector `allow_connectors: ["mysql"]` registers
//! (`refresh::connectors`).
//!
//! A server's credentials are looked up by its normalized name (`host:port`), then in the
//! environment variables `BICRAFT_MYSQL_USER` / `BICRAFT_MYSQL_PASSWORD`. They are read
//! when a connection opens. Every connector of the session shares the session's pool of idle
//! connections (`Session::mysql_pool`), so the evaluations of a visual sign in once. See
//! docs/formats/data-sources.md, *MySQL*.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_mysql::{Credential, MySqlConnector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct MySqlCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for MySqlCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "MySqlCredentials({n} servers)")
    }
}

impl MySqlCredentials {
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
    bicraft_mysql::server::key(server)
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &MySqlCredentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_mysql::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(bicraft_mysql::PASSWORD_ENV).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no MySQL credentials for `{server}`: enter them in Get data › MySQL database \
             (source.credentials), or set {} and {} in the shell that runs bicraft; they are kept in \
             memory only, never stored",
            bicraft_mysql::USER_ENV,
            bicraft_mysql::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<MySqlConnector>, String> {
    crate::sandbox::require_network(s, "the MySQL connector")?;
    let settings = match &s.mysql_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.mysql_credentials.clone();
    Ok(Arc::new(
        MySqlConnector::new(Arc::new(move |server: &str| credential(&store, server)), settings)
            .with_pool(s.mysql_pool.clone()),
    ))
}

/// `source.credentials {kind: mysql, server, user, password?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let server = str_param(p, "server")?;
    bicraft_mysql::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.mysql_credentials.clear(server);
        return Ok(json!({"kind": "mysql", "server": key(server), "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for MySQL (expected database: a user name and password)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 80 || user.contains('\0') {
        return Err("`user` must be a MySQL user name of 1 to 80 characters".into());
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.chars().count() > 1024 || password.contains('\0') {
        return Err("`password` is longer than 1024 characters or holds a NUL character".into());
    }
    s.mysql_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": "mysql", "server": key(server), "authentication": "database", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" DB.example.com:5433 "), "db.example.com:5433");
        assert_eq!(key("srv"), "srv:3306");
        let c = MySqlCredentials::default();
        c.set(
            "srv",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("SRV:3306").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
    }
}
