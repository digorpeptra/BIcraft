//! The Amazon Athena connector of the session (G21): the access keys, held in memory for the
//! session by `source.credentials {kind: amazonathena}` (never written to a file, a journal, a log
//! or an answer), the connector `allow_connectors: ["amazonathena"]` registers
//! (`refresh::connectors`), and `source.navigate {kind: amazonathena, dsn}`.
//!
//! A DSN's access key is looked up by its key (`bicraft_athena::key`: the DSN's name in lower
//! case): the key entered for the session, else the environment variables
//! `BICRAFT_AMAZON_ATHENA_ACCESS_KEY_ID`, `_SECRET_ACCESS_KEY` and `_SESSION_TOKEN`, else the
//! DSN's own (`AuthenticationType=IAM Credentials`). It is read when the first request runs. See
//! docs/formats/amazon-athena.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_athena::{AccessKey, AthenaConnector, Settings};
use bicraft_data::{Limits, SourceOptions};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most DSNs a session keeps an access key for.
const MAX_SOURCES: usize = 1000;

/// Access keys by DSN, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct AmazonAthenaCredentials(Arc<Mutex<HashMap<String, AccessKey>>>);

impl std::fmt::Debug for AmazonAthenaCredentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "AmazonAthenaCredentials({n} sources)")
    }
}

impl AmazonAthenaCredentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, AccessKey>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    /// Keeps `key` for the DSN `dsn`.
    pub fn set(&self, dsn: &str, key: AccessKey) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_athena::key(dsn);
        if m.len() >= MAX_SOURCES && !m.contains_key(&k) {
            return Err(format!("access keys are kept for {MAX_SOURCES} DSNs at most"));
        }
        m.insert(k, key);
        Ok(())
    }

    pub fn clear(&self, dsn: &str) -> bool {
        self.map().remove(&bicraft_athena::key(dsn)).is_some()
    }

    /// The access key of a DSN by its key ([`bicraft_athena::key`]).
    pub fn get(&self, key: &str) -> Option<AccessKey> {
        self.map().get(key).cloned()
    }

    /// The DSNs an access key is kept for (their keys), sorted.
    pub fn sources(&self) -> Vec<String> {
        let mut v: Vec<String> = self.map().keys().cloned().collect();
        v.sort();
        v
    }
}

/// The caller's access key of the DSN `key`: the session's, else the environment's, else none
/// (the DSN's own is used).
fn credential(store: &AmazonAthenaCredentials, key: &str) -> Result<Option<AccessKey>, String> {
    if let Some(k) = store.get(key) {
        return Ok(Some(k));
    }
    let var = |n: &str| bicraft_env::var(n).ok().filter(|v| !v.trim().is_empty());
    match (var(bicraft_athena::KEY_ID_ENV), var(bicraft_athena::SECRET_ENV)) {
        (Some(id), Some(secret)) => {
            AccessKey::new(&id, &secret, var(bicraft_athena::SESSION_TOKEN_ENV).as_deref())
                .map(Some)
                .map_err(|m| {
                    format!(
                        "{} / {}: {m}",
                        bicraft_athena::KEY_ID_ENV,
                        bicraft_athena::SECRET_ENV
                    )
                })
        }
        _ => Ok(None),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<AthenaConnector>, String> {
    crate::sandbox::require_network(s, "the Amazon Athena connector")?;
    let settings = match &s.amazonathena_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.amazonathena_credentials.clone();
    Ok(Arc::new(AthenaConnector::new(
        Arc::new(move |key: &str| credential(&store, key)),
        settings,
    )))
}

/// The DSN a command names, checked.
fn dsn_param(p: &Value) -> Result<&str, String> {
    bicraft_athena::dsn::check_name(str_param(p, "dsn")?)
}

/// `source.credentials {kind: amazonathena, dsn, authentication?: key, access_key_id,
/// secret_access_key, session_token?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "dsn",
            "authentication",
            "access_key_id",
            "secret_access_key",
            "session_token",
            "clear",
        ],
    )?;
    let dsn = dsn_param(p)?;
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.amazonathena_credentials.clear(dsn);
        return Ok(json!({"kind": "amazonathena", "dsn": dsn, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("key" | "accesskey" | "access_key") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Amazon Athena (expected key: an access key; bicraft does not \
                 sign in to AWS with Microsoft Entra ID)"
            ));
        }
    }
    let key = AccessKey::new(
        str_param(p, "access_key_id")?,
        str_param(p, "secret_access_key")?,
        opt_str(p, "session_token")?,
    )?;
    let temporary = key.session_token().is_some();
    s.amazonathena_credentials.set(dsn, key)?;
    Ok(json!({
        "kind": "amazonathena",
        "dsn": dsn,
        "authentication": "key",
        "session_token": temporary,
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

/// `source.navigate {kind: amazonathena, dsn}`: the tables and views of each database of each
/// data catalog the DSN reaches, through the Amazon Athena connector, each item's `m` the
/// navigation query of `AmazonAthena.Databases(dsn)`.
pub(crate) fn navigate(s: &Session, p: &Value) -> Result<Value, String> {
    allow(p, &["kind", "dsn"])?;
    let dsn = dsn_param(p)?;
    let (connectors, _) = crate::refresh::connectors(s, &["amazonathena".to_string()], false)?;
    let opts = SourceOptions {
        limits: Limits::default(),
        culture: Some(crate::get_data::culture_name(s)),
        connectors,
        ..SourceOptions::default()
    };
    let (items, stopped) = bicraft_data::m::navigate::amazon_athena(dsn, &opts)
        .map_err(|e| crate::datasrc::describe(&e, None))?;
    let truncated = stopped || items.len() >= bicraft_data::m::navigate::MAX_ITEMS;
    let items: Vec<Value> = items
        .into_iter()
        .map(|i| json!({"name": i.name, "kind": i.kind, "m": i.m, "hidden": i.hidden}))
        .collect();
    Ok(json!({
        "kind": "amazonathena",
        "dsn": dsn,
        "items": items,
        "truncated": truncated,
        "allow_connectors": ["amazonathena"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_by_dsn_and_debug() {
        let c = AmazonAthenaCredentials::default();
        let k = AccessKey::new("AKIAFAKEATHENA00001", "a-secret-of-the-test", None).unwrap();
        c.set("Simba Athena", k).unwrap();
        assert!(c.get(&bicraft_athena::key(" simba athena ")).is_some());
        assert!(c.get(&bicraft_athena::key("other")).is_none());
        assert!(!format!("{c:?}").contains("a-secret"));
        assert_eq!(c.sources(), ["simba athena"]);
        assert!(c.clear("SIMBA ATHENA"));
        assert!(c.sources().is_empty());
    }
}
