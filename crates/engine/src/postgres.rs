//! The PostgreSQL connector of the session (G21): its credentials, held in memory for the session
//! by `source.credentials {kind: postgresql}` (never written to a file, a journal, a log or an
//! answer), and the connector `allow_connectors: ["postgresql"]` registers
//! (`refresh::connectors`). Vertica runs over the same client ([`Flavor::Vertica`]:
//! `source.credentials {kind: vertica}`, `allow_connectors: ["vertica"]`), with credentials of its
//! own.
//!
//! A server's credentials are looked up by its normalized name (`host:port`; Vertica's port
//! defaulting to 5433), then in the environment variables `BICRAFT_POSTGRESQL_USER` /
//! `BICRAFT_POSTGRESQL_PASSWORD` (Vertica: `BICRAFT_VERTICA_USER` / `_PASSWORD`). They are read
//! when a connection opens. Every connector of the session shares the session's pool of idle
//! connections (`Session::pg_pool`), so the evaluations of a visual sign in once. See
//! docs/formats/data-sources.md, *PostgreSQL*, and docs/formats/vertica.md.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_postgres::{Credential, Password, PostgresConnector, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Longest password `source.credentials` keeps (characters): a Microsoft Entra access token fits.
const MAX_PASSWORD: usize = 16 * 1024;

/// Credentials by normalized server name, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct PgCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for PgCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "PgCredentials({n} servers)")
    }
}

impl PgCredentials {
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

/// Credentials of Vertica servers, kept under Vertica's server names (port 5433 by default).
#[derive(Clone, Default, Debug)]
pub struct VerticaCredentials(PgCredentials);

impl VerticaCredentials {
    pub fn set(&self, server: &str, c: Credential) {
        self.0.map().insert(vertica_key(server), c);
    }

    pub fn clear(&self, server: &str) -> bool {
        self.0.map().remove(&vertica_key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        self.0.map().get(&vertica_key(server)).cloned()
    }
}

/// The name credentials are kept under: `host:port`, lower case.
pub(crate) fn key(server: &str) -> String {
    bicraft_postgres::server::key(server)
}

/// The name a Vertica server's credentials are kept under: `host:port`, lower case, port 5433
/// by default.
pub(crate) fn vertica_key(server: &str) -> String {
    bicraft_postgres::server::vertica_key(server)
}

/// The connectors of the PostgreSQL client: PostgreSQL's (with Azure's and Amazon Redshift's) and
/// Vertica's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavor {
    Postgres,
    Vertica,
}

impl Flavor {
    /// The connector's name, credential kind and family.
    fn kind(self) -> &'static str {
        match self {
            Flavor::Postgres => "postgresql",
            Flavor::Vertica => "vertica",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Flavor::Postgres => "PostgreSQL",
            Flavor::Vertica => "Vertica",
        }
    }

    /// The variables of the user and the password.
    fn env(self) -> (&'static str, &'static str) {
        match self {
            Flavor::Postgres => (bicraft_postgres::USER_ENV, bicraft_postgres::PASSWORD_ENV),
            Flavor::Vertica => (
                bicraft_postgres::VERTICA_USER_ENV,
                bicraft_postgres::VERTICA_PASSWORD_ENV,
            ),
        }
    }

    /// Where Get data takes the credentials.
    fn entry(self) -> &'static str {
        match self {
            Flavor::Postgres => "PostgreSQL database",
            Flavor::Vertica => "Vertica",
        }
    }

    /// The name `server`'s credentials are kept under.
    fn key(self, server: &str) -> String {
        match self {
            Flavor::Postgres => key(server),
            Flavor::Vertica => vertica_key(server),
        }
    }
}

/// The credentials of `server`: the session's (`stored`), else the environment's.
fn credential(flavor: Flavor, stored: Option<Credential>, server: &str) -> Result<Credential, String> {
    if let Some(c) = stored {
        return Ok(c);
    }
    let (user_env, password_env) = flavor.env();
    let user = bicraft_env::var(user_env).ok().filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(password_env).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no {} credentials for `{server}`: enter them in Get data › {} \
             (source.credentials), or set {user_env} and {password_env} in the shell that runs bicraft; \
             they are kept in memory only, never stored",
            flavor.label(),
            flavor.entry()
        )),
    }
}

/// The PostgreSQL connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<PostgresConnector>, String> {
    connector_of(s, Flavor::Postgres)
}

/// The Vertica connector of the session (the PostgreSQL client's settings and pool, Vertica's
/// credentials).
pub(crate) fn vertica_connector(s: &Session) -> Result<Arc<PostgresConnector>, String> {
    connector_of(s, Flavor::Vertica)
}

fn connector_of(s: &Session, flavor: Flavor) -> Result<Arc<PostgresConnector>, String> {
    crate::sandbox::require_network(s, &format!("the {} connector", flavor.label()))?;
    let settings = match &s.pg_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let c = match flavor {
        Flavor::Postgres => {
            let store = s.pg_credentials.clone();
            PostgresConnector::new(
                Arc::new(move |server: &str| credential(flavor, store.get(server), server)),
                settings,
            )
        }
        Flavor::Vertica => {
            let store = s.vertica_credentials.clone();
            PostgresConnector::vertica(
                Arc::new(move |server: &str| credential(flavor, store.get(server), server)),
                settings,
            )
        }
    };
    Ok(Arc::new(c.with_pool(s.pg_pool.clone())))
}

/// `source.credentials {kind: postgresql | vertica, server, user, password?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value, flavor: Flavor) -> Result<Value, String> {
    allow(
        p,
        &["kind", "server", "authentication", "user", "password", "clear"],
    )?;
    let (kind, label) = (flavor.kind(), flavor.label());
    let server = str_param(p, "server")?;
    match flavor {
        Flavor::Postgres => bicraft_postgres::server::parse(server)?,
        Flavor::Vertica => bicraft_postgres::server::parse_vertica(server)?,
    };
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = match flavor {
            Flavor::Postgres => s.pg_credentials.clear(server),
            Flavor::Vertica => s.vertica_credentials.clear(server),
        };
        return Ok(json!({"kind": kind, "server": flavor.key(server), "stored": false, "cleared": cleared}));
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
    let max_user = match flavor {
        Flavor::Postgres => 63,
        Flavor::Vertica => 128,
    };
    if user.trim().is_empty() || user.len() > max_user || user.contains('\0') {
        return Err(format!(
            "`user` must be a {label} user name of 1 to {max_user} bytes"
        ));
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    // long enough for a Microsoft Entra access token, which Azure's servers take as the password
    if password.chars().count() > MAX_PASSWORD || password.contains('\0') {
        return Err(format!(
            "`password` is longer than {MAX_PASSWORD} characters or holds a NUL character"
        ));
    }
    let c = Credential {
        user: user.to_string(),
        password: Password::new(password),
    };
    match flavor {
        Flavor::Postgres => s.pg_credentials.set(server, c),
        Flavor::Vertica => s.vertica_credentials.set(server, c),
    }
    Ok(json!({"kind": kind, "server": flavor.key(server), "authentication": "database", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" DB.example.com:5433 "), "db.example.com:5433");
        assert_eq!(key("srv"), "srv:5432");
        assert_eq!(vertica_key("Srv"), "srv:5433");
        let c = PgCredentials::default();
        c.set(
            "srv",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("SRV:5432").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
        let v = VerticaCredentials::default();
        v.set(
            "vdb",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(v.get("VDB:5433").is_some() && v.get("vdb:5432").is_none());
    }
}
