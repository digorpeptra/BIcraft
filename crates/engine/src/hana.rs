//! The SAP HANA connector of the session (G21): its credentials, held in memory for the session
//! by `source.credentials {kind: saphana}` (never written to a file, a journal, a log or an
//! answer), and the connector `allow_connectors: ["saphana"]` registers (`refresh::connectors`).
//!
//! A server's credentials are looked up by its normalized name (`host:port`), then in the
//! environment variables `BICRAFT_SAPHANA_USER` / `BICRAFT_SAPHANA_PASSWORD`. They are read when a
//! connection opens. See docs/formats/hana.md.
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_hana::{Credential, HanaConnector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{DATABASE, Kept, KeptBy, Most, UserAndPassword, only};
use crate::params::{allow, opt_bool, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
pub type HanaCredentials = Kept<Servers>;

/// What [`HanaCredentials`] are kept by.
pub struct Servers;

impl KeptBy for Servers {
    type Held = Credential;
    const NAME: &'static str = "HanaCredentials";

    fn key(source: &str) -> String {
        key(source)
    }
}

/// The name credentials are kept under: `host:port`, lower case.
pub(crate) fn key(server: &str) -> String {
    bicraft_hana::server::key(server)
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &HanaCredentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    match bicraft_env::sign_in(bicraft_hana::USER_ENV, bicraft_hana::PASSWORD_ENV) {
        Some((user, password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        None => Err(format!(
            "no SAP HANA credentials for `{server}`: enter them in Get data › SAP HANA database \
             (source.credentials), or set {} and {} in the shell that runs bicraft; they are kept in \
             memory only, never stored",
            bicraft_hana::USER_ENV,
            bicraft_hana::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<HanaConnector>, String> {
    crate::sandbox::require_network(s, "the SAP HANA connector")?;
    let settings = match &s.hana_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.hana_credentials.clone();
    let c = HanaConnector::new(Arc::new(move |server: &str| credential(&store, server)), settings);
    Ok(Arc::new(c.with_told(crate::call_scope::told_now())))
}

/// `source.credentials {kind: saphana, server, user, password?, clear?}`.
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
    bicraft_hana::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.hana_credentials.clear(server);
        return Ok(json!({"kind": "saphana", "server": key(server), "stored": false, "cleared": cleared}));
    }
    only(p, &["database"], "SAP HANA", DATABASE)?;
    let (user, password) = UserAndPassword {
        product: "SAP HANA",
        user_is: "user name",
        user: Most::Chars(255),
        password: Most::Chars(1024),
        required: true,
        in_header: false,
    }
    .read(p)?;
    if let Some(roots) = crate::source_settings::authority(p)? {
        let mut settings = match &s.hana_settings {
            Some(st) => st.clone(),
            None => Settings::from_env()?,
        };
        crate::source_settings::trust(&mut settings.extra_roots, roots);
        s.hana_settings = Some(settings);
    }
    s.hana_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    )?;
    Ok(json!({"kind": "saphana", "server": key(server), "authentication": "database", "stored": true}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" HANA.example.com:30041 "), "hana.example.com:30041");
        assert_eq!(key("srv"), "srv:30015");
        let c = HanaCredentials::default();
        c.set(
            "srv",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        )
        .unwrap();
        assert!(c.get("SRV:30015").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
    }
}
