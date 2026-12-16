//! The Starburst connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: starburst}` (never written to a file, a journal, a log
//! or an answer), the connector `allow_connectors: ["starburst"]` registers
//! (`refresh::connectors`), and `source.navigate {kind: starburst | starburst_entra}`.
//!
//! A server's credentials are looked up by its host (any port: `StarburstPresto.Contents`
//! takes the port apart), then in the environment variables `BICRAFT_STARBURST_USER` /
//! `BICRAFT_STARBURST_PASSWORD`. `StarburstAad.Contents` first takes an access token: the one
//! `source.credentials {authentication: token}` stored for the host, else the access token of
//! its Microsoft Entra sign-in (`source.sign_in {kind: starburst}`). They are read when the
//! first statement runs. See docs/formats/trino.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_data::{Limits, SourceOptions};
use bicraft_trino::{Credential, Password, Settings, StarburstConnector, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// What `source.credentials` stored for a host: a user name and password, or an access token.
#[derive(Clone)]
enum Stored {
    Database(Credential),
    Token(Token),
}

/// Credentials by host, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct StarburstCredentials(Arc<Mutex<HashMap<String, Stored>>>);

impl std::fmt::Debug for StarburstCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "StarburstCredentials({n} servers)")
    }
}

impl StarburstCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Stored>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, server: &str, c: Credential) {
        self.map().insert(bicraft_trino::key(server), Stored::Database(c));
    }

    /// Stores an access token for `StarburstAad.Contents` (in place of a user name and password).
    pub fn set_token(&self, server: &str, t: Token) {
        self.map().insert(bicraft_trino::key(server), Stored::Token(t));
    }

    pub fn clear(&self, server: &str) -> bool {
        self.map().remove(&bicraft_trino::key(server)).is_some()
    }

    pub fn get(&self, server: &str) -> Option<Credential> {
        match self.map().get(&bicraft_trino::key(server)) {
            Some(Stored::Database(c)) => Some(c.clone()),
            _ => None,
        }
    }

    pub fn token(&self, server: &str) -> Option<Token> {
        match self.map().get(&bicraft_trino::key(server)) {
            Some(Stored::Token(t)) => Some(t.clone()),
            _ => None,
        }
    }

    /// What is stored for `server`, as Data source settings names it.
    pub fn kind(&self, server: &str) -> Option<&'static str> {
        self.map().get(&bicraft_trino::key(server)).map(|c| match c {
            Stored::Database(_) => "database",
            Stored::Token(_) => "token",
        })
    }
}

/// The access token of `host` for `StarburstAad.Contents`: the session's, else its Microsoft
/// Entra sign-in's; `None` without either (the user name and password are used).
fn token(
    store: &StarburstCredentials,
    sign_ins: &crate::signin::SignIns,
    host: &str,
) -> Option<Result<Token, String>> {
    if let Some(t) = store.token(host) {
        return Some(Ok(t));
    }
    sign_ins
        .access_token("starburst", &bicraft_trino::key(host))
        .map(|t| t.and_then(|t| Token::new(t.expose())))
}

