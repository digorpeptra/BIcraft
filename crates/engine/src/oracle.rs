//! The Oracle Database connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: oracle}` (never written to a file, a journal, a log or
//! an answer), and the connector `allow_connectors: ["oracle"]` registers (`refresh::connectors`).
//!
//! A server's credentials are looked up by its normalized name (`host:port/service`, lower case),
//! then in the environment variables `BICRAFT_ORACLE_USER` / `BICRAFT_ORACLE_PASSWORD`. They are
//! read when a connection opens. See docs/formats/oracle.md.
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_oracle::{Credential, OracleConnector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{Kept, KeptBy, Most, UserAndPassword, only};
use crate::params::{allow, opt_bool, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
pub type OracleCredentials = Kept<Servers>;

/// What [`OracleCredentials`] are kept by.
pub struct Servers;

impl KeptBy for Servers {
    type Held = Credential;
    const NAME: &'static str = "OracleCredentials";

    fn key(source: &str) -> String {
        key(source)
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
    match bicraft_env::sign_in(bicraft_oracle::USER_ENV, bicraft_oracle::PASSWORD_ENV) {
        Some((user, password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        None => Err(format!(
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
    let c = OracleConnector::new(Arc::new(move |server: &str| credential(&store, server)), settings);
    Ok(Arc::new(c.with_told(crate::call_scope::told_now())))
}

/// `source.credentials {kind: oracle, server, user, password?, authentication?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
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
    let server = str_param(p, "server")?;
    bicraft_oracle::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.oracle_credentials.clear(server);
        return Ok(json!({"kind": "oracle", "server": key(server), "stored": false, "cleared": cleared}));
    }
    only(
        p,
        &["database"],
        "Oracle",
        "database: a user name and password; Windows and Kerberos sign-in are not supported",
    )?;
    let (user, password) = UserAndPassword {
        product: "Oracle",
        user_is: "user name",
        user: Most::Chars(128),
        password: Most::Bytes(1024),
        required: true,
        in_header: false,
    }
    .read(p)?;
    if let Some(roots) = crate::source_settings::authority(p)? {
        let mut settings = match &s.oracle_settings {
            Some(st) => st.clone(),
            None => Settings::from_env()?,
        };
        crate::source_settings::trust(&mut settings.extra_roots, roots);
        s.oracle_settings = Some(settings);
    }
    s.oracle_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    )?;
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
        )
        .unwrap();
        assert!(c.get("DB:1521/PDB1").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("db/pdb1"));
        assert!(c.get("db/pdb1").is_none());
    }
}
