//! The MySQL connector of the session (G21): its credentials, held in memory for the session
//! by `source.credentials {kind: mysql}` (never written to a file, a journal, a log or an
//! answer), and the connector `allow_connectors: ["mysql"]` registers
//! (`refresh::connectors`). MariaDB runs over the same client ([`Flavor::MariaDb`]:
//! `source.credentials {kind: mariadb}`, `allow_connectors: ["mariadb"]`), with credentials of its
//! own.
//!
//! A server's credentials are looked up by its normalized name (`host:port`; a MariaDB server
//! text's `;database` left out), then in the environment variables `BICRAFT_MYSQL_USER` /
//! `BICRAFT_MYSQL_PASSWORD` (MariaDB: `BICRAFT_MARIADB_USER` / `_PASSWORD`). They are read
//! when a connection opens. Every connector of the session shares the session's pool of idle
//! connections (`Session::mysql_pool`), so the evaluations of a visual sign in once. See
//! docs/formats/data-sources.md, *MySQL*.

use std::sync::Arc;

use bicraft_mysql::{Credential, MySqlConnector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{DATABASE, Kept, KeptBy, Most, UserAndPassword, only};
use crate::params::{allow, opt_bool, str_param};

/// Longest password `source.credentials` keeps (characters): a Microsoft Entra access token fits.
const MAX_PASSWORD: usize = 16 * 1024;

/// Credentials by normalized server name, shared by the connectors of the session.
pub type MySqlCredentials = Kept<Servers>;

/// What [`MySqlCredentials`] are kept by.
pub struct Servers;

impl KeptBy for Servers {
    type Held = Credential;
    const NAME: &'static str = "MySqlCredentials";

    fn key(source: &str) -> String {
        key(source)
    }
}

/// The name credentials are kept under: `host:port`, lower case (a MariaDB server text's
/// `;database` left out).
pub(crate) fn key(server: &str) -> String {
    bicraft_mysql::server::key(bicraft_mysql::server::split_mariadb(server).0)
}

/// The connectors of the MySQL client: MySQL's (and Azure Database for MySQL's) and MariaDB's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flavor {
    MySql,
    MariaDb,
}

impl Flavor {
    /// The connector's name, credential kind and family.
    fn kind(self) -> &'static str {
        match self {
            Flavor::MySql => "mysql",
            Flavor::MariaDb => "mariadb",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Flavor::MySql => "MySQL",
            Flavor::MariaDb => "MariaDB",
        }
    }

    /// The variables of the user and the password.
    fn env(self) -> (&'static str, &'static str) {
        match self {
            Flavor::MySql => (bicraft_mysql::USER_ENV, bicraft_mysql::PASSWORD_ENV),
            Flavor::MariaDb => (
                bicraft_mysql::MARIADB_USER_ENV,
                bicraft_mysql::MARIADB_PASSWORD_ENV,
            ),
        }
    }

    /// Where Get data takes the credentials.
    fn entry(self) -> &'static str {
        match self {
            Flavor::MySql => "MySQL database",
            Flavor::MariaDb => "MariaDB",
        }
    }

    fn store(self, s: &Session) -> &MySqlCredentials {
        match self {
            Flavor::MySql => &s.mysql_credentials,
            Flavor::MariaDb => &s.mariadb_credentials,
        }
    }
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(flavor: Flavor, store: &MySqlCredentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    let (user_env, password_env) = flavor.env();
    match bicraft_env::sign_in(user_env, password_env) {
        Some((user, password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        None => Err(format!(
            "no {} credentials for `{server}`: enter them in Get data › {} \
             (source.credentials), or set {user_env} and {password_env} in the shell that runs bicraft; \
             they are kept in memory only, never stored",
            flavor.label(),
            flavor.entry()
        )),
    }
}

/// The MySQL connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<MySqlConnector>, String> {
    connector_of(s, Flavor::MySql)
}

/// The MariaDB connector of the session (the MySQL client's settings and pool, MariaDB's
/// credentials).
pub(crate) fn mariadb_connector(s: &Session) -> Result<Arc<MySqlConnector>, String> {
    connector_of(s, Flavor::MariaDb)
}

fn connector_of(s: &Session, flavor: Flavor) -> Result<Arc<MySqlConnector>, String> {
    crate::sandbox::require_network(s, &format!("the {} connector", flavor.label()))?;
    let settings = match &s.mysql_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = flavor.store(s).clone();
    let credentials = Arc::new(move |server: &str| credential(flavor, &store, server));
    let c = match flavor {
        Flavor::MySql => MySqlConnector::new(credentials, settings),
        Flavor::MariaDb => MySqlConnector::mariadb(credentials, settings),
    };
    let c = c.with_pool(s.mysql_pool.clone());
    Ok(Arc::new(c.with_told(crate::call_scope::told_now())))
}

/// `source.credentials {kind: mysql | mariadb, server, user, password?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value, flavor: Flavor) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "server",
            "authentication",
            "user",
            "password",
            "ca_file",
            "clear",
        ],
    )?;
    let (kind, label) = (flavor.kind(), flavor.label());
    let server = str_param(p, "server")?;
    match flavor {
        Flavor::MySql => bicraft_mysql::server::parse(server)?,
        Flavor::MariaDb => bicraft_mysql::server::parse(bicraft_mysql::server::split_mariadb(server).0)?,
    };
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = flavor.store(s).clear(server);
        return Ok(json!({"kind": kind, "server": key(server), "stored": false, "cleared": cleared}));
    }
    only(p, &["database"], label, DATABASE)?;
    let (user, password) = UserAndPassword {
        product: label,
        user_is: "user name",
        user: Most::Chars(80),
        // long enough for a Microsoft Entra access token, which Azure's servers take as the password
        password: Most::Chars(MAX_PASSWORD),
        required: false,
        in_header: false,
    }
    .read(p)?;
    if let Some(roots) = crate::source_settings::authority(p)? {
        let mut settings = match &s.mysql_settings {
            Some(st) => st.clone(),
            None => Settings::from_env()?,
        };
        crate::source_settings::trust(&mut settings.extra_roots, roots);
        s.mysql_settings = Some(settings);
    }
    flavor.store(s).set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    )?;
    Ok(json!({"kind": kind, "server": key(server), "authentication": "database", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" DB.example.com:5433 "), "db.example.com:5433");
        assert_eq!(key("srv"), "srv:3306");
        assert_eq!(key("Srv:3307;shop"), "srv:3307");
        let c = MySqlCredentials::default();
        c.set(
            "srv",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        )
        .unwrap();
        assert!(c.get("SRV:3306").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
    }
}
