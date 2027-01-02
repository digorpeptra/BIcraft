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

use std::sync::Arc;

use bicraft_clickhouse::{ClickHouseConnector, Credential, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{DATABASE, Kept, KeptBy, Most, UserAndPassword, only};
use crate::params::{allow, opt_bool, str_param};

/// Credentials by host, shared by the connectors of the session.
pub type ClickHouseCredentials = Kept<Hosts>;

/// What [`ClickHouseCredentials`] are kept by.
pub struct Hosts;

impl KeptBy for Hosts {
    type Held = Credential;
    const NAME: &'static str = "ClickHouseCredentials";

    fn key(source: &str) -> String {
        bicraft_clickhouse::key(source)
    }
}

/// The credentials of `host`: the session's, else the environment's.
fn credential(store: &ClickHouseCredentials, host: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(host) {
        return Ok(c);
    }
    match bicraft_env::sign_in(bicraft_clickhouse::USER_ENV, bicraft_clickhouse::PASSWORD_ENV) {
        Some((user, password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        None => Err(format!(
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
    let c = ClickHouseConnector::new(Arc::new(move |host: &str| credential(&store, host)), settings);
    Ok(Arc::new(c.with_told(crate::call_scope::told_now())))
}

/// `source.credentials {kind: clickhouse, server, user, password?, clear?}`.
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
    let host = bicraft_clickhouse::host(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.clickhouse_credentials.clear(server);
        return Ok(json!({"kind": "clickhouse", "server": host, "stored": false, "cleared": cleared}));
    }
    only(p, &["database", "basic"], "ClickHouse", DATABASE)?;
    let (user, password) = UserAndPassword {
        product: "ClickHouse",
        user_is: "user name",
        user: Most::Chars(255),
        // a password travels in an HTTP header: no line breaks or other control characters
        password: Most::Chars(1024),
        required: false,
        in_header: true,
    }
    .read(p)?;
    if let Some(roots) = crate::source_settings::authority(p)? {
        let mut settings = match &s.clickhouse_settings {
            Some(st) => st.clone(),
            None => Settings::from_env()?,
        };
        crate::source_settings::trust(&mut settings.extra_roots, roots);
        s.clickhouse_settings = Some(settings);
    }
    s.clickhouse_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    )?;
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
        )
        .unwrap();
        assert!(c.get("https://ch.example.com:8443").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("ch.example.com"));
        assert!(c.get("ch.example.com").is_none());
    }
}
