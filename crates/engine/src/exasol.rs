//! The Exasol connector of the session (G21): its credentials, held in memory for the session by
//! `source.credentials {kind: exasol}` (never written to a file, a journal, a log or an answer),
//! the connector `allow_connectors: ["exasol"]` registers (`refresh::connectors`), and
//! `source.navigate {kind: exasol}`.
//!
//! A server's credentials are looked up by its normalized name (its hosts and port, lower case),
//! then in the environment variables `BICRAFT_EXASOL_USER` / `BICRAFT_EXASOL_PASSWORD`. They are
//! read when a connection opens. See docs/formats/exasol.md.
//!
//! Role: connect connector

use std::sync::Arc;

use bicraft_exasol::{Credential, ExasolConnector, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{DATABASE, Kept, KeptBy, Most, UserAndPassword, only};
use crate::params::{allow, opt_bool, str_param};

/// Credentials by normalized server name, shared by the connectors of the session.
pub type ExasolCredentials = Kept<Servers>;

/// What [`ExasolCredentials`] are kept by.
pub struct Servers;

impl KeptBy for Servers {
    type Held = Credential;
    const NAME: &'static str = "ExasolCredentials";

    fn key(source: &str) -> String {
        key(source)
    }
}

/// The name credentials are kept under: the hosts and port, lower case.
pub(crate) fn key(server: &str) -> String {
    bicraft_exasol::server::key(server)
}

/// The credentials of `server`: the session's, else the environment's.
fn credential(store: &ExasolCredentials, server: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(server) {
        return Ok(c);
    }
    match bicraft_env::sign_in(bicraft_exasol::USER_ENV, bicraft_exasol::PASSWORD_ENV) {
        Some((user, password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        None => Err(format!(
            "no Exasol credentials for `{server}`: enter them in Get data › Exasol (source.credentials), \
             or set {} and {} in the shell that runs bicraft; they are kept in memory only, never stored",
            bicraft_exasol::USER_ENV,
            bicraft_exasol::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<ExasolConnector>, String> {
    crate::sandbox::require_network(s, "the Exasol connector")?;
    let settings = match &s.exasol_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.exasol_credentials.clone();
    let c = ExasolConnector::new(Arc::new(move |server: &str| credential(&store, server)), settings);
    Ok(Arc::new(c.with_told(crate::call_scope::told_now())))
}

/// `source.credentials {kind: exasol, server, user, password?, authentication?, clear?}`.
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
    bicraft_exasol::server::parse(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.exasol_credentials.clear(server);
        return Ok(json!({"kind": "exasol", "server": key(server), "stored": false, "cleared": cleared}));
    }
    only(p, &["database"], "Exasol", DATABASE)?;
    let (user, password) = UserAndPassword {
        product: "Exasol",
        user_is: "user name",
        user: Most::Chars(128),
        // the password is encrypted whole with the server's RSA key: a 1024-bit key holds 117 bytes
        password: Most::Bytes(117),
        required: true,
        in_header: false,
    }
    .read(p)?;
    if let Some(roots) = crate::source_settings::authority(p)? {
        let mut settings = match &s.exasol_settings {
            Some(st) => st.clone(),
            None => Settings::from_env()?,
        };
        crate::source_settings::trust(&mut settings.extra_roots, roots);
        s.exasol_settings = Some(settings);
    }
    s.exasol_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    )?;
    Ok(json!({"kind": "exasol", "server": key(server), "authentication": "database", "stored": true}))
}

/// `source.navigate {kind: exasol, server, encrypted?: bool (default true)}`: the tables and
/// views of each schema of an Exasol cluster through the connector, each item's `m` the navigation
/// query of `Exasol.Database(server, "Yes" | "No")`.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "server", "encrypted"])?;
    let server = str_param(p, "server")?.trim();
    bicraft_exasol::server::parse(server)?;
    let encrypted = opt_bool(p, "encrypted")?.unwrap_or(true);
    let opts = crate::get_data::connector_opts(s, "exasol")?;
    let (items, stopped) = bicraft_data::m::navigate::exasol(server, encrypted, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = crate::get_data::item_rows(items);
    Ok(json!({
        "kind": "exasol",
        "server": server,
        "encrypted": encrypted,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["exasol"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        assert_eq!(key(" EXA1..3.corp:8564 "), "exa1..3.corp:8564");
        assert_eq!(key("srv"), "srv:8563");
        let c = ExasolCredentials::default();
        c.set(
            "srv",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        )
        .unwrap();
        assert!(c.get("SRV:8563").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("srv"));
        assert!(c.get("srv").is_none());
    }
}
