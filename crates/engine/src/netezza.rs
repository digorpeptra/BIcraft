//! The IBM Netezza connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: netezza}` (never written to a file, a journal, a log or
//! an answer), the connector `allow_connectors: ["netezza"]` registers (`refresh::connectors`),
//! and `source.navigate {kind: netezza}`.
//!
//! A server's credentials are looked up by its normalized name (`host:port`, lower case, port
//! 5480 by default), then in the environment variables `BICRAFT_NETEZZA_USER` /
//! `BICRAFT_NETEZZA_PASSWORD`. They are read when a connection opens. The connection takes the
//! PostgreSQL connector's TLS settings. See docs/formats/netezza.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_data::{Limits, SourceOptions};
use bicraft_postgres::netezza::{NetezzaConnector, PASSWORD_ENV, USER_ENV};
use bicraft_postgres::{Credential, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct NetezzaCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for NetezzaCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "NetezzaCredentials({n} servers)")
    }
}

impl NetezzaCredentials {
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

/// The name credentials are kept under: `host:port`, lower case, port 5480 by default.
pub(crate) fn key(server: &str) -> String {
    bicraft_postgres::server::netezza_key(server)
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &NetezzaCredentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    let user = bicraft_env::var(USER_ENV).ok().filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(PASSWORD_ENV).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no IBM Netezza credentials for `{server}`: enter them with source.credentials {{kind: netezza}}, \
             or set {USER_ENV} and {PASSWORD_ENV} in the shell that runs bicraft; they are kept in memory \
             only, never stored"
        )),
    }
}

/// The connector of the session (the PostgreSQL connector's settings).
pub(crate) fn connector(s: &Session) -> Result<Arc<NetezzaConnector>, String> {
    crate::sandbox::require_network(s, "the IBM Netezza connector")?;
    let settings = match &s.pg_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.netezza_credentials.clone();
    Ok(Arc::new(NetezzaConnector::new(
        Arc::new(move |server: &str| credential(&store, server)),
        settings,
    )))
}

/// `source.credentials {kind: netezza, server, user, password?, authentication?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let server = str_param(p, "server")?;
    bicraft_postgres::server::parse_netezza(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.netezza_credentials.clear(server);
        return Ok(json!({"kind": "netezza", "server": key(server), "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for IBM Netezza (expected database: a user name and password)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.len() > 128 || user.contains('\0') {
        return Err("`user` must be a Netezza user name of 1 to 128 bytes".into());
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.len() > 16_384 || password.contains('\0') {
        return Err("`password` is longer than 16,384 bytes or holds a NUL character".into());
    }
    s.netezza_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": "netezza", "server": key(server), "authentication": "database", "stored": true}))
}

/// `source.navigate {kind: netezza, server, database}`: the tables and views of an IBM Netezza
/// database through the connector, flat as Power Query's connector navigates by default, each
/// item's `m` the navigation query of `Netezza.Database(server, database)`.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "database"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_postgres::server::parse_netezza(server)?;
    let database = str_param(p, "database")?.trim();
    if database.is_empty() {
        return Err("`database` must name a Netezza database".into());
    }
    let (connectors, _) = crate::refresh::connectors(s, &["netezza".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let items = bicraft_data::m::navigate::netezza(server, database, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    Ok(json!({
        "kind": "netezza",
        "server": server,
        "database": database,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["netezza"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" NZ.corp "), "nz.corp:5480");
        assert_eq!(key("nz:5481"), "nz:5481");
        let c = NetezzaCredentials::default();
        c.set(
            "nz",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("NZ:5480").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("nz"));
        assert!(c.get("nz").is_none());
    }
}
