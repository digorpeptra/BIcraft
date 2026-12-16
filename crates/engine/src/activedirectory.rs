//! The Active Directory connector of the session (G21): its credentials, held in memory for the
//! session by `source.credentials {kind: activedirectory}` (never written to a file, a journal,
//! a log or an answer), and the connector `allow_connectors: ["activedirectory"]` registers
//! (`refresh::connectors`).
//!
//! A forest's credentials are looked up by the domain the query names (`bicraft_ldap::key`),
//! then in the environment variables `BICRAFT_ACTIVEDIRECTORY_USER` / `_PASSWORD`. They are read
//! when a connection opens. Windows sign-in as the current user is refused with its reason. See
//! docs/formats/active-directory.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_ldap::{ActiveDirectoryConnector, Credential, Password, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most forests a session keeps credentials for.
const MAX_FORESTS: usize = 1000;

/// Credentials by forest, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct ActiveDirectoryCredentials(Arc<Mutex<HashMap<String, Credential>>>);

impl std::fmt::Debug for ActiveDirectoryCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "ActiveDirectoryCredentials({n} forests)")
    }
}

impl ActiveDirectoryCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, Credential>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    pub fn set(&self, domain: &str, c: Credential) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_ldap::key(domain);
        if m.len() >= MAX_FORESTS && !m.contains_key(&k) {
            return Err(format!("credentials are kept for {MAX_FORESTS} forests at most"));
        }
        m.insert(k, c);
        Ok(())
    }

    pub fn clear(&self, domain: &str) -> bool {
        self.map().remove(&bicraft_ldap::key(domain)).is_some()
    }

    pub fn get(&self, domain: &str) -> Option<Credential> {
        self.map().get(&bicraft_ldap::key(domain)).cloned()
    }
}

/// The credentials of the forest `key`: the session's, else the environment's.
fn credential(store: &ActiveDirectoryCredentials, key: &str) -> Result<Credential, String> {
    if let Some(c) = store.get(key) {
        return Ok(c);
    }
    let user = bicraft_env::var(bicraft_ldap::USER_ENV)
        .ok()
        .filter(|u| !u.trim().is_empty());
    let password = bicraft_env::var(bicraft_ldap::PASSWORD_ENV).ok();
    match (user, password) {
        (Some(user), Some(password)) => Ok(Credential {
            user,
            password: Password::new(&password),
        }),
        _ => Err(format!(
            "no Active Directory credentials for `{key}`: enter a user name and password (source.credentials \
             {{kind: activedirectory}}), or set {} and {} in the shell that runs bicraft; they are kept in memory \
             only, never stored",
            bicraft_ldap::USER_ENV,
            bicraft_ldap::PASSWORD_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<ActiveDirectoryConnector>, String> {
    crate::sandbox::require_network(s, "the Active Directory connector")?;
    let settings = match &s.activedirectory_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.activedirectory_credentials.clone();
    Ok(Arc::new(ActiveDirectoryConnector::new(
        Arc::new(move |key: &str| credential(&store, key)),
        settings,
    )))
}

/// The domain a command names (`domain`, else `server`): `host` or `host:port`, as given.
pub(crate) fn domain_param(p: &Value) -> Result<&str, String> {
    let domain = match opt_str(p, "domain")? {
        Some(d) => d,
        None => str_param(p, "server")
            .map_err(|_| "give the forest root domain `domain` (contoso.com, or host:port)".to_string())?,
    };
    bicraft_data::wire::host_port(domain, bicraft_ldap::PRODUCT, bicraft_ldap::LDAPS_PORT)?;
    Ok(domain)
}

/// `source.credentials {kind: activedirectory, domain, user, password, authentication?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "domain",
            "server",
            "authentication",
            "user",
            "password",
            "clear",
        ],
    )?;
    let domain = domain_param(p)?;
    let shown = bicraft_ldap::key(domain);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.activedirectory_credentials.clear(domain);
        return Ok(json!({"kind": "activedirectory", "domain": shown, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("alternate" | "password" | "basic") => {}
        Some("windows") => {
            return Err(
                "Windows sign-in as the current user needs Kerberos or NTLM, which bicraft's LDAP client does not \
                 speak: enter a user name and password instead (authentication: alternate), sent only over TLS"
                    .into(),
            );
        }
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Active Directory (expected alternate: a user name and password)"
            ));
        }
    }
    let user = str_param(p, "user")?;
    if user.trim().is_empty() || user.chars().count() > 1024 || user.contains('\0') {
        return Err(
            "`user` must be a user name of 1 to 1024 characters (user@domain or DOMAIN\\user)".into(),
        );
    }
    let password = match p.get("password") {
        Some(Value::String(pw)) if !pw.is_empty() => pw.as_str(),
        None | Some(Value::Null) | Some(Value::String(_)) => {
            return Err(
                "`password` is required: Active Directory signs in with a user name and its password".into(),
            );
        }
        Some(_) => return Err("`password` must be text".into()),
    };
    if password.chars().count() > 1024 || password.contains('\0') {
        return Err("`password` is longer than 1024 characters or holds a NUL character".into());
    }
    s.activedirectory_credentials.set(
        domain,
        Credential {
            user: user.to_string(),
            password: Password::new(password),
        },
    )?;
    Ok(json!({
        "kind": "activedirectory",
        "domain": shown,
        "authentication": "alternate",
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_and_debug() {
        let c = ActiveDirectoryCredentials::default();
        c.set(
            " Contoso.COM ",
            Credential {
                user: "u".into(),
                password: Password::new("hunter2"),
            },
        )
        .unwrap();
        assert!(c.get("contoso.com").is_some());
        assert!(!format!("{c:?}").contains("hunter2"));
        assert!(c.clear("CONTOSO.com"));
        assert!(c.get("contoso.com").is_none());
    }
}