/// The credentials of `host`: the session's, else the environment's (a user alone when no
/// password is set there).
fn credential(store: &StarburstCredentials, host: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(host) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_trino::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    match user {
        Some(user) => Ok(Credential {
            user,
            password: Password::new(&bicraft_env::var(bicraft_trino::PASSWORD_ENV).unwrap_or_default()),
        }),
        None => Err(format!(
            "no Starburst credentials for `{host}`: enter them in Get data › Starburst \
             (source.credentials), or set {} (and {}) in the shell that runs bicraft; they are \
             kept in memory only, never stored",
            bicraft_trino::USER_ENV,
            bicraft_trino::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<StarburstConnector>, String> {
    crate::sandbox::require_network(s, "the Starburst connector")?;
    let settings = match &s.starburst_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.starburst_credentials.clone();
    let tokens = s.starburst_credentials.clone();
    let sign_ins = s.sign_ins.clone();
    Ok(Arc::new(
        StarburstConnector::new(Arc::new(move |host: &str| credential(&store, host)), settings)
            .with_tokens(Arc::new(move |host: &str| token(&tokens, &sign_ins, host))),
    ))
}

/// `source.credentials {kind: starburst, server, user, password?, clear?}`, or
/// `{kind: starburst, server, authentication: token, token}` (an access token for
/// `StarburstAad.Contents`).
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "server",
            "authentication",
            "user",
            "password",
            "token",
            "clear",
        ],
    )?;
    let server = str_param(p, "server")?;
    let host = bicraft_trino::host(server)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.starburst_credentials.clear(server);
        return Ok(json!({"kind": "starburst", "server": host, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("database") | Some("basic") => {}
        Some("token" | "bearer") => {
            let t = Token::new(str_param(p, "token")?)?;
            s.starburst_credentials.set_token(server, t);
            return Ok(json!({
                "kind": "starburst",
                "server": host,
                "authentication": "token",
                "stored": true,
                "note": "StarburstAad.Contents signs in with the token as given until it expires: bicraft does \
                         not renew a token entered here (source.sign_in {kind: starburst} signs in and renews)",
            }));
        }
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Starburst (expected database: a user name \
                 and password, or token: an access token for StarburstAad.Contents; Kerberos and \
                 OAuth are not supported)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 255 || user.chars().any(char::is_control) {
        return Err("`user` must be a Starburst user name of 1 to 255 characters".into());
    }
    let password = match p.get("password") {
        None | Some(Value::Null) => "",
        Some(Value::String(pw)) => pw.as_str(),
        Some(_) => return Err("`password` must be text".into()),
    };
    // a password travels in an HTTP header: no line breaks or other control characters
    if password.chars().count() > 1024 || password.chars().any(char::is_control) {
        return Err("`password` is longer than 1024 characters or holds a control character".into());
    }
    s.starburst_credentials.set(
        server,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    );
    Ok(json!({"kind": "starburst", "server": host, "authentication": "database", "stored": true}))
}

/// `source.navigate {kind: starburst, server, port?, catalog?}`: the tables and views of each
/// schema of each catalog of a Starburst (Trino) coordinator (of `catalog` alone when given)
/// through the Starburst connector, each item's `m` the navigation query of
/// `StarburstPresto.Contents`; with `entra` (`kind: starburst_entra`), of
/// `StarburstAad.Contents`, which signs in with the host's access token when there is one.
pub(crate) fn navigate(s: &Session, p: &Value, entra: bool) -> Result<Value, String> {
    allow(p, &["kind", "server", "port", "catalog"])?;
    let text = str_param(p, "server")?.trim();
    // `host:port` in the server text (the gallery's field) when `port` is not given
    let (server, in_text) = bicraft_trino::host_port(text, bicraft_trino::DEFAULT_PORT)?;
    let port = match p.get("port") {
        None | Some(Value::Null) => in_text,
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .filter(|n| *n > 0)
            .ok_or("`port` must be a whole number from 1 to 65535")?,
    };
    let catalog = opt_str(p, "catalog")?.map(str::trim).filter(|d| !d.is_empty());
    let (connectors, _) = crate::refresh::connectors(s, &["starburst".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let navigator = if entra {
        bicraft_data::m::navigate::starburst_aad
    } else {
        bicraft_data::m::navigate::starburst
    };
    let (items, stopped) =
        navigator(&server, port, catalog, &opts).map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    let mut out = json!({
        "kind": if entra { "starburst_entra" } else { "starburst" },
        "server": server,
        "port": port,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["starburst"],
    });
    if let (Some(c), Some(o)) = (catalog, out.as_object_mut()) {
        o.insert("catalog".into(), json!(c));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = StarburstCredentials::default();
        c.set(
            "SB.example.com",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        );
        assert!(c.get("https://sb.example.com:443").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("sb.example.com"));
        assert!(c.get("sb.example.com").is_none());
    }
}
