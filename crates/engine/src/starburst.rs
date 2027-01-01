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

use std::sync::Arc;

use bicraft_trino::{Credential, Password, Settings, StarburstConnector, Token};
use serde_json::{Value, json};

use crate::Session;
use crate::credentials_kept::{Kept, KeptBy, Most, UserAndPassword};
use crate::params::{allow, opt_bool, opt_str, str_param};

/// What `source.credentials` stored for a host: a user name and password, or an access token.
#[derive(Clone)]
pub enum Stored {
    Database(Credential),
    /// Of `StarburstAad.Contents`, in place of a user name and password.
    Token(Token),
}

impl Stored {
    fn database(self) -> Option<Credential> {
        match self {
            Stored::Database(c) => Some(c),
            Stored::Token(_) => None,
        }
    }

    fn token(self) -> Option<Token> {
        match self {
            Stored::Token(t) => Some(t),
            Stored::Database(_) => None,
        }
    }

    /// What it is, as Data source settings names it.
    pub(crate) fn kind(&self) -> &'static str {
        match self {
            Stored::Database(_) => "database",
            Stored::Token(_) => "token",
        }
    }
}

/// Credentials by host, shared by the connectors of the session.
pub type StarburstCredentials = Kept<Hosts>;

/// What [`StarburstCredentials`] are kept by.
pub struct Hosts;

impl KeptBy for Hosts {
    type Held = Stored;
    const NAME: &'static str = "StarburstCredentials";

    fn key(source: &str) -> String {
        bicraft_trino::key(source)
    }
}

/// The access token of `host` for `StarburstAad.Contents`: the session's, else its Microsoft
/// Entra sign-in's; `None` without either (the user name and password are used).
fn token(
    store: &StarburstCredentials,
    sign_ins: &crate::signin::SignIns,
    host: &str,
) -> Option<Result<Token, String>> {
    if let Some(t) = store.get(host).and_then(Stored::token) {
        return Some(Ok(t));
    }
    sign_ins
        .access_token("starburst", &bicraft_trino::key(host))
        .map(|t| t.and_then(|t| Token::new(t.expose())))
}

/// The credentials of `host`: the session's, else the environment's (a user alone when no
/// password is set there).
fn credential(store: &StarburstCredentials, host: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(host).and_then(Stored::database) {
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
            .with_tokens(Arc::new(move |host: &str| token(&tokens, &sign_ins, host)))
            .with_told(crate::call_scope::told_now()),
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
            "ca_file",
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
            s.starburst_credentials.set(server, Stored::Token(t))?;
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
    let (user, password) = UserAndPassword {
        product: "Starburst",
        user_is: "user name",
        user: Most::Chars(255),
        // a password travels in an HTTP header: no line breaks or other control characters
        password: Most::Chars(1024),
        required: false,
        in_header: true,
    }
    .read(p)?;
    if let Some(roots) = crate::source_settings::authority(p)? {
        let mut settings = match &s.starburst_settings {
            Some(st) => st.clone(),
            None => Settings::from_env()?,
        };
        crate::source_settings::trust(&mut settings.extra_roots, roots);
        s.starburst_settings = Some(settings);
    }
    s.starburst_credentials.set(
        server,
        Stored::Database(Credential {
            user: user.to_string(),
            password: Password::new(password),
        }),
    )?;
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
    let opts = crate::get_data::connector_opts(s, "starburst")?;
    let navigator = if entra {
        bicraft_data::m::navigate::starburst_aad
    } else {
        bicraft_data::m::navigate::starburst
    };
    let (items, stopped) =
        navigator(&server, port, catalog, &opts).map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items = crate::get_data::item_rows(items);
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
            Stored::Database(Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            }),
        )
        .unwrap();
        assert!(c.get("https://sb.example.com:443").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("sb.example.com"));
        assert!(c.get("sb.example.com").is_none());
    }
}
