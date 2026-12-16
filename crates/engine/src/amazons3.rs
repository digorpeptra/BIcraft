//! The Amazon S3 connector of the session (G21): the access keys, held in memory for the session
//! by `source.credentials {kind: amazons3}` (never written to a file, a journal, a log or an
//! answer), and the connector `allow_connectors: ["amazons3"]` registers (`refresh::connectors`).
//!
//! A source's access key is looked up by its key (`bicraft_amazons3::key`: the bucket's URL, or
//! `AmazonS3` for the buckets of a call without a URL): the key entered for the session, else the
//! environment variables `BICRAFT_AMAZON_S3_ACCESS_KEY_ID`, `_SECRET_ACCESS_KEY` and
//! `_SESSION_TOKEN`. It is read when the first request runs. See docs/formats/amazon-s3.md.
//!
//! Role: connect connector

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use bicraft_amazons3::{AccessKey, AmazonS3Connector, Settings};
use serde_json::{Value, json};

use crate::Session;
use crate::params::{allow, opt_bool, opt_str, str_param};

/// Most sources a session keeps an access key for.
const MAX_SOURCES: usize = 1000;

/// Access keys by source, shared by the connectors of the session.
#[derive(Clone, Default)]
pub struct AmazonS3Credentials(Arc<Mutex<HashMap<String, AccessKey>>>);

impl std::fmt::Debug for AmazonS3Credentials {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let n = self.0.lock().map(|m| m.len()).unwrap_or(0);
        write!(f, "AmazonS3Credentials({n} sources)")
    }
}

impl AmazonS3Credentials {
    fn map(&self) -> std::sync::MutexGuard<'_, HashMap<String, AccessKey>> {
        match self.0.lock() {
            Ok(m) => m,
            Err(p) => p.into_inner(),
        }
    }

    /// Keeps `key` for the source `url` (`None`: the buckets of a call without a URL).
    pub fn set(&self, url: Option<&str>, key: AccessKey) -> Result<(), String> {
        let mut m = self.map();
        let k = bicraft_amazons3::key(url);
        if m.len() >= MAX_SOURCES && !m.contains_key(&k) {
            return Err(format!("access keys are kept for {MAX_SOURCES} sources at most"));
        }
        m.insert(k, key);
        Ok(())
    }

    pub fn clear(&self, url: Option<&str>) -> bool {
        self.map().remove(&bicraft_amazons3::key(url)).is_some()
    }

    /// The access key of a source by its key ([`bicraft_amazons3::key`]).
    pub fn get(&self, key: &str) -> Option<AccessKey> {
        self.map().get(key).cloned()
    }

    /// The sources an access key is kept for (their keys), sorted.
    pub fn sources(&self) -> Vec<String> {
        let mut v: Vec<String> = self.map().keys().cloned().collect();
        v.sort();
        v
    }
}

/// The access key of the source `key`: the session's, else the environment's.
fn credential(store: &AmazonS3Credentials, key: &str) -> Result<AccessKey, String> {
    if let Some(k) = store.get(key) {
        return Ok(k);
    }
    let var = |n: &str| bicraft_env::var(n).ok().filter(|v| !v.trim().is_empty());
    match (
        var(bicraft_amazons3::KEY_ID_ENV),
        var(bicraft_amazons3::SECRET_ENV),
    ) {
        (Some(id), Some(secret)) => {
            AccessKey::new(&id, &secret, var(bicraft_amazons3::SESSION_TOKEN_ENV).as_deref())
        }
        _ => Err(format!(
            "no access key for the Amazon S3 source `{key}`: enter it in Data source settings (source.credentials \
             {{kind: amazons3, url?, access_key_id, secret_access_key, session_token?}}) or set {} and {} in the shell \
             that runs bicraft; keys are kept in memory only, never stored",
            bicraft_amazons3::KEY_ID_ENV,
            bicraft_amazons3::SECRET_ENV
        )),
    }
}

/// The connector of the session.
pub(crate) fn connector(s: &Session) -> Result<Arc<AmazonS3Connector>, String> {
    crate::sandbox::require_network(s, "the Amazon S3 connector")?;
    let settings = match &s.amazons3_settings {
        Some(st) => st.clone(),
        None => Settings::from_env()?,
    };
    let store = s.amazons3_credentials.clone();
    Ok(Arc::new(AmazonS3Connector::new(
        Arc::new(move |key: &str| credential(&store, key)),
        settings,
    )))
}

/// The URL a command names, checked; `None` when it names none, or names
/// [`bicraft_amazons3::SOURCE`] (the buckets of the key).
pub(crate) fn url_param(p: &Value) -> Result<Option<&str>, String> {
    match opt_str(p, "url")?
        .map(str::trim)
        .filter(|u| !u.is_empty() && !u.eq_ignore_ascii_case(bicraft_amazons3::SOURCE))
    {
        Some(u) => {
            bicraft_amazons3::location(u)?;
            Ok(Some(u))
        }
        None => Ok(None),
    }
}

/// `source.credentials {kind: amazons3, url?, authentication?: key, access_key_id,
/// secret_access_key, session_token?, clear?}`.
pub(crate) fn source_credentials(s: &mut Session, p: &Value) -> Result<Value, String> {
    allow(
        p,
        &[
            "kind",
            "url",
            "authentication",
            "access_key_id",
            "secret_access_key",
            "session_token",
            "clear",
        ],
    )?;
    let url = url_param(p)?;
    let shown = bicraft_amazons3::key(url);
    if opt_bool(p, "clear")?.unwrap_or(false) {
        let cleared = s.amazons3_credentials.clear(url);
        return Ok(json!({"kind": "amazons3", "url": shown, "stored": false, "cleared": cleared}));
    }
    match opt_str(p, "authentication")?
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        None | Some("key" | "accesskey" | "access_key") => {}
        Some(other) => {
            return Err(format!(
                "unknown `authentication` `{other}` for Amazon S3 (expected key: an access key; bicraft does not sign \
                 in to AWS with Microsoft Entra ID)"
            ));
        }
    }
    let key = AccessKey::new(
        str_param(p, "access_key_id")?,
        str_param(p, "secret_access_key")?,
        opt_str(p, "session_token")?,
    )?;
    let temporary = key.session_token().is_some();
    s.amazons3_credentials.set(url, key)?;
    Ok(json!({
        "kind": "amazons3",
        "url": shown,
        "authentication": "key",
        "session_token": temporary,
        "stored": true,
        "note": "kept in memory for this session only",
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_by_source_and_debug() {
        let c = AmazonS3Credentials::default();
        let k = AccessKey::new("AKIAFAKES3TESTKEY01", "a-secret-of-the-test", None).unwrap();
        c.set(Some("https://Sales.s3.eu-west-1.amazonaws.com/2026/"), k.clone())
            .unwrap();
        c.set(None, k).unwrap();
        assert!(
            c.get(&bicraft_amazons3::key(Some(
                "https://sales.s3.eu-west-1.amazonaws.com"
            )))
            .is_some()
        );
        assert!(c.get(bicraft_amazons3::SOURCE).is_some());
        assert!(
            c.get(&bicraft_amazons3::key(Some(
                "https://other.s3.eu-west-1.amazonaws.com"
            )))
            .is_none()
        );
        assert!(!format!("{c:?}").contains("a-secret"));
        assert!(c.clear(None));
        assert_eq!(c.sources(), ["https://sales.s3.eu-west-1.amazonaws.com"]);
    }
}
